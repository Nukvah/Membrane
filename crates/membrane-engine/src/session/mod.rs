//! Membrane's torrent session: the list of torrents, the listeners, DHT,
//! local discovery and UPnP, and what the app asks of its torrents. It grew out of
//! librqbit's `Session` (Apache-2.0, see `LICENSE-librqbit` in this crate); the running torrents themselves are
//! [`crate::torrent`]'s. Saved torrents come from the store (`crate::store`) through
//! `SessionOptions::membrane_store`.
//!
//! - [`start`]: starting a session and bringing back the saved torrents.
//! - [`add`]: adding torrents (files, URLs, magnet links).
//! - [`remove`]: removing them.
//! - [`torrents`]: pause, resume, recheck, trackers, files, Move and Rename.
//! - [`peers`]: where a torrent finds peers.
//! - [`incoming`]: peers that connect to us.

mod add;
mod incoming;
mod peers;
mod remove;
mod start;
mod torrents;

pub use add::{AddTorrent, AddTorrentOptions, AddTorrentResponse, ListOnlyResponse};

use crate::torrent::PeerStream;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use crate::dht::{Dht, DhtPersistenceConfig};
use crate::meta::Id20;
use crate::net::lsd::LocalServiceDiscovery;
use crate::net::{ConnectionKind, ConnectionOptions, ListenerOptions, connect::Connector};
use crate::storage::BoxStorageFactory;
use crate::store::SessionStore;
use crate::tasks::BlockingSpawner;
use crate::tasks::spawn_with_cancel;
use crate::torrent::{TorrentHandle, TorrentMetadata};
use crate::tracker::Trackers;
use crate::traffic::{LimitsConfig, Traffic, TrafficFactory};
use crate::wire::PeerConnectionOptions;
use parking_lot::RwLock;
use tokio_util::sync::{CancellationToken, DropGuard};
use tracing::debug;

pub type TorrentId = usize;

/// A torrent named by its id in the list or by its info hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TorrentIdOrHash {
    Id(TorrentId),
    Hash(Id20),
}

impl From<TorrentId> for TorrentIdOrHash {
    fn from(id: TorrentId) -> Self {
        Self::Id(id)
    }
}

impl From<Id20> for TorrentIdOrHash {
    fn from(hash: Id20) -> Self {
        Self::Hash(hash)
    }
}

#[derive(Default)]
pub struct SessionDatabase {
    torrents: HashMap<TorrentId, TorrentHandle>,
}

impl SessionDatabase {
    fn add_torrent(&mut self, torrent: TorrentHandle, id: TorrentId) {
        self.torrents.insert(id, torrent);
    }
}

pub struct Session {
    // Core state and services
    pub(crate) db: RwLock<SessionDatabase>,
    next_id: AtomicUsize,
    pub(crate) have_store: Arc<dyn crate::store::have::HaveStore>,
    spawner: BlockingSpawner,

    // Network
    peer_id: Id20,
    announce_port: Option<u16>,
    listen_addr: Option<SocketAddr>,
    dht: Option<Dht>,
    pub(crate) connector: Arc<Connector>,
    pub(crate) reqwest_client: reqwest::Client,
    membrane_trackers: Arc<dyn Trackers>,
    disable_trackers: bool,

    // Lifecycle management
    cancellation_token: CancellationToken,
    _cancellation_token_drop_guard: DropGuard,

    // Runtime settings
    output_folder: PathBuf,
    peer_opts: PeerConnectionOptions,
    default_storage_factory: Option<BoxStorageFactory>,
    persistence: Option<Arc<dyn SessionStore>>,
    trackers: HashSet<url::Url>,

    lsd: Option<LocalServiceDiscovery>,

    // Limits and throttling
    pub(crate) concurrent_initialize_semaphore: Arc<tokio::sync::Semaphore>,
    /// The session's speed caps and byte counts (membrane-engine).
    pub traffic: Arc<dyn Traffic>,
    membrane_traffic: Arc<dyn TrafficFactory>,
    membrane_picker: Arc<dyn crate::picker::PiecePickerFactory>,
    membrane_choker: Arc<dyn crate::choke::ChokerFactory>,
    pub(crate) membrane_wire: Arc<dyn crate::wire::PeerWire>,
    membrane_metadata: Arc<dyn crate::exchange::MetadataFetcher>,
    pub(crate) membrane_pex: Arc<dyn crate::exchange::PeerExchange>,

    // Monitoring / tracing / logging
    root_span: Option<tracing::Span>,

