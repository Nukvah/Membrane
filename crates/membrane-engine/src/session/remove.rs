//! Removing a torrent, and its files if asked.

use std::{collections::HashSet, path::Path};

use super::TorrentIdOrHash;
use crate::meta::FileInfos;
use crate::storage::TorrentStorage;
use crate::torrent::TorrentState;
use anyhow::Context;
use tracing::{debug, error, info, warn};

use super::Session;

pub(super) fn remove_files_and_dirs(infos: &FileInfos, files: &dyn TorrentStorage) {
    let mut all_dirs = HashSet::new();
    for (id, fi) in infos.iter().enumerate() {
        if fi.attrs.padding {
            continue;
        }
        let mut fname = &*fi.relative_filename;
        if let Err(e) = files.remove_file(id, fname) {
            warn!(?fi.relative_filename, error=?e, "could not delete file");
        } else {
            debug!(?fi.relative_filename, "deleted the file")
        }
        while let Some(parent) = fname.parent() {
            if parent != Path::new("") {
                all_dirs.insert(parent);
            }
            fname = parent;
        }
    }

    let all_dirs = {
        let mut v = all_dirs.into_iter().collect::<Vec<_>>();
        v.sort_unstable_by_key(|p| std::cmp::Reverse(p.as_os_str().len()));
        v
    };
    for dir in all_dirs {
        if let Err(e) = files.remove_directory_if_empty(dir) {
            warn!("error removing {dir:?}: {e:#}");
        } else {
            debug!("removed {dir:?}")
        }
    }
}

impl Session {
    pub async fn delete(&self, id: TorrentIdOrHash, delete_files: bool) -> anyhow::Result<()> {
        let id = match id {
            TorrentIdOrHash::Id(id) => id,
            TorrentIdOrHash::Hash(h) => self
                .db
                .read()
                .torrents
                .values()
                .find_map(|v| {
                    if v.info_hash() == h {
                        Some(v.id())
                    } else {
                        None
                    }
                })
                .context("no such torrent in db")?,
        };
        let removed = self
            .db
            .write()
            .torrents
            .remove(&id)
            .with_context(|| format!("torrent with id {id} did not exist"))?;

        if let Err(e) = removed.pause() {
            debug!("error pausing torrent before deletion: {e:#}")
        }

        // Every torrent in the list has its metadata today (a magnet joins the list once it
        // has it), but the field can hold none: then there are no files to delete.
        let metadata = removed.metadata.load_full();

        let storage = removed
            .with_state_mut(|s| match s.take() {
                TorrentState::Checking(p) => p.files.take().ok(),
                TorrentState::Paused(p) => Some(p.files),
                TorrentState::Live(l) => l
                    .pause()
                    // inspect_err not available in 1.75
                    .map_err(|e| {
                        warn!(?id, "error pausing torrent: {e:#}");
                        e
                    })
                    .ok()
                    .map(|p| p.files),
                _ => None,
            })
            .map(Ok)
            .or_else(|| {
                metadata
                    .as_ref()
                    .map(|m| removed.shared.storage_factory.create(removed.shared(), m))
            });

        if let Err(e) = self.have_store.clear(removed.info_hash()).await {
            warn!(?id, "error removing the finished-pieces file: {e:#}");
        }
        if let Some(p) = self.persistence.as_ref() {
            if let Err(e) = p.delete(removed.info_hash()).await {
                error!(
                    ?id,
                    "error deleting torrent from persistence database: {e:#}"
                );
            } else {
                debug!(?id, "deleted torrent from persistence database")
            }
        }

        match (storage, metadata, delete_files) {
            (Some(Err(e)), _, true) => {
                return Err(e).context("torrent deleted, but could not delete files");
            }
            (Some(Ok(storage)), Some(metadata), true) => {
                debug!("will delete files");
                remove_files_and_dirs(&metadata.file_infos, &storage);
                if removed.output_folder() != self.output_folder
                    && let Err(e) = storage.remove_directory_if_empty(Path::new(""))
                {
                    warn!(?id, "error removing {:?}: {e:#}", removed.output_folder())
                }
            }
            (_, _, true) => {
                warn!(?id, "torrent has no metadata: no files to delete")
            }
            (_, _, false) => {
                debug!("not deleting files")
            }
        };

        info!(id, "deleted torrent");
        Ok(())
    }
}
