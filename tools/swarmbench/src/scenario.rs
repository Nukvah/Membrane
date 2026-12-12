//! The made-up swarms. Each is built from a seed, so a run can be repeated exactly.
//! Times are seconds after the client's first handshake; speeds are bytes a second.

use std::time::Duration;

use crate::data::Rng;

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
];

impl PeerSpec {
    fn new(label: &'static str, pieces: usize) -> Self {
        Self {
            label,
            rate: None,
            rtt: Duration::ZERO,
            join: 0.0,
            leave: None,
            have: vec![false; pieces],
            watcher: false,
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
}

fn watcher(pieces: usize) -> PeerSpec {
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

pub fn build(name: &str, seed: u64) -> Option<Scenario> {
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
                    .filter(|x| !x.watcher && x.join == 0.0 && x.have[p])
                    .count()
                    <= 2
            })
            .collect()
    }

    /// When the last peer with each rare piece at the start leaves (`None`: one stays).
    pub fn rare_gone_at(&self) -> Option<f64> {
        let holders = self.peers.iter().filter(|x| !x.watcher && x.join == 0.0);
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
