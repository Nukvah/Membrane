//! Super-seeding (BEP 16): while we may be the only one with some pieces, we hide what we
//! have and offer each peer one piece at a time, the rarest, so the first copy goes out with
//! each piece sent once instead of the same popular pieces to everyone.
//!
//! - On while the torrent has every piece from the start (a torrent we just made, or one we
//!   seed after a restart): new connections hear "have none" (or no bitfield), not "have all".
//! - Each peer is told about one piece (a HAVE): the one the fewest connected peers have,
//!   preferring pieces offered to nobody else. When the peer has it (its HAVE comes back,
//!   from us or from a trade), it is offered the next. Each piece a peer finishes in under
//!   [`FAST`] lets it have one more offered at once (so the window doubles per round, up to
//!   [`MAX_WINDOW`]); one slower than [`SLOW`] halves it. One at a time left a fast peer idle between pieces: a
//!   local qBittorrent took 60 s for what it gets in 2 s from a plain seed.
//! - Off for good once every piece is at some connected peer: the first copy is out, and
//!   hiding pieces would only slow everyone down. Each peer is then told, with HAVEs, about
//!   the pieces it still lacks, and later connections hear "have all" again. In a swarm with
//!   other seeds that happens as soon as their bitfields come in.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// A peer that has a piece this soon after it was offered gets more at once...
const FAST: Duration = Duration::from_secs(1);
/// ...and one this slow, fewer.
const SLOW: Duration = Duration::from_secs(4);
/// Pieces offered to one peer at once, at most.
const MAX_WINDOW: usize = 64;

/// The super-seeding state of one torrent.
#[derive(Debug)]
pub(super) struct SuperSeed {
    /// How many connected peers have each piece.
    seen: Vec<u32>,
    /// Pieces at no connected peer.
    missing: usize,
    /// Per peer: the pieces offered that it doesn't have yet, and when.
    offered: HashMap<SocketAddr, Vec<(u32, Instant)>>,
    /// Per peer: how many pieces it may have offered at once.
    window: HashMap<SocketAddr, usize>,
    /// How many peers each piece is offered to now.
    offered_count: Vec<u32>,
    /// Every piece we told each peer about.
    told: HashMap<SocketAddr, Vec<u32>>,
}

/// What the download loop does after an event.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    Nothing,
    /// Tell this peer we have these pieces.
    Offer(SocketAddr, Vec<u32>),
    /// Every piece is out: super-seeding is over. Each peer gets HAVEs for the pieces we
    /// haven't told it about and it lacks.
    Done,
}

impl SuperSeed {
    pub(super) fn new(pieces: usize) -> Self {
        Self {
            seen: vec![0; pieces],
            missing: pieces,
            offered: HashMap::new(),
            window: HashMap::new(),
            offered_count: vec![0; pieces],
            told: HashMap::new(),
        }
    }

    /// Every piece we told this peer about (to leave them out when super-seeding ends).
    pub(super) fn told(&self, addr: &SocketAddr) -> &[u32] {
        self.told.get(addr).map_or(&[], Vec::as_slice)
    }

    fn add(&mut self, piece: u32) {
        if let Some(n) = self.seen.get_mut(piece as usize) {
            if *n == 0 {
                self.missing -= 1;
            }
            *n += 1;
        }
    }

    fn remove(&mut self, piece: u32) {
        if let Some(n) = self.seen.get_mut(piece as usize)
            && *n > 0
        {
            *n -= 1;
            if *n == 0 {
                self.missing += 1;
            }
        }
    }

    /// Takes back an offer of `piece` to a peer; when it was made, if it was.
    fn unoffer(&mut self, addr: &SocketAddr, piece: u32) -> Option<Instant> {
        let list = self.offered.get_mut(addr)?;
        let i = list.iter().position(|(p, _)| *p == piece)?;
        let (_, at) = list.swap_remove(i);
        if let Some(n) = self.offered_count.get_mut(piece as usize) {
            *n = n.saturating_sub(1);
        }
        Some(at)
    }

    /// Offers a peer that has `has` pieces until its window is full: rarest first, then
    /// offered to the fewest, then spread by the peer's address so two peers don't start on
    /// the same one.
    fn fill(&mut self, addr: SocketAddr, now: Instant, has: impl Fn(u32) -> bool) -> Step {
        if self.missing == 0 {
            return Step::Done;
        }
        // Offers the peer got meanwhile (from a trade, or in a bitfield) are done.
        let got: Vec<u32> = self
            .offered
            .get(&addr)
            .map(|l| l.iter().map(|(p, _)| *p).filter(|p| has(*p)).collect())
            .unwrap_or_default();
        for p in got {
            self.unoffer(&addr, p);
        }
        let window = *self.window.entry(addr).or_insert(1);
        let n = self.seen.len();
        let start = spread(&addr, n);
        let mut picked = Vec::new();
        while self.offered.get(&addr).map_or(0, Vec::len) < window {
            let mine = self.offered.get(&addr);
            let pick = (0..n)
                .map(|i| ((start + i) % n) as u32)
                .filter(|&p| !has(p) && !mine.is_some_and(|l| l.iter().any(|(q, _)| *q == p)))
                .min_by_key(|&p| (self.seen[p as usize], self.offered_count[p as usize]));
            let Some(piece) = pick else { break };
            self.offered.entry(addr).or_default().push((piece, now));
            self.offered_count[piece as usize] += 1;
            self.told.entry(addr).or_default().push(piece);
            picked.push(piece);
        }
        if picked.is_empty() {
            Step::Nothing
        } else {
            Step::Offer(addr, picked)
        }
    }

