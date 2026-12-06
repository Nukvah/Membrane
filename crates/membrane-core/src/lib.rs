//! Membrane's torrent engine.
//!
//! Owns a small tokio runtime and a librqbit [`Session`], and hands the UI
//! plain snapshots of every torrent. The UI never touches librqbit types.

use std::{
    collections::HashMap,
    net::SocketAddr,
    num::NonZeroU32,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::Context;
use librqbit::{
    AddTorrentOptions, AddTorrentResponse, ListenerMode, ListenerOptions, ManagedTorrent, Session,
    SessionOptions, SessionPersistenceConfig, TorrentStatsState, limits::LimitsConfig,
};
use tokio::{runtime::Runtime, task::AbortHandle};

mod detail;
mod memory;
mod source;
pub use detail::{
    Cell, Detail, File, Peer, Priority, Source as PeerSource, SourceCount, Sources, Tracker,
    TrackerStatus, Want, tracker_error,
};
pub use memory::{Memory, process_memory};
pub use source::Source;

/// Ids of rows for magnet links still fetching their file list start here, so they
/// never collide with engine ids (which count up from 0) and still fit the UI's 32-bit ints.
const PENDING_ID_BASE: usize = 1 << 30;

/// How the engine is started.
#[derive(Debug, Clone)]
pub struct EngineOptions {
    /// Where downloads go.
    pub download_dir: PathBuf,
    /// Tokio worker threads. Two is plenty for a desktop client and keeps RAM low.
    pub worker_threads: usize,
    /// Keep DHT on (needed for magnet links without trackers).
    pub enable_dht: bool,
    /// Peers to try for every added torrent. Development aid for local swarms.
    pub initial_peers: Vec<SocketAddr>,
    /// Global download cap in bytes per second.
    pub download_limit: Option<NonZeroU32>,
    /// Global upload cap in bytes per second.
    pub upload_limit: Option<NonZeroU32>,
    /// Most peer connections per torrent. librqbit's own default is 128.
    pub peers_per_torrent: usize,
    /// Most peer connections across all torrents (enforced by our librqbit patch).
    pub peers_total: usize,
    /// Where the list of torrents and their fast-resume data are kept, so they come
    /// back after a restart. `None` keeps nothing.
    pub state_dir: Option<PathBuf>,
}

impl EngineOptions {
    pub fn new(download_dir: impl Into<PathBuf>) -> Self {
        Self {
            download_dir: download_dir.into(),
            worker_threads: 2,
            enable_dht: true,
            initial_peers: Vec::new(),
            download_limit: None,
            upload_limit: None,
            peers_per_torrent: 100,
            peers_total: 500,
            state_dir: None,
        }
    }
}

/// What the status pill in the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Waiting to start.
    Queued,
    /// Checking files already on disk.
    Checking,
    /// Magnet link: asking peers for the file list.
    Fetching,
    Downloading,
    Seeding,
    Paused,
    /// Live but nothing is coming in and no peer is connected.
    Stalled,
    Error,
}

/// One row of the torrent list, ready to format.
#[derive(Debug, Clone)]
pub struct TorrentRow {
    pub id: usize,
    pub name: String,
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub uploaded_bytes: u64,
    pub status: Status,
    /// Bytes per second.
    pub down_speed: f64,
    /// Bytes per second.
    pub up_speed: f64,
    pub eta: Option<Duration>,
    pub peers_live: u32,
    pub peers_seen: u32,
    /// Short, readable reason when `status` is `Error`.
    pub error: Option<String>,
    /// Still fetching the file list: not in the engine yet. Can only be removed.
    pub pending: bool,
}

impl TorrentRow {
    /// 0.0 to 1.0.
    pub fn progress(&self) -> f32 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.done_bytes as f64 / self.total_bytes as f64) as f32
        }
    }

    pub fn ratio(&self) -> f32 {
        if self.done_bytes == 0 {
            0.0
        } else {
            (self.uploaded_bytes as f64 / self.done_bytes as f64) as f32
        }
    }
}

/// What the add dialog shows before a torrent is added.
#[derive(Debug, Clone)]
pub struct Preview {
    pub name: String,
    /// Already in the list: adding it again does nothing.
    pub already_added: bool,
    /// Multi-file torrents are saved in a folder named after the torrent.
    pub has_root_folder: bool,
    /// Every file in the torrent, padding files left out.
    pub files: Vec<PreviewFile>,
    torrent: bytes::Bytes,
}

