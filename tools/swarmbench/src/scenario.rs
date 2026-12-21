//! The made-up swarms. Each is built from a seed, so a run can be repeated exactly.
//! Times are seconds after the client's first handshake; speeds are bytes a second.

use std::time::Duration;

use crate::data::{Rng, Version};
use crate::dht::DhtSpec;
use crate::utp::UtpSpec;

const KIB: f64 = 1024.0;
const MIB: f64 = 1024.0 * 1024.0;

#[derive(Clone)]
pub struct PeerSpec {
    pub label: &'static str,
    /// Upload speed of this peer; `None` is as fast as the line.
    pub rate: Option<f64>,
    /// A block is sent this long after its request arrives (both ways of a round trip).
    pub rtt: Duration,
    /// Seconds after the start when the peer appears (the tracker hands it out from then).
    pub join: f64,
    /// Seconds after the start when the peer leaves for good.
    pub leave: Option<f64>,
    pub have: Vec<bool>,
    /// Has nothing and only listens, so every client tells it each piece it gets (HAVE).
    pub watcher: bool,
    /// Also downloads from the client: asks for the pieces the client has and it lacks.
    pub wants: bool,
    /// Tit for tat: after its first 10 s, keeps the client unchoked only while the client sent
    /// it at least this many bytes a second over the last 10 s.
    pub tft: Option<f64>,
    /// Trades pieces with the other trading peers (inside the swarm, at its own speed).
    pub trades: bool,
    /// Up to this much more delay on each block, at random.
    pub jitter: Duration,
    /// Stalls a minute, on average, of 1 to 4 s each (like a lost packet's resend timeout).
    pub stalls: f64,
    /// Share of pieces it sends wrong (every block of those).
    pub corrupt: f64,
    /// Share of blocks after which it resets the connection at once (TCP RST), as a peer
    /// that crashes or loses its line does; it comes back a few seconds later.
    pub drops: f64,
    /// On for the first, then away for the second number of seconds, over and over.
    pub cycle: Option<(f64, f64)>,
    /// Speaks the fast extension (BEP 6): refuses requests it won't serve with REJECT (on a
    /// choke, on a cancel, past its queue) instead of dropping them.
    pub fast: bool,
    /// Requests it queues at most, told in its extension handshake (`reqq`); more are refused.
    pub reqq: Option<u32>,
    /// When it chokes and unchokes the client, on each connection.
    pub chokes: Chokes,
    /// Requests it keeps open at the client at most, when it wants pieces.
    pub asks: usize,
    /// Its download line: what the client and the trading peers together send it at most.
    pub takes: Option<f64>,
    /// A rival uploader: trades its pieces to the other trading peers but never meets the
    /// client (the tracker leaves it out), so it competes with the client for their demand.
    pub rival: bool,
    /// A web seed (BEP 19): an HTTP server with the file, named in the torrent's `url-list`.
    /// It serves byte ranges at its speed, one round trip after each request; the tracker
    /// leaves it out.
    pub web: bool,
}

/// A peer's choking of the client (tit for tat aside).
#[derive(Clone, Default)]
pub enum Chokes {
    /// Unchoked from the start, for good.
    #[default]
    Never,
    /// Unchokes after `first` seconds, then stays unchoked for a time drawn from `on` and
    /// choked for one drawn from `off`, over and over (seconds, low and high).
    Flap {
        first: f64,
        on: (f64, f64),
        off: (f64, f64),
    },
    /// Unchokes after `first` seconds and stays so.
    After(f64),
    /// Exactly these: seconds after the connection starts, and whether it unchokes then.
    At(Vec<(f64, bool)>),
}

pub struct Scenario {
    pub name: &'static str,
    pub about: &'static str,
    pub size: u64,
    pub piece_len: u32,
    /// The client's download line: all peers together send at most this.
    pub line_cap: Option<f64>,
    pub peers: Vec<PeerSpec>,
    pub timeout: f64,
    /// The client's upload line: what all peers together take from it at most.
    pub up_cap: Option<f64>,
    /// The client gets a magnet link and fetches the metadata from the peers.
    pub magnet: bool,
    /// The client has the whole file and only seeds; the peers start with nothing.
    pub client_seeds: bool,
    /// The client's own upload cap, a setting (bytes a second): bench.py hands it over.
    pub client_up_limit: Option<f64>,
    /// Nobody can connect to the client, as behind CGNAT: the tracker hands out the peers and
    /// the client has to dial them (and find late ones by announcing again).
    pub client_dials: bool,
    /// The tracker's announce interval, seconds.
    pub announce_s: i64,
    /// The run ends when the client has its whole copy and has uploaded this many times what
    /// the swarm sent it (waste included, as a tracker counts it).
    pub ratio: Option<f64>,
    /// Peers come only from a made-up DHT (the client gets a magnet link with no tracker, and
    /// no peer connects to it: it has to find them and dial out).
    pub dht: Option<DhtSpec>,
    /// The peers speak only uTP, over a network with delay, loss and a queue in front of the
    /// line (utp.rs); the client has to dial them.
    pub utp: Option<UtpSpec>,
    /// BitTorrent v1, v2 or hybrid (BEP 52).
    pub version: Version,
}

