//! Which files and folders on disk are a torrent's own: removing, moving or renaming one
//! must leave alone what other torrents in the list use, and what was the user's before.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use crate::storage::OutsideChange;
use crate::torrent::{TorrentHandle, TorrentState};

use super::Session;
use super::add::own_folder;

/// A folder as the system knows it, so the same one through a link compares equal.
fn real(folder: &Path) -> PathBuf {
    std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_owned())
}

/// Paths that name the same file compare equal (Windows doesn't tell a from A).
fn key(path: PathBuf) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    } else {
        path
    }
}

/// A torrent's files under their names on disk: (index, path inside its folder). Padding is
/// left out.
pub(super) fn names<'a>(
    files: &'a [crate::meta::FileInfo],
    renamed: &'a HashMap<usize, PathBuf>,
) -> impl Iterator<Item = (usize, &'a Path)> {
    files
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.attrs.padding)
        .map(|(i, f)| {
            let name = renamed.get(&i).unwrap_or(&f.relative_filename);
            (i, name.as_path())
        })
}

impl Session {
    /// The files of `torrent` (by index) that another torrent in the list has too, at the
    /// same place on disk. Looks at the disk: call it where blocking is fine.
    pub fn shared_files(&self, torrent: &TorrentHandle) -> HashSet<usize> {
        let mut shared = HashSet::new();
        let Some(mine) = torrent.metadata.load_full() else {
            return shared;
        };
        let folder = key(real(&torrent.output_folder()));
        let renamed = torrent.shared().renamed_files();
        let mut by_path: Option<HashMap<PathBuf, usize>> = None;
        for other in self.list() {
            if other.info_hash() == torrent.info_hash() {
                continue;
            }
            let Some(theirs) = other.metadata.load_full() else {
                continue;
            };
            let at = key(real(&other.output_folder()));
            // Folders apart have no file in common.
            if !at.starts_with(&folder) && !folder.starts_with(&at) {
                continue;
            }
            let by_path = by_path.get_or_insert_with(|| {
                names(&mine.file_infos, &renamed)
                    .map(|(i, name)| (key(folder.join(name)), i))
                    .collect()
            });
            for (_, name) in names(&theirs.file_infos, &other.shared().renamed_files()) {
                shared.extend(by_path.get(&key(at.join(name))));
            }
        }
        shared
    }

    /// The file a torrent stopped at because it isn't the torrent's, though it has its name.
    pub fn in_the_way(&self, torrent: &TorrentHandle) -> Option<PathBuf> {
        torrent.with_state(|s| match s {
            TorrentState::Error(e) => match e.downcast_ref::<OutsideChange>() {
                Some(OutsideChange::InTheWay(path)) => Some(path.clone()),
                _ => None,
            },
            _ => None,
        })
    }

    /// Whether the folder a torrent's files are in was made for it (it has the torrent's
    /// name), so it goes when the files do. A folder the user picked stays, even empty.
    pub fn has_own_folder(&self, torrent: &TorrentHandle) -> bool {
        let folder = torrent.output_folder();
        folder != self.download_folder
            && torrent.metadata.load().as_ref().is_some_and(|m| {
                let own = own_folder(&m.info, torrent.shared().magnet_name.as_deref());
                own.ok()
                    .flatten()
                    .is_some_and(|own| folder.file_name().map(|n| key(n.into())) == Some(key(own)))
            })
    }
}
