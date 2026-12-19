//! Which peers we upload to.
//!
//! BitTorrent's tit-for-tat: a few upload slots per torrent go to the peers that give us the
//! most, so peers that share get more back; one more slot rotates among the others
//! (optimistic unchoke), so newcomers and peers we haven't tried get a chance and we find
//! faster partners.
//!
//! - Every 10 s (a full round): the interested peers we downloaded most from in the last
//!   round keep the regular slots; when we are seeding, the ones we uploaded most to (they
//!   take the data fastest). Ties keep whoever is already unchoked.
//! - How many regular slots: at least [`SLOTS`], more while the peers we upload to take
//!   their share (libtorrent's rate-based rule): the fastest must take 1 KiB/s, the next
//!   3 KiB/s, the next 5 KiB/s and so on; one slot more than pass. A fixed 4 (qBittorrent's
//!   default) left most of a fast line idle when the peers are slow; with a speed cap the
//!   rates fall as slots are added, so the count settles below what the cap carries.
//!   While downloading, every interested peer gets a share at first (up to [`START_SLOTS`]),
//!   and when every unchoked peer passes, the slots grow at once to what the upload carries
//!   (at most double): peers that trade tit-for-tat choke anyone who doesn't give back within
//!   seconds, and one more slot every 10 s took minutes to reach them all.
//! - Every 30 s the optimistic slots move to the interested peers that waited longest for
//!   one (peers never tried come first). One optimistic slot per 5 regular ones, at least one.
//! - When a peer becomes interested between rounds it is unchoked at once if a slot is free.
//! - Dropping slow peers, moderately: only when the torrent is at its peer limit and other
//!   peers wait for a connection, at most one a minute, a peer connected for 2 minutes that
//!   neither gave nor took a byte in the last minute. It is tried again later. Of several
//!   such peers, the one with the lowest canonical priority goes (BEP 40), so both ends of
//!   a link agree on which links to keep; without one, the one idle longest.

pub mod seam;
pub use seam::*;

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// Regular upload slots per torrent at least, besides the optimistic ones.
pub const SLOTS: usize = 4;
/// Regular upload slots before the first full round, while downloading. Nothing is measured
/// yet, and peers that trade tit-for-tat decide in their first seconds whether we give back:
/// so everyone interested gets a share, up to this many, and the rate-based rule trims after
/// 10 s. A torrent that starts as a seed starts at [`SLOTS`].
pub const START_SLOTS: usize = 20;
/// A full round sooner than this after the last one keeps the slots as they are.
const MEASURE_MIN: Duration = Duration::from_secs(5);
/// Regular upload slots per torrent at most.
pub const MAX_SLOTS: usize = 40;
/// The rate-based rule (see the module docs): the first threshold, and how much it rises
/// per slot, in bytes a second.
const RATE_FIRST: f64 = 1024.0;
const RATE_STEP: f64 = 2048.0;
/// How long a peer keeps the optimistic slot.
pub const OPTIMISTIC_TURN: Duration = Duration::from_secs(30);
/// At most one peer dropped this often, per torrent.
pub const DROP_EVERY: Duration = Duration::from_secs(60);
/// A peer dropped gave and took nothing for this long...
pub const DROP_IDLE: Duration = Duration::from_secs(60);
/// ...and was connected at least this long.
pub const DROP_MIN_AGE: Duration = Duration::from_secs(120);

#[derive(Debug)]
pub struct TitForTat {
    /// Byte counts at the last full round, and when it was.
    last: HashMap<SocketAddr, (u64, u64)>,
    last_round: Option<Instant>,
    /// Bytes a second, down from and up to each peer, over the last full round.
    rates: HashMap<SocketAddr, (f64, f64)>,
    /// Regular slots this round (see the module docs).
    slots: usize,
    /// The optimistic peers, and since when.
    optimistic: Vec<(SocketAddr, Instant)>,
    /// When each peer last had the optimistic slot.
    had_turn: HashMap<SocketAddr, Instant>,
    /// When each peer was first seen, and when it last gave or took a byte.
    seen: HashMap<SocketAddr, (Instant, Instant)>,
    last_drop: Option<Instant>,
}

