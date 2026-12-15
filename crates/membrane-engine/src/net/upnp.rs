//! UPnP port mapping: asks the home router to pass our listening port through to us, so
//! peers outside can connect.
//!
//! The router is found by an SSDP search; its description names the WAN connection
//! service and the URL to send commands to; `AddPortMapping` maps the port to this
//! machine's address on the router's network, for TCP and, when uTP listens, UDP. Mappings
//! are leased and renewed at half the lease, so a stopped Membrane's mapping runs out by
//! itself. A router that only takes permanent mappings gets one, and keeps it.

use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::Duration,
};

use anyhow::{Context, bail};
use tracing::{debug, info, trace, warn};
use url::Url;

/// Where routers listen for SSDP searches.
pub const SSDP: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(239, 255, 255, 250)), 1900);

/// The services that map ports: plain IP connections, version 2 and 1, and PPP links.
const SERVICES: [&str; 3] = [
    "urn:schemas-upnp-org:service:WANIPConnection:2",
    "urn:schemas-upnp-org:service:WANIPConnection:1",
    "urn:schemas-upnp-org:service:WANPPPConnection:1",
];

/// How long a search waits for routers to answer.
const SEARCH_WAIT: Duration = Duration::from_secs(3);
/// Between two searches while no router was found or a mapping failed.
const RETRY_EVERY: Duration = Duration::from_secs(60);
/// The lease asked for; renewed at half of it.
const LEASE: Duration = Duration::from_secs(20 * 60);
/// A router's description and replies are small; this bounds a broken one.
const HTTP_TIMEOUT: Duration = Duration::from_secs(5);
/// What the router's mapping list shows.
const DESCRIPTION: &str = "Membrane";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proto {
    Tcp,
    Udp,
}

impl Proto {
    fn as_str(self) -> &'static str {
        match self {
            Proto::Tcp => "TCP",
            Proto::Udp => "UDP",
        }
    }
}

/// A router's port mapping service, found by [`find`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gateway {
    pub service: String,
    pub control: Url,
}

/// Keeps `port` mapped on the router for `protos`, for as long as it runs.
pub async fn keep_mapped(port: u16, protos: Vec<Proto>) -> anyhow::Result<()> {
    keep_mapped_via(SSDP, port, protos).await
}

pub(crate) async fn keep_mapped_via(
    ssdp: SocketAddr,
    port: u16,
    protos: Vec<Proto>,
) -> anyhow::Result<()> {
    let http = client()?;
    let mut said_none = false;
    loop {
        let gateways = match find(&http, ssdp).await {
            Ok(g) => g,
            Err(e) => {
                debug!("UPnP search: {e:#}");
                Vec::new()
            }
        };
        if gateways.is_empty() && !said_none {
            info!(
                "no UPnP router answered; searching again every {}s",
                RETRY_EVERY.as_secs()
            );
            said_none = true;
        }
        // The first gateway that maps everything is kept until a renewal fails.
        for gw in &gateways {
            let Ok(local) = local_ip_towards(&gw.control) else {
                continue;
            };
            let mut lease = LEASE;
            let mapped = map_all(&http, gw, local, port, &protos, &mut lease).await;
            if !mapped {
                continue;
            }
            info!(port, %local, router = %gw.control, "UPnP: port mapped");
            said_none = false;
            loop {
                tokio::time::sleep(if lease.is_zero() { LEASE } else { lease / 2 }).await;
                if !map_all(&http, gw, local, port, &protos, &mut lease).await {
                    warn!(router = %gw.control, "UPnP: renewing the mapping failed; searching again");
                    break;
                }
            }
        }
        tokio::time::sleep(RETRY_EVERY).await;
    }
}

/// Maps every protocol; a router that refuses a lease (error 725) gets a permanent mapping,
/// and `lease` turns 0 for the renewals.
async fn map_all(
    http: &reqwest::Client,
    gw: &Gateway,
    local: IpAddr,
    port: u16,
    protos: &[Proto],
    lease: &mut Duration,
) -> bool {
    for &proto in protos {
        let mut r = add_mapping(http, gw, local, port, proto, *lease).await;
        if let Err(Refused {
            code: Some(725), ..
        }) = r
        {
            *lease = Duration::ZERO;
            r = add_mapping(http, gw, local, port, proto, *lease).await;
        }
        if let Err(e) = r {
            debug!(router = %gw.control, ?proto, "AddPortMapping: {e}");
            return false;
        }
    }
    true
}

