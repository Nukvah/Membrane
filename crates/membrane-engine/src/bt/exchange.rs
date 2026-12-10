//! Membrane: what peers swap besides pieces, done outside the crate (M7.5 part 2): the
//! torrent's metadata for magnet links (BEP 9) and peer lists (peer exchange, BEP 11).
//!
//! A [`MetadataFetcher`] gets the info dictionary of a magnet link from the peers the DHT
//! and trackers find. A [`PeerExchange`] reads the peer lists peers send and sends each
//! peer ours. librqbit keeps when to use them (not for private torrents, not when the user
//! turned peer exchange off). Membrane's are in `membrane_engine::exchange`.

use std::collections::HashSet;
use std::fmt::Debug;
use std::net::SocketAddr;
use std::sync::Arc;

use buffers::ByteBuf;
use bytes::Bytes;
use futures::stream::BoxStream;
use librqbit_core::hash_id::Id20;
use peer_binary_protocol::extended::ut_pex::UtPex;
use tokio::sync::mpsc::UnboundedSender;

use crate::bt::peer_wire::{
    BoxFuture, PeerConnectionOptions, PeerWire, WireConnect, WriterRequest,
};

/// Fetching one magnet link's metadata.
pub struct MetadataFetch {
    pub info_hash: Id20,
    pub peer_id: Id20,
    /// Peers from the DHT, trackers and the magnet link itself, as they are found.
    pub peers: BoxStream<'static, SocketAddr>,
    pub peer_opts: PeerConnectionOptions,
    pub wire: Arc<dyn PeerWire>,
    pub connect: Arc<dyn WireConnect>,
    /// What we call ourselves in the extension handshake.
    pub client_name: String,
}

pub enum MetadataFetched {
    /// The info dictionary, its SHA-1 checked against the info hash.
    Found {
        info_bytes: Bytes,
        /// The rest of the peer stream, for the torrent to go on with.
        peers: BoxStream<'static, SocketAddr>,
        /// Peers already tried, so the torrent can try them for pieces.
        seen: Vec<SocketAddr>,
    },
    /// The peer stream ended before any peer gave it.
    NotFound,
}

pub trait MetadataFetcher: Send + Sync + Debug {
    fn fetch(&self, fetch: MetadataFetch) -> BoxFuture<'static, MetadataFetched>;
}

/// The torrent's connected peers, by the address others can reach them on.
pub trait LivePeers: Send + Sync {
    fn live_peers(&self, out: &mut HashSet<SocketAddr>);
}

pub trait PeerExchange: Send + Sync + Debug {
    /// The peers worth trying from a peer list `from` sent.
    fn received(&self, from: SocketAddr, msg: &UtPex<ByteBuf<'_>>) -> Vec<SocketAddr>;

    /// Sends peer `to` our peer list now and then (the peers it hasn't heard of, and the ones
    /// that left), until the connection ends. Runs as the connection's own task.
    fn send_to(
        &self,
        to: SocketAddr,
        live: Arc<dyn LivePeers>,
        tx: UnboundedSender<WriterRequest>,
    ) -> BoxFuture<'static, anyhow::Result<()>>;
}
