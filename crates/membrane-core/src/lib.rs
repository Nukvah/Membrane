//! Membrane's torrent engine.
//!
//! Owns a small tokio runtime and the engine's [`Session`], and hands the UI
//! plain snapshots of every torrent. The UI never touches engine types.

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
use membrane_engine::net::{ListenerMode, ListenerOptions};
use membrane_engine::session::{AddFrom, AddOptions, Added, Parts, Session, SessionOptions};
use membrane_engine::torrent::Torrent;
use membrane_engine::torrent::TorrentStatsState;
use membrane_engine::traffic::LimitsConfig;
use tokio::{runtime::Runtime, task::AbortHandle};

mod detail;
mod files;
mod memory;
mod paths;
pub mod port;
mod source;
pub use detail::{
    Cell, Crypto as PeerCrypto, Detail, File, Peer, Piece, PieceFile, PieceMark, Priority,
    Source as PeerSource, SourceCount, Sources, Tracker, TrackerStatus, Want, WebSeed,
    tracker_error,
};
pub use memory::{Memory, give_back_free_memory, process_memory};
pub use paths::Paths;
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
    /// DHT nodes to start from instead of the built-in ones (hidden; for the bench's made-up
    /// DHT). `None`: the built-in bootstrap nodes.
    pub dht_bootstrap: Option<Vec<String>>,
    /// Peer connections over uTP only, no TCP either way (hidden; for uTP interop tests).
    pub utp_only: bool,
    /// Peers to try for every added torrent. Development aid for local swarms.
    pub initial_peers: Vec<SocketAddr>,
    /// Global download cap in bytes per second.
    pub download_limit: Option<NonZeroU32>,
    /// Global upload cap in bytes per second.
    pub upload_limit: Option<NonZeroU32>,
    /// Most peer connections per torrent.
    pub peers_per_torrent: usize,
    /// Most peer connections across all torrents.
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
    /// Hybrid torrents check each piece against their v2 hashes too, and stop if the two
    /// halves disagree. Off: SHA-1 alone, half the hashing.
    pub check_both_hashes: bool,
    /// Encrypted peer connections: off, allowed (the default) or required.
    pub encryption: Encryption,
    /// The app's version, shown to peers and trackers as "Membrane 0.1.0" and in the
    /// peer id ("-MB0100-…").
    pub client_version: String,
    /// Record the swarm of every torrent that downloads into this folder (hidden; see
    /// `membrane_engine::record`). `None`: off.
    pub record_swarm: Option<PathBuf>,
    /// Every block write waits this long first, like a busy disk (hidden; for the bench).
    pub slow_writes: Option<std::time::Duration>,
}

impl EngineOptions {
    pub fn new(download_dir: impl Into<PathBuf>) -> Self {
        Self {
            download_dir: download_dir.into(),
            worker_threads: 2,
            enable_dht: true,
            dht_bootstrap: None,
            utp_only: false,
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
            check_both_hashes: false,
            encryption: Encryption::Allowed,
            client_version: env!("CARGO_PKG_VERSION").to_owned(),
            record_swarm: None,
            slow_writes: None,
        }
    }
}

pub use membrane_engine::meta::{TorrentVersion, disk_name};
pub use membrane_engine::session::ReuseFile;
pub use membrane_engine::wire::Encryption;

/// Web requests to addresses a stranger chose.
pub use membrane_engine::net::fetch;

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
    /// Its trackers' host names, A to Z, without repeats (the list filters by them).
    pub trackers: Vec<String>,
    /// A private torrent: only its trackers hand out peers.
    pub private: bool,
    /// While seeding with some files skipped (a partial seed): files it has, and files in
    /// the torrent. `None` otherwise.
    pub partial: Option<(usize, usize)>,
    /// Paused or queued: the swarm's seeders and leechers, the most any tracker counted in
    /// its last answer or scrape, or the DHT's scrape. `None` otherwise, or if none counted.
    pub swarm: Option<(u32, u32)>,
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

/// What a .torrent file holds, read without the engine (for importing from other apps).
#[derive(Debug, Clone)]
pub struct TorrentSummary {
    /// Hex v1 info hash, as in [`TorrentRow::info_hash`].
    pub info_hash: String,
    pub name: String,
    pub piece_length: u32,
    pub piece_count: u32,
    pub total_bytes: u64,
    /// Every file in the torrent's order, padding files included (their indexes count).
    pub files: Vec<SummaryFile>,
}

#[derive(Debug, Clone)]
pub struct SummaryFile {
    /// Path inside the torrent, one entry per folder level (without the torrent's own folder).
    pub path: Vec<String>,
    pub len: u64,
    pub padding: bool,
    /// The pieces holding this file.
    pub pieces: std::ops::Range<u32>,
}