pub const NAMES: &[(&str, &str)] = &[
    (
        "rare",
        "128 MiB. 40 pieces only 2 slow peers have, and they leave after 45 s; a slow seed comes at 100 s. 3 MiB/s line.",
    ),
    (
        "mixed",
        "256 MiB. 3 seeds and 30 partial peers, 30 KiB/s to 1.5 MiB/s, 10-400 ms; some leave, some join. 6 MiB/s line.",
    ),
    (
        "slowtail",
        "64 MiB in 1 MiB pieces. 2 fast seeds and 30 very slow ones (12 KiB/s, 300 ms). 8 MiB/s line.",
    ),
    (
        "fast",
        "512 MiB. 4 seeds on the same machine, no cap: how fast the client itself can go.",
    ),
    (
        "tft",
        "128 MiB. 2 slow seeds and 20 peers that want pieces too and keep the client unchoked only while it uploads to them (20 KiB/s each). 6 MiB/s down, 1 MiB/s up.",
    ),
    (
        "start",
        "128 MiB in 32 KiB pieces, from a magnet link (80 KB of metadata). 8 seeds, 20-300 ms, handed out by the tracker. 4 MiB/s line.",
    ),
    (
        "rough",
        "128 MiB. Jittery peers that stall, partial peers that come and go, and one fast peer that sends half its pieces wrong. 3 MiB/s line.",
    ),
    (
        "small",
        "16 MiB, 4 seeds, 1 MiB/s line: one of the many torrents of bench.py's `many`.",
    ),
    (
        "seeder",
        "32 MiB new torrent: the client is the only seed, 20 peers with nothing trade among themselves. 1 MiB/s up.",
    ),
    (
        "real-seeds",
        "256 MiB in 1 MiB pieces, peers drawn from 8 recorded real downloads (real/seeds.json): nearly all seeds, 15 KiB/s to 1.7 MiB/s, some choke on and off, some never unchoke, half leave early.",
    ),
    (
        "real-tft",
        "256 MiB in 1 MiB pieces, shaped on a recorded real download among leechers: two partial peers give most and choke the client unless it gives back, three take with long request queues and give nothing. Client capped at 600 KiB/s up, 5 MiB/s line.",
    ),
    (
        "drops",
        "64 MiB. 6 seeds that reset the connection right after a block, now and then (a crash, a lost line), and come back; bench.py makes the client's disk slow (20 ms a block). 4 MiB/s line.",
    ),
    (
        "dht-cold",
        "64 MiB from a magnet link with no tracker: 8 seeds found only on a made-up DHT of 1000 nodes fitted to a real line (43 % never answer, 48-305 ms, 5 % loss), starting from one bootstrap node. Nobody can connect to the client. 4 MiB/s line.",
    ),
    (
        "dht-warm",
        "dht-cold's swarm and DHT, starting from 60 nodes saved from an earlier run (stale ones too).",
    ),
    (
        "dht-lossy",
        "dht-cold's swarm on a worse DHT: 60 % of nodes never answer, 80-800 ms, 15 % of queries lost.",
    ),
    (
        "utp-clean",
        "64 MiB. 8 seeds that speak only uTP, 20-300 ms, no loss; the client dials them. 4 MiB/s line with 100 ms of queue.",
    ),
    (
        "utp-loss",
        "utp-clean's seeds 80-250 ms away, with 2 % of packets lost each way.",
    ),
    (
        "utp-seed",
        "32 MiB new torrent seeded over uTP: the client dials 12 peers with nothing (20-200 ms), which trade among themselves. 512 KiB/s up with a 1 s queue: does the client's uTP fill it without piling up delay?",
    ),
    (
        "webseed",
        "64 MiB. A web mirror (HTTP, 1.5 MiB/s, 60 ms) beside 2 slow seeds and 6 partial peers that come and go. Nobody can connect to the client (CGNAT). 4 MiB/s line.",
    ),
    (
        "seed12",
        "64 MiB, then seeding to ratio 1.2. Nobody can connect to the client (CGNAT): it dials what the tracker hands out every 30 s. 3 seeds for its download; 40 leechers (4 at the start, 36 over the first 90 s, 192 KiB/s down each) that trade among themselves; 2 rival uploaders at 1 MiB/s that serve the same leechers. 6 MiB/s down, 1 MiB/s up.",
    ),
    (
        "v2-mixed",
        "mixed with a v2-only torrent (BEP 52): every piece checked against its file's Merkle tree.",
    ),
    (
        "hybrid-mixed",
        "mixed with a hybrid torrent (v1 and v2 in one): the swarm knows it by its v1 info hash.",
    ),
    (
        "v2-start",
        "start with a v2-only torrent from a btmh magnet link: the metadata carries no piece layers, so the client asks the seeds for them (hash requests) before it can check a piece.",
    ),
];

