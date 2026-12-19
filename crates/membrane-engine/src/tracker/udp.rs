//! UDP announces and scrapes (BEP 15), from librqbit's `tracker_comms_udp.rs`: one socket
//! per session shared by every torrent, with each tracker's connection id kept for a
//! minute. The tracker URL's path goes along as URL data (BEP 41). A request that gets no
//! answer is sent again, twice, waiting longer each time.

use std::{
    collections::{HashMap, hash_map::Entry},
    ffi::CStr,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};

use crate::net::socket::UdpSocket;
use crate::{meta::Id20, tasks::spawn_with_cancel};
use anyhow::{Context, bail};
use parking_lot::RwLock;
use rand::RngExt;
use tokio_util::sync::CancellationToken;
use tracing::{debug, debug_span, trace, warn};

const ACTION_CONNECT: u32 = 0;
const ACTION_ANNOUNCE: u32 = 1;
const ACTION_SCRAPE: u32 = 2;
const ACTION_ERROR: u32 = 3;

pub const EVENT_NONE: u32 = 0;
pub const EVENT_COMPLETED: u32 = 1;
pub const EVENT_STARTED: u32 = 2;
pub const EVENT_STOPPED: u32 = 3;

pub type ConnectionId = u64;
const CONNECTION_ID_MAGIC: ConnectionId = 0x41727101980;

pub type TransactionId = u32;

pub fn new_transaction_id() -> TransactionId {
    rand::rng().random()
}

#[derive(Debug)]
pub struct AnnounceFields {
    pub info_hash: Id20,
    pub peer_id: Id20,
    pub downloaded: u64,
    pub left: u64,
    pub uploaded: u64,
    pub event: u32,
    pub key: u32,
    pub port: u16,
    /// The tracker URL's path and query, sent as BEP 41 URL data ("/announce?key=…").
    pub url_data: Vec<u8>,
}

/// BEP 41 option types.
const OPTION_END: u8 = 0;
const OPTION_URL_DATA: u8 = 2;
/// URL data longer than this is cut: the request has to fit in one small datagram.
const MAX_URL_DATA: usize = 512;

/// A request is sent this many times, waiting this long for each answer (BEP 15 asks for
/// 15 s doubling, far too slow for a lost packet on a working tracker).
const ATTEMPTS: [Duration; 3] = [
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(12),
];

/// The URL data a tracker URL sends (BEP 41): its path and query, none for a bare "/".
pub fn url_data(url: &url::Url) -> Vec<u8> {
    let mut s = url.path().to_owned();
    if let Some(q) = url.query() {
        s.push('?');
        s.push_str(q);
    }
    if s == "/" || s.is_empty() {
        return Vec::new();
    }
    let mut b = s.into_bytes();
    b.truncate(MAX_URL_DATA);
    b
}

#[derive(Debug)]
pub enum Request {
    Connect,
    Announce(ConnectionId, AnnounceFields),
    Scrape(ConnectionId, Vec<Id20>),
}

/// Torrents one UDP scrape asks for at most (BEP 15).
pub const MAX_SCRAPE: usize = 74;

