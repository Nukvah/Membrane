//! Which piece a peer downloads next (M7.3).
//!
//! librqbit keeps which pieces are had, queued and written; it asks the [`Picker`] which
//! queued piece a peer should take, or which piece in flight to take over from a slower
//! peer, and the picker keeps which pieces are in flight and with whom.
//!
//! Order (librqbit's, moved here unchanged in part 1):
//! 1. In order mode: the earliest piece in flight, taken over from a peer 3x slower than
//!    the asking one that has had it at least 2 s (a video player waits on it).
//! 2. A piece in flight 10x longer than the asking peer takes per piece.
//! 3. Pieces a stream waits on.
//! 4. Queued pieces, by file priority: each file's first and last piece, then the rest
//!    from the start (in order mode: from the start only).
//! 5. A piece in flight 3x longer than the asking peer takes per piece (endgame).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use librqbit::piece_picker::{Inflight, Pick, PickRequest, PiecePicker, PiecePickerFactory};

/// In order mode, the earliest piece in flight is taken over from a peer that has had it at
/// least this long (and 3x the asking peer's time per piece).
const IN_ORDER_TAKE_OVER_MIN: Duration = Duration::from_secs(2);

#[derive(Debug, Default)]
pub struct Picker {
    inflight: HashMap<u32, Inflight>,
}

impl Picker {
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
        *info = Inflight {
            peer,
            started: Instant::now(),
        };
        Some(Pick::Stolen { piece, from_peer })
    }

    /// The piece in flight longest, held by another peer for `factor` times the asking
    /// peer's time per piece, that the asking peer has.
    fn steal_slowest(&mut self, req: &PickRequest<'_>, factor: f64) -> Option<Pick> {
        let least = req.peer_avg_time?.mul_f64(factor);
        let (piece, _) = self
            .inflight
            .iter()
            .filter(|(p, i)| i.peer != req.peer && (req.peer_has)(**p))
            .map(|(p, i)| (*p, i.started.elapsed()))
            .filter(|(_, held)| *held >= least)
            .max_by_key(|(_, held)| *held)?;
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

    /// The first queued piece the peer has, in file priority order.
    fn first_queued(req: &PickRequest<'_>) -> Option<u32> {
        let queued = |p: usize| req.queued.get(p).is_some_and(|b| *b);
        req.file_priorities
            .iter()
            .filter_map(|&id| Some((id, req.file_infos.get(id)?)))
            .filter(|&(id, f)| req.file_have_bytes.get(id) != Some(&f.len))
            .flat_map(|(_, f)| {
                let r = f.piece_range_usize();
                // Each file's first and last piece first, then the rest from its start;
                // in order mode from the start only.
                let ends = if req.sequential || r.len() < 2 {
                    None
                } else {
                    Some([r.start, r.end - 1])
                };
                ends.into_iter().flatten().chain(r)
            })
            .filter(|&p| queued(p))
            .filter_map(|p| u32::try_from(p).ok())
            .find(|&p| (req.peer_has)(p))
    }
}

impl PiecePicker for Picker {
    fn pick(&mut self, mut req: PickRequest<'_>) -> Pick {
        if req.sequential
            && let Some(p) = self.steal_earliest(&req)
        {
            return p;
        }
        if let Some(p) = self.steal_slowest(&req, 10.0) {
            return p;
        }
        let have = |p: u32| req.have.get(p as usize).is_some_and(|b| *b);
        let peer_has = req.peer_has;
        let stream = (&mut req.priority_pieces)
            .find(|&p| !have(p) && !self.inflight.contains_key(&p) && peer_has(p));
        if let Some(p) = stream.or_else(|| Self::first_queued(&req)) {
            return self.reserve(p, req.peer);
        }
        self.steal_slowest(&req, 3.0).unwrap_or(Pick::None)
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
        Some(self.inflight.remove(&piece)?.started.elapsed())
    }

    fn release_peer(&mut self, peer: SocketAddr) -> Vec<u32> {
        let gone: Vec<u32> = self
            .inflight
            .iter()
            .filter(|(_, i)| i.peer == peer)
            .map(|(p, _)| *p)
            .collect();
        for p in &gone {
            self.inflight.remove(p);
        }
        gone
    }

    fn release_all(&mut self) -> Vec<u32> {
        self.inflight.drain().map(|(p, _)| p).collect()
    }
}

/// Gives each torrent a [`Picker`] when it starts.
#[derive(Debug, Default, Clone, Copy)]
pub struct PickerFactory;

