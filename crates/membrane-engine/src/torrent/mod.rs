//! One torrent: what never changes about it ([`TorrentShared`]), its file list
//! ([`TorrentMetadata`]) and the state it is in ([`TorrentState`]).
//!
//! A torrent goes Checking → Paused → Live, Live → Paused when paused, and to Error from
//! Checking or Live. Starting an errored torrent checks it again. `start.rs` moves it
//! between states; `check.rs` checks the files on disk; `live/` runs a started torrent.

pub mod check;
pub(crate) mod file_ops;
pub mod info;
pub mod live;
pub mod paused;
mod start;

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::Duration;

use anyhow::{Context, bail};
use arc_swap::ArcSwapOption;
use bytes::Bytes;
use parking_lot::RwLock;
use tokio::sync::Notify;

use crate::meta::{FileInfo, FileInfos, Id20, Lengths, PieceLayers, TorrentInfo};
use crate::net::connect::Dialer;
use crate::session::Session;
use crate::session::TorrentId;
use crate::storage::{BoxStorageFactory, FileClaim, TorrentStorage};
use crate::tasks::Blocking;
use crate::torrent::info::{Kept, PeerSource, SwarmDetail};
use crate::traffic::LimitsConfig;

pub use check::{CheckKind, CheckingTorrent};

/// Peer addresses as trackers, DHT and the user find them.
pub type PeerStream = futures::stream::BoxStream<'static, SocketAddr>;
/// A torrent's files on disk.
pub(crate) type FileStorage = Box<dyn crate::storage::TorrentStorage>;
pub use live::LiveTorrent;
pub use live::stats::{TorrentStats, TorrentStatsState};
pub use paused::PausedTorrent;

/// What a torrent is doing now.
pub enum TorrentState {
    /// Checking its files against the piece hashes.
    Checking(Arc<CheckingTorrent>),
    /// Checked, files known, not talking to peers.
    Paused(PausedTorrent),
    /// Downloading or seeding.
    Live(Arc<LiveTorrent>),
    /// Stopped by an error; starting it checks it again.
    Error(anyhow::Error),
}

impl TorrentState {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Checking(_) => "checking",
            Self::Paused(_) => "paused",
            Self::Live(_) => "live",
            Self::Error(_) => "error",
        }
    }

    /// Takes the state out to move it on, leaving an error in its place in case the move
    /// doesn't finish.
    pub(crate) fn take(&mut self) -> Self {
        std::mem::replace(
            self,
            Self::Error(anyhow::anyhow!("the torrent stopped while changing state")),
        )
    }
}

/// The state and what the user last asked of the torrent, behind one lock.
pub(crate) struct Control {
    /// Whether the user wants it paused. A check still runs while this is set; it only
    /// decides where the torrent goes once the check ends.
    pub(crate) paused: bool,
    pub(crate) state: TorrentState,
    /// The files to download (indexes), `None` for all.
    pub(crate) only_files: Option<Vec<usize>>,
}

/// Per-torrent settings given when adding it.
#[derive(Default)]
pub(crate) struct TorrentOptions {
    pub allow_overwrite: bool,
    pub initial_peers: Vec<SocketAddr>,
    pub peer_limit: Option<usize>,
}

/// The torrent's info dictionary, with its file list worked out once.
pub struct TorrentMetadata {
    pub info: TorrentInfo,
    /// The whole .torrent file.
    pub torrent_bytes: Bytes,
    pub file_infos: FileInfos,
}