impl Request {
    pub fn serialize(
        &self,
        transaction_id: TransactionId,
        buf: &mut [u8],
    ) -> anyhow::Result<usize> {
        struct W<'a> {
            buf: &'a mut [u8],
            offset: usize,
        }
        impl W<'_> {
            fn extend_from_slice(&mut self, s: &[u8]) -> anyhow::Result<()> {
                if self.buf.len() < self.offset + s.len() {
                    bail!("not enough space in buffer")
                }
                self.buf[self.offset..self.offset + s.len()].copy_from_slice(s);
                self.offset += s.len();
                Ok(())
            }
        }

        let mut w = W { buf, offset: 0 };

        match self {
            Request::Connect => {
                w.extend_from_slice(&CONNECTION_ID_MAGIC.to_be_bytes())?;
                w.extend_from_slice(&ACTION_CONNECT.to_be_bytes())?;
                w.extend_from_slice(&transaction_id.to_be_bytes())?;
            }
            Request::Announce(connection_id, fields) => {
                w.extend_from_slice(&connection_id.to_be_bytes())?;
                w.extend_from_slice(&ACTION_ANNOUNCE.to_be_bytes())?;
                w.extend_from_slice(&transaction_id.to_be_bytes())?;
                w.extend_from_slice(&fields.info_hash.0)?;
                w.extend_from_slice(&fields.peer_id.0)?;
                w.extend_from_slice(&fields.downloaded.to_be_bytes())?;
                w.extend_from_slice(&fields.left.to_be_bytes())?;
                w.extend_from_slice(&fields.uploaded.to_be_bytes())?;
                w.extend_from_slice(&fields.event.to_be_bytes())?;
                w.extend_from_slice(&0u32.to_be_bytes())?; // ip address 0
                w.extend_from_slice(&fields.key.to_be_bytes())?;
                w.extend_from_slice(&(-1i32).to_be_bytes())?; // num want -1
                w.extend_from_slice(&fields.port.to_be_bytes())?;
                if !fields.url_data.is_empty() {
                    for chunk in fields.url_data.chunks(255) {
                        w.extend_from_slice(&[OPTION_URL_DATA, chunk.len() as u8])?;
                        w.extend_from_slice(chunk)?;
                    }
                    w.extend_from_slice(&[OPTION_END])?;
                }
            }
            Request::Scrape(connection_id, hashes) => {
                w.extend_from_slice(&connection_id.to_be_bytes())?;
                w.extend_from_slice(&ACTION_SCRAPE.to_be_bytes())?;
                w.extend_from_slice(&transaction_id.to_be_bytes())?;
                for h in hashes.iter().take(MAX_SCRAPE) {
                    w.extend_from_slice(&h.0)?;
                }
            }
        }
        Ok(w.offset)
    }
}

#[derive(Debug)]
pub struct AnnounceResponse {
    pub interval: u32,
    pub leechers: u32,
    pub seeders: u32,
    pub addrs: Vec<SocketAddr>,
}

#[derive(Debug)]
pub enum Response {
    Connect(ConnectionId),
    Announce(AnnounceResponse),
    /// Counts in the order the torrents were asked.
    Scrape(Vec<super::ScrapeCounts>),
    #[allow(dead_code)]
    Error(String),
    Unknown,
}

fn split_slice(s: &[u8], first_len: usize) -> Option<(&[u8], &[u8])> {
    if s.len() < first_len {
        return None;
    }
    Some(s.split_at(first_len))
}

fn s_to_arr<const T: usize>(buf: &[u8]) -> [u8; T] {
    let mut arr = [0u8; T];
    arr.copy_from_slice(buf);
    arr
}

trait ParseNum: Sized {
    fn parse_num(buf: &[u8]) -> anyhow::Result<(Self, &[u8])>;
}

macro_rules! parse_impl {
    ($ty:tt, $size:expr) => {
        impl ParseNum for $ty {
            fn parse_num(buf: &[u8]) -> anyhow::Result<($ty, &[u8])> {
                let (bytes, rest) =
                    split_slice(buf, $size).with_context(|| format!("expected {} bytes", $size))?;
                let num = $ty::from_be_bytes(s_to_arr(bytes));
                Ok((num, rest))
            }
        }
    };
}

parse_impl!(u32, 4);
parse_impl!(u64, 8);
parse_impl!(u128, 16);
parse_impl!(u16, 2);
parse_impl!(i32, 4);
parse_impl!(i64, 8);
parse_impl!(i16, 2);

impl Response {
    pub fn parse(buf: &[u8], is_ipv6: bool) -> anyhow::Result<(TransactionId, Self)> {
        let (action, buf) = u32::parse_num(buf).context("can't parse action")?;
        let (tid, buf) = u32::parse_num(buf).context("can't parse transaction id")?;

        let response = match Self::parse_response(action, is_ipv6, buf) {
            Ok(r) => r,
            Err(e) => {
                debug!("error parsing: {e:#}");
                Response::Unknown
            }
        };

        Ok((tid, response))
    }

