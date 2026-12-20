//! Removing a torrent, and its files if asked.

use std::{collections::HashSet, path::Path};

use anyhow::Context;
use tracing::{debug, error, info, warn};

use crate::meta::FileInfos;
use crate::storage::TorrentStorage;
use crate::torrent::TorrentState;

use super::{Session, TorrentId};

/// Deletes the torrent's files, then the folders they leave empty, deepest first.
fn delete_from_disk(infos: &FileInfos, files: &dyn TorrentStorage) {
    let mut folders = HashSet::new();
    for (index, file) in infos.iter().enumerate() {
        if file.attrs.padding {
            continue;
        }
        let name = &*file.relative_filename;
        match files.remove_file(index, name) {
            Ok(()) => debug!(?name, "deleted"),
            Err(e) => warn!(?name, "could not delete: {e:#}"),
        }
        folders.extend(name.ancestors().skip(1).filter(|p| *p != Path::new("")));
    }
    let mut folders: Vec<&Path> = folders.into_iter().collect();
    folders.sort_unstable_by_key(|p| std::cmp::Reverse(p.as_os_str().len()));
    for folder in folders {
        match files.remove_directory_if_empty(folder) {
            Ok(()) => debug!(?folder, "removed folder"),
            Err(e) => warn!(?folder, "error removing folder: {e:#}"),
        }
    }
}

impl Session {
    /// Takes a torrent off the list and forgets it, deleting its files with
    /// `delete_files`.
    pub async fn remove(&self, id: TorrentId, delete_files: bool) -> anyhow::Result<()> {
        let removed = self
            .torrents
            .write()
            .remove(&id)
            .with_context(|| format!("no torrent {id}"))?;
        if let Err(e) = removed.pause() {
            debug!(id, "error pausing the torrent before removing it: {e:#}")
        }
        if let Err(e) = self.have_store.clear(removed.info_hash()).await {
            warn!(id, "error removing the finished-pieces file: {e:#}");
        }
        if let Some(store) = &self.store
            && let Err(e) = store.delete(removed.info_hash()).await
        {
            error!(id, "error taking the torrent off the saved list: {e:#}");
        }
        info!(id, "removed torrent");
        if !delete_files {
            return Ok(());
        }

        // Every listed torrent has its metadata (a magnet link joins the list once it has
        // it), but the field can hold none: then there are no files to delete.
        let Some(metadata) = removed.metadata.load_full() else {
            warn!(id, "torrent has no metadata: no files to delete");
            return Ok(());
        };
        let files = removed.with_state_mut(|s| match s.take() {
            TorrentState::Checking(c) => c.files.take().ok(),
            TorrentState::Paused(p) => Some(p.files),
            TorrentState::Live(l) => l.pause().ok().map(|p| p.files),
            TorrentState::Error(_) => None,
        });
        let files = match files {
            Some(f) => f,
            None => removed
                .shared
                .storage_factory
                .create(removed.shared(), &metadata)
                .context("torrent removed, but its files could not be opened to delete")?,
        };
        delete_from_disk(&metadata.file_infos, &files);
        // A folder of its own goes too, once empty.
        if removed.output_folder() != self.download_folder
            && let Err(e) = files.remove_directory_if_empty(Path::new(""))
        {
            warn!(id, "error removing {:?}: {e:#}", removed.output_folder())
        }
        Ok(())
    }
}