    pub ipv4_only: bool,
    pub peer_limit: Option<usize>,
    /// Shared by all torrents: limits live peer connections across the session.
    pub(crate) global_peer_semaphore: Option<Arc<tokio::sync::Semaphore>>,
    /// The session's peer limit, for swarm recordings.
    pub(crate) membrane_peer_limit_total: Option<usize>,
    /// Where swarm recordings go; `None`: not recording.
    pub(crate) membrane_record_swarm: Option<PathBuf>,
    /// Super-seeding (`torrent::live::superseed`) switched off.
    pub(crate) membrane_no_super_seed: bool,
    /// Block writes wait this long first (`SessionOptions::slow_writes`).
    pub(crate) membrane_slow_writes: Option<Duration>,
    client_name_and_version: String,
    /// Peer exchange switched off.
    pub(crate) membrane_disable_pex: bool,
    /// Handshakes read from incoming connections from public addresses.
    /// Any at all means the listening port is reachable from the internet.
    membrane_incoming_public: AtomicU64,
    /// Magnet links whose metadata is being fetched: where peers that connect for them go.
    pub(crate) membrane_fetching: parking_lot::Mutex<
        HashMap<Id20, tokio::sync::mpsc::UnboundedSender<crate::exchange::IncomingPeer>>,
    >,
    /// Saved torrents are still being added back after the start.
    pub(crate) membrane_restoring: std::sync::atomic::AtomicBool,
    /// Our address on the internet, as peers on it say they see us (`yourip`): peer exchange
    /// names it back to us, and dialing it would reach ourselves.
    pub(crate) membrane_my_public_ips: parking_lot::Mutex<Vec<std::net::IpAddr>>,
    /// Checks a torrent's files when it starts.
    pub(crate) membrane_checker: Arc<dyn crate::storage::check::TorrentChecker>,
}

/// Configuration for the DHT subsystem.
/// Set to `None` in `SessionOptions::dht` to disable DHT entirely.
pub struct DhtSessionConfig {
    /// Bootstrap nodes (host:port or ip:port). Uses built-in defaults if None.
    pub bootstrap_addrs: Option<Vec<String>>,
    /// The DHT listen port, when there is no uTP listener to share a port with.
    /// Priority: this explicit port -> persisted port
    /// (when persistence is enabled) -> random. The bind IP is derived from
    /// `SessionOptions::ipv4_only` (`0.0.0.0` if true, `[::]` otherwise).
    pub port: Option<u16>,
    /// Persistence behavior. If None, persistence is disabled.
    pub persistence: Option<DhtPersistenceConfig>,
}

impl Default for DhtSessionConfig {
    fn default() -> Self {
        Self {
            bootstrap_addrs: None,
            port: None,
            persistence: Some(DhtPersistenceConfig::default()),
        }
    }
}

pub struct SessionOptions {
    /// Saves the torrents so they come back on the next start
    /// (membrane-engine's `store`). `None`: nothing is kept.
    pub membrane_store: Option<Arc<dyn SessionStore>>,

    /// The folder for each torrent's finished-pieces file (`<info hash>.bitv`),
    /// so a restart spot-checks a few pieces instead of hashing everything. `None`: every
    /// start checks the files.
    pub fastresume_folder: Option<PathBuf>,

    /// Checks a torrent's files when it starts (membrane-engine). Required.
    pub membrane_checker: Option<Arc<dyn crate::storage::check::TorrentChecker>>,

    /// Paces and counts traffic (membrane-engine). Required.
    pub membrane_traffic: Option<Arc<dyn TrafficFactory>>,

    /// Picks the pieces to download (membrane-engine). Required.
    pub membrane_picker: Option<Arc<dyn crate::picker::PiecePickerFactory>>,

    /// Decides which peers we upload to (membrane-engine). Required.
    pub membrane_choker: Option<Arc<dyn crate::choke::ChokerFactory>>,
    /// The peer connections themselves, with the Encryption setting
    /// (membrane-engine's `wire`). Required.
    pub membrane_wire: Option<Arc<dyn crate::wire::PeerWire>>,
    /// Tracker announces and the Trackers tab report (membrane-engine's
    /// `tracker`). Required.
    pub membrane_trackers: Option<Arc<dyn crate::tracker::TrackersFactory>>,
    /// Fetches a magnet link's metadata from peers (membrane-engine's
    /// `exchange`). Required.
    pub membrane_metadata: Option<Arc<dyn crate::exchange::MetadataFetcher>>,
    /// Peer exchange (membrane-engine's `exchange`). Required.
    pub membrane_pex: Option<Arc<dyn crate::exchange::PeerExchange>>,

    /// DHT configuration. Set to None to disable DHT entirely.
    /// Defaults to DHT enabled with persistence.
    pub dht: Option<DhtSessionConfig>,

