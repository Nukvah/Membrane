//! Coordinates piece download state: [`ChunkTracker`] (which pieces are had, queued and
//! written) and the piece picker (which piece a peer takes next, and which are in flight).
//!
//! The key invariant maintained is: a piece is in exactly one state at any time:
//! - HAVE (completed)
//! - QUEUED (available to download)
//! - IN_FLIGHT (currently being downloaded)
//! - NOT_NEEDED (not selected for download)
//!
//! Membrane: the picking itself moved to membrane-engine behind
//! [`crate::bt::piece_picker::PiecePicker`] (M7.3). This keeps the queue in step with it.

use std::{collections::HashSet, time::Duration};

use buffers::ByteBuf;
use librqbit_core::lengths::ValidPieceIndex;
use peer_binary_protocol::Piece;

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
    /// No pieces are available for this peer.
    NoneAvailable,
}

/// Parameters for acquiring a piece.
pub struct AcquireRequest<'a, I, P, S>
where
    I: Iterator<Item = ValidPieceIndex>,
    P: Fn(ValidPieceIndex) -> bool,
    S: Fn(ValidPieceIndex) -> bool,
{
    /// The peer requesting a piece.
    pub peer: PeerHandle,
    /// The peer's average piece download time (for steal calculations).
    pub peer_avg_time: Option<Duration>,
    /// Priority pieces to check first (e.g., for streaming).
    pub priority_pieces: I,
    /// File download priority ordering.
    pub file_priorities: &'a FilePriorities,
    /// Membrane: how many of `file_priorities` are files to fetch first.
    pub first_files: usize,
    /// File metadata for iterating pieces.
    pub file_infos: &'a FileInfos,
    /// Returns true if the peer has the given piece.
    pub peer_has_piece: P,
    /// Returns true if the piece can be stolen (e.g., not locked for writing).
    pub can_steal: S,
    /// Membrane: download pieces in order.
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
        self.chunks
    }

    fn requeue_keep_chunks(&mut self, piece: u32) {
        if let Some(piece) = self.chunks.get_lengths().validate_piece_index(piece) {
            // Membrane: keep the blocks already written (see requeue_piece_keep_chunks).
            self.chunks.requeue_piece_keep_chunks(piece);
        }
    }

    // === PIECE ACQUISITION ===

    /// Ask the picker for a piece for the requesting peer.
    ///
    /// If `Stolen` is returned, the caller MUST call `peers.on_steal()` to notify
    /// the old peer and update counters.
    pub fn acquire_piece<I, P, S>(&mut self, req: AcquireRequest<I, P, S>) -> AcquireResult
    where
        I: Iterator<Item = ValidPieceIndex>,
        P: Fn(ValidPieceIndex) -> bool,
        S: Fn(ValidPieceIndex) -> bool,
    {
        let lengths = *self.chunks.get_lengths();
        let valid = |p: u32| lengths.validate_piece_index(p);
        let peer_has = |p: u32| valid(p).is_some_and(&req.peer_has_piece);
        let can_steal = |p: u32| valid(p).is_some_and(&req.can_steal);
        let mut priority = req.priority_pieces.map(|p| p.get());
        let pick = self.picker.pick(PickRequest {
            peer: req.peer,
            peer_avg_time: req.peer_avg_time,
            priority_pieces: &mut priority,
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

    /// Membrane: gives one piece back to the queue if `peer` is fetching it (after the peer
    /// rejected or dropped our requests for it). Blocks already written are kept.
    pub fn release_piece_owned_by(&mut self, piece: ValidPieceIndex, peer: PeerHandle) -> bool {
        if self
            .picker
            .inflight(piece.get())
            .is_none_or(|i| i.peer != peer)
        {
            return false;
        }
        self.picker.finish(piece.get());
        self.requeue_keep_chunks(piece.get());
        true
    }

    // === QUERIES ===

    /// Get the inflight info for a piece, if it's currently being downloaded.
    pub fn get_inflight(&self, piece: ValidPieceIndex) -> Option<Inflight> {
        self.picker.inflight(piece.get())
    }

    /// Membrane: pieces being downloaded right now and who from.
    pub fn for_each_inflight(&self, f: &mut dyn FnMut(u32, &Inflight)) {
        self.picker.for_each_inflight(f)
    }

    // === PASS-THROUGH METHODS ===

    /// Mark a chunk as downloaded. Returns the result indicating if the piece is complete.
    pub fn mark_chunk_downloaded(
        &mut self,
        piece: &Piece<ByteBuf<'_>>,
    ) -> Option<ChunkMarkingResult> {
        self.chunks.mark_chunk_downloaded(piece)
    }

    /// Update which files are selected for download.
    pub fn update_only_files(
        &mut self,
        file_infos: &FileInfos,
        new_only_files: &HashSet<usize>,
    ) -> anyhow::Result<crate::bt::chunk_tracker::HaveNeededSelected> {
        self.chunks.update_only_files(file_infos, new_only_files)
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