impl TorrentMetadata {
    pub(crate) fn new(info: TorrentInfo, torrent_bytes: Bytes) -> anyhow::Result<Self> {
        // A v2-only torrent without all its piece layers gets them from peers before it
        // starts (see `exchange::layers`).
        if info.is_v2() {
            info.attach_piece_layers(PieceLayers::from_torrent(&torrent_bytes, &info)?);
        }
        let file_infos = info
            .iter_file_details_ext()
            .map(|fd| FileInfo {
                relative_filename: {
                    // Built a part at a time, so it has room to spare; kept for every file.
                    let mut p = fd.details.filename.to_pathbuf();
                    p.shrink_to_fit();
                    p
                },
                offset_in_torrent: fd.offset,
                piece_range: fd.pieces,
                len: fd.details.len,
                attrs: fd.details.attrs(),
            })
            .collect();
        Ok(Self {
            info,
            torrent_bytes,
            file_infos,
        })
    }

    pub fn lengths(&self) -> &Lengths {
        self.info.lengths()
    }

    /// Whether every byte of `range` (in the torrent) belongs to a padding file.
    pub fn is_padding(&self, range: std::ops::Range<u64>) -> bool {
        let files = &self.file_infos;
        let first = files.partition_point(|f| f.offset_in_torrent + f.len <= range.start);
        let mut at = range.start;
        for f in &files[first..] {
            if at >= range.end {
                break;
            }
            if f.len == 0 {
                continue;
            }
            if !f.attrs.padding {
                return false;
            }
            at = f.offset_in_torrent + f.len;
        }
        at >= range.end
    }
}

/// What every state of a torrent shares. Kept apart from [`Torrent`] so the states can
/// hold it without holding the torrent that holds them.
pub struct TorrentShared {
    pub id: TorrentId,
    pub info_hash: Id20,
    /// A hybrid torrent's v2 info hash cut to 20 bytes: it is also announced under it, and
    /// peers that know it by that one connect with it (BEP 52).
    pub info_hash_v2: Option<Id20>,
    pub(crate) blocking: Blocking,
    /// Behind a lock so trackers can be added while it runs.
    pub trackers: RwLock<HashSet<url::Url>>,
    /// Web seeds (BEP 19 and 17), in the order the torrent and the magnet link named them.
    pub web_seeds: RwLock<Vec<std::sync::Arc<crate::webseed::WebSeedEntry>>>,
    pub peer_id: Id20,
    /// Tracker status, peer sources, file priorities, speed caps.
    pub kept: Arc<Kept>,
    pub span: tracing::Span,
    pub(crate) options: TorrentOptions,
    /// Where the files are; Move changes it in place.
    pub(crate) output_folder: RwLock<PathBuf>,
    pub(crate) dialer: Arc<Dialer>,
    pub(crate) storage_factory: BoxStorageFactory,
    pub(crate) session: Weak<Session>,
    /// The magnet link's "dn", shown until the metadata names the torrent.
    pub(crate) magnet_name: Option<String>,
    pub(crate) client_name_and_version: String,
}

impl TorrentShared {
    pub(crate) fn client_name_and_version(&self) -> &str {
        &self.client_name_and_version
    }

    /// The folder the torrent's files go in, for storages outside this crate.
    pub fn output_folder(&self) -> PathBuf {
        self.output_folder.read().clone()
    }

    /// Whether a storage may open files that already exist.
    pub fn allow_overwrite(&self) -> bool {
        self.options.allow_overwrite
    }

    /// Files the user renamed (file index → path inside `output_folder`).
    pub fn renamed_files(&self) -> HashMap<usize, PathBuf> {
        self.kept.renamed.lock().clone()
    }
}

/// A torrent in the session's list.
pub struct Torrent {
    pub shared: Arc<TorrentShared>,
    pub metadata: ArcSwapOption<TorrentMetadata>,
    /// Woken on every state change.
    pub(crate) state_changed: Notify,
    pub(crate) control: RwLock<Control>,
}

pub type TorrentHandle = Arc<Torrent>;

impl Torrent {
    /// A torrent that starts by checking its files; [`Torrent::start`] runs the check.
    pub(crate) fn new(
        shared: Arc<TorrentShared>,
        metadata: Arc<TorrentMetadata>,
        checking: CheckingTorrent,
        paused: bool,
        only_files: Option<Vec<usize>>,
    ) -> TorrentHandle {
        Arc::new(Self {
            shared,
            metadata: ArcSwapOption::new(Some(metadata)),
            state_changed: Notify::new(),
            control: RwLock::new(Control {
                paused,
                state: TorrentState::Checking(Arc::new(checking)),
                only_files,
            }),
        })
    }

