//! Web seeds: HTTP servers that hold a torrent's files (BEP 19, `url-list`) or serve its
//! pieces through a script (BEP 17, `httpseeds`).
//!
//! A web seed joins the torrent as a peer that has every piece and never chokes, so the
//! download loop, the picker, the checks and the bans treat it like any other: nothing in
//! the hot path knows about HTTP. Each web seed gets a made-up address in the discard-only
//! IPv6 block (`100::/64`, RFC 6666), which nothing routes and peer exchange leaves out
//! ([`is_web_seed`]). Dialing that address doesn't touch the network: [`WebSeedConnect`]
//! hands the connection an in-memory pipe whose other end ([`gateway`]) speaks the peer
//! protocol and turns block requests into HTTP range requests. A server works without
//! incoming connections or hole punching, which is what makes web seeds the one extra
//! source that helps fully behind a carrier-grade NAT.

mod gateway;
mod layout;

use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;

use crate::meta::{Id20, TorrentInfo};
use crate::net::ConnectionKind;
use crate::wire::io::{BoxAsyncReadVectored, BoxAsyncWrite};
use crate::wire::seam::{BoxFuture, WireConnect};

pub use layout::Layout;

/// Which kind of web seed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WebSeedKind {
    /// BEP 19: the server has the files; we ask for byte ranges of them.
    Files,
    /// BEP 17: a script answers `?info_hash=…&piece=…&ranges=…` with piece data.
    Pieces,
}

/// A web seed of a torrent.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WebSeed {
    pub url: url::Url,
    pub kind: WebSeedKind,
}

impl WebSeed {
    /// An http(s) URL, or `None`.
    pub fn parse(s: &str, kind: WebSeedKind) -> Option<Self> {
        let url = url::Url::parse(s.trim()).ok()?;
        matches!(url.scheme(), "http" | "https").then_some(Self { url, kind })
    }
}

/// A torrent's web seed and how it is doing. Once added it keeps its place in the list
/// for the session, because its place is its address ([`addr`]); removing it only marks
/// it, and its connection ends at the next request or within a second.
#[derive(Debug)]
pub struct WebSeedEntry {
    pub seed: WebSeed,
    removed: AtomicBool,
    /// Why the server last failed us ("Not found (404)"); cleared by the next good answer.
    error: Mutex<Option<String>>,
}

impl WebSeedEntry {
    pub fn new(seed: WebSeed) -> Arc<Self> {
        Arc::new(Self {
            seed,
            removed: AtomicBool::new(false),
            error: Mutex::new(None),
        })
    }

    pub fn removed(&self) -> bool {
        self.removed.load(Ordering::Relaxed)
    }

    pub(crate) fn set_removed(&self, removed: bool) {
        self.removed.store(removed, Ordering::Relaxed);
        if !removed {
            *self.error.lock() = None;
        }
    }

    pub fn error(&self) -> Option<String> {
        self.error.lock().clone()
    }

    fn set_error(&self, e: Option<String>) {
        let mut g = self.error.lock();
        if *g != e {
            *g = e;
        }
    }
}

/// A server's answer that isn't the data asked for.
#[derive(Debug)]
pub(crate) struct BadStatus(pub reqwest::StatusCode);

impl std::fmt::Display for BadStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the server answered {}", self.0)
    }
}

impl std::error::Error for BadStatus {}

/// A short reason for the list: "Not found (404)", "Can't reach the server".
pub fn describe(e: &anyhow::Error) -> String {
    if let Some(BadStatus(s)) = e.downcast_ref::<BadStatus>() {
        let code = s.as_u16();
        return match code {
            404 | 410 => format!("Not found ({code})"),
            401 | 403 => format!("Refused ({code})"),
            429 | 503 => format!("Busy ({code}), trying again"),
            _ => format!("Server error ({code})"),
        };
    }
    for cause in e.chain() {
        if let Some(r) = cause.downcast_ref::<reqwest::Error>() {
            if r.is_timeout() {
                return "Timed out".into();
            }
            if r.is_connect() {
                return "Can't reach the server".into();
            }
        }
    }
    "Connection dropped".into()
}

/// Web seeds read from one torrent or link: more than any real one has.
const MAX_LISTED: usize = 200;

