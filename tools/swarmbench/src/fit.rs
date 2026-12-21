//! Real swarms in the bench, from Membrane's swarm recordings:
//!
//! - `swarmbench fit FILE...` reads recordings and prints what their swarms were like as a
//!   profile (JSON): how many peers, how fast, round trips, stalls, how they choked us. A
//!   `real-*` scenario draws its peers from such a profile, so one real swarm becomes many
//!   repeatable variations.
//! - `swarmbench run replay:FILE` turns one recording into a scenario: each recorded peer is
//!   a bench peer that joins when it did, has what it had, sends at the speed it sent while we
//!   kept it busy, and chokes us when it did.
//!
//! Both keep real speeds and real time; only the torrent is smaller. So a replay finishes
//! sooner than the real download did, but should get about the speed it got.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::data::Rng;
use crate::recording::format::{self, Flag, PieceSet, Record, Recording};
use crate::scenario::{Chokes, PeerSpec, Scenario};

const KIB: f64 = 1024.0;
const MIB: f64 = 1024.0 * 1024.0;

/// A choking peer chokes us at least this often a minute to count as flapping.
const FLAP_PER_MIN: f64 = 2.0;

/// One recorded peer, as far as the bench cares.
#[derive(Default)]
pub struct PeerFacts {
    /// Seconds from the recording's start.
    pub join: f64,
    pub left: Option<f64>,
    /// Why it left (`format::LEFT`).
    pub why: u8,
    pub seed: bool,
    /// Share of pieces it had when it came.
    pub cover: f64,
    /// Its pieces when it came, if not all.
    pub set: Option<PieceSet>,
    pub fast: bool,
    pub reqq: Option<u32>,
    /// Its speed to us at each second we kept it busy.
    pub busy: Vec<f64>,
    pub rtt_min: Vec<f64>,
    pub stalls: u32,
    pub stall_waits: Vec<f64>,
    /// Seconds after it came that it choked (false) or unchoked (true) us.
    pub chokes: Vec<(f64, bool)>,
    pub bad: u32,
}

impl PeerFacts {
    fn lived(&self, end: f64) -> f64 {
        self.left.unwrap_or(end) - self.join
    }

    /// Its usual speed when kept busy (the median of its busy seconds).
    pub fn rate(&self) -> Option<f64> {
        quantile(&self.busy, 0.5)
    }

    /// Its round trip without our queue in front: the lowest seen. The recorded round trips
    /// are request to block, and we keep about 2 s of requests waiting at each peer, so
    /// most of them measure our queue, not the line.
    pub fn base_rtt(&self) -> Option<f64> {
        quantile(&self.rtt_min, 0.0)
    }

    fn first_unchoke(&self) -> Option<f64> {
        self.chokes.iter().find(|c| c.1).map(|c| c.0)
    }

    fn choke_count(&self) -> usize {
        self.chokes.iter().filter(|c| !c.1).count()
    }

    /// A peer that keeps choking and unchoking us.
    fn flaps(&self, end: f64) -> bool {
        let mins = self.lived(end) / 60.0;
        mins > 0.0 && self.choke_count() as f64 / mins >= FLAP_PER_MIN && self.choke_count() >= 4
    }

    /// How long each unchoke and each choke lasted.
    fn spells(&self) -> (Vec<f64>, Vec<f64>) {
        let (mut on, mut off) = (Vec::new(), Vec::new());
        for w in self.chokes.windows(2) {
            let d = w[1].0 - w[0].0;
            if w[0].1 && !w[1].1 {
                on.push(d);
            } else if !w[0].1 && w[1].1 {
                off.push(d);
            }
        }
        (on, off)
    }
}

pub struct SwarmFacts {
    pub pieces: u32,
    pub piece_len: u32,
    /// Seconds until we had every piece, if we did.
    pub finished: Option<f64>,
    /// Seconds the recording ran.
    pub end: f64,
    pub peers: Vec<PeerFacts>,
    /// Our download speed each second until we finished (sum of the peers' speeds).
    pub total: Vec<f64>,
    /// Our download cap (bytes a second, 0 none).
    pub cap: f64,
}

