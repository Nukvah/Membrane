//! Membrane: the peer connection itself (M7.4 part 4), done outside the crate.
//!
//! A [`PeerWire`] runs a connection to one peer: connecting, the encrypted handshake if
//! any, the BitTorrent handshake and extension handshake, then reading messages and
//! handing them to a [`WireHandler`] while writing what the torrent sends through the
//! [`WriterRequest`] channel, with keep-alives and timeouts. librqbit keeps what the
//! messages mean (`torrent_state/live`). Membrane's is `membrane_engine::wire::Wire`.

use std::{fmt::Debug, future::Future, net::SocketAddr, pin::Pin, time::Duration};

use buffers::{ByteBuf, ByteBufOwned};
use librqbit_core::{
    hash_id::Id20,
    lengths::{ChunkInfo, ValidPieceIndex},
};
use peer_binary_protocol::{
    Handshake, Message,
    extended::{handshake::ExtendedHandshake, ut_metadata::UtMetadata, ut_pex::UtPex},
};

pub use crate::bt::{
    peer_connection::PeerConnectionOptions,
    stream_connect::ConnectionKind,
    type_aliases::{BoxAsyncReadVectored, BoxAsyncWrite},
    vectored_traits::{AsyncReadVectored, AsyncReadVectoredExt, AsyncReadVectoredIntoCompat},
};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What the torrent asks a connection to send.
#[derive(Debug)]
pub enum WriterRequest {
    Message(Message<'static>),
    UtMetadata(UtMetadata<ByteBufOwned>),
    UtPex(UtPex<ByteBufOwned>),
    ReadChunkRequest(ChunkInfo),
    Disconnect(anyhow::Result<()>),
}

/// How a connection is encrypted (MSE/PE).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WireCrypto {
    /// Plain BitTorrent.
    #[default]
    Plain,
    /// The encrypted handshake, then plain data: the connection is hidden from traffic
    /// filters, the data isn't encrypted.
    Handshake,
    /// Everything RC4-encrypted.
    Rc4,
}

/// What the connection learnt about the peer, for the Peers tab.
#[derive(Debug, Clone, Default)]
pub struct WirePeerInfo {
    /// Client name and version, from the extension handshake or the peer id.
    pub client: Option<String>,
    pub crypto: WireCrypto,
}

/// The torrent's side of a connection: what the messages mean.
pub trait WireHandler: Send + Sync {
    fn on_connected(&self, _connection_time: Duration) {}
    fn should_send_bitfield(&self) -> bool;
    /// We have every piece: with the fast extension "have all" goes instead of the bitfield.
    fn membrane_have_all(&self) -> bool {
        false
    }
    fn serialize_bitfield_message_to_buf(&self, buf: &mut [u8]) -> anyhow::Result<usize>;
    fn on_handshake(&self, handshake: Handshake, ckind: ConnectionKind) -> anyhow::Result<()>;
    fn on_extended_handshake(
        &self,
        extended_handshake: &ExtendedHandshake<ByteBuf>,
    ) -> anyhow::Result<()>;
    fn on_received_message<'a>(&'a self, msg: Message<'a>) -> BoxFuture<'a, anyhow::Result<()>>;
    fn should_transmit_have(&self, id: ValidPieceIndex) -> bool;
    fn on_uploaded_bytes(&self, bytes: u32);
    /// Reads a block we send, from disk (off the async threads).
    fn read_chunk<'a>(
        &'a self,
        chunk: &'a ChunkInfo,
        buf: &'a mut [u8],
    ) -> BoxFuture<'a, anyhow::Result<()>>;
    fn update_my_extended_handshake(
        &self,
        _handshake: &mut ExtendedHandshake<ByteBuf>,
    ) -> anyhow::Result<()> {
        Ok(())
    }
    /// Whether we wait on blocks we asked this peer for. Then a quiet peer is a stalled one
    /// and the read timeout applies; otherwise a quiet connection is normal (both sides
    /// choked or uninterested) and the peer only has to send keep-alives.
    fn membrane_awaiting_data(&self) -> bool {
        true
    }
    /// Who the peer is and how the connection is encrypted; again when it learns more.
    fn membrane_peer_info(&self, _info: WirePeerInfo) {}
    fn client_name_and_version(&self) -> &str {
        crate::bt::client_name_and_version()
    }
}

/// Makes outgoing connections (TCP, uTP or through a proxy).
pub trait WireConnect: Send + Sync {
    fn connect(
        &self,
        addr: SocketAddr,
    ) -> BoxFuture<'_, crate::bt::Result<(ConnectionKind, BoxAsyncReadVectored, BoxAsyncWrite)>>;
}

impl WireConnect for crate::bt::stream_connect::StreamConnector {
    fn connect(
        &self,
        addr: SocketAddr,
    ) -> BoxFuture<'_, crate::bt::Result<(ConnectionKind, BoxAsyncReadVectored, BoxAsyncWrite)>>
    {
        Box::pin(crate::bt::stream_connect::StreamConnector::connect(
            self, addr,
        ))
    }
}

/// Who a connection is with, and its timeouts.
pub struct WirePeer {
    pub addr: SocketAddr,
    pub info_hash: Id20,
    pub peer_id: Id20,
    pub options: PeerConnectionOptions,
}

/// An incoming connection after the handshake was read.
pub struct Accepted {
    pub reader: BoxAsyncReadVectored,
    pub writer: BoxAsyncWrite,
    pub handshake: Handshake,
    /// What was read past the handshake.
    pub leftover: Vec<u8>,
    pub crypto: WireCrypto,
}

pub trait PeerWire: Send + Sync + Debug {
    /// Connects to the peer and runs the connection until it ends.
    fn outgoing<'a>(
        &'a self,
        peer: WirePeer,
        handler: &'a dyn WireHandler,
        connect: &'a dyn WireConnect,
        outgoing: tokio::sync::mpsc::UnboundedReceiver<WriterRequest>,
        haves: tokio::sync::broadcast::Receiver<ValidPieceIndex>,
    ) -> BoxFuture<'a, crate::bt::Result<()>>;

    /// Reads the handshake of a new incoming connection (encrypted or not), for the session
    /// to find its torrent. `info_hashes` are our torrents.
    fn accept<'a>(
        &'a self,
        reader: BoxAsyncReadVectored,
        writer: BoxAsyncWrite,
        info_hashes: Vec<Id20>,
        timeout: Duration,
    ) -> BoxFuture<'a, anyhow::Result<Accepted>>;

    /// Runs an accepted connection until it ends.
    fn incoming<'a>(
        &'a self,
        peer: WirePeer,
        handler: &'a dyn WireHandler,
        kind: ConnectionKind,
        accepted: Accepted,
        outgoing: tokio::sync::mpsc::UnboundedReceiver<WriterRequest>,
        haves: tokio::sync::broadcast::Receiver<ValidPieceIndex>,
    ) -> BoxFuture<'a, crate::bt::Result<()>>;
}
