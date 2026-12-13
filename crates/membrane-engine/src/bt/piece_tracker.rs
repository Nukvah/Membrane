// Derived from librqbit 9.1.0 (Apache-2.0, see bt/LICENSE); changed by Membrane.
//! Coordinates piece download state: [`ChunkTracker`] (which pieces are had, queued and
//! written) and the piece picker (which piece a peer takes next, and which are in flight).
//!
//! The key invariant maintained is: a piece is in exactly one state at any time:
//! - HAVE (completed)
//! - QUEUED (available to download)
//! - IN_FLIGHT (currently being downloaded)
//! - NOT_NEEDED (not selected for download)
//!
//! The picking itself is behind [`crate::bt::piece_picker::PiecePicker`]. This keeps the
//! queue in step with it.

use std::{collections::HashSet, time::Duration};

use crate::meta::ValidPieceIndex;
use crate::wire::msg::Piece;

use crate::bt::{
    chunk_tracker::{ChunkMarkingResult, ChunkTracker},
    file_info::FileInfo,
    piece_picker::{Inflight, Pick, PickRequest, PiecePicker},
    type_aliases::{FileInfos, FilePriorities, PeerHandle},
};

/// Result of attempting to acquire a piece.
#[derive(Debug)]
pub enum AcquireResult {
    /// A new piece was reserved from the queue.
    Reserved(ValidPieceIndex),
    /// A piece was stolen from a slower peer.
    Stolen {
        piece: ValidPieceIndex,
        from_peer: PeerHandle,
    },
    /// Help another peer with a piece: fetch its missing blocks from the far end.
    Help(ValidPieceIndex),
    /// No pieces are available for this peer.
    NoneAvailable,
}

/// Parameters for acquiring a piece.
pub struct AcquireRequest<'a, P, S>
where
    P: Fn(ValidPieceIndex) -> bool,
    S: Fn(ValidPieceIndex) -> bool,
{
    /// The peer requesting a piece.
    pub peer: PeerHandle,
    /// The peer's average piece download time (for steal calculations).
    pub peer_avg_time: Option<Duration>,
    /// File download priority ordering.
    pub file_priorities: &'a FilePriorities,
    /// How many of `file_priorities` are files to fetch first.
    pub first_files: usize,
    /// File metadata for iterating pieces.
    pub file_infos: &'a FileInfos,
    /// Returns true if the peer has the given piece.
    pub peer_has_piece: P,
    /// Returns true if the piece can be stolen (e.g., not locked for writing).
    pub can_steal: S,
    /// Download pieces in order.
    pub sequential: bool,
}

pub struct PieceTracker {
    chunks: ChunkTracker,
    picker: Box<dyn PiecePicker>,
}

impl PieceTracker {
    // === CONSTRUCTION ===

    pub fn new(chunks: ChunkTracker, picker: Box<dyn PiecePicker>) -> Self {
        Self { chunks, picker }
    }

    /// Read-only access to the underlying ChunkTracker.
    pub fn chunks(&self) -> &ChunkTracker {
        &self.chunks
    }

    /// Consume the PieceTracker, requeuing any in-flight pieces.
    ///
    /// This is used when pausing a torrent - any pieces that were being downloaded
    /// need to be put back in the queue so they can be re-downloaded on resume.
    pub fn into_chunks(mut self) -> ChunkTracker {
        for piece in self.picker.release_all() {
            self.requeue_keep_chunks(piece);
        }
        // And a piece whose hash was being checked, whose result won't arrive.
        self.chunks.requeue_all_needed_keep_chunks();
        self.chunks
    }

    fn requeue_keep_chunks(&mut self, piece: u32) {
        if let Some(piece) = self.chunks.get_lengths().validate_piece_index(piece) {
            // Keep the blocks already written (see requeue_piece_keep_chunks).
            self.chunks.requeue_piece_keep_chunks(piece);
        }
    }

    // === PIECE ACQUISITION ===

