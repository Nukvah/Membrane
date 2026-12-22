//! UDP trackers (BEP 15). Every torrent of a session asks through one socket; a task reads
//! it and hands each reply to the request with the same transaction id. A tracker's
//! connection id is reused for a minute. The tracker URL's path and query go along as URL
//! data (BEP 41). A request with no reply is sent again, twice, waiting longer each time.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use parking_lot::Mutex;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use tracing::{debug, debug_span, trace};

use super::ScrapeCounts;
use super::announce::{Answer, Event, MAX_PEERS, Request};
use super::http::{compact_peers, refusal};
use crate::meta::Id20;
use crate::net::socket::UdpSocket;
use crate::tasks::spawn_until;

/// Torrents one scrape asks for at most (BEP 15).
pub(super) const MAX_SCRAPE: usize = 74;

/// What a connect request carries in place of a connection id.
const PROTOCOL_ID: u64 = 0x417_2710_1980;

const CONNECT: u32 = 0;
const ANNOUNCE: u32 = 1;
const SCRAPE: u32 = 2;
const ERROR: u32 = 3;

/// How long a connection id may be used (BEP 15).
const CONNECTION_ID_LIFE: Duration = Duration::from_secs(60);

/// A request is sent this many times, waiting this long for each reply. BEP 15 asks for
/// 15 s doubling, far too slow for one lost packet on a working tracker.
const ATTEMPTS: [Duration; 3] = [
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(12),
];

/// URL data longer than this is cut, so the announce stays one small datagram.
const MAX_URL_DATA: usize = 512;
const OPTION_END: u8 = 0;
const OPTION_URL_DATA: u8 = 2;

/// The URL data of a tracker URL (BEP 41): its path and query, none for a bare "/".
pub(super) fn url_data(url: &url::Url) -> Vec<u8> {
    let mut s = url.path().to_owned();
    if let Some(q) = url.query() {
        s.push('?');
        s.push_str(q);
    }
    if s == "/" {
        s.clear();
    }
    let mut b = s.into_bytes();
    b.truncate(MAX_URL_DATA);
    b
}

fn header(connection_id: u64, action: u32, tid: u32) -> Vec<u8> {
    let mut b = Vec::with_capacity(128);
    b.extend_from_slice(&connection_id.to_be_bytes());
    b.extend_from_slice(&action.to_be_bytes());
    b.extend_from_slice(&tid.to_be_bytes());
    b
}

fn connect_packet(tid: u32) -> Vec<u8> {
    header(PROTOCOL_ID, CONNECT, tid)
}

/// 98 bytes, then the URL data as options of up to 255 bytes and an end option.
fn announce_packet(connection_id: u64, tid: u32, r: &Request, url_data: &[u8]) -> Vec<u8> {
    let event: u32 = match r.event {
        Event::None => 0,
        Event::Completed => 1,
        Event::Started => 2,
        Event::Stopped => 3,
    };
    let mut b = header(connection_id, ANNOUNCE, tid);
    b.extend_from_slice(&r.info_hash.0);
    b.extend_from_slice(&r.peer_id.0);
    b.extend_from_slice(&r.downloaded.to_be_bytes());
    b.extend_from_slice(&r.left.to_be_bytes());
    b.extend_from_slice(&r.uploaded.to_be_bytes());
    b.extend_from_slice(&event.to_be_bytes());
    b.extend_from_slice(&0u32.to_be_bytes()); // our address: the one the packet comes from
    b.extend_from_slice(&r.key.to_be_bytes());
    b.extend_from_slice(&(-1i32).to_be_bytes()); // as many peers as the tracker likes
    b.extend_from_slice(&r.port.to_be_bytes());
    if !url_data.is_empty() {
        for part in url_data.chunks(255) {
            b.extend_from_slice(&[OPTION_URL_DATA, part.len() as u8]);
            b.extend_from_slice(part);
        }
        b.push(OPTION_END);
    }
    b
}