    fn parse_response(action: u32, is_ipv6: bool, mut buf: &[u8]) -> anyhow::Result<Self> {
        let response = match action {
            ACTION_CONNECT => {
                let (connection_id, b) =
                    u64::parse_num(buf).context("can't parse connection id")?;
                buf = b;
                Response::Connect(connection_id)
            }
            ACTION_ANNOUNCE => {
                let (interval, b) = u32::parse_num(buf).context("can't parse interval")?;
                let (leechers, b) = u32::parse_num(b).context("can't parse leechers")?;
                let (seeders, mut b) = u32::parse_num(b).context("can't parse seeders")?;
                let mut addrs = Vec::new();
                while !b.is_empty() {
                    let (addr, b2) = if is_ipv6 {
                        let (ip, b2) = u128::parse_num(b)?;
                        (IpAddr::V6(Ipv6Addr::from(ip)), b2)
                    } else {
                        let (ip, b2) = u32::parse_num(b)?;
                        (IpAddr::V4(Ipv4Addr::from(ip)), b2)
                    };
                    b = b2;

                    let (port, b2) = u16::parse_num(b)?;
                    b = b2;
                    addrs.push(SocketAddr::new(addr, port));
                }
                buf = b;
                Response::Announce(AnnounceResponse {
                    interval,
                    leechers,
                    seeders,
                    addrs,
                })
            }
            ACTION_SCRAPE => {
                let mut counts = Vec::new();
                while !buf.is_empty() {
                    let (seeders, b) = u32::parse_num(buf)?;
                    let (completed, b) = u32::parse_num(b)?;
                    let (leechers, b) = u32::parse_num(b)?;
                    buf = b;
                    counts.push(super::ScrapeCounts {
                        seeders,
                        completed,
                        leechers,
                    });
                }
                Response::Scrape(counts)
            }
            ACTION_ERROR => {
                let msg = CStr::from_bytes_with_nul(buf)
                    .ok()
                    .and_then(|s| s.to_str().ok())
                    .or_else(|| std::str::from_utf8(buf).ok())
                    .unwrap_or("<invalid UTF-8>")
                    .to_owned();
                return Ok(Response::Error(msg));
            }
            _ => bail!("unsupported action {action}"),
        };

        if !buf.is_empty() {
            bail!(
                "parsed {response:?} so far, but got {} remaining bytes",
                buf.len()
            );
        }

        Ok(response)
    }
}

struct ConnectionIdMeta {
    id: ConnectionId,
    created: Instant,
}

#[derive(Default)]
struct ClientLocked {
    connections: HashMap<SocketAddr, ConnectionIdMeta>,
    transactions: HashMap<TransactionId, tokio::sync::oneshot::Sender<Response>>,
}

struct ClientShared {
    sock: UdpSocket,
    locked: RwLock<ClientLocked>,
}

#[derive(Clone)]
pub struct UdpTrackerClient {
    state: Arc<ClientShared>,
}

struct TransactionIdGuard<'a> {
    tid: TransactionId,
    state: &'a ClientShared,
}

impl Drop for TransactionIdGuard<'_> {
    fn drop(&mut self) {
        let mut g = self.state.locked.write();
        g.transactions.remove(&self.tid);
    }
}

impl UdpTrackerClient {
    pub async fn new(cancel_token: CancellationToken) -> anyhow::Result<Self> {
        // Dual-stack where IPv6 exists, IPv4 only where it doesn't (a kernel
        // booted with IPv6 off, some containers), instead of failing the whole session.
        let bind = |addr: SocketAddr| {
            UdpSocket::bind(addr, true)
                .with_context(|| format!("error creating UDP socket at {addr}"))
        };
        let sock = bind(SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0))
            .or_else(|e| bind(SocketAddr::from(([0, 0, 0, 0], 0))).map_err(|_| e))?;

