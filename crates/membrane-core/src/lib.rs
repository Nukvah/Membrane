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
use membrane_engine::bt::{
    AddTorrentOptions, AddTorrentResponse, ListenerMode, ListenerOptions, ManagedTorrent, Session,
    SessionOptions, SessionPersistenceConfig, TorrentStatsState, limits::LimitsConfig,
};
use tokio::{runtime::Runtime, task::AbortHandle};

mod detail;
mod memory;
pub mod port;
mod source;
pub use detail::{
    Cell, Crypto as PeerCrypto, Detail, File, Peer, Priority, Source as PeerSource, SourceCount, Sources, Tracker,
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
    /// Port for incoming peers (TCP and uTP). `None` or a busy port picks a free one.
    pub listen_port: Option<u16>,
    /// Ask the router to forward the listening port (UPnP).
    pub upnp: bool,
    /// Peer exchange with connected peers.
    pub enable_pex: bool,
    /// Local service discovery (peers on the same network).
    pub enable_lsd: bool,
    /// Reserve each file's full size on disk when a torrent starts.
    pub preallocate: bool,
    /// Encrypted peer connections: off, allowed (the default) or required.
    pub encryption: Encryption,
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
            listen_port: None,
            upnp: true,
            enable_pex: true,
            enable_lsd: true,
            preallocate: false,
            encryption: Encryption::Allowed,
        }
    }
}

pub use membrane_engine::wire::Encryption;

/// `MEMBRANE_ENCRYPTION` (off, allowed or required), for the examples and test swarms.
pub fn encryption_from_env() -> Option<Encryption> {
    match std::env::var("MEMBRANE_ENCRYPTION").ok()?.as_str() {
        "off" => Some(Encryption::Off),
        "allowed" => Some(Encryption::Allowed),
        "required" => Some(Encryption::Required),
        _ => None,
    }
}

/// How the listening port is doing, for the settings page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortStatus {
    /// The port in use; 0 if nothing listens.
    pub port: u16,
    /// The port asked for was busy, so another one was picked.
    pub moved: bool,
    /// A peer on the internet has connected to us, so the port is reachable.
    pub reached: bool,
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
    /// Hex info hash; empty for magnet links still fetching their file list.
    pub info_hash: String,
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
    /// When it finished downloading (Unix seconds). The engine doesn't know; the app
    /// fills it in from what it remembers.
    pub completed_at: Option<i64>,
    /// When it was added (Unix seconds); filled in by the app like `completed_at`.
    pub added_at: Option<i64>,
    /// Where its files go: the save folder, or the torrent's own folder inside it.
    /// Empty while the file list is still being fetched.
    pub folder: PathBuf,
    /// What the list's file-type icon shows.
    pub shape: Shape,
}

/// Single file or a folder of files; unknown until a magnet link has its file list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Shape {
    #[default]
    Unknown,
    /// One file: its name (for the extension).
    File(String),
    Folder,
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
    /// Download pieces in order, to watch a video while it downloads.
    pub sequential: bool,
}

