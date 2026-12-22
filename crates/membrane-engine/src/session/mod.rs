//! The torrent session: the list of torrents, the listeners, DHT, local discovery and
//! UPnP, and what the app asks of its torrents. The running torrents themselves are
//! [`crate::torrent`]'s.
//!
//! - [`options`]: what a session starts with.
//! - [`start`]: starting it, and bringing back the saved torrents.
//! - [`add`]: adding torrents (files, links, magnet links) and previewing them.
//! - [`remove`]: removing them.
//! - [`torrents`]: pause, resume, recheck, trackers, web seeds, files, Move and Rename.
//! - [`peers`]: where a torrent finds peers.
//! - [`incoming`]: peers that connect to us.
//! - [`reuse`]: files a new torrent can take from torrents in the list (BEP 38).
//! - [`scrape`]: swarm counts for torrents that aren't running.

mod add;
mod incoming;
mod options;
mod owned;
mod peers;
mod remove;
mod reuse;
mod scrape;
mod start;
mod torrents;

pub use add::{AddFrom, AddOptions, Added, MAX_TORRENT_FILE, Preview, Restored};
pub use options::{DhtOptions, Parts, SessionOptions};
pub use remove::Removed;
pub use reuse::ReuseFile;
pub(crate) use reuse::place as reuse_place;