impl PiecePickerFactory for PickerFactory {
    fn create(&self, _pieces: u32) -> Box<dyn PiecePicker> {
        Box::new(Picker::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitvec::{boxed::BitBox, order::Msb0};
    use librqbit::{FileInfos, file_info::FileInfo};
    use std::net::{IpAddr, Ipv4Addr};

    const PIECE: u64 = 16384;

    fn peer(id: u8) -> SocketAddr {
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, id)), 6881)
    }

    /// A torrent as librqbit keeps it: files, queued and had pieces.
    struct Torrent {
        files: FileInfos,
        order: Vec<usize>,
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
                file_have: vec![0; files.len()],
                files,
                queued: BitBox::from_bitslice(&bitvec::bitvec![u8, Msb0; 1; total]),
                have: BitBox::from_bitslice(&bitvec::bitvec![u8, Msb0; 0; total]),
                picker: Picker::default(),
            }
        }

        fn pick_with(
            &mut self,
            who: SocketAddr,
            avg: Option<Duration>,
            sequential: bool,
            stream: &[u32],
            has: &dyn Fn(u32) -> bool,
        ) -> Pick {
            let mut stream = stream.iter().copied();
            let p = self.picker.pick(PickRequest {
                peer: who,
                peer_avg_time: avg,
                priority_pieces: &mut stream,
                queued: &self.queued,
                have: &self.have,
                file_priorities: &self.order,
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
            self.pick_with(who, None, false, &[], &|_| true)
        }

        fn reserved(&mut self, who: SocketAddr, sequential: bool) -> u32 {
            match self.pick_with(who, None, sequential, &[], &|_| true) {
                Pick::Reserved(p) => p,
                p => panic!("expected a new piece, got {p:?}"),
            }
        }

        fn age(&mut self, piece: u32, secs: u64) {
            self.picker.inflight.get_mut(&piece).unwrap().started =
                Instant::now() - Duration::from_secs(secs);
        }
    }

    #[test]
    fn first_and_last_of_each_file_then_the_rest() {
        let mut t = Torrent::new(&[5, 3]);
        let got: Vec<u32> = (0..8).map(|_| t.reserved(peer(1), false)).collect();
        assert_eq!(got, [0, 4, 1, 2, 3, 5, 7, 6]);
        assert_eq!(t.pick(peer(1)), Pick::None);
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
        let p = t.pick_with(peer(1), None, false, &[], &|p| p == 3 || p == 4);
        assert_eq!(p, Pick::Reserved(3));
        assert_eq!(
            t.pick_with(peer(1), None, false, &[], &|p| p == 2),
            Pick::Reserved(2)
        );
        assert_eq!(
            t.pick_with(peer(1), None, false, &[], &|p| p == 2),
            Pick::None
        );
    }

    #[test]
    fn stream_pieces_first() {
        let mut t = Torrent::new(&[10]);
        t.have.set(6, true);
        t.queued.set(6, false);
        // 6 is had, 7 the peer lacks: 8 is the first a stream waits on that it can get.
        let has = |p: u32| p != 7;
        assert_eq!(
            t.pick_with(peer(1), None, false, &[6, 7, 8], &has),
            Pick::Reserved(8)
        );
        assert_eq!(
            t.pick_with(peer(1), None, false, &[8], &has),
            Pick::Reserved(0)
        );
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
        let p4 = t.reserved(peer(1), false);
        assert_eq!((p0, p4), (0, 4));
        t.age(0, 30);
        t.age(4, 20);
        // Nothing left in the queue that peer 2 has; of the slow pieces it has only 4.
        let p = t.pick_with(peer(2), Some(Duration::from_secs(1)), false, &[], &|p| {
            p == 4
        });
        assert_eq!(
            p,
            Pick::Stolen {
                piece: 4,
                from_peer: peer(1)
            }
        );
        assert_eq!(t.picker.inflight(0).unwrap().peer, peer(1));
        assert_eq!(t.picker.inflight(4).unwrap().peer, peer(2));
    }

    #[test]
    fn very_slow_pieces_are_taken_over_before_new_ones() {
        let mut t = Torrent::new(&[5]);
        t.reserved(peer(1), false);
        t.age(0, 11);
        let fast = Some(Duration::from_secs(1));
        // 11 s is over 10x a 1 s peer: taken over although the queue has pieces.
        assert_eq!(
            t.pick_with(peer(2), fast, false, &[], &|_| true),
            Pick::Stolen {
                piece: 0,
                from_peer: peer(1)
            }
        );
        // Just taken over, so not slow any more: peer 3 gets a new piece.
        assert_eq!(
            t.pick_with(peer(3), fast, false, &[], &|_| true),
            Pick::Reserved(4)
        );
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
        let p = t.pick_with(peer(3), Some(Duration::from_secs(1)), true, &[], &|_| true);
        assert_eq!(
            p,
            Pick::Stolen {
                piece: 0,
                from_peer: peer(1)
            }
        );
        // Peer 3 holds the earliest piece now, and piece 1 is not 10x late for a 3 s
        // peer: the next peer gets a new piece.
        let p = t.pick_with(peer(4), Some(Duration::from_secs(3)), true, &[], &|_| true);
        assert_eq!(p, Pick::Reserved(2));
    }

    #[test]
    fn in_order_keeps_the_piece_of_a_peer_not_much_slower() {
        let mut t = Torrent::new(&[5]);
        t.reserved(peer(1), true);
        t.age(0, 4);
        // 4 s is less than 3x a 2 s peer: it gets the next piece instead.
        let p = t.pick_with(peer(2), Some(Duration::from_secs(2)), true, &[], &|_| true);
        assert_eq!(p, Pick::Reserved(1));
    }
}