/// Reads a .torrent file's info dict.
pub fn torrent_summary(bytes: &[u8]) -> anyhow::Result<TorrentSummary> {
    let t = membrane_engine::meta::torrent_from_bytes(&bytes::Bytes::copy_from_slice(bytes))
        .context("not a torrent file")?;
    let info_hash = t.info_hash.as_string();
    let info = t.info;
    let lengths = *info.lengths();
    let files = info
        .iter_file_details_ext()
        .map(|f| SummaryFile {
            path: f.details.filename.to_vec(),
            len: f.details.len,
            padding: f.details.attrs().padding,
            pieces: f.pieces.clone(),
        })
        .collect();
    Ok(TorrentSummary {
        info_hash,
        name: info
            .name()
            .map(|n| n.into_owned())
            .unwrap_or_else(|| "torrent-content".into()),
        piece_length: lengths.default_piece_length(),
        piece_count: lengths.total_pieces(),
        total_bytes: info.files_length(),
        files,
    })
}

/// Writes another app's bitfield as this torrent's fast-resume file, unless the torrent is
/// already in the list (its own file must not be touched) or the length is wrong.
fn seed_fast_resume(session: &Session, dir: &std::path::Path, torrent: &[u8], have: &[u8]) {
    let Ok(t) = membrane_engine::meta::torrent_from_bytes(&bytes::Bytes::copy_from_slice(torrent))
    else {
        return;
    };
    if session.find(t.info_hash).is_some() {
        return;
    }
    let info = t.info;
    if have.len() != info.lengths().piece_bitfield_bytes() {
        tracing::warn!("imported bitfield has the wrong length, the files are checked instead");
        return;
    }
    // Same name as the engine's finished-pieces file (store::have).
    let path = dir.join(format!("{:?}.bitv", t.info_hash));
    let tmp = path.with_extension("bitv.tmp");
    if let Err(e) = std::fs::write(&tmp, have).and_then(|()| std::fs::rename(&tmp, &path)) {
        tracing::warn!("writing {}: {e}", path.display());
    }
}

/// What the add dialog shows before a torrent is added.
#[derive(Debug, Clone)]
pub struct Preview {
    pub name: String,
    /// Hex v1 info hash, as in [`TorrentRow::info_hash`].
    pub info_hash: String,
    /// Already in the list: adding it again does nothing.
    pub already_added: bool,
    /// For one already in the list: trackers the link or file names that it doesn't have.
    pub new_trackers: Vec<String>,
    /// For one already in the list: web seeds the link or file names that it doesn't have.
    pub new_web_seeds: Vec<String>,
    /// How many trackers the link or file names.
    pub tracker_count: usize,
    /// The web seeds it names, as addresses.
    pub web_seeds: Vec<String>,
    /// Multi-file torrents are saved in a folder named after the torrent.
    pub has_root_folder: bool,
    /// v1, v2 only or hybrid (BEP 52).
    pub version: TorrentVersion,
    /// Every file in the torrent, padding files left out.
    pub files: Vec<PreviewFile>,
    /// Path of each of `files` inside the torrent.
    pub paths: Paths,
    /// Files other torrents in the list already have on disk (BEP 38), to give to
    /// [`AddRequest::reuse`].
    pub reuse: Vec<ReuseFile>,
    torrent: bytes::Bytes,
}

#[derive(Debug, Clone)]
pub struct PreviewFile {
    /// Index in the torrent, as `AddRequest::only_files` expects it.
    pub index: usize,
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
    /// Files to fetch before the others (High), and files to fetch before anything else
    /// (Max), as [`Engine::set_priority`] would set them. Given here so the very first
    /// pieces asked for already follow them.
    pub high_files: Vec<usize>,
    pub max_files: Vec<usize>,
    /// Add without starting.
    pub paused: bool,
    /// Download pieces in order, to watch a video while it downloads.
    pub sequential: bool,
    /// Pieces already on disk, as a BitTorrent bitfield (first piece in the high bit of
    /// the first byte), from another app's saved state. Only for `Source::Bytes`: the
    /// engine then spot-checks a few pieces instead of reading every file. A wrong
    /// length or a failed spot check falls back to the full check.
    pub have_pieces: Option<Vec<u8>>,
    /// Files saved under another path inside the torrent's folder (file index → path).
    pub renamed: HashMap<usize, PathBuf>,
    /// Files to take from torrents already in the list ([`Preview::reuse`]).
    pub reuse: Vec<ReuseFile>,
}