    pub fn id(&self) -> TorrentId {
        self.shared.id
    }

    pub fn info_hash(&self) -> Id20 {
        self.shared.info_hash
    }

    /// Known by this info hash: its own, or a hybrid's v2 one.
    pub fn has_info_hash(&self, h: Id20) -> bool {
        self.shared.info_hash == h || self.shared.info_hash_v2 == Some(h)
    }

    pub fn shared(&self) -> &TorrentShared {
        &self.shared
    }

    pub fn name(&self) -> Option<String> {
        self.metadata
            .load()
            .as_ref()
            .and_then(|m| m.info.name().map(|n| n.into_owned()))
            .or_else(|| self.shared.magnet_name.clone())
    }

    /// The folder this torrent's files are written under.
    pub fn output_folder(&self) -> PathBuf {
        self.shared.output_folder()
    }

    pub fn with_metadata<R>(
        &self,
        f: impl FnOnce(&Arc<TorrentMetadata>) -> R,
    ) -> anyhow::Result<R> {
        let m = self.metadata.load();
        Ok(f(m.as_ref().context("torrent is not resolved")?))
    }

    pub fn only_files(&self) -> Option<Vec<usize>> {
        self.control.read().only_files.clone()
    }

    pub fn is_paused(&self) -> bool {
        self.control.read().paused
    }

    pub fn with_state<R>(&self, f: impl FnOnce(&TorrentState) -> R) -> R {
        f(&self.control.read().state)
    }

    pub(crate) fn with_state_mut<R>(&self, f: impl FnOnce(&mut TorrentState) -> R) -> R {
        f(&mut self.control.write().state)
    }

    /// Replaces the state and wakes whoever waits for a change.
    pub(crate) fn set_state(&self, state: TorrentState) {
        self.control.write().state = state;
        self.state_changed.notify_waiters();
    }

    pub fn live(&self) -> Option<Arc<LiveTorrent>> {
        match &self.control.read().state {
            TorrentState::Live(live) => Some(live.clone()),
            _ => None,
        }
    }

    /// Pieces grid, peers and peer sources of a live torrent.
    pub fn detail(&self, cells: usize, with_peers: bool) -> Option<SwarmDetail> {
        self.live().map(|l| l.detail(cells, with_peers))
    }

    /// Every piece of a live torrent, for the piece map.
    pub fn piece_map(&self) -> Option<Vec<crate::torrent::info::SwarmPiece>> {
        self.live().map(|l| l.piece_map())
    }

    /// Download these files before all others, in this order. Saved with the torrent.
    pub fn set_high_priority_files(&self, files: Vec<usize>) {
        *self.shared.kept.high_priority_files.lock() = files;
        self.push_file_order();
    }

    /// Download these files before anything else: while one of them is unfinished, no
    /// other file's pieces are asked for. Saved with the torrent.
    pub fn set_max_priority_files(&self, files: Vec<usize>) {
        *self.shared.kept.max_priority_files.lock() = files;
        self.push_file_order();
    }

    fn push_file_order(&self) {
        if let Some(live) = self.live() {
            let m = &self.shared.kept;
            live.set_file_order(&m.max_priority_files(), &m.high_priority_files());
        }
    }

    /// Download each file from its start, so a video can be watched while it downloads.
    /// Saved with the torrent.
    pub fn set_sequential(&self, on: bool) {
        self.shared.kept.sequential.store(on, Ordering::Relaxed);
    }

    pub fn sequential(&self) -> bool {
        self.shared.kept.sequential()
    }

    /// This torrent's own speed caps; the session's apply on top. Not saved.
    pub fn set_limits(&self, config: LimitsConfig) {
        self.shared.kept.traffic.set_limits(config);
    }

