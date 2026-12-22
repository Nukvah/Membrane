//! Membrane's torrent store: what the session keeps of each torrent between
//! runs, in the state folder.
//!
//! - `torrents.json`: the list, in list order. Each torrent's folder, the files to
//!   download, paused or not, trackers, download order, high-priority files and renamed
//!   files.
//! - `<info hash>.torrent`: each torrent's `.torrent` file.
//! - `<info hash>.bitv`: its finished pieces ([`have`]).
//!
//! A state folder from an older Membrane (`session.json`, `renames.txt`, `priorities.txt`,
//! `sequential.txt`) is read once, moved into `torrents.json` and deleted ([`migrate`]).
//!
//! Every write goes to a temporary file that is synced before it replaces the old one,
//! so a power cut leaves either the old or the new copy, never a cut-off one. The list as it
//! was at the last start stays beside it as `torrents.json.bak`, for a disk that damages it.

pub mod have;
mod migrate;
mod saved;

pub use saved::{SavedTorrent, SessionStore};

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

use crate::meta::Id20;
use anyhow::Context;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

/// The list file's name in the state folder.
pub const LIST_FILE: &str = "torrents.json";
/// The format of `torrents.json` this code writes.
const VERSION: u32 = 1;

/// `torrents.json`.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
struct ListFile {
    version: u32,
    torrents: Vec<Entry>,
}

/// One torrent in `torrents.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct Entry {
    id: usize,
    info_hash: String,
    folder: PathBuf,
    /// Files to download (by index); absent for all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    files: Option<Vec<usize>>,
    #[serde(default)]
    paused: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    trackers: Vec<String>,
    /// Web seeds (BEP 19) as the user left them; absent in lists from before they could be
    /// changed, and then the torrent's own are used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    web_seeds: Option<Vec<String>>,
    /// BEP 17 web seeds, kept with `web_seeds`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    http_seeds: Vec<String>,
    /// Download pieces in order.
    #[serde(default, skip_serializing_if = "is_false")]
    sequential: bool,
    /// Files fetched before all others, in this order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    high_priority: Vec<usize>,
    /// Files fetched before anything else (Max).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    max_priority: Vec<usize>,
    /// Renamed files: file index → path inside `folder`, `/` between folders on every
    /// system.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    renamed: BTreeMap<usize, String>,
    /// Files taken from another torrent when it was added: index → that torrent's name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    reused: BTreeMap<usize, String>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Entry {
    fn of(t: &SavedTorrent) -> Self {
        Self {
            id: t.id,
            info_hash: t.info_hash.as_string(),
            folder: t.output_folder.clone(),
            files: t.only_files.clone(),
            paused: t.paused,
            trackers: t.trackers.clone(),
            web_seeds: t.web_seeds.as_ref().map(|w| {
                w.iter()
                    .filter(|s| s.kind == crate::webseed::WebSeedKind::Files)
                    .map(|s| s.url.to_string())
                    .collect()
            }),
            http_seeds: t
                .web_seeds
                .iter()
                .flatten()
                .filter(|s| s.kind == crate::webseed::WebSeedKind::Pieces)
                .map(|s| s.url.to_string())
                .collect(),
            sequential: t.sequential,
            high_priority: t.high_priority.clone(),
            max_priority: t.max_priority.clone(),
            renamed: t.renamed.iter().map(|(&i, p)| (i, slash_path(p))).collect(),
            reused: t.reused.iter().map(|(&i, n)| (i, n.clone())).collect(),
        }
    }

    fn into_saved(self, info_hash: Id20, torrent_bytes: bytes::Bytes) -> SavedTorrent {
        SavedTorrent {
            id: self.id,
            info_hash,
            torrent_bytes,
            trackers: self.trackers,
            web_seeds: self.web_seeds.map(|w| {
                crate::webseed::collect::<&[u8]>(
                    &[],
                    &self
                        .http_seeds
                        .iter()
                        .map(|s| s.as_bytes())
                        .collect::<Vec<_>>(),
                    &w,
                )
            }),
            output_folder: self.folder,
            only_files: self.files,
            paused: self.paused,
            sequential: self.sequential,
            high_priority: self.high_priority,
            max_priority: self.max_priority,
            renamed: self
                .renamed
                .into_iter()
                .filter(|(_, p)| !p.is_empty())
                .map(|(i, p)| (i, p.split('/').collect()))
                .collect(),
            reused: self.reused.into_iter().collect(),
        }
    }
}

