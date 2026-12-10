//! Membrane: which piece a peer downloads next, behind an interface. The picker itself
//! lives in membrane-engine (`picker`); librqbit keeps which pieces are had, queued and
//! written ([`crate::bt::chunk_tracker::ChunkTracker`]) and asks the picker which queued
//! piece to take, and from whom to take one over.
//!
//! Pieces are plain indices here; librqbit checks them before use.

use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use crate::bt::{FileInfos, type_aliases::BS};

/// A piece being downloaded, and by whom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inflight {
    pub peer: SocketAddr,
    pub started: Instant,
}

/// The picker's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// A queued piece, now in flight for the asking peer. librqbit takes it off the queue.
    Reserved(u32),
    /// A piece in flight for `from_peer`, now the asking peer's. librqbit cancels
    /// `from_peer`'s requests for it.
    Stolen {
        piece: u32,
        from_peer: SocketAddr,
    },
    None,
}

/// What the picker may look at when a peer asks for a piece.
pub struct PickRequest<'a> {
    pub peer: SocketAddr,
    /// The peer's average time per piece so far.
    pub peer_avg_time: Option<Duration>,
    /// Pieces a stream (video playing) waits on, most urgent first.
    pub priority_pieces: &'a mut dyn Iterator<Item = u32>,
    /// Pieces waiting to be downloaded (selected, not had, not in flight).
    pub queued: &'a BS,
    /// Pieces had and verified.
    pub have: &'a BS,
    /// File indices in download order: the files to fetch first, then the rest.
    pub file_priorities: &'a [usize],
    /// How many of `file_priorities` are files to fetch first, each before the next.
    pub first_files: usize,
    pub file_infos: &'a FileInfos,
    /// Verified bytes per file.
    pub file_have_bytes: &'a [u64],
    pub peer_has: &'a dyn Fn(u32) -> bool,
    /// Whether a piece in flight may be taken over now (no block of it being written).
    pub can_steal: &'a dyn Fn(u32) -> bool,
    /// Download each file's pieces in order (for watching a video while it downloads).
    pub sequential: bool,
}

/// How many live peers have each piece. librqbit reports every peer's pieces here as they
/// change, without holding the torrent's lock; the picker reads the counts.
pub trait PieceAvailability: Send + Sync {
    /// A peer has these pieces now (its bitfield, as sent).
    fn add(&self, pieces: &BS);
    /// A peer no longer counts for these pieces (it left, or sent a new bitfield).
    fn remove(&self, pieces: &BS);
    /// A peer has one more piece.
    fn add_one(&self, piece: u32);
}

/// Picks pieces for one torrent while it runs. A new one is made on every resume.
pub trait PiecePicker: Send + Sync {
    /// Where librqbit reports who has which piece. Taken once, when the torrent starts.
    fn availability(&self) -> Arc<dyn PieceAvailability>;
    fn pick(&mut self, req: PickRequest<'_>) -> Pick;
    fn inflight(&self, piece: u32) -> Option<Inflight>;
    fn for_each_inflight(&self, f: &mut dyn FnMut(u32, &Inflight));
    /// All blocks of `piece` arrived: no longer in flight. How long it took, if it was.
    fn finish(&mut self, piece: u32) -> Option<Duration>;
    /// `peer` is gone: the pieces it had in flight, to go back on the queue.
    fn release_peer(&mut self, peer: SocketAddr) -> Vec<u32>;
    /// The torrent stops: every piece in flight, to go back on the queue.
    fn release_all(&mut self) -> Vec<u32>;
}

/// Makes the picker of each torrent. Required in `SessionOptions::membrane_picker`.
pub trait PiecePickerFactory: Send + Sync + std::fmt::Debug {
    fn create(&self, pieces: u32) -> Box<dyn PiecePicker>;
}