/// The profile behind `real-seeds`, made by `swarmbench fit` from real recordings.
const REAL_SEEDS: &str = include_str!("../real/seeds.json");

impl PeerSpec {
    pub fn new(label: &'static str, pieces: usize) -> Self {
        Self {
            label,
            rate: None,
            rtt: Duration::ZERO,
            join: 0.0,
            leave: None,
            have: vec![false; pieces],
            watcher: false,
            wants: false,
            tft: None,
            trades: false,
            jitter: Duration::ZERO,
            stalls: 0.0,
            corrupt: 0.0,
            drops: 0.0,
            cycle: None,
            fast: false,
            reqq: None,
            chokes: Chokes::Never,
            asks: 24,
            takes: None,
            rival: false,
            web: false,
        }
    }

    fn seed(mut self) -> Self {
        self.have.iter_mut().for_each(|h| *h = true);
        self
    }

    fn rate(mut self, r: f64) -> Self {
        self.rate = Some(r);
        self
    }

    fn rtt_ms(mut self, ms: f64) -> Self {
        self.rtt = Duration::from_secs_f64(ms / 1000.0);
        self
    }

    fn jitter_ms(mut self, ms: f64) -> Self {
        self.jitter = Duration::from_secs_f64(ms / 1000.0);
        self
    }

    fn cover(mut self, rng: &mut Rng, share: f64) -> Self {
        self.have.iter_mut().for_each(|h| *h = rng.chance(share));
        self
    }
}

pub fn watcher(pieces: usize) -> PeerSpec {
    PeerSpec {
        watcher: true,
        ..PeerSpec::new("watcher", pieces)
    }
}

/// Makes sure each piece in `which` is had by at least `least` of `peers`.
fn ensure(rng: &mut Rng, peers: &mut [PeerSpec], which: &[usize], least: usize) {
    for &p in which {
        while peers.iter().filter(|x| x.have[p]).count() < least {
            let i = rng.below(peers.len());
            peers[i].have[p] = true;
        }
    }
}

fn dht(dead: f64, rtt_ms: (f64, f64), loss: f64, bootstrap: usize) -> DhtSpec {
    DhtSpec {
        nodes: 1000,
        dead,
        rtt_ms,
        loss,
        bootstrap,
    }
}