fn contains(set: &PieceSet, i: u32) -> bool {
    match set {
        PieceSet::None => false,
        PieceSet::All => true,
        PieceSet::Have(v) => v.binary_search(&i).is_ok(),
        PieceSet::Lack(v) => v.binary_search(&i).is_err(),
        PieceSet::Bits(b) => b
            .get(i as usize / 8)
            .is_some_and(|x| x & (0x80 >> (i % 8)) != 0),
    }
}

fn count(set: &PieceSet, pieces: u32) -> u32 {
    match set {
        PieceSet::None => 0,
        PieceSet::All => pieces,
        PieceSet::Have(v) => v.len() as u32,
        PieceSet::Lack(v) => pieces - v.len() as u32,
        PieceSet::Bits(b) => b.iter().map(|x| x.count_ones()).sum(),
    }
}

/// What one recording says about its swarm.
pub fn facts(rec: &Recording) -> SwarmFacts {
    let h = &rec.header;
    let mut peers: Vec<PeerFacts> = Vec::new();
    let mut index: HashMap<u32, usize> = HashMap::new();
    let mut down: HashMap<u32, f64> = HashMap::new();
    let mut finished = None;
    let mut end = 0.0;
    let mut cap = 0.0;
    let mut per_second: HashMap<u64, f64> = HashMap::new();
    for (ms, r) in &rec.records {
        let t = *ms as f64 / 1000.0;
        end = t;
        match r {
            Record::PeerJoin { peer, flags, .. } => {
                // A peer seen again (it came back): a new bench peer, as it is in the swarm.
                index.insert(*peer, peers.len());
                peers.push(PeerFacts {
                    join: t,
                    fast: flags & format::PEER_FAST != 0,
                    ..PeerFacts::default()
                });
                down.insert(*peer, 0.0);
            }
            Record::PeerReqq { peer, max } => {
                if let Some(i) = index.get(peer).copied() {
                    peers[i].reqq = Some(*max);
                }
            }
            Record::PeerPieces { peer, set } => {
                if let Some(i) = index.get(peer).copied() {
                    let n = count(set, h.pieces);
                    peers[i].cover = f64::from(n) / f64::from(h.pieces.max(1));
                    peers[i].seed = n == h.pieces;
                    peers[i].set = (!peers[i].seed).then(|| set.clone());
                }
            }
            Record::Flag { peer, flag } => {
                if let Some(i) = index.get(peer).copied() {
                    let rel = t - peers[i].join;
                    match flag {
                        Flag::ChokedUs => peers[i].chokes.push((rel, false)),
                        Flag::UnchokedUs => peers[i].chokes.push((rel, true)),
                        _ => {}
                    }
                }
            }
            Record::Stall { peer } => {
                if let Some(i) = index.get(peer).copied() {
                    peers[i].stalls += 1;
                }
            }
            Record::StallEnd { peer, waited_ms } => {
                if let Some(i) = index.get(peer).copied() {
                    peers[i].stall_waits.push(f64::from(*waited_ms));
                }
            }
            Record::BadData { peer, clear } => {
                if *clear && let Some(i) = index.get(peer).copied() {
                    peers[i].bad += 1;
                }
            }
            Record::PeerLeft { peer, why, .. } => {
                if let Some(i) = index.remove(peer) {
                    peers[i].left = Some(t);
                    peers[i].why = *why;
                }
                down.remove(peer);
            }
            Record::Speed {
                peer,
                busy,
                down: d,
                ..
            } => {
                if let Some(d) = d {
                    down.insert(*peer, format::speed_of(*d));
                }
                let now = down.get(peer).copied().unwrap_or(0.0);
                if finished.is_none() {
                    *per_second.entry(*ms / 1000).or_default() += now;
                }
                if *busy && let Some(i) = index.get(peer).copied() {
                    peers[i].busy.push(now);
                }
            }
            Record::Rtt { peer, min_ms, .. } => {
                if let Some(i) = index.get(peer).copied() {
                    peers[i].rtt_min.push(f64::from(*min_ms));
                }
            }
            Record::Limits { down, .. } => cap = f64::from(*down),
            Record::Finished => finished = Some(t),
            _ => {}
        }
    }
    let mut secs: Vec<(u64, f64)> = per_second.into_iter().collect();
    secs.sort_by_key(|s| s.0);
    SwarmFacts {
        pieces: h.pieces,
        piece_len: h.piece_len,
        finished,
        end,
        peers,
        total: secs.into_iter().map(|s| s.1).collect(),
        cap,
    }
}

