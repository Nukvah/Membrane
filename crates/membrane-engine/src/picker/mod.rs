//! Which piece a peer downloads next.
//!
//! the torrent keeps which pieces are had, queued and written; it asks the [`Picker`] which
//! queued piece a peer should take, or which piece in flight to take over from a slower
//! peer, and the picker keeps which pieces are in flight and with whom.
//!
//! Order:
//! 1. In order mode: the earliest piece in flight, taken over from a peer 3x slower than
//!    the asking one that has had it at least 2 s (a video player waits on it).
//! 2. A piece whose holder looks stuck: held 10x longer than the asking peer takes per
//!    piece, and twice as long as the holder itself should take.
//! 3. Queued pieces: the files to fetch first, one after the other, then the rest. Within
//!    each, rarest first, among pieces fewer than [`PLENTY`] peers have; the rest, and
//!    ties, in file order. In order mode each file strictly from its start.
//! 4. Endgame, nothing queued: help with a piece in flight that the peer has, held by a
//!    peer no faster, among those with the fewest helpers the one its holder would finish
//!    last. The holder keeps the
//!    piece; the torrent moves single blocks to a helper that would get them sooner.
//!
//! "Takes per piece" is a piece's length over the peer's current speed, as the torrent measures it;
//! the picker remembers each peer's from its last pick, to judge holders.

pub mod seam;
pub use seam::*;

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};

use bitvec::{order::Msb0, slice::BitSlice};

/// In order mode, the earliest piece in flight is taken over from a peer that has had it at
/// least this long (and 3x the asking peer's time per piece).
const IN_ORDER_TAKE_OVER_MIN: Duration = Duration::from_secs(2);

/// While pieces are still queued, one is taken over as stuck only once held this long: past
/// the wait behind a full request queue (2 s of the peer's speed) and a round trip.
const STUCK_MIN: Duration = Duration::from_secs(3);

/// A piece this many of our peers have is plentiful: rarer pieces go first, plentiful ones
/// in file order. Rarest first is there so a piece few peers have is fetched while they are
/// still around; between 150 and 151 copies there is nothing to save, and file order lets
/// files finish one after the other (Membrane shows them as they finish).
pub const PLENTY: u16 = 8;

/// How many live peers have each piece.
#[derive(Debug)]
pub struct Availability(Box<[AtomicU16]>);

impl Availability {
    pub fn new(pieces: u32) -> Self {
        Self((0..pieces).map(|_| AtomicU16::new(0)).collect())
    }

    pub fn get(&self, piece: usize) -> u16 {
        self.0.get(piece).map_or(0, |c| c.load(Ordering::Relaxed))
    }

    fn change(&self, piece: usize, up: bool) {
        if let Some(c) = self.0.get(piece) {
            // Saturating both ways: a count never wraps, whatever a peer sends.
            let _ = c.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                Some(if up {
                    n.saturating_add(1)
                } else {
                    n.saturating_sub(1)
                })
            });
        }
    }
}

impl PieceAvailability for Availability {
    fn add(&self, pieces: &BitSlice<u8, Msb0>) {
        pieces.iter_ones().for_each(|p| self.change(p, true));
    }

    fn remove(&self, pieces: &BitSlice<u8, Msb0>) {
        pieces.iter_ones().for_each(|p| self.change(p, false));
    }

    fn add_one(&self, piece: u32) {
        self.change(piece as usize, true);
    }

    fn remove_one(&self, piece: u32) {
        self.change(piece as usize, false);
    }
}

#[derive(Debug)]
pub struct Picker {
    inflight: HashMap<u32, Inflight>,
    available: Arc<Availability>,
    /// Each peer's time per piece, as of its last pick.
    piece_times: HashMap<SocketAddr, Duration>,
    /// Peers fetching a piece's blocks from its far end too (endgame).
    helpers: HashMap<u32, Vec<SocketAddr>>,
    /// Pieces that failed their check with blocks from several peers: no more helpers.
    single: HashSet<u32>,
}

impl Picker {
    pub fn new(pieces: u32) -> Self {
        Self {
            inflight: HashMap::new(),
            available: Arc::new(Availability::new(pieces)),
            piece_times: HashMap::new(),
            helpers: HashMap::new(),
            single: HashSet::new(),
        }
    }