fn scrape_packet(connection_id: u64, tid: u32, hashes: &[Id20]) -> Vec<u8> {
    let mut b = header(connection_id, SCRAPE, tid);
    for h in hashes.iter().take(MAX_SCRAPE) {
        b.extend_from_slice(&h.0);
    }
    b
}

/// A tracker's reply, after its action and transaction id.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Reply {
    Connected(u64),
    Announced(Answer),
    /// In the order the torrents were asked.
    Scraped(Vec<ScrapeCounts>),
}

fn be_u32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The transaction id of a reply, if it is long enough to have one.
fn transaction_id(b: &[u8]) -> Option<u32> {
    be_u32(b, 4)
}

/// Reads a reply from a tracker at an IPv4 or an IPv6 address: that decides the size of
/// the peers in an announce reply. An error reply is the error.
pub(super) fn parse_reply(b: &[u8], ipv6: bool) -> anyhow::Result<Reply> {
    let action = be_u32(b, 0).context("reply too short")?;
    let body = &b[8.min(b.len())..];
    match action {
        CONNECT => {
            let id = body.get(..8).context("connect reply too short")?;
            Ok(Reply::Connected(u64::from_be_bytes(id.try_into()?)))
        }
        ANNOUNCE => {
            let n = |i: usize| be_u32(body, i * 4).context("announce reply too short");
            let (interval, leechers, seeders) = (n(0)?, n(1)?, n(2)?);
            let ip_len = if ipv6 { 16 } else { 4 };
            Ok(Reply::Announced(Answer {
                interval: interval.into(),
                seeders,
                leechers,
                peers: compact_peers(&body[12..], ip_len).take(MAX_PEERS).collect(),
                external_ip: None,
            }))
        }
        SCRAPE => Ok(Reply::Scraped(
            body.chunks_exact(12)
                .map(|c| ScrapeCounts {
                    seeders: be_u32(c, 0).unwrap_or(0),
                    completed: be_u32(c, 4).unwrap_or(0),
                    leechers: be_u32(c, 8).unwrap_or(0),
                })
                .collect(),
        )),
        ERROR => {
            let msg = body.split(|&c| c == 0).next().unwrap_or_default();
            bail!("tracker refused: {}", refusal(msg))
        }
        other => bail!("tracker replied with unknown action {other}"),
    }
}

/// The session's UDP tracker socket. Cheap to clone.
#[derive(Clone)]
pub(super) struct UdpTrackers {
    inner: Arc<Inner>,
}

struct Inner {
    sock: UdpSocket,
    /// Requests waiting for a reply, by transaction id, with the address asked.
    waiting: Mutex<HashMap<u32, Asker>>,
    /// Each tracker's connection id and when it was given.
    connection_ids: Mutex<HashMap<SocketAddr, (u64, Instant)>>,
}

/// The address a request went to, and where its reply goes.
type Asker = (SocketAddr, oneshot::Sender<Vec<u8>>);

/// Takes a transaction id out of `waiting` when its request ends, answered or not.
struct Waiting<'a> {
    inner: &'a Inner,
    tid: u32,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.inner.waiting.lock().remove(&self.tid);
    }
}