    /// Ask the picker for a piece for the requesting peer.
    ///
    /// If `Stolen` is returned, the caller MUST call `peers.on_steal()` to notify
    /// the old peer and update counters.
    pub fn acquire_piece<P, S>(&mut self, req: AcquireRequest<P, S>) -> AcquireResult
    where
        P: Fn(ValidPieceIndex) -> bool,
        S: Fn(ValidPieceIndex) -> bool,
    {
        let lengths = *self.chunks.get_lengths();
        let valid = |p: u32| lengths.validate_piece_index(p);
        let peer_has = |p: u32| valid(p).is_some_and(&req.peer_has_piece);
        let can_steal = |p: u32| valid(p).is_some_and(&req.can_steal);
        let pick = self.picker.pick(PickRequest {
            peer: req.peer,
            peer_avg_time: req.peer_avg_time,
            queued: self.chunks.membrane_queued(),
            have: self.chunks.get_have_pieces().as_slice(),
            file_priorities: req.file_priorities,
            first_files: req.first_files,
            file_infos: req.file_infos,
            file_have_bytes: self.chunks.per_file_have_bytes(),
            peer_has: &peer_has,
            can_steal: &can_steal,
            sequential: req.sequential,
        });
        match pick {
            Pick::Reserved(p) => match valid(p) {
                Some(piece) => {
                    self.chunks.reserve_needed_piece(piece);
                    AcquireResult::Reserved(piece)
                }
                None => AcquireResult::NoneAvailable,
            },
            Pick::Stolen { piece, from_peer } => match valid(piece) {
                Some(piece) => AcquireResult::Stolen { piece, from_peer },
                None => AcquireResult::NoneAvailable,
            },
            Pick::Help(p) => match valid(p) {
                Some(piece) => AcquireResult::Help(piece),
                None => AcquireResult::NoneAvailable,
            },
            Pick::None => AcquireResult::NoneAvailable,
        }
    }

    // === PIECE COMPLETION ===

    /// Remove piece from inflight tracking (e.g., after all chunks received).
    ///
    /// Returns download duration if piece was in-flight.
    /// Note: Does NOT mark the piece as downloaded - caller should do hash check
    /// and then call `mark_piece_hash_ok` or `mark_piece_hash_failed`.
    pub fn take_inflight(&mut self, piece: ValidPieceIndex) -> Option<Duration> {
        self.picker.finish(piece.get())
    }

    /// Mark piece as downloaded after successful hash verification.
    pub fn mark_piece_hash_ok(&mut self, piece: ValidPieceIndex) {
        self.chunks.mark_piece_downloaded(piece);
    }

    /// Mark piece as failed after hash verification failure - requeues the piece.
    pub fn mark_piece_hash_failed(&mut self, piece: ValidPieceIndex) {
        self.chunks.mark_piece_broken_if_not_have(piece);
    }

    /// Release all pieces owned by a peer (on peer death).
    ///
    /// Moves all pieces owned by the peer from IN_FLIGHT back to QUEUED.
    /// Returns the number of pieces released.
    pub fn release_pieces_owned_by(&mut self, peer: PeerHandle) -> usize {
        let released = self.picker.release_peer(peer);
        for &piece in &released {
            self.requeue_keep_chunks(piece);
        }
        released.len()
    }

    /// Gives one piece back to the queue if `peer` is fetching it (after the peer
    /// rejected or dropped our requests for it). Blocks already written are kept.
    pub fn release_piece_owned_by(&mut self, piece: ValidPieceIndex, peer: PeerHandle) -> bool {
        if self.picker.stop_helping(piece.get(), peer) {
            return false;
        }
        if self
            .picker
            .inflight(piece.get())
            .is_none_or(|i| i.peer != peer)
        {
            return false;
        }
        if self.picker.promote_helper(piece.get()) {
            return false;
        }
        self.picker.finish(piece.get());
        self.requeue_keep_chunks(piece.get());
        true
    }

    // === QUERIES ===

    /// Whether `peer` is fetching `piece`, as its holder or a helper.
    pub fn is_fetching(&self, piece: ValidPieceIndex, peer: PeerHandle) -> bool {
        self.picker.fetchers(piece.get()).contains(&peer)
    }

