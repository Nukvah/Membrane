//! HTTP trackers: the announce URL (BEP 3), the bencoded answer with compact peers (BEP 23,
//! BEP 7 for IPv6) or a list of dictionaries, "retry in" (BEP 31), "external ip" (BEP 24),
//! and scrapes (BEP 48).

use std::fmt::Write;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use url::Url;

use super::ScrapeCounts;
use super::announce::{Answer, Event, MAX_PEERS, Request};
use crate::bencode::{self, Value};
use crate::meta::Id20;

/// When a tracker that refused us wants to be asked again (BEP 31).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryIn {
    Minutes(u64),
    Never,
}

/// A tracker's "failure reason", and its "retry in" if it gave one (BEP 31).
#[derive(Debug, thiserror::Error)]
#[error("tracker refused: {reason}")]
pub struct Refused {
    pub reason: String,
    pub retry_in: Option<RetryIn>,
}

/// The tracker URL with the announce's query in front of the URL's own query, which some
/// trackers use for a passkey.
pub fn announce_url(tracker: &Url, r: &Request) -> Url {
    let bin = |b: &[u8]| urlencoding::encode_binary(b).into_owned();
    let mut q = format!(
        "info_hash={}&peer_id={}&port={}&uploaded={}&downloaded={}&left={}&compact=1&key={}",
        bin(&r.info_hash.0),
        bin(&r.peer_id.0),
        r.port,
        r.uploaded,
        r.downloaded,
        r.left,
        r.key,
    );
    let event = match r.event {
        Event::None => None,
        Event::Started => Some("started"),
        Event::Completed => Some("completed"),
        Event::Stopped => Some("stopped"),
    };
    if let Some(e) = event {
        let _ = write!(q, "&event={e}");
    }
    if let Some(own) = tracker.query() {
        let _ = write!(q, "&{own}");
    }
    let mut url = tracker.clone();
    url.set_query(Some(&q));
    url
}

/// Reads an announce answer. A "failure reason" is the error, as [`Refused`]. Bytes after
/// the answer are ignored, as some trackers send some.
pub fn parse_answer(b: &[u8]) -> anyhow::Result<Answer> {
    let (v, _) = bencode::decode_prefix(b)?;
    if let Some(reason) = v.bytes_of("failure reason") {
        let retry_in = match v.get("retry in") {
            Some(Value::Bytes(b"never")) => Some(RetryIn::Never),
            Some(Value::Int(n)) => u64::try_from(*n).ok().map(RetryIn::Minutes),
            _ => None,
        };
        return Err(Refused {
            reason: refusal(reason),
            retry_in,
        }
        .into());
    }
    let interval = v
        .int_of::<u64>("interval")
        .ok_or_else(|| anyhow::anyhow!("tracker answer without an interval"))?;
    // "min interval" only limits announces we ask for early; it never shortens "interval".
    let interval = interval.max(v.int_of::<u64>("min interval").unwrap_or(0));
    let count = |k| v.int_of::<u64>(k).map_or(0, saturate);
    let mut peers = Vec::new();
    for (key, ip_len) in [("peers", 4), ("peers6", 16)] {
        match v.get(key) {
            Some(Value::Bytes(b)) => peers.extend(compact_peers(b, ip_len)),
            Some(Value::List(l)) => peers.extend(l.iter().filter_map(dict_peer)),
            _ => {}
        }
    }
    peers.truncate(MAX_PEERS);
    Ok(Answer {
        interval,
        seeders: count("complete"),
        leechers: count("incomplete"),
        peers,
        external_ip: v.bytes_of("external ip").and_then(ip_from_bytes),
    })
}

/// Why a tracker refused us, as it is shown on the Trackers page: at most 300 characters.
pub(super) fn refusal(reason: &[u8]) -> String {
    let start = &reason[..reason.len().min(4 * 300)];
    String::from_utf8_lossy(start).chars().take(300).collect()
}