        let client = Self {
            state: Arc::new(ClientShared {
                sock,
                locked: RwLock::new(Default::default()),
            }),
        };

        spawn_with_cancel(debug_span!("udp_tracker"), "udp_tracker", cancel_token, {
            let client = client.clone();
            async move { client.run().await }
        });

        Ok(client)
    }

    async fn run(self) -> anyhow::Result<()> {
        let mut buf = [0u8; 16384];
        loop {
            let (len, addr) = match self.state.sock.recv_from(&mut buf).await {
                Ok(r) => r,
                Err(e) => {
                    warn!("error in UdpSocket::recv_from: {e:#}");
                    continue;
                }
            };

            let (tid, response) = match Response::parse(&buf[..len], addr.is_ipv6()) {
                Ok(r) => r,
                Err(e) => {
                    debug!(?addr, "error parsing UDP response: {e:#}");
                    continue;
                }
            };

            trace!(?tid, ?response, ?addr, "received");

            let t = self.state.locked.write().transactions.remove(&tid);
            match t {
                Some(tx) => match tx.send(response) {
                    Ok(_) => {}
                    Err(_) => {
                        debug!(tid, "reader dead");
                    }
                },
                None => {
                    debug!(tid, "nowhere to send response");
                }
            };
        }
    }

    async fn get_connection_id(&self, addr: SocketAddr) -> anyhow::Result<ConnectionId> {
        if let Some(m) = self.state.locked.read().connections.get(&addr)
            && m.created.elapsed() < Duration::from_secs(60)
        {
            return Ok(m.id);
        }

        let response = self.request(addr, Request::Connect).await?;
        match response {
            Response::Connect(connection_id) => {
                self.state.locked.write().connections.insert(
                    addr,
                    ConnectionIdMeta {
                        id: connection_id,
                        created: Instant::now(),
                    },
                );
                Ok(connection_id)
            }
            _ => anyhow::bail!("expected connect response"),
        }
    }

    async fn request(&self, addr: SocketAddr, request: Request) -> anyhow::Result<Response> {
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        let tid_g = self.reserve_transaction_id(tx)?;

        let mut write_buf = [0u8; 1024];
        let len = request.serialize(tid_g.tid, &mut write_buf)?;
        let mut response = None;
        for wait in ATTEMPTS {
            self.state
                .sock
                .send_to(&write_buf[..len], addr)
                .await
                .with_context(|| format!("error sending to {addr:?}"))?;
            if let Ok(r) = tokio::time::timeout(wait, &mut rx).await {
                response = Some(r.context("sender dead")?);
                break;
            }
            trace!(?addr, ?wait, "no answer, sending again");
        }
        let response = response.context("timed out")?;
        match &response {
            Response::Error(e) => {
                anyhow::bail!("remote errored: {e}")
            }
            Response::Unknown => {
                anyhow::bail!("remote replied with something we could not parse")
            }
            _ => {}
        }
        Ok(response)
    }

    fn reserve_transaction_id(
        &self,
        tx: tokio::sync::oneshot::Sender<Response>,
    ) -> anyhow::Result<TransactionIdGuard<'_>> {
        let mut g = self.state.locked.write();
        for _ in 0..10 {
            let t = new_transaction_id();
            match g.transactions.entry(t) {
                Entry::Occupied(_) => continue,
                Entry::Vacant(vac) => {
                    vac.insert(tx);
                    return Ok(TransactionIdGuard {
                        tid: t,
                        state: &self.state,
                    });
                }
            }
        }
        bail!("cant generate transaction id")
    }

    pub async fn announce(
        &self,
        tracker: SocketAddr,
        fields: AnnounceFields,
    ) -> anyhow::Result<AnnounceResponse> {
        let connection_id = self.get_connection_id(tracker).await?;
        let request = Request::Announce(connection_id, fields);
        let response = self.request(tracker, request).await?;
        match response {
            Response::Announce(r) => Ok(r),
            other => bail!("unexpected response {other:?}, expected announce"),
        }
    }
}