#[derive(Debug, Clone)]
pub struct PreviewFile {
    /// Index in the torrent, as `AddRequest::only_files` expects it.
    pub index: usize,
    /// Path inside the torrent, one entry per folder level.
    pub path: Vec<String>,
    pub len: u64,
}

impl Preview {
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.len).sum()
    }

    /// Source that adds exactly this torrent without fetching it again.
    pub fn source(&self) -> Source {
        Source::Bytes(self.torrent.clone())
    }
}

/// A torrent to add.
#[derive(Debug, Clone)]
pub struct AddRequest {
    pub source: Source,
    /// Folder to save into. Multi-file torrents get their own folder inside it.
    /// `None` uses the engine's download folder.
    pub save_dir: Option<PathBuf>,
    /// Name of the torrent's own folder (from the preview or the magnet's name), if it has one.
    pub root_folder: Option<String>,
    /// Indexes of the files to download. `None` downloads all of them.
    pub only_files: Option<Vec<usize>>,
    /// Add without starting.
    pub paused: bool,
}

impl AddRequest {
    pub fn new(source: Source) -> Self {
        Self {
            source,
            save_dir: None,
            root_folder: None,
            only_files: None,
            paused: false,
        }
    }
}

/// Stops a running [`Engine::preview`] when cancelled or dropped.
pub struct PreviewTask(AbortHandle);

impl Drop for PreviewTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Pending {
    id: usize,
    name: String,
    task: AbortHandle,
}

/// The running engine. Dropping it stops the session.
pub struct Engine {
    rt: Runtime,
    session: Arc<Session>,
    initial_peers: Vec<SocketAddr>,
    download_dir: PathBuf,
    pending: Arc<Mutex<Vec<Pending>>>,
    next_pending: AtomicUsize,
    notices: Arc<Mutex<Vec<String>>>,
    /// When each torrent was last started (seen first, or resumed). Peers take a few
    /// seconds to show up, so a torrent isn't called stalled before `STALL_GRACE`.
    started: Mutex<HashMap<usize, Instant>>,
    peer_speeds: Mutex<detail::PeerSpeeds>,
    /// High-priority files per torrent (by info hash), saved in the state folder.
    priorities: Mutex<detail::PriorityStore>,
}

/// How long a freshly started torrent may sit without peers before it counts as stalled.
const STALL_GRACE: Duration = Duration::from_secs(20);

impl Engine {
    pub fn start(opts: EngineOptions) -> anyhow::Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(opts.worker_threads.max(1))
            .max_blocking_threads(4)
            .thread_name("membrane-core")
            .enable_all()
            .build()
            .context("starting tokio runtime")?;

        std::fs::create_dir_all(&opts.download_dir)
            .with_context(|| format!("creating {}", opts.download_dir.display()))?;

        let session = rt.block_on(async {
            let mut so = SessionOptions {
                // Fast resume keeps a bitfield of finished pieces next to the session list,
                // so a restart only spot-checks a few pieces instead of hashing everything.
                fastresume: opts.state_dir.is_some(),
                persistence: opts
                    .state_dir
                    .clone()
                    .map(|folder| SessionPersistenceConfig::Json {
                        folder: Some(folder),
                    }),
                runtime_worker_threads: Some(opts.worker_threads.max(1)),
                peer_limit: Some(opts.peers_per_torrent.max(1)),
                peer_limit_total: Some(opts.peers_total.max(1)),
                ratelimits: LimitsConfig {
                    download_bps: opts.download_limit,
                    upload_bps: opts.upload_limit,
                },
                listen: Some(ListenerOptions {
                    mode: ListenerMode::TcpAndUtp,
                    ..Default::default()
                }),
                ..Default::default()
            };
            if !opts.enable_dht {
                so.dht = None;
            }
            // Note: librqbit 9.1 always opens an IPv6 UDP socket for trackers, so a
            // host booted with IPv6 disabled in the kernel can't start a session.
            Session::new_with_opts(opts.download_dir.clone(), so).await
        })?;