pub fn quantile(v: &[f64], q: f64) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let x = q * (s.len() - 1) as f64;
    let (lo, hi) = (x.floor() as usize, x.ceil() as usize);
    Some(s[lo] + (s[hi] - s[lo]) * (x - lo as f64))
}

const QS: [f64; 5] = [0.1, 0.25, 0.5, 0.75, 0.9];

/// The 10, 25, 50, 75 and 90 % points, rounded.
fn spread(v: &[f64], scale: f64) -> Value {
    if v.is_empty() {
        return Value::Null;
    }
    Value::Array(
        QS.iter()
            .map(|q| json!(((quantile(v, *q).unwrap() / scale) * 100.0).round() / 100.0))
            .collect(),
    )
}

/// The profile of the swarms in `files`.
pub fn fit(files: &[String]) -> anyhow::Result<Value> {
    let mut all = Vec::new();
    for f in files {
        let rec = crate::recording::read(Path::new(f))?;
        let s = facts(&rec);
        if s.peers.is_empty() {
            eprintln!("{f}: no peers, left out");
            continue;
        }
        all.push(s);
    }
    anyhow::ensure!(!all.is_empty(), "no recording with peers");
    let mut peers_n = Vec::new();
    let mut finish = Vec::new();
    let mut total = Vec::new();
    let mut size = Vec::new();
    let (mut rate, mut rtt, mut stalls, mut waits, mut first, mut join) = (
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    );
    let (mut on, mut off) = (Vec::new(), Vec::new());
    let (mut n, mut seeds, mut fast, mut flappers, mut bad, mut never) = (0, 0, 0, 0, 0, 0);
    let mut left_early = Vec::new();
    let mut reqq: HashMap<u32, u32> = HashMap::new();
    let mut cover = Vec::new();
    for s in &all {
        // Peers that were there while we downloaded.
        let until = s.finished.unwrap_or(s.end);
        let present: Vec<&PeerFacts> = s.peers.iter().filter(|p| p.join < until).collect();
        peers_n.push(present.len() as f64);
        if let Some(f) = s.finished {
            finish.push(f);
        }
        total.extend(s.total.iter().copied());
        size.push(f64::from(s.pieces) * f64::from(s.piece_len) / MIB);
        for p in present {
            n += 1;
            join.push(p.join);
            if p.seed {
                seeds += 1;
            } else {
                cover.push(p.cover);
            }
            fast += usize::from(p.fast);
            *reqq.entry(p.reqq.unwrap_or(0)).or_default() += 1;
            if p.bad > 0 {
                bad += 1;
            }
            if let Some(l) = p.left
                && l < until
                && p.why != format::LEFT_US
            {
                left_early.push(l - p.join);
            }
            if let Some(r) = p.rate()
                && r > 0.0
            {
                rate.push(r);
            }
            if let Some(r) = p.base_rtt() {
                rtt.push(r);
            }
            let busy_min = p.busy.len() as f64 / 60.0;
            if busy_min >= 0.5 {
                stalls.push(f64::from(p.stalls) / busy_min);
            }
            waits.extend(p.stall_waits.iter().copied());
            match p.first_unchoke() {
                Some(f) => first.push(f),
                None => never += 1,
            }
            if p.flaps(until) {
                flappers += 1;
                let (a, b) = p.spells();
                on.extend(a);
                off.extend(b);
            }
        }
    }
    let share = |k: usize| (k as f64 / n.max(1) as f64 * 1000.0).round() / 1000.0;
    let mut reqq: Vec<(u32, u32)> = reqq.into_iter().collect();
    reqq.sort();
    Ok(json!({
        "about": "Fitted from swarm recordings: quantiles are the 10, 25, 50, 75 and 90 % points.",
        "recordings": all.len(),
        "size_mib": spread(&size, 1.0),
        "piece_kib": all[0].piece_len / 1024,
        "finish_s": spread(&finish, 1.0),
        "total_mib_s": spread(&total, MIB),
        "peers": spread(&peers_n, 1.0),
        "join_s": spread(&join, 1.0),
        "seed_share": share(seeds),
        "partial_cover": spread(&cover, 1.0),
        "left_early_share": share(left_early.len()),
        "left_after_s": spread(&left_early, 1.0),
        "rate_kib_s": spread(&rate, KIB),
        "rtt_ms": spread(&rtt, 1.0),
        "stalls_per_busy_min": spread(&stalls, 1.0),
        "stall_wait_ms": spread(&waits, 1.0),
        "first_unchoke_s": spread(&first, 1.0),
        "never_unchoked_share": share(never),
        "flapper_share": share(flappers),
        "flap_on_s": spread(&on, 1.0),
        "flap_off_s": spread(&off, 1.0),
        "fast_share": share(fast),
        "reqq": reqq.iter().map(|(q, k)| json!([q, share(*k as usize)])).collect::<Vec<_>>(),
        "bad_share": share(bad),
    }))
}