    /// A peer's pieces became known (`old`: what we knew of it before, if anything).
    pub(super) fn on_bitfield(
        &mut self,
        addr: SocketAddr,
        old: impl Iterator<Item = u32>,
        new: &[u32],
        now: Instant,
        has: impl Fn(u32) -> bool,
    ) -> Step {
        for p in old {
            self.remove(p);
        }
        for &p in new {
            self.add(p);
        }
        self.fill(addr, now, has)
    }

    /// A peer got a piece (its HAVE). `had`: we knew it had it already.
    pub(super) fn on_have(
        &mut self,
        addr: SocketAddr,
        piece: u32,
        had: bool,
        now: Instant,
        has: impl Fn(u32) -> bool,
    ) -> Step {
        if !had {
            self.add(piece);
        }
        if let Some(at) = self.unoffer(&addr, piece) {
            let took = now.saturating_duration_since(at);
            let w = self.window.entry(addr).or_insert(1);
            if took < FAST {
                *w = (*w + 1).min(MAX_WINDOW);
            } else if took > SLOW {
                *w = (*w / 2).max(1);
            }
        }
        self.fill(addr, now, has)
    }

    /// A peer left, with these pieces.
    pub(super) fn on_gone(&mut self, addr: SocketAddr, had: impl Iterator<Item = u32>) {
        for p in had {
            self.remove(p);
        }
        for (p, _) in self.offered.remove(&addr).unwrap_or_default() {
            if let Some(n) = self.offered_count.get_mut(p as usize) {
                *n = n.saturating_sub(1);
            }
        }
        self.window.remove(&addr);
        self.told.remove(&addr);
    }
}

/// A place to start looking from, from the peer's address.
fn spread(addr: &SocketAddr, n: usize) -> usize {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    let h = BuildHasherDefault::<DefaultHasher>::default().hash_one(addr);
    (h % n.max(1) as u64) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn addr(i: u8) -> SocketAddr {
        SocketAddr::from(([10, 0, 0, i], 6881))
    }

    fn offered(step: Step) -> Vec<u32> {
        match step {
            Step::Offer(_, p) => p,
            s => panic!("no offer: {s:?}"),
        }
    }

    #[test]
    fn peers_with_nothing_get_different_pieces_and_the_next_when_they_have_one() {
        let t = Instant::now();
        let mut s = SuperSeed::new(8);
        let a = offered(s.on_bitfield(addr(1), std::iter::empty(), &[], t, |_| false));
        let b = offered(s.on_bitfield(addr(2), std::iter::empty(), &[], t, |_| false));
        assert_eq!((a.len(), b.len()), (1, 1));
        assert_ne!(a, b, "two peers offered the same piece");
        let (a, b) = (a[0], b[0]);
        // Peer 1 gets its piece after 2 s: one more, nobody else's.
        let later = t + Duration::from_secs(2);
        let next = offered(s.on_have(addr(1), a, false, later, |p| p == a));
        assert_eq!(next.len(), 1);
        assert!(next[0] != a && next[0] != b, "{next:?}");
        // A HAVE for some other piece (a trade) leaves its offer as it is.
        assert_eq!(
            s.on_have(addr(1), b, false, later, |p| p == a || p == b),
            Step::Nothing
        );
    }

    #[test]
    fn a_fast_peer_gets_more_at_once_and_a_slow_one_fewer() {
        let t = Instant::now();
        let mut s = SuperSeed::new(64);
        let mut have: HashSet<u32> = HashSet::new();
        let mut want = offered(s.on_bitfield(addr(1), std::iter::empty(), &[], t, |_| false));
        let mut now = t;
        // Every piece comes in 0.1 s: the window doubles each round.
        for round in 1..=3 {
            now += Duration::from_millis(100);
            let mut next = Vec::new();
            for p in want {
                have.insert(p);
                if let Step::Offer(_, more) =
                    s.on_have(addr(1), p, false, now, |q| have.contains(&q))
                {
                    next.extend(more);
                }
            }
            assert_eq!(s.offered[&addr(1)].len(), 1 << round, "round {round}");
            want = next;
        }
        // One taking 5 s halves it.
        now += Duration::from_secs(5);
        let p = want[0];
        have.insert(p);
        s.on_have(addr(1), p, false, now, |q| have.contains(&q));
        assert_eq!(s.window[&addr(1)], 4);
    }

    #[test]
    fn it_ends_when_every_piece_is_out() {
        let t = Instant::now();
        let mut s = SuperSeed::new(3);
        s.on_bitfield(addr(1), std::iter::empty(), &[0, 1], t, |p| p < 2);
        assert_eq!(s.on_have(addr(1), 2, false, t, |_| true), Step::Done);
        // A seed among the peers ends it at once.
        let mut s = SuperSeed::new(3);
        assert_eq!(
            s.on_bitfield(addr(1), std::iter::empty(), &[0, 1, 2], t, |_| true),
            Step::Done
        );
    }

    #[test]
    fn a_piece_that_left_with_its_peer_counts_as_missing_again() {
        let t = Instant::now();
        let mut s = SuperSeed::new(2);
        s.on_bitfield(addr(1), std::iter::empty(), &[0], t, |p| p == 0);
        s.on_gone(addr(1), [0].into_iter());
        let first = offered(s.on_bitfield(addr(2), std::iter::empty(), &[], t, |_| false));
        assert_eq!(s.told(&addr(2)), first.as_slice());
    }
}