    /// Nothing queued for the asking peer: help with the piece in flight that it has and
    /// whose holder would finish last, among those with the fewest helpers.
    fn help(&mut self, req: &PickRequest<'_>) -> Option<Pick> {
        // Only holders no faster than the asking peer (or of unknown speed): a faster
        // one gets its blocks sooner anyway.
        let slower = |i: &Inflight| match (req.peer_avg_time, self.piece_times.get(&i.peer)) {
            (Some(mine), Some(theirs)) => *theirs >= mine,
            _ => true,
        };
        let piece = self
            .inflight
            .iter()
            .filter(|(p, i)| {
                i.peer != req.peer && !self.single.contains(p) && (req.peer_has)(**p) && slower(i)
            })
            .map(|(p, i)| {
                let held = i.started.elapsed();
                let left = self
                    .piece_times
                    .get(&i.peer)
                    .map_or(held, |t| t.saturating_sub(held));
                let helpers = self
                    .helpers
                    .get(p)
                    .map_or(0, |h| h.iter().filter(|x| **x != req.peer).count());
                (*p, (std::cmp::Reverse(helpers), left, held))
            })
            .max_by_key(|(_, k)| *k)?
            .0;
        let h = self.helpers.entry(piece).or_default();
        if !h.contains(&req.peer) {
            h.push(req.peer);
        }
        Some(Pick::Help(piece))
    }

    fn reserve(&mut self, piece: u32, peer: SocketAddr) -> Pick {
        self.inflight.insert(
            piece,
            Inflight {
                peer,
                started: Instant::now(),
            },
        );
        Pick::Reserved(piece)
    }

    fn take_over(&mut self, piece: u32, peer: SocketAddr) -> Option<Pick> {
        let info = self.inflight.get_mut(&piece)?;
        let from_peer = info.peer;
        if let Some(h) = self.helpers.get_mut(&piece) {
            h.retain(|p| *p != peer);
        }
        *info = Inflight {
            peer,
            started: Instant::now(),
        };
        Some(Pick::Stolen { piece, from_peer })
    }

    /// A piece whose holder looks stuck, that the asking peer has: held for 10x the asking
    /// peer's time per piece and at least [`STUCK_MIN`], by a peer at least twice as slow (or
    /// of unknown speed), and for twice the holder's own time per piece.
    /// Of those, the one its holder would finish last.
    fn steal_stuck(&mut self, req: &PickRequest<'_>) -> Option<Pick> {
        let mine = req.peer_avg_time?;
        // A piece's time leaves out the wait behind the holder's queue of requests, which
        // a small piece's time doesn't outweigh: not stuck before that wait is over.
        let least = mine.mul_f64(10.0).max(STUCK_MIN);
        let (piece, _) = self
            .inflight
            .iter()
            .filter(|(p, i)| i.peer != req.peer && (req.peer_has)(**p))
            .filter_map(|(p, i)| {
                let held = i.started.elapsed();
                let theirs = self.piece_times.get(&i.peer).copied();
                let slower = theirs.is_none_or(|t| t >= mine * 2);
                let late = theirs.is_none_or(|t| held >= t * 2);
                // Time the holder still needs; unknown speed: as long as it has held it.
                let left = theirs.map_or(held, |t| t.saturating_sub(held));
                (held >= least && slower && late).then_some((*p, (left, held)))
            })
            .max_by_key(|(_, k)| *k)?;
        if !(req.can_steal)(piece) {
            return None;
        }
        self.take_over(piece, req.peer)
    }

    fn steal_earliest(&mut self, req: &PickRequest<'_>) -> Option<Pick> {
        let least = req.peer_avg_time?.mul_f64(3.0).max(IN_ORDER_TAKE_OVER_MIN);
        let (&piece, info) = self.inflight.iter().min_by_key(|(p, _)| **p)?;
        if info.peer == req.peer
            || info.started.elapsed() < least
            || !(req.peer_has)(piece)
            || !(req.can_steal)(piece)
        {
            return None;
        }
        self.take_over(piece, req.peer)
    }