    /// Ask every tracker for peers now.
    pub fn reannounce(&self) {
        self.shared.kept.tracker_report.reannounce();
    }

    /// Ask one tracker for peers now.
    pub fn reannounce_tracker(&self, url: &str) {
        self.shared.kept.tracker_report.reannounce_one(url);
    }

    /// Hand peer addresses to a live torrent (a restored torrent has no `initial_peers`).
    pub fn add_peers(&self, addrs: &[SocketAddr]) {
        if let Some(live) = self.live() {
            for addr in addrs {
                let _ = live.add_peer_if_not_seen(*addr, PeerSource::Other);
            }
        }
    }

    /// Write the finished-pieces file soon, so a quit right after keeps recent progress.
    pub fn flush_have_pieces(&self) {
        if let Some(live) = self.live() {
            live.flush_bitv();
        }
    }

    /// The live torrent, waiting up to `limit` for a check to end.
    pub(crate) async fn live_wait_initializing(&self, limit: Duration) -> Option<Arc<LiveTorrent>> {
        tokio::time::timeout(limit, self.wait_checked())
            .await
            .ok()?
            .ok()?;
        self.live()
    }

    /// Waits until the torrent is no longer checking; fails if it ends in an error.
    async fn wait_checked(&self) -> anyhow::Result<()> {
        loop {
            let changed = self.state_changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            match &self.control.read().state {
                TorrentState::Checking(_) => {}
                TorrentState::Error(e) => bail!("{e:?}"),
                _ => return Ok(()),
            }
            changed.await;
        }
    }

    /// Pause a live or checking torrent. A check goes on paused at its next piece.
    pub(crate) fn pause(&self) -> anyhow::Result<()> {
        let mut g = self.control.write();
        match &g.state {
            TorrentState::Live(live) => {
                let paused = live.pause()?;
                g.state = TorrentState::Paused(paused);
            }
            TorrentState::Checking(check) => check.request_pause(),
            TorrentState::Paused(_) => bail!("torrent is already paused"),
            TorrentState::Error(_) => bail!("can't pause torrent in error state"),
        }
        g.paused = true;
        self.state_changed.notify_waiters();
        Ok(())
    }

    /// Stop a torrent because of `error` (a write failed, a file vanished).
    fn stop_with_error(&self, error: anyhow::Error) {
        let mut g = self.control.write();
        if let TorrentState::Live(live) = &g.state
            && let Err(e) = live.pause()
        {
            tracing::warn!(id = self.shared.id, "error pausing a failed torrent: {e:#}");
        }
        g.state = TorrentState::Error(error);
        self.state_changed.notify_waiters();
    }

    /// Turn a paused or failed torrent into one that checks every piece from scratch
    /// when started.
    pub(crate) fn reset_to_checking(&self) -> anyhow::Result<()> {
        let metadata = self.metadata.load_full().context("no file list yet")?;
        let mut g = self.control.write();
        if !matches!(g.state, TorrentState::Paused(_) | TorrentState::Error(_)) {
            bail!("it is already being checked");
        }
        // Freshly opened storage, which also recreates files another program deleted
        // (a paused torrent's storage only reopens existing ones).
        let files = self
            .shared
            .storage_factory
            .create_and_init(self.shared(), &metadata)?;
        g.state = TorrentState::Checking(Arc::new(CheckingTorrent::new(
            self.shared.clone(),
            metadata,
            g.only_files.clone(),
            files,
            CheckKind::Full,
        )));
        self.state_changed.notify_waiters();
        Ok(())
    }