fn saturate(n: u64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// An address in 4 or 16 bytes.
pub(super) fn ip_from_bytes(b: &[u8]) -> Option<IpAddr> {
    if let Ok(v4) = <[u8; 4]>::try_from(b) {
        return Some(Ipv4Addr::from(v4).into());
    }
    <[u8; 16]>::try_from(b)
        .ok()
        .map(|v6| Ipv6Addr::from(v6).into())
}

/// Addresses of `ip_len` bytes, each followed by a port; a cut-off last one is dropped.
pub(super) fn compact_peers(b: &[u8], ip_len: usize) -> impl Iterator<Item = SocketAddr> + '_ {
    b.chunks_exact(ip_len + 2).filter_map(move |c| {
        let ip = ip_from_bytes(&c[..ip_len])?;
        Some(SocketAddr::new(
            ip,
            u16::from_be_bytes([c[ip_len], c[ip_len + 1]]),
        ))
    })
}

/// `{"ip": "…", "port": …}`, the original form.
fn dict_peer(v: &Value<'_>) -> Option<SocketAddr> {
    let ip: IpAddr = v.get("ip")?.str()?.parse().ok()?;
    Some(SocketAddr::new(ip, v.int_of("port")?))
}

/// The scrape URL of an announce URL (BEP 48): its last path part "announce…" turned into
/// "scrape…". `None` if the last part doesn't start with "announce" (it can't be scraped).
pub fn scrape_url(announce: &Url) -> Option<Url> {
    let path = announce.path();
    let i = path.rfind('/')?;
    let rest = path[i + 1..].strip_prefix("announce")?;
    let mut url = announce.clone();
    url.set_path(&format!("{}scrape{rest}", &path[..=i]));
    Some(url)
}

/// The scrape URL asking for `hashes`, its own query kept after them.
pub fn scrape_request(scrape: &Url, hashes: &[Id20]) -> Url {
    let mut q: Vec<String> = hashes
        .iter()
        .map(|h| format!("info_hash={}", urlencoding::encode_binary(&h.0)))
        .collect();
    if let Some(own) = scrape.query() {
        q.push(own.to_owned());
    }
    let mut url = scrape.clone();
    url.set_query(Some(&q.join("&")));
    url
}

