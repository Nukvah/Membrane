//! Super-seeding (BEP 16): while we may be the only one with some pieces, we hide what we
//! have and offer each peer one piece at a time, the rarest, so the first copy goes out with
//! each piece sent once instead of the same popular pieces to everyone.
//!
//! - On while the torrent has every piece from the start (a torrent we just made, or one we
//!   seed after a restart): new connections hear "have none" (or no bitfield), not "have all".
//! - Each peer is told about one piece (a HAVE): the one the fewest connected peers have,
//!   preferring pieces offered to nobody else. When the peer has it, it is offered the next:
//!   when we have sent it every block of the piece, or its HAVE comes (a trade). Not only the
//!   HAVE: a client tells no peer about a piece that peer already has, and we said we have
//!   it (Membrane itself never sent it, and the download stopped after one piece). Each piece a peer finishes in under
//!   [`FAST`] lets it have one more offered at once (so the window doubles per round, up to
//!   [`MAX_WINDOW`]); one slower than [`SLOW`] halves it. One at a time left a fast peer idle between pieces: a
//!   local qBittorrent took 60 s for what it gets in 2 s from a plain seed.
//! - A peer alone with us is offered pieces in order: rarity means nothing yet, and a
//!   download that streams a video wants them so (it got them scattered otherwise).
//! - A peer that wants none of its offers for [`PATIENCE`] is told about every piece: it
//!   downloads only some of the files, and could wait for the one it wants for good.
//! - Off for good once every piece is at some connected peer: the first copy is out, and
//!   hiding pieces would only slow everyone down. Each peer is then told, with HAVEs, about
//!   the pieces it still lacks, and later connections hear "have all" again. In a swarm with
//!   other seeds that happens as soon as their bitfields come in.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use crate::pieces::ones;

/// A peer that has a piece this soon after it was offered gets more at once...
const FAST: Duration = Duration::from_secs(1);
/// ...and one this slow, fewer.
const SLOW: Duration = Duration::from_secs(4);
/// A peer not interested in us this long after an offer wants none of what it was offered.
const PATIENCE: Duration = Duration::from_secs(5);
/// Pieces offered to one peer at once, at most.
const MAX_WINDOW: usize = 64;

/// A piece offered to a peer that doesn't have it yet.
#[derive(Debug)]
struct Offer {
    piece: u32,
    at: Instant,
    /// The blocks of it we sent.
    sent: HashSet<u32>,
}

/// One peer, as super-seeding sees it.
#[derive(Debug)]
struct Peer {
    offers: Vec<Offer>,
    /// How many pieces it may have offered at once.
    window: usize,
    /// Every piece we told it about.
    told: HashSet<u32>,
    /// Pieces we sent it in full that it hasn't announced (counted in `seen`).
    given: HashSet<u32>,
    /// It was told about every piece: it is offered nothing more.
    told_all: bool,
}

impl Default for Peer {
    fn default() -> Self {
        Self {
            offers: Vec::new(),
            window: 1,
            told: HashSet::new(),
            given: HashSet::new(),
            told_all: false,
        }
    }
}