impl Default for TitForTat {
    fn default() -> Self {
        Self {
            last: HashMap::new(),
            last_round: None,
            rates: HashMap::new(),
            slots: START_SLOTS,
            optimistic: Vec::new(),
            had_turn: HashMap::new(),
            seen: HashMap::new(),
            last_drop: None,
        }
    }
}

/// The rate the n-th fastest peer must take for n regular slots (n from 1).
fn threshold_for(n: usize) -> f64 {
    RATE_FIRST + RATE_STEP * (n.saturating_sub(1)) as f64
}

/// One optimistic slot per 5 regular ones, at least one.
fn optimistic_slots(slots: usize) -> usize {
    (slots / 5).max(1)
}

impl TitForTat {
    /// The rate-based rule on what the unchoked peers took in the last round.
    fn rate_based_slots(&self, peers: &[ChokePeer], seeding: bool) -> usize {
        let mut up: Vec<f64> = peers
            .iter()
            .filter(|p| p.unchoked)
            .filter_map(|p| self.rates.get(&p.addr).map(|r| r.1))
            .collect();
        up.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
        let unchoked = up.len();
        let total: f64 = up.iter().sum();
        let mut threshold = RATE_FIRST;
        let mut n = 0;
        for r in up {
            if r < threshold {
                break;
            }
            n += 1;
            threshold += RATE_STEP;
        }
        let mut slots = n + 1;
        if !seeding && n > 0 && n == unchoked {
            // Every peer took its share: grow faster than one slot a round, up to as many
            // as the upload we have now still passes the rule for (the n-th peer gets
            // total / n), at most twice as many. One a round took minutes to reach the
            // 20 or so a fast line carries, while peers that want a share back waited.
            let mut fit = n;
            while fit < 2 * n && total / (fit + 1) as f64 >= threshold_for(fit + 1) {
                fit += 1;
            }
            slots = slots.max(fit);
        }
        slots.clamp(SLOTS, MAX_SLOTS)
    }

    fn update_rates(&mut self, now: Instant, peers: &[ChokePeer], seeding: bool) {
        let secs = self
            .last_round
            .map(|t| now.saturating_duration_since(t).as_secs_f64())
            .filter(|s| *s > 0.0);
        self.rates.clear();
        for p in peers {
            // While downloading, a peer that came after the last round moved all its bytes
            // since then, so the rate rule sees what the first peers took. When seeding it
            // counts from now: a newcomer doesn't push out the peers already taking pieces
            // (counting it in full made the first copy of a new torrent 3 s slower).
            let new_peer = if seeding {
                (p.downloaded, p.uploaded)
            } else {
                (0, 0)
            };
            let (d0, u0) = self.last.get(&p.addr).copied().unwrap_or(new_peer);
            let rate =
                |now: u64, then: u64| secs.map_or(0.0, |s| now.saturating_sub(then) as f64 / s);
            self.rates
                .insert(p.addr, (rate(p.downloaded, d0), rate(p.uploaded, u0)));
        }
        for p in peers {
            let moved = self
                .rates
                .get(&p.addr)
                .is_some_and(|(d, u)| *d > 0.0 || *u > 0.0);
            let e = self.seen.entry(p.addr).or_insert((now, now));
            if moved {
                e.1 = now;
            }
        }
        self.last = peers
            .iter()
            .map(|p| (p.addr, (p.downloaded, p.uploaded)))
            .collect();
        self.last_round = Some(now);
        let here: HashSet<SocketAddr> = peers.iter().map(|p| p.addr).collect();
        self.had_turn.retain(|a, _| here.contains(a));
        self.seen.retain(|a, _| here.contains(a));
    }