impl AddRequest {
    pub fn new(source: Source) -> Self {
        Self {
            source,
            save_dir: None,
            root_folder: None,
            only_files: None,
            high_files: Vec::new(),
            max_files: Vec::new(),
            paused: false,
            sequential: false,
            have_pieces: None,
            renamed: HashMap::new(),
            reuse: Vec::new(),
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
    listen_port: u16,
    port_moved: bool,
    /// Where fast-resume bitfields are kept (`None`: nothing is kept).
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
        // Freed memory goes back to the system once a minute (see `give_back_free_memory`).
        rt.spawn(async {
            let mut every = tokio::time::interval(Duration::from_secs(60));
            every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            every.tick().await;
            loop {
                every.tick().await;
                let _ = tokio::task::spawn_blocking(give_back_free_memory).await;
            }
        });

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
        let store = opts
            .state_dir
            .as_ref()
            .map(membrane_engine::store::TorrentStore::open)
            .transpose()
            .context("opening the saved torrent list")?;
        // The engine opens IPv6 sockets (listener, trackers) unless told not to, and fails to
        // start on a host without IPv6 (kernel booted with it off, some containers).
        let ipv4_only = !ipv6_available();
        if ipv4_only {
            tracing::warn!("IPv6 is not available here, using IPv4 only");
        }
        let session = rt.block_on(async {
            let parts = Parts {
                storage: membrane_engine::storage::StorageFactoryExt::boxed(storage),
                ..Parts::standard(opts.encryption)
            };
            let so = SessionOptions {
                store: store.map(|s| Arc::new(s) as Arc<dyn membrane_engine::store::SessionStore>),
                // Fast resume keeps a bitfield of finished pieces next to the torrent list,
                // so a restart only spot-checks a few pieces instead of hashing everything.
                have_folder: opts.state_dir.clone(),
                blocking_at_once: opts.worker_threads.max(1),
                peer_limit: Some(opts.peers_per_torrent.max(1)),
                peer_limit_total: Some(opts.peers_total.max(1)),
                limits: LimitsConfig {
                    download_bps: opts.download_limit,
                    upload_bps: opts.upload_limit,
                },
                listen: Some(ListenerOptions {
                    mode: if opts.utp_only {
                        ListenerMode::UtpOnly
                    } else {
                        ListenerMode::TcpAndUtp
                    },
                    listen_addr: (std::net::Ipv6Addr::UNSPECIFIED, listen_port).into(),
                    ipv4_only,
                    enable_upnp_port_forwarding: opts.upnp,
                    ..Default::default()
                }),
                dial_tcp: !opts.utp_only,
                ipv4_only,
                pex: opts.enable_pex,
                lsd: opts.enable_lsd,
                peer_id: Some(membrane_engine::identity::peer_id_for(&opts.client_version)),
                client_name: Some(membrane_engine::identity::client_name_for(
                    &opts.client_version,
                )),
                record_swarm: opts.record_swarm.clone(),
                slow_writes: opts.slow_writes,
                check_both_hashes: opts.check_both_hashes,
                // The DHT routing table goes in the state folder with everything else, which
                // an uninstall knows about.
                dht: opts
                    .enable_dht
                    .then(|| membrane_engine::session::DhtOptions {
                        bootstrap: opts.dht_bootstrap.clone(),
                        persistence: opts.state_dir.as_ref().map(|d| {
                            membrane_engine::dht::DhtPersistenceConfig {
                                config_filename: Some(d.join("dht.json")),
                            }
                        }),
                        ..Default::default()
                    }),
                ..SessionOptions::new(opts.download_dir.clone(), parts)
            };
            Session::start(so).await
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

        // Restoring a big library parses every saved torrent at once and leaves megabytes
        // of freed memory behind (47 MB held for 22 MB in use, measured on a library of
        // 456,000 pieces): give it back as soon as the restore ends, not a minute later.
        {
            let session = Arc::downgrade(&session);
            rt.spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    match session.upgrade() {
                        Some(s) if s.restoring() => continue,
                        Some(_) => break,
                        None => return,
                    }
                }
                let _ = tokio::task::spawn_blocking(give_back_free_memory).await;
            });
        }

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
            listen_port: announced.unwrap_or(listen_port),
            port_moved,
            state_dir: opts.state_dir,
        })
    }

    /// Change the speed caps (bytes per second, `None` for no cap). Applies at once.
    pub fn set_limits(&self, down: Option<NonZeroU32>, up: Option<NonZeroU32>) {
        self.session.traffic.set_limits(LimitsConfig {
            download_bps: down,
            upload_bps: up,
        });
    }

    /// Saved torrents are still coming back after the start (in the background, so the
    /// window doesn't wait): the list isn't complete yet.
    pub fn restoring(&self) -> bool {
        self.session.restoring()
    }

    /// Bytes of piece data received and sent since the engine started, all torrents.
    pub fn transferred(&self) -> (u64, u64) {
        self.session.transferred()
    }

    pub fn port_status(&self) -> PortStatus {
        PortStatus {
            port: self.listen_port,
            moved: self.port_moved,
            reached: self.session.incoming_public() > 0,
        }
    }

    /// The folder torrents go to unless told otherwise.
    pub fn download_dir(&self) -> &std::path::Path {
        &self.download_dir
    }

    fn peers(&self) -> Vec<SocketAddr> {
        self.initial_peers.clone()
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
        self.add_then(req, |_| {});
    }

    /// [`add_with`](Self::add_with), then `done` on an engine thread with whether the
    /// torrent is in the list now (already there counts too).
    pub fn add_then(&self, req: AddRequest, done: impl FnOnce(bool) + Send + 'static) {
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
        let state_dir = self.state_dir.clone();
        let mut list = self.pending.lock().unwrap();
        let task = self.rt.spawn(async move {
            let result = async {
                if let (Some(have), Source::Bytes(b), Some(dir)) =
                    (&req.have_pieces, &req.source, &state_dir)
                {
                    seed_fast_resume(&session, dir, b, have);
                }
                let add = req.source.to_add_from()?;
                let output_folder = req.save_dir.map(|dir| match &req.root_folder {
                    Some(root) => dir.join(&*disk_name(root)),
                    None => dir,
                });
                let opts = AddOptions {
                    overwrite: true,
                    paused: req.paused,
                    only_files: req.only_files,
                    folder: output_folder,
                    peers: initial_peers,
                    sequential: req.sequential,
                    high_priority: req.high_files,
                    max_priority: req.max_files,
                    renamed: req.renamed,
                    reuse: req.reuse,
                    ..Default::default()
                };
                session.add(add, opts).await
            }
            .await;
            pending.lock().unwrap().retain(|p| p.id != id);
            done(result.is_ok());
            match result {
                Ok(Added::AlreadyListed(t)) => {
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
                let named = source.magnet_trackers();
                let add = source.to_add_from()?;
                let r = session.preview(add, initial_peers).await?;
                let file = membrane_engine::meta::AroundInfo::from_bytes(&r.torrent_bytes).ok();
                let named_seeds = source.magnet_web_seeds();
                let web_seeds: Vec<String> = match &file {
                    Some(f) => {
                        membrane_engine::webseed::collect(&f.url_list, &f.httpseeds, &named_seeds)
                    }
                    None => membrane_engine::webseed::collect::<&[u8]>(&[], &[], &named_seeds),
                }
                .into_iter()
                .map(|w| w.url.to_string())
                .collect();
                let tracker_count = {
                    let mut all: Vec<String> = named.clone();
                    if let Some(f) = &file {
                        all.extend(
                            f.trackers
                                .iter()
                                .filter_map(|b| std::str::from_utf8(b).ok())
                                .map(str::to_owned),
                        );
                    }
                    all.sort();
                    all.dedup();
                    all.len()
                };
                let existing = session.find(r.info_hash);
                let new_web_seeds: Vec<String> = match &existing {
                    Some(t) => {
                        let have = t.shared().web_seeds.read();
                        web_seeds
                            .iter()
                            .filter(|u| {
                                !have
                                    .iter()
                                    .any(|w| !w.removed() && w.seed.url.as_str() == u.as_str())
                            })
                            .cloned()
                            .collect()
                    }
                    None => Vec::new(),
                };
                let already_added = existing.is_some();
                let new_trackers = match &existing {
                    Some(t) => {
                        let mut offered = named;
                        if let Some(f) = &file {
                            offered.extend(
                                f.trackers
                                    .iter()
                                    .filter_map(|b| std::str::from_utf8(b).ok())
                                    .map(str::to_owned),
                            );
                        }
                        let have = t.shared().trackers.read();
                        let mut out: Vec<String> = Vec::new();
                        for u in offered {
                            let known = url::Url::parse(u.trim()).is_ok_and(|p| have.contains(&p));
                            if !known && !out.contains(&u) {
                                out.push(u);
                            }
                        }
                        out
                    }
                    None => Vec::new(),
                };
                let mut paths = Paths::default();
                let files: Vec<PreviewFile> = r
                    .info
                    .iter_file_details()
                    .enumerate()
                    .filter(|(_, fd)| !fd.attrs().padding)
                    .map(|(index, fd)| {
                        paths.push(fd.filename.iter_components());
                        PreviewFile { index, len: fd.len }
                    })
                    .collect();
                // Kept as long as the Add window is open.
                paths.shrink_to_fit();
                let name = r
                    .info
                    .name()
                    .map(|n| n.into_owned())
                    .unwrap_or_else(|| "torrent-content".into());
                let reuse = if already_added {
                    Vec::new()
                } else {
                    let collections = file
                        .as_ref()
                        .map(|f| f.collections.clone())
                        .unwrap_or_default();
                    session.find_reusable(&r.info, &collections)
                };
                Ok(Preview {
                    paths,
                    reuse,
                    // Padding doesn't count: a one-file v2 torrent has some after its file.
                    has_root_folder: r
                        .info
                        .iter_file_details()
                        .filter(|f| !f.attrs().padding)
                        .count()
                        > 1,
                    version: r.info.version(),
                    name,
                    info_hash: r.info_hash.as_string(),
                    already_added,
                    new_trackers,
                    new_web_seeds,
                    tracker_count,
                    web_seeds,
                    files,
                    torrent: r.torrent_bytes,
                })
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
                // A torrent paused during its check is still checking.
                let can_start = t.with_state(|s| match s {
                    membrane_engine::torrent::TorrentState::Paused(_)
                    | membrane_engine::torrent::TorrentState::Error(_) => true,
                    membrane_engine::torrent::TorrentState::Checking(_) => t.is_paused(),
                    _ => false,
                });
                if !can_start {
                    return;
                }
                if let Err(e) = session.resume(&t).await {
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

    /// A magnet link for a torrent: its info hashes, name and trackers. `None` for unknown
    /// or pending ids.
    ///
    /// `hashes` picks which info hashes a hybrid's link carries: `Hybrid` both (every client
    /// can use it), `V1` or `V2` only that one. A v1 torrent always gets its `btih`, a v2-only
    /// one its `btmh`.
    pub fn magnet_link(&self, id: usize, hashes: TorrentVersion) -> Option<String> {
        let t = self.torrents(&[id]).pop()?;
        let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
        let v2 = t.with_metadata(|m| m.info.info_hash_v2()).ok().flatten();
        let has_v1 = t.with_metadata(|m| m.info.is_v1()).unwrap_or(true);
        let mut xts = Vec::new();
        if has_v1 && (v2.is_none() || hashes != TorrentVersion::V2) {
            xts.push(format!("urn:btih:{}", t.info_hash().as_string()));
        }
        if let Some(v2) = v2
            && (!has_v1 || hashes != TorrentVersion::V1)
        {
            xts.push(format!("urn:btmh:1220{}", v2.as_string()));
        }
        let mut link = format!("magnet:?xt={}", xts.join("&xt="));
        if let Some(name) = t.name() {
            link.push_str("&dn=");
            link.push_str(&enc(&name));
        }
        let mut trackers: Vec<String> = t
            .shared()
            .trackers
            .read()
            .iter()
            .map(|u| u.to_string())
            .collect();
        trackers.sort();
        for u in trackers {
            link.push_str("&tr=");
            link.push_str(&enc(&u));
        }
        Some(link)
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
                match session.remove(id, delete_files).await {
                    Ok(left) => notices.lock().unwrap().extend(left_on_disk(left)),
                    Err(e) => {
                        tracing::warn!("removing {id} failed: {e:#}");
                        notices.lock().unwrap().push(format!(
                            "Could not remove: {}",
                            friendly_error(&format!("{e:#}"))
                        ));
                    }
                }
            });
        }
    }

    /// Names of some files, for a list that shows only a part of them: `files` are their
    /// `PieceFile::index`, going up.
    pub fn file_paths(&self, id: usize, files: &[u32]) -> Vec<String> {
        match self.torrents(&[id]).pop() {
            Some(t) => detail::some_paths(&t, files),
            None => Vec::new(),
        }
    }

    /// What the detail bubble shows for one torrent. `None` for unknown or pending ids.
    pub fn detail(&self, id: usize, want: Want) -> Option<Detail> {
        let t = self.torrents(&[id]).pop()?;
        let high = t.shared().kept.high_priority_files();
        let max = t.shared().kept.max_priority_files();
        Some(detail::build(
            &self.session,
            id,
            &t,
            want,
            &self.peer_speeds,
            (&max, &high),
        ))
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
        let files = file_paths(&t).ok()?;
        match file {
            Some(i) => files
                .into_iter()
                .find(|(k, _)| *k == i)
                .map(|(_, rel)| folder.join(rel)),
            None if files.len() == 1 => Some(folder.join(&files[0].1)),
            None => Some(folder),
        }
    }

    /// Set the priority of some files of a torrent. Skip stops them downloading;
    /// High fetches them before the others; Max fetches them before anything else, the
    /// other files waiting until they are done.
    pub fn set_priority(&self, id: usize, files: &[usize], priority: Priority) {
        let Some(t) = self.torrents(&[id]).pop() else {
            return;
        };
        let set: std::collections::HashSet<usize> = files.iter().copied().collect();
        let mut high = t.shared().kept.high_priority_files();
        high.retain(|i| !set.contains(i));
        if priority == Priority::High {
            high.extend_from_slice(files);
        }
        let mut max = t.shared().kept.max_priority_files();
        max.retain(|i| !set.contains(i));
        if priority == Priority::Max {
            max.extend_from_slice(files);
        }
        t.set_max_priority_files(max);
        t.set_high_priority_files(high);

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
        let session = self.session.clone();
        let notices = self.notices.clone();
        self.rt.spawn(async move {
            if only == before {
                // Only the priorities changed.
                session.save(&t).await;
                return;
            }
            if let Err(e) = session.set_only_files(&t, &only).await {
                tracing::warn!("changing files of {} failed: {e:#}", t.id());
                notices.lock().unwrap().push(format!(
                    "Could not change the files: {}",
                    friendly_error(&format!("{e:#}"))
                ));
            }
        });
    }

    /// Move a torrent's files to the folder `to` (what [`Engine::output_folder`] will
    /// say afterwards) and carry on from there, without checking every piece again. The
    /// torrent stays in the list, paused while its files move.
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
        self.rt.spawn(async move {
            let result = relocate(&session, t, to).await;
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
                if let Err(e) = session.recheck(&t).await {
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
            t.reannounce();
        }
    }

    /// Ask one tracker of a running torrent for peers now.
    pub fn reannounce_tracker(&self, id: usize, url: &str) {
        if let Some(t) = self.torrents(&[id]).pop() {
            t.reannounce_tracker(url);
        }
    }

    /// Download a torrent's pieces in order (or not). Saved in the state folder.
    pub fn set_sequential(&self, id: usize, on: bool) {
        if let Some(t) = self.torrents(&[id]).pop() {
            t.set_sequential(on);
            let session = self.session.clone();
            self.rt.spawn(async move { session.save(&t).await });
        }
    }

    /// Whether a torrent downloads its pieces in order.
    pub fn sequential(&self, id: usize) -> bool {
        self.torrents(&[id]).pop().is_some_and(|t| t.sequential())
    }

    /// A torrent's own speed caps (bytes per second, `None` for none), on top of the
    /// global ones. Not saved: the app sets them again after a start.
    pub fn set_torrent_limits(&self, id: usize, down: Option<NonZeroU32>, up: Option<NonZeroU32>) {
        if let Some(t) = self.torrents(&[id]).pop() {
            t.set_limits(LimitsConfig {
                download_bps: down,
                upload_bps: up,
            });
        }
    }

    /// Rename one file of a torrent on disk (`name` is the new file name; it stays in
    /// its folder). The torrent is paused while the file isn't open, and carries on with
    /// its progress. `done` runs on an engine thread.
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
        let names = file_paths(&t).unwrap_or_default();
        let rel = match names.iter().find(|(k, _)| *k == file) {
            Some((_, rel)) => rel.clone(),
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
        // Another file of the torrent may have that name and not be on disk yet (skipped).
        // In any case, without a lower-case copy of every name.
        let same = |p: &std::path::Path| {
            let lower = |c: char| c.to_lowercase();
            let (p, new) = (p.to_string_lossy(), new_rel.to_string_lossy());
            (p.chars().flat_map(lower)).eq(new.chars().flat_map(lower))
        };
        if names.iter().any(|(k, p)| *k != file && same(p)) {
            done(Err(anyhow::anyhow!("a file named {name} is already there")));
            return;
        }
        let original = t
            .with_metadata(|m| m.file_infos.get(file).map(|f| f.relative_filename.clone()))
            .ok()
            .flatten();
        let session = self.session.clone();
        self.rt.spawn(async move {
            let (s, handle) = (session.clone(), t.clone());
            let result = session
                .change_files(&t, move |from, renamed| {
                    let (src, dst) = (from.join(&rel), from.join(&new_rel));
                    let keep = s.shared_files(&handle).contains(&file);
                    // A file that isn't the torrent's keeps its name; the torrent makes its
                    // own under the new one.
                    let there = std::fs::symlink_metadata(&src).is_ok()
                        && s.in_the_way(&handle).as_ref() != Some(&src);
                    if !there && std::fs::symlink_metadata(&dst).is_ok() {
                        let e = anyhow::anyhow!("a file named {name} is already there");
                        return (from, Err(e));
                    }
                    if there && let Err(e) = files::move_file(&src, &dst, keep) {
                        return (
                            from,
                            Err(e).with_context(|| format!("renaming {}", src.display())),
                        );
                    }
                    // Back to the torrent's own name: no entry needed.
                    if original.as_ref() == Some(&new_rel) {
                        renamed.remove(&file);
                    } else {
                        renamed.insert(file, new_rel);
                    }
                    (from, Ok(()))
                })
                .await;
            done(result);
        });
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
                let blocking = membrane_engine::tasks::Blocking::new(1);
                let opts = membrane_engine::meta::CreateTorrentOptions {
                    version: req.version,
                    name: req.name.as_deref(),
                    trackers: req.trackers.clone(),
                    piece_length: req.piece_length,
                    private: req.private,
                    comment: req.comment.as_deref(),
                    web_seeds: req.web_seeds.clone(),
                    // Torrents already sharing these files (BEP 38), so others who have
                    // one of them can reuse its files.
                    similar: if req.private {
                        Vec::new()
                    } else {
                        session.similar_for(&req.path)
                    },
                    progress: Some(&progress),
                };
                let made =
                    membrane_engine::meta::create_torrent(&req.path, opts, &blocking).await?;
                let bytes = made.as_bytes()?;
                tokio::fs::write(&req.save_to, &bytes)
                    .await
                    .with_context(|| format!("writing {}", req.save_to.display()))?;
                if req.seed {
                    let opts = AddOptions {
                        overwrite: true,
                        folder: Some(made.output_folder.clone()),
                        ..Default::default()
                    };
                    session.add(AddFrom::File(bytes), opts).await?;
                }
                anyhow::Ok(req.save_to.clone())
            }
            .await;
            done(result);
        });
        PreviewTask(task.abort_handle())
    }

    /// Remove a tracker from a torrent; it is no longer asked for peers.
    pub fn remove_tracker(&self, id: usize, url: &str) {
        let Some(t) = self.torrents(&[id]).pop() else {
            return;
        };
        let Ok(url) = url::Url::parse(url) else {
            return;
        };
        let session = self.session.clone();
        self.rt.spawn(async move {
            session.remove_tracker(&t, &url).await;
        });
    }

    /// Add a tracker to a torrent. Errors end up in [`Engine::take_notices`]; one already
    /// there is only mentioned when `say_duplicate` (a pasted list skips them quietly).
    pub fn add_tracker(&self, id: usize, url: &str, say_duplicate: bool) {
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
                Ok(false) if say_duplicate => notices
                    .lock()
                    .unwrap()
                    .push("That tracker is already in the list.".into()),
                Ok(false) => {}
                Err(e) => notices.lock().unwrap().push(format!(
                    "Could not add the tracker: {}",
                    friendly_error(&format!("{e:#}"))
                )),
            }
        });
    }

    /// Add a web seed to a torrent. Errors end up in [`Engine::take_notices`].
    pub fn add_web_seed(&self, id: usize, url: &str, say_duplicate: bool) {
        let Some(t) = self.torrents(&[id]).pop() else {
            return;
        };
        let url = url.trim();
        let parsed = match url::Url::parse(url) {
            Ok(u) if matches!(u.scheme(), "http" | "https") && u.host().is_some() => u,
            _ => {
                self.notice(format!(
                    "Not a web seed address: {url}. It starts with http:// or https://."
                ));
                return;
            }
        };
        let session = self.session.clone();
        let notices = self.notices.clone();
        self.rt.spawn(async move {
            match session.add_web_seed(&t, parsed).await {
                Ok(true) => {}
                Ok(false) if say_duplicate => notices
                    .lock()
                    .unwrap()
                    .push("That web seed is already in the list.".into()),
                Ok(false) => {}
                Err(e) => notices.lock().unwrap().push(format!(
                    "Could not add the web seed: {}",
                    friendly_error(&format!("{e:#}"))
                )),
            }
        });
    }

    /// Remove a web seed from a torrent.
    pub fn remove_web_seed(&self, id: usize, url: &str) {
        let Some(t) = self.torrents(&[id]).pop() else {
            return;
        };
        let Ok(url) = url::Url::parse(url) else {
            return;
        };
        let session = self.session.clone();
        self.rt.spawn(async move {
            session.remove_web_seed(&t, &url).await;
        });
    }

    fn torrents(&self, ids: &[usize]) -> Vec<Arc<Torrent>> {
        ids.iter()
            .filter(|&&id| id < PENDING_ID_BASE)
            .filter_map(|&id| self.session.get(id))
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
                trackers: Vec::new(),
                private: false,
                partial: None,
                swarm: None,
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
            // Writes go through the engine's background flusher; give it a moment.
            session.with_torrents(|it| it.for_each(|(_, t)| t.flush_have_pieces()));
            tokio::time::sleep(Duration::from_millis(300)).await;
            let _ = tokio::time::timeout(Duration::from_secs(2), session.stop()).await;
        });
    }
}