pub fn build(name: &str, seed: u64) -> Option<Scenario> {
    // v2 and hybrid twins of v1 scenarios: the same swarm, the torrent's version changed.
    let twin = |base: &str, version: Version| {
        let mut s = build(base, seed)?;
        let (name, about) = NAMES.iter().find(|(n, _)| *n == name)?;
        s.name = name;
        s.about = about;
        s.version = version;
        Some(s)
    };
    match name {
        "v2-mixed" => return twin("mixed", Version::V2),
        "hybrid-mixed" => return twin("mixed", Version::Hybrid),
        "v2-start" => return twin("start", Version::V2),
        _ => {}
    }
    let mut rng = Rng::new(
        seed ^ name
            .bytes()
            .fold(0u64, |a, b| a.wrapping_mul(31) + u64::from(b)),
    );
    let s = match name {
        "rare" => {
            let (size, piece_len) = (128 * MIB as u64, 256 * 1024);
            let n = (size / piece_len as u64) as usize;
            let mut order: Vec<usize> = (0..n).collect();
            for i in (1..n).rev() {
                order.swap(i, rng.below(i + 1));
            }
            let (rare, common) = order.split_at(40);
            let mut partial: Vec<PeerSpec> = (0..24)
                .map(|_| {
                    let mut p = PeerSpec::new("partial", n)
                        .rate(rng.log_range(40.0 * KIB, 400.0 * KIB))
                        .rtt_ms(rng.range(20.0, 250.0));
                    for &c in common {
                        p.have[c] = rng.chance(0.4);
                    }
                    p
                })
                .collect();
            ensure(&mut rng, &mut partial, common, 3);
            let mut peers = partial;
            for _ in 0..2 {
                let mut h = PeerSpec::new("rare-holder", n)
                    .rate(160.0 * KIB)
                    .rtt_ms(60.0);
                h.leave = Some(45.0);
                for &c in common {
                    h.have[c] = rng.chance(0.3);
                }
                for &r in rare {
                    h.have[r] = true;
                }
                peers.push(h);
            }
            let mut late = PeerSpec::new("late-seed", n)
                .seed()
                .rate(150.0 * KIB)
                .rtt_ms(100.0);
            late.join = 100.0;
            peers.push(late);
            peers.push(watcher(n));
            Scenario {
                name: "rare",
                about: NAMES[0].1,
                size,
                piece_len: piece_len as u32,
                line_cap: Some(3.0 * MIB),
                peers,
                timeout: 600.0,
                up_cap: None,
                magnet: false,
                client_seeds: false,
                client_up_limit: None,
                client_dials: false,
                announce_s: 10,
                ratio: None,
                dht: None,
                version: Version::V1,
                utp: None,
            }
        }
        "mixed" => {
            let (size, piece_len) = (256 * MIB as u64, 512 * 1024);
            let n = (size / piece_len as u64) as usize;
            let mut peers: Vec<PeerSpec> = (0..3)
                .map(|_| {
                    PeerSpec::new("seed", n)
                        .seed()
                        .rate(600.0 * KIB)
                        .rtt_ms(rng.range(40.0, 120.0))
                })
                .collect();
            for i in 0..33 {
                let mut p = PeerSpec::new("partial", n)
                    .rate(rng.log_range(30.0 * KIB, 1.5 * MIB))
                    .rtt_ms(rng.log_range(10.0, 400.0));
                let cover = rng.range(0.2, 0.95);
                p.have.iter_mut().for_each(|h| *h = rng.chance(cover));
                if i < 6 {
                    p.leave = Some(rng.range(20.0, 60.0));
                } else if i >= 30 {
                    p.join = rng.range(15.0, 40.0);
                }
                peers.push(p);
            }
            peers.push(watcher(n));
            Scenario {
                name: "mixed",
                about: NAMES[1].1,
                size,
                piece_len: piece_len as u32,
                line_cap: Some(6.0 * MIB),
                peers,
                timeout: 600.0,
                up_cap: None,
                magnet: false,
                client_seeds: false,
                client_up_limit: None,
                client_dials: false,
                announce_s: 10,
                ratio: None,
                dht: None,
                version: Version::V1,
                utp: None,
            }
        }
        "slowtail" => {
            let (size, piece_len) = (64 * MIB as u64, 1024 * 1024);
            let n = (size / piece_len as u64) as usize;
            let mut peers: Vec<PeerSpec> = (0..2)
                .map(|_| {
                    PeerSpec::new("fast-seed", n)
                        .seed()
                        .rate(2.5 * MIB)
                        .rtt_ms(20.0)
                })
                .collect();
            peers.extend((0..30).map(|_| {
                PeerSpec::new("slow-seed", n)
                    .seed()
                    .rate(12.0 * KIB)
                    .rtt_ms(300.0)
            }));
            peers.push(watcher(n));
            Scenario {
                name: "slowtail",
                about: NAMES[2].1,
                size,
                piece_len: piece_len as u32,
                line_cap: Some(8.0 * MIB),
                peers,
                timeout: 600.0,
                up_cap: None,
                magnet: false,
                client_seeds: false,
                client_up_limit: None,
                client_dials: false,
                announce_s: 10,
                ratio: None,
                dht: None,
                version: Version::V1,
                utp: None,
            }
        }
        "fast" => {
            let (size, piece_len) = (512 * MIB as u64, 1024 * 1024);
            let n = (size / piece_len as u64) as usize;
            let mut peers: Vec<PeerSpec> =
                (0..4).map(|_| PeerSpec::new("seed", n).seed()).collect();
            peers.push(watcher(n));
            Scenario {
                name: "fast",
                about: NAMES[3].1,
                size,
                piece_len: piece_len as u32,
                line_cap: None,
                peers,
                timeout: 300.0,
                up_cap: None,
                magnet: false,
                client_seeds: false,
                client_up_limit: None,
                client_dials: false,
                announce_s: 10,
                ratio: None,
                dht: None,
                version: Version::V1,
                utp: None,
            }
        }
        "tft" => {
            let (size, piece_len) = (128 * MIB as u64, 256 * 1024);
            let n = (size / piece_len as u64) as usize;
            let mut peers: Vec<PeerSpec> = (0..2)
                .map(|_| {
                    PeerSpec::new("seed", n)
                        .seed()
                        .rate(250.0 * KIB)
                        .rtt_ms(rng.range(40.0, 120.0))
                })
                .collect();
            for _ in 0..20 {
                let share = rng.range(0.4, 0.7);
                let mut p = PeerSpec::new("trader", n)
                    .rate(300.0 * KIB)
                    .rtt_ms(rng.log_range(20.0, 200.0))
                    .cover(&mut rng, share);
                p.wants = true;
                p.tft = Some(20.0 * KIB);
                peers.push(p);
            }
            peers.push(watcher(n));
            Scenario {
                name: "tft",
                about: NAMES[4].1,
                size,
                piece_len: piece_len as u32,
                line_cap: Some(6.0 * MIB),
                peers,
                timeout: 600.0,
                up_cap: Some(MIB),
                magnet: false,
                client_seeds: false,
                client_up_limit: None,
                client_dials: false,
                announce_s: 10,
                ratio: None,
                dht: None,
                version: Version::V1,
                utp: None,
            }
        }
        "start" => {
            let (size, piece_len) = (128 * MIB as u64, 32 * 1024);
            let n = (size / piece_len as u64) as usize;
            let mut peers: Vec<PeerSpec> = (0..8)
                .map(|_| {
                    PeerSpec::new("seed", n)
                        .seed()
                        .rate(rng.log_range(200.0 * KIB, 800.0 * KIB))
                        .rtt_ms(rng.log_range(20.0, 300.0))
                })
                .collect();
            peers.push(watcher(n));
            Scenario {
                name: "start",
                about: NAMES[5].1,
                size,
                piece_len: piece_len as u32,
                line_cap: Some(4.0 * MIB),
                peers,
                timeout: 600.0,
                up_cap: None,
                magnet: true,
                client_seeds: false,
                client_up_limit: None,
                client_dials: false,
                announce_s: 10,
                ratio: None,
                dht: None,
                version: Version::V1,
                utp: None,
            }
        }
        "rough" => {
            let (size, piece_len) = (128 * MIB as u64, 256 * 1024);
            let n = (size / piece_len as u64) as usize;
            let mut peers: Vec<PeerSpec> = (0..4)
                .map(|_| {
                    let mut p = PeerSpec::new("seed", n)
                        .seed()
                        .rate(rng.log_range(300.0 * KIB, 700.0 * KIB))
                        .rtt_ms(rng.range(50.0, 250.0))
                        .jitter_ms(200.0);
                    p.stalls = 2.0;
                    p
                })
                .collect();
            for _ in 0..9 {
                let mut p = PeerSpec::new("flaky", n)
                    .rate(rng.log_range(100.0 * KIB, 500.0 * KIB))
                    .rtt_ms(rng.log_range(30.0, 400.0))
                    .jitter_ms(300.0)
                    .cover(&mut rng, 0.6);
                p.stalls = 3.0;
                p.cycle = Some((rng.range(20.0, 40.0), rng.range(5.0, 15.0)));
                peers.push(p);
            }
            let mut bad = PeerSpec::new("corrupt", n).seed().rate(MIB).rtt_ms(20.0);
            bad.corrupt = 0.5;
            peers.push(bad);
            peers.push(watcher(n));
            Scenario {
                name: "rough",
                about: NAMES[6].1,
                size,
                piece_len: piece_len as u32,
                line_cap: Some(3.0 * MIB),
                peers,
                timeout: 600.0,
                up_cap: None,
                magnet: false,
                client_seeds: false,
                client_up_limit: None,
                client_dials: false,
                announce_s: 10,
                ratio: None,
                dht: None,
                version: Version::V1,
                utp: None,
            }
        }
        "drops" => {
            let (size, piece_len) = (64 * MIB as u64, 256 * 1024);
            let n = (size / piece_len as u64) as usize;
            let mut peers: Vec<PeerSpec> = (0..6)
                .map(|_| {
                    let mut p = PeerSpec::new("seed", n)
                        .seed()
                        .rate(rng.log_range(500.0 * KIB, 1.5 * MIB))
                        .rtt_ms(rng.range(20.0, 120.0));
                    p.drops = 0.004;
                    p.fast = true;
                    p
                })
                .collect();
            peers.push(watcher(n));
            Scenario {
                name: "drops",
                about: NAMES[11].1,
                size,
                piece_len: piece_len as u32,
                line_cap: Some(4.0 * MIB),
                peers,
                timeout: 300.0,
                up_cap: None,
                magnet: false,
                client_seeds: false,
                client_up_limit: None,
                client_dials: false,
                announce_s: 10,
                ratio: None,
                dht: None,
                version: Version::V1,
                utp: None,
            }
        }
        "small" => {
            let (size, piece_len) = (16 * MIB as u64, 256 * 1024);
            let n = (size / piece_len as u64) as usize;
            let mut peers: Vec<PeerSpec> = (0..4)
                .map(|_| {
                    PeerSpec::new("seed", n)
                        .seed()
                        .rate(300.0 * KIB)
                        .rtt_ms(rng.log_range(20.0, 200.0))
                })
                .collect();
            peers.push(watcher(n));
            Scenario {
                name: "small",
                about: NAMES[7].1,
                size,
                piece_len: piece_len as u32,
                line_cap: Some(MIB),
                peers,
                timeout: 600.0,
                up_cap: None,
                magnet: false,
                client_seeds: false,
                client_up_limit: None,
                client_dials: false,
                announce_s: 10,
                ratio: None,
                dht: None,
                version: Version::V1,
                utp: None,
            }
        }
        "seeder" => {
            let (size, piece_len) = (32 * MIB as u64, 256 * 1024);
            let n = (size / piece_len as u64) as usize;
            let peers: Vec<PeerSpec> = (0..20)
                .map(|_| {
                    let mut p = PeerSpec::new("leecher", n)
                        .rate(rng.log_range(100.0 * KIB, 400.0 * KIB))
                        .rtt_ms(rng.log_range(20.0, 200.0));
                    p.wants = true;
                    p.trades = true;
                    p
                })
                .collect();
            Scenario {
                name: "seeder",
                about: NAMES[8].1,
                size,
                piece_len: piece_len as u32,
                line_cap: None,
                peers,
                timeout: 900.0,
                up_cap: Some(MIB),
                magnet: false,
                client_seeds: true,
                client_up_limit: None,
                client_dials: false,
                announce_s: 10,
                ratio: None,
                dht: None,
                version: Version::V1,
                utp: None,
            }
        }
        "real-seeds" => {
            let profile: serde_json::Value = serde_json::from_str(REAL_SEEDS).ok()?;
            crate::fit::from_profile("real-seeds", NAMES[9].1, &profile, 256, &mut rng)
        }
        "real-tft" => {
            // A recorded 4 GB download among leechers, rates scaled to a quarter: one fast
            // partial peer (half the pieces), one steady partner behind a long round trip, a
            // slow seed, a few small traders, and peers with deep request queues that take
            // what the client uploads and never unchoke it. The partners choke the client
            // whenever it gives them too little over 10 s.
            let (size, piece_len) = (256 * MIB as u64, 1024 * 1024);
            let n = (size / piece_len as u64) as usize;
            let mut peers = Vec::new();
            let mut big = PeerSpec::new("big", n)
                .rate(2900.0 * KIB)
                .rtt_ms(35.0)
                .cover(&mut rng, 0.48);
            big.wants = true;
            big.tft = Some(50.0 * KIB);
            big.reqq = Some(2048);
            peers.push(big);
            let mut partner = PeerSpec::new("partner", n)
                .rate(600.0 * KIB)
                .rtt_ms(400.0)
                .jitter_ms(200.0)
                .cover(&mut rng, 0.6);
            partner.wants = true;
            partner.tft = Some(30.0 * KIB);
            partner.reqq = Some(1000);
            peers.push(partner);
            peers.push(
                PeerSpec::new("seed", n)
                    .seed()
                    .rate(300.0 * KIB)
                    .rtt_ms(120.0),
            );
            for _ in 0..4 {
                let share = rng.range(0.3, 0.7);
                let mut p = PeerSpec::new("trader", n)
                    .rate(150.0 * KIB)
                    .rtt_ms(rng.log_range(40.0, 300.0))
                    .cover(&mut rng, share);
                p.wants = true;
                p.tft = Some(20.0 * KIB);
                p.fast = true;
                peers.push(p);
            }
            for _ in 0..3 {
                let share = rng.range(0.3, 0.6);
                let mut p = PeerSpec::new("taker", n)
                    .rate(300.0 * KIB)
                    .rtt_ms(rng.range(15.0, 60.0))
                    .cover(&mut rng, share);
                p.wants = true;
                p.asks = 250;
                p.fast = true;
                p.reqq = Some(2000);
                p.chokes = Chokes::At(Vec::new());
                peers.push(p);
            }
            peers.push(watcher(n));
            Scenario {
                name: "real-tft",
                about: NAMES[10].1,
                size,
                piece_len: piece_len as u32,
                line_cap: Some(5.0 * MIB),
                peers,
                timeout: 600.0,
                up_cap: None,
                magnet: false,
                client_seeds: false,
                client_up_limit: Some(600.0 * KIB),
                client_dials: false,
                announce_s: 10,
                ratio: None,
                dht: None,
                version: Version::V1,
                utp: None,
            }
        }
        "dht-cold" | "dht-warm" | "dht-lossy" => {
            // The same swarm in all three, so only the DHT differs.
            let mut rng = Rng::new(seed ^ 0xC01D);
            let (size, piece_len) = (64 * MIB as u64, 64 * 1024);
            let n = (size / piece_len as u64) as usize;
            let mut peers: Vec<PeerSpec> = (0..8)
                .map(|_| {
                    PeerSpec::new("seed", n)
                        .seed()
                        .rate(rng.log_range(200.0 * KIB, 800.0 * KIB))
                        .rtt_ms(rng.log_range(20.0, 300.0))
                })
                .collect();
            peers.push(watcher(n));
            let (idx, nm, dht) = match name {
                // Fitted by `swarmbench probe` on a home line (3 runs): 35-48 %
                // of nodes never answered, 4-6 % of queries to live ones went unanswered,
                // round trips 46-52 ms at p10 and 298-318 ms at p90.
                "dht-cold" => (12, "dht-cold", dht(0.43, (48.0, 305.0), 0.05, 1)),
                "dht-warm" => (13, "dht-warm", dht(0.43, (48.0, 305.0), 0.05, 60)),
                _ => (14, "dht-lossy", dht(0.6, (80.0, 800.0), 0.15, 1)),
            };
            Scenario {
                name: nm,
                about: NAMES[idx].1,
                size,
                piece_len: piece_len as u32,
                line_cap: Some(4.0 * MIB),
                peers,
                timeout: 600.0,
                up_cap: None,
                magnet: true,
                client_seeds: false,
                client_up_limit: None,
                client_dials: false,
                announce_s: 10,
                ratio: None,
                dht: Some(dht),
                version: Version::V1,
                utp: None,
            }
        }
        "utp-clean" | "utp-loss" => {
            let mut rng = Rng::new(seed ^ 0x07F);
            let loss = name == "utp-loss";
            let (size, piece_len) = (64 * MIB as u64, 256 * 1024);
            let n = (size / piece_len as u64) as usize;
            let mut peers: Vec<PeerSpec> = (0..8)
                .map(|_| {
                    let rtt = if loss {
                        rng.range(80.0, 250.0)
                    } else {
                        rng.log_range(20.0, 300.0)
                    };
                    PeerSpec::new("seed", n)
                        .seed()
                        .rate(rng.log_range(300.0 * KIB, 1.2 * MIB))
                        .rtt_ms(rtt)
                })
                .collect();
            peers.push(watcher(n));
            let (idx, nm) = if loss {
                (16, "utp-loss")
            } else {
                (15, "utp-clean")
            };
            Scenario {
                name: nm,
                about: NAMES[idx].1,
                size,
                piece_len: piece_len as u32,
                line_cap: Some(4.0 * MIB),
                peers,
                timeout: 600.0,
                up_cap: None,
                magnet: false,
                client_seeds: false,
                client_up_limit: None,
                client_dials: false,
                announce_s: 10,
                ratio: None,
                dht: None,
                version: Version::V1,
                utp: Some(UtpSpec {
                    loss: if loss { 0.02 } else { 0.0 },
                    down_queue_ms: 100.0,
                    up_queue_ms: 100.0,
                }),
            }
        }
        "utp-seed" => {
            let (size, piece_len) = (32 * MIB as u64, 256 * 1024);
            let n = (size / piece_len as u64) as usize;
            let peers: Vec<PeerSpec> = (0..12)
                .map(|_| {
                    let mut p = PeerSpec::new("leecher", n)
                        .rate(rng.log_range(100.0 * KIB, 400.0 * KIB))
                        .rtt_ms(rng.log_range(20.0, 200.0));
                    p.wants = true;
                    p.trades = true;
                    p
                })
                .collect();
            Scenario {
                name: "utp-seed",
                about: NAMES[17].1,
                size,
                piece_len: piece_len as u32,
                line_cap: None,
                peers,
                timeout: 900.0,
                up_cap: Some(512.0 * KIB),
                magnet: false,
                client_seeds: true,
                client_up_limit: None,
                client_dials: false,
                announce_s: 10,
                ratio: None,
                dht: None,
                version: Version::V1,
                utp: Some(UtpSpec {
                    loss: 0.0,
                    down_queue_ms: 100.0,
                    up_queue_ms: 1000.0,
                }),
            }
        }
        "webseed" => {
            // Behind CGNAT the peers are few and slow; the mirror needs no incoming
            // connection and never leaves.
            let (size, piece_len) = (64 * MIB as u64, 256 * 1024);
            let n = (size / piece_len as u64) as usize;
            let mut peers: Vec<PeerSpec> = (0..2)
                .map(|_| {
                    PeerSpec::new("slow-seed", n)
                        .seed()
                        .rate(rng.log_range(100.0 * KIB, 200.0 * KIB))
                        .rtt_ms(rng.range(80.0, 250.0))
                })
                .collect();
            for _ in 0..6 {
                let mut p = PeerSpec::new("partial", n)
                    .rate(rng.log_range(60.0 * KIB, 300.0 * KIB))
                    .rtt_ms(rng.log_range(30.0, 300.0))
                    .cover(&mut rng, 0.5);
                p.cycle = Some((rng.range(20.0, 40.0), rng.range(5.0, 20.0)));
                peers.push(p);
            }
            let mut mirror = PeerSpec::new("web-seed", n)
                .seed()
                .rate(1.5 * MIB)
                .rtt_ms(60.0);
            mirror.web = true;
            peers.push(mirror);
            peers.push(watcher(n));
            Scenario {
                name: "webseed",
                about: NAMES[18].1,
                size,
                piece_len: piece_len as u32,
                line_cap: Some(4.0 * MIB),
                peers,
                timeout: 600.0,
                up_cap: None,
                magnet: false,
                client_seeds: false,
                client_up_limit: None,
                client_dials: true,
                announce_s: 30,
                ratio: None,
                dht: None,
                version: Version::V1,
                utp: None,
            }
        }
        "seed12" => {
            // The private-tracker race behind CGNAT: download fast, then win the leechers'
            // requests while rivals serve them too, with every connection the client's own.
            let (size, piece_len) = (64 * MIB as u64, 256 * 1024);
            let n = (size / piece_len as u64) as usize;
            let mut peers = vec![PeerSpec::new("seed", n).seed().rate(2.0 * MIB).rtt_ms(40.0)];
            for _ in 0..2 {
                peers.push(
                    PeerSpec::new("slow-seed", n)
                        .seed()
                        .rate(rng.log_range(150.0 * KIB, 400.0 * KIB))
                        .rtt_ms(rng.range(60.0, 200.0)),
                );
            }
            for _ in 0..2 {
                let mut r = PeerSpec::new("rival", n).seed().rate(MIB);
                r.trades = true;
                r.rival = true;
                peers.push(r);
            }
            for i in 0..40 {
                let mut p = PeerSpec::new("leecher", n)
                    .rate(rng.log_range(32.0 * KIB, 128.0 * KIB))
                    .rtt_ms(rng.log_range(20.0, 250.0));
                p.wants = true;
                p.trades = true;
                p.takes = Some(192.0 * KIB);
                if i >= 4 {
                    p.join = rng.range(1.0, 90.0);
                }
                peers.push(p);
            }
            peers.push(watcher(n));
            Scenario {
                name: "seed12",
                about: NAMES[19].1,
                size,
                piece_len: piece_len as u32,
                line_cap: Some(6.0 * MIB),
                peers,
                timeout: 600.0,
                up_cap: Some(MIB),
                magnet: false,
                client_seeds: false,
                client_up_limit: None,
                client_dials: true,
                announce_s: 30,
                ratio: Some(1.2),
                dht: None,
                version: Version::V1,
                utp: None,
            }
        }
        _ => return None,
    };
    Some(s)
}

impl Scenario {
    pub fn pieces(&self) -> usize {
        self.size.div_ceil(u64::from(self.piece_len)) as usize
    }

    /// Pieces at most 2 peers have at the start: the ones a client should fetch first.
    pub fn rare(&self) -> Vec<usize> {
        (0..self.pieces())
            .filter(|&p| {
                self.peers
                    .iter()
                    .filter(|x| !x.watcher && !x.rival && x.join == 0.0 && x.have[p])
                    .count()
                    <= 2
            })
            .collect()
    }

    /// When the last peer with each rare piece at the start leaves (`None`: one stays).
    pub fn rare_gone_at(&self) -> Option<f64> {
        let holders = self
            .peers
            .iter()
            .filter(|x| !x.watcher && !x.rival && x.join == 0.0);
        let rare = self.rare();
        if rare.is_empty() {
            return None;
        }
        let mut last: f64 = 0.0;
        for h in holders {
            if rare.iter().any(|&p| h.have[p]) {
                last = last.max(h.leave?);
            }
        }
        Some(last)
    }
}
