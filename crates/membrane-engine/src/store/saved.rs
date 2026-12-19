//! What the session saves of each torrent, and the calls it makes to save it. The
//! session sees only [`SessionStore`]; [`super::TorrentStore`] is the implementation.

use std::{collections::HashMap, path::PathBuf};

use crate::meta::Id20;
use crate::meta::Magnet;
use async_trait::async_trait;
use bytes::Bytes;

use crate::{
    session::{AddTorrent, AddTorrentOptions, TorrentId},
    torrent::TorrentHandle,
};

/// Everything kept of one torrent between runs, apart from its finished pieces (those
/// are in its `.bitv` file, see `store::have`).
#[derive(Debug, Clone, PartialEq)]
pub struct SavedTorrent {
    /// Its place in the list.
    pub id: TorrentId,
    pub info_hash: Id20,
    /// The `.torrent` file; empty when it's missing or damaged, and then the torrent
    /// comes back from its info hash, like a magnet link.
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
            sequential: torrent.membrane_sequential(),
            high_priority: torrent.shared().membrane.high_priority_files(),
            max_priority: torrent.shared().membrane.max_priority_files(),
            renamed: torrent.shared().membrane_renamed_files(),
            reused: torrent.shared().membrane.reused_files(),
        }
    }

    /// How to add it back to the session.
    pub fn into_add_torrent(self) -> anyhow::Result<(AddTorrent<'static>, AddTorrentOptions)> {
        // A .torrent file names its own trackers; the saved list has the user's changes.
        // An empty saved list (older lists left them out) keeps the file's.
        let mut trackers = None;
        let add_torrent = if !self.torrent_bytes.is_empty() {
            if !self.trackers.is_empty() {
                trackers = Some(self.trackers);
            }
            AddTorrent::TorrentFileBytes(self.torrent_bytes)
        } else {
            let magnet = Magnet::from_id20(self.info_hash, self.trackers, self.only_files.clone())
                .to_string();
            AddTorrent::from_url(magnet)
        };
        let opts = AddTorrentOptions {
            paused: self.paused,
            output_folder: Some(
                self.output_folder
                    .to_str()
                    .ok_or_else(|| anyhow::anyhow!("folder name is not valid text"))?
                    .to_owned(),
            ),
            only_files: self.only_files,
            overwrite: true,
            preferred_id: Some(self.id),
            membrane_sequential: self.sequential,
            membrane_high_priority: self.high_priority,
            membrane_max_priority: self.max_priority,
            membrane_renamed: self.renamed,
            membrane_replace_trackers: trackers.is_some(),
            trackers,
            membrane_web_seeds: self.web_seeds,
            membrane_reused: self.reused,
            ..Default::default()
        };
        Ok((add_torrent, opts))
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
    async fn delete(&self, info_hash: Id20) -> anyhow::Result<()>;
    /// Every saved torrent, in list order. Ones that can't be read are left out (and
    /// logged), never the reason the session doesn't start.
    async fn load_all(&self) -> anyhow::Result<Vec<SavedTorrent>>;
}
