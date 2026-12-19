//! What a torrent keeps across pauses (speed caps, file priorities, renames, the parts
//! that run it) and what the detail tabs show of it (pieces, peers, peer sources). The
//! detail is read on demand, about once a second, only for the torrent the user looks at.

use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
};

pub use crate::tracker::{TrackerReport, TrackerState, TrackerStatus};

/// Where a peer's address came from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum PeerSource {
    /// Handed in directly (initial peers, magnet hints, resolving the magnet).
    #[default]
    Other = 0,
    Tracker = 1,
    Dht = 2,
    Pex = 3,
    Lsd = 4,
    /// It connected to us.
    Incoming = 5,
}

impl PeerSource {
    pub const COUNT: usize = 6;

    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Tracker,
            2 => Self::Dht,
            3 => Self::Pex,
            4 => Self::Lsd,
            5 => Self::Incoming,
            _ => Self::Other,
        }
    }
}

/// Per-torrent state that lives as long as the torrent, across pauses.
#[derive(Debug)]
pub struct MembraneTorrentInfo {
    pub tracker_report: Arc<TrackerReport>,
    /// Source of the address the peer adder is about to receive. The peer stream is
    /// one merged stream; each source stamps this right before its address comes out,
    /// and the adder reads it right after, in the same task.
    next_source: AtomicU8,
    /// Files to fetch before all others, in the order given.
    pub(crate) high_priority_files: parking_lot::Mutex<Vec<usize>>,
    /// Files to fetch before anything else: while one is unfinished, no other file's
    /// pieces are asked for.
    pub(crate) max_priority_files: parking_lot::Mutex<Vec<usize>>,
    /// This torrent's own speed caps and byte counts, on top of the session's. Kept here
    /// so they survive pauses (a new live state is made on every resume).
    pub(crate) traffic: Arc<dyn crate::traffic::Traffic>,
    /// Makes the piece picker each time the torrent starts.
    pub(crate) picker: Arc<dyn crate::picker::PiecePickerFactory>,
    /// Makes the choker each time the torrent starts.
    pub(crate) choker: Arc<dyn crate::choke::ChokerFactory>,
    /// Runs the peer connections.
    pub(crate) wire: Arc<dyn crate::wire::PeerWire>,
    /// Download pieces in order (for watching a video while it downloads).
    pub(crate) sequential: AtomicBool,
    /// Files the user renamed: file index → path inside the torrent's folder. Read by the
    /// storage when it opens the files.
    pub(crate) renamed: parking_lot::Mutex<std::collections::HashMap<usize, std::path::PathBuf>>,
    /// Its files are being moved or renamed (`Session::membrane_change_files`): it can't
    /// start until that is over.
    pub(crate) changing_files: AtomicBool,
    /// Its metadata was fetched from peers (a magnet link) in this run.
    pub(crate) from_magnet: AtomicBool,
    /// The DHT's last estimate of its swarm (BEP 33) while it wasn't running, and when it
    /// was last asked (`None` counts: no node knew it yet).
    pub dht_scrape: parking_lot::Mutex<Option<(Option<crate::dht::DhtScrape>, std::time::Instant)>>,
    /// Files taken from another torrent when it was added (BEP 38): file index → that
    /// torrent's name. Kept only for files the first check found whole.
    pub(crate) reused: parking_lot::Mutex<std::collections::HashMap<usize, String>>,
}

impl MembraneTorrentInfo {
    pub(crate) fn new(
        traffic: Arc<dyn crate::traffic::Traffic>,
        picker: Arc<dyn crate::picker::PiecePickerFactory>,
        choker: Arc<dyn crate::choke::ChokerFactory>,
        wire: Arc<dyn crate::wire::PeerWire>,
    ) -> Self {
        Self {
            tracker_report: Default::default(),
            next_source: Default::default(),
            high_priority_files: Default::default(),
            max_priority_files: Default::default(),
            traffic,
            picker,
            choker,
            wire,
            sequential: Default::default(),
            renamed: Default::default(),
            changing_files: Default::default(),
            from_magnet: Default::default(),
            dht_scrape: Default::default(),
            reused: Default::default(),
        }
    }

