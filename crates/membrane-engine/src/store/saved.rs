//! What the session saves of each torrent, and the calls it makes to save it. The
//! session sees only [`SessionStore`]; [`super::TorrentStore`] is the implementation.

use std::{collections::HashMap, path::PathBuf};

use crate::meta::Id20;
use crate::meta::Magnet;
use async_trait::async_trait;
use bytes::Bytes;
use tracing::warn;

use crate::{
    session::{AddFrom, AddOptions, Restored, TorrentId},
    torrent::TorrentHandle,
};

/// Everything kept of one torrent between runs, apart from its finished pieces (those
/// are in its `.bitv` file, see `store::have`).
#[derive(Debug, Clone, PartialEq)]
pub struct SavedTorrent {
    /// Its place in the list.
    pub id: TorrentId,
    pub info_hash: Id20,
    /// The `.torrent` file; when it's missing (empty) or damaged, the torrent comes back from
    /// its info hash, like a magnet link.
    pub torrent_bytes: Bytes,
    pub trackers: Vec<String>,
    /// Its web seeds as the user left them; `None` in lists saved before they could be
    /// changed (the torrent's own are used).
    pub web_seeds: Option<Vec<crate::webseed::WebSeed>>,
    pub output_folder: PathBuf,
    /// Files to download; `None` for all.
    pub only_files: Option<Vec<usize>>,
    pub paused: bool,
    /// Download pieces in order.
    pub sequential: bool,
    /// Files fetched before all others, in this order.
    pub high_priority: Vec<usize>,
    /// Files fetched before anything else: the rest wait while one is unfinished.
    pub max_priority: Vec<usize>,
    /// Files the user renamed: file index → path inside `output_folder`.
    pub renamed: HashMap<usize, PathBuf>,
    /// Files taken from another torrent when it was added: index → that torrent's name.
    pub reused: HashMap<usize, String>,
}

impl SavedTorrent {
    /// What to save of a torrent in the session now.
    pub fn of(torrent: &TorrentHandle) -> Self {
        Self {
            id: torrent.id(),
            info_hash: torrent.info_hash(),
            torrent_bytes: torrent
                .metadata
                .load()
                .as_ref()
                .map(|m| m.torrent_bytes.clone())
                .unwrap_or_default(),
            trackers: {
                let mut t: Vec<String> = torrent
                    .shared()
                    .trackers
                    .read()
                    .iter()
                    .map(|u| u.to_string())
                    .collect();
                t.sort();
                t
            },
            web_seeds: Some(
                torrent
                    .shared()
                    .web_seeds
                    .read()
                    .iter()
                    .filter(|w| !w.removed())
                    .map(|w| w.seed.clone())
                    .collect(),
            ),
            output_folder: torrent.output_folder(),
            only_files: torrent.only_files(),
            paused: torrent.is_paused(),
            sequential: torrent.sequential(),
            high_priority: torrent.shared().kept.high_priority_files(),
            max_priority: torrent.shared().kept.max_priority_files(),
            renamed: torrent.shared().renamed_files(),
            reused: torrent.shared().kept.reused_files(),
        }
    }

    /// How to add it back to the session.
    pub fn into_add(self) -> (AddFrom, AddOptions) {
        // A .torrent file names its own trackers; the saved list has the user's changes.
        // An empty saved list (older lists left them out) keeps the file's. Without the
        // file, the torrent comes back as a magnet link with the saved trackers in it.
        let bytes = self.torrent_bytes;
        let read = match bytes.is_empty() {
            true => None,
            false => crate::meta::torrent_from_bytes(&bytes)
                .inspect_err(|e| warn!(info_hash = ?self.info_hash, "damaged .torrent file: {e:#}"))
                .ok(),
        };
        let (from, trackers) = match read {
            Some(file) => {
                let trackers = (!self.trackers.is_empty()).then_some(self.trackers);
                (AddFrom::Read(Box::new(file), bytes), trackers)
            }
            None => {
                let only = self.only_files.clone();
                let magnet = Magnet::from_id20(self.info_hash, self.trackers, only);
                (AddFrom::Link(magnet.to_string()), None)
            }
        };
        let opts = AddOptions {
            paused: self.paused,
            folder: Some(self.output_folder),
            only_files: self.only_files,
            overwrite: true,
            sequential: self.sequential,
            high_priority: self.high_priority,
            max_priority: self.max_priority,
            renamed: self.renamed,
            restored: Some(Restored {
                id: self.id,
                trackers,
                web_seeds: self.web_seeds,
                reused: self.reused,
            }),
            ..Default::default()
        };
        (from, opts)
    }
}

/// Saves the session's torrents.
#[async_trait]
pub trait SessionStore: core::fmt::Debug + Send + Sync {
    /// A list id no saved torrent has, and not handed out before.
    async fn next_id(&self) -> anyhow::Result<TorrentId>;
    /// Save a torrent, its `.torrent` file included. A new torrent, or one whose
    /// details just arrived from peers.
    async fn store(&self, torrent: SavedTorrent) -> anyhow::Result<()>;
    /// Save a change to a torrent that is already saved. Ignored for one that isn't
    /// (removed meanwhile).
    async fn update(&self, torrent: SavedTorrent) -> anyhow::Result<()>;
    /// The session stops: writes what an earlier call couldn't.
    async fn finish(&self) -> anyhow::Result<()> {
        Ok(())
    }
    async fn delete(&self, info_hash: Id20) -> anyhow::Result<()>;
    /// The info hash of every saved torrent, in list order.
    async fn saved(&self) -> Vec<Id20>;
    /// Reads a saved torrent; `None` if it was removed meanwhile.
    async fn load(&self, info_hash: Id20) -> Option<SavedTorrent>;
    /// Every saved torrent, in list order.
    async fn load_all(&self) -> Vec<SavedTorrent> {
        let mut all = Vec::new();
        for h in self.saved().await {
            all.extend(self.load(h).await);
        }
        all
    }
}
