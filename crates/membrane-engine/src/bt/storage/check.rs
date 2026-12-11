//! Membrane: checking a torrent's files when it starts, behind a trait so Membrane's own
//! engine does it (`SessionOptions::membrane_checker`, required).

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64},
};

use crate::bt::{
    storage::TorrentStorage,
    torrent_state::TorrentMetadata,
    type_aliases::{BF, BS},
};

/// What a check works on.
pub struct CheckContext<'a> {
    pub metadata: &'a TorrentMetadata,
    pub files: &'a dyn TorrentStorage,
    /// The torrent's folder.
    pub output_folder: &'a Path,
    /// Files the user renamed: file index → path inside `output_folder`.
    pub renamed: &'a HashMap<usize, PathBuf>,
    /// Bytes checked so far, shown as progress while the torrent is checking.
    pub checked_bytes: &'a AtomicU64,
    /// Set when the torrent is paused: a full check stops with [`CheckPaused`].
    pub pause_requested: &'a AtomicBool,
}

/// The error a full check stops with when the torrent is paused during it.
#[derive(Debug, thiserror::Error)]
#[error("initial check paused")]
pub struct CheckPaused;

/// Checks the files of a torrent as it starts. All methods block; they run on a
/// blocking thread.
pub trait TorrentChecker: Send + Sync {
    /// The saved progress says `have` pieces are done. Fail ("files missing: …") when a
    /// file holding any of them is gone or empty, instead of quietly downloading it again.
    fn ensure_files_present(&self, cx: &CheckContext<'_>, have: &BS) -> anyhow::Result<()>;

    /// Hash a sample of the `have` pieces. False if any of them is wrong, and the saved
    /// progress can't be trusted.
    fn spot_check(&self, cx: &CheckContext<'_>, have: &BS) -> bool;

    /// Hash every piece; the pieces that are complete and correct.
    fn full_check(&self, cx: &CheckContext<'_>) -> anyhow::Result<BF>;
}
