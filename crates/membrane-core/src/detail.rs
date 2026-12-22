//! What the detail bubble shows for one torrent: pieces, peers, trackers, peer
//! sources and files. Built on demand for the selected torrent only.

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    net::SocketAddr,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::Paths;
use membrane_engine::session::Session;
use membrane_engine::torrent::Torrent;
use membrane_engine::torrent::info::{PeerSource, PieceState, SwarmDetail, TrackerState};

/// Which parts to build. Each one costs a pass over something, so only ask for what is shown.
#[derive(Debug, Clone, Copy, Default)]
pub struct Want {
    /// Number of cells in the pieces grid, 0 for none.
    pub cells: usize,
    pub peers: bool,
    pub trackers: bool,
    pub files: bool,
    /// With `files`: fill in each file's path too. Leave off once the tree is built; a
    /// torrent with 60,000 files spent most of each refresh copying paths.
    pub file_paths: bool,
    /// Every piece, for the piece map.
    pub pieces: bool,
    /// With `pieces`: which pieces each file covers. Leave off once you have them.
    pub piece_files: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Detail {
    pub id: usize,
    /// Hex v1 info hash; for a v2-only torrent, the truncated v2 one peers use on the wire.
    pub info_hash: String,
    /// Hex v2 info hash (SHA-256, 64 digits) of a v2 or hybrid torrent, else empty.
    pub info_hash_v2: String,
    /// v1, v2 only or hybrid. V1 while a magnet link is still fetching the metadata.
    pub version: crate::TorrentVersion,
    /// Where the files are (the torrent's own folder for multi-file torrents).
    pub save_path: PathBuf,
    pub total_pieces: u32,
    pub have_pieces: u32,
    pub inflight_pieces: u32,
    /// Full copies among connected peers. `None` when not running.
    pub availability: Option<f32>,
    pub cells: Vec<Cell>,
    /// Every piece in torrent order, skipped ones included. Empty unless asked for.
    pub pieces: Vec<Piece>,
    /// The files and the pieces they cover, in torrent order (`Engine::file_paths` has their names).
    /// Empty unless asked for.
    pub piece_files: Vec<PieceFile>,
    /// Bytes per piece (the last one can be shorter); 0 while the file list is unknown.
    pub piece_len: u64,
    /// Files set to Skip.
    pub skipped_files: usize,
    pub peers: Vec<Peer>,
    pub trackers: Vec<Tracker>,
    /// Its web seeds (with `Want::trackers` or `Want::peers`), in the order they were added.
    pub web_seeds: Vec<WebSeed>,
    pub sources: Sources,
    pub files: Vec<File>,
    /// Path of each of `files` inside the torrent. Empty unless asked for.
    pub paths: Paths,
    pub private: bool,
    /// Always filled, for the tab labels.
    pub file_count: usize,
    pub tracker_count: usize,
    /// Running (not paused, checking or failed).
    pub live: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cell {
    pub pieces: u32,
    pub have: u32,
    /// Peers that have the rarest piece of the cell.
    pub min_peers: u32,
    /// Mean peers per piece.
    pub mean_peers: f32,
    /// Someone is sending a piece of this cell right now.
    pub inflight_from: Option<SocketAddr>,
}

/// One piece of the piece map.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Piece {
    pub state: PieceMark,
    /// Connected peers that have it; 0 when not running.
    pub peers: u16,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PieceMark {
    #[default]
    Missing,
    Have,
    Arriving,
    Skipped,
}

impl From<PieceState> for PieceMark {
    fn from(s: PieceState) -> Self {
        match s {
            PieceState::Missing => Self::Missing,
            PieceState::Have => Self::Have,
            PieceState::Arriving => Self::Arriving,
            PieceState::Skipped => Self::Skipped,
        }
    }
}

/// A file and the pieces holding its bytes, for the piece map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PieceFile {
    /// Its place in the torrent's file list.
    pub index: u32,
    pub len: u64,
    pub first_piece: u32,
    /// At least 1, also for an empty file.
    pub pieces: u32,
    pub skipped: bool,
}

/// A web seed (BEP 19 or 17) and how it is doing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WebSeed {
    pub url: String,
    /// The made-up address its connection has in `Detail::peers`.
    pub addr: Option<SocketAddr>,
    /// A BEP 17 script rather than a server with the files.
    pub script: bool,
    /// Why the server last failed ("Not found (404)"); `None` once it answers again.
    pub error: Option<String>,
    /// Its connection is open.
    pub connected: bool,
    /// Bytes per second, and bytes it sent since it connected.
    pub down_speed: f64,
    pub fetched: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Peer {
    pub addr: SocketAddr,
    pub client: String,
    pub utp: bool,
    pub crypto: Crypto,
    /// 0.0 to 1.0.
    pub progress: f32,
    /// Bytes per second.
    pub down_speed: f64,
    pub up_speed: f64,
    /// Bytes received from and sent to this peer since it connected.
    pub fetched: u64,
    pub uploaded: u64,
    pub source: Source,
    /// How fast it answers a request, in ms; `None` until it has answered one.
    pub response_ms: Option<u32>,
}

/// How a peer connection is encrypted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Crypto {
    #[default]
    Plain,
    /// Encrypted handshake, plain data: hidden from traffic filters.
    Handshake,
    /// All data encrypted (RC4).
    Rc4,
}