impl UdpTrackerClient {
    /// The counts of up to [`MAX_SCRAPE`] torrents, in the order asked.
    pub async fn scrape(
        &self,
        tracker: SocketAddr,
        hashes: &[Id20],
    ) -> anyhow::Result<Vec<(Id20, super::ScrapeCounts)>> {
        let hashes = &hashes[..hashes.len().min(MAX_SCRAPE)];
        let connection_id = self.get_connection_id(tracker).await?;
        let response = self
            .request(tracker, Request::Scrape(connection_id, hashes.to_vec()))
            .await?;
        match response {
            Response::Scrape(counts) => Ok(hashes.iter().copied().zip(counts).collect()),
            other => bail!("unexpected response {other:?}, expected scrape"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrape_request_and_answer() {
        let mut buf = [0u8; 1024];
        let n = Request::Scrape(7, vec![Id20::new([1; 20]), Id20::new([2; 20])])
            .serialize(9, &mut buf)
            .unwrap();
        assert_eq!(n, 16 + 40);
        assert_eq!(buf[8..12], ACTION_SCRAPE.to_be_bytes());
        let mut answer = Vec::new();
        for v in [2u32, 9, 5, 1, 2, 3, 0, 0] {
            answer.extend_from_slice(&v.to_be_bytes());
        }
        let (tid, r) = Response::parse(&answer, false).unwrap();
        assert_eq!(tid, 9);
        let Response::Scrape(c) = r else { panic!() };
        assert_eq!(
            c,
            [
                crate::tracker::ScrapeCounts {
                    seeders: 5,
                    completed: 1,
                    leechers: 2
                },
                crate::tracker::ScrapeCounts {
                    seeders: 3,
                    completed: 0,
                    leechers: 0
                },
            ]
        );
    }

    #[test]
    fn url_data_goes_after_the_announce() {
        let url = |s| url_data(&url::Url::parse(s).unwrap());
        assert_eq!(url("udp://t.test:1"), b"");
        assert_eq!(url("udp://t.test:1/"), b"");
        assert_eq!(url("udp://t.test:1/announce?k=v"), b"/announce?k=v");
        let fields = |url_data: Vec<u8>| AnnounceFields {
            info_hash: Id20::new([1; 20]),
            peer_id: Id20::new([2; 20]),
            downloaded: 0,
            left: 0,
            uploaded: 0,
            event: EVENT_NONE,
            key: 0,
            port: 1,
            url_data,
        };
        let mut buf = [0u8; 1024];
        let bare = Request::Announce(7, fields(Vec::new()))
            .serialize(1, &mut buf)
            .unwrap();
        assert_eq!(bare, 98);
        let n = Request::Announce(7, fields(b"/announce".to_vec()))
            .serialize(1, &mut buf)
            .unwrap();
        assert_eq!(&buf[98..n], b"\x02\x09/announce\x00");
        // Longer than 255 bytes: in two options.
        let long = vec![b'a'; 300];
        let n = Request::Announce(7, fields(long))
            .serialize(1, &mut buf)
            .unwrap();
        assert_eq!(n, 98 + 2 + 255 + 2 + 45 + 1);
        assert_eq!(buf[98..100], [2, 255]);
        assert_eq!(buf[355..357], [2, 45]);
    }

    #[test]
    fn test_parse_announce() {
        let b = include_bytes!("udp-announce-response.bin");
        let (tid, response) = Response::parse(b, false).unwrap();
        assert_eq!(tid, 3851738388);
        let Response::Announce(r) = response else {
            panic!("not an announce: {response:?}");
        };
        assert_eq!((r.interval, r.leechers, r.seeders), (1652, 257, 3341));
        assert_eq!(r.addrs.len(), 200);
    }
}
