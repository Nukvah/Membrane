//! Which piece a peer downloads next, behind an interface. The picker itself
//! lives in [`super`]; the torrent keeps which pieces are had, queued and
//! written ([`crate::pieces::PieceMap`]) and asks the picker which queued
//! piece to take, and from whom to take one over.
//!
//! Pieces are plain indices here; the torrent checks them before use.

use crate::pieces::BS;
use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use crate::meta::FileInfos;

/// A piece being downloaded, and by whom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inflight {
    pub peer: SocketAddr,
    pub started: Instant,
}

/// The picker's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// A queued piece, now in flight for the asking peer. The torrent takes it off the queue.
    Reserved(u32),
    /// A piece in flight for `from_peer`, now the asking peer's. The torrent cancels
    /// `from_peer`'s requests for it.
    Stolen {
        piece: u32,
        from_peer: SocketAddr,
    },
    /// Fetch the missing blocks of a piece another peer is fetching too, from its far end;
    /// whichever block arrives first counts.
    Help(u32),
    None,
}

/// What the picker may look at when a peer asks for a piece.
pub struct PickRequest<'a> {
    pub peer: SocketAddr,
    /// The peer's average time per piece so far.
    pub peer_avg_time: Option<Duration>,
    /// Pieces waiting to be downloaded (selected, not had, not in flight).
    pub queued: &'a BS,
    /// Pieces had and verified.
    pub have: &'a BS,
    /// The files to fetch first (Max, then High), each before the next.
    pub first_files: &'a [usize],
    /// How many of those first files are on Max: while one of them is unfinished, no
    /// piece of any other file is picked.
    pub max_files: usize,
    /// The place of each piece in the order the files are downloaded in; `None` when that is
    /// the torrent's own order.
    pub ranks: Option<&'a [u32]>,
    pub file_infos: &'a FileInfos,
    /// Verified bytes per file.
    pub file_have_bytes: &'a [u64],
    /// The pieces the peer has (empty: not known yet).
    pub peer_has: &'a BS,
    /// Whether a piece in flight may be taken over now (no block of it being written).
    pub can_steal: &'a dyn Fn(u32) -> bool,
    /// Download each file's pieces in order (for watching a video while it downloads).
    pub sequential: bool,
}

impl PickRequest<'_> {
    pub(super) fn has(&self, piece: u32) -> bool {
        self.peer_has.get(piece as usize).is_some_and(|b| *b)
    }
}

/// How many live peers have each piece. The torrent reports every peer's pieces here as they
/// change, without holding the torrent's lock; the picker reads the counts.
pub trait PieceAvailability: Send + Sync {
    /// A peer has these pieces now (its bitfield, as sent).
    fn add(&self, pieces: &BS);
    /// A peer no longer counts for these pieces (it left, or sent a new bitfield).
    fn remove(&self, pieces: &BS);
    /// A peer has one more piece.
    fn add_one(&self, piece: u32);
    /// A peer no longer has a piece (BEP 54, `lt_donthave`).
    fn remove_one(&self, piece: u32);
}

/// Picks pieces for one torrent while it runs. A new one is made on every resume.
pub trait PiecePicker: Send + Sync {
    /// Where the torrent reports who has which piece. Taken once, when the torrent starts.
    fn availability(&self) -> Arc<dyn PieceAvailability>;
    fn pick(&mut self, req: PickRequest<'_>) -> Pick;
    fn inflight(&self, piece: u32) -> Option<Inflight>;
    fn for_each_inflight(&self, f: &mut dyn FnMut(u32, &Inflight));
    /// All blocks of `piece` arrived: no longer in flight. How long it took, if it was.
    fn finish(&mut self, piece: u32) -> Option<Duration>;
    /// The peers fetching a piece: its holder first, then its helpers.
    fn fetchers(&self, piece: u32) -> Vec<SocketAddr>;
    /// Stops `peer` helping with `piece`; whether it was.
    fn stop_helping(&mut self, piece: u32, peer: SocketAddr) -> bool;
    /// Blocks of `piece` came from more than one peer and it failed its check: fetch it
    /// from one peer next time, so the bad one can be told.
    fn single_source(&mut self, piece: u32);
    /// The holder of `piece` lets go: its first helper takes over. Whether there was one.
    fn promote_helper(&mut self, piece: u32) -> bool;
    /// `peer` is gone: the pieces it had in flight, to go back on the queue.
    fn release_peer(&mut self, peer: SocketAddr) -> Vec<u32>;
    /// The torrent stops: every piece in flight, to go back on the queue.
    fn release_all(&mut self) -> Vec<u32>;
}

/// Makes the picker of each torrent. One of the session's `Parts`.
pub trait PiecePickerFactory: Send + Sync + std::fmt::Debug {
    fn create(&self, pieces: u32) -> Box<dyn PiecePicker>;
}