    /// The peer to drop to make room, if the torrent is crowded (see the module docs).
    fn pick_drop(&mut self, now: Instant, peers: &[ChokePeer]) -> Option<SocketAddr> {
        if self
            .last_drop
            .is_some_and(|t| now.saturating_duration_since(t) < DROP_EVERY)
        {
            return None;
        }
        let addr = peers
            .iter()
            .filter(|p| !p.unchoked)
            .filter_map(|p| Some((p.addr, p.priority, *self.seen.get(&p.addr)?)))
            .filter(|(_, _, (first, last))| {
                now.saturating_duration_since(*first) >= DROP_MIN_AGE
                    && now.saturating_duration_since(*last) >= DROP_IDLE
            })
            // `None` (priority unknown) comes first.
            .min_by_key(|(a, priority, (_, last))| (*priority, *last, *a))?
            .0;
        self.last_drop = Some(now);
        Some(addr)
    }

    /// Interested peers, best first.
    fn ranked<'a>(&self, seeding: bool, peers: &'a [ChokePeer]) -> Vec<&'a ChokePeer> {
        let mut v: Vec<&ChokePeer> = peers.iter().filter(|p| p.interested).collect();
        let key = |p: &ChokePeer| {
            let (down, up) = self.rates.get(&p.addr).copied().unwrap_or_default();
            if seeding { (up, 0.0) } else { (down, up) }
        };
        v.sort_by(|a, b| {
            key(b)
                .partial_cmp(&key(a))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(b.unchoked.cmp(&a.unchoked))
                .then(a.addr.cmp(&b.addr))
        });
        v
    }
}

impl Choker for TitForTat {
    fn round(&mut self, round: ChokeRound, peers: &[ChokePeer]) -> ChokeDecision {
        let ChokeRound {
            now,
            full,
            seeding,
            crowded,
        } = round;
        if seeding && self.last_round.is_none() {
            // Seeding from the start: nobody gives back, so no reason to share widely.
            self.slots = SLOTS;
        }
        if !full {
            // Only unchoke more, up to the slots (optimistic one included).
            let mut out: Vec<SocketAddr> = peers
                .iter()
                .filter(|p| p.unchoked)
                .map(|p| p.addr)
                .collect();
            let mut used = peers.iter().filter(|p| p.unchoked && p.interested).count();
            let all = self.slots + optimistic_slots(self.slots);
            for p in self.ranked(seeding, peers) {
                if used >= all {
                    break;
                }
                if !p.unchoked {
                    out.push(p.addr);
                    used += 1;
                }
            }
            return ChokeDecision {
                unchoke: out,
                drop: None,
            };
        }

        // A round right after the start (the first peers arrive) measures nothing yet.
        let measured = self
            .last_round
            .is_some_and(|t| now.saturating_duration_since(t) >= MEASURE_MIN);
        self.update_rates(now, peers, seeding);
        if measured {
            self.slots = self.rate_based_slots(peers, seeding);
        }
        let ranked = self.ranked(seeding, peers);
        let regular: Vec<SocketAddr> = ranked.iter().take(self.slots).map(|p| p.addr).collect();
        let mut others: Vec<&ChokePeer> = ranked.into_iter().skip(self.slots).collect();

        // Optimistic peers keep their turn while they still wait for a regular slot.
        let want = optimistic_slots(self.slots);
        self.optimistic.retain(|(a, since)| {
            now.saturating_duration_since(*since) < OPTIMISTIC_TURN
                && others.iter().any(|p| p.addr == *a)
        });
        self.optimistic.truncate(want);
        others.retain(|p| !self.optimistic.iter().any(|(a, _)| *a == p.addr));
        others.sort_by_key(|p| (self.had_turn.get(&p.addr).copied(), p.addr));
        for p in others.into_iter().take(want - self.optimistic.len()) {
            self.had_turn.insert(p.addr, now);
            self.optimistic.push((p.addr, now));
        }
        let unchoke: Vec<SocketAddr> = regular
            .into_iter()
            .chain(self.optimistic.iter().map(|(a, _)| *a))
            .collect();
        let drop = if crowded {
            self.pick_drop(now, peers)
        } else {
            None
        };
        ChokeDecision { unchoke, drop }
    }
}

