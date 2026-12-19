//! HTTP announces (BEP 3, compact peers from BEP 23 and BEP 7), from librqbit's
//! `tracker_comms_http.rs`: the request's query string and the tracker's bencoded answer.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use crate::meta::Id20;

use crate::bencode::{self, Value};

#[derive(Clone, Copy)]
pub enum TrackerRequestEvent {
    Started,
    Stopped,
    Completed,
}

pub struct TrackerRequest<'a> {
    pub info_hash: &'a Id20,
    pub peer_id: &'a Id20,
    pub event: Option<TrackerRequestEvent>,
    pub port: u16,
    pub uploaded: u64,
    pub downloaded: u64,
    pub left: u64,
    pub compact: bool,
    pub no_peer_id: bool,

    pub ip: Option<IpAddr>,
    pub numwant: Option<usize>,
    pub key: Option<u32>,
    pub trackerid: Option<&'a str>,
}

/// What a tracker answered.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TrackerResponse {
    pub interval: u64,
    pub min_interval: Option<u64>,
    pub complete: u64,
    pub incomplete: u64,
    pub peers: Vec<SocketAddr>,
    /// Where the tracker sees us (BEP 24).
    pub external_ip: Option<IpAddr>,
}

/// When a tracker that refused us wants to be asked again (BEP 31).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryIn {
    Minutes(u64),
    Never,
}

/// A tracker's "failure reason", and its "retry in" if it gave one (BEP 31).
#[derive(Debug, thiserror::Error)]
#[error("tracker returned failure. Failure reason: {reason}")]
pub struct TrackerFailure {
    pub reason: String,
    pub retry_in: Option<RetryIn>,
}

/// Reads a tracker's answer: peers in compact form (BEP 23, and BEP 7 for IPv6) or as a list
/// of dictionaries. A "failure reason" becomes the error, a [`TrackerFailure`]. Bytes after
/// the answer are ignored, as some trackers add them.
pub fn parse_response(b: &[u8]) -> anyhow::Result<TrackerResponse> {
    let (v, _) = bencode::decode_prefix(b)?;
    if let Some(reason) = v.bytes_of("failure reason") {
        let retry_in = match v.get("retry in") {
            Some(Value::Bytes(b"never")) => Some(RetryIn::Never),
            Some(Value::Int(n)) => u64::try_from(*n).ok().map(RetryIn::Minutes),
            _ => None,
        };
        return Err(TrackerFailure {
            reason: String::from_utf8_lossy(reason).into_owned(),
            retry_in,
        }
        .into());
    }
    let num = |k| v.int_of::<u64>(k);
    let mut peers = Vec::new();
    for (key, ip_len) in [("peers", 4), ("peers6", 16)] {
        match v.get(key) {
            Some(Value::Bytes(b)) => peers.extend(compact(b, ip_len)),
            Some(Value::List(l)) => peers.extend(l.iter().filter_map(dict_peer)),
            _ => {}
        }
    }
    Ok(TrackerResponse {
        interval: num("interval")
            .ok_or_else(|| anyhow::anyhow!("tracker answer without an interval"))?,
        min_interval: num("min interval"),
        complete: num("complete").unwrap_or(0),
        incomplete: num("incomplete").unwrap_or(0),
        peers,
        external_ip: v.bytes_of("external ip").and_then(ip_of),
    })
}

/// An address in 4 or 16 bytes.
pub(super) fn ip_of(b: &[u8]) -> Option<IpAddr> {
    match b.len() {
        4 => Some(IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(b).ok()?))),
        16 => Some(IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(b).ok()?))),
        _ => None,
    }
}

/// The scrape URL of an announce URL (BEP 48): its last path part "announce…" turned into
/// "scrape…". `None` if the last part doesn't start with "announce" (it can't be scraped).
pub fn scrape_url(announce: &url::Url) -> Option<url::Url> {
    let path = announce.path();
    let i = path.rfind('/')?;
    let rest = path[i + 1..].strip_prefix("announce")?;
    let mut url = announce.clone();
    url.set_path(&format!("{}scrape{rest}", &path[..=i]));
    Some(url)
}