async fn relocate(session: &Arc<Session>, t: Arc<Torrent>, to: PathBuf) -> anyhow::Result<PathBuf> {
    if t.output_folder() == to {
        return Ok(to);
    }
    let names = file_paths(&t)?;
    let dest = to.clone();
    let (s, handle) = (session.clone(), t.clone());
    session
        .change_files(&t, move |from, _| {
            // If moving failed part way, it carries on where the files are now (the move
            // puts back what it had moved before it gives up).
            let shared = s.shared_files(&handle);
            // One that stopped the torrent because it isn't its own stays.
            let not_ours = s.in_the_way(&handle);
            let files: Vec<files::Moving> = (names.into_iter())
                .filter(|(_, name)| not_ours != Some(from.join(name)))
                .map(|(i, name)| files::Moving {
                    name,
                    keep: shared.contains(&i),
                })
                .collect();
            match files::move_files(&from, &dest, &files, s.has_own_folder(&handle)) {
                Ok(()) => (dest, Ok(())),
                Err(e) => (from, Err(e)),
            }
        })
        .await?;
    Ok(to)
}

/// What to say about files that stayed when a torrent was removed with its files.
fn left_on_disk(left: membrane_engine::session::Removed) -> Option<String> {
    let files = |n: usize| match n {
        1 => "1 file".to_owned(),
        n => format!("{n} files"),
    };
    let mut parts = Vec::new();
    if left.shared > 0 {
        parts.push(format!("kept {} another torrent uses", files(left.shared)));
    }
    if left.not_ours > 0 {
        let n = files(left.not_ours);
        parts.push(format!("kept {n} that didn't come from the torrent"));
    }
    if left.failed > 0 {
        parts.push(format!("could not delete {}", files(left.failed)));
    }
    (!parts.is_empty()).then(|| format!("Removed: {}", parts.join(", ")))
}

