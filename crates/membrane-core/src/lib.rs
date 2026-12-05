//! Membrane's torrent engine.
//!
//! Owns a small tokio runtime and a librqbit [`Session`], and hands the UI
//! plain snapshots of every torrent. The UI never touches librqbit types.

use std::{net::SocketAddr, num::NonZeroU32, path::PathBuf, sync::Arc, time::Duration};

use anyhow::Context;
use librqbit::{
    AddTorrent, AddTorrentOptions, ListenerMode, ListenerOptions, ManagedTorrent, Session,
    SessionOptions, TorrentStatsState, limits::LimitsConfig,
};
use tokio::runtime::Runtime;

mod memory;
pub use memory::{Memory, process_memory};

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
        }
    }
}

/// What the status pill in the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Checking files or fetching metadata.
    Queued,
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
    pub error: Option<String>,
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

/// The running engine. Dropping it stops the session.
pub struct Engine {
    rt: Runtime,
    session: Arc<Session>,
    initial_peers: Vec<SocketAddr>,
}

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
                fastresume: false,
                persistence: None,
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

        Ok(Self {
            rt,
            session,
            initial_peers: opts.initial_peers,
        })
    }

    /// Add a magnet link, an http(s) URL to a .torrent, or a local .torrent path.
    /// Returns immediately; the torrent shows up in [`Engine::snapshot`] once added.
    pub fn add(&self, source: &str) {
        let session = self.session.clone();
        let source = source.to_owned();
        let initial_peers = (!self.initial_peers.is_empty()).then(|| self.initial_peers.clone());
        self.rt.spawn(async move {
            let add = if source.starts_with("magnet:")
                || source.starts_with("http://")
                || source.starts_with("https://")
            {
                AddTorrent::from_url(source.clone())
            } else {
                match AddTorrent::from_local_filename(&source) {
                    Ok(a) => a,
                    Err(e) => {
                        tracing::warn!("cannot read {source}: {e:#}");
                        return;
                    }
                }
            };
            let opts = AddTorrentOptions {
                overwrite: true,
                initial_peers,
                ..Default::default()
            };
            if let Err(e) = session.add_torrent(add, Some(opts)).await {
                tracing::warn!("adding {source} failed: {e:#}");
            }
        });
    }

    /// Current state of every torrent, in the order they were added.
    pub fn snapshot(&self) -> Vec<TorrentRow> {
        let mut rows = self
            .session
            .with_torrents(|it| it.map(|(id, t)| row(id, t)).collect::<Vec<_>>());
        rows.sort_by_key(|r| r.id);
        rows
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let session = self.session.clone();
        self.rt.block_on(async move {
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
        TorrentStatsState::Initializing { .. } => Status::Queued,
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
        error: stats.error,
    }
}