    /// The peers fetching `piece`: its holder first, then its helpers.
    pub fn fetchers(&self, piece: ValidPieceIndex) -> Vec<PeerHandle> {
        self.picker.fetchers(piece.get())
    }

    /// See [`PiecePicker::single_source`].
    pub fn single_source(&mut self, piece: ValidPieceIndex) {
        self.picker.single_source(piece.get())
    }

    /// Pieces being downloaded right now and who from.
    pub fn for_each_inflight(&self, f: &mut dyn FnMut(u32, &Inflight)) {
        self.picker.for_each_inflight(f)
    }

    // === PASS-THROUGH METHODS ===

    /// Mark a chunk as downloaded. Returns the result indicating if the piece is complete.
    pub fn mark_chunk_downloaded(
        &mut self,
        piece: &Piece<'_>,
    ) -> Option<ChunkMarkingResult> {
        self.chunks.mark_chunk_downloaded(piece)
    }

    /// Update which files are selected for download.
    pub fn update_only_files(
        &mut self,
        file_infos: &FileInfos,
        new_only_files: &HashSet<usize>,
    ) -> anyhow::Result<crate::bt::chunk_tracker::HaveNeededSelected> {
        let hns = self.chunks.update_only_files(file_infos, new_only_files)?;
        // A piece selected again while still in flight stays with its peer.
        let mut inflight = Vec::new();
        self.picker.for_each_inflight(&mut |p, _| inflight.push(p));
        for p in inflight {
            if let Some(p) = self.chunks.get_lengths().validate_piece_index(p) {
                self.chunks.reserve_needed_piece(p);
            }
        }
        Ok(hns)
    }

    /// Update per-file have bytes when a piece completes. Returns remaining bytes for the file.
    pub fn update_file_have_on_piece_completed(
        &mut self,
        piece_id: ValidPieceIndex,
        file_id: usize,
        file_info: &FileInfo,
    ) -> u64 {
        self.chunks
            .update_file_have_on_piece_completed(piece_id, file_id, file_info)
    }

    /// Flush the have pieces bitfield to disk.
    pub fn flush_have_pieces(&mut self, flush_async: bool) -> anyhow::Result<()> {
        self.chunks.get_have_pieces_mut().flush(flush_async)
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, net::SocketAddr};

    use crate::meta::{CHUNK_SIZE, Lengths, ValidPieceIndex};
    use crate::wire::msg::Piece;

    use super::{AcquireRequest, AcquireResult, PieceTracker};
    use crate::bt::{
        bitv::BitV, chunk_tracker::ChunkTracker, file_info::FileInfo, type_aliases::BF,
    };

    const PIECES: u32 = 3;

    /// One file "Moonforge.bin" of three pieces, two blocks each, nothing downloaded.
    fn tracker() -> (PieceTracker, Vec<FileInfo>, Lengths) {
        let piece_len = CHUNK_SIZE * 2;
        let l = Lengths::new(piece_len as u64 * PIECES as u64, piece_len).unwrap();
        let files = vec![FileInfo {
            relative_filename: "Moonforge.bin".into(),
            offset_in_torrent: 0,
            piece_range: 0..PIECES,
            len: piece_len as u64 * PIECES as u64,
            attrs: Default::default(),
        }];
        let bf_len = l.piece_bitfield_bytes();
        let have = BF::from_boxed_slice(vec![0u8; bf_len].into_boxed_slice());
        let mut selected = BF::from_boxed_slice(vec![0u8; bf_len].into_boxed_slice());
        selected.get_mut(0..PIECES as usize).unwrap().fill(true);
        let ct = ChunkTracker::new(have.into_dyn(), selected, l, &files).unwrap();
        let picker = Box::new(crate::picker::Picker::new(PIECES));
        (PieceTracker::new(ct, picker), files, l)
    }

    fn peer(n: u8) -> SocketAddr {
        SocketAddr::from(([10, 0, 0, n], 6881))
    }