/// The web seeds named in a .torrent file (`url-list`, then `httpseeds`) and a magnet
/// link (`ws`), once each.
pub fn collect<B: AsRef<[u8]>>(url_list: &[B], httpseeds: &[B], ws: &[String]) -> Vec<WebSeed> {
    let text = |b: &B| std::str::from_utf8(b.as_ref()).ok().map(str::to_owned);
    let mut out: Vec<WebSeed> = Vec::new();
    let files = url_list.iter().filter_map(text).chain(ws.iter().cloned());
    let seeds = files
        .filter_map(|s| WebSeed::parse(&s, WebSeedKind::Files))
        .chain(
            httpseeds
                .iter()
                .filter_map(text)
                .filter_map(|s| WebSeed::parse(&s, WebSeedKind::Pieces)),
        );
    for s in seeds.take(MAX_LISTED) {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// The most web seeds a torrent uses (each takes a peer slot).
pub const MAX_WEB_SEEDS: usize = 8;

/// The made-up address of a torrent's `i`th web seed.
pub fn addr(i: usize) -> SocketAddr {
    SocketAddr::new(
        IpAddr::V6(Ipv6Addr::new(0x100, 0, 0, 0, 0, 0, 0x5eed, i as u16)),
        6881,
    )
}

/// Which web seed a made-up address is, if it is one.
pub fn index(addr: SocketAddr) -> Option<usize> {
    match addr.ip() {
        IpAddr::V6(a) => {
            let s = a.segments();
            (s[..7] == [0x100, 0, 0, 0, 0, 0, 0x5eed]).then_some(usize::from(s[7]))
        }
        IpAddr::V4(_) => None,
    }
}

/// A web seed's made-up address: never handed to other peers.
pub fn is_web_seed(addr: SocketAddr) -> bool {
    index(addr).is_some()
}

/// Dials a web seed: a pipe to a [`gateway`] task in place of a socket.
pub struct WebSeedConnect {
    pub seed: Arc<WebSeedEntry>,
    pub layout: Arc<Layout>,
    pub info_hash: Id20,
    pub client: reqwest::Client,
}

impl WebSeedConnect {
    pub fn new(
        seed: Arc<WebSeedEntry>,
        info: &TorrentInfo,
        info_hash: Id20,
        client: reqwest::Client,
    ) -> Self {
        Self {
            seed,
            layout: Arc::new(Layout::new(info)),
            info_hash,
            client,
        }
    }
}

/// What the pipe between the wire and the HTTP side holds: two blocks. Its buffer grows to
/// this (and up to twice that) when much comes at once, and never shrinks while the
/// connection lives; blocks past it wait in the gateway's queue, which gives its memory back.
const PIPE_BYTES: usize = 32 * 1024;

impl WireConnect for WebSeedConnect {
    fn connect(
        &self,
        _addr: SocketAddr,
    ) -> BoxFuture<'_, crate::wire::Result<(ConnectionKind, BoxAsyncReadVectored, BoxAsyncWrite)>>
    {
        Box::pin(async move {
            let (ours, theirs) = tokio::io::duplex(PIPE_BYTES);
            let g = gateway::Gateway {
                seed: self.seed.clone(),
                layout: self.layout.clone(),
                info_hash: self.info_hash,
                client: self.client.clone(),
            };
            let entry = self.seed.clone();
            tokio::spawn(async move {
                if let Err(e) = g.run(theirs).await {
                    tracing::debug!(url = %entry.seed.url, "web seed ended: {e:#}");
                    entry.set_error(Some(describe(&e)));
                }
            });
            let (r, w) = tokio::io::split(ours);
            Ok((
                ConnectionKind::Tcp,
                Box::new(gateway::PipeRead(r)) as BoxAsyncReadVectored,
                Box::new(w) as BoxAsyncWrite,
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_round_trip_and_stay_apart() {
        for i in [0, 1, 7] {
            assert_eq!(index(addr(i)), Some(i));
        }
        assert!(!is_web_seed("[2001:db8::1]:6881".parse().unwrap()));
        assert!(!is_web_seed("192.0.2.7:6881".parse().unwrap()));
    }

    #[test]
    fn describes_failures_shortly() {
        let e = anyhow::Error::new(BadStatus(reqwest::StatusCode::NOT_FOUND));
        assert_eq!(describe(&e), "Not found (404)");
        let e = anyhow::Error::new(BadStatus(reqwest::StatusCode::SERVICE_UNAVAILABLE))
            .context("GET https://mirror.example/");
        assert_eq!(describe(&e), "Busy (503), trying again");
        assert_eq!(describe(&anyhow::anyhow!("eof")), "Connection dropped");
    }

    #[test]
    fn collects_each_seed_once() {
        let a: &[u8] = b"https://mirror.example/moonforge/";
        let b: &[u8] = b"ftp://old.example/x";
        let c: &[u8] = b"http://seed.example/seed.php";
        let s = collect(&[a, b], &[c], &["https://mirror.example/moonforge/".into()]);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].kind, WebSeedKind::Files);
        assert_eq!(s[1].kind, WebSeedKind::Pieces);
    }
}