    pub(crate) fn stamp(&self, source: PeerSource) {
        self.next_source.store(source as u8, Ordering::Relaxed);
    }

    pub(crate) fn take_stamp(&self) -> PeerSource {
        PeerSource::from_u8(self.next_source.swap(0, Ordering::Relaxed))
    }

    pub fn high_priority_files(&self) -> Vec<usize> {
        self.high_priority_files.lock().clone()
    }

    /// Files taken from another torrent when it was added: file index → its name.
    pub fn reused_files(&self) -> std::collections::HashMap<usize, String> {
        self.reused.lock().clone()
    }

    pub fn max_priority_files(&self) -> Vec<usize> {
        self.max_priority_files.lock().clone()
    }

    pub fn sequential(&self) -> bool {
        self.sequential.load(Ordering::Relaxed)
    }
}

/// One cell of the pieces grid: a fixed run of pieces.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SwarmCell {
    /// Pieces in this cell.
    pub pieces: u32,
    /// Of those, pieces we have.
    pub have: u32,
    /// Live peers that have the rarest piece of this cell.
    pub min_peers: u32,
    /// Live peers that have each piece, summed over the cell (divide by `pieces` for the mean).
    pub sum_peers: u32,
    /// A peer currently sending a piece of this cell.
    pub inflight_from: Option<SocketAddr>,
}

#[derive(Debug, Clone)]
pub struct SwarmPeer {
    pub addr: SocketAddr,
    pub client: Option<String>,
    pub utp: bool,
    pub crypto: crate::wire::WireCrypto,
    pub source: PeerSource,
    /// Bytes received from and sent to this peer since it was first seen.
    pub fetched_bytes: u64,
    pub uploaded_bytes: u64,
    /// Pieces the peer says it has.
    pub have_pieces: u32,
    /// How fast it answers a request (ms, smoothed); `None` until it has answered one.
    pub response_ms: Option<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct SwarmDetail {
    pub total_pieces: u32,
    pub have_pieces: u32,
    pub inflight_pieces: u32,
    /// Full copies of the torrent among live peers, like other clients' "availability":
    /// the rarest piece's peer count plus the share of pieces more common than that.
    pub distributed_copies: f32,
    /// Always `cells` long. A cell has a run of pieces, or, in torrents with fewer
    /// pieces than cells, shares one piece with its neighbours.
    pub cells: Vec<SwarmCell>,
    /// Live peers. Empty unless asked for.
    pub peers: Vec<SwarmPeer>,
    /// Known peers (any state) and live peers by where they came from, indexed by `PeerSource as usize`.
    pub known_by_source: [u32; PeerSource::COUNT],
    pub live_by_source: [u32; PeerSource::COUNT],
}

/// One piece for the piece map: where it stands and how many live peers have it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SwarmPiece {
    pub state: PieceState,
    /// Live peers that have it.
    pub peers: u16,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PieceState {
    #[default]
    Missing,
    Have,
    /// Someone is sending it right now.
    Arriving,
    /// Only in files that are skipped: not wanted.
    Skipped,
}

/// An address on the public internet: not loopback, private, link-local, CGNAT or
/// unique-local. Set `MEMBRANE_TEST_LOCAL_IS_PUBLIC=1` to count local peers too
/// (local swarm tests of the port check).
pub fn is_public_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    static LOCAL_IS_PUBLIC: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *LOCAL_IS_PUBLIC.get_or_init(|| std::env::var_os("MEMBRANE_TEST_LOCAL_IS_PUBLIC").is_some())
    {
        return true;
    }
    let ip = match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
        v4 => v4,
    };
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || (a == 100 && (64..128).contains(&b)))
        }
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80)
        }
    }
}

#[cfg(test)]
mod membrane_tests {
    #[test]
    fn public_addresses() {
        use super::is_public_ip;
        for local in [
            "127.0.0.1",
            "192.168.1.5",
            "10.0.0.2",
            "100.64.3.1",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:192.168.0.9",
        ] {
            assert!(!is_public_ip(local.parse().unwrap()), "{local}");
        }
        for public in ["203.0.113.7", "2001:db8::5", "::ffff:198.51.100.1"] {
            assert!(is_public_ip(public.parse().unwrap()), "{public}");
        }
    }
}