/// The super-seeding state of one torrent.
#[derive(Debug)]
pub(super) struct SuperSeed {
    /// How many connected peers have each piece.
    seen: Vec<u32>,
    /// Pieces at no connected peer.
    missing: usize,
    /// How many peers each piece is offered to now.
    offered_count: Vec<u32>,
    /// Pieces at no connected peer and offered to none, 64 to a word: what a peer is offered
    /// first, found without looking at every piece.
    fresh: Vec<u64>,
    peers: HashMap<SocketAddr, Peer>,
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
            offered_count: vec![0; pieces],
            fresh: (0..pieces.div_ceil(64))
                .map(|at| match pieces - at * 64 {
                    0..64 => !(u64::MAX >> (pieces - at * 64)),
                    _ => u64::MAX,
                })
                .collect(),
            peers: HashMap::new(),
        }
    }

    /// Whether we told this peer about a piece (to leave it out when super-seeding ends).
    pub(super) fn told(&self, addr: &SocketAddr, piece: u32) -> bool {
        self.peers
            .get(addr)
            .is_some_and(|p| p.told_all || p.told.contains(&piece))
    }

    /// Keeps `fresh` right after a change to `piece`'s counts.
    fn mark(&mut self, piece: u32) {
        let i = piece as usize;
        let fresh = self.seen.get(i) == Some(&0) && self.offered_count.get(i) == Some(&0);
        if let Some(word) = self.fresh.get_mut(i / 64) {
            let bit = 1 << (63 - i % 64);
            *word = if fresh { *word | bit } else { *word & !bit };
        }
    }

    fn add(&mut self, piece: u32) {
        if let Some(n) = self.seen.get_mut(piece as usize) {
            if *n == 0 {
                self.missing -= 1;
            }
            *n += 1;
        }
        self.mark(piece);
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
        self.mark(piece);
    }

    fn unoffer(&mut self, piece: u32) {
        if let Some(n) = self.offered_count.get_mut(piece as usize) {
            *n = n.saturating_sub(1);
        }
        self.mark(piece);
    }

    /// The peer has an offered piece: the offer is done, and how soon sets its window.
    fn finish(&mut self, addr: &SocketAddr, piece: u32, now: Instant) {
        let Some(peer) = self.peers.get_mut(addr) else {
            return;
        };
        let Some(i) = peer.offers.iter().position(|o| o.piece == piece) else {
            return;
        };
        let offer = peer.offers.swap_remove(i);
        let took = now.saturating_duration_since(offer.at);
        if took < FAST {
            peer.window = (peer.window + 1).min(MAX_WINDOW);
        } else if took > SLOW {
            peer.window = (peer.window / 2).max(1);
        }
        self.unoffer(piece);
    }

    /// Offers a peer that has `has` pieces until its window is full: rarest first, then
    /// offered to the fewest, then spread by the peer's address so two peers don't start on
    /// the same one. Never a piece it was told about already.
    fn fill(&mut self, addr: SocketAddr, now: Instant, has: impl Fn(u32) -> bool) -> Step {
        if self.missing == 0 {
            return Step::Done;
        }
        // Offers the peer got meanwhile (from a trade, or in a bitfield) are done.
        let got: Vec<u32> = self.peers.get(&addr).map_or(Vec::new(), |p| {
            p.offers
                .iter()
                .map(|o| o.piece)
                .filter(|&q| has(q))
                .collect()
        });
        for q in got {
            self.finish(&addr, q, now);
        }
        if self.peers.get(&addr).is_some_and(|p| p.told_all) {
            return Step::Nothing;
        }
        let n = self.seen.len();
        // A peer alone with us gets pieces in order (rarity means nothing yet, and one
        // streaming a video wants them so); the others start at a place of their own.
        let solo = !self.peers.keys().any(|a| *a != addr);
        let start = if solo { 0 } else { spread(&addr, n) };
        self.peers.entry(addr).or_default();
        let mut picked = Vec::new();
        while let Some(peer) = self.peers.get_mut(&addr)
            && peer.offers.len() < peer.window
        {
            // Past its first offer, pieces offered to nobody else first: a wide window must
            // not hand out the same piece twice while pieces nobody has are left. When only
            // pieces offered elsewhere remain, offer those too, while it still downloads: a
            // client that runs out of pieces to want hangs up (qBittorrent did, with one
            // piece to go that sat offered to a peer that wasn't downloading).
            let extra = !peer.offers.is_empty();
            let open = |q: u32| !has(q) && !peer.given.contains(&q) && !peer.told.contains(&q);
            // Pieces nobody has or is offered are the best there are: the first from `start`.
            let fresh = |from: usize, to: usize| {
                ones(n, |at| self.fresh[at], from / 64)
                    .skip_while(move |q| *q < from)
                    .take_while(move |q| *q < to)
                    .map(|q| q as u32)
                    .find(|&q| open(q))
            };
            let pick = fresh(start, n).or_else(|| fresh(0, start)).or_else(|| {
                let least = |alone: bool| {
                    let mut best: Option<((u32, u32), u32)> = None;
                    for q in (start..n).chain(0..start) {
                        let key = (self.seen[q], self.offered_count[q]);
                        // `open` looks things up: only for a piece that would be picked.
                        if (!alone || key.1 == 0)
                            && best.is_none_or(|(k, _)| key < k)
                            && open(q as u32)
                        {
                            best = Some((key, q as u32));
                        }
                    }
                    best.map(|(_, q)| q)
                };
                least(extra).or_else(|| least(false))
            });
            let Some(piece) = pick else { break };
            peer.offers.push(Offer {
                piece,
                at: now,
                sent: HashSet::new(),
            });
            peer.told.insert(piece);
            self.offered_count[piece as usize] += 1;
            self.mark(piece);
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
        let given = self
            .peers
            .get_mut(&addr)
            .map(|p| std::mem::take(&mut p.given));
        for &p in new {
            // A piece we gave it in full is counted already.
            if !given.as_ref().is_some_and(|g| g.contains(&p)) {
                self.add(p);
            }
        }
        if let (Some(mut given), Some(peer)) = (given, self.peers.get_mut(&addr)) {
            given.retain(|&p| !has(p));
            peer.given = given;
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
        let given = self
            .peers
            .get_mut(&addr)
            .is_some_and(|p| p.given.remove(&piece));
        if !had && !given {
            self.add(piece);
        }
        self.finish(&addr, piece, now);
        self.fill(addr, now, has)
    }

    /// We sent a peer block `block` of `piece` (`blocks` in all). Once it has every block
    /// of an offered piece, it has the piece, whether or not it tells us.
    pub(super) fn on_sent(
        &mut self,
        addr: SocketAddr,
        piece: u32,
        block: u32,
        blocks: u32,
        now: Instant,
        has: impl Fn(u32) -> bool,
    ) -> Step {
        let Some(peer) = self.peers.get_mut(&addr) else {
            return Step::Nothing;
        };
        let Some(offer) = peer.offers.iter_mut().find(|o| o.piece == piece) else {
            return Step::Nothing;
        };
        offer.sent.insert(block);
        if (offer.sent.len() as u32) < blocks {
            return Step::Nothing;
        }
        if !has(piece) && peer.given.insert(piece) {
            self.add(piece);
        }
        self.finish(&addr, piece, now);
        self.fill(addr, now, has)
    }

    /// A peer we offered pieces to lost interest in us: it wants none of what it knows we
    /// have, so it has every piece we offered, or wants none of them. Its offers are done,
    /// and it is offered more. It may have fetched part of a piece from another peer: we
    /// then sent it only some blocks, and a client tells no peer about a piece that peer
    /// said it has (Membrane doesn't), so neither the last block nor a HAVE would come and
    /// the peer would wait on us for good.
    pub(super) fn on_not_interested(
        &mut self,
        addr: SocketAddr,
        now: Instant,
        has: impl Fn(u32) -> bool,
    ) -> Step {
        let Some(peer) = self.peers.get_mut(&addr) else {
            return Step::Nothing;
        };
        if peer.offers.is_empty() {
            return Step::Nothing;
        }
        let offered: Vec<u32> = peer.offers.iter().map(|o| o.piece).collect();
        for piece in offered {
            if !has(piece)
                && self
                    .peers
                    .get_mut(&addr)
                    .is_some_and(|p| p.given.insert(piece))
            {
                self.add(piece);
            }
            self.finish(&addr, piece, now);
        }
        self.fill(addr, now, has)
    }

    /// Whether a peer not interested in us was offered pieces a while ago and wants none.
    pub(super) fn wants_no_offer(&self, addr: &SocketAddr, now: Instant) -> bool {
        self.peers.get(addr).is_some_and(|p| {
            (p.offers.iter()).any(|o| now.saturating_duration_since(o.at) >= PATIENCE)
        })
    }

    /// Tells a peer about every piece it lacks and wasn't told about; its offers end.
    pub(super) fn tell_all(&mut self, addr: SocketAddr, has: impl Fn(u32) -> bool) -> Step {
        let Some(peer) = self.peers.get_mut(&addr) else {
            return Step::Nothing;
        };
        peer.told_all = true;
        let offers = std::mem::take(&mut peer.offers);
        let told = std::mem::take(&mut peer.told);
        for o in offers {
            self.unoffer(o.piece);
        }
        let rest = (0..self.seen.len() as u32)
            .filter(|q| !told.contains(q) && !has(*q))
            .collect();
        Step::Offer(addr, rest)
    }

    /// A peer left, with these pieces.
    pub(super) fn on_gone(&mut self, addr: SocketAddr, had: impl Iterator<Item = u32>) {
        for p in had {
            self.remove(p);
        }
        if let Some(peer) = self.peers.remove(&addr) {
            for p in peer.given {
                self.remove(p);
            }
            for o in peer.offers {
                self.unoffer(o.piece);
            }
        }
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

    /// Another peer there first, with nothing, so the ones under test aren't alone.
    fn crowd(s: &mut SuperSeed, t: Instant) {
        s.on_bitfield(addr(200), std::iter::empty(), &[], t, |_| false);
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
        crowd(&mut s, t);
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
    fn a_peer_that_loses_interest_is_offered_more() {
        // Two seeds offered it the same piece and each sent part of it: neither sends the
        // last block, and the peer tells no seed about a piece it said it has.
        let t = Instant::now();
        let mut s = SuperSeed::new(8);
        let first = offered(s.on_bitfield(addr(1), std::iter::empty(), &[], t, |_| false));
        assert_eq!(first.len(), 1);
        let p = first[0];
        let later = t + Duration::from_millis(500);
        assert_eq!(s.on_sent(addr(1), p, 0, 4, later, |_| false), Step::Nothing);
        let next = offered(s.on_not_interested(addr(1), later, |_| false));
        assert!(!next.is_empty(), "nothing more offered");
        assert!(!next.contains(&p), "{next:?}");
        // Not interested before it was offered anything: nothing to do.
        let mut s = SuperSeed::new(8);
        assert_eq!(s.on_not_interested(addr(2), t, |_| false), Step::Nothing);
    }

    #[test]
    fn a_peer_that_wants_no_offer_is_told_everything() {
        let t = Instant::now();
        let mut s = SuperSeed::new(8);
        crowd(&mut s, t);
        let first = offered(s.on_bitfield(addr(1), std::iter::empty(), &[3], t, |p| p == 3));
        assert!(!s.wants_no_offer(&addr(1), t + Duration::from_secs(1)));
        let later = t + PATIENCE;
        assert!(s.wants_no_offer(&addr(1), later));
        let mut all = offered(s.tell_all(addr(1), |p| p == 3));
        all.extend(&first);
        all.sort_unstable();
        assert_eq!(all, [0, 1, 2, 4, 5, 6, 7]);
        // Once is enough, and it is offered nothing on top.
        assert!(!s.wants_no_offer(&addr(1), later + PATIENCE));
        assert_eq!(
            s.on_have(addr(1), 5, false, later, |p| p == 3 || p == 5),
            Step::Nothing
        );
        assert!((0..8).all(|p| s.told(&addr(1), p)));
        // What it was offered goes to others again.
        let b = offered(s.on_bitfield(addr(2), std::iter::empty(), &[], later, |_| false));
        assert_eq!(b.len(), 1);
        s.on_gone(addr(1), [3, 5].into_iter());
    }

    #[test]
    fn a_fast_peer_gets_more_at_once_and_a_slow_one_fewer() {
        let t = Instant::now();
        let mut s = SuperSeed::new(64);
        crowd(&mut s, t);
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
            assert_eq!(s.peers[&addr(1)].offers.len(), 1 << round, "round {round}");
            want = next;
        }
        // One taking 5 s halves it.
        now += Duration::from_secs(5);
        let p = want[0];
        have.insert(p);
        s.on_have(addr(1), p, false, now, |q| have.contains(&q));
        assert_eq!(s.peers[&addr(1)].window, 4);
    }

    #[test]
    fn a_piece_sent_in_full_counts_even_without_its_have() {
        let t = Instant::now();
        let mut s = SuperSeed::new(2);
        crowd(&mut s, t);
        let first = offered(s.on_bitfield(addr(1), std::iter::empty(), &[], t, |_| false))[0];
        assert_eq!(s.on_sent(addr(1), first, 0, 2, t, |_| false), Step::Nothing);
        // The last block: the next piece, never the same one again.
        let next = offered(s.on_sent(addr(1), first, 1, 2, t, |_| false));
        assert_eq!(next, vec![1 - first]);
        // Once the other one is sent too, every piece is out.
        s.on_sent(addr(1), 1 - first, 0, 2, t, |_| false);
        assert_eq!(
            s.on_sent(addr(1), 1 - first, 1, 2, t, |_| false),
            Step::Done
        );
    }

    #[test]
    fn a_fast_peer_hears_of_a_piece_an_idle_peer_holds_before_it_runs_out() {
        let t = Instant::now();
        let mut s = SuperSeed::new(6);
        crowd(&mut s, t);
        // An idle peer holds one offer and never downloads it.
        let idle = offered(s.on_bitfield(addr(2), std::iter::empty(), &[], t, |_| false))[0];
        let mut has: HashSet<u32> = HashSet::new();
        let mut open = offered(s.on_bitfield(addr(1), std::iter::empty(), &[], t, |_| false));
        let mut now = t;
        // The fast peer finishes each piece quickly; it must be told of the idle peer's
        // piece while it still has another offer open, or it may hang up with nothing to want.
        while !open.is_empty() {
            // Down to its last open offer, with only the idle peer's piece left beyond it.
            assert!(
                open.contains(&idle) || open.len() > 1 || has.len() + open.len() < 5,
                "about to run out of pieces to want without hearing of {idle}: has {has:?}, open {open:?}"
            );
            if open.contains(&idle) {
                return;
            }
            now += Duration::from_millis(100);
            let p = open.remove(0);
            has.insert(p);
            let h = has.clone();
            if let Step::Offer(_, more) = s.on_have(addr(1), p, false, now, |q| h.contains(&q)) {
                open.extend(more);
            }
        }
        panic!("{idle} never offered to the fast peer");
    }

    #[test]
    fn a_peer_alone_gets_pieces_in_order() {
        let t = Instant::now();
        let mut s = SuperSeed::new(5);
        let first = offered(s.on_bitfield(addr(1), std::iter::empty(), &[], t, |_| false));
        assert_eq!(first, vec![0]);
        let next = offered(s.on_sent(addr(1), 0, 0, 1, t, |_| false));
        assert_eq!(next, vec![1, 2], "in order, and two after a fast piece");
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
        crowd(&mut s, t);
        s.on_bitfield(addr(1), std::iter::empty(), &[0], t, |p| p == 0);
        s.on_gone(addr(1), [0].into_iter());
        let first = offered(s.on_bitfield(addr(2), std::iter::empty(), &[], t, |_| false));
        // Both pieces are missing again, so either may go first; only it is told.
        assert_eq!(first.len(), 1);
        assert!(s.told(&addr(2), first[0]) && !s.told(&addr(2), 1 - first[0]));
        assert_eq!(s.missing, 2);
    }

    /// What `fill` offers next, by a look at every piece.
    fn best(s: &SuperSeed, a: SocketAddr, extra: bool, has: &HashSet<u32>) -> Option<u32> {
        let n = s.seen.len();
        let start = match s.peers.keys().any(|p| *p != a) {
            true => spread(&a, n),
            false => 0,
        };
        let peer = &s.peers[&a];
        let candidates = || {
            (0..n)
                .map(|i| ((start + i) % n) as u32)
                .filter(|q| !has.contains(q) && !peer.given.contains(q) && !peer.told.contains(q))
        };
        let key = |q: &u32| (s.seen[*q as usize], s.offered_count[*q as usize]);
        candidates()
            .filter(|&q| !extra || s.offered_count[q as usize] == 0)
            .min_by_key(key)
            .or_else(|| candidates().min_by_key(key))
    }

    #[test]
    fn the_rarest_piece_is_offered_however_the_swarm_got_there() {
        let t = Instant::now();
        let mut seed = 11u64;
        let mut roll = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for pieces in [1, 5, 63, 64, 65, 130, 200] {
            let mut s = SuperSeed::new(pieces);
            let mut has: HashMap<u8, HashSet<u32>> = HashMap::new();
            for _ in 0..400 {
                let who = roll(5) as u8;
                let piece = roll(pieces as u64) as u32;
                let known = has.contains_key(&who);
                let mine = has.entry(who).or_default();
                let step = match roll(12) {
                    _ if !known => s.on_bitfield(addr(who), std::iter::empty(), &[], t, |_| false),
                    0 => {
                        s.on_gone(addr(who), has.remove(&who).into_iter().flatten());
                        continue;
                    }
                    1..6 => {
                        let had = !mine.insert(piece);
                        s.on_have(addr(who), piece, had, t, |q| mine.contains(&q))
                    }
                    6..11 => {
                        let Some(o) = s.peers[&addr(who)].offers.first().map(|o| o.piece) else {
                            continue;
                        };
                        s.on_sent(addr(who), o, 0, 1, t, |q| mine.contains(&q))
                    }
                    _ => s.on_not_interested(addr(who), t, |q| mine.contains(&q)),
                };
                for p in 0..pieces {
                    let fresh = s.seen[p] == 0 && s.offered_count[p] == 0;
                    assert_eq!(
                        s.fresh[p / 64] >> (63 - p % 64) & 1 == 1,
                        fresh,
                        "piece {p}"
                    );
                }
                match step {
                    Step::Done => break,
                    // Taken back, the last offer is what a look at every piece gives.
                    Step::Offer(a, offers) => {
                        let last = offers[offers.len() - 1];
                        let peer = s.peers.get_mut(&a).unwrap();
                        let i = peer.offers.iter().position(|o| o.piece == last).unwrap();
                        let offer = peer.offers.remove(i);
                        peer.told.remove(&last);
                        let extra = !peer.offers.is_empty();
                        s.unoffer(last);
                        assert_eq!(
                            best(&s, a, extra, &has[&who]),
                            Some(last),
                            "{pieces} pieces"
                        );
                        let peer = s.peers.get_mut(&a).unwrap();
                        peer.offers.push(offer);
                        peer.told.insert(last);
                        s.offered_count[last as usize] += 1;
                        s.mark(last);
                    }
                    Step::Nothing => {}
                }
            }
        }
    }
}