    /// Download only these files (indexes). A checking torrent can't change them.
    pub(crate) fn update_only_files(&self, only_files: &HashSet<usize>) -> anyhow::Result<()> {
        let count = self.with_metadata(|m| m.file_infos.len())?;
        if let Some(bad) = only_files.iter().find(|&&f| f >= count) {
            bail!("only_files contains invalid value {bad}");
        }
        let mut g = self.control.write();
        match &mut g.state {
            TorrentState::Checking(_) => bail!("can't update initializing torrent"),
            TorrentState::Error(_) => {}
            TorrentState::Paused(p) => p.update_only_files(only_files)?,
            TorrentState::Live(l) => l.update_only_files(only_files)?,
        }
        // Nothing is ever written to an empty file, so it is made here; the others are made
        // by their first piece.
        let files: Option<&dyn TorrentStorage> = match &g.state {
            TorrentState::Paused(p) => Some(&*p.files),
            TorrentState::Live(l) => Some(&*l.files),
            _ => None,
        };
        if let (Some(files), Some(m)) = (files, self.metadata.load_full()) {
            for &i in only_files {
                if m.file_infos[i].len == 0
                    && let Err(e) = files.prepare_file(i, Some(0), FileClaim::Unproven)
                {
                    tracing::warn!(id = self.shared.id, "can't make an empty file: {e:#}");
                }
            }
        }
        g.only_files = Some(only_files.iter().copied().collect());
        Ok(())
    }

    /// Verified bytes of each file; empty while it is being checked or stopped by an error.
    pub fn file_progress(&self) -> Vec<u64> {
        self.with_state(|s| match s {
            TorrentState::Paused(p) => p.pieces.per_file().to_owned(),
            TorrentState::Live(l) => l.published.per_file(),
            TorrentState::Checking(_) | TorrentState::Error(_) => Vec::new(),
        })
    }

    /// The numbers the list and the detail tabs show.
    pub fn stats(&self) -> TorrentStats {
        use TorrentStatsState as S;
        let mut s = TorrentStats {
            total_bytes: self
                .metadata
                .load()
                .as_ref()
                .map_or(0, |m| m.info.files_length()),
            state: S::Error,
            error: None,
            progress_bytes: 0,
            uploaded_bytes: 0,
            finished: false,
            live: None,
        };
        let g = self.control.read();
        match &g.state {
            TorrentState::Checking(c) => {
                // A paused torrent still checks as it loads: "paused" only once the
                // check has stopped.
                s.state = S::Initializing {
                    paused: g.paused && !c.is_check_running(),
                };
                s.progress_bytes = c.checked_bytes.load(Ordering::Relaxed);
            }
            TorrentState::Paused(p) => {
                let t = p.totals();
                s.state = S::Paused;
                s.total_bytes = t.total();
                s.progress_bytes = t.progress();
                s.finished = t.finished();
            }
            TorrentState::Live(l) => {
                let t = l.totals();
                s.state = S::Live;
                s.total_bytes = t.total();
                s.progress_bytes = t.progress();
                s.finished = t.finished();
                s.uploaded_bytes = l.get_uploaded_bytes();
                s.live = Some(l.live_stats());
            }
            TorrentState::Error(e) => s.error = Some(format!("{e:?}")),
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v2() -> TorrentMetadata {
        let bytes = Bytes::from_static(include_bytes!("../meta/testdata/libtorrent-v2.torrent"));
        let t = crate::meta::torrent_from_bytes(&bytes).unwrap();
        TorrentMetadata::new(t.info, bytes).unwrap()
    }

    #[test]
    fn a_v2_torrent_with_its_piece_layers_can_be_added() {
        assert!(v2().info.has_all_piece_layers());
    }

    #[test]
    fn padding_ranges() {
        // Starfall.mkv is 0..103304, then padding to 131072, then Mirelle.png.
        let m = v2();
        assert!(m.is_padding(103304..131072));
        assert!(m.is_padding(110000..120000));
        assert!(!m.is_padding(103303..131072));
        assert!(!m.is_padding(103304..131073));
        // The last file's padding runs to the torrent's end, and no further.
        assert!(m.is_padding(266608..294912));
        assert!(!m.is_padding(266608..294913));
    }
}