/// Gives each torrent a [`TitForTat`] choker when it starts.
#[derive(Debug, Default, Clone, Copy)]
pub struct TitForTatFactory;

impl ChokerFactory for TitForTatFactory {
    fn create(&self) -> Box<dyn Choker> {
        Box::new(TitForTat::default())
    }
}

/// Unchokes every interested peer. Only for the local test swarms
/// (`local_swarm`, `crowd`): with one seeder and 220 slow peers that all choke, a newcomer
/// waits many minutes for a turn, and the load check measures memory with data flowing.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnchokeAll;

impl Choker for UnchokeAll {
    fn round(&mut self, _round: ChokeRound, peers: &[ChokePeer]) -> ChokeDecision {
        ChokeDecision {
            unchoke: peers
                .iter()
                .filter(|p| p.interested)
                .map(|p| p.addr)
                .collect(),
            drop: None,
        }
    }
}

impl ChokerFactory for UnchokeAll {
    fn create(&self) -> Box<dyn Choker> {
        Box::new(UnchokeAll)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};

    fn addr(id: u8) -> SocketAddr {
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(10, 0, 0, id)), 6881)
    }

    fn id(a: SocketAddr) -> u8 {
        match a.ip() {
            IpAddr::V4(v4) => v4.octets()[3],
            IpAddr::V6(_) => 0,
        }
    }

    /// A swarm of peers, all interested, with byte counts we move forward.
    struct Swarm {
        peers: Vec<ChokePeer>,
        choker: TitForTat,
        now: Instant,
    }

    impl Swarm {
        fn new(n: u8) -> Self {
            let peers = (1..=n)
                .map(|i| ChokePeer {
                    addr: addr(i),
                    interested: true,
                    unchoked: false,
                    downloaded: 0,
                    uploaded: 0,
                    priority: None,
                })
                .collect();
            Self {
                peers,
                choker: TitForTat::default(),
                now: Instant::now(),
            }
        }

        fn decide(&mut self, full: bool, seeding: bool, crowded: bool) -> ChokeDecision {
            let round = ChokeRound {
                now: self.now,
                full,
                seeding,
                crowded,
            };
            let d = self.choker.round(round, &self.peers);
            for p in &mut self.peers {
                p.unchoked = d.unchoke.contains(&p.addr);
            }
            d
        }

        fn round(&mut self, full: bool, seeding: bool) -> Vec<u8> {
            let d = self.decide(full, seeding, false);
            let mut ids: Vec<u8> = d.unchoke.iter().map(|a| id(*a)).collect();
            ids.sort();
            ids
        }

        /// 10 s pass; peer i gives us `down[i]` and takes `up[i]` bytes a second.
        fn pass(&mut self, down: &[u64], up: &[u64]) {
            self.now += Duration::from_secs(10);
            for (i, p) in self.peers.iter_mut().enumerate() {
                p.downloaded += 10 * down.get(i).copied().unwrap_or(0);
                p.uploaded += 10 * up.get(i).copied().unwrap_or(0);
            }
        }
    }

    #[test]
    fn interested_peers_are_unchoked_at_once_up_to_the_slots() {
        let mut s = Swarm::new(30);
        let got = s.round(false, false);
        assert_eq!(got.len(), START_SLOTS + optimistic_slots(START_SLOTS));
        // A between-rounds round never chokes.
        s.peers[29].interested = false;
        let again = s.round(false, false);
        assert_eq!(again, got);
    }

    #[test]
    fn the_peers_that_give_most_keep_their_slots() {
        let mut s = Swarm::new(8);
        s.round(true, false);
        // Peers 5..8 give us the most.
        s.pass(&[1, 2, 3, 4, 50, 60, 70, 80], &[]);
        let got = s.round(true, false);
        assert_eq!(got.len(), SLOTS + 1);
        for id in [5, 6, 7, 8] {
            assert!(got.contains(&id), "{id} not unchoked: {got:?}");
        }
    }

    #[test]
    fn everyone_shares_at_first_then_a_slow_line_trims() {
        let mut s = Swarm::new(30);
        let start = START_SLOTS + optimistic_slots(START_SLOTS);
        assert_eq!(s.round(true, false).len(), start);
        // 240 KiB/s over 24 peers: 10 KiB/s each passes the rule for 5 slots only.
        let up: Vec<u64> = (0..30)
            .map(|i| if i < start { 10 * 1024 } else { 0 })
            .collect();
        s.pass(&[], &up);
        assert_eq!(s.round(true, false).len(), 6 + optimistic_slots(6));
    }

    #[test]
    fn slots_grow_fast_while_every_peer_takes_its_share() {
        let mut s = Swarm::new(40);
        s.round(true, false);
        // A slow line first: down to 4 slots (+1 optimistic).
        s.pass(&[], &[2 * 1024; 40]);
        assert_eq!(s.round(true, false).len(), SLOTS + 1);
        // Then the 5 unchoked take 200 KiB/s each: twice the slots at once, not one more.
        let unchoked: Vec<u64> = s
            .peers
            .iter()
            .map(|p| if p.unchoked { 200 * 1024 } else { 0 })
            .collect();
        s.pass(&[], &unchoked);
        assert_eq!(s.round(true, false).len(), 10 + optimistic_slots(10));
    }

    #[test]
    fn seeding_counts_upload() {
        let mut s = Swarm::new(6);
        s.round(true, true);
        // Nobody sends to a seed; 1..4 take the most.
        s.pass(&[], &[90, 80, 70, 60, 1, 1]);
        let got = s.round(true, true);
        for id in [1, 2, 3, 4] {
            assert!(got.contains(&id), "{id} not unchoked: {got:?}");
        }
    }

    #[test]
    fn the_optimistic_slot_goes_round() {
        let mut s = Swarm::new(8);
        s.round(true, false);
        let mut had = HashSet::new();
        // The same four give the most all along; the other four share the fifth slot.
        for _ in 0..12 {
            s.pass(&[0, 0, 0, 0, 9, 9, 9, 9], &[]);
            let got = s.round(true, false);
            assert_eq!(got.len(), SLOTS + 1);
            had.extend(got.into_iter().filter(|id| *id <= 4));
        }
        assert_eq!(had.len(), 4, "every waiting peer had a turn: {had:?}");
    }

    #[test]
    fn the_optimistic_peer_keeps_its_turn_for_30_seconds() {
        let mut s = Swarm::new(6);
        s.round(true, false);
        s.pass(&[0, 0, 9, 9, 9, 9], &[]);
        let first = s.round(true, false);
        let opt: Vec<u8> = first.iter().copied().filter(|id| *id <= 2).collect();
        assert_eq!(opt.len(), 1);
        s.pass(&[0, 0, 9, 9, 9, 9], &[]);
        assert!(s.round(true, false).contains(&opt[0]));
        s.pass(&[0, 0, 9, 9, 9, 9], &[]);
        assert!(s.round(true, false).contains(&opt[0]));
        s.pass(&[0, 0, 9, 9, 9, 9], &[]);
        assert!(
            !s.round(true, false).contains(&opt[0]),
            "turn over after 30 s"
        );
    }

    #[test]
    fn uninterested_peers_are_choked_and_few_peers_all_get_in() {
        let mut s = Swarm::new(3);
        s.peers[2].interested = false;
        assert_eq!(s.round(true, false), [1, 2]);
    }

    #[test]
    fn a_crowded_torrent_drops_one_idle_peer_a_minute() {
        let mut s = Swarm::new(8);
        let start = s.now;
        // Peers 1..6 trade; 7 and 8 give and take nothing.
        let trade = [5, 5, 5, 5, 5, 5, 0, 0];
        s.decide(true, false, true);
        let mut dropped = vec![];
        for _ in 0..30 {
            s.pass(&trade, &trade);
            let d = s.decide(true, false, true);
            if let Some(a) = d.drop {
                dropped.push((s.now, id(a)));
                s.peers.retain(|p| p.addr != a);
            }
        }
        let ids: Vec<u8> = dropped.iter().map(|(_, i)| *i).collect();
        assert_eq!(ids, [7, 8], "only the idle ones");
        // Not before 2 minutes connected, and a minute apart.
        assert!(dropped[0].0 - start >= DROP_MIN_AGE);
        assert!(dropped[1].0 - dropped[0].0 >= DROP_EVERY);
    }

    #[test]
    fn of_idle_peers_the_lowest_priority_goes_first() {
        let mut s = Swarm::new(8);
        for (i, p) in s.peers.iter_mut().enumerate() {
            p.priority = Some(100 - i as u32);
        }
        // Both idle the same time: never unchoked, as they want nothing.
        s.peers[6].interested = false;
        s.peers[7].interested = false;
        let trade = [5, 5, 5, 5, 5, 5, 0, 0];
        s.decide(true, false, true);
        let mut dropped = vec![];
        for _ in 0..30 {
            s.pass(&trade, &trade);
            if let Some(a) = s.decide(true, false, true).drop {
                dropped.push(id(a));
                s.peers.retain(|p| p.addr != a);
            }
        }
        assert_eq!(dropped, [8, 7]);
    }

    /// 10 s pass; each unchoked peer takes `each` bytes a second from us, all of them
    /// together at most `cap`.
    fn pass_upload(s: &mut Swarm, each: u64, cap: u64) {
        let n = s.peers.iter().filter(|p| p.unchoked).count().max(1) as u64;
        let rate = each.min(cap / n);
        s.now += Duration::from_secs(10);
        for p in s.peers.iter_mut().filter(|p| p.unchoked) {
            p.uploaded += 10 * rate;
        }
    }

    #[test]
    fn slots_grow_while_slow_peers_take_their_share() {
        // 40 peers each able to take 16 KiB/s, no cap: the rate-based rule passes peers
        // while 16 KiB/s clears 1, 3, ..., 15 KiB/s, so 8 pass and 9 slots open.
        let mut s = Swarm::new(40);
        s.round(true, true);
        for _ in 0..10 {
            pass_upload(&mut s, 16 << 10, u64::MAX);
            s.round(true, true);
        }
        assert_eq!(s.choker.slots, 9);
        let unchoked = s.peers.iter().filter(|p| p.unchoked).count();
        assert_eq!(unchoked, 9 + 1);
    }

    #[test]
    fn a_speed_cap_keeps_the_slots_down() {
        // The same peers, but only 40 KiB/s to share: more slots would give each less.
        let mut s = Swarm::new(40);
        s.round(true, true);
        for _ in 0..10 {
            pass_upload(&mut s, 16 << 10, 40 << 10);
            s.round(true, true);
        }
        assert!(s.choker.slots <= 5, "{} slots", s.choker.slots);
    }

    #[test]
    fn one_optimistic_slot_per_five_regular_ones() {
        let mut s = Swarm::new(60);
        s.round(true, true);
        for _ in 0..12 {
            pass_upload(&mut s, 200 << 10, u64::MAX);
            s.round(true, true);
        }
        let slots = s.choker.slots;
        assert!(slots >= 30, "{slots} slots");
        assert_eq!(s.choker.optimistic.len(), slots / 5);
        let unchoked = s.peers.iter().filter(|p| p.unchoked).count();
        assert_eq!(unchoked, slots + slots / 5);
    }

    #[test]
    fn nobody_is_dropped_without_a_crowd() {
        let mut s = Swarm::new(8);
        s.decide(true, false, false);
        for _ in 0..30 {
            s.pass(&[], &[]);
            assert_eq!(s.decide(true, false, false).drop, None);
        }
    }
}