/// Reads a scrape answer: `files`, by 20-byte info hash, each with complete, downloaded and
/// incomplete (BEP 48).
pub fn parse_scrape(b: &[u8]) -> anyhow::Result<Vec<(Id20, ScrapeCounts)>> {
    let (v, _) = bencode::decode_prefix(b)?;
    if let Some(reason) = v.bytes_of("failure reason") {
        anyhow::bail!("tracker refused: {}", refusal(reason));
    }
    let Some(Value::Dict(files)) = v.get("files") else {
        anyhow::bail!("scrape answer without files");
    };
    let n = |v: &Value<'_>, k| v.int_of::<u64>(k).map_or(0, saturate);
    Ok(files
        .iter()
        .filter_map(|(hash, v)| {
            let hash = Id20::new(<[u8; 20]>::try_from(*hash).ok()?);
            let counts = ScrapeCounts {
                seeders: n(v, "complete"),
                completed: n(v, "downloaded"),
                leechers: n(v, "incomplete"),
            };
            Some((hash, counts))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(event: Event) -> Request {
        let id: [u8; 20] = std::array::from_fn(|i| i as u8 + 1);
        Request {
            info_hash: Id20::new(id),
            peer_id: Id20::new(id),
            port: 6881,
            uploaded: 0,
            downloaded: 0,
            left: 1024 * 1024,
            event,
            key: 7,
        }
    }

    #[test]
    fn announce_query() {
        let tracker = Url::parse("http://t.test/announce").unwrap();
        let hex = "%01%02%03%04%05%06%07%08%09%0A%0B%0C%0D%0E%0F%10%11%12%13%14";
        assert_eq!(
            announce_url(&tracker, &request(Event::Started)).query(),
            Some(
                format!(
                    "info_hash={hex}&peer_id={hex}&port=6881&uploaded=0&downloaded=0\
                     &left=1048576&compact=1&key=7&event=started"
                )
                .as_str()
            )
        );
        // The tracker's own query goes last; no event, no "event".
        let passkey = Url::parse("http://t.test/announce?pk=abc").unwrap();
        let q = announce_url(&passkey, &request(Event::None));
        assert!(q.query().unwrap().ends_with("&key=7&pk=abc"), "{q}");
        assert_eq!(q.path(), "/announce");
    }

    #[test]
    fn compact_peers_v4_and_v6() {
        let data = b"d8:intervali1800e5:peers6:iiiipp6:peers618:iiiiiiiiiiiiiiiippe";
        let a = parse_answer(data).unwrap();
        assert_eq!(a.interval, 1800);
        assert_eq!(
            a.peers,
            [
                "105.105.105.105:28784".parse::<SocketAddr>().unwrap(),
                "[6969:6969:6969:6969:6969:6969:6969:6969]:28784"
                    .parse()
                    .unwrap()
            ]
        );
        // A cut-off peer at the end is dropped.
        let a = parse_answer(b"d8:intervali60e5:peers8:iiiippiie").unwrap();
        assert_eq!(a.peers.len(), 1);
    }

    #[test]
    fn dictionary_peers_counts_and_min_interval() {
        let data = b"d8:completei5e10:incompletei7e8:intervali900e12:min intervali60e5:peersld2:ip9:127.0.0.14:porti100eed2:ip39:6969:6969:6969:6969:6969:6969:6969:69694:porti101eeeeTRAILING";
        let a = parse_answer(data).unwrap();
        assert_eq!((a.seeders, a.leechers, a.interval), (5, 7, 900));
        assert_eq!(
            a.peers,
            [
                "127.0.0.1:100".parse::<SocketAddr>().unwrap(),
                "[6969:6969:6969:6969:6969:6969:6969:6969]:101"
                    .parse()
                    .unwrap()
            ]
        );
        // A "min interval" longer than "interval" wins.
        let a = parse_answer(b"d8:intervali30e12:min intervali120ee").unwrap();
        assert_eq!(a.interval, 120);
    }

    #[test]
    fn failure_reason_and_retry_in() {
        let refused = |b: &[u8]| parse_answer(b).unwrap_err().downcast::<Refused>().unwrap();
        let r = refused(b"d14:failure reason11:not allowede");
        assert_eq!((r.reason.as_str(), r.retry_in), ("not allowed", None));
        assert_eq!(
            refused(b"d14:failure reason4:busy8:retry ini30ee").retry_in,
            Some(RetryIn::Minutes(30))
        );
        assert_eq!(
            refused(b"d14:failure reason4:gone8:retry in5:nevere").retry_in,
            Some(RetryIn::Never)
        );
        assert!(parse_answer(b"d5:peers0:e").is_err(), "no interval");
    }

    #[test]
    fn external_ip() {
        let a = parse_answer(b"d11:external ip4:\x01\x02\x03\x048:intervali60ee").unwrap();
        assert_eq!(a.external_ip, Some("1.2.3.4".parse().unwrap()));
    }

    #[test]
    fn scrape_urls() {
        let s = |u: &str| scrape_url(&Url::parse(u).unwrap()).map(|u| u.to_string());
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
        let counts = ScrapeCounts {
            seeders: 5,
            completed: 50,
            leechers: 10,
        };
        assert_eq!(parse_scrape(&b).unwrap(), [(Id20::new([7; 20]), counts)]);
        let url = Url::parse("http://t.test/scrape?k=1").unwrap();
        assert_eq!(
            scrape_request(&url, &[Id20::new([0x41; 20])]).query(),
            Some(format!("info_hash={}&k=1", "A".repeat(20)).as_str())
        );
    }
}