/// Every file of a torrent as (index, path inside its folder), padding left out and
/// renamed files under their new names.
fn file_paths(t: &Torrent) -> anyhow::Result<Vec<(usize, PathBuf)>> {
    let renamed = t.shared().renamed_files();
    t.with_metadata(|m| {
        m.info
            .iter_file_details()
            .enumerate()
            .filter(|(_, f)| !f.attrs().padding)
            .map(|(i, f)| {
                (
                    i,
                    renamed
                        .get(&i)
                        .cloned()
                        .unwrap_or_else(|| f.filename.to_pathbuf()),
                )
            })
            .collect()
    })
    .context("the torrent has no file list yet")
}

/// A new file name must be a plain name, not a path, and valid on Windows and Linux.
pub fn check_file_name(name: &str) -> anyhow::Result<()> {
    if name.is_empty() || name == "." || name == ".." {
        anyhow::bail!("the name is empty");
    }
    if let Some(c) = name.chars().find(|c| {
        matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()
    }) {
        anyhow::bail!("a file name can't contain {c}");
    }
    if name.ends_with(' ') || name.ends_with('.') {
        anyhow::bail!("a file name can't end with a space or a dot");
    }
    Ok(())
}

/// A torrent to make from files on disk.
#[derive(Debug, Clone)]
pub struct CreateRequest {
    /// The file or folder to share.
    pub path: PathBuf,
    pub trackers: Vec<String>,
    /// Web seeds (BEP 19): http or https addresses of the same files.
    pub web_seeds: Vec<String>,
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
    /// v1, v2 or hybrid. The app makes hybrids: every client can use them, and v2 clients
    /// also get per-file hashes.
    pub version: TorrentVersion,
}

