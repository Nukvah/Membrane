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

use super::fetch;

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
/// The longest description or reply read.
const MAX_REPLY: usize = 1 << 20;
/// Routers looked at.
const MAX_ANSWERS: usize = 16;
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
        .redirect(reqwest::redirect::Policy::none())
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
            Some(url)
                if locations.len() < MAX_ANSWERS
                    && !locations.contains(&url)
                    && on_our_network(&url, from.ip()) =>
            {
                trace!(%from, %url, "SSDP answer");
                locations.push(url);
            }
            _ => {}
        }
    }
    let mut gateways = Vec::new();
    for loc in locations {
        let desc = async {
            let reply = http.get(loc.clone()).send().await?.error_for_status()?;
            fetch::read(reply, MAX_REPLY).await
        };
        match desc.await {
            Ok(xml) => {
                let mut found = services(&String::from_utf8_lossy(&xml), &loc);
                found.retain(|g| g.control.host() == loc.host() || fetch::names_local(&g.control));
                gateways.extend(found);
            }
            Err(e) => debug!(%loc, "UPnP description: {e:#}"),
        }
    }
    gateways.sort_by_key(|g| SERVICES.iter().position(|s| *s == g.service));
    gateways.dedup();
    gateways.truncate(MAX_ANSWERS);
    Ok(gateways)
}

/// Anyone on the network can answer the search: only a router's own address, or another
/// one on the local network, is asked for the description.
fn on_our_network(url: &Url, from: IpAddr) -> bool {
    let its_own = match url.host() {
        Some(url::Host::Ipv4(ip)) => from == ip,
        Some(url::Host::Ipv6(ip)) => from == ip,
        _ => false,
    };
    its_own || fetch::names_local(url)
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

/// Sends one SOAP action to the router's connection service and returns the reply.
async fn soap(
    http: &reqwest::Client,
    gw: &Gateway,
    action: &str,
    args: &[(&str, String)],
) -> Result<String, Refused> {
    let mut inner = String::new();
    for (name, value) in args {
        inner.push_str(&format!("<{name}>{value}</{name}>"));
    }
    let body = format!(
        "<?xml version=\"1.0\"?>\r\n\
         <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
         <u:{action} xmlns:u=\"{service}\">{inner}</u:{action}></s:Body></s:Envelope>",
        service = gw.service,
    );
    let refused = |e: anyhow::Error| Refused {
        code: None,
        what: format!("{e:#}"),
    };
    let reply = http
        .post(gw.control.clone())
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPAction", format!("\"{}#{action}\"", gw.service))
        .body(body)
        .send()
        .await
        .map_err(|e| refused(e.into()))?;
    let status = reply.status();
    let text = fetch::read(reply, MAX_REPLY).await.map_err(refused)?;
    let text = String::from_utf8_lossy(&text).into_owned();
    if status.is_success() {
        return Ok(text);
    }
    Err(Refused {
        code: element(&text, "errorCode").and_then(|c| c.trim().parse().ok()),
        what: element(&text, "errorDescription")
            .map(|d| d.trim().to_owned())
            .unwrap_or_else(|| status.to_string()),
    })
}

pub(crate) async fn add_mapping(
    http: &reqwest::Client,
    gw: &Gateway,
    local: IpAddr,
    port: u16,
    proto: Proto,
    lease: Duration,
) -> Result<(), Refused> {
    let args = [
        ("NewRemoteHost", String::new()),
        ("NewExternalPort", port.to_string()),
        ("NewProtocol", proto.as_str().into()),
        ("NewInternalPort", port.to_string()),
        ("NewInternalClient", local.to_string()),
        ("NewEnabled", "1".into()),
        ("NewPortMappingDescription", DESCRIPTION.into()),
        ("NewLeaseDuration", lease.as_secs().to_string()),
    ];
    soap(http, gw, "AddPortMapping", &args).await.map(|_| ())
}

async fn delete_mapping(
    http: &reqwest::Client,
    gw: &Gateway,
    port: u16,
    proto: Proto,
) -> Result<(), Refused> {
    let args = [
        ("NewRemoteHost", String::new()),
        ("NewExternalPort", port.to_string()),
        ("NewProtocol", proto.as_str().into()),
    ];
    soap(http, gw, "DeletePortMapping", &args).await.map(|_| ())
}