    fn acquire(pt: &mut PieceTracker, files: &[FileInfo], who: SocketAddr) -> ValidPieceIndex {
        let order = vec![0];
        match pt.acquire_piece(AcquireRequest {
            peer: who,
            peer_avg_time: None,
            file_priorities: &order,
            first_files: 0,
            file_infos: &files.to_vec(),
            peer_has_piece: |_| true,
            can_steal: |_| true,
            sequential: true,
        }) {
            AcquireResult::Reserved(p) => p,
            r => panic!("expected a piece, got {r:?}"),
        }
    }

    fn block(pt: &mut PieceTracker, piece: ValidPieceIndex, n: u32) {
        let data = vec![1u8; CHUNK_SIZE as usize];
        pt.mark_chunk_downloaded(&Piece::from_data(piece.get(), n * CHUNK_SIZE, &data[..]))
            .unwrap();
    }

    fn queued(pt: &PieceTracker, piece: ValidPieceIndex) -> bool {
        pt.chunks().membrane_queued()[piece.get_usize()]
    }

    fn chunk(l: &Lengths, piece: ValidPieceIndex, n: usize) -> crate::meta::ChunkInfo {
        l.iter_chunk_infos(piece).nth(n).unwrap()
    }

    // Pausing while a piece's hash is checked: the piece is neither in flight nor queued,
    // and must still be fetched again, or the torrent stalls just short of 100 %.
    #[test]
    fn a_piece_paused_during_its_hash_check_is_fetched_again() {
        let (mut pt, files, l) = tracker();
        let p = acquire(&mut pt, &files, peer(1));
        block(&mut pt, p, 0);
        block(&mut pt, p, 1);
        // All blocks in: the hash check starts and the piece leaves the in-flight map.
        assert!(pt.take_inflight(p).is_some());

        // Paused before the check ends; the check's result is dropped with the old state.
        let ct = pt.into_chunks();
        assert!(
            ct.membrane_queued()[p.get_usize()],
            "the piece is queued again after the pause"
        );
        assert!(
            !ct.is_chunk_downloaded(&chunk(&l, p, 0)),
            "its blocks are fetched again, since nobody checks it otherwise"
        );
    }

    // Deselecting a file and selecting it again while one of its pieces is in flight must
    // neither queue the piece a second time nor wipe its written blocks.
    #[test]
    fn selecting_a_file_again_leaves_its_piece_in_flight_alone() {
        let (mut pt, files, l) = tracker();
        let p = acquire(&mut pt, &files, peer(1));
        block(&mut pt, p, 0);

        pt.update_only_files(&files, &HashSet::new()).unwrap();
        pt.update_only_files(&files, &HashSet::from([0])).unwrap();

        assert!(!queued(&pt, p), "in flight with peer 1, not queued too");
        assert!(
            pt.chunks().is_chunk_downloaded(&chunk(&l, p, 0)),
            "the block already written is kept"
        );
        block(&mut pt, p, 1);
        assert!(pt.take_inflight(p).is_some());
    }

    // A piece of a file the user deselected stays out of the queue when its peer leaves
    // (or rejects it, or its hash fails, or the torrent pauses).
    #[test]
    fn a_released_piece_of_a_deselected_file_is_not_queued() {
        let (mut pt, files, _) = tracker();
        let a = acquire(&mut pt, &files, peer(1));
        let b = acquire(&mut pt, &files, peer(2));
        let c = acquire(&mut pt, &files, peer(3));
        pt.update_only_files(&files, &HashSet::new()).unwrap();

        pt.release_pieces_owned_by(peer(1));
        assert!(!queued(&pt, a), "peer gone");
        pt.release_piece_owned_by(b, peer(2));
        assert!(!queued(&pt, b), "peer rejected it");
        pt.take_inflight(c);
        pt.mark_piece_hash_failed(c);
        assert!(!queued(&pt, c), "its hash failed");
        let d = pt.into_chunks();
        assert!(d.membrane_queued().not_any(), "paused");
    }
}