use std::{
    borrow::Cow,
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use parking_lot::{Mutex, RwLock};
use tokio::sync::{Semaphore, mpsc::UnboundedSender};
use tokio_util::sync::{CancellationToken, DropGuard};
use tracing::debug;

use crate::dht::Dht;
use crate::exchange::{IncomingPeer, MetadataFetcher, PeerExchange};
use crate::meta::Id20;
use crate::net::connect::Dialer;
use crate::net::lsd::LocalServiceDiscovery;
use crate::storage::BoxStorageFactory;
use crate::storage::check::TorrentChecker;
use crate::store::SessionStore;
use crate::store::have::HaveStore;
use crate::tasks::Blocking;
use crate::torrent::TorrentHandle;
use crate::tracker::{PublicIps, Trackers};
use crate::traffic::{Traffic, TrafficFactory};

/// A torrent's place in the list; kept across restarts.
pub type TorrentId = usize;

pub struct Session {
    pub(crate) torrents: RwLock<HashMap<TorrentId, TorrentHandle>>,
    /// The next id, when there is no store to hand them out.
    next_id: AtomicUsize,
    /// Saved torrents are still being added back after the start.
    pub(crate) restoring: AtomicBool,
    store: Option<Arc<dyn SessionStore>>,
    pub(crate) have_store: Arc<dyn HaveStore>,
    download_folder: PathBuf,

    // The parts torrents run with (see `Parts`).
    storage: BoxStorageFactory,
    pub(crate) checker: Arc<dyn TorrentChecker>,
    traffic_factory: Arc<dyn TrafficFactory>,
    picker: Arc<dyn crate::picker::PiecePickerFactory>,
    choker: Arc<dyn crate::choke::ChokerFactory>,
    pub(crate) wire: Arc<dyn crate::wire::PeerWire>,
    trackers: Arc<dyn Trackers>,
    metadata: Arc<dyn MetadataFetcher>,
    pub(crate) pex: Arc<dyn PeerExchange>,

    /// The session's speed caps and byte counts.
    pub traffic: Arc<dyn Traffic>,
    pub(crate) blocking: Blocking,
    /// Torrents checking their files at once.
    pub(crate) check_slots: Arc<Semaphore>,
    /// Live peer connections across all torrents, when they are limited.
    pub(crate) global_peer_semaphore: Option<Arc<Semaphore>>,

    peer_id: Id20,
    client_name: String,
    pub(crate) http: reqwest::Client,
    pub(crate) dialer: Arc<Dialer>,
    listen_addr: Option<SocketAddr>,
    announce_port: Option<u16>,
    dht: Option<Dht>,
    lsd: Option<LocalServiceDiscovery>,
    /// Our address on the internet, as peers on it say they see us (`yourip`): peer
    /// exchange names it back to us, and dialing it would reach ourselves.
    pub(crate) public_ips: Arc<PublicIps>,
    /// Handshakes read from incoming connections from public addresses. Any at all means
    /// the listening port is reachable from the internet.
    incoming_public: AtomicU64,
    /// Magnet links whose metadata is being fetched: where peers that connect for them go.
    pub(crate) fetching: Mutex<HashMap<Id20, UnboundedSender<IncomingPeer>>>,

    // Settings torrents read.
    pub ipv4_only: bool,
    pub(crate) pex_enabled: bool,
    announce_to_trackers: bool,
    peer_limit: Option<usize>,
    pub(crate) peer_limit_total: Option<usize>,
    pub(crate) record_swarm: Option<PathBuf>,
    pub(crate) no_super_seed: bool,
    /// Hybrids check pieces against both hashes (`SessionOptions::check_both_hashes`).
    pub(crate) check_both_hashes: bool,
    pub(crate) slow_writes: Option<Duration>,

    cancel: CancellationToken,
    _cancel_on_drop: DropGuard,
}

impl Session {
    /// Stops when the session stops; torrents take child tokens of it.
    pub fn cancellation_token(&self) -> &CancellationToken {
        &self.cancel
    }

    /// The name peers and trackers see.
    pub fn client_name(&self) -> &str {
        &self.client_name
    }

    /// How many peers on public addresses have connected to us so far.
    pub fn incoming_public(&self) -> u64 {
        self.incoming_public.load(Ordering::Relaxed)
    }

    /// Bytes of piece data received and sent by all torrents since the session started,
    /// counted where the caps are applied (blocks not asked for count too: they cost data
    /// all the same).
    pub fn transferred(&self) -> (u64, u64) {
        self.traffic.transferred()
    }

    /// Saved torrents are still coming back after the start: the list isn't whole yet.
    pub fn restoring(&self) -> bool {
        self.restoring.load(Ordering::Acquire)
    }

    pub fn dht(&self) -> Option<&Dht> {
        self.dht.as_ref()
    }

    /// Local service discovery runs.
    pub(crate) fn has_lsd(&self) -> bool {
        self.lsd.is_some()
    }

    pub fn listen_addr(&self) -> Option<SocketAddr> {
        self.listen_addr
    }

    /// The port we tell trackers and peers, which UPnP maps.
    pub fn announce_port(&self) -> Option<u16> {
        self.announce_port
    }

    /// Runs `task` until it ends or the session stops.
    #[track_caller]
    pub fn spawn(
        &self,
        span: tracing::Span,
        name: impl Into<Cow<'static, str>>,
        task: impl std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
    ) {
        crate::tasks::spawn_until(span, name, self.cancel.clone(), task);
    }

    /// Pauses every torrent (so they send their "stopped" announces) and stops the session.
    pub async fn stop(&self) {
        for torrent in self.list() {
            if let Err(e) = torrent.pause() {
                debug!(id = torrent.id(), "error pausing torrent: {e:#}");
            }
        }
        if let Some(store) = &self.store
            && let Err(e) = store.finish().await
        {
            tracing::error!("error saving the torrent list: {e:#}");
        }
        self.cancel.cancel();
        // The "stopped" announces and closing connections get a moment.
        tokio::time::sleep(Duration::from_secs(1)).await;
    }

    /// Runs `f` over the torrents in the list, under the list's lock.
    pub fn with_torrents<R>(
        &self,
        f: impl Fn(&mut dyn Iterator<Item = (TorrentId, &TorrentHandle)>) -> R,
    ) -> R {
        f(&mut self.torrents.read().iter().map(|(id, t)| (*id, t)))
    }

    /// The torrents in the list, in no order.
    pub fn list(&self) -> Vec<TorrentHandle> {
        self.torrents.read().values().cloned().collect()
    }

    pub fn get(&self, id: TorrentId) -> Option<TorrentHandle> {
        self.torrents.read().get(&id).cloned()
    }

    /// The torrent with this info hash.
    pub fn find(&self, info_hash: Id20) -> Option<TorrentHandle> {
        self.torrents
            .read()
            .values()
            .find(|t| t.has_info_hash(info_hash))
            .cloned()
    }

    /// A peer on the internet says it sees us at `ip`.
    pub(crate) fn seen_as(&self, ip: IpAddr) {
        self.public_ips.seen(ip);
    }

    fn our_port(&self) -> Option<u16> {
        self.announce_port.or(self.listen_addr.map(|a| a.port()))
    }

    /// Our public address in `peer`'s family, as others see it: the DHT's view first (many
    /// nodes agree on it), then what peers said. For canonical peer priority (BEP 40).
    pub(crate) fn my_public_addr_for(&self, peer: SocketAddr) -> Option<SocketAddr> {
        let v4 = match peer.ip() {
            IpAddr::V4(_) => true,
            IpAddr::V6(a) => a.to_ipv4_mapped().is_some(),
        };
        let port = self.our_port()?;
        let from_dht = self
            .dht
            .as_ref()
            .map(|d| d.public_ips())
            .unwrap_or_default();
        from_dht
            .into_iter()
            .chain(self.public_ips.list().into_iter().rev())
            .find(|ip| ip.is_ipv4() == v4)
            .map(|ip| SocketAddr::new(ip, port))
    }

    /// `addr` is us: our public address with our port.
    pub(crate) fn is_me(&self, addr: SocketAddr) -> bool {
        Some(addr.port()) == self.our_port()
            && (self.public_ips.contains(&addr.ip())
                || self
                    .dht
                    .as_ref()
                    .is_some_and(|d| d.public_ips().contains(&addr.ip())))
    }
}