fn row(id: usize, t: &Torrent) -> TorrentRow {
    let stats = t.stats();
    let name = t
        .name()
        .unwrap_or_else(|| format!("{:?}", t.info_hash()).chars().take(16).collect());

    let (down, up, live, seen) = match &stats.live {
        Some(l) => (
            l.download_bps as f64,
            l.upload_bps as f64,
            l.peers.live,
            l.peers.seen,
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
            .with_metadata(|m| match m.info.is_multi_file() {
                true => Shape::Folder,
                false => Shape::File(
                    m.file_infos
                        .first()
                        .map(|f| f.relative_filename.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                ),
            })
            .unwrap_or_default(),
        trackers: tracker_hosts(t.shared().trackers.read().iter()),
        private: t.with_metadata(|m| m.info.private()).unwrap_or(false),
        partial: (status == Status::Seeding)
            .then(|| partial_seed(t))
            .flatten(),
        swarm: matches!(status, Status::Paused | Status::Queued)
            .then(|| swarm_counts(t))
            .flatten(),
    }
}

/// The most seeders and leechers any tracker counted (last answer or scrape), or the DHT's
/// scrape estimated (BEP 33).
fn swarm_counts(t: &Torrent) -> Option<(u32, u32)> {
    let report = t.shared().kept.tracker_report.snapshot();
    let dht = detail::dht_scrape(t);
    let seeds = report
        .iter()
        .filter_map(|r| r.seeders)
        .chain(dht.map(|d| d.0))
        .max();
    let leeches = report
        .iter()
        .filter_map(|r| r.leechers)
        .chain(dht.map(|d| d.1))
        .max();
    match (seeds, leeches) {
        (None, None) => None,
        (s, l) => Some((s.unwrap_or(0), l.unwrap_or(0))),
    }
}

/// A seeding torrent with skipped files: (files it downloads, files in the torrent).
fn partial_seed(t: &Torrent) -> Option<(usize, usize)> {
    let picked = detail::picked_files(t)?;
    t.with_metadata(|m| {
        let files = m.file_infos.iter().enumerate();
        let (mut wanted, mut all) = (0, 0);
        for (i, _) in files.filter(|(_, f)| !f.attrs.padding) {
            all += 1;
            wanted += usize::from(picked.get(i).copied().unwrap_or(false));
        }
        (wanted < all).then_some((wanted, all))
    })
    .ok()
    .flatten()
}

/// Host names of tracker addresses, A to Z, each once.
fn tracker_hosts<'a>(urls: impl Iterator<Item = &'a url::Url>) -> Vec<String> {
    let mut hosts: Vec<String> = urls
        .filter_map(|u| u.host_str().map(str::to_ascii_lowercase))
        .collect();
    hosts.sort();
    hosts.dedup();
    hosts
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
    if lower.contains("files in the way") {
        return "A different file with its name is already there".into();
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
                "fatal error: files changed: \"/x/Starfall/a.flac\" was changed by another program"
            ),
            "Files changed by another program"
        );
        assert_eq!(
            friendly_error(
                "error opening \"/mnt/usb/Moonforge.iso\": No such file or directory (os error 2)"
            ),
            "Save folder missing"
        );
        assert_eq!(
            friendly_error("files in the way: \"/x/Starfall.iso\" is a different file"),
            "A different file with its name is already there"
        );
        assert_eq!(
            friendly_error("tracker said: unregistered torrent"),
            "Unregistered torrent"
        );
    }
}