        // Dev aid: torrents restored from the saved session don't remember the extra
        // peers, so keep handing them out while the engine runs.
        if !opts.initial_peers.is_empty() {
            let session = Arc::downgrade(&session);
            let peers = opts.initial_peers.clone();
            rt.spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    let Some(s) = session.upgrade() else { return };
                    s.with_torrents(|it| it.for_each(|(_, t)| t.add_peers(&peers)));
                }
            });
        }

        // librqbit doesn't keep file priorities; put back the ones Membrane saved.
        let priorities = detail::PriorityStore::load(opts.state_dir.as_deref());
        session.with_torrents(|it| {
            for (_, t) in it {
                if let Some(files) = priorities.map.get(&t.info_hash().as_string()) {
                    t.membrane_set_high_priority_files(files.clone());
                }
            }
        });

        Ok(Self {
            rt,
            session,
            initial_peers: opts.initial_peers,
            download_dir: opts.download_dir,
            pending: Arc::default(),
            next_pending: AtomicUsize::new(PENDING_ID_BASE),
            notices: Arc::default(),
            started: Mutex::default(),
            peer_speeds: Mutex::default(),
            priorities: Mutex::new(priorities),
        })
    }

    /// The folder torrents go to unless told otherwise.
    pub fn download_dir(&self) -> &std::path::Path {
        &self.download_dir
    }

    fn peers(&self) -> Option<Vec<SocketAddr>> {
        (!self.initial_peers.is_empty()).then(|| self.initial_peers.clone())
    }

    /// Add with default options: everything, default folder, start right away.
    pub fn add(&self, source: &str) {
        match Source::parse(source) {
            Some(s) => self.add_with(AddRequest::new(s)),
            None => self.notice(format!("Not a magnet link or .torrent file: {source}")),
        }
    }

    /// Add a torrent. Returns immediately. A magnet link shows up as a pending row
    /// until its file list arrives; errors end up in [`Engine::take_notices`].
    pub fn add_with(&self, req: AddRequest) {
        let session = self.session.clone();
        let notices = self.notices.clone();
        let pending = self.pending.clone();
        let id = self.next_pending.fetch_add(1, Ordering::Relaxed);
        let label = req.source.label();
        let row_name = label.clone();
        let initial_peers = self.peers();

        // Hold the lock while spawning so the task can't finish (and remove its
        // entry) before the entry exists.
        let req_is_magnet = req.source.is_magnet();
        let mut list = self.pending.lock().unwrap();
        let task = self.rt.spawn(async move {
            let result = async {
                let add = req.source.to_add_torrent()?;
                let output_folder = req.save_dir.map(|dir| match &req.root_folder {
                    Some(root) => dir.join(root),
                    None => dir,
                });
                let opts = AddTorrentOptions {
                    overwrite: true,
                    paused: req.paused,
                    only_files: req.only_files,
                    output_folder: output_folder
                        .map(|p| {
                            p.to_str()
                                .map(str::to_owned)
                                .context("folder name is not valid text")
                        })
                        .transpose()?,
                    initial_peers,
                    ..Default::default()
                };
                session.add_torrent(add, Some(opts)).await
            }
            .await;
            pending.lock().unwrap().retain(|p| p.id != id);
            match result {
                Ok(AddTorrentResponse::AlreadyManaged(_, t)) => {
                    let name = t.name().unwrap_or(label);
                    notices
                        .lock()
                        .unwrap()
                        .push(format!("Already in the list: {name}"));
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!("adding {label} failed: {e:#}");
                    notices.lock().unwrap().push(format!(
                        "Could not add {label}: {}",
                        friendly_error(&format!("{e:#}"))
                    ));
                }
            }
        });
        // Torrent files and URLs are added within a moment; only magnet links wait
        // for peers, so only they get a placeholder row.
        if req_is_magnet {
            list.push(Pending {
                id,
                name: row_name,
                task: task.abort_handle(),
            });
        }
    }

    /// Fetch a torrent's file list without adding it. `done` runs on an engine thread.
    pub fn preview(
        &self,
        source: Source,
        done: impl FnOnce(anyhow::Result<Preview>) + Send + 'static,
    ) -> PreviewTask {
        let session = self.session.clone();
        let initial_peers = self.peers();
        let task = self.rt.spawn(async move {
            let result = async {
                let add = source.to_add_torrent()?;
                let opts = AddTorrentOptions {
                    list_only: true,
                    initial_peers,
                    ..Default::default()
                };
                match session.add_torrent(add, Some(opts)).await? {
                    AddTorrentResponse::ListOnly(r) => {
                        let already_added = session.get(r.info_hash.into()).is_some();
                        let files: Vec<PreviewFile> = r
                            .info
                            .iter_file_details()
                            .enumerate()
                            .filter(|(_, fd)| !fd.attrs().padding)
                            .map(|(index, fd)| PreviewFile {
                                index,
                                path: fd.filename.to_vec(),
                                len: fd.len,
                            })
                            .collect();
                        let name = r
                            .info
                            .name()
                            .map(|n| n.into_owned())
                            .unwrap_or_else(|| "torrent-content".into());
                        Ok(Preview {
                            has_root_folder: r.info.iter_file_details().count() > 1,
                            name,
                            already_added,
                            files,
                            torrent: r.torrent_bytes,
                        })
                    }
                    AddTorrentResponse::AlreadyManaged(..) | AddTorrentResponse::Added(..) => {
                        anyhow::bail!("unexpected answer from the engine")
                    }
                }
            }
            .await;
            done(result);
        });
        PreviewTask(task.abort_handle())
    }

    /// Pause torrents by id. Unknown ids are skipped.
    pub fn pause(&self, ids: &[usize]) {
        for t in self.torrents(ids) {
            let session = self.session.clone();
            let notices = self.notices.clone();
            self.rt.spawn(async move {
                if t.is_paused() {
                    return;
                }
                if let Err(e) = session.pause(&t).await {
                    tracing::warn!("pausing {} failed: {e:#}", t.id());
                    notices.lock().unwrap().push(format!(
                        "Could not pause {}: {}",
                        t.name().unwrap_or_default(),
                        friendly_error(&format!("{e:#}"))
                    ));
                }
            });
        }
    }

    /// Start paused torrents again. A torrent in the error state is checked again.
    pub fn resume(&self, ids: &[usize]) {
        {
            let now = Instant::now();
            let mut started = self.started.lock().unwrap();
            for &id in ids {
                started.insert(id, now);
            }
        }
        for t in self.torrents(ids) {
            let session = self.session.clone();
            let notices = self.notices.clone();
            self.rt.spawn(async move {
                let can_start = t.with_state(|s| {
                    matches!(
                        s,
                        librqbit::ManagedTorrentState::Paused(_)
                            | librqbit::ManagedTorrentState::Error(_)
                    )
                });
                if !can_start {
                    return;
                }
                if let Err(e) = session.unpause(&t).await {
                    tracing::warn!("resuming {} failed: {e:#}", t.id());
                    notices.lock().unwrap().push(format!(
                        "Could not resume {}: {}",
                        t.name().unwrap_or_default(),
                        friendly_error(&format!("{e:#}"))
                    ));
                }
            });
        }
    }

    /// Remove torrents from the list, and their downloaded files if `delete_files`.
    /// Pending magnet links are cancelled.
    pub fn remove(&self, ids: &[usize], delete_files: bool) {
        {
            let mut pending = self.pending.lock().unwrap();
            pending.retain(|p| {
                let hit = ids.contains(&p.id);
                if hit {
                    p.task.abort();
                }
                !hit
            });
        }
        for &id in ids.iter().filter(|&&id| id < PENDING_ID_BASE) {
            let session = self.session.clone();
            let notices = self.notices.clone();
            self.rt.spawn(async move {
                if let Err(e) = session.delete(id.into(), delete_files).await {
                    tracing::warn!("removing {id} failed: {e:#}");
                    notices.lock().unwrap().push(format!(
                        "Could not remove: {}",
                        friendly_error(&format!("{e:#}"))
                    ));
                }
            });
        }
    }

    /// What the detail bubble shows for one torrent. `None` for unknown or pending ids.
    pub fn detail(&self, id: usize, want: Want) -> Option<Detail> {
        let t = self.torrents(&[id]).pop()?;
        let high = self
            .priorities
            .lock()
            .unwrap()
            .map
            .get(&t.info_hash().as_string())
            .cloned()
            .unwrap_or_default();
        Some(detail::build(&self.session, id, &t, want, &self.peer_speeds, &high))
    }

    /// Where a torrent is on disk: one file of it (by index), or with `None` the torrent
    /// itself (its folder for multi-file torrents, else its one file).
    pub fn local_path(&self, id: usize, file: Option<usize>) -> Option<std::path::PathBuf> {
        let t = self.torrents(&[id]).pop()?;
        let folder = t.output_folder().to_owned();
        let files: Vec<std::path::PathBuf> = t
            .with_metadata(|m| {
                m.info
                    .iter_file_details()
                    .filter(|f| !f.attrs().padding)
                    .map(|f| f.filename.to_pathbuf())
                    .collect()
            })
            .unwrap_or_default();
        match file {
            Some(i) => t
                .with_metadata(|m| m.info.iter_file_details().nth(i).map(|f| f.filename.to_pathbuf()))
                .ok()
                .flatten()
                .map(|rel| folder.join(rel)),
            None if files.len() == 1 => Some(folder.join(&files[0])),
            None => Some(folder),
        }
    }

    /// Set the priority of some files of a torrent. Skip stops them downloading;
    /// High fetches them before the others.
    pub fn set_priority(&self, id: usize, files: &[usize], priority: Priority) {
        let Some(t) = self.torrents(&[id]).pop() else {
            return;
        };
        let hash = t.info_hash().as_string();
        let high = {
            let mut store = self.priorities.lock().unwrap();
            let high = store.map.entry(hash.clone()).or_default();
            high.retain(|i| !files.contains(i));
            if priority == Priority::High {
                high.extend_from_slice(files);
            }
            let high = high.clone();
            if high.is_empty() {
                store.map.remove(&hash);
            }
            store.save();
            high
        };
        t.membrane_set_high_priority_files(high);

        let all: Vec<usize> = t
            .with_metadata(|m| (0..m.file_infos.len()).collect())
            .unwrap_or_default();
        let mut only: std::collections::HashSet<usize> = match t.only_files() {
            Some(o) => o.into_iter().collect(),
            None => all.iter().copied().collect(),
        };
        let before = only.clone();
        for &f in files {
            if priority == Priority::Skip {
                only.remove(&f);
            } else {
                only.insert(f);
            }
        }
        if only == before {
            return;
        }
        let session = self.session.clone();
        let notices = self.notices.clone();
        self.rt.spawn(async move {
            if let Err(e) = session.update_only_files(&t, &only).await {
                tracing::warn!("changing files of {} failed: {e:#}", t.id());
                notices.lock().unwrap().push(format!(
                    "Could not change the files: {}",
                    friendly_error(&format!("{e:#}"))
                ));
            }
        });
    }

    /// Add a tracker to a torrent. Errors end up in [`Engine::take_notices`].
    pub fn add_tracker(&self, id: usize, url: &str) {
        let Some(t) = self.torrents(&[id]).pop() else {
            return;
        };
        let url = url.trim();
        let parsed = match url::Url::parse(url) {
            Ok(u) if matches!(u.scheme(), "http" | "https" | "udp") && u.host().is_some() => u,
            _ => {
                self.notice(format!(
                    "Not a tracker address: {url}. It starts with udp://, http:// or https://."
                ));
                return;
            }
        };
        let session = self.session.clone();
        let notices = self.notices.clone();
        self.rt.spawn(async move {
            match session.add_tracker(&t, parsed).await {
                Ok(true) => {}
                Ok(false) => notices
                    .lock()
                    .unwrap()
                    .push("That tracker is already in the list.".into()),
                Err(e) => notices.lock().unwrap().push(format!(
                    "Could not add the tracker: {}",
                    friendly_error(&format!("{e:#}"))
                )),
            }
        });
    }

    fn torrents(&self, ids: &[usize]) -> Vec<Arc<ManagedTorrent>> {
        ids.iter()
            .filter(|&&id| id < PENDING_ID_BASE)
            .filter_map(|&id| self.session.get(id.into()))
            .collect()
    }

    fn notice(&self, text: String) {
        self.notices.lock().unwrap().push(text);
    }

    /// Messages for the user (failed adds and the like) since the last call.
    pub fn take_notices(&self) -> Vec<String> {
        std::mem::take(&mut *self.notices.lock().unwrap())
    }

    /// Current state of every torrent, in the order they were added. Magnet links
    /// still fetching their file list come last.
    pub fn snapshot(&self) -> Vec<TorrentRow> {
        let mut rows = self
            .session
            .with_torrents(|it| it.map(|(id, t)| row(id, t)).collect::<Vec<_>>());
        rows.sort_by_key(|r| r.id);
        {
            let now = Instant::now();
            let mut started = self.started.lock().unwrap();
            started.retain(|id, _| rows.iter().any(|r| r.id == *id));
            for r in &mut rows {
                let since = *started.entry(r.id).or_insert(now);
                if r.status == Status::Stalled && now.duration_since(since) < STALL_GRACE {
                    r.status = Status::Downloading;
                }
            }
        }
        for p in self.pending.lock().unwrap().iter() {
            rows.push(TorrentRow {
                id: p.id,
                name: p.name.clone(),
                total_bytes: 0,
                done_bytes: 0,
                uploaded_bytes: 0,
                status: Status::Fetching,
                down_speed: 0.0,
                up_speed: 0.0,
                eta: None,
                peers_live: 0,
                peers_seen: 0,
                error: None,
                pending: true,
            });
        }
        rows
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let session = self.session.clone();
        self.rt.block_on(async move {
            // Save which pieces are done, so the next start resumes exactly here.
            // Writes go through librqbit's background flusher; give it a moment.
            session.with_torrents(|it| it.for_each(|(_, t)| t.flush_have_pieces()));
            tokio::time::sleep(Duration::from_millis(300)).await;
            let _ = tokio::time::timeout(Duration::from_secs(2), session.stop()).await;
        });
    }
}