/// A path inside a torrent with `/` between its parts, whatever the system.
fn slash_path(p: &Path) -> String {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// The list in memory.
struct List {
    entries: HashMap<Id20, Entry>,
    /// It has a change that isn't on disk: the last write failed (a full disk).
    unsaved: bool,
}

/// Membrane's torrent store. Give it to the session as `SessionOptions::store`.
pub struct TorrentStore {
    folder: PathBuf,
    /// The list, by info hash. Held while it is written, so writes land in order.
    list: tokio::sync::Mutex<List>,
    next_id: AtomicUsize,
}

impl std::fmt::Debug for TorrentStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "torrent store in {:?}", self.folder)
    }
}

impl TorrentStore {
    /// Open the store in `folder`, creating the folder if needed. Moves an older
    /// `session.json` (and the files beside it) over on the first start. A damaged
    /// `torrents.json` is put aside as `torrents.json.damaged`: the list keeps the torrents
    /// that still read, or else is the one of the start before.
    pub fn open(folder: impl Into<PathBuf>) -> anyhow::Result<Self> {
        let folder = folder.into();
        std::fs::create_dir_all(&folder)
            .with_context(|| format!("couldn't create the state folder {folder:?}"))?;
        let file = folder.join(LIST_FILE);

        let entries = match std::fs::read(&file) {
            Ok(bytes) => {
                let bak = folder.join(format!("{LIST_FILE}.bak"));
                match serde_json::from_slice::<ListFile>(&bytes) {
                    Ok(list) => {
                        if !std::fs::read(&bak).is_ok_and(|b| b == bytes)
                            && let Err(e) = write_synced(&bak, &bytes)
                        {
                            warn!("error keeping a copy of the torrent list: {e:#}");
                        }
                        list.torrents
                    }
                    Err(e) => {
                        let aside = folder.join(format!("{LIST_FILE}.damaged"));
                        std::fs::rename(&file, &aside)
                            .with_context(|| format!("error moving {file:?} aside"))?;
                        let entries = readable_entries(&bytes)
                            .or_else(|| readable_entries(&std::fs::read(&bak).ok()?))
                            .unwrap_or_default();
                        warn!(error = %e, ?aside, torrents = entries.len(), "the torrent list is damaged; carrying on with what still reads");
                        write_synced(&file, &list_bytes(entries.iter())?)?;
                        entries
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let old = migrate::read_old(&folder);
                if let Some(entries) = &old {
                    write_synced(&file, &list_bytes(entries.iter())?)?;
                    migrate::delete_old(&folder);
                }
                old.unwrap_or_default()
            }
            Err(e) => return Err(e).with_context(|| format!("error reading {file:?}")),
        };

        let mut list = HashMap::new();
        for e in entries {
            match e.info_hash.parse::<Id20>() {
                Ok(h) => {
                    list.insert(h, e);
                }
                Err(_) => warn!(
                    info_hash = e.info_hash,
                    "skipping a saved torrent with a bad info hash"
                ),
            }
        }
        let next_id = list.values().map(|e| e.id + 1).max().unwrap_or(0);
        Ok(Self {
            folder,
            list: tokio::sync::Mutex::new(List {
                entries: list,
                unsaved: false,
            }),
            next_id: AtomicUsize::new(next_id),
        })
    }

    fn torrent_file(&self, info_hash: &Id20) -> PathBuf {
        self.folder.join(format!("{info_hash:?}.torrent"))
    }

    /// Write the list. Called with the lock held.
    async fn flush(&self, list: &mut List) -> anyhow::Result<()> {
        list.unsaved = true;
        let bytes = list_bytes(list.entries.values())?;
        let file = self.folder.join(LIST_FILE);
        tokio::task::spawn_blocking(move || write_synced(&file, &bytes)).await??;
        list.unsaved = false;
        Ok(())
    }

    /// The `.torrent` file of a saved torrent, if it is there and reads as one.
    async fn read_torrent_file(&self, info_hash: &Id20) -> bytes::Bytes {
        let file = self.torrent_file(info_hash);
        let read = {
            let file = file.clone();
            tokio::task::spawn_blocking(move || map_or_read(&file))
                .await
                .unwrap_or_else(|e| Err(std::io::Error::other(e)))
        };
        match read {
            Ok(bytes) => {
                match crate::meta::torrent_from_bytes(&bytes) {
                    Ok(_) => bytes,
                    Err(e) => {
                        // Without it the torrent comes back from its info hash, like a magnet.
                        warn!(error = ?e, ?file, "the torrent file is damaged");
                        Default::default()
                    }
                }
            }
            Err(e) => {
                warn!(error = ?e, ?file, "error reading the torrent file");
                Default::default()
            }
        }
    }
}

/// Files smaller than this are read: mapping them saves nothing worth a mapping.
const MAP_AT: u64 = 64 * 1024;

/// A saved `.torrent` file's bytes, mapped from disk if it is big.
///
/// A torrent of many pieces is mostly piece hashes (20 bytes each: 9 MB for 456,000 pieces),
/// which a paused or seeding torrent rarely reads. Mapped, they stay on disk until read, and
/// even then the system can drop those pages again: they never count as the app's own
/// memory. Opened so the file can still be deleted or renamed while mapped (removing the
/// torrent deletes it); nothing in Membrane writes into a saved `.torrent` file in place.
fn map_or_read(path: &Path) -> std::io::Result<bytes::Bytes> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
        options.share_mode(0x1 | 0x2 | 0x4);
    }
    let file = options.open(path)?;
    let len = file.metadata()?.len();
    if len < MAP_AT {
        return std::fs::read(path).map(bytes::Bytes::from);
    }
    // SAFETY: the map is read-only and only Membrane writes saved .torrent files, by writing
    // a new file and renaming it over the old one, which leaves a mapped old file intact.
    match unsafe { memmap2::Mmap::map(&file) } {
        Ok(map) => Ok(bytes::Bytes::from_owner(map)),
        Err(e) => {
            debug!(error = ?e, ?path, "can't map, reading instead");
            std::fs::read(path).map(bytes::Bytes::from)
        }
    }
}

