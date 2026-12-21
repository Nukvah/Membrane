//! A hybrid torrent added by magnet link checks its pieces with its v1 hashes, which come
//! with the metadata, but lacks its v2 piece layers: without them it can't answer v2 peers'
//! hash requests, nor check its pieces against both hashes. It asks its v2 peers for them
//! while it runs, over the connections it has (a second connection to the same peer would
//! be turned away), and keeps them in its saved .torrent file once they are in.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::exchange::layers::{MAX_BYTES, PER_PEER, Shared};
use crate::meta::{HashRequest, LayersWanted, MetaError, TorrentInfo};

pub(crate) struct LiveLayers {
    shared: Shared,
    /// All in, and handed over.
    done: AtomicBool,
}

impl LiveLayers {
    /// For a hybrid that lacks piece layers; `None` for anything else.
    pub(crate) fn of(info: &TorrentInfo) -> Option<Self> {
        if !(info.is_v1() && info.is_v2()) || info.has_v2_piece_layers() {
            return None;
        }
        let want = LayersWanted::of(info);
        if want.is_done() || want.bytes() > MAX_BYTES {
            return None;
        }
        Some(Self {
            shared: Shared::new(want),
            done: AtomicBool::new(false),
        })
    }

    pub(crate) fn is_done(&self) -> bool {
        self.done.load(Ordering::Relaxed)
    }

    /// What a peer with `mine` open asks for next.
    pub(crate) fn pick(&self, mine: &[HashRequest]) -> Vec<HashRequest> {
        if self.is_done() {
            return Vec::new();
        }
        self.shared.pick(mine, PER_PEER.saturating_sub(mine.len()))
    }

    /// A range is no longer out with a peer (refused, or the peer left).
    pub(crate) fn back(&self, q: &HashRequest) {
        self.shared.back(q);
    }

    /// Takes a peer's answer. The layers, once this answer completes them (once); an error
    /// if the hashes don't prove out to the file's root.
    #[allow(clippy::type_complexity)]
    pub(crate) fn add(
        &self,
        q: &HashRequest,
        hashes: &[u8],
    ) -> Result<Option<Vec<([u8; 32], Vec<u8>)>>, MetaError> {
        self.shared.back(q);
        let mut want = self.shared.want.lock();
        want.add(q, hashes)?;
        if want.is_done() && !self.done.swap(true, Ordering::Relaxed) {
            return Ok(Some(std::mem::take(&mut *want).into_layers()));
        }
        Ok(None)
    }
}