fn row(id: usize, t: &ManagedTorrent) -> TorrentRow {
    let stats = t.stats();
    let name = t
        .name()
        .unwrap_or_else(|| format!("{:?}", t.info_hash()).chars().take(16).collect());

    let (down, up, live, seen) = match &stats.live {
        Some(l) => (
            l.download_speed.mbps * 1024.0 * 1024.0,
            l.upload_speed.mbps * 1024.0 * 1024.0,
            l.snapshot.peer_stats.live,
            l.snapshot.peer_stats.seen,
        ),
        None => (0.0, 0.0, 0, 0),
    };
    let remaining = stats.total_bytes.saturating_sub(stats.progress_bytes);
    let eta =
        (down >= 1.0 && !stats.finished).then(|| Duration::from_secs_f64(remaining as f64 / down));

    let status = match stats.state {
        TorrentStatsState::Initializing { .. } => Status::Checking,
        TorrentStatsState::Paused => Status::Paused,
        TorrentStatsState::Error => Status::Error,
        TorrentStatsState::Live if stats.finished => Status::Seeding,
        TorrentStatsState::Live if live == 0 && down < 1.0 => Status::Stalled,
        TorrentStatsState::Live => Status::Downloading,
    };

    TorrentRow {
        id,
        name,
        total_bytes: stats.total_bytes,
        done_bytes: stats.progress_bytes,
        uploaded_bytes: stats.uploaded_bytes,
        status,
        down_speed: down,
        up_speed: up,
        eta,
        peers_live: live,
        peers_seen: seen,
        error: stats.error.as_deref().map(friendly_error),
        pending: false,
    }
}