/// The torrents that still read in a damaged list; `None` if it isn't a list at all.
fn readable_entries(bytes: &[u8]) -> Option<Vec<Entry>> {
    let list: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let torrents = list.get("torrents")?.as_array()?;
    Some(
        torrents
            .iter()
            .filter_map(|t| Entry::deserialize(t).ok())
            .collect(),
    )
}

/// The list as `torrents.json` holds it, in list order.
fn list_bytes<'a>(entries: impl Iterator<Item = &'a Entry>) -> anyhow::Result<Vec<u8>> {
    let mut torrents: Vec<Entry> = entries.cloned().collect();
    torrents.sort_by_key(|e| e.id);
    let mut bytes = serde_json::to_vec_pretty(&ListFile {
        version: VERSION,
        torrents,
    })?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// Write `bytes` to `path` through a synced temporary file and a rename.
fn write_synced(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write;
    let mut tmp_name = path.as_os_str().to_owned();
    tmp_name.push(".tmp");
    let tmp = PathBuf::from(tmp_name);
    let mut f = std::fs::File::create(&tmp).with_context(|| format!("error opening {tmp:?}"))?;
    f.write_all(bytes)
        .and_then(|()| f.sync_all())
        .with_context(|| format!("error writing {tmp:?}"))?;
    drop(f);
    std::fs::rename(&tmp, path).with_context(|| format!("error renaming {tmp:?} to {path:?}"))
}

#[async_trait]
impl SessionStore for TorrentStore {
    async fn next_id(&self) -> anyhow::Result<usize> {
        Ok(self.next_id.fetch_add(1, Ordering::Relaxed))
    }

    async fn store(&self, torrent: SavedTorrent) -> anyhow::Result<()> {
        // A torrent restored at start is already saved just like this: writing its
        // .torrent file and the whole list again (each synced to disk) once per torrent
        // made a start with a few hundred torrents take seconds on Windows.
        let entry = Entry::of(&torrent);
        if self.list.lock().await.entries.get(&torrent.info_hash) == Some(&entry)
            && (torrent.torrent_bytes.is_empty()
                || tokio::fs::read(self.torrent_file(&torrent.info_hash))
                    .await
                    .is_ok_and(|b| b == torrent.torrent_bytes))
        {
            self.next_id.fetch_max(torrent.id + 1, Ordering::Relaxed);
            return Ok(());
        }
        if !torrent.torrent_bytes.is_empty() {
            let file = self.torrent_file(&torrent.info_hash);
            let bytes = torrent.torrent_bytes.clone();
            if let Err(e) = tokio::task::spawn_blocking(move || write_synced(&file, &bytes)).await?
            {
                warn!(error = ?e, "error writing the torrent file");
            }
        }
        // An id handed in from outside (a restored torrent) is never handed out again.
        self.next_id.fetch_max(torrent.id + 1, Ordering::Relaxed);
        let mut list = self.list.lock().await;
        let before = list.entries.insert(torrent.info_hash, entry);
        let saved = self.flush(&mut list).await;
        // The caller gives up a new torrent that can't be saved: a later write mustn't list it.
        if saved.is_err() && before.is_none() {
            list.entries.remove(&torrent.info_hash);
        }
        saved
    }

    async fn update(&self, torrent: SavedTorrent) -> anyhow::Result<()> {
        let mut list = self.list.lock().await;
        let entry = Entry::of(&torrent);
        let unsaved = list.unsaved;
        match list.entries.get_mut(&torrent.info_hash) {
            // A change to a torrent removed meanwhile (a tracker added as it went, say)
            // must not bring it back.
            None => {
                debug!(info_hash = ?torrent.info_hash, "not saving a torrent that was removed");
                return Ok(());
            }
            Some(e) if *e == entry && !unsaved => return Ok(()),
            Some(e) => *e = entry,
        }
        self.flush(&mut list).await
    }

    async fn finish(&self) -> anyhow::Result<()> {
        let mut list = self.list.lock().await;
        match list.unsaved {
            true => self.flush(&mut list).await,
            false => Ok(()),
        }
    }

    async fn delete(&self, info_hash: Id20) -> anyhow::Result<()> {
        let mut list = self.list.lock().await;
        if list.entries.remove(&info_hash).is_none() {
            anyhow::bail!("no saved torrent {info_hash:?}");
        }
        self.flush(&mut list).await?;
        drop(list);
        let file = self.torrent_file(&info_hash);
        if let Err(e) = tokio::fs::remove_file(&file).await
            && e.kind() != std::io::ErrorKind::NotFound
        {
            warn!(error = ?e, ?file, "error removing the torrent file");
        }
        Ok(())
    }

    async fn saved(&self) -> Vec<Id20> {
        let list = self.list.lock().await;
        let mut ids: Vec<(usize, Id20)> = list.entries.iter().map(|(h, e)| (e.id, *h)).collect();
        ids.sort_unstable_by_key(|(id, _)| *id);
        ids.into_iter().map(|(_, h)| h).collect()
    }

    async fn load(&self, info_hash: Id20) -> Option<SavedTorrent> {
        let entry = self.list.lock().await.entries.get(&info_hash)?.clone();
        let bytes = self.read_torrent_file(&info_hash).await;
        Some(entry.into_saved(info_hash, bytes))
    }
}

#[cfg(test)]
mod tests;