impl UdpTrackers {
    /// Opens the socket, dual-stack where the system has IPv6 and IPv4 only where it
    /// doesn't, and reads it until `cancel`.
    pub(super) async fn new(cancel: CancellationToken) -> anyhow::Result<Self> {
        let bind = |addr: SocketAddr| {
            UdpSocket::bind(addr, true)
                .with_context(|| format!("can't open a UDP socket at {addr}"))
        };
        let sock = bind(SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0))
            .or_else(|e| bind(SocketAddr::from(([0, 0, 0, 0], 0))).map_err(|_| e))?;
        let trackers = Self {
            inner: Arc::new(Inner {
                sock,
                waiting: Default::default(),
                connection_ids: Default::default(),
            }),
        };
        let reader = trackers.inner.clone();
        spawn_until(
            debug_span!("udp_trackers"),
            "udp_trackers",
            cancel,
            async move { reader.read().await },
        );
        Ok(trackers)
    }

    /// Announces to the tracker at `addr`.
    pub(super) async fn announce(
        &self,
        addr: SocketAddr,
        r: &Request,
        url_data: &[u8],
    ) -> anyhow::Result<Answer> {
        let id = self.connection_id(addr).await?;
        match self
            .ask(addr, |tid| announce_packet(id, tid, r, url_data))
            .await?
        {
            Reply::Announced(a) => Ok(a),
            other => bail!("expected an announce reply, got {other:?}"),
        }
    }

    /// The counts of up to [`MAX_SCRAPE`] torrents. Torrents the tracker didn't answer
    /// for are left out.
    pub(super) async fn scrape(
        &self,
        addr: SocketAddr,
        hashes: &[Id20],
    ) -> anyhow::Result<Vec<(Id20, ScrapeCounts)>> {
        let hashes = &hashes[..hashes.len().min(MAX_SCRAPE)];
        let id = self.connection_id(addr).await?;
        match self.ask(addr, |tid| scrape_packet(id, tid, hashes)).await? {
            Reply::Scraped(counts) => Ok(hashes.iter().copied().zip(counts).collect()),
            other => bail!("expected a scrape reply, got {other:?}"),
        }
    }

    async fn connection_id(&self, addr: SocketAddr) -> anyhow::Result<u64> {
        if let Some(&(id, since)) = self.inner.connection_ids.lock().get(&addr)
            && since.elapsed() < CONNECTION_ID_LIFE
        {
            return Ok(id);
        }
        match self.ask(addr, connect_packet).await? {
            Reply::Connected(id) => {
                let ids = &mut self.inner.connection_ids.lock();
                ids.retain(|_, (_, since)| since.elapsed() < CONNECTION_ID_LIFE);
                ids.insert(addr, (id, Instant::now()));
                Ok(id)
            }
            other => bail!("expected a connect reply, got {other:?}"),
        }
    }

    /// Sends the packet `make` builds for a fresh transaction id until a reply comes.
    async fn ask(
        &self,
        addr: SocketAddr,
        make: impl FnOnce(u32) -> Vec<u8>,
    ) -> anyhow::Result<Reply> {
        let (tx, mut rx) = oneshot::channel();
        let tid = {
            let mut waiting = self.inner.waiting.lock();
            let tid = std::iter::repeat_with(rand::random::<u32>)
                .find(|t| !waiting.contains_key(t))
                .expect("a free transaction id");
            waiting.insert(tid, (addr, tx));
            tid
        };
        let _waiting = Waiting {
            inner: &self.inner,
            tid,
        };
        let packet = make(tid);
        for wait in ATTEMPTS {
            self.inner
                .sock
                .send_to(&packet, addr)
                .await
                .with_context(|| format!("can't send to {addr}"))?;
            if let Ok(reply) = tokio::time::timeout(wait, &mut rx).await {
                return parse_reply(&reply.context("socket closed")?, addr.is_ipv6());
            }
            trace!(%addr, ?wait, "no reply, sending again");
        }
        bail!("no reply")
    }
}

