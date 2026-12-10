//! What the detail bubble shows for one torrent: pieces, peers, trackers, peer
//! sources and files. Built on demand for the selected torrent only.

use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use membrane_engine::bt::{
    ManagedTorrent, Session,
    membrane::{PeerSource, SwarmDetail, TrackerState},
};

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
}

#[derive(Debug, Clone, Default)]
pub struct Detail {
    pub id: usize,
    pub info_hash: String,
    /// Where the files are (the torrent's own folder for multi-file torrents).
    pub save_path: PathBuf,
    pub total_pieces: u32,
    pub have_pieces: u32,
    pub inflight_pieces: u32,
    /// Full copies among connected peers. `None` when not running.
    pub availability: Option<f32>,
    pub cells: Vec<Cell>,
    pub peers: Vec<Peer>,
    pub trackers: Vec<Tracker>,
    pub sources: Sources,
    pub files: Vec<File>,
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

impl From<membrane_engine::bt::peer_wire::WireCrypto> for Crypto {
    fn from(c: membrane_engine::bt::peer_wire::WireCrypto) -> Self {
        use membrane_engine::bt::peer_wire::WireCrypto as W;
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
}

/// Known and connected peers by where they were found. `None` when that source is off.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sources {
    pub dht: Option<SourceCount>,
    pub pex: Option<SourceCount>,
    pub lsd: Option<SourceCount>,
    /// DHT routing table size.
    pub dht_nodes: Option<usize>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SourceCount {
    pub known: u32,
    pub connected: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Priority {
    High,
    #[default]
    Normal,
    Skip,
}

#[derive(Debug, Clone, PartialEq)]
pub struct File {
    /// Index in the torrent, as `Engine::set_priority` expects it.
    pub index: usize,
    /// Path inside the torrent, one entry per folder level.
    pub path: Vec<String>,
    pub len: u64,
    pub done: u64,
    pub priority: Priority,
}

/// Remembers byte counters between calls, to turn them into per-peer speeds.
#[derive(Default)]
pub(crate) struct PeerSpeeds {
    torrent: Option<usize>,
    last: HashMap<SocketAddr, (u64, u64, Instant, f64, f64)>,
}

impl PeerSpeeds {
    /// Smoothed speeds (bytes/s) for this peer; forgets peers of other torrents.
    fn speed(&mut self, id: usize, addr: SocketAddr, down: u64, up: u64, now: Instant) -> (f64, f64) {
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
    t: &ManagedTorrent,
    want: Want,
    speeds: &Mutex<PeerSpeeds>,
    high: &[usize],
) -> Detail {
    let mut d = Detail {
        id,
        info_hash: t.info_hash().as_string(),
        save_path: save_path(t),
        private: t.with_metadata(|m| m.info.info().private).unwrap_or(false),
        file_count: t
            .with_metadata(|m| m.info.iter_file_details().filter(|f| !f.attrs().padding).count())
            .unwrap_or(0),
        tracker_count: t.shared().trackers.read().len(),
        live: t.live().is_some(),
        ..Default::default()
    };

    // One pass over every peer's bitfield: skip it when nothing shown needs it.
    let swarm: Option<SwarmDetail> = (want.cells > 0 || want.peers || want.trackers)
        .then(|| t.membrane_detail(want.cells.max(1), want.peers))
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
                }
            })
            .collect();
        speeds.keep(&d.peers.iter().map(|p| p.addr).collect());
    }

    if want.trackers {
        d.trackers = trackers(t);
        let count = |src: PeerSource| {
            swarm.as_ref().map_or(SourceCount::default(), |s| SourceCount {
                known: s.known_by_source[src as usize],
                connected: s.live_by_source[src as usize],
            })
        };
        let dht = session.get_dht();
        let public = !d.private;
        d.sources = Sources {
            dht: (public && dht.is_some()).then(|| count(PeerSource::Dht)),
            pex: public.then(|| count(PeerSource::Pex)),
            lsd: public.then(|| count(PeerSource::Lsd)),
            dht_nodes: dht.map(|d| {
                let s = d.stats();
                s.routing_table_size + s.routing_table_size_v6
            }),
        };
    }

    if want.files {
        let renamed = if want.file_paths {
            session.membrane_renamed_files(t.info_hash())
        } else {
            HashMap::new()
        };
        d.files = files(t, high, want.file_paths, &renamed);
    }
    d
}