impl AddRequest {
    pub fn new(source: Source) -> Self {
        Self {
            source,
            save_dir: None,
            root_folder: None,
            only_files: None,
            paused: false,
            sequential: false,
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
    /// Torrents that download their pieces in order (by info hash), saved likewise.
    sequential: Arc<Mutex<detail::SequentialStore>>,
    listen_port: u16,
    port_moved: bool,
    state_dir: Option<PathBuf>,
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

        let (listen_port, port_moved) = port::pick(opts.listen_port);
        if port_moved {
            tracing::warn!(
                "port {:?} is busy or reserved, listening on {listen_port} instead",
                opts.listen_port
            );
        }
        let storage = membrane_engine::storage::FileStorageFactory {
            preallocate: opts.preallocate,
        };
        let renames = detail::RenameStore::load(opts.state_dir.as_deref());
        // librqbit opens IPv6 sockets (listener, trackers) unless told not to, and fails to
        // start on a host without IPv6 (kernel booted with it off, some containers).
        let ipv4_only = !ipv6_available();
        if ipv4_only {
            tracing::warn!("IPv6 is not available here, using IPv4 only");
        }
        let session = rt.block_on(async {
            let mut so = SessionOptions {
                membrane_renames: renames.for_session(),
                membrane_checker: Some(Arc::new(membrane_engine::storage::check::Checker)),
                membrane_traffic: Some(Arc::new(membrane_engine::traffic::MeterFactory)),
                membrane_picker: Some(Arc::new(membrane_engine::picker::PickerFactory)),
                membrane_choker: Some(Arc::new(membrane_engine::choke::TitForTatFactory)),
                membrane_wire: Some(Arc::new(membrane_engine::wire::Wire(opts.encryption))),
                membrane_trackers: Some(Arc::new(membrane_engine::tracker::SessionTrackersFactory)),
                membrane_metadata: Some(Arc::new(membrane_engine::exchange::Metadata)),
                membrane_pex: Some(Arc::new(membrane_engine::exchange::Pex)),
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
                    listen_addr: (std::net::Ipv6Addr::UNSPECIFIED, listen_port).into(),
                    ipv4_only,
                    enable_upnp_port_forwarding: opts.upnp,
                    ..Default::default()
                }),
                ipv4_only,
                disable_pex: !opts.enable_pex,
                disable_local_service_discovery: !opts.enable_lsd,
                default_storage_factory: Some(
                    membrane_engine::bt::storage::StorageFactoryExt::boxed(storage),
                ),
                ..Default::default()
            };
            // The DHT routing table goes in the state folder with everything else (librqbit
            // would use an rqbit folder of its own, which an uninstall doesn't know about).
            so.dht = opts.enable_dht.then(|| membrane_engine::bt::DhtSessionConfig {
                persistence: opts.state_dir.as_ref().map(|d| membrane_engine::bt::dht::DhtPersistenceConfig {
                    config_filename: Some(d.join("dht.json")),
                    ..Default::default()
                }),
                ..Default::default()
            });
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

        // Nor whether a torrent downloads in order.
        let sequential = detail::SequentialStore::load(opts.state_dir.as_deref());
        session.with_torrents(|it| {
            for (_, t) in it {
                if sequential.set.contains(&t.info_hash().as_string()) {
                    t.membrane_set_sequential(true);
                }
            }
        });

        let announced = session.announce_port();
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
            sequential: Arc::new(Mutex::new(sequential)),
            listen_port: announced.unwrap_or(listen_port),
            port_moved,
            state_dir: opts.state_dir,
        })
    }

    /// Change the speed caps (bytes per second, `None` for no cap). Applies at once.
    pub fn set_limits(&self, down: Option<NonZeroU32>, up: Option<NonZeroU32>) {
        self.session.traffic.set_limits(LimitsConfig { download_bps: down, upload_bps: up });
    }

    /// Bytes of piece data received and sent since the engine started, all torrents.
    pub fn transferred(&self) -> (u64, u64) {
        self.session.membrane_transferred()
    }

    pub fn port_status(&self) -> PortStatus {
        PortStatus {
            port: self.listen_port,
            moved: self.port_moved,
            reached: self.session.membrane_incoming_public() > 0,
        }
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
        let sequential = self.sequential.clone();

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
                    membrane_sequential: req.sequential,
                    ..Default::default()
                };
                session.add_torrent(add, Some(opts)).await
            }
            .await;
            pending.lock().unwrap().retain(|p| p.id != id);
            match result {
                Ok(AddTorrentResponse::Added(_, t)) if req.sequential => {
                    sequential.lock().unwrap().set(&t.info_hash().as_string(), true);
                }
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
                // A torrent paused during its check is still "initializing".
                let can_start = t.with_state(|s| match s {
                    membrane_engine::bt::ManagedTorrentState::Paused(_)
                    | membrane_engine::bt::ManagedTorrentState::Error(_) => true,
                    membrane_engine::bt::ManagedTorrentState::Initializing(_) => t.is_paused(),
                    _ => false,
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
        // Renamed files belong to this copy of the torrent: adding it again later starts
        // from the torrent's own names.
        let h = self.renames_handle();
        for t in self.torrents(ids) {
            let hash = t.info_hash();
            for file in self.session.membrane_renamed_files(hash).into_keys() {
                session_set_renamed(&h, hash, file, None);
            }
            self.sequential.lock().unwrap().set(&hash.as_string(), false);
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

    /// The folder a torrent's files are saved in (for multi-file torrents, usually the
    /// torrent's own folder).
    pub fn output_folder(&self, id: usize) -> Option<PathBuf> {
        Some(self.torrents(&[id]).pop()?.output_folder().to_owned())
    }

    /// Where a torrent is on disk: one file of it (by index), or with `None` the torrent
    /// itself (its folder for multi-file torrents, else its one file).
    pub fn local_path(&self, id: usize, file: Option<usize>) -> Option<std::path::PathBuf> {
        let t = self.torrents(&[id]).pop()?;
        let folder = t.output_folder().to_owned();
        let files = file_paths(&self.session, &t).ok()?;
        match file {
            Some(i) => files.into_iter().find(|(k, _)| *k == i).map(|(_, rel)| folder.join(rel)),
            None if files.len() == 1 => Some(folder.join(&files[0].1)),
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
            let set: std::collections::HashSet<usize> = files.iter().copied().collect();
            high.retain(|i| !set.contains(i));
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

    /// Move a torrent's files to the folder `to` (what [`Engine::output_folder`] will
    /// say afterwards) and carry on from there, without checking every piece again. librqbit
    /// can't change a torrent's folder, so the torrent is taken out of the session, its
    /// files moved, and added back with the same id and its saved progress.
    /// `done` runs on an engine thread with the outcome.
    pub fn relocate(
        &self,
        id: usize,
        to: PathBuf,
        done: impl FnOnce(anyhow::Result<PathBuf>) + Send + 'static,
    ) {
        let Some(t) = self.torrents(&[id]).pop() else {
            return;
        };
        let session = self.session.clone();
        let state_dir = self.state_dir.clone();
        let initial_peers = self.peers();
        self.rt.spawn(async move {
            let result = relocate(&session, t, id, to, state_dir, initial_peers).await;
            done(result);
        });
    }

    /// The torrent's .torrent file as Membrane got it (built from the file list for
    /// magnet links). `None` while a magnet link is still fetching it.
    pub fn torrent_file(&self, id: usize) -> Option<bytes::Bytes> {
        let t = self.torrents(&[id]).pop()?;
        t.with_metadata(|m| m.torrent_bytes.clone()).ok()
    }

    /// Check every piece on disk again. Running torrents carry on afterwards.
    pub fn recheck(&self, ids: &[usize]) {
        for t in self.torrents(ids) {
            let session = self.session.clone();
            let notices = self.notices.clone();
            self.rt.spawn(async move {
                if let Err(e) = session.membrane_recheck(&t).await {
                    notices.lock().unwrap().push(format!(
                        "Could not check {}: {}",
                        t.name().unwrap_or_default(),
                        friendly_error(&format!("{e:#}"))
                    ));
                }
            });
        }
    }

    /// Ask the trackers of running torrents for peers now.
    pub fn reannounce(&self, ids: &[usize]) {
        for t in self.torrents(ids) {
            t.membrane_reannounce();
        }
    }

    /// Download a torrent's pieces in order (or not). Saved in the state folder.
    pub fn set_sequential(&self, id: usize, on: bool) {
        if let Some(t) = self.torrents(&[id]).pop() {
            t.membrane_set_sequential(on);
            self.sequential.lock().unwrap().set(&t.info_hash().as_string(), on);
        }
    }

    /// Whether a torrent downloads its pieces in order.
    pub fn sequential(&self, id: usize) -> bool {
        self.torrents(&[id]).pop().is_some_and(|t| t.membrane_sequential())
    }

    /// A torrent's own speed caps (bytes per second, `None` for none), on top of the
    /// global ones. Not saved: the app sets them again after a start.
    pub fn set_torrent_limits(&self, id: usize, down: Option<NonZeroU32>, up: Option<NonZeroU32>) {
        if let Some(t) = self.torrents(&[id]).pop() {
            t.membrane_set_ratelimits(LimitsConfig {
                download_bps: down,
                upload_bps: up,
            });
        }
    }

    /// Rename one file of a torrent on disk (`name` is the new file name; it stays in
    /// its folder). The torrent is briefly taken out of the session so the file isn't
    /// open, then added back with its progress. `done` runs on an engine thread.
    pub fn rename_file(
        &self,
        id: usize,
        file: usize,
        name: &str,
        done: impl FnOnce(anyhow::Result<()>) + Send + 'static,
    ) {
        let name = name.trim().to_owned();
        if let Err(e) = check_file_name(&name) {
            done(Err(e));
            return;
        }
        let Some(t) = self.torrents(&[id]).pop() else {
            return;
        };
        let rel = match file_paths(&self.session, &t)
            .ok()
            .and_then(|f| f.into_iter().find(|(k, _)| *k == file))
        {
            Some((_, rel)) => rel,
            None => {
                done(Err(anyhow::anyhow!("no such file")));
                return;
            }
        };
        let new_rel = rel.with_file_name(&name);
        if new_rel == rel {
            done(Ok(()));
            return;
        }
        let folder = t.output_folder().to_owned();
        if folder.join(&new_rel).exists() {
            done(Err(anyhow::anyhow!("a file named {name} is already there")));
            return;
        }
        let hash = t.info_hash();
        let original = t
            .with_metadata(|m| m.file_infos.get(file).map(|f| f.relative_filename.clone()))
            .ok()
            .flatten();
        let session = self.session.clone();
        let state_dir = self.state_dir.clone();
        let initial_peers = self.peers();
        let store = self.renames_handle();
        self.rt.spawn(async move {
            let result = cycle(&session, t, id, state_dir, initial_peers, move |from| {
                let (src, dst) = (from.join(&rel), from.join(&new_rel));
                if src.exists()
                    && let Err(e) = std::fs::rename(&src, &dst)
                {
                    return (from, Err(e).with_context(|| format!("renaming {}", src.display())));
                }
                // Back to the torrent's own name: no entry needed.
                let entry = (original.as_ref() != Some(&new_rel)).then(|| new_rel.clone());
                session_set_renamed(&store, hash, file, entry);
                (from, Ok(()))
            })
            .await;
            done(result.map(|_| ()));
        });
    }

    fn renames_handle(&self) -> RenamesHandle {
        RenamesHandle {
            session: Arc::downgrade(&self.session),
            store: self.state_dir.clone(),
        }
    }

    /// Make a .torrent file from a file or folder and save it to `req.save_to`. With
    /// `req.seed`, the new torrent is added and seeded from where the files are.
    /// `progress` counts the bytes read so far. Dropping the task stops it.
    pub fn create_torrent(
        &self,
        req: CreateRequest,
        progress: Arc<std::sync::atomic::AtomicU64>,
        done: impl FnOnce(anyhow::Result<PathBuf>) + Send + 'static,
    ) -> PreviewTask {
        let session = self.session.clone();
        let task = self.rt.spawn(async move {
            let result = async {
                let spawner = membrane_engine::bt::spawn_utils::BlockingSpawner::new(1);
                let opts = membrane_engine::bt::CreateTorrentOptions {
                    name: req.name.as_deref(),
                    trackers: req.trackers.clone(),
                    piece_length: req.piece_length,
                    private: req.private,
                    comment: req.comment.as_deref(),
                    progress: Some(&progress),
                };
                let made = membrane_engine::bt::create_torrent(&req.path, opts, &spawner).await?;
                let bytes = made.as_bytes()?;
                tokio::fs::write(&req.save_to, &bytes)
                    .await
                    .with_context(|| format!("writing {}", req.save_to.display()))?;
                if req.seed {
                    let folder = made
                        .output_folder
                        .to_str()
                        .context("folder name is not valid text")?
                        .to_owned();
                    session
                        .add_torrent(
                            membrane_engine::bt::AddTorrent::from_bytes(bytes),
                            Some(AddTorrentOptions {
                                overwrite: true,
                                output_folder: Some(folder),
                                ..Default::default()
                            }),
                        )
                        .await?;
                }
                anyhow::Ok(req.save_to.clone())
            }
            .await;
            done(result);
        });
        PreviewTask(task.abort_handle())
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
                info_hash: String::new(),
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
                completed_at: None,
                added_at: None,
                folder: PathBuf::new(),
                shape: Shape::Unknown,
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

async fn relocate(
    session: &Arc<Session>,
    t: Arc<ManagedTorrent>,
    id: usize,
    to: PathBuf,
    state_dir: Option<PathBuf>,
    initial_peers: Option<Vec<SocketAddr>>,
) -> anyhow::Result<PathBuf> {
    if t.output_folder() == to {
        return Ok(to);
    }
    let files: Vec<PathBuf> = file_paths(session, &t)?.into_iter().map(|(_, p)| p).collect();
    cycle(session, t, id, state_dir, initial_peers, move |from| {
        let moved = move_files(&from, &to, &files);
        // If moving failed part way, add it back where the files are now (the move puts
        // back what it had moved before it gives up).
        match moved {
            Ok(()) => (to.clone(), Ok(())),
            Err(e) => (from, Err(e)),
        }
    })
    .await
}

/// Take a torrent out of the session, run `work` on its files (it gets the folder and
/// says which folder to add the torrent back from), then add it back with the same id,
/// its progress, files, trackers and paused state, without checking every piece.
async fn cycle(
    session: &Arc<Session>,
    t: Arc<ManagedTorrent>,
    id: usize,
    state_dir: Option<PathBuf>,
    initial_peers: Option<Vec<SocketAddr>>,
    work: impl FnOnce(PathBuf) -> (PathBuf, anyhow::Result<()>) + Send + 'static,
) -> anyhow::Result<PathBuf> {
    let bytes = t
        .with_metadata(|m| m.torrent_bytes.clone())
        .context("the torrent has no file list yet")?;
    let from = t.output_folder().to_owned();
    let name = t.name();
    let only_files = t.only_files();
    let trackers: Vec<String> = t.shared().trackers.read().iter().map(|u| u.to_string()).collect();
    let hash = t.info_hash().as_string();
    let was_paused = t.is_paused();
    let sequential = t.membrane_sequential();
    let high = t.shared().membrane.high_priority_files();

    // Pausing writes the finished-pieces bitfield; keep a copy, since removing the
    // torrent deletes it.
    if !was_paused {
        session.pause(&t).await?;
    }
    let bitv = state_dir.as_ref().map(|d| d.join(format!("{hash}.bitv")));
    let kept = match &bitv {
        Some(b) => tokio::fs::read(b).await.ok(),
        None => None,
    };
    drop(t);
    session.delete(id.into(), false).await?;

    let (folder, result) = tokio::task::spawn_blocking(move || work(from)).await?;
    if let (Some(b), Some(bytes)) = (&bitv, &kept) {
        let _ = tokio::fs::write(b, bytes).await;
    }
    let opts = AddTorrentOptions {
        overwrite: true,
        paused: was_paused,
        only_files,
        output_folder: Some(folder.to_str().context("folder name is not valid text")?.to_owned()),
        trackers: (!trackers.is_empty()).then_some(trackers),
        preferred_id: Some(id),
        initial_peers,
        membrane_sequential: sequential,
        ..Default::default()
    };
    let added = session
        .add_torrent(membrane_engine::bt::AddTorrent::from_bytes(bytes), Some(opts))
        .await
        .with_context(|| format!("adding {} back", name.unwrap_or_default()))?;
    // librqbit keeps file priorities with the torrent, not the session: set them again.
    if !high.is_empty()
        && let Some(t) = added.into_handle()
    {
        t.membrane_set_high_priority_files(high);
    }
    result.map(|_| folder)
}

/// Every file of a torrent as (index, path inside its folder), padding left out and
/// renamed files under their new names.
fn file_paths(session: &Session, t: &ManagedTorrent) -> anyhow::Result<Vec<(usize, PathBuf)>> {
    let renamed = session.membrane_renamed_files(t.info_hash());
    t.with_metadata(|m| {
        m.info
            .iter_file_details()
            .enumerate()
            .filter(|(_, f)| !f.attrs().padding)
            .map(|(i, f)| (i, renamed.get(&i).cloned().unwrap_or_else(|| f.filename.to_pathbuf())))
            .collect()
    })
    .context("the torrent has no file list yet")
}

/// A new file name must be a plain name, not a path, and valid on Windows and Linux.
fn check_file_name(name: &str) -> anyhow::Result<()> {
    if name.is_empty() || name == "." || name == ".." {
        anyhow::bail!("the name is empty");
    }
    if let Some(c) = name.chars().find(|c| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()) {
        anyhow::bail!("a file name can't contain {c}");
    }
    if name.ends_with(' ') || name.ends_with('.') {
        anyhow::bail!("a file name can't end with a space or a dot");
    }
    Ok(())
}

/// What the rename task needs to record a rename once the file is moved.
struct RenamesHandle {
    session: std::sync::Weak<Session>,
    store: Option<PathBuf>,
}

fn session_set_renamed(h: &RenamesHandle, hash: membrane_engine::bt::dht::Id20, file: usize, path: Option<PathBuf>) {
    if let Some(s) = h.session.upgrade() {
        s.membrane_set_renamed(hash, file, path.clone());
    }
    let mut store = detail::RenameStore::load(h.store.as_deref());
    store.set(&hash.as_string(), file, path);
    store.save();
}

/// A torrent to make from files on disk.
#[derive(Debug, Clone)]
pub struct CreateRequest {
    /// The file or folder to share.
    pub path: PathBuf,
    pub trackers: Vec<String>,
    pub private: bool,
    pub comment: Option<String>,
    /// Bytes per piece; `None` picks one from the size.
    pub piece_length: Option<u32>,
    /// The torrent's name; `None` uses the file or folder name. Only for a folder: a
    /// single file is seeded under its own name.
    pub name: Option<String>,
    /// Where the .torrent file goes.
    pub save_to: PathBuf,
    /// Add it to the list and seed it.
    pub seed: bool,
}

/// Move `files` (paths inside the torrent) from one folder to another, then remove the
/// folders left empty. Rename where possible, else copy and delete (another drive).
/// On failure, files already moved are put back.
fn move_files(from: &std::path::Path, to: &std::path::Path, files: &[PathBuf]) -> anyhow::Result<()> {
    let mut done: Vec<&PathBuf> = Vec::new();
    let one = |src: &std::path::Path, dst: &std::path::Path| -> std::io::Result<()> {
        if let Some(dir) = dst.parent() {
            std::fs::create_dir_all(dir)?;
        }
        match std::fs::rename(src, dst) {
            Ok(()) => Ok(()),
            Err(_) if src.exists() => {
                std::fs::copy(src, dst)?;
                std::fs::remove_file(src)
            }
            Err(e) => Err(e),
        }
    };
    for f in files {
        let src = from.join(f);
        if !src.exists() {
            continue; // skipped file never written
        }
        if let Err(e) = one(&src, &to.join(f)) {
            for g in done {
                let _ = one(&to.join(g), &from.join(g));
            }
            return Err(e).with_context(|| format!("moving {}", src.display()));
        }
        done.push(f);
    }
    // Empty folders the torrent made, deepest first; the folder itself last.
    let mut dirs: Vec<PathBuf> = files
        .iter()
        .flat_map(|f| f.ancestors().skip(1).map(|a| from.join(a)).collect::<Vec<_>>())
        .collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    dirs.dedup();
    for d in dirs {
        let _ = std::fs::remove_dir(d);
    }
    Ok(())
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
        // Paused during its check: the check stopped, and Resume starts it again.
        TorrentStatsState::Initializing { paused: true } => Status::Paused,
        TorrentStatsState::Initializing { .. } => Status::Checking,
        TorrentStatsState::Paused => Status::Paused,
        TorrentStatsState::Error => Status::Error,
        TorrentStatsState::Live if stats.finished => Status::Seeding,
        TorrentStatsState::Live if live == 0 && down < 1.0 => Status::Stalled,
        TorrentStatsState::Live => Status::Downloading,
    };

    TorrentRow {
        id,
        info_hash: t.info_hash().as_string(),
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
        completed_at: None,
        added_at: None,
        folder: t.output_folder().to_owned(),
        shape: t
            .with_metadata(|m| match &m.info.info().files {
                Some(_) => Shape::Folder,
                None => Shape::File(
                    m.file_infos.first().map(|f| f.relative_filename.to_string_lossy().into_owned()).unwrap_or_default(),
                ),
            })
            .unwrap_or_default(),
    }
}

/// Turns an engine error chain into a few words for the list row.
/// Whether this host can open an IPv6 socket at all.
fn ipv6_available() -> bool {
    std::net::UdpSocket::bind((std::net::Ipv6Addr::UNSPECIFIED, 0)).is_ok()
}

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
    if lower.contains("files changed") {
        return "Files changed by another program".into();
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
    fn moves_files_and_cleans_up() {
        let base = std::env::temp_dir().join(format!("membrane-move-{}", std::process::id()));
        let from = base.join("Unfinished").join("Starfall");
        let to = base.join("Done").join("Starfall");
        std::fs::create_dir_all(from.join("disc 1")).unwrap();
        std::fs::write(from.join("disc 1/a.flac"), b"aaa").unwrap();
        std::fs::write(from.join("notes.txt"), b"n").unwrap();
        let files = vec!["disc 1/a.flac".into(), "notes.txt".into(), "skipped.bin".into()];
        super::move_files(&from, &to, &files).unwrap();
        assert_eq!(std::fs::read(to.join("disc 1/a.flac")).unwrap(), b"aaa");
        assert!(to.join("notes.txt").exists());
        assert!(!from.exists(), "the emptied folder is removed");
        let _ = std::fs::remove_dir_all(base);
    }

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
            friendly_error("fatal error: files changed: \"/x/Starfall/a.flac\" was changed by another program"),
            "Files changed by another program"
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
