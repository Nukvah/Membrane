//! Swarm recording: a hidden mode that writes down how the swarm of a downloading torrent
//! behaves (peer speeds, churn, choking, round trips, piece rarity over time), so the bench
//! swarms can be fitted to real ones. Nothing about who is in the swarm or what is shared:
//! peers are numbers counted from 1 in each recording, and no address, port, peer id,
//! client name, info hash, file name, tracker address or time of day is written.
//!
//! The download loop owns one [`Recorder`] per recorded torrent and calls it for each
//! event; with recording off there is no recorder and each hook is one `if`. The file
//! format is in [`format`]; `swarmbench dump FILE` prints a recording as text.
//!
//! Records gather in memory and are written every 30 s as one zstd frame, so no
//! compressor is kept between writes: a recording costs its few kilobytes of records and
//! its peer table, and a crash loses at most the last 30 s.

pub mod format;

use std::{
    collections::HashMap,
    fs::File,
    io::Write,
    net::SocketAddr,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use tracing::{debug, info, warn};

use self::format::{Flag, Header, PieceSet, Record};
use crate::meta::ChunkInfo;
use crate::torrent::info::PeerSource;

pub use self::format::{
    DIAL_HANDSHAKE, DIAL_OTHER, DIAL_REFUSED, DIAL_TIMEOUT, LEFT_ERROR, LEFT_THEM, LEFT_TIMEOUT,
    LEFT_US,
};

/// A recording ends this long after the download finished.
const SEED_AFTER_FINISH: Duration = Duration::from_secs(10 * 60);
/// Written out this often, so a crash loses at most this much.
const FLUSH_EVERY: Duration = Duration::from_secs(30);
/// Written out sooner if this much is waiting (a huge swarm).
const FLUSH_BYTES: usize = 256 * 1024;
/// zstd level.
const LEVEL: i32 = 3;
/// A recording stops at this size.
const MAX_BYTES: u64 = 20 * 1024 * 1024;
/// Past this many bytes in an hour (counted from the start, at least an hour), the
/// recording turns lean.
const LEAN_PER_HOUR: u64 = 1024 * 1024;
/// A peer's speed is written when it changed (by a step, about 7 %), or this long after.
const SPEED_AT_LEAST: Duration = Duration::from_secs(10);
/// How often speeds are looked at; lean: every 5 s.
const SPEED_EVERY_LEAN: u32 = 5;
/// Round trips: lowest and median over this long; lean: 30 s.
const RTT_EVERY: Duration = Duration::from_secs(5);
const RTT_EVERY_LEAN: Duration = Duration::from_secs(30);
/// Failed dials are counted over this long.
const DIALS_EVERY: Duration = Duration::from_secs(10);
/// New peer addresses are counted over this long.
const FOUND_EVERY: Duration = Duration::from_secs(60);
/// A request with no block after this long is forgotten (cancelled, or lost).
const ASKED_FORGET: Duration = Duration::from_secs(60);
/// At most this many requests per peer are timed.
const ASKED_MAX: usize = 1024;
/// A peer stalls when no block came for twice its usual time between blocks, and at
/// least this long.
const STALL_MIN: Duration = Duration::from_secs(1);
/// A peer whose speed isn't known yet stalls after this long without a block.
const STALL_UNKNOWN: Duration = Duration::from_secs(4);

/// What the recording is of: everything the header holds but the version.
pub struct RecordingStart {
    pub piece_len: u32,
    pub pieces: u32,
    pub flags: u32,
    pub have: u32,
    pub wanted: u32,
    pub app_version: String,
}

/// What the download loop knows of a connected peer each tick.
pub struct PeerNow {
    pub addr: SocketAddr,
    pub choked: bool,
    pub asked: usize,
    /// Bytes a second it sends us (0 if not known yet).
    pub rate: f64,
    /// Its byte counters, for the speeds.
    pub fetched: u64,
    pub uploaded: u64,
}

/// A tracker's last answer, numbered by its place in the torrent's list.
pub struct TrackerNow {
    pub answers: u32,
    pub seeds: u32,
    pub leechers: u32,
    pub peers: u32,
    pub interval_s: u32,
}

/// One connected peer, as the recorder sees it.
struct RecPeer {
    n: u32,
    joined: Instant,
    /// HAVEs since the last second, to write together.
    haves: Vec<u32>,
    /// Byte counters at the last speed look.
    fetched: u64,
    uploaded: u64,
    looked: Instant,
    /// The speed bytes last written, and when.
    down: Option<u8>,
    up: Option<u8>,
    busy: bool,
    written: Option<Instant>,
    /// Kept busy since the last speed look: unchoked, with requests out.
    busy_now: bool,
    /// Requests out and when they went.
    asked: HashMap<(u32, u32), Instant>,
    /// Round trips since the last write, in ms.
    rtts: Vec<u32>,
    /// When a block last came, or nothing was expected.
    progress: Instant,
    /// Stalled since then.
    stalled: Option<Instant>,
    /// Why we let it go, if we did.
    dropped: Option<u8>,
    /// The client name last written.
    client: Option<String>,
}

/// Records one torrent's swarm to one file.
pub struct Recorder {
    path: PathBuf,
    /// The file, until the recording ends.
    out: Option<File>,
    /// Bytes in the file.
    written: u64,
    /// Records not yet written. Each flush compresses them into one zstd frame, so no
    /// compressor stays in memory between flushes.
    buf: Vec<u8>,
    start: Instant,
    /// Time of the last record, in ms from the start.
    last_ms: u64,
    /// Every address seen, and its number.
    numbers: HashMap<SocketAddr, u32>,
    peers: HashMap<SocketAddr, RecPeer>,
    lean: bool,
    finished_at: Option<Instant>,
    seconds: u32,
    flushed: Instant,
    rtt_written: Instant,
    dials: [u32; 4],
    dials_written: Instant,
    found: [u32; PeerSource::COUNT],
    found_written: Instant,
    trackers: Vec<u32>,
    limits: Option<[u32; 4]>,
    /// Pieces the recording knows about, for piece sets.
    pieces: u32,
    /// Peers from the internet that have connected to us, last we heard.
    incoming: u32,
}

impl Recorder {
    /// Starts a recording in `dir`, named by a random number. `None` (logged) if the file
    /// can't be made.
    pub fn start(dir: &Path, what: RecordingStart) -> Option<Self> {
        match Self::try_start(dir, what) {
            Ok(r) => {
                info!(file = %r.path.display(), "recording the swarm");
                Some(r)
            }
            Err(e) => {
                warn!(dir = %dir.display(), "can't start a swarm recording: {e:#}");
                None
            }
        }
    }

    fn try_start(dir: &Path, what: RecordingStart) -> anyhow::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(format!("{:016x}.mbsr", rand::random::<u64>()));
        let mut file = File::create_new(&path)?;
        let mut header = Vec::new();
        Header {
            app_version: what.app_version,
            os: if cfg!(windows) {
                format::OS_WINDOWS
            } else if cfg!(target_os = "linux") {
                format::OS_LINUX
            } else {
                format::OS_OTHER
            },
            piece_len: what.piece_len,
            pieces: what.pieces,
            flags: what.flags,
            have: what.have,
            wanted: what.wanted,
        }
        .write(&mut header)?;
        file.write_all(&header)?;
        let now = Instant::now();
        Ok(Self {
            path,
            out: Some(file),
            written: header.len() as u64,
            buf: Vec::with_capacity(4096),
            start: now,
            last_ms: 0,
            numbers: HashMap::new(),
            peers: HashMap::new(),
            lean: false,
            finished_at: None,
            seconds: 0,
            flushed: now,
            rtt_written: now,
            dials: [0; 4],
            dials_written: now,
            found: [0; PeerSource::COUNT],
            found_written: now,
            trackers: Vec::new(),
            limits: None,
            pieces: what.pieces,
            incoming: 0,
        })
    }

    fn put(&mut self, rec: Record) {
        let ms = u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let ms = ms.max(self.last_ms);
        rec.write(ms - self.last_ms, &mut self.buf);
        self.last_ms = ms;
    }

    fn number(&mut self, addr: SocketAddr) -> u32 {
        let next = u32::try_from(self.numbers.len() + 1).unwrap_or(u32::MAX);
        *self.numbers.entry(addr).or_insert(next)
    }

    fn n(&self, addr: SocketAddr) -> Option<u32> {
        self.peers.get(&addr).map(|p| p.n)
    }

    /// A peer is up. `fetched` and `uploaded` are its byte counters now: they count over
    /// all its connections, so a peer back after a reconnect starts from them, not from 0
    /// (which once showed a speed of thousands of MiB/s for its first second back).
    pub fn peer_up(
        &mut self,
        addr: SocketAddr,
        source: PeerSource,
        flags: u8,
        (fetched, uploaded): (u64, u64),
    ) {
        let n = self.number(addr);
        let now = Instant::now();
        let flags = flags | if addr.is_ipv6() { format::PEER_IPV6 } else { 0 };
        self.peers.insert(
            addr,
            RecPeer {
                n,
                joined: now,
                haves: Vec::new(),
                fetched,
                uploaded,
                looked: now,
                down: None,
                up: None,
                busy: false,
                written: None,
                busy_now: false,
                asked: HashMap::new(),
                rtts: Vec::new(),
                progress: now,
                stalled: None,
                dropped: None,
                client: None,
            },
        );
        self.put(Record::PeerJoin {
            peer: n,
            source: source as u8,
            flags,
        });
    }

    /// The peer left; `why` is a `LEFT_*`, unless we dropped it ourselves.
    pub fn peer_gone(&mut self, addr: SocketAddr, why: u8) {
        self.flush_haves(Some(addr));
        let Some(p) = self.peers.remove(&addr) else {
            return;
        };
        self.put(Record::PeerLeft {
            peer: p.n,
            why: p.dropped.unwrap_or(why),
            lived_ms: u32::try_from(p.joined.elapsed().as_millis()).unwrap_or(u32::MAX),
        });
    }

    /// We are letting the peer go (`LEFT_US`), or banning it (`ban`).
    pub fn dropping(&mut self, addr: SocketAddr, ban: bool) {
        if let Some(p) = self.peers.get_mut(&addr) {
            p.dropped = Some(if ban { format::LEFT_BAN } else { LEFT_US });
        }
    }

    /// The client the peer says it is (cut to [`format::CLIENT_MAX`] characters).
    pub fn client(&mut self, addr: SocketAddr, name: &str) {
        let name: String = name.chars().take(format::CLIENT_MAX).collect();
        let Some(p) = self.peers.get_mut(&addr) else {
            return;
        };
        if p.client.as_deref() == Some(name.as_str()) {
            return;
        }
        p.client = Some(name.clone());
        let n = p.n;
        self.put(Record::PeerClient { peer: n, name });
    }

    pub fn reqq(&mut self, addr: SocketAddr, max: usize) {
        if let Some(n) = self.n(addr) {
            self.put(Record::PeerReqq {
                peer: n,
                max: u32::try_from(max).unwrap_or(u32::MAX),
            });
        }
    }

    pub fn pieces(&mut self, addr: SocketAddr, has: impl Iterator<Item = bool>) {
        if let Some(n) = self.n(addr) {
            let set = PieceSet::from_bits(has, self.pieces);
            self.put(Record::PeerPieces { peer: n, set });
        }
    }

    /// A HAVE; `we_have`: we have that piece already (dropped in lean mode while we download).
    pub fn have(&mut self, addr: SocketAddr, piece: u32, we_have: bool) {
        if self.lean && we_have && self.finished_at.is_none() {
            return;
        }
        if let Some(p) = self.peers.get_mut(&addr) {
            p.haves.push(piece);
        }
    }

    pub fn flag(&mut self, addr: SocketAddr, flag: Flag) {
        if let Some(n) = self.n(addr) {
            self.put(Record::Flag { peer: n, flag });
        }
    }

    pub fn reject(&mut self, addr: SocketAddr) {
        if let Some(n) = self.n(addr) {
            self.put(Record::Reject { peer: n });
        }
    }

    pub fn bad_data(&mut self, addr: SocketAddr, clear: bool) {
        // A banned peer that already left keeps its number.
        let n = self.numbers.get(&addr).copied();
        if let Some(n) = n {
            self.put(Record::BadData { peer: n, clear });
        }
    }

    /// A request went out.
    pub fn asked(&mut self, addr: SocketAddr, chunk: &ChunkInfo) {
        if let Some(p) = self.peers.get_mut(&addr)
            && p.asked.len() < ASKED_MAX
        {
            p.asked
                .insert((chunk.piece_index.get(), chunk.offset), Instant::now());
        }
    }

    /// A block came.
    pub fn block(&mut self, addr: SocketAddr, chunk: &ChunkInfo) {
        let now = Instant::now();
        let Some(p) = self.peers.get_mut(&addr) else {
            return;
        };
        if let Some(at) = p.asked.remove(&(chunk.piece_index.get(), chunk.offset)) {
            p.rtts
                .push(u32::try_from(now.duration_since(at).as_millis()).unwrap_or(u32::MAX));
        }
        let waited = now.duration_since(p.progress);
        p.progress = now;
        if p.stalled.take().is_some() {
            let n = p.n;
            self.put(Record::StallEnd {
                peer: n,
                waited_ms: u32::try_from(waited.as_millis()).unwrap_or(u32::MAX),
            });
        }
    }

    pub fn dial_failed(&mut self, why: u8) {
        if let Some(c) = self.dials.get_mut(usize::from(why)) {
            *c += 1;
        }
    }

    pub fn found(&mut self, source: PeerSource) {
        self.found[source as usize] += 1;
    }

    /// The file's name, for log lines that point at the recording.
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// The engine caught itself in a state that should never last (`format::CHECK_*`).
    pub fn self_check(&mut self, what: u8, addr: Option<SocketAddr>, piece: u32, secs: u64) {
        // By its number even if it has left since (a stuck write outlives its peer).
        let peer = addr
            .and_then(|a| self.numbers.get(&a).copied())
            .unwrap_or(0);
        self.put(Record::SelfCheck {
            what,
            peer,
            piece,
            secs: u32::try_from(secs).unwrap_or(u32::MAX),
        });
    }

    /// Nothing downloaded for a while though peers have pieces we want.
    pub fn stuck(&mut self, peers_with: usize, unchoked_with: usize) {
        let n = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
        self.put(Record::Stuck {
            peers_with: n(peers_with),
            unchoked_with: n(unchoked_with),
        });
    }

    /// Downloading again after [`Recorder::stuck`].
    pub fn unstuck(&mut self, waited: Duration) {
        self.put(Record::Unstuck {
            waited_s: u32::try_from(waited.as_secs()).unwrap_or(u32::MAX),
        });
    }

    pub fn piece_done(&mut self, piece: u32) {
        self.put(Record::PieceDone { piece });
    }

    pub fn finished(&mut self) {
        if self.finished_at.is_none() {
            self.finished_at = Some(Instant::now());
            self.put(Record::Finished);
        }
    }

    /// Every tick (tens of ms): who is kept busy, who stalls.
    pub fn tick(&mut self, peers: impl Iterator<Item = (SocketAddr, bool, usize, f64)>) {
        let now = Instant::now();
        let mut stalls = Vec::new();
        for (addr, choked, asked, rate) in peers {
            let Some(p) = self.peers.get_mut(&addr) else {
                continue;
            };
            if choked || asked == 0 {
                // Nothing expected of it.
                p.busy_now = false;
                p.progress = now;
                p.stalled = None;
                continue;
            }
            if p.stalled.is_some() {
                continue;
            }
            let usual = if rate > 0.0 {
                Duration::from_secs_f64(2.0 * f64::from(crate::meta::CHUNK_SIZE) / rate)
                    .max(STALL_MIN)
            } else {
                STALL_UNKNOWN
            };
            if now.duration_since(p.progress) > usual {
                p.stalled = Some(now);
                stalls.push(p.n);
            }
        }
        for n in stalls {
            self.put(Record::Stall { peer: n });
        }
    }

    /// Every second: HAVEs, speeds, round trips, counts, trackers and limits are written,
    /// and the file now and then. Returns false when the recording has ended.
    pub fn second(
        &mut self,
        peers: &[PeerNow],
        trackers: &[TrackerNow],
        limits: [u32; 4],
        incoming: u32,
    ) -> bool {
        let now = Instant::now();
        self.seconds = self.seconds.wrapping_add(1);
        self.incoming = incoming;
        self.flush_haves(None);

        if self.limits != Some(limits) {
            self.limits = Some(limits);
            self.put(Record::Limits {
                down: limits[0],
                up: limits[1],
                peers_torrent: limits[2],
                peers_total: limits[3],
            });
        }

        if !self.lean || self.seconds.is_multiple_of(SPEED_EVERY_LEAN) {
            self.speeds(peers, now);
        }

        let rtt_every = if self.lean { RTT_EVERY_LEAN } else { RTT_EVERY };
        if now.duration_since(self.rtt_written) >= rtt_every {
            self.rtt_written = now;
            self.round_trips(now);
        }

        if now.duration_since(self.dials_written) >= DIALS_EVERY {
            self.dials_written = now;
            for why in 0..self.dials.len() {
                let count = std::mem::take(&mut self.dials[why]);
                if count > 0 {
                    self.put(Record::DialFailed {
                        why: why as u8,
                        count,
                    });
                }
            }
        }
        if now.duration_since(self.found_written) >= FOUND_EVERY {
            self.found_written = now;
            for source in 0..self.found.len() {
                let count = std::mem::take(&mut self.found[source]);
                if count > 0 {
                    self.put(Record::PeersFound {
                        source: source as u8,
                        count,
                    });
                }
            }
        }

        for (i, t) in trackers.iter().enumerate() {
            if self.trackers.len() <= i {
                self.trackers.resize(i + 1, 0);
            }
            if t.answers != self.trackers[i] {
                self.trackers[i] = t.answers;
                self.put(Record::Tracker {
                    tracker: i as u32,
                    seeds: t.seeds,
                    leechers: t.leechers,
                    peers: t.peers,
                    interval_s: t.interval_s,
                });
            }
        }

        if now.duration_since(self.flushed) >= FLUSH_EVERY || self.buf.len() >= FLUSH_BYTES {
            self.flushed = now;
            if let Err(e) = self.compress() {
                warn!("swarm recording: {e:#}");
                self.end(format::END_ERROR);
                return false;
            }
        }

        let written = self.written();
        let hours = self.start.elapsed().as_secs().div_ceil(3600).max(1);
        if !self.lean && written > LEAN_PER_HOUR * hours {
            debug!(written, "swarm recording turns lean");
            self.lean = true;
            self.put(Record::Lean);
        }
        if written >= MAX_BYTES {
            self.end(format::END_FULL);
            return false;
        }
        if self
            .finished_at
            .is_some_and(|at| now.duration_since(at) >= SEED_AFTER_FINISH)
        {
            self.end(format::END_SEEDED);
            return false;
        }
        true
    }

    fn speeds(&mut self, peers: &[PeerNow], now: Instant) {
        let mut out = Vec::new();
        for pn in peers {
            let Some(p) = self.peers.get_mut(&pn.addr) else {
                continue;
            };
            let secs = now.duration_since(p.looked).as_secs_f64();
            if secs <= 0.0 {
                continue;
            }
            let down = format::speed_byte(pn.fetched.saturating_sub(p.fetched) as f64 / secs);
            let up = format::speed_byte(pn.uploaded.saturating_sub(p.uploaded) as f64 / secs);
            let busy = p.busy_now;
            p.fetched = pn.fetched;
            p.uploaded = pn.uploaded;
            p.looked = now;
            // Busy again from now, until the tick sees otherwise.
            p.busy_now = !pn.choked && pn.asked > 0;
            let due = p
                .written
                .is_none_or(|at| now.duration_since(at) >= SPEED_AT_LEAST);
            let down_changed = p.down != Some(down);
            let up_changed = p.up != Some(up);
            if !(due || down_changed || up_changed || busy != p.busy) {
                continue;
            }
            // Nothing moving either way and nothing was before: no line.
            if !due && down == 0 && up == 0 && p.down.unwrap_or(0) == 0 && p.up.unwrap_or(0) == 0 {
                continue;
            }
            p.written = Some(now);
            p.busy = busy;
            let d = (due || down_changed).then_some(down);
            let u = (due || up_changed).then_some(up);
            p.down = Some(down);
            p.up = Some(up);
            out.push(Record::Speed {
                peer: p.n,
                busy,
                down: d,
                up: u,
            });
        }
        for r in out {
            self.put(r);
        }
    }

    fn round_trips(&mut self, now: Instant) {
        let mut out = Vec::new();
        for p in self.peers.values_mut() {
            p.asked
                .retain(|_, at| now.duration_since(*at) < ASKED_FORGET);
            if p.rtts.is_empty() {
                continue;
            }
            p.rtts.sort_unstable();
            let min_ms = p.rtts[0];
            let median_ms = p.rtts[p.rtts.len() / 2];
            p.rtts.clear();
            out.push(Record::Rtt {
                peer: p.n,
                min_ms,
                median_ms,
            });
        }
        for r in out {
            self.put(r);
        }
    }

    fn flush_haves(&mut self, only: Option<SocketAddr>) {
        let mut out = Vec::new();
        for (addr, p) in &mut self.peers {
            if only.is_some_and(|a| a != *addr) || p.haves.is_empty() {
                continue;
            }
            let mut pieces = std::mem::take(&mut p.haves);
            pieces.sort_unstable();
            pieces.dedup();
            out.push(Record::Haves { peer: p.n, pieces });
        }
        for r in out {
            self.put(r);
        }
    }

    /// Writes what is waiting as one zstd frame.
    fn compress(&mut self) -> std::io::Result<()> {
        if let Some(out) = &mut self.out
            && !self.buf.is_empty()
        {
            let frame = zstd::bulk::compress(&self.buf, LEVEL)?;
            out.write_all(&frame)?;
            self.written += frame.len() as u64;
            self.buf.clear();
            if self.buf.capacity() > FLUSH_BYTES {
                self.buf.shrink_to(4096);
            }
        }
        Ok(())
    }

    fn written(&self) -> u64 {
        self.written
    }

    /// Writes the end and closes the file.
    pub fn end(&mut self, why: u8) {
        let incoming = self.incoming;
        if self.out.is_none() {
            return;
        }
        if self.numbers.is_empty() {
            // No peer ever came (a queued torrent paused at once, say): nothing to keep.
            self.out = None;
            if let Err(e) = std::fs::remove_file(&self.path) {
                warn!(file = %self.path.display(), "removing an empty swarm recording: {e:#}");
            }
            return;
        }
        self.flush_haves(None);
        let gone: Vec<SocketAddr> = self.peers.keys().copied().collect();
        for addr in gone {
            self.peer_gone(addr, format::LEFT_UNKNOWN);
        }
        self.put(Record::End { why, incoming });
        let result = self.compress().map(|()| self.written);
        match result {
            Ok(bytes) => info!(
                file = %self.path.display(),
                bytes,
                peers = self.numbers.len(),
                "swarm recording ended ({})",
                format::END.get(usize::from(why)).unwrap_or(&"?")
            ),
            Err(e) => warn!(file = %self.path.display(), "ending a swarm recording: {e:#}"),
        }
        self.out = None;
    }
}