/// The scrape request's query: one info_hash per torrent, after the URL's own query.
pub fn scrape_query(url: &url::Url, hashes: &[Id20]) -> String {
    let mut q: Vec<String> = hashes
        .iter()
        .map(|h| format!("info_hash={}", urlencoding::encode_binary(&h.0)))
        .collect();
    if let Some(own) = url.query() {
        q.push(own.to_owned());
    }
    q.join("&")
}

/// Reads a scrape answer: `files`, by 20-byte info hash, each with complete, downloaded and
/// incomplete (BEP 48).
pub fn parse_scrape(b: &[u8]) -> anyhow::Result<Vec<(Id20, super::ScrapeCounts)>> {
    let (v, _) = bencode::decode_prefix(b)?;
    if let Some(reason) = v.bytes_of("failure reason") {
        anyhow::bail!(
            "tracker returned failure. Failure reason: {}",
            String::from_utf8_lossy(reason)
        );
    }
    let Some(Value::Dict(files)) = v.get("files") else {
        anyhow::bail!("scrape answer without files");
    };
    let n = |v: &Value<'_>, k| {
        v.int_of::<u64>(k)
            .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX))
    };
    Ok(files
        .iter()
        .filter_map(|(hash, v)| {
            let hash = Id20::new(<[u8; 20]>::try_from(*hash).ok()?);
            Some((
                hash,
                super::ScrapeCounts {
                    seeders: n(v, "complete"),
                    completed: n(v, "downloaded"),
                    leechers: n(v, "incomplete"),
                },
            ))
        })
        .collect())
}

/// Compact peers: an address of `ip_len` bytes and a port, back to back.
fn compact(b: &[u8], ip_len: usize) -> impl Iterator<Item = SocketAddr> + '_ {
    b.chunks_exact(ip_len + 2).map(move |c| {
        let port = u16::from_be_bytes([c[ip_len], c[ip_len + 1]]);
        let ip = match ip_len {
            4 => IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(&c[..4]).unwrap())),
            _ => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(&c[..16]).unwrap())),
        };
        SocketAddr::new(ip, port)
    })
}

/// `{"ip": "…", "port": …}`, the original form.
fn dict_peer(v: &Value<'_>) -> Option<SocketAddr> {
    let ip: IpAddr = v.get("ip")?.str()?.parse().ok()?;
    Some(SocketAddr::new(ip, v.int_of("port")?))
}