/// A value drawn from five quantiles (10..90 %), straight lines between them and a bit past.
fn draw(rng: &mut Rng, q: &Value) -> f64 {
    let v: Vec<f64> = q
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();
    if v.len() != 5 {
        return 0.0;
    }
    // Knots at 0, 10, 25, 50, 75, 90, 100 %, the ends a step past 10 and 90 %.
    let lo = (v[0] - (v[1] - v[0]) * 0.67).max(v[0] * 0.5).max(0.0);
    let hi = v[4] + (v[4] - v[3]) * 0.67;
    let xs = [0.0, 0.1, 0.25, 0.5, 0.75, 0.9, 1.0];
    let ys = [lo, v[0], v[1], v[2], v[3], v[4], hi];
    let u = rng.f64();
    let k = xs.iter().rposition(|x| *x <= u).unwrap_or(0).min(5);
    ys[k] + (ys[k + 1] - ys[k]) * (u - xs[k]) / (xs[k + 1] - xs[k])
}

fn val(p: &Value, k: &str, i: usize) -> f64 {
    p[k].get(i).and_then(Value::as_f64).unwrap_or(0.0)
}

/// A scenario drawn from a profile: real speeds and timing, a `size_mib` torrent.
pub fn from_profile(
    name: &'static str,
    about: &'static str,
    profile: &Value,
    size_mib: u64,
    rng: &mut Rng,
) -> Scenario {
    let p = profile;
    let piece_len = (p["piece_kib"].as_u64().unwrap_or(1024) * 1024) as u32;
    let size = size_mib * MIB as u64;
    let n = size.div_ceil(u64::from(piece_len)) as usize;
    let count = draw(rng, &p["peers"]).round().max(3.0) as usize;
    let seed_share = p["seed_share"].as_f64().unwrap_or(1.0);
    let flappers = p["flapper_share"].as_f64().unwrap_or(0.0);
    let fast = p["fast_share"].as_f64().unwrap_or(0.0);
    let bad = p["bad_share"].as_f64().unwrap_or(0.0);
    let never = p["never_unchoked_share"].as_f64().unwrap_or(0.0);
    let reqq: Vec<(u32, f64)> = p["reqq"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| Some((x[0].as_u64()? as u32, x[1].as_f64()?)))
                .collect()
        })
        .unwrap_or_default();
    let mut peers = Vec::new();
    for _ in 0..count {
        let mut s = PeerSpec::new("seed", n);
        if rng.chance(seed_share) {
            s.have.iter_mut().for_each(|h| *h = true);
        } else {
            s.label = "partial";
            let c = draw(rng, &p["partial_cover"]).clamp(0.05, 0.99);
            s.have.iter_mut().for_each(|h| *h = rng.chance(c));
        }
        s.rate = Some(draw(rng, &p["rate_kib_s"]).max(4.0) * KIB);
        s.rtt = Duration::from_secs_f64(draw(rng, &p["rtt_ms"]).max(5.0) / 1000.0);
        s.stalls = draw(rng, &p["stalls_per_busy_min"]);
        s.join = draw(rng, &p["join_s"]).max(0.0);
        if rng.chance(p["left_early_share"].as_f64().unwrap_or(0.0)) {
            s.leave = Some(s.join + draw(rng, &p["left_after_s"]).max(1.0));
        }
        s.fast = rng.chance(fast);
        let mut u = rng.f64();
        for (q, share) in &reqq {
            if u < *share {
                s.reqq = (*q > 0).then_some(*q);
                break;
            }
            u -= share;
        }
        if s.fast && s.reqq.is_none() {
            s.reqq = Some(250);
        }
        let first = draw(rng, &p["first_unchoke_s"]).max(0.0);
        s.chokes = if rng.chance(never) {
            Chokes::At(Vec::new())
        } else if rng.chance(flappers) {
            Chokes::Flap {
                first,
                on: (
                    val(p, "flap_on_s", 0).max(0.2),
                    val(p, "flap_on_s", 4).max(0.5),
                ),
                off: (
                    val(p, "flap_off_s", 0).max(0.1),
                    val(p, "flap_off_s", 4).max(0.2),
                ),
            }
        } else {
            Chokes::After(first)
        };
        if rng.chance(bad) {
            s.corrupt = 0.02;
        }
        peers.push(s);
    }
    // At least one peer has each piece.
    for i in 0..n {
        if !peers.iter().any(|x| x.have[i]) {
            let k = rng.below(peers.len());
            peers[k].have[i] = true;
        }
    }
    peers.push(crate::scenario::watcher(n));
    Scenario {
        name,
        about,
        size,
        piece_len,
        line_cap: Some(val(p, "total_mib_s", 4) * MIB),
        peers,
        timeout: 900.0,
        up_cap: None,
        magnet: false,
        client_seeds: false,
        client_up_limit: None,
        client_dials: false,
        announce_s: 10,
        ratio: None,
        dht: None,
        version: crate::data::Version::V1,
        utp: None,
    }
}

