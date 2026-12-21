//! What peers swap besides pieces, behind traits: the torrent's metadata for magnet links (BEP 9) and peer lists (peer exchange, BEP 11).
//!
//! A [`MetadataFetcher`] gets the info dictionary of a magnet link from the peers the DHT
//! and trackers find. A [`PeerExchange`] reads the peer lists peers send and sends each
//! peer ours. The torrent decides when to use them (not for private torrents, not when the user
//! turned peer exchange off). The implementations are in `crate::exchange`.

use std::collections::HashMap;
use std::fmt::Debug;
use std::net::SocketAddr;
use std::sync::Arc;

use crate::meta::{Id20, Id32};
use crate::wire::msg::UtPex;
use crate::wire::msg::ext::PexPeerInfo;
use bytes::Bytes;
use futures::stream::BoxStream;
use tokio::sync::mpsc::UnboundedSender;

use crate::meta::ValidPieceIndex;
use crate::wire::{
    Accepted, BoxFuture, ConnectionKind, PeerConnectionOptions, PeerWire, WireConnect, WireHandler,
    WriterRequest,
};

/// Fetching one magnet link's metadata.
pub struct MetadataFetch {
    pub info_hash: Id20,
    /// A v2-only magnet link's info hash: the metadata is checked against it (SHA-256)
    /// instead of `info_hash` (its first 20 bytes).
    pub info_hash_v2: Option<Id32>,
    pub peer_id: Id20,
    /// Peers from the DHT, trackers and the magnet link itself, as they are found.
    pub peers: BoxStream<'static, SocketAddr>,
    pub peer_opts: PeerConnectionOptions,
    pub wire: Arc<dyn PeerWire>,
    pub connect: Arc<dyn WireConnect>,
    /// What we call ourselves in the extension handshake.
    pub client_name: String,
    /// Peers that connected to us for this info hash while it runs.
    pub incoming: tokio::sync::mpsc::UnboundedReceiver<IncomingPeer>,
}

/// A connection that a peer opened to us while the metadata was fetched, kept open so the
/// torrent can take it over: such a peer may be reachable no other way. Dropped without
/// [`PeerLink::attach`], the connection closes.
pub struct HeldPeer {
    pub addr: SocketAddr,
    pub kind: ConnectionKind,
    pub peer_id: Id20,
    /// Writes to the connection.
    pub writer: UnboundedSender<WriterRequest>,
    pub link: Box<dyn PeerLink>,
}

pub trait PeerLink: Send {
    /// From now on the connection's messages go to `handler`, after what the peer said so
    /// far (its handshakes, which pieces it has, its choking and interest). Resolves when
    /// the connection ends.
    fn attach(
        self: Box<Self>,
        handler: Arc<dyn WireHandler>,
        haves: tokio::sync::broadcast::Receiver<ValidPieceIndex>,
    ) -> BoxFuture<'static, crate::wire::Result<()>>;
}

/// A peer that connected to us, its handshake read.
pub struct IncomingPeer {
    pub addr: SocketAddr,
    pub kind: ConnectionKind,
    pub accepted: Accepted,
}

pub enum MetadataFetched {
    /// The info dictionary, its SHA-1 (SHA-256 for v2-only) checked against the info hash.
    Found {
        info_bytes: Bytes,
        /// The rest of the peer stream, for the torrent to go on with.
        peers: BoxStream<'static, SocketAddr>,
        /// Peers already tried, so the torrent can try them for pieces.
        seen: Vec<SocketAddr>,
        /// Peers that connected to us, still connected, for the torrent to take over.
        held: Vec<HeldPeer>,
    },
    /// The peer stream ended before any peer gave it.
    NotFound,
}

pub trait MetadataFetcher: Send + Sync + Debug {
    fn fetch(&self, fetch: MetadataFetch) -> BoxFuture<'static, MetadataFetched>;
}

/// The torrent's connected peers, by the address others can reach them on, with their
/// peer exchange flags (`crate::wire::msg::ext::pex_flags`).
pub trait LivePeers: Send + Sync {
    fn live_peers(&self, out: &mut HashMap<SocketAddr, u8>);
}

pub trait PeerExchange: Send + Sync + Debug {
    /// The peers worth trying from a peer list `from` sent, with their flags.
    fn received(&self, from: SocketAddr, msg: &UtPex<'_>) -> Vec<PexPeerInfo>;

    /// Sends peer `to` our peer list now and then (the peers it hasn't heard of, and the ones
    /// that left), until the connection ends. Runs as the connection's own task.
    fn send_to(
        &self,
        to: SocketAddr,
        live: Arc<dyn LivePeers>,
        tx: UnboundedSender<WriterRequest>,
    ) -> BoxFuture<'static, anyhow::Result<()>>;
}