    /// Disable tracker communication
    pub disable_trackers: bool,

    /// The peer ID to use. If not specified, a random one will be generated.
    pub peer_id: Option<Id20>,

    /// Options for listening on TCP and/or uTP for incoming connections.
    pub listen: Option<ListenerOptions>,
    /// Options for connecting to peers (for outgiong connections).
    pub connect: Option<ConnectionOptions>,

    /// Required: the torrents' files on disk.
    pub default_storage_factory: Option<BoxStorageFactory>,

    pub cancellation_token: Option<CancellationToken>,

    /// how many concurrent torrent initializations can happen
    pub concurrent_init_limit: Option<usize>,

    /// How many blocking threads does the tokio runtime have.
    /// Will limit blocking work to that number to avoid starving the runtime.
    pub runtime_worker_threads: Option<usize>,

    /// the root span to use. If not set will be None.
    pub root_span: Option<tracing::Span>,

    pub ratelimits: LimitsConfig,

    // The list of tracker URLs to always use for each torrent.
    pub trackers: HashSet<url::Url>,

    /// Default peer limit per torrent.
    pub peer_limit: Option<usize>,

    /// Most live peer connections across all torrents. None means no session-wide limit.
    pub peer_limit_total: Option<usize>,

    /// Disable LSD multicast
    pub disable_local_service_discovery: bool,

    /// Don't swap peer lists with peers (ut_pex).
    pub disable_pex: bool,

    /// Force IPv4 only.
    pub ipv4_only: bool,

    /// Override the client name and version used in User-Agent headers and
    /// peer extended handshakes. Defaults to "Membrane X.Y.Z" (the engine crate's version).
    pub client_name_and_version: Option<String>,

    /// Record the swarm of each torrent that downloads into this folder (see
    /// `crate::record`). `None`: off.
    pub record_swarm: Option<PathBuf>,

    /// Never super-seed: a torrent that starts complete says "have all" at once (see
    /// `torrent::live::superseed`). For tests of the plain seeding messages.
    pub no_super_seed: bool,

    /// Every block write waits this long first, like a busy disk. For the bench: a peer
    /// that drops while a block waits to be written must not lose the block.
    pub slow_writes: Option<Duration>,
}

impl Default for SessionOptions {
    fn default() -> Self {
        Self {
            membrane_store: None,
            fastresume_folder: None,
            membrane_checker: None,
            membrane_traffic: None,
            membrane_picker: None,
            membrane_choker: None,
            membrane_wire: None,
            membrane_trackers: None,
            membrane_metadata: None,
            membrane_pex: None,
            dht: Some(DhtSessionConfig::default()),
            disable_trackers: false,
            peer_id: None,
            listen: None,
            connect: None,
            default_storage_factory: None,
            cancellation_token: None,
            concurrent_init_limit: None,
            runtime_worker_threads: None,
            root_span: None,
            ratelimits: LimitsConfig::default(),
            trackers: HashSet::new(),
            peer_limit: None,
            peer_limit_total: None,
            disable_local_service_discovery: false,
            disable_pex: false,
            ipv4_only: false,
            no_super_seed: false,
            slow_writes: None,
            client_name_and_version: None,
            record_swarm: None,
        }
    }
}

pub(crate) struct CheckedIncomingConnection {
    pub kind: ConnectionKind,
    pub addr: SocketAddr,
    /// The streams, the handshake and what was read past it.
    pub accepted: crate::wire::Accepted,
}

impl Session {
    pub fn cancellation_token(&self) -> &CancellationToken {
        &self.cancellation_token
    }

    pub fn client_name_and_version(&self) -> &str {
        &self.client_name_and_version
    }

    /// How many peers on public addresses have connected to us so far.
    pub fn membrane_incoming_public(&self) -> u64 {
        self.membrane_incoming_public.load(Ordering::Relaxed)
    }

    /// Bytes of piece data received and sent by all torrents since the
    /// session started, as counted where caps are applied (blocks not asked for count too:
    /// they cost data all the same).
    pub fn membrane_transferred(&self) -> (u64, u64) {
        self.traffic.transferred()
    }

    /// Local service discovery runs.
    pub(crate) fn has_lsd(&self) -> bool {
        self.lsd.is_some()
    }

    pub fn get_dht(&self) -> Option<&Dht> {
        self.dht.as_ref()
    }