impl From<membrane_engine::wire::WireCrypto> for Crypto {
    fn from(c: membrane_engine::wire::WireCrypto) -> Self {
        use membrane_engine::wire::WireCrypto as W;
        match c {
            W::Plain => Crypto::Plain,
            W::Handshake => Crypto::Handshake,
            W::Rc4 => Crypto::Rc4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Tracker,
    Dht,
    Pex,
    Lsd,
    Incoming,
    Other,
}

impl From<PeerSource> for Source {
    fn from(s: PeerSource) -> Self {
        match s {
            PeerSource::Tracker => Self::Tracker,
            PeerSource::Dht => Self::Dht,
            PeerSource::Pex => Self::Pex,
            PeerSource::Lsd => Self::Lsd,
            PeerSource::Incoming => Self::Incoming,
            PeerSource::Other => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackerStatus {
    /// First announce still running.
    Updating,
    Working,
    TimedOut,
    Error,
    /// Torrent not running.
    Stopped,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tracker {
    pub url: String,
    pub status: TrackerStatus,
    /// Short reason when `status` is `Error` or `TimedOut`.
    pub message: Option<String>,
    /// Seeders and leechers the tracker counts in the swarm, from its last answer.
    pub seeds: Option<u32>,
    pub leeches: Option<u32>,
    /// Peers it handed out in its last answer.
    pub peers: Option<u32>,
    pub next_announce: Option<Duration>,
    /// The torrent isn't running and the counts came from a scrape this long ago.
    pub scraped: Option<Duration>,
}

/// Known and connected peers by where they were found. `None` when that source is off.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sources {
    pub dht: Option<SourceCount>,
    pub pex: Option<SourceCount>,
    pub lsd: Option<SourceCount>,
    /// DHT routing table size.
    pub dht_nodes: Option<usize>,
    /// While the torrent isn't running: the DHT's estimate of its seeds and peers
    /// (BEP 33 scrape), if it has one.
    pub dht_scrape: Option<(u32, u32)>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SourceCount {
    pub known: u32,
    pub connected: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Priority {
    /// Before anything else: the other files wait while it is unfinished.
    Max,
    High,
    #[default]
    Normal,
    Skip,
}

#[derive(Debug, Clone, PartialEq)]
pub struct File {
    /// Index in the torrent, as `Engine::set_priority` expects it.
    pub index: usize,
    pub len: u64,
    pub done: u64,
    pub priority: Priority,
    /// The torrent this file was taken from when it was added (BEP 38), if any.
    pub from: Option<String>,
}

/// Remembers byte counters between calls, to turn them into per-peer speeds.
#[derive(Default)]
pub(crate) struct PeerSpeeds {
    torrent: Option<usize>,
    last: HashMap<SocketAddr, (u64, u64, Instant, f64, f64)>,
}

impl PeerSpeeds {
    /// Smoothed speeds (bytes/s) for this peer; forgets peers of other torrents.
    fn speed(
        &mut self,
        id: usize,
        addr: SocketAddr,
        down: u64,
        up: u64,
        now: Instant,
    ) -> (f64, f64) {
        if self.torrent != Some(id) {
            self.torrent = Some(id);
            self.last.clear();
        }
        let e = self.last.entry(addr).or_insert((down, up, now, 0.0, 0.0));
        let dt = now.duration_since(e.2).as_secs_f64();
        if dt >= 0.5 {
            let d = down.saturating_sub(e.0) as f64 / dt;
            let u = up.saturating_sub(e.1) as f64 / dt;
            // Light smoothing: half the new sample, half the old.
            e.3 = if e.3 == 0.0 { d } else { 0.5 * d + 0.5 * e.3 };
            e.4 = if e.4 == 0.0 { u } else { 0.5 * u + 0.5 * e.4 };
            *e = (down, up, now, e.3, e.4);
        }
        (e.3, e.4)
    }

    fn keep(&mut self, live: &HashSet<SocketAddr>) {
        self.last.retain(|a, _| live.contains(a));
    }
}

pub(crate) fn build(
    session: &Session,
    id: usize,
    t: &Torrent,
    want: Want,
    speeds: &Mutex<PeerSpeeds>,
    (max, high): (&[usize], &[usize]),
) -> Detail {
    let mut d = Detail {
        id,
        info_hash: t.info_hash().as_string(),
        info_hash_v2: t
            .with_metadata(|m| m.info.info_hash_v2().map(|h| h.as_string()))
            .ok()
            .flatten()
            .unwrap_or_default(),
        version: t.with_metadata(|m| m.info.version()).unwrap_or_default(),
        save_path: save_path(t),
        private: t.with_metadata(|m| m.info.private()).unwrap_or(false),
        file_count: t
            .with_metadata(|m| {
                m.info
                    .iter_file_details()
                    .filter(|f| !f.attrs().padding)
                    .count()
            })
            .unwrap_or(0),
        tracker_count: t.shared().trackers.read().len(),
        live: t.live().is_some(),
        piece_len: t
            .with_metadata(|m| u64::from(m.info.lengths().default_piece_length()))
            .unwrap_or(0),
        ..Default::default()
    };
    if let Some(only) = picked_files(t) {
        let picked = |i: usize| only.get(i).copied().unwrap_or(false);
        d.skipped_files = t
            .with_metadata(|m| {
                m.info
                    .iter_file_details()
                    .enumerate()
                    .filter(|(i, f)| !f.attrs().padding && !picked(*i))
                    .count()
            })
            .unwrap_or(0);
    }

    // One pass over every peer's bitfield: skip it when nothing shown needs it.
    // The Trackers page lists web seeds, whose speeds are their peers'.
    let web_seeds = want.trackers && !t.shared().web_seeds.read().is_empty();
    let swarm: Option<SwarmDetail> = (want.cells > 0 || want.peers || want.trackers)
        .then(|| t.detail(want.cells.max(1), want.peers || web_seeds))
        .flatten();
    match &swarm {
        Some(s) => {
            d.total_pieces = s.total_pieces;
            d.have_pieces = s.have_pieces;
            d.inflight_pieces = s.inflight_pieces;
            d.availability = Some(s.distributed_copies);
        }
        None => {
            // Not running: our own pieces still show.
            let _ = t.with_metadata(|m| d.total_pieces = m.info.lengths().total_pieces());
        }
    }

    if want.cells > 0 {
        d.cells = match &swarm {
            Some(s) => s
                .cells
                .iter()
                .map(|c| Cell {
                    pieces: c.pieces,
                    have: c.have,
                    min_peers: c.min_peers,
                    mean_peers: if c.pieces == 0 {
                        0.0
                    } else {
                        c.sum_peers as f32 / c.pieces as f32
                    },
                    inflight_from: c.inflight_from,
                })
                .collect(),
            None => offline_cells(t, want.cells, &mut d),
        };
    }

    if want.pieces {
        d.pieces = match t.piece_map() {
            Some(p) => p
                .into_iter()
                .map(|p| Piece {
                    state: p.state.into(),
                    peers: p.peers,
                })
                .collect(),
            None => offline_pieces(t),
        };
        if want.piece_files {
            d.piece_files = piece_files(t);
        }
    }

    if want.peers
        && let Some(s) = &swarm
    {
        let now = Instant::now();
        let mut speeds = speeds.lock().unwrap();
        let total = s.total_pieces.max(1) as f32;
        d.peers = s
            .peers
            .iter()
            .map(|p| {
                let (down, up) = speeds.speed(id, p.addr, p.fetched_bytes, p.uploaded_bytes, now);
                Peer {
                    addr: p.addr,
                    client: p.client.clone().unwrap_or_default(),
                    utp: p.utp,
                    crypto: p.crypto.into(),
                    progress: (p.have_pieces as f32 / total).min(1.0),
                    down_speed: down,
                    up_speed: up,
                    fetched: p.fetched_bytes,
                    uploaded: p.uploaded_bytes,
                    source: p.source.into(),
                    response_ms: p.response_ms,
                }
            })
            .collect();
        speeds.keep(&d.peers.iter().map(|p| p.addr).collect());
    }

    if want.trackers || want.peers {
        let entries = t.shared().web_seeds.read().clone();
        let now = Instant::now();
        let mut speeds = speeds.lock().unwrap();
        d.web_seeds = entries
            .iter()
            .enumerate()
            .filter(|(_, w)| !w.removed())
            .map(|(i, w)| {
                let addr = membrane_engine::webseed::addr(i);
                let peer = swarm
                    .as_ref()
                    .and_then(|s| s.peers.iter().find(|p| p.addr == addr));
                let (down_speed, fetched) = match peer {
                    // The Peers page already took this tick's sample.
                    Some(p) if want.peers => (
                        d.peers
                            .iter()
                            .find(|q| q.addr == addr)
                            .map_or(0.0, |q| q.down_speed),
                        p.fetched_bytes,
                    ),
                    Some(p) => (
                        speeds
                            .speed(id, addr, p.fetched_bytes, p.uploaded_bytes, now)
                            .0,
                        p.fetched_bytes,
                    ),
                    None => (0.0, 0),
                };
                WebSeed {
                    url: w.seed.url.to_string(),
                    addr: Some(addr),
                    script: w.seed.kind == membrane_engine::webseed::WebSeedKind::Pieces,
                    error: w.error(),
                    connected: peer.is_some(),
                    down_speed,
                    fetched,
                }
            })
            .collect();
    }

    if want.trackers {
        d.trackers = trackers(t);
        let count = |src: PeerSource| {
            swarm
                .as_ref()
                .map_or(SourceCount::default(), |s| SourceCount {
                    known: s.known_by_source[src as usize],
                    connected: s.live_by_source[src as usize],
                })
        };
        let dht = session.dht();
        let public = !d.private;
        d.sources = Sources {
            dht: (public && dht.is_some()).then(|| count(PeerSource::Dht)),
            pex: public.then(|| count(PeerSource::Pex)),
            lsd: public.then(|| count(PeerSource::Lsd)),
            dht_nodes: dht.map(|d| d.node_count()),
            dht_scrape: (public && t.live().is_none())
                .then(|| dht_scrape(t))
                .flatten(),
        };
    }

    if want.files {
        d.files = files(t, (max, high));
        if want.file_paths {
            d.paths = file_paths(t);
        }
    }
    d
}

/// The pieces grid of a paused torrent: what we have, nothing about peers.
/// Cells cover pieces the same way as for a running torrent (see the engine's
/// `detail`).
fn offline_cells(t: &Torrent, cells: usize, d: &mut Detail) -> Vec<Cell> {
    let total = d.total_pieces as usize;
    if total == 0 {
        return Vec::new();
    }
    // Without the live bitfield, spread each file's progress over its pieces.
    let mut have = vec![false; total];
    let file_progress = t.file_progress();
    let _ = t.with_metadata(|m| {
        for (fi, done) in m.file_infos.iter().zip(file_progress.iter()) {
            if fi.len == 0 {
                continue;
            }
            let range = fi.piece_range_usize();
            let n = ((*done as f64 / fi.len as f64) * range.len() as f64).round() as usize;
            for p in range.take(n) {
                if let Some(h) = have.get_mut(p) {
                    *h = true;
                }
            }
        }
    });
    // Only pieces of the files being downloaded, as for a running torrent.
    let only = t.only_files();
    let mut picked = vec![only.is_none(); total];
    if let Some(only) = &only {
        let _ = t.with_metadata(|m| {
            for &f in only {
                if let Some(fi) = m.file_infos.get(f) {
                    for p in fi.piece_range_usize() {
                        if let Some(b) = picked.get_mut(p) {
                            *b = true;
                        }
                    }
                }
            }
        });
    }
    let mut shown: Vec<usize> = (0..total).filter(|&p| picked[p]).collect();
    if shown.is_empty() {
        shown = (0..total).collect();
    }
    d.total_pieces = shown.len() as u32;
    d.have_pieces = shown.iter().filter(|&&p| have[p]).count() as u32;
    let count = shown.len();
    let n = cells.max(1);
    (0..n)
        .map(|c| {
            let lo = c * count / n;
            let hi = ((c + 1) * count / n).max(lo + 1).min(count);
            let part = &shown[lo..hi];
            Cell {
                pieces: part.len() as u32,
                have: part.iter().filter(|&&p| have[p]).count() as u32,
                ..Default::default()
            }
        })
        .collect()
}

/// The files being downloaded, by index; `None` when all are.
pub(crate) fn picked_files(t: &Torrent) -> Option<Vec<bool>> {
    let only = t.only_files()?;
    let mut v = vec![false; only.iter().max().map_or(0, |m| m + 1)];
    for i in only {
        v[i] = true;
    }
    Some(v)
}

/// Which pieces we have, from each file's progress, and which are only in skipped files.
fn offline_have(t: &Torrent) -> (Vec<bool>, Vec<bool>) {
    let mut have = Vec::new();
    let mut wanted = Vec::new();
    let file_progress = t.file_progress();
    let only = picked_files(t);
    let _ = t.with_metadata(|m| {
        let total = m.info.lengths().total_pieces() as usize;
        have = vec![false; total];
        wanted = vec![only.is_none(); total];
        for (i, (fi, done)) in m.file_infos.iter().zip(file_progress.iter()).enumerate() {
            let range = fi.piece_range_usize();
            if only
                .as_ref()
                .is_some_and(|o| o.get(i).copied().unwrap_or(false))
            {
                for p in range.clone() {
                    if let Some(w) = wanted.get_mut(p) {
                        *w = true;
                    }
                }
            }
            if fi.len == 0 {
                continue;
            }
            let n = ((*done as f64 / fi.len as f64) * range.len() as f64).round() as usize;
            for p in range.take(n) {
                if let Some(h) = have.get_mut(p) {
                    *h = true;
                }
            }
        }
    });
    (have, wanted)
}

/// The piece map of a paused torrent: what we have, nothing about peers.
fn offline_pieces(t: &Torrent) -> Vec<Piece> {
    let (have, wanted) = offline_have(t);
    have.iter()
        .zip(&wanted)
        .map(|(&h, &w)| Piece {
            state: match (h, w) {
                (true, _) => PieceMark::Have,
                (false, true) => PieceMark::Missing,
                (false, false) => PieceMark::Skipped,
            },
            peers: 0,
        })
        .collect()
}

fn piece_files(t: &Torrent) -> Vec<PieceFile> {
    let only = picked_files(t);
    t.with_metadata(|m| {
        let files = m.file_infos.iter().enumerate();
        let mut out = Vec::with_capacity(m.file_infos.len());
        out.extend(files.filter(|(_, fi)| !fi.attrs.padding).map(|(i, fi)| {
            let r = &fi.piece_range;
            PieceFile {
                index: i as u32,
                len: fi.len,
                first_piece: r.start,
                pieces: (r.end - r.start).max(1),
                skipped: only
                    .as_ref()
                    .is_some_and(|o| !o.get(i).copied().unwrap_or(false)),
            }
        }));
        out
    })
    .unwrap_or_default()
}

/// The DHT's estimate of the swarm from its last scrape (BEP 33): seeds, peers.
pub(crate) fn dht_scrape(t: &Torrent) -> Option<(u32, u32)> {
    t.shared()
        .kept
        .dht_scrape
        .lock()
        .and_then(|(c, _)| c)
        .map(|c| (c.seeds, c.peers))
}

fn save_path(t: &Torrent) -> PathBuf {
    t.output_folder().to_owned()
}

fn trackers(t: &Torrent) -> Vec<Tracker> {
    let now = Instant::now();
    let running = t.live().is_some();
    let mut out: Vec<Tracker> = t
        .shared()
        .kept
        .tracker_report
        .snapshot()
        .into_iter()
        .map(|r| {
            let (status, message) = match (&r.state, running) {
                (_, false) | (TrackerState::Stopped, _) => (TrackerStatus::Stopped, None),
                (TrackerState::Updating, _) => (TrackerStatus::Updating, None),
                (TrackerState::Working, _) => (TrackerStatus::Working, None),
                (TrackerState::Error(e), _) => {
                    let msg = tracker_error(e);
                    let status = if msg == "Timed out" {
                        TrackerStatus::TimedOut
                    } else {
                        TrackerStatus::Error
                    };
                    (status, Some(msg))
                }
            };
            Tracker {
                url: r.url,
                status,
                message,
                seeds: r.seeders,
                leeches: r.leechers,
                // Only meaningful once the tracker has answered.
                peers: r.seeders.map(|_| r.peers),
                next_announce: running
                    .then_some(r.next_announce)
                    .flatten()
                    .map(|at| at.saturating_duration_since(now)),
                scraped: (!running)
                    .then_some(r.scraped)
                    .flatten()
                    .map(|at| now.saturating_duration_since(at)),
            }
        })
        .collect();
    // Trackers of a torrent that hasn't run since the app started aren't in the report yet.
    let known: Vec<String> = t
        .shared()
        .trackers
        .read()
        .iter()
        .map(|u| u.to_string())
        .collect();
    for url in known {
        if !out.iter().any(|t| t.url == url) {
            out.push(Tracker {
                url,
                status: TrackerStatus::Stopped,
                message: None,
                seeds: None,
                leeches: None,
                peers: None,
                next_announce: None,
                scraped: None,
            });
        }
    }
    // The torrent keeps its trackers in a set, so there is no order to keep: A to Z.
    out.sort_by(|a, b| a.url.cmp(&b.url));
    out
}

/// A tracker error in a few words.
pub fn tracker_error(e: &str) -> String {
    let lower = e.to_ascii_lowercase();
    if lower.contains("timeout") || lower.contains("timed out") {
        return "Timed out".into();
    }
    if lower.contains("error looking up")
        || lower.contains("dns error")
        || lower.contains("zero addresses")
    {
        return "Host not found".into();
    }
    if lower.contains("connection refused")
        || lower.contains("os error 111")
        || lower.contains("os error 10061")
    {
        return "Connection refused".into();
    }
    if let Some(i) = lower.find("failure reason: ") {
        let reason = e[i + "failure reason: ".len()..].trim();
        return crate::friendly_error(reason);
    }
    if let Some(i) = lower.find("tracker responded with ") {
        let code: String = e[i + "tracker responded with ".len()..]
            .chars()
            .filter(|c| c.is_ascii_digit())
            .take(3)
            .collect();
        return format!("HTTP {code}");
    }
    crate::friendly_error(e)
}

/// Where each file is inside the torrent, in the order of [`files`].
fn file_paths(t: &Torrent) -> Paths {
    let renamed = t.shared().renamed_files();
    let mut paths = Paths::default();
    let _ = t.with_metadata(|m| {
        for (index, fd) in m.info.iter_file_details().enumerate() {
            if fd.attrs().padding {
                continue;
            }
            match renamed.get(&index) {
                Some(p) => paths.push(p.components().map(|c| c.as_os_str().to_string_lossy())),
                None => paths.push(fd.filename.iter_components()),
            }
        }
    });
    paths
}

/// The paths of these files (by their index, going up) inside the torrent, folders joined with
/// "/"; a renamed file by its new name.
pub(crate) fn some_paths(t: &Torrent, files: &[u32]) -> Vec<String> {
    let renamed = t.shared().renamed_files();
    let join = |names: &mut dyn Iterator<Item = Cow<'_, str>>| names.collect::<Vec<_>>().join("/");
    t.with_metadata(|m| {
        let mut all = m.info.iter_file_details().enumerate();
        files
            .iter()
            .filter_map(|&index| all.find(|(i, _)| *i == index as usize))
            .map(|(index, fd)| match renamed.get(&index) {
                Some(p) => join(&mut p.components().map(|c| c.as_os_str().to_string_lossy())),
                None => join(&mut fd.filename.iter_components()),
            })
            .collect()
    })
    .unwrap_or_default()
}

fn files(t: &Torrent, (max, high): (&[usize], &[usize])) -> Vec<File> {
    let file_progress = t.file_progress();
    // Look-up tables: `contains` on the lists would be quadratic for big torrents.
    let mark = |list: &[usize]| {
        let mut v = vec![false; list.iter().max().map_or(0, |m| m + 1)];
        for &i in list {
            if let Some(b) = v.get_mut(i) {
                *b = true;
            }
        }
        v
    };
    let only = t.only_files().map(|o| mark(&o));
    let high = mark(high);
    let max = mark(max);
    let reused = t.shared().kept.reused_files();
    t.with_metadata(|m| {
        // Room for all at once: a list that grows is copied over and over, each second.
        let mut out = Vec::with_capacity(m.file_infos.len());
        let files = m.file_infos.iter().enumerate();
        out.extend(
            files
                .filter(|(_, fd)| !fd.attrs.padding)
                .map(|(index, fd)| {
                    let skipped = only
                        .as_ref()
                        .is_some_and(|o| !o.get(index).copied().unwrap_or(false));
                    File {
                        index,
                        len: fd.len,
                        done: file_progress.get(index).copied().unwrap_or(0),
                        priority: if skipped {
                            Priority::Skip
                        } else if max.get(index).copied().unwrap_or(false) {
                            Priority::Max
                        } else if high.get(index).copied().unwrap_or(false) {
                            Priority::High
                        } else {
                            Priority::Normal
                        },
                        from: reused.get(&index).cloned(),
                    }
                }),
        );
        out
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracker_errors_read_well() {
        assert_eq!(tracker_error("timeout connecting"), "Timed out");
        assert_eq!(
            tracker_error("error looking up hostname tracker.moonforge.example"),
            "Host not found"
        );
        assert_eq!(
            tracker_error("tracker returned failure. Failure reason: unregistered torrent"),
            "Unregistered torrent"
        );
        assert_eq!(
            tracker_error("tracker responded with 404 Not Found"),
            "HTTP 404"
        );
    }

    #[test]
    fn peer_speed_from_counters() {
        let mut s = PeerSpeeds::default();
        let a: SocketAddr = "10.0.0.1:6881".parse().unwrap();
        let t0 = Instant::now();
        assert_eq!(s.speed(1, a, 0, 0, t0), (0.0, 0.0));
        let (d, _) = s.speed(1, a, 1_000_000, 0, t0 + Duration::from_secs(1));
        assert!((d - 1_000_000.0).abs() < 1.0);
        // Another torrent forgets the old counters.
        assert_eq!(s.speed(2, a, 5, 5, t0 + Duration::from_secs(2)), (0.0, 0.0));
    }
}