impl TrackerRequest<'_> {
    pub fn as_querystring(&self) -> String {
        use std::fmt::Write;
        use urlencoding as u;
        let mut s = String::new();
        s.push_str("info_hash=");
        s.push_str(u::encode_binary(&self.info_hash.0).as_ref());
        s.push_str("&peer_id=");
        s.push_str(u::encode_binary(&self.peer_id.0).as_ref());
        if let Some(event) = self.event {
            write!(
                s,
                "&event={}",
                match event {
                    TrackerRequestEvent::Started => "started",
                    TrackerRequestEvent::Stopped => "stopped",
                    TrackerRequestEvent::Completed => "completed",
                }
            )
            .unwrap();
        }
        write!(s, "&port={}", self.port).unwrap();
        write!(s, "&uploaded={}", self.uploaded).unwrap();
        write!(s, "&downloaded={}", self.downloaded).unwrap();
        write!(s, "&left={}", self.left).unwrap();
        write!(s, "&compact={}", if self.compact { 1 } else { 0 }).unwrap();
        write!(s, "&no_peer_id={}", if self.no_peer_id { 1 } else { 0 }).unwrap();
        if let Some(ip) = &self.ip {
            write!(s, "&ip={ip}").unwrap();
        }
        if let Some(numwant) = &self.numwant {
            write!(s, "&numwant={numwant}").unwrap();
        }
        if let Some(key) = &self.key {
            write!(s, "&key={key}").unwrap();
        }
        if let Some(trackerid) = &self.trackerid {
            write!(s, "&trackerid={trackerid}").unwrap();
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_serialize() {
        let info_hash = Id20::new([
            1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20,
        ]);
        let peer_id = info_hash;
        let request = TrackerRequest {
            info_hash: &info_hash,
            peer_id: &peer_id,
            port: 6881,
            uploaded: 0,
            downloaded: 0,
            left: 1024 * 1024,
            compact: true,
            no_peer_id: false,
            event: Some(TrackerRequestEvent::Started),
            ip: Some("127.0.0.1".parse().unwrap()),
            numwant: None,
            key: None,
            trackerid: None,
        };
        assert_eq!(
            request.as_querystring(),
            "info_hash=%01%02%03%04%05%06%07%08%09%0A%0B%0C%0D%0E%0F%10%11%12%13%14\
             &peer_id=%01%02%03%04%05%06%07%08%09%0A%0B%0C%0D%0E%0F%10%11%12%13%14\
             &event=started&port=6881&uploaded=0&downloaded=0&left=1048576\
             &compact=1&no_peer_id=0&ip=127.0.0.1"
        );
    }

    #[test]
    fn compact_peers() {
        let data = b"d8:intervali1800e5:peers6:iiiipp6:peers618:iiiiiiiiiiiiiiiippe";
        let response = parse_response(data).unwrap();
        assert_eq!(response.interval, 1800);
        assert_eq!(
            response.peers,
            vec![
                "105.105.105.105:28784".parse::<SocketAddr>().unwrap(),
                "[6969:6969:6969:6969:6969:6969:6969:6969]:28784"
                    .parse()
                    .unwrap()
            ]
        );
    }

    #[test]
    fn dictionary_peers_and_counts() {
        let data = b"d8:completei5e10:incompletei7e8:intervali900e12:min intervali60e5:peersld2:ip9:127.0.0.14:porti100eed2:ip39:6969:6969:6969:6969:6969:6969:6969:69694:porti101eeeeTRAILING";
        let r = parse_response(data).unwrap();
        assert_eq!(
            (r.complete, r.incomplete, r.interval, r.min_interval),
            (5, 7, 900, Some(60))
        );
        assert_eq!(
            r.peers,
            vec![
                "127.0.0.1:100".parse::<SocketAddr>().unwrap(),
                "[6969:6969:6969:6969:6969:6969:6969:6969]:101"
                    .parse()
                    .unwrap()
            ]
        );
    }

    #[test]
    fn failure_reason_is_the_error() {
        let e = parse_response(b"d14:failure reason11:not allowede").unwrap_err();
        assert!(e.to_string().contains("not allowed"), "{e}");
        assert!(parse_response(b"d5:peers0:e").is_err());
    }

    #[test]
    fn scrape_urls() {
        let s = |u: &str| scrape_url(&url::Url::parse(u).unwrap()).map(|u| u.to_string());
        assert_eq!(
            s("http://t.test/announce").as_deref(),
            Some("http://t.test/scrape")
        );
        assert_eq!(
            s("http://t.test/x/announce.php?k=1").as_deref(),
            Some("http://t.test/x/scrape.php?k=1")
        );
        assert_eq!(s("http://t.test/a"), None);
        assert_eq!(s("http://t.test/announce/x"), None);
    }

    #[test]
    fn scrape_answer() {
        let mut b = b"d5:filesd20:".to_vec();
        b.extend_from_slice(&[7u8; 20]);
        b.extend_from_slice(b"d8:completei5e10:downloadedi50e10:incompletei10eeee");
        let r = parse_scrape(&b).unwrap();
        assert_eq!(
            r,
            [(
                Id20::new([7; 20]),
                crate::tracker::ScrapeCounts {
                    seeders: 5,
                    completed: 50,
                    leechers: 10
                }
            )]
        );
        let url = url::Url::parse("http://t.test/scrape?k=1").unwrap();
        assert_eq!(
            scrape_query(&url, &[Id20::new([0x41; 20])]),
            format!("info_hash={}&k=1", "A".repeat(20))
        );
    }

    #[test]
    fn retry_in_and_external_ip() {
        let retry = |b: &[u8]| {
            parse_response(b)
                .unwrap_err()
                .downcast::<TrackerFailure>()
                .unwrap()
                .retry_in
        };
        assert_eq!(
            retry(b"d14:failure reason4:busy8:retry ini30ee"),
            Some(RetryIn::Minutes(30))
        );
        assert_eq!(
            retry(b"d14:failure reason4:gone8:retry in5:nevere"),
            Some(RetryIn::Never)
        );
        assert_eq!(retry(b"d14:failure reason4:busye"), None);
        let r = parse_response(b"d11:external ip4:\x01\x02\x03\x048:intervali60ee").unwrap();
        assert_eq!(r.external_ip, Some("1.2.3.4".parse().unwrap()));
    }
}
