//! A checked torrent that isn't talking to peers: its files and piece map, ready to go live.

use crate::torrent::FileStorage;
use std::collections::HashSet;
use std::sync::Arc;

use crate::pieces::{PieceMap, Totals};

use super::{TorrentMetadata, TorrentShared};

pub struct PausedTorrent {
    pub(crate) shared: Arc<TorrentShared>,
    pub(crate) metadata: Arc<TorrentMetadata>,
    pub(crate) files: FileStorage,
    pub(crate) pieces: Box<PieceMap>,
    /// Its saved progress was taken as it is, without a look at the files: they are
    /// checked when it starts.
    pub(crate) unchecked: bool,
}

impl PausedTorrent {
    pub(crate) fn update_only_files(&mut self, only_files: &HashSet<usize>) -> anyhow::Result<()> {
        self.pieces
            .select_files(&self.metadata.file_infos, only_files);
        Ok(())
    }

    pub(crate) fn totals(&self) -> Totals {
        self.pieces.totals()
    }
}
