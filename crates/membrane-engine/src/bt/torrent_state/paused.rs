// Derived from librqbit 9.1.0 (Apache-2.0, see bt/LICENSE); changed by Membrane.
use std::{collections::HashSet, sync::Arc};

use crate::bt::type_aliases::FileStorage;
use crate::pieces::{PieceMap, Totals};

use super::{ManagedTorrentShared, TorrentMetadata};

pub struct TorrentStatePaused {
    pub(crate) shared: Arc<ManagedTorrentShared>,
    pub(crate) metadata: Arc<TorrentMetadata>,
    pub(crate) files: FileStorage,
    pub(crate) pieces: Box<PieceMap>,
}

impl TorrentStatePaused {
    pub(crate) fn update_only_files(&mut self, only_files: &HashSet<usize>) -> anyhow::Result<()> {
        self.pieces
            .select_files(&self.metadata.file_infos, only_files);
        Ok(())
    }

    pub(crate) fn totals(&self) -> Totals {
        self.pieces.totals()
    }
}