/// One recording as a scenario (`run replay:FILE`), the torrent cut to `size_mib`.
pub fn replay(path: &str, size_mib: u64) -> anyhow::Result<Scenario> {
    let rec = crate::recording::read(Path::new(path))?;
    let s = facts(&rec);
    anyhow::ensure!(!s.peers.is_empty(), "{path}: no peers in this recording");
    let piece_len = s.piece_len;
    let size = (size_mib * MIB as u64).min(u64::from(s.pieces) * u64::from(piece_len));
    let n = size.div_ceil(u64::from(piece_len)) as usize;
    let until = s.finished.unwrap_or(s.end);
    let mut peers = Vec::new();
    for p in s.peers.iter().filter(|p| p.join < until) {
        let mut b = PeerSpec::new(if p.seed { "seed" } else { "partial" }, n);
        // Real pieces map onto the bench's by position: bench piece i stands for real
        // pieces i*R/n.. (a stretch of the real torrent).
        for (i, h) in b.have.iter_mut().enumerate() {
            let real = (i as u64 * u64::from(s.pieces) / n as u64) as u32;
            *h = p.seed || p.set.as_ref().is_some_and(|set| contains(set, real));
        }
        // A peer never kept busy: its speed is unknown; a slow guess.
        b.rate = Some(p.rate().filter(|r| *r > 0.0).unwrap_or(16.0 * KIB));
        b.rtt = Duration::from_secs_f64(p.base_rtt().unwrap_or(200.0) / 1000.0);
        let busy_min = p.busy.len() as f64 / 60.0;
        b.stalls = if busy_min > 0.0 {
            f64::from(p.stalls) / busy_min
        } else {
            0.0
        };
        b.join = p.join;
        if p.why != format::LEFT_US {
            b.leave = p.left;
        }
        b.fast = p.fast;
        b.reqq = p.reqq;
        b.chokes = Chokes::At(p.chokes.clone());
        if p.bad > 0 {
            b.corrupt = 0.02;
        }
        peers.push(b);
    }
    for i in 0..n {
        if !peers.iter().any(|x| x.have[i]) {
            let k = (i * 7919) % peers.len();
            peers[k].have[i] = true;
        }
    }
    peers.push(crate::scenario::watcher(n));
    let cap = if s.cap > 0.0 { Some(s.cap) } else { None };
    let real = quantile(&s.total, 0.5).unwrap_or(0.0);
    let about = format!(
        "Replay of a recording: {} peers, real torrent {} MiB, finished in {}, {:.2} MiB/s median.",
        peers.len() - 1,
        u64::from(s.pieces) * u64::from(piece_len) / MIB as u64,
        s.finished.map_or("-".into(), |f| format!("{f:.0} s")),
        real / MIB,
    );
    Ok(Scenario {
        name: "replay",
        about: Box::leak(about.into_boxed_str()),
        size,
        piece_len,
        line_cap: cap,
        peers,
        timeout: 1200.0,
        up_cap: None,
        magnet: false,
        client_seeds: false,
        client_up_limit: None,
        client_dials: false,
        announce_s: 10,
        ratio: None,
        dht: None,
        version: crate::data::Version::V1,
        utp: None,
    })
}