    /// The queued piece the peer should take: by file group, then rarest, then file order.
    /// While a file on Max is unfinished, only Max files' pieces are taken.
    fn best_queued(&self, req: &PickRequest<'_>) -> Option<u32> {
        let queued = |p: usize| req.queued.get(p).is_some_and(|b| *b);
        // (group, rarity) of the best so far; the first found wins a tie (file order).
        let mut best: Option<((usize, u16), u32)> = None;
        let mut max_unfinished = false;
        for (pos, &id) in req.file_priorities.iter().enumerate() {
            if pos >= req.max_files && max_unfinished {
                break;
            }
            let Some(f) = req.file_infos.get(id) else {
                continue;
            };
            if req.file_have_bytes.get(id) == Some(&f.len) {
                continue;
            }
            if pos < req.max_files {
                max_unfinished = true;
            }
            // Each file to fetch first is a group of its own; the rest are one.
            let group = pos.min(req.first_files);
            if best.is_some_and(|((g, _), _)| g < group) {
                break;
            }
            for p in f.piece_range_usize() {
                if !queued(p) {
                    continue;
                }
                let Ok(piece) = u32::try_from(p) else { break };
                if !(req.peer_has)(piece) {
                    continue;
                }
                if req.sequential {
                    return Some(piece);
                }
                // The asking peer has it, so at least 1; it may not be counted yet.
                let key = (group, self.available.get(p).clamp(1, PLENTY));
                if best.is_none_or(|(k, _)| key < k) {
                    best = Some((key, piece));
                    if key.1 == 1 {
                        return Some(piece);
                    }
                }
            }
        }
        best.map(|(_, p)| p)
    }
}

impl PiecePicker for Picker {
    fn availability(&self) -> Arc<dyn PieceAvailability> {
        self.available.clone()
    }

    fn pick(&mut self, req: PickRequest<'_>) -> Pick {
        if req.sequential
            && let Some(p) = self.steal_earliest(&req)
        {
            return p;
        }
        if let Some(t) = req.peer_avg_time {
            self.piece_times.insert(req.peer, t);
        }
        if let Some(p) = self.steal_stuck(&req) {
            return p;
        }
        if let Some(p) = self.best_queued(&req) {
            return self.reserve(p, req.peer);
        }
        self.help(&req).unwrap_or(Pick::None)
    }

    fn inflight(&self, piece: u32) -> Option<Inflight> {
        self.inflight.get(&piece).copied()
    }

    fn for_each_inflight(&self, f: &mut dyn FnMut(u32, &Inflight)) {
        for (p, i) in &self.inflight {
            f(*p, i);
        }
    }

    fn finish(&mut self, piece: u32) -> Option<Duration> {
        self.helpers.remove(&piece);
        Some(self.inflight.remove(&piece)?.started.elapsed())
    }

    fn fetchers(&self, piece: u32) -> Vec<SocketAddr> {
        let mut v: Vec<SocketAddr> = self
            .inflight
            .get(&piece)
            .map(|i| i.peer)
            .into_iter()
            .collect();
        v.extend(self.helpers.get(&piece).into_iter().flatten());
        v
    }

    fn stop_helping(&mut self, piece: u32, peer: SocketAddr) -> bool {
        let Some(h) = self.helpers.get_mut(&piece) else {
            return false;
        };
        let before = h.len();
        h.retain(|p| *p != peer);
        let was = h.len() != before;
        if h.is_empty() {
            self.helpers.remove(&piece);
        }
        was
    }

    fn promote_helper(&mut self, piece: u32) -> bool {
        let Some(next) = self
            .helpers
            .get_mut(&piece)
            .and_then(|h| (!h.is_empty()).then(|| h.remove(0)))
        else {
            return false;
        };
        if self.helpers.get(&piece).is_some_and(Vec::is_empty) {
            self.helpers.remove(&piece);
        }
        match self.inflight.get_mut(&piece) {
            Some(i) => {
                i.peer = next;
                true
            }
            None => false,
        }
    }

    fn single_source(&mut self, piece: u32) {
        self.helpers.remove(&piece);
        self.single.insert(piece);
    }

