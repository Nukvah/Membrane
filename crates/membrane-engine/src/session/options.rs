//! What a session is started with: the parts it runs torrents with, and its settings.

use std::{path::PathBuf, sync::Arc, time::Duration};

use crate::choke::ChokerFactory;
use crate::dht::DhtPersistenceConfig;
use crate::exchange::{MetadataFetcher, PeerExchange};
use crate::meta::Id20;
use crate::net::ListenerOptions;
use crate::picker::PiecePickerFactory;
use crate::storage::check::TorrentChecker;
use crate::storage::{BoxStorageFactory, StorageFactoryExt};
use crate::store::SessionStore;
use crate::tracker::TrackersFactory;
use crate::traffic::{LimitsConfig, TrafficFactory};
use crate::wire::{Encryption, PeerWire};

/// The parts a session runs its torrents with, one per seam (see each module's `seam`).
/// [`Parts::standard`] gives Membrane's own; the bench and the tests swap single parts.
pub struct Parts {
    /// The torrents' files on disk, unless a torrent is added with its own.
    pub storage: BoxStorageFactory,
    /// Checks a torrent's files when it starts.
    pub checker: Arc<dyn TorrentChecker>,
    /// Paces and counts traffic.
    pub traffic: Arc<dyn TrafficFactory>,
    /// Picks the pieces to download.
    pub picker: Arc<dyn PiecePickerFactory>,
    /// Decides which peers we upload to.
    pub choker: Arc<dyn ChokerFactory>,
    /// The peer connections, with their encryption.
    pub wire: Arc<dyn PeerWire>,
    /// Tracker announces, scrapes and the Trackers tab report.
    pub trackers: Arc<dyn TrackersFactory>,
    /// A magnet link's metadata from peers.
    pub metadata: Arc<dyn MetadataFetcher>,
    /// Peer exchange.
    pub pex: Arc<dyn PeerExchange>,
}

impl Parts {
    /// Membrane's own parts: plain files, the full check, tit-for-tat, peer connections
    /// encrypted as `encryption` says.
    pub fn standard(encryption: Encryption) -> Self {
        Self {
            storage: crate::storage::FileStorageFactory::default().boxed(),
            checker: Arc::new(crate::storage::check::Checker),
            traffic: Arc::new(crate::traffic::MeterFactory),
            picker: Arc::new(crate::picker::PickerFactory),
            choker: Arc::new(crate::choke::TitForTatFactory),
            wire: Arc::new(crate::wire::Wire(encryption)),
            trackers: Arc::new(crate::tracker::SessionTrackersFactory),
            metadata: Arc::new(crate::exchange::Metadata),
            pex: Arc::new(crate::exchange::Pex),
        }
    }
}

/// The DHT's settings.
pub struct DhtOptions {
    /// Nodes to join through (host:port or ip:port). `None`: the built-in ones.
    pub bootstrap: Option<Vec<String>>,
    /// Its port when there is no uTP listener to share one with: this one, else the saved
    /// one, else a random one.
    pub port: Option<u16>,
    /// Where its nodes are kept between runs. `None`: not kept.
    pub persistence: Option<DhtPersistenceConfig>,
}

impl Default for DhtOptions {
    fn default() -> Self {
        Self {
            bootstrap: None,
            port: None,
            persistence: Some(DhtPersistenceConfig::default()),
        }
    }
}

/// How a session starts. [`SessionOptions::new`] gives the defaults: DHT, local discovery,
/// peer exchange and trackers on, no listener, nothing saved.
pub struct SessionOptions {
    pub parts: Parts,
    /// Where torrents go unless they are added with a folder of their own.
    pub download_folder: PathBuf,
    /// Keeps the torrent list between runs. `None`: nothing is kept.
    pub store: Option<Arc<dyn SessionStore>>,
    /// Where each torrent's finished pieces are kept (`<info hash>.bitv`), so a restart
    /// spot-checks a few pieces instead of hashing all. `None`: every start hashes all.
    pub have_folder: Option<PathBuf>,
    /// `None`: no DHT.
    pub dht: Option<DhtOptions>,
    /// Listening for peers, over TCP, uTP or both. `None`: we only dial.
    pub listen: Option<ListenerOptions>,
    /// Dial peers over TCP; off leaves uTP alone, which needs a uTP listener.
    pub dial_tcp: bool,
    pub ipv4_only: bool,
    /// Local service discovery (BEP 14).
    pub lsd: bool,
    /// Peer exchange (BEP 11).
    pub pex: bool,
    /// Announce to trackers and scrape them.
    pub trackers: bool,
    /// `None`: one made from the engine's version.
    pub peer_id: Option<Id20>,
    /// Our name in the extension handshake and to trackers. `None`: "Membrane X.Y.Z".
    pub client_name: Option<String>,
    /// Most peers connected at once per torrent. `None`: 128.
    pub peer_limit: Option<usize>,
    /// Most peers connected at once across all torrents. `None`: no limit.
    pub peer_limit_total: Option<usize>,
    /// The session's speed caps.
    pub limits: LimitsConfig,
    /// Blocking jobs (hashing, opening files) at once; at least one.
    pub blocking_at_once: usize,
    /// Record the swarm of each torrent that downloads into this folder (`crate::record`).
    pub record_swarm: Option<PathBuf>,
    /// Never super-seed: a torrent that starts complete says "have all" at once. For tests
    /// of the plain seeding messages.
    pub no_super_seed: bool,
    /// Hybrid torrents check each piece against their v2 tree as well as SHA-1, and stop if
    /// the two disagree. Off: SHA-1 alone (half the hashing).
    pub check_both_hashes: bool,
    /// Every block write waits this long first, like a busy disk. For the bench: a peer
    /// that drops while a block waits to be written must not lose the block.
    pub slow_writes: Option<Duration>,
}

impl SessionOptions {
    pub fn new(download_folder: PathBuf, parts: Parts) -> Self {
        Self {
            parts,
            download_folder,
            store: None,
            have_folder: None,
            dht: Some(DhtOptions::default()),
            listen: None,
            dial_tcp: true,
            ipv4_only: false,
            lsd: true,
            pex: true,
            trackers: true,
            peer_id: None,
            client_name: None,
            peer_limit: None,
            peer_limit_total: None,
            limits: LimitsConfig::default(),
            blocking_at_once: 8,
            record_swarm: None,
            no_super_seed: false,
            check_both_hashes: false,
            slow_writes: None,
        }
    }
}