/// Where the router says a mapped port goes: `(internal address, internal port)`.
async fn mapped_to(
    http: &reqwest::Client,
    gw: &Gateway,
    port: u16,
    proto: Proto,
) -> Result<(String, String), Refused> {
    let args = [
        ("NewRemoteHost", String::new()),
        ("NewExternalPort", port.to_string()),
        ("NewProtocol", proto.as_str().into()),
    ];
    let reply = soap(http, gw, "GetSpecificPortMappingEntry", &args).await?;
    let field = |name| element(&reply, name).unwrap_or("").trim().to_owned();
    Ok((field("NewInternalClient"), field("NewInternalPort")))
}

async fn external_ip(http: &reqwest::Client, gw: &Gateway) -> Result<String, Refused> {
    let reply = soap(http, gw, "GetExternalIPAddress", &[]).await?;
    Ok(element(&reply, "NewExternalIPAddress")
        .unwrap_or("")
        .trim()
        .to_owned())
}

/// Whether an address the router calls its outside one is really on the internet. A
/// shared (CGNAT, 100.64.0.0/10) or private one means the provider puts another router in
/// front: a mapping on ours then reaches nobody outside.
pub fn reachable_from_internet(ip: &str) -> Option<bool> {
    let ip: Ipv4Addr = ip.parse().ok()?;
    let [a, b, ..] = ip.octets();
    let shared = a == 100 && (64..128).contains(&b);
    Some(
        !(shared
            || ip.is_private()
            || ip.is_loopback()
            || ip.is_link_local()
            || ip.is_unspecified()),
    )
}

/// Tries UPnP once on the real network and says what happened at each step, for a person
/// to read: the routers found, our address, the router's outside address, a mapping of
/// `port` for `protos` made, read back and removed again.
pub async fn check(port: u16, protos: &[Proto]) -> Vec<String> {
    check_via(SSDP, port, protos).await
}