/// The pieces grid of a paused torrent: what we have, nothing about peers.
/// Cells cover pieces the same way as for a running torrent (see librqbit's
/// `membrane_detail`).
fn offline_cells(t: &ManagedTorrent, cells: usize, d: &mut Detail) -> Vec<Cell> {
    let total = d.total_pieces as usize;
    if total == 0 {
        return Vec::new();
    }
    // Without the live bitfield, spread each file's progress over its pieces.
    let mut have = vec![false; total];
    let stats = t.stats();
    let _ = t.with_metadata(|m| {
        for (fi, done) in m.file_infos.iter().zip(stats.file_progress.iter()) {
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

fn save_path(t: &ManagedTorrent) -> PathBuf {
    t.output_folder().to_owned()
}

fn trackers(t: &ManagedTorrent) -> Vec<Tracker> {
    let now = Instant::now();
    let running = t.live().is_some();
    let mut out: Vec<Tracker> = t
        .shared()
        .membrane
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
    if lower.contains("error looking up") || lower.contains("dns error") || lower.contains("zero addresses") {
        return "Host not found".into();
    }
    if lower.contains("connection refused") || lower.contains("os error 111") || lower.contains("os error 10061") {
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

fn files(
    t: &ManagedTorrent,
    high: &[usize],
    paths: bool,
    renamed: &HashMap<usize, std::path::PathBuf>,
) -> Vec<File> {
    let stats = t.stats();
    // Look-up tables: `contains` on the lists was quadratic for big torrents.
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
    t.with_metadata(|m| {
        m.info
            .iter_file_details()
            .enumerate()
            .filter(|(_, fd)| !fd.attrs().padding)
            .map(|(index, fd)| {
                let skipped = only
                    .as_ref()
                    .is_some_and(|o| !o.get(index).copied().unwrap_or(false));
                File {
                    index,
                    path: match (paths, renamed.get(&index)) {
                        (false, _) => Vec::new(),
                        (true, Some(p)) => p
                            .components()
                            .map(|c| c.as_os_str().to_string_lossy().into_owned())
                            .collect(),
                        (true, None) => fd.filename.to_vec(),
                    },
                    len: fd.len,
                    done: stats.file_progress.get(index).copied().unwrap_or(0),
                    priority: if skipped {
                        Priority::Skip
                    } else if high.get(index).copied().unwrap_or(false) {
                        Priority::High
                    } else {
                        Priority::Normal
                    },
                }
            })
            .collect()
    })
    .unwrap_or_default()
}

/// Saved high-priority files, one line per torrent: `<info hash> <index>,<index>…`.
/// librqbit doesn't keep priorities in its session, so Membrane does.
pub(crate) struct PriorityStore {
    path: Option<PathBuf>,
    pub map: HashMap<String, Vec<usize>>,
}

impl PriorityStore {
    pub fn load(dir: Option<&Path>) -> Self {
        let path = dir.map(|d| d.join("priorities.txt"));
        let mut map = HashMap::new();
        if let Some(text) = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()) {
            for line in text.lines() {
                let Some((hash, list)) = line.split_once(' ') else {
                    continue;
                };
                let files: Vec<usize> = list.split(',').filter_map(|s| s.trim().parse().ok()).collect();
                if !files.is_empty() {
                    map.insert(hash.to_owned(), files);
                }
            }
        }
        Self { path, map }
    }

    pub fn save(&self) {
        let Some(path) = &self.path else { return };
        let mut lines: Vec<String> = self
            .map
            .iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, v)| {
                let list: Vec<String> = v.iter().map(|i| i.to_string()).collect();
                format!("{k} {}", list.join(","))
            })
            .collect();
        lines.sort();
        let tmp = path.with_extension("tmp");
        let text = lines.join("\n") + "\n";
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

/// Torrents that download their pieces in order: one info hash per line
/// (`sequential.txt`). librqbit only keeps it in memory.
pub(crate) struct SequentialStore {
    path: Option<PathBuf>,
    pub set: std::collections::BTreeSet<String>,
}

impl SequentialStore {
    pub fn load(dir: Option<&Path>) -> Self {
        let path = dir.map(|d| d.join("sequential.txt"));
        let set = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|t| t.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect())
            .unwrap_or_default();
        Self { path, set }
    }

    /// Turn it on or off for a torrent; saved at once when it changes.
    pub fn set(&mut self, hash: &str, on: bool) {
        let changed = if on { self.set.insert(hash.to_owned()) } else { self.set.remove(hash) };
        if changed {
            self.save();
        }
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        let tmp = path.with_extension("tmp");
        let text: String = self.set.iter().map(|h| format!("{h}\n")).collect();
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

/// Renamed files, one line per file: `<info hash>\t<index>\t<path inside the torrent>`
/// with `/` between folders. librqbit only keeps renames in memory.
pub(crate) struct RenameStore {
    path: Option<PathBuf>,
    pub map: HashMap<String, HashMap<usize, PathBuf>>,
}

impl RenameStore {
    pub fn load(dir: Option<&Path>) -> Self {
        let path = dir.map(|d| d.join("renames.txt"));
        let mut map: HashMap<String, HashMap<usize, PathBuf>> = HashMap::new();
        if let Some(text) = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()) {
            for line in text.lines() {
                let mut parts = line.splitn(3, '\t');
                let (Some(hash), Some(index), Some(rel)) = (parts.next(), parts.next(), parts.next()) else {
                    continue;
                };
                let Ok(index) = index.parse::<usize>() else { continue };
                if rel.is_empty() {
                    continue;
                }
                let rel: PathBuf = rel.split('/').collect();
                map.entry(hash.to_owned()).or_default().insert(index, rel);
            }
        }
        Self { path, map }
    }

    pub fn set(&mut self, hash: &str, file: usize, rel: Option<PathBuf>) {
        let m = self.map.entry(hash.to_owned()).or_default();
        match rel {
            Some(p) => {
                m.insert(file, p);
            }
            None => {
                m.remove(&file);
            }
        }
        if m.is_empty() {
            self.map.remove(hash);
        }
    }

    /// The same table keyed the way librqbit wants it.
    pub fn for_session(&self) -> HashMap<membrane_engine::bt::dht::Id20, HashMap<usize, PathBuf>> {
        self.map
            .iter()
            .filter_map(|(h, m)| Some((h.parse().ok()?, m.clone())))
            .collect()
    }

    pub fn save(&self) {
        let Some(path) = &self.path else { return };
        let mut lines: Vec<String> = Vec::new();
        for (hash, files) in &self.map {
            for (i, rel) in files {
                let parts: Vec<String> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                lines.push(format!("{hash}\t{i}\t{}", parts.join("/")));
            }
        }
        lines.sort();
        let tmp = path.with_extension("tmp");
        let text = lines.join("\n") + "\n";
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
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
        assert_eq!(tracker_error("tracker responded with 404 Not Found"), "HTTP 404");
    }

    #[test]
    fn renames_round_trip() {
        let dir = std::env::temp_dir().join(format!("membrane-ren-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hash = "0123456789abcdef0123456789abcdef01234567";
        let mut s = RenameStore::load(Some(&dir));
        s.set(hash, 2, Some(["Starfall", "chapter one.cbz"].iter().collect()));
        s.save();
        let s = RenameStore::load(Some(&dir));
        let want: PathBuf = ["Starfall", "chapter one.cbz"].iter().collect();
        assert_eq!(s.map[hash].get(&2), Some(&want));
        assert_eq!(s.for_session().len(), 1);
        let mut s = s;
        s.set(hash, 2, None);
        assert!(s.map.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn priorities_round_trip() {
        let dir = std::env::temp_dir().join(format!("membrane-prio-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = PriorityStore::load(Some(&dir));
        s.map.insert("ab12".into(), vec![3, 1]);
        s.save();
        let s = PriorityStore::load(Some(&dir));
        assert_eq!(s.map.get("ab12"), Some(&vec![3, 1]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sequential_store_round_trip() {
        let dir = std::env::temp_dir().join(format!("membrane-seq-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = SequentialStore::load(Some(&dir));
        s.set("ab12", true);
        s.set("cd34", true);
        s.set("ab12", false);
        let s = SequentialStore::load(Some(&dir));
        assert_eq!(s.set.iter().collect::<Vec<_>>(), vec!["cd34"]);
        std::fs::remove_dir_all(&dir).unwrap();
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