    fn merge_peer_opts(&self, other: Option<PeerConnectionOptions>) -> PeerConnectionOptions {
        let other = match other {
            Some(o) => o,
            None => self.peer_opts,
        };
        PeerConnectionOptions {
            connect_timeout: other.connect_timeout.or(self.peer_opts.connect_timeout),
            read_write_timeout: other
                .read_write_timeout
                .or(self.peer_opts.read_write_timeout),
            keep_alive_interval: other
                .keep_alive_interval
                .or(self.peer_opts.keep_alive_interval),
            max_request_window: other
                .max_request_window
                .or(self.peer_opts.max_request_window),
        }
    }

    /// Spawn a task in the context of the session.
    #[track_caller]
    pub fn spawn(
        &self,
        span: tracing::Span,
        name: impl Into<Cow<'static, str>>,
        fut: impl std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
    ) {
        spawn_with_cancel(span, name, self.cancellation_token.clone(), fut);
    }

    /// Saved torrents are still coming back after the start: the list isn't complete yet.
    pub fn membrane_restoring(&self) -> bool {
        self.membrane_restoring.load(Ordering::Acquire)
    }

    pub(crate) fn rs(&self) -> Option<tracing::Id> {
        self.root_span.as_ref().and_then(|s| s.id())
    }

    /// Stop the session and all managed tasks.
    pub async fn stop(&self) {
        let torrents = self
            .db
            .read()
            .torrents
            .values()
            .cloned()
            .collect::<Vec<_>>();
        for torrent in torrents {
            if let Err(e) = torrent.pause() {
                debug!("error pausing torrent: {e:#}");
            }
        }
        self.cancellation_token.cancel();
        // this sucks, but hopefully will be enough
        tokio::time::sleep(Duration::from_secs(1)).await;
    }

    /// Run a callback given the currently managed torrents.
    pub fn with_torrents<R>(
        &self,
        callback: impl Fn(&mut dyn Iterator<Item = (TorrentId, &TorrentHandle)>) -> R,
    ) -> R {
        callback(&mut self.db.read().torrents.iter().map(|(id, t)| (*id, t)))
    }

    pub fn get(&self, id: TorrentIdOrHash) -> Option<TorrentHandle> {
        match id {
            TorrentIdOrHash::Id(id) => self.db.read().torrents.get(&id).cloned(),
            TorrentIdOrHash::Hash(id) => self.db.read().torrents.iter().find_map(|(_, v)| {
                if v.info_hash() == id {
                    Some(v.clone())
                } else {
                    None
                }
            }),
        }
    }

    pub fn listen_addr(&self) -> Option<SocketAddr> {
        self.listen_addr
    }

    pub fn announce_port(&self) -> Option<u16> {
        self.announce_port
    }

    /// A peer on the internet says it sees us at `ip`. A few are kept (a peer may be wrong,
    /// and we may have more than one, IPv4 and IPv6).
    pub(crate) fn seen_as(&self, ip: std::net::IpAddr) {
        if !crate::torrent::info::is_public_ip(ip) {
            return;
        }
        let mut mine = self.membrane_my_public_ips.lock();
        if !mine.contains(&ip) {
            if mine.len() >= 4 {
                mine.remove(0);
            }
            mine.push(ip);
        }
    }

    /// Our public address in `peer`'s family, as others see it: the DHT's view first (many
    /// nodes agree on it), then what peers said. For canonical peer priority (BEP 40).
    pub(crate) fn my_public_addr_for(&self, peer: SocketAddr) -> Option<SocketAddr> {
        let v4 = match peer.ip() {
            std::net::IpAddr::V4(_) => true,
            std::net::IpAddr::V6(a) => a.to_ipv4_mapped().is_some(),
        };
        let port = self.announce_port.or(self.listen_addr.map(|a| a.port()))?;
        let from_dht = self.dht.as_ref().map(|d| d.public_ips()).unwrap_or_default();
        let from_peers = self.membrane_my_public_ips.lock().clone();
        from_dht
            .into_iter()
            .chain(from_peers.into_iter().rev())
            .find(|ip| ip.is_ipv4() == v4)
            .map(|ip| SocketAddr::new(ip, port))
    }

    /// `addr` is us: our public address with our port.
    pub(crate) fn is_me(&self, addr: SocketAddr) -> bool {
        let port = self.announce_port.or(self.listen_addr.map(|a| a.port()));
        Some(addr.port()) == port
            && (self.membrane_my_public_ips.lock().contains(&addr.ip())
                || self
                    .dht
                    .as_ref()
                    .is_some_and(|d| d.public_ips().contains(&addr.ip())))
    }
}

pub(crate) struct ResolveMagnetResult {
    pub metadata: TorrentMetadata,
    pub peer_rx: PeerStream,
    pub seen_peers: Vec<SocketAddr>,
    /// Peers that connected to us during the fetch, for the torrent to take over.
    pub held: Vec<crate::exchange::HeldPeer>,
}
