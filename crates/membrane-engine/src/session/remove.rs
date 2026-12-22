//! Removing a torrent, and its files if asked.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Context;
use tracing::{debug, error, info, warn};

use crate::meta::FileInfo;
use crate::storage::TorrentStorage;
use crate::torrent::TorrentState;

use super::owned::names;
use super::{Session, TorrentId};

/// How long to wait for a running check before deleting the files under it. One that only
/// waits for its turn finds the files taken away from it then.
const CHECK_ENDS: Duration = Duration::from_secs(5);

/// What removing a torrent with its files left on disk.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Removed {
    /// Files another torrent in the list uses too.
    pub shared: usize,
    /// Files by the torrent's names that aren't its own: bigger, or there before it.
    pub not_ours: usize,
    /// Files that couldn't be deleted (open in another program, no permission).
    pub failed: usize,
}

/// Deletes the torrent's files, then the folders they leave empty, deepest first. Files in
/// `shared` stay.
fn delete_from_disk(
    root: &Path,
    infos: &[FileInfo],
    renamed: &HashMap<usize, PathBuf>,
    shared: &HashSet<usize>,
    not_ours: impl Fn(&Path, u64) -> bool,
    files: &dyn TorrentStorage,
) -> Removed {
    let mut left = Removed::default();
    let mut folders = HashSet::new();
    for (index, name) in names(infos, renamed) {
        folders.extend(name.ancestors().skip(1).filter(|p| *p != Path::new("")));
        if shared.contains(&index) {
            info!(?name, "not deleted: another torrent uses it");
            left.shared += 1;
            continue;
        }
        if not_ours(&root.join(name), infos[index].len) {
            warn!(?name, "not deleted: not the torrent's file");
            left.not_ours += 1;
            continue;
        }
        match files.remove_file(index, name) {
            Ok(()) => debug!(?name, "deleted"),
            Err(e) => {
                let gone = e
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound);
                left.failed += usize::from(!gone);
                warn!(?name, "could not delete: {e:#}");
            }
        }
    }
    let mut folders: Vec<&Path> = folders.into_iter().collect();
    folders.sort_unstable_by_key(|p| std::cmp::Reverse(p.as_os_str().len()));
    for folder in folders {
        match files.remove_directory_if_empty(folder) {
            Ok(()) => debug!(?folder, "removed folder"),
            Err(e) => warn!(?folder, "error removing folder: {e:#}"),
        }
    }
    left
}

impl Session {
    /// Takes a torrent off the list and forgets it, deleting its files with
    /// `delete_files`: only its own, not those another torrent uses too.
    pub async fn remove(&self, id: TorrentId, delete_files: bool) -> anyhow::Result<Removed> {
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
            return Ok(Removed::default());
        }

        // Every listed torrent has its metadata (a magnet link joins the list once it has
        // it), but the field can hold none: then there are no files to delete.
        let Some(metadata) = removed.metadata.load_full() else {
            warn!(id, "torrent has no metadata: no files to delete");
            return Ok(Removed::default());
        };
        // A check still running would make the files again, empty, after they are deleted.
        // Paused above, it ends at its next piece.
        let end = tokio::time::Instant::now() + CHECK_ENDS;
        while removed.with_state(|s| matches!(s, TorrentState::Checking(c) if c.is_check_running()))
            && tokio::time::Instant::now() < end
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let in_the_way = self.in_the_way(&removed);
        let files = removed.with_state_mut(|s| match s.take() {
            TorrentState::Checking(c) => c.files.take().ok(),
            TorrentState::Paused(p) => Some(p.files),
            TorrentState::Live(l) => l.pause().ok().map(|p| p.files),
            TorrentState::Error(_) => None,
        });
        let files = match files {
            Some(f) => f,
            // Told the files' names, renamed ones included, without opening any.
            None => removed
                .shared
                .storage_factory
                .create(removed.shared(), &metadata)
                .and_then(|mut files| {
                    files.init_later(removed.shared(), &metadata)?;
                    Ok(files)
                })
                .context("torrent removed, but its files could not be opened to delete")?,
        };
        Ok(self.blocking.now(|| {
            let folder = removed.output_folder();
            let shared = self.shared_files(&removed);
            let renamed = removed.shared().renamed_files();
            let not_ours = |path: &Path, len: u64| {
                in_the_way.as_deref() == Some(path)
                    || std::fs::metadata(path).is_ok_and(|m| m.len() > len)
            };
            let left = delete_from_disk(
                &folder,
                &metadata.file_infos,
                &renamed,
                &shared,
                not_ours,
                &files,
            );
            // A folder of its own goes too, once empty.
            if self.has_own_folder(&removed)
                && let Err(e) = files.remove_directory_if_empty(Path::new(""))
            {
                warn!(id, "error removing {folder:?}: {e:#}")
            }
            left
        }))
    }
}