/// Turns an engine error chain into a few words for the list row.
pub fn friendly_error(e: &str) -> String {
    let lower = e.to_ascii_lowercase();
    // os error 28 = ENOSPC (Linux); 112 = ERROR_DISK_FULL, 39 = ERROR_HANDLE_DISK_FULL (Windows).
    if lower.contains("no space left")
        || lower.contains("os error 28)")
        || lower.contains("os error 112)")
        || lower.contains("os error 39)")
        || lower.contains("not enough space")
    {
        return "Disk full".into();
    }
    if lower.contains("files missing") {
        return "Files missing".into();
    }
    // ENOENT, ERROR_PATH_NOT_FOUND, ERROR_NOT_READY (drive gone).
    if lower.contains("os error 2)")
        || lower.contains("os error 3)")
        || lower.contains("os error 21)")
    {
        return "Save folder missing".into();
    }
    if lower.contains("permission denied") || lower.contains("os error 5)") {
        return "No permission to write to the save folder".into();
    }
    let last = e.rsplit(": ").next().unwrap_or(e).trim();
    let mut out: String = last.chars().take(80).collect();
    if let Some(c) = out.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::friendly_error;

    #[test]
    fn errors_read_well() {
        assert_eq!(
            friendly_error("error writing piece: No space left on device (os error 28)"),
            "Disk full"
        );
        assert_eq!(
            friendly_error("files missing: \"/x/Starfall/a.flac\" is gone"),
            "Files missing"
        );
        assert_eq!(
            friendly_error(
                "error opening \"/mnt/usb/Moonforge.iso\": No such file or directory (os error 2)"
            ),
            "Save folder missing"
        );
        assert_eq!(
            friendly_error("tracker said: unregistered torrent"),
            "Unregistered torrent"
        );
    }
}