/// `swarmbench replay FILE`: what the replay would be, and the real speed to compare with.
pub fn describe(path: &str) -> anyhow::Result<()> {
    let rec = crate::recording::read(Path::new(path))?;
    let s = facts(&rec);
    let until = s.finished.unwrap_or(s.end);
    let mut out = String::new();
    use std::fmt::Write as _;
    let _ = writeln!(
        out,
        "{} pieces of {} KiB; finished {}; speed median {:.2} MiB/s, 90 % {:.2}",
        s.pieces,
        s.piece_len / 1024,
        s.finished
            .map_or("never".into(), |f| format!("at {f:.1} s")),
        quantile(&s.total, 0.5).unwrap_or(0.0) / MIB,
        quantile(&s.total, 0.9).unwrap_or(0.0) / MIB,
    );
    for (i, p) in s.peers.iter().enumerate().filter(|(_, p)| p.join < until) {
        let _ = writeln!(
            out,
            "peer {:>3}: {} at {:>6.1} s{}, {:>8.0} KiB/s busy, rtt {:>5.0} ms, {} stalls, {} chokes{}{}",
            i + 1,
            if p.seed { "seed   " } else { "partial" },
            p.join,
            p.left.map_or(String::new(), |l| format!(
                " to {l:.1} s ({})",
                format::LEFT[usize::from(p.why).min(5)]
            )),
            p.rate().unwrap_or(0.0) / KIB,
            p.base_rtt().unwrap_or(0.0),
            p.stalls,
            p.choke_count(),
            if p.flaps(until) { " (flaps)" } else { "" },
            p.reqq.map_or(String::new(), |q| format!(", reqq {q}")),
        );
    }
    crate::recording::print(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantiles_interpolate() {
        let v = [4.0, 1.0, 3.0, 2.0, 5.0];
        assert_eq!(quantile(&v, 0.0), Some(1.0));
        assert_eq!(quantile(&v, 0.5), Some(3.0));
        assert_eq!(quantile(&v, 0.25), Some(2.0));
        assert_eq!(quantile(&[], 0.5), None);
    }

    #[test]
    fn draws_stay_near_the_profile() {
        let q = json!([10.0, 20.0, 30.0, 40.0, 50.0]);
        let mut rng = Rng::new(7);
        let v: Vec<f64> = (0..4000).map(|_| draw(&mut rng, &q)).collect();
        let m = quantile(&v, 0.5).unwrap();
        assert!((27.0..33.0).contains(&m), "median {m}");
        assert!(v.iter().all(|x| (3.0..=57.0).contains(x)));
    }

    #[test]
    fn real_seeds_has_every_piece_somewhere() {
        for seed in 1..=5 {
            let sc = crate::scenario::build("real-seeds", seed).unwrap();
            let n = sc.pieces();
            assert!((0..n).all(|i| sc.peers.iter().any(|p| !p.watcher && p.have[i])));
            assert!(sc.peers.iter().filter(|p| !p.watcher).count() >= 3);
        }
    }
}