fn client() -> anyhow::Result<reqwest::Client> {
    // The router is on our own network: a system proxy must not be asked for it.
    Ok(reqwest::Client::builder()
        .no_proxy()
        .timeout(HTTP_TIMEOUT)
        .build()?)
}

/// Searches for routers and reads their descriptions. Every port mapping service found
/// is listed, best first.
pub(crate) async fn find(http: &reqwest::Client, ssdp: SocketAddr) -> anyhow::Result<Vec<Gateway>> {
    let sock = tokio::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    for st in SERVICES {
        sock.send_to(search(st, ssdp).as_bytes(), ssdp)
            .await
            .with_context(|| format!("SSDP search to {ssdp}"))?;
    }
    let mut locations = Vec::new();
    let mut buf = [0u8; 2048];
    let until = tokio::time::Instant::now() + SEARCH_WAIT;
    while let Ok(r) = tokio::time::timeout_at(until, sock.recv_from(&mut buf)).await {
        let (len, from) = r?;
        match location(&buf[..len]) {
            Some(url) if !locations.contains(&url) => {
                trace!(%from, %url, "SSDP answer");
                locations.push(url);
            }
            _ => {}
        }
    }
    let mut gateways = Vec::new();
    for loc in locations {
        let desc = async {
            http.get(loc.clone())
                .send()
                .await?
                .error_for_status()?
                .text()
                .await
        };
        match desc.await {
            Ok(xml) => gateways.extend(services(&xml, &loc)),
            Err(e) => debug!(%loc, "UPnP description: {e:#}"),
        }
    }
    gateways.sort_by_key(|g| SERVICES.iter().position(|s| *s == g.service));
    gateways.dedup();
    Ok(gateways)
}

fn search(st: &str, ssdp: SocketAddr) -> String {
    format!(
        "M-SEARCH * HTTP/1.1\r\nHOST: {ssdp}\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {st}\r\n\r\n"
    )
}

/// The description URL in an SSDP answer.
fn location(answer: &[u8]) -> Option<Url> {
    let text = std::str::from_utf8(answer).ok()?;
    let mut lines = text.split("\r\n");
    if !lines.next()?.starts_with("HTTP/1.1 200") {
        return None;
    }
    lines
        .filter_map(|l| l.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("location"))
        .and_then(|(_, v)| Url::parse(v.trim()).ok())
        .filter(|u| u.scheme() == "http")
}

/// The port mapping services in a device description, with their control URLs made whole.
/// Devices nest (gateway, WAN device, WAN connection device); every `<service>` element is
/// looked at, wherever it is.
fn services(xml: &str, location: &Url) -> Vec<Gateway> {
    let base = element(xml, "URLBase")
        .and_then(|b| Url::parse(&unescape(b)).ok())
        .unwrap_or_else(|| location.clone());
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<service>") {
        rest = &rest[start + "<service>".len()..];
        let Some(end) = rest.find("</service>") else {
            break;
        };
        let block = &rest[..end];
        rest = &rest[end..];
        let (Some(st), Some(control)) =
            (element(block, "serviceType"), element(block, "controlURL"))
        else {
            continue;
        };
        let st = st.trim();
        if let Some(service) = SERVICES.iter().find(|s| **s == st)
            && let Ok(control) = base.join(unescape(control).trim())
        {
            out.push(Gateway {
                service: service.to_string(),
                control,
            });
        }
    }
    out
}

/// The text of the first `<name>…</name>` in `xml`.
fn element<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let start = xml.find(&open)? + open.len();
    let len = xml[start..].find(&format!("</{name}>"))?;
    Some(&xml[start..start + len])
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Our address on the router's network: the one the system would send from to reach it.
/// Nothing is sent; connecting a UDP socket only picks the route.
fn local_ip_towards(control: &Url) -> anyhow::Result<IpAddr> {
    let host: IpAddr = match control.host() {
        Some(url::Host::Ipv4(ip)) => ip.into(),
        Some(url::Host::Ipv6(ip)) => ip.into(),
        _ => bail!("router named by host name: {control}"),
    };
    let sock = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    sock.connect((host, control.port_or_known_default().unwrap_or(80)))?;
    Ok(sock.local_addr()?.ip())
}