    fn release_peer(&mut self, peer: SocketAddr) -> Vec<u32> {
        self.piece_times.remove(&peer);
        self.helpers.retain(|_, h| {
            h.retain(|p| *p != peer);
            !h.is_empty()
        });
        let held: Vec<u32> = self
            .inflight
            .iter()
            .filter(|(_, i)| i.peer == peer)
            .map(|(p, _)| *p)
            .collect();
        // A helper carries on as the holder; the piece stays in flight.
        let mut gone = Vec::new();
        for p in held {
            if !self.promote_helper(p) {
                self.inflight.remove(&p);
                gone.push(p);
            }
        }
        gone
    }

    fn release_all(&mut self) -> Vec<u32> {
        self.helpers.clear();
        self.inflight.drain().map(|(p, _)| p).collect()
    }
}

/// Gives each torrent a [`Picker`] when it starts.
#[derive(Debug, Default, Clone, Copy)]
pub struct PickerFactory;

impl PiecePickerFactory for PickerFactory {
    fn create(&self, pieces: u32) -> Box<dyn PiecePicker> {
        Box::new(Picker::new(pieces))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::FileInfo;
    use crate::meta::FileInfos;
    use bitvec::{boxed::BitBox, order::Msb0};
    use std::net::{IpAddr, Ipv4Addr};

    const PIECE: u64 = 16384;

    fn peer(id: u8) -> SocketAddr {
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, id)), 6881)
    }

    /// A torrent as the torrent loop keeps it: files, queued and had pieces.
    struct Torrent {
        files: FileInfos,
        order: Vec<usize>,
        first_files: usize,
        max_files: usize,
        queued: BitBox<u8, Msb0>,
        have: BitBox<u8, Msb0>,
        file_have: Vec<u64>,
        picker: Picker,
    }

    impl Torrent {
        /// Files of the given numbers of pieces, one after the other, all wanted.
        fn new(files: &[u32]) -> Self {
            let mut start = 0;
            let files: FileInfos = files
                .iter()
                .enumerate()
                .map(|(i, &n)| {
                    let f = FileInfo {
                        relative_filename: format!("Starfall {i}.bin").into(),
                        offset_in_torrent: u64::from(start) * PIECE,
                        piece_range: start..start + n,
                        attrs: Default::default(),
                        len: u64::from(n) * PIECE,
                    };
                    start += n;
                    f
                })
                .collect();
            let total = start as usize;
            Self {
                order: (0..files.len()).collect(),
                first_files: 0,
                max_files: 0,
                file_have: vec![0; files.len()],
                files,
                queued: BitBox::from_bitslice(&bitvec::bitvec![u8, Msb0; 1; total]),
                have: BitBox::from_bitslice(&bitvec::bitvec![u8, Msb0; 0; total]),
                picker: Picker::new(total as u32),
            }
        }

        fn pick_with(
            &mut self,
            who: SocketAddr,
            avg: Option<Duration>,
            sequential: bool,
            has: &dyn Fn(u32) -> bool,
        ) -> Pick {
            let p = self.picker.pick(PickRequest {
                peer: who,
                peer_avg_time: avg,
                queued: &self.queued,
                have: &self.have,
                file_priorities: &self.order,
                first_files: self.first_files,
                max_files: self.max_files,
                file_infos: &self.files,
                file_have_bytes: &self.file_have,
                peer_has: has,
                can_steal: &|_| true,
                sequential,
            });
            if let Pick::Reserved(p) = p {
                self.queued.set(p as usize, false);
            }
            p
        }

        fn pick(&mut self, who: SocketAddr) -> Pick {
            self.pick_with(who, None, false, &|_| true)
        }

        fn reserved(&mut self, who: SocketAddr, sequential: bool) -> u32 {
            match self.pick_with(who, None, sequential, &|_| true) {
                Pick::Reserved(p) => p,
                p => panic!("expected a new piece, got {p:?}"),
            }
        }

        /// Peers that have these pieces, one bitfield each.
        fn peers_have(&self, pieces: &[&[usize]]) {
            let n = self.queued.len();
            for have in pieces {
                let mut bf = bitvec::bitvec![u8, Msb0; 0; n];
                have.iter().for_each(|&p| bf.set(p, true));
                self.picker.available.add(&bf);
            }
        }

        fn age(&mut self, piece: u32, secs: u64) {
            self.picker.inflight.get_mut(&piece).unwrap().started =
                Instant::now() - Duration::from_secs(secs);
        }
    }

    #[test]
    fn equally_common_pieces_in_file_order() {
        let mut t = Torrent::new(&[5, 3]);
        let got: Vec<u32> = (0..8).map(|_| t.reserved(peer(1), false)).collect();
        assert_eq!(got, [0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(t.pick(peer(1)), Pick::None);
    }

    #[test]
    fn rarest_first() {
        let mut t = Torrent::new(&[4, 4]);
        // Piece 6 one peer has, 2 and 3 two, the rest three.
        t.peers_have(&[
            &[0, 1, 2, 3, 4, 5, 6, 7],
            &[0, 1, 2, 3, 4, 5, 7],
            &[0, 1, 4, 5, 7],
        ]);
        let got: Vec<u32> = (0..8).map(|_| t.reserved(peer(1), false)).collect();
        assert_eq!(got, [6, 2, 3, 0, 1, 4, 5, 7]);
    }

    #[test]
    fn plentiful_pieces_stay_in_file_order() {
        let mut t = Torrent::new(&[4]);
        // 30, 9, 20 and 8 copies: all plentiful, so file order.
        let all: &[usize] = &[0, 1, 2, 3];
        let mut peers = vec![all; 8];
        peers.extend(vec![&[0usize, 2][..]; 12]);
        peers.extend(vec![&[0usize][..]; 10]);
        peers.push(&[1]);
        t.peers_have(&peers);
        let got: Vec<u32> = (0..4).map(|_| t.reserved(peer(1), false)).collect();
        assert_eq!(got, [0, 1, 2, 3]);
    }

    #[test]
    fn files_to_fetch_first_go_before_rarer_pieces() {
        let mut t = Torrent::new(&[2, 2, 2]);
        // Fetch file 2 first, then file 1; the rest after them, rarest first.
        t.order = vec![2, 1, 0];
        t.first_files = 2;
        t.peers_have(&[&[0, 1, 2, 3, 4, 5], &[1, 2, 3, 4, 5], &[2, 3, 4]]);
        let got: Vec<u32> = (0..6).map(|_| t.reserved(peer(1), false)).collect();
        // File 2 (5 rarer than 4), file 1 (2, 3 equally common), then file 0 (0 rarer).
        assert_eq!(got, [5, 4, 2, 3, 0, 1]);
    }

    #[test]
    fn max_files_hold_back_every_other_file() {
        let mut t = Torrent::new(&[2, 2, 2]);
        // File 1 on Max, file 2 High, file 0 the rest.
        t.order = vec![1, 2, 0];
        t.first_files = 2;
        t.max_files = 1;
        t.peers_have(&[&[0, 1, 2, 3, 4, 5]]);
        // A peer without the Max file's pieces gets nothing, though it has the others.
        let lacks_max = |p: u32| !(2..4).contains(&p);
        assert_eq!(t.pick_with(peer(2), None, false, &lacks_max), Pick::None);
        // One that has them gets only those, until the Max file is all asked for.
        assert_eq!(t.reserved(peer(1), false), 2);
        assert_eq!(t.reserved(peer(1), false), 3);
        // Both its pieces are in flight but not had: the rest still wait, and another
        // peer only helps with the Max file.
        assert!(matches!(
            t.pick_with(peer(2), None, false, &|_| true),
            Pick::Help(2 | 3) | Pick::None
        ));
        // Once it is done, High and then the rest carry on.
        t.file_have[1] = 2 * PIECE;
        assert_eq!(t.reserved(peer(1), false), 4);
    }

    #[test]
    fn in_order_mode_ignores_rarity() {
        let mut t = Torrent::new(&[4]);
        t.peers_have(&[&[0, 1, 2, 3], &[0, 1, 2], &[0, 1]]);
        let got: Vec<u32> = (0..4).map(|_| t.reserved(peer(1), true)).collect();
        assert_eq!(got, [0, 1, 2, 3]);
    }

    #[test]
    fn availability_follows_peers_and_never_wraps() {
        let a = Availability::new(4);
        let mut bf = bitvec::bitvec![u8, Msb0; 0; 8];
        bf.set(1, true);
        bf.set(6, true); // beyond the last piece: ignored
        a.add(&bf);
        a.add_one(1);
        a.add_one(3);
        assert_eq!([a.get(0), a.get(1), a.get(2), a.get(3)], [0, 2, 0, 1]);
        a.remove(&bf);
        a.remove(&bf);
        assert_eq!([a.get(0), a.get(1), a.get(2), a.get(3)], [0, 0, 0, 1]);
        assert_eq!(a.get(99), 0);
    }

    #[test]
    fn file_priorities_come_first_and_finished_files_are_skipped() {
        let mut t = Torrent::new(&[2, 2, 2]);
        t.order = vec![2, 0, 1];
        t.file_have[0] = 2 * PIECE;
        let got: Vec<u32> = (0..4).map(|_| t.reserved(peer(1), false)).collect();
        assert_eq!(got, [4, 5, 2, 3]);
    }

    #[test]
    fn only_pieces_the_peer_has() {
        let mut t = Torrent::new(&[6]);
        let p = t.pick_with(peer(1), None, false, &|p| p == 3 || p == 4);
        assert_eq!(p, Pick::Reserved(3));
        assert_eq!(
            t.pick_with(peer(1), None, false, &|p| p == 2),
            Pick::Reserved(2)
        );
        assert_eq!(t.pick_with(peer(1), None, false, &|p| p == 2), Pick::None);
    }

    #[test]
    fn released_pieces_and_finished_ones() {
        let mut t = Torrent::new(&[6]);
        let a = t.reserved(peer(1), false);
        let b = t.reserved(peer(2), false);
        let c = t.reserved(peer(1), false);
        let mut gone = t.picker.release_peer(peer(1));
        gone.sort();
        assert_eq!(gone, [a.min(c), a.max(c)]);
        assert_eq!(t.picker.inflight(b).unwrap().peer, peer(2));
        assert!(t.picker.finish(b).is_some());
        assert!(t.picker.finish(b).is_none());
        assert!(t.picker.inflight(b).is_none());
        t.reserved(peer(3), false);
        assert_eq!(t.picker.release_all().len(), 1);
        assert!(t.picker.release_all().is_empty());
    }

    #[test]
    fn takes_over_only_pieces_the_peer_has() {
        let mut t = Torrent::new(&[5]);
        let p0 = t.reserved(peer(1), false);
        let p1 = t.reserved(peer(1), false);
        assert_eq!((p0, p1), (0, 1));
        t.age(0, 30);
        t.age(1, 20);
        // Nothing left in the queue that peer 2 has; of the slow pieces it has only 1.
        let p = t.pick_with(peer(2), Some(Duration::from_secs(1)), false, &|p| p == 1);
        assert_eq!(
            p,
            Pick::Stolen {
                piece: 1,
                from_peer: peer(1)
            }
        );
        assert_eq!(t.picker.inflight(0).unwrap().peer, peer(1));
        assert_eq!(t.picker.inflight(1).unwrap().peer, peer(2));
    }

    #[test]
    fn very_slow_pieces_are_taken_over_before_new_ones() {
        let mut t = Torrent::new(&[5]);
        t.reserved(peer(1), false);
        t.age(0, 11);
        let fast = Some(Duration::from_secs(1));
        // 11 s is over 10x a 1 s peer: taken over although the queue has pieces.
        assert_eq!(
            t.pick_with(peer(2), fast, false, &|_| true),
            Pick::Stolen {
                piece: 0,
                from_peer: peer(1)
            }
        );
        // Just taken over, so not slow any more: peer 3 gets a new piece.
        assert_eq!(
            t.pick_with(peer(3), fast, false, &|_| true),
            Pick::Reserved(1)
        );
    }

    #[test]
    fn endgame_helps_the_piece_with_fewest_helpers() {
        let mut t = Torrent::new(&[2]);
        assert_eq!(t.reserved(peer(1), false), 0);
        assert_eq!(t.reserved(peer(2), false), 1);
        // Nothing queued: peer 3 helps, the holders keep their pieces.
        let first = match t.pick(peer(3)) {
            Pick::Help(p) => p,
            p => panic!("expected help, got {p:?}"),
        };
        assert_eq!(t.picker.fetchers(first)[1], peer(3));
        // Peer 4 goes to the other piece, which has no helper yet.
        assert_eq!(t.pick(peer(4)), Pick::Help(1 - first));
        assert_eq!(t.picker.inflight(0).unwrap().peer, peer(1));
        assert_eq!(t.picker.inflight(1).unwrap().peer, peer(2));
        // A holder never helps with its own piece.
        assert_eq!(t.pick_with(peer(1), None, false, &|p| p == 0), Pick::None);
    }

    #[test]
    fn a_faster_holder_gets_no_help() {
        let mut t = Torrent::new(&[1]);
        let fast = Some(Duration::from_secs(1));
        let slow = Some(Duration::from_secs(3));
        assert_eq!(
            t.pick_with(peer(1), fast, false, &|_| true),
            Pick::Reserved(0)
        );
        assert_eq!(t.pick_with(peer(2), slow, false, &|_| true), Pick::None);
        // A peer as fast as the holder may help.
        assert_eq!(t.pick_with(peer(3), fast, false, &|_| true), Pick::Help(0));
    }

    #[test]
    fn a_helper_carries_on_when_the_holder_leaves() {
        let mut t = Torrent::new(&[1]);
        t.reserved(peer(1), false);
        assert_eq!(t.pick(peer(2)), Pick::Help(0));
        assert_eq!(t.pick(peer(3)), Pick::Help(0));
        assert!(t.picker.release_peer(peer(1)).is_empty());
        assert_eq!(t.picker.fetchers(0), [peer(2), peer(3)]);
        assert!(t.picker.stop_helping(0, peer(3)));
        assert!(!t.picker.stop_helping(0, peer(3)));
        // The last fetcher gone: back on the queue.
        assert_eq!(t.picker.release_peer(peer(2)), [0]);
        assert!(t.picker.fetchers(0).is_empty());
    }

    #[test]
    fn a_piece_bad_from_several_peers_gets_no_helpers() {
        let mut t = Torrent::new(&[1]);
        t.reserved(peer(1), false);
        assert_eq!(t.pick(peer(2)), Pick::Help(0));
        t.picker.single_source(0);
        assert_eq!(t.picker.fetchers(0), [peer(1)]);
        assert_eq!(t.pick(peer(3)), Pick::None);
    }

    #[test]
    fn in_order_reserves_in_order() {
        let mut t = Torrent::new(&[5]);
        let got: Vec<u32> = (0..5).map(|_| t.reserved(peer(1), true)).collect();
        assert_eq!(got, [0, 1, 2, 3, 4]);
    }

    #[test]
    fn in_order_takes_over_the_earliest_slow_piece() {
        let mut t = Torrent::new(&[5]);
        t.reserved(peer(1), true);
        t.reserved(peer(2), true);
        t.age(0, 10);
        t.age(1, 20);
        // A fast peer (1 s a piece) takes over piece 0, the one a player waits on,
        // although piece 1 has waited longer.
        let p = t.pick_with(peer(3), Some(Duration::from_secs(1)), true, &|_| true);
        assert_eq!(
            p,
            Pick::Stolen {
                piece: 0,
                from_peer: peer(1)
            }
        );
        // Peer 3 holds the earliest piece now, and piece 1 is not 10x late for a 3 s
        // peer: the next peer gets a new piece.
        let p = t.pick_with(peer(4), Some(Duration::from_secs(3)), true, &|_| true);
        assert_eq!(p, Pick::Reserved(2));
    }

    #[test]
    fn in_order_keeps_the_piece_of_a_peer_not_much_slower() {
        let mut t = Torrent::new(&[5]);
        t.reserved(peer(1), true);
        t.age(0, 4);
        // 4 s is less than 3x a 2 s peer: it gets the next piece instead.
        let p = t.pick_with(peer(2), Some(Duration::from_secs(2)), true, &|_| true);
        assert_eq!(p, Pick::Reserved(1));
    }
}
