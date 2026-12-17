//! The Free space popover (sidebar › Free space): each drive Membrane saves to, how much of it
//! Membrane's torrents take, and whether the unfinished ones still fit.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use membrane_core::TorrentRow;

/// One drive, with what Membrane keeps there.
pub struct Drive {
    /// Where the drive starts: `D:\` on Windows, the mount point elsewhere.
    pub root: PathBuf,
    pub free: u64,
    pub total: u64,
    /// Bytes Membrane's torrents have on it.
    pub membrane: u64,
    /// Bytes the unfinished torrents on it still need.
    pub needed: u64,
    pub unfinished: usize,
}

impl Drive {
    /// Short name: `D:` on Windows, `/` or the mount point elsewhere.
    pub fn name(&self) -> String {
        let s = self.root.display().to_string();
        if cfg!(windows) {
            s.trim_end_matches('\\').to_owned()
        } else {
            s
        }
    }

    /// Almost full: what still has to come doesn't fit with some room to spare.
    pub fn low(&self) -> bool {
        let spare = (self.total / 50).max(2_000_000_000);
        self.needed > 0 && self.free < self.needed.saturating_add(spare)
    }
}

/// The drives under `save_dir` and every torrent's folder, the save folder's first.
pub fn drives(save_dir: &Path, rows: &[TorrentRow]) -> Vec<Drive> {
    let mut list: Vec<Drive> = Vec::new();
    // Folders seen already, so a thousand torrents in one folder cost one look.
    let mut seen: BTreeMap<PathBuf, Option<PathBuf>> = BTreeMap::new();
    let mut slot = |dir: &Path, list: &mut Vec<Drive>| -> Option<usize> {
        let root = seen
            .entry(dir.to_owned())
            .or_insert_with(|| root_of(dir))
            .clone()?;
        if let Some(i) = list.iter().position(|d| d.root == root) {
            return Some(i);
        }
        let (free, total) = crate::paths::disk_space(&root)?;
        list.push(Drive {
            root,
            free,
            total,
            membrane: 0,
            needed: 0,
            unfinished: 0,
        });
        Some(list.len() - 1)
    };
    slot(save_dir, &mut list);
    for r in rows {
        if r.folder.as_os_str().is_empty() {
            continue;
        }
        let dir = r.folder.parent().unwrap_or(&r.folder);
        let Some(i) = slot(dir, &mut list) else {
            continue;
        };
        let d = &mut list[i];
        d.membrane += r.done_bytes;
        if r.done_bytes < r.total_bytes {
            d.needed += r.total_bytes - r.done_bytes;
            d.unfinished += 1;
        }
    }
    list
}

/// The torrents taking the most room on disk, biggest first.
pub fn biggest(rows: &[TorrentRow], n: usize) -> Vec<&TorrentRow> {
    let mut v: Vec<&TorrentRow> = rows.iter().filter(|r| r.done_bytes > 0).collect();
    v.sort_by_key(|r| std::cmp::Reverse(r.done_bytes));
    v.truncate(n);
    v
}

/// The nearest folder that exists, for paths not made yet.
fn existing(path: &Path) -> Option<PathBuf> {
    path.ancestors().find(|p| p.exists()).map(Path::to_owned)
}

#[cfg(windows)]
fn root_of(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let path = existing(path)?;
    match path.components().next()? {
        Component::Prefix(p) => Some(PathBuf::from(format!(
            "{}\\",
            p.as_os_str().to_string_lossy()
        ))),
        _ => None,
    }
}

#[cfg(unix)]
fn root_of(path: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let path = existing(path)?;
    let dev = std::fs::metadata(&path).ok()?.dev();
    let mut root = path.clone();
    for p in path.ancestors().skip(1) {
        match std::fs::metadata(p) {
            Ok(m) if m.dev() == dev => root = p.to_owned(),
            _ => break,
        }
    }
    Some(root)
}

#[cfg(not(any(unix, windows)))]
fn root_of(path: &Path) -> Option<PathBuf> {
    existing(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drive_is_low_only_when_unfinished_torrents_do_not_fit() {
        let gb = 1_000_000_000;
        let d = |free, needed| Drive {
            root: PathBuf::from("/"),
            free,
            total: 1000 * gb,
            membrane: 0,
            needed,
            unfinished: 1,
        };
        assert!(!d(5 * gb, 0).low());
        assert!(!d(100 * gb, 18 * gb).low());
        assert!(d(25 * gb, 18 * gb).low());
    }

    #[cfg(unix)]
    #[test]
    fn the_root_of_a_missing_folder_is_found_from_what_exists() {
        let dir = std::env::temp_dir().join("membrane-space-test-none/a/b");
        assert!(root_of(&dir).is_some());
    }
}