impl Drop for Recorder {
    /// The torrent was paused or removed, or Membrane is quitting.
    fn drop(&mut self) {
        self.end(format::END_STOPPED);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &Path) -> format::Recording {
        let mut f = File::open(path).unwrap();
        format::read_recording(&mut f, |r| {
            let mut out = Vec::new();
            let ok = zstd::stream::read::Decoder::new(r)
                .and_then(|mut d| std::io::Read::read_to_end(&mut d, &mut out))
                .is_ok();
            (out, ok)
        })
        .unwrap()
    }

    #[test]
    fn a_recording_no_peer_joined_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let r = Recorder::start(
            dir.path(),
            RecordingStart {
                piece_len: 16384,
                pieces: 64,
                flags: 0,
                have: 0,
                wanted: 64,
                app_version: "9.9.9".into(),
            },
        )
        .unwrap();
        let path = r.path.clone();
        assert!(path.exists());
        drop(r);
        assert!(!path.exists());
    }

    #[test]
    fn a_recording_reads_back_without_addresses() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Recorder::start(
            dir.path(),
            RecordingStart {
                piece_len: 16384,
                pieces: 64,
                flags: format::FLAG_MAGNET,
                have: 0,
                wanted: 64,
                app_version: "9.9.9".into(),
            },
        )
        .unwrap();
        let starfall: SocketAddr = "10.1.2.3:6881".parse().unwrap();
        let moonforge: SocketAddr = "[2001:db8::7]:51413".parse().unwrap();
        r.peer_up(starfall, PeerSource::Tracker, format::PEER_FAST, (0, 0));
        r.peer_up(moonforge, PeerSource::Dht, 0, (0, 0));
        r.pieces(starfall, (0..64).map(|_| true));
        r.have(moonforge, 9, false);
        r.have(moonforge, 3, false);
        r.flag(starfall, Flag::UnchokedUs);
        r.found(PeerSource::Dht);
        r.second(
            &[],
            &[TrackerNow {
                answers: 1,
                seeds: 5,
                leechers: 2,
                peers: 7,
                interval_s: 1800,
            }],
            [0, 0, 100, 500],
            0,
        );
        r.dropping(moonforge, true);
        r.peer_gone(moonforge, LEFT_THEM);
        // The same address again keeps its number.
        r.peer_up(moonforge, PeerSource::Pex, 0, (0, 0));
        let path = r.path.clone();
        drop(r);

        let rec = read(&path);
        assert!(rec.complete);
        assert_eq!(rec.header.app_version, "9.9.9");
        assert_eq!(rec.header.pieces, 64);
        let recs: Vec<&Record> = rec.records.iter().map(|(_, r)| r).collect();
        assert!(recs.contains(&&Record::PeerPieces {
            peer: 1,
            set: PieceSet::All
        }));
        assert!(recs.contains(&&Record::Haves {
            peer: 2,
            pieces: vec![3, 9]
        }));
        assert!(recs.iter().any(|r| matches!(
            r,
            Record::PeerLeft {
                peer: 2,
                why: format::LEFT_BAN,
                ..
            }
        )));
        assert!(recs.iter().any(|r| matches!(
            r,
            Record::PeerJoin {
                peer: 2,
                source: 3,
                ..
            }
        )));
        assert!(
            recs.iter()
                .any(|r| matches!(r, Record::Tracker { seeds: 5, .. }))
        );
        assert!(matches!(
            recs.last(),
            Some(Record::End {
                why: format::END_STOPPED,
                ..
            })
        ));

        // Nothing of the addresses is in the file.
        let bytes = std::fs::read(&path).unwrap();
        let plain = {
            let mut s = &bytes[..];
            format::Header::read(&mut s).unwrap();
            let mut out = Vec::new();
            std::io::Read::read_to_end(&mut zstd::stream::read::Decoder::new(s).unwrap(), &mut out)
                .unwrap();
            out
        };
        for needle in [
            &[10u8, 1, 2, 3][..],
            &6881u16.to_be_bytes(),
            &51413u16.to_be_bytes(),
        ] {
            assert!(!plain.windows(needle.len()).any(|w| w == needle));
        }
    }

    #[test]
    fn a_busy_recording_turns_lean() {
        let dir = tempfile::tempdir().unwrap();
        let pieces = 4_000_000;
        let mut r = Recorder::start(
            dir.path(),
            RecordingStart {
                piece_len: 16384,
                pieces,
                flags: 0,
                have: 0,
                wanted: pieces,
                app_version: "9.9.9".into(),
            },
        )
        .unwrap();
        let a: SocketAddr = "10.0.0.1:1".parse().unwrap();
        r.peer_up(a, PeerSource::Tracker, 0, (0, 0));
        // HAVEs all over a huge torrent hardly compress.
        let mut x: u32 = 1;
        let mut seconds = 0;
        while !r.lean {
            for _ in 0..2000 {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                r.have(a, x % pieces, false);
            }
            assert!(r.second(&[], &[], [0; 4], 0));
            seconds += 1;
            assert!(seconds < 1000, "never turned lean");
        }
        assert!(r.written() > LEAN_PER_HOUR);
        // Lean: HAVEs of pieces we have are left out while we download.
        r.have(a, 5, true);
        assert!(r.peers[&a].haves.is_empty());
        let path = r.path.clone();
        drop(r);
        let rec = read(&path);
        assert!(rec.complete);
        assert!(rec.records.iter().any(|(_, r)| *r == Record::Lean));
    }

    #[test]
    fn a_recording_cut_short_still_reads() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Recorder::start(
            dir.path(),
            RecordingStart {
                piece_len: 16384,
                pieces: 8,
                flags: 0,
                have: 0,
                wanted: 8,
                app_version: "9.9.9".into(),
            },
        )
        .unwrap();
        let a: SocketAddr = "10.0.0.1:1".parse().unwrap();
        r.peer_up(a, PeerSource::Tracker, 0, (0, 0));
        r.compress().unwrap();
        let path = r.path.clone();
        // Killed: no end, no drop.
        std::mem::forget(r);
        let rec = read(&path);
        assert!(!rec.complete);
        assert_eq!(rec.records.len(), 1);
    }

    #[test]
    fn a_peer_back_after_a_reconnect_shows_no_burst_of_speed() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Recorder::start(
            dir.path(),
            RecordingStart {
                piece_len: 16384,
                pieces: 64,
                flags: 0,
                have: 0,
                wanted: 64,
                app_version: "9.9.9".into(),
            },
        )
        .unwrap();
        let mirelle: SocketAddr = "10.4.5.6:6881".parse().unwrap();
        // Its counters already hold 50 MiB from its first connection.
        let before = 50 * 1024 * 1024;
        r.peer_up(mirelle, PeerSource::Tracker, 0, (before, 0));
        std::thread::sleep(Duration::from_millis(20));
        let now = PeerNow {
            addr: mirelle,
            choked: false,
            asked: 4,
            rate: 0.0,
            fetched: before + 16384,
            uploaded: 0,
        };
        r.second(&[now], &[], [0, 0, 100, 500], 0);
        r.peer_gone(mirelle, LEFT_THEM);
        r.self_check(format::CHECK_WRITE_STUCK, Some(mirelle), 7, 10);
        r.stuck(3, 1);
        r.unstuck(Duration::from_secs(75));
        let path = r.path.clone();
        drop(r);

        let rec = read(&path);
        for (_, x) in &rec.records {
            if let Record::Speed { down: Some(d), .. } = x {
                // 16 KiB in about 20 ms is under 1 MiB/s; 50 MiB in 20 ms would be 2.5 GiB/s.
                assert!(*d <= format::speed_byte(1024.0 * 1024.0), "speed byte {d}");
            }
        }
        let recs: Vec<&Record> = rec.records.iter().map(|(_, r)| r).collect();
        assert!(recs.contains(&&Record::SelfCheck {
            what: format::CHECK_WRITE_STUCK,
            peer: 1,
            piece: 7,
            secs: 10
        }));
        assert!(recs.contains(&&Record::Stuck {
            peers_with: 3,
            unchoked_with: 1
        }));
        assert!(recs.contains(&&Record::Unstuck { waited_s: 75 }));
    }
}