impl Inner {
    async fn read(&self) -> anyhow::Result<()> {
        let mut buf = vec![0u8; 16384];
        loop {
            let (len, from) = match self.sock.recv_from(&mut buf).await {
                Ok(r) => r,
                Err(e) => {
                    debug!("error reading the UDP tracker socket: {e:#}");
                    continue;
                }
            };
            let Some(tid) = transaction_id(&buf[..len]) else {
                continue;
            };
            let mut waiting = self.waiting.lock();
            // Only the address asked can answer.
            if waiting.get(&tid).is_some_and(|(addr, _)| *addr == from)
                && let Some((_, tx)) = waiting.remove(&tid)
            {
                let _ = tx.send(buf[..len].to_vec());
            } else {
                trace!(%from, tid, "reply nobody waits for");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(event: Event) -> Request {
        Request {
            info_hash: Id20::new([1; 20]),
            peer_id: Id20::new([2; 20]),
            port: 1,
            uploaded: 0,
            downloaded: 0,
            left: 0,
            event,
            key: 0,
        }
    }

    #[test]
    fn connect_packet_layout() {
        let p = connect_packet(9);
        assert_eq!(p.len(), 16);
        assert_eq!(p[..8], 0x41727101980u64.to_be_bytes());
        assert_eq!(p[8..12], [0, 0, 0, 0]);
        assert_eq!(p[12..], 9u32.to_be_bytes());
        let mut reply = vec![0, 0, 0, 0, 0, 0, 0, 9];
        reply.extend_from_slice(&77u64.to_be_bytes());
        assert_eq!(transaction_id(&reply), Some(9));
        assert_eq!(parse_reply(&reply, false).unwrap(), Reply::Connected(77));
    }

    #[test]
    fn scrape_request_and_reply() {
        let p = scrape_packet(7, 9, &[Id20::new([1; 20]), Id20::new([2; 20])]);
        assert_eq!(p.len(), 16 + 40);
        assert_eq!(p[8..12], SCRAPE.to_be_bytes());
        let mut reply = Vec::new();
        for v in [2u32, 9, 5, 1, 2, 3, 0, 0] {
            reply.extend_from_slice(&v.to_be_bytes());
        }
        assert_eq!(
            parse_reply(&reply, false).unwrap(),
            Reply::Scraped(vec![
                ScrapeCounts {
                    seeders: 5,
                    completed: 1,
                    leechers: 2
                },
                ScrapeCounts {
                    seeders: 3,
                    completed: 0,
                    leechers: 0
                },
            ])
        );
    }

    #[test]
    fn url_data_goes_after_the_announce() {
        let data = |s| url_data(&url::Url::parse(s).unwrap());
        assert_eq!(data("udp://t.test:1"), b"");
        assert_eq!(data("udp://t.test:1/"), b"");
        assert_eq!(data("udp://t.test:1/announce?k=v"), b"/announce?k=v");
        let r = request(Event::Started);
        let bare = announce_packet(7, 1, &r, b"");
        assert_eq!(bare.len(), 98);
        assert_eq!(bare[80..84], 2u32.to_be_bytes(), "started");
        assert_eq!(bare[92..96], (-1i32).to_be_bytes());
        let p = announce_packet(7, 1, &r, b"/announce");
        assert_eq!(&p[98..], b"\x02\x09/announce\x00");
        // Longer than 255 bytes: in two options.
        let p = announce_packet(7, 1, &r, &[b'a'; 300]);
        assert_eq!(p.len(), 98 + 2 + 255 + 2 + 45 + 1);
        assert_eq!(p[98..100], [2, 255]);
        assert_eq!(p[355..357], [2, 45]);
    }

    #[test]
    fn announce_reply() {
        let b = include_bytes!("udp-announce-response.bin");
        assert_eq!(transaction_id(b), Some(3851738388));
        let Reply::Announced(a) = parse_reply(b, false).unwrap() else {
            panic!("not an announce reply");
        };
        assert_eq!((a.interval, a.leechers, a.seeders), (1652, 257, 3341));
        assert_eq!(a.peers.len(), 200);
    }

    #[test]
    fn error_reply() {
        let mut b = vec![0, 0, 0, 3, 0, 0, 0, 1];
        b.extend_from_slice(b"torrent not registered\0");
        let e = parse_reply(&b, false).unwrap_err();
        assert_eq!(e.to_string(), "tracker refused: torrent not registered");
    }
}