/// A router's refusal; `code` is the UPnP error code when the reply carried one.
#[derive(Debug)]
pub(crate) struct Refused {
    pub code: Option<u32>,
    pub what: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.code {
            Some(c) => write!(f, "UPnP error {c}: {}", self.what),
            None => f.write_str(&self.what),
        }
    }
}

pub(crate) async fn add_mapping(
    http: &reqwest::Client,
    gw: &Gateway,
    local: IpAddr,
    port: u16,
    proto: Proto,
    lease: Duration,
) -> Result<(), Refused> {
    let body = format!(
        "<?xml version=\"1.0\"?>\r\n\
         <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
         <u:AddPortMapping xmlns:u=\"{service}\">\
         <NewRemoteHost></NewRemoteHost>\
         <NewExternalPort>{port}</NewExternalPort>\
         <NewProtocol>{proto}</NewProtocol>\
         <NewInternalPort>{port}</NewInternalPort>\
         <NewInternalClient>{local}</NewInternalClient>\
         <NewEnabled>1</NewEnabled>\
         <NewPortMappingDescription>{DESCRIPTION}</NewPortMappingDescription>\
         <NewLeaseDuration>{lease}</NewLeaseDuration>\
         </u:AddPortMapping></s:Body></s:Envelope>",
        service = gw.service,
        proto = proto.as_str(),
        lease = lease.as_secs(),
    );
    let reply = http
        .post(gw.control.clone())
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPAction", format!("\"{}#AddPortMapping\"", gw.service))
        .body(body)
        .send()
        .await
        .map_err(|e| Refused {
            code: None,
            what: format!("{e:#}"),
        })?;
    let status = reply.status();
    if status.is_success() {
        return Ok(());
    }
    let text = reply.text().await.unwrap_or_default();
    Err(Refused {
        code: element(&text, "errorCode").and_then(|c| c.trim().parse().ok()),
        what: element(&text, "errorDescription")
            .map(|d| d.trim().to_owned())
            .unwrap_or_else(|| status.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const DESC: &str = r#"<?xml version="1.0"?>
<root xmlns="urn:schemas-upnp-org:device-1-0">
 <device>
  <deviceType>urn:schemas-upnp-org:device:InternetGatewayDevice:1</deviceType>
  <friendlyName>Starfall Router</friendlyName>
  <serviceList><service>
   <serviceType>urn:schemas-upnp-org:service:Layer3Forwarding:1</serviceType>
   <controlURL>/l3f</controlURL>
  </service></serviceList>
  <deviceList><device>
   <deviceType>urn:schemas-upnp-org:device:WANDevice:1</deviceType>
   <deviceList><device>
    <deviceType>urn:schemas-upnp-org:device:WANConnectionDevice:1</deviceType>
    <serviceList><service>
     <serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType>
     <controlURL>/ctl/IPConn?a=1&amp;b=2</controlURL>
    </service></serviceList>
   </device></deviceList>
  </device></deviceList>
 </device>
</root>"#;

    #[test]
    fn reads_the_location_of_an_answer() {
        let a = b"HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=120\r\nST: x\r\nlocation: http://192.168.1.1:5000/rootDesc.xml\r\n\r\n";
        assert_eq!(
            location(a).unwrap().as_str(),
            "http://192.168.1.1:5000/rootDesc.xml"
        );
        assert!(location(b"NOTIFY * HTTP/1.1\r\nLOCATION: http://x/\r\n\r\n").is_none());
        assert!(location(b"HTTP/1.1 200 OK\r\nLOCATION: https://x/\r\n\r\n").is_none());
    }

    #[test]
    fn finds_the_nested_connection_service() {
        let loc = Url::parse("http://192.168.1.1:5000/rootDesc.xml").unwrap();
        let found = services(DESC, &loc);
        assert_eq!(
            found,
            vec![Gateway {
                service: SERVICES[1].into(),
                control: Url::parse("http://192.168.1.1:5000/ctl/IPConn?a=1&b=2").unwrap(),
            }]
        );
        // A URLBase wins over the description's own address.
        let based = DESC.replace("<device>", "<URLBase>http://10.0.0.1:80/</URLBase><device>");
        assert_eq!(
            services(&based, &loc)[0].control.as_str(),
            "http://10.0.0.1/ctl/IPConn?a=1&b=2"
        );
    }

    /// A router in a test: answers SSDP searches on a unicast port, serves [`DESC`] and
    /// takes `AddPortMapping`, refusing leases when `permanent_only`.
    struct FakeRouter {
        ssdp: SocketAddr,
        mapped: Arc<Mutex<Vec<String>>>,
    }

    async fn fake_router(permanent_only: bool) -> FakeRouter {
        let http = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let http_addr = http.local_addr().unwrap();
        let ssdp = tokio::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let ssdp_addr = ssdp.local_addr().unwrap();
        tokio::spawn(async move {
            let mut buf = [0u8; 1024];
            while let Ok((n, from)) = ssdp.recv_from(&mut buf).await {
                assert!(buf[..n].starts_with(b"M-SEARCH * HTTP/1.1\r\n"));
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nST: x\r\nLOCATION: http://{http_addr}/rootDesc.xml\r\n\r\n"
                );
                ssdp.send_to(answer.as_bytes(), from).await.unwrap();
            }
        });
        let mapped = Arc::new(Mutex::new(Vec::new()));
        let log = mapped.clone();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = http.accept().await.unwrap();
                let log = log.clone();
                tokio::spawn(async move {
                    let mut req = Vec::new();
                    let mut buf = [0u8; 4096];
                    // Read the head, then as much body as Content-Length says.
                    loop {
                        let n = s.read(&mut buf).await.unwrap();
                        req.extend_from_slice(&buf[..n]);
                        let text = String::from_utf8_lossy(&req);
                        if let Some(head_end) = text.find("\r\n\r\n") {
                            let len = text[..head_end]
                                .lines()
                                .find_map(|l| {
                                    l.to_ascii_lowercase()
                                        .strip_prefix("content-length:")
                                        .map(|v| v.trim().parse::<usize>().unwrap())
                                })
                                .unwrap_or(0);
                            if req.len() >= head_end + 4 + len {
                                break;
                            }
                        }
                        if n == 0 {
                            break;
                        }
                    }
                    let req = String::from_utf8(req).unwrap();
                    let (status, body) = if req.starts_with("GET /rootDesc.xml") {
                        ("200 OK", DESC.to_string())
                    } else if req.starts_with("POST /ctl/IPConn") {
                        let lease = element(&req, "NewLeaseDuration").unwrap().to_string();
                        if permanent_only && lease != "0" {
                            ("500 Internal Server Error", "<s:Envelope><s:Body><s:Fault><detail><UPnPError><errorCode>725</errorCode><errorDescription>OnlyPermanentLeasesSupported</errorDescription></UPnPError></detail></s:Fault></s:Body></s:Envelope>".to_string())
                        } else {
                            log.lock().unwrap().push(format!(
                                "{} {} -> {}:{} lease {lease}",
                                element(&req, "NewProtocol").unwrap(),
                                element(&req, "NewExternalPort").unwrap(),
                                element(&req, "NewInternalClient").unwrap(),
                                element(&req, "NewInternalPort").unwrap(),
                            ));
                            ("200 OK", String::new())
                        }
                    } else {
                        ("404 Not Found", String::new())
                    };
                    let reply = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    s.write_all(reply.as_bytes()).await.unwrap();
                });
            }
        });
        FakeRouter {
            ssdp: ssdp_addr,
            mapped,
        }
    }

    #[tokio::test]
    async fn maps_tcp_and_udp_on_a_router() {
        let router = fake_router(false).await;
        let mapping = tokio::spawn(keep_mapped_via(
            router.ssdp,
            51413,
            vec![Proto::Tcp, Proto::Udp],
        ));
        for _ in 0..100 {
            if router.mapped.lock().unwrap().len() >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        mapping.abort();
        assert_eq!(
            *router.mapped.lock().unwrap(),
            vec![
                "TCP 51413 -> 127.0.0.1:51413 lease 1200".to_string(),
                "UDP 51413 -> 127.0.0.1:51413 lease 1200".to_string(),
            ]
        );
    }

    #[tokio::test]
    async fn falls_back_to_a_permanent_mapping() {
        let router = fake_router(true).await;
        let http = client().unwrap();
        let gw = find(&http, router.ssdp).await.unwrap().remove(0);
        let mut lease = LEASE;
        assert!(
            map_all(
                &http,
                &gw,
                Ipv4Addr::LOCALHOST.into(),
                6881,
                &[Proto::Tcp],
                &mut lease
            )
            .await
        );
        assert_eq!(lease, Duration::ZERO);
        assert_eq!(
            *router.mapped.lock().unwrap(),
            vec!["TCP 6881 -> 127.0.0.1:6881 lease 0".to_string()]
        );
    }
}