pub(crate) async fn check_via(ssdp: SocketAddr, port: u16, protos: &[Proto]) -> Vec<String> {
    let mut out = Vec::new();
    let http = match client() {
        Ok(c) => c,
        Err(e) => return vec![format!("no HTTP client: {e:#}")],
    };
    let gateways = match find(&http, ssdp).await {
        Ok(g) => g,
        Err(e) => return vec![format!("search failed: {e:#}")],
    };
    if gateways.is_empty() {
        out.push(format!(
            "no router answered the UPnP search in {}s: UPnP is off on the router, or blocked",
            SEARCH_WAIT.as_secs()
        ));
        return out;
    }
    for gw in &gateways {
        out.push(format!("router: {} ({})", gw.control, gw.service));
    }
    let gw = &gateways[0];
    let local = match local_ip_towards(&gw.control) {
        Ok(ip) => ip,
        Err(e) => {
            out.push(format!(
                "our address on the router's network: unknown ({e:#})"
            ));
            return out;
        }
    };
    out.push(format!("our address on the router's network: {local}"));
    match external_ip(&http, gw).await {
        Ok(ip) => {
            let verdict = match reachable_from_internet(&ip) {
                Some(true) => "a public address: peers outside can reach a mapped port",
                Some(false) => {
                    "NOT public (shared or private): the provider has its own router in front, \
                     so a mapping here reaches nobody outside"
                }
                None => "not an IPv4 address",
            };
            out.push(format!("router's outside address: {ip}, {verdict}"));
        }
        Err(e) => out.push(format!("router's outside address: not given ({e})")),
    }
    for &proto in protos {
        let name = proto.as_str();
        let mut lease = Duration::from_secs(120);
        let mut added = add_mapping(&http, gw, local, port, proto, lease).await;
        if let Err(Refused {
            code: Some(725), ..
        }) = added
        {
            lease = Duration::ZERO;
            added = add_mapping(&http, gw, local, port, proto, lease).await;
        }
        match added {
            Ok(()) => out.push(format!(
                "map {name} {port}: done (lease {} s)",
                lease.as_secs()
            )),
            Err(e) => {
                out.push(format!("map {name} {port}: refused ({e})"));
                continue;
            }
        }
        match mapped_to(&http, gw, port, proto).await {
            Ok((ip, p)) => out.push(format!("read back {name} {port}: goes to {ip}:{p}")),
            Err(e) => out.push(format!("read back {name} {port}: not readable ({e})")),
        }
        match delete_mapping(&http, gw, port, proto).await {
            Ok(()) => out.push(format!("remove {name} {port}: done")),
            Err(e) => out.push(format!(
                "remove {name} {port}: refused ({e}); it runs out by itself"
            )),
        }
    }
    out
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
    fn only_local_addresses_are_asked() {
        let ok = |u: &str| on_our_network(&Url::parse(u).unwrap(), [203, 0, 113, 1].into());
        assert!(ok("http://192.168.1.1:5000/rootDesc.xml"));
        // A provider's router with a public address.
        assert!(ok("http://203.0.113.1/desc.xml"));
        assert!(!ok("http://198.51.100.7/desc.xml"));
        assert!(!ok("http://tracker.example/desc.xml"));
    }

    #[tokio::test]
    async fn an_endless_description_is_given_up() {
        let http = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let at = http.local_addr().unwrap();
        let sent = tokio::spawn(async move {
            let (mut s, _) = http.accept().await.unwrap();
            s.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
            let mut sent = 0;
            while s.write_all(&[b'x'; 65536]).await.is_ok() {
                sent += 65536;
            }
            sent
        });
        let ssdp = tokio::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let ssdp_addr = ssdp.local_addr().unwrap();
        tokio::spawn(async move {
            let (_, from) = ssdp.recv_from(&mut [0; 1024]).await.unwrap();
            let answer = format!("HTTP/1.1 200 OK\r\nLOCATION: http://{at}/\r\n\r\n");
            ssdp.send_to(answer.as_bytes(), from).await.unwrap();
            std::future::pending::<()>().await;
        });
        assert!(
            find(&client().unwrap(), ssdp_addr)
                .await
                .unwrap()
                .is_empty()
        );
        // What was read, and what fits in the sockets' buffers.
        assert!(sent.await.unwrap() < 32 << 20);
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
                    } else if req.contains("#GetExternalIPAddress") {
                        ("200 OK", "<s:Envelope><s:Body><u:GetExternalIPAddressResponse><NewExternalIPAddress>100.72.1.2</NewExternalIPAddress></u:GetExternalIPAddressResponse></s:Body></s:Envelope>".to_string())
                    } else if req.contains("#GetSpecificPortMappingEntry") {
                        ("200 OK", "<s:Envelope><s:Body><u:GetSpecificPortMappingEntryResponse><NewInternalPort>51413</NewInternalPort><NewInternalClient>127.0.0.1</NewInternalClient></u:GetSpecificPortMappingEntryResponse></s:Body></s:Envelope>".to_string())
                    } else if req.contains("#DeletePortMapping") {
                        log.lock().unwrap().push(format!(
                            "delete {} {}",
                            element(&req, "NewProtocol").unwrap(),
                            element(&req, "NewExternalPort").unwrap(),
                        ));
                        ("200 OK", String::new())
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

    #[tokio::test]
    async fn check_reports_each_step_and_cleans_up() {
        let router = fake_router(false).await;
        let report = check_via(router.ssdp, 51413, &[Proto::Tcp]).await;
        let text = report.join("\n");
        assert!(
            text.contains("our address on the router's network: 127.0.0.1"),
            "{text}"
        );
        assert!(text.contains("100.72.1.2, NOT public"), "{text}");
        assert!(text.contains("map TCP 51413: done (lease 120 s)"), "{text}");
        assert!(
            text.contains("read back TCP 51413: goes to 127.0.0.1:51413"),
            "{text}"
        );
        assert!(text.contains("remove TCP 51413: done"), "{text}");
        assert_eq!(
            *router.mapped.lock().unwrap(),
            vec![
                "TCP 51413 -> 127.0.0.1:51413 lease 120".to_string(),
                "delete TCP 51413".to_string()
            ]
        );
    }

    #[test]
    fn tells_public_from_shared_addresses() {
        assert_eq!(reachable_from_internet("203.0.113.7"), Some(true));
        assert_eq!(reachable_from_internet("100.64.0.1"), Some(false));
        assert_eq!(reachable_from_internet("100.127.255.1"), Some(false));
        assert_eq!(reachable_from_internet("100.128.0.1"), Some(true));
        assert_eq!(reachable_from_internet("192.168.0.2"), Some(false));
        assert_eq!(reachable_from_internet("10.1.1.1"), Some(false));
        assert_eq!(reachable_from_internet(""), None);
    }
}
