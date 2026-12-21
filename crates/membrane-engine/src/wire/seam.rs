//! The peer connection itself, behind a trait.
//!
//! A [`PeerWire`] runs a connection to one peer: connecting, the encrypted handshake if
//! any, the BitTorrent handshake and extension handshake, then reading messages and
//! handing them to a [`WireHandler`] while writing what the torrent sends through the
//! [`WriterRequest`] channel, with keep-alives and timeouts. The torrent decides what the
//! messages mean (`crate::torrent::live`). The implementation is `crate::wire::Wire`.

use std::{fmt::Debug, future::Future, net::SocketAddr, pin::Pin, time::Duration};

use crate::meta::{ChunkInfo, Id20, ValidPieceIndex};
use crate::wire::msg::{ExtendedHandshake, Handshake, Message, MetadataOut, PexOut};

pub use crate::net::ConnectionKind;
pub use crate::wire::PeerConnectionOptions;
pub use crate::wire::io::{
    AsyncReadVectored, AsyncReadVectoredExt, BoxAsyncReadVectored, BoxAsyncWrite,
};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What the torrent asks a connection to send.
#[derive(Debug)]
pub enum WriterRequest {
    Message(Message<'static>),
    UtMetadata(MetadataOut),
    UtPex(PexOut),
    /// Our answer to a hash request: the range and its proof.
    Hashes(crate::meta::HashRequest, Vec<u8>),
    ReadChunkRequest(ChunkInfo),
    Disconnect(anyhow::Result<()>),
}

impl WriterRequest {
    /// How much of what we owe the peer this pays off (see `WireHandler::on_answered`): 1 for
    /// an answer to something it asked, more for hashes by their size, as those are held in
    /// memory until sent. 0 for what we send of our own accord.
    pub fn answer_cost(&self) -> usize {
        match self {
            Self::ReadChunkRequest(_)
            | Self::Message(Message::Reject(_) | Message::HashReject(_))
            | Self::UtMetadata(MetadataOut::Data { .. } | MetadataOut::Reject(_)) => 1,
            Self::Hashes(_, h) => 1 + h.len() / 128,
            _ => 0,
        }
    }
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
    fn have_all(&self) -> bool {
        false
    }
    fn serialize_bitfield_message_to_buf(&self, buf: &mut [u8]) -> anyhow::Result<usize>;
    fn on_handshake(&self, handshake: Handshake, ckind: ConnectionKind) -> anyhow::Result<()>;
    fn on_extended_handshake(
        &self,
        extended_handshake: &ExtendedHandshake<'_>,
    ) -> anyhow::Result<()>;
    fn on_received_message<'a>(&'a self, msg: Message<'a>) -> BoxFuture<'a, anyhow::Result<()>>;
    fn should_transmit_have(&self, id: ValidPieceIndex) -> bool;
    fn on_uploaded_bytes(&self, bytes: u32);
    /// A block of piece data went out (after [`Self::on_uploaded_bytes`]).
    fn on_block_sent(&self, _chunk: &ChunkInfo) {}
    /// Answers to what the peer asked went out ([`WriterRequest::answer_cost`]).
    fn on_answered(&self, _cost: usize) {}
    /// Reads a block we send, from disk (off the async threads).
    fn read_chunk<'a>(
        &'a self,
        chunk: &'a ChunkInfo,
        buf: &'a mut [u8],
    ) -> BoxFuture<'a, anyhow::Result<()>>;
    fn update_my_extended_handshake(
        &self,
        _handshake: &mut ExtendedHandshake<'_>,
    ) -> anyhow::Result<()> {
        Ok(())
    }
    /// Whether we wait on blocks we asked this peer for. Then a quiet peer is a stalled one
    /// and the read timeout applies; otherwise a quiet connection is normal (both sides
    /// choked or uninterested) and the peer only has to send keep-alives.
    fn awaiting_data(&self) -> bool {
        true
    }
    /// Who the peer is and how the connection is encrypted; again when it learns more.
    fn peer_info(&self, _info: WirePeerInfo) {}
    fn client_name_and_version(&self) -> &str {
        crate::identity::client_name_and_version()
    }
}

/// Makes outgoing connections (TCP, uTP or through a proxy).
pub trait WireConnect: Send + Sync {
    fn connect(
        &self,
        addr: SocketAddr,
    ) -> BoxFuture<'_, crate::wire::Result<(ConnectionKind, BoxAsyncReadVectored, BoxAsyncWrite)>>;

    /// Like `connect`, with whether the peer dialed the connection we got (a hole punch
    /// keeps the peer's when its port is the lower): then the peer starts the handshake.
    fn connect_or_answer(
        &self,
        addr: SocketAddr,
    ) -> BoxFuture<
        '_,
        crate::wire::Result<(ConnectionKind, BoxAsyncReadVectored, BoxAsyncWrite, bool)>,
    > {
        Box::pin(async move {
            let (k, r, w) = self.connect(addr).await?;
            Ok((k, r, w, false))
        })
    }

    /// Waits for this dial's turn at `addr`, if dials there take turns; the turn lasts as
    /// long as what it returns (see `net::connect::DialTurns`).
    fn turn(&self, _addr: SocketAddr) -> BoxFuture<'_, Option<DialTurnGuard<'_>>> {
        Box::pin(async { None })
    }
}

/// Held while a dial has its turn at an address.
pub type DialTurnGuard<'a> = Box<dyn Send + 'a>;

impl WireConnect for crate::net::connect::Dialer {
    fn connect(
        &self,
        addr: SocketAddr,
    ) -> BoxFuture<'_, crate::wire::Result<(ConnectionKind, BoxAsyncReadVectored, BoxAsyncWrite)>>
    {
        Box::pin(crate::net::connect::Dialer::dial(self, addr))
    }

    fn turn(&self, addr: SocketAddr) -> BoxFuture<'_, Option<DialTurnGuard<'_>>> {
        Box::pin(async move { Some(Box::new(self.turn(addr).await) as DialTurnGuard<'_>) })
    }
}

impl WireConnect for crate::net::connect::Punch<'_> {
    fn connect(
        &self,
        addr: SocketAddr,
    ) -> BoxFuture<'_, crate::wire::Result<(ConnectionKind, BoxAsyncReadVectored, BoxAsyncWrite)>>
    {
        Box::pin(async move {
            let (k, r, w, _) = self.0.punch(addr).await?;
            Ok((k, r, w))
        })
    }

    fn connect_or_answer(
        &self,
        addr: SocketAddr,
    ) -> BoxFuture<
        '_,
        crate::wire::Result<(ConnectionKind, BoxAsyncReadVectored, BoxAsyncWrite, bool)>,
    > {
        Box::pin(self.0.punch(addr))
    }

    fn turn(&self, addr: SocketAddr) -> BoxFuture<'_, Option<DialTurnGuard<'_>>> {
        Box::pin(async move { Some(Box::new(self.0.turn(addr).await) as DialTurnGuard<'_>) })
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
    ) -> BoxFuture<'a, crate::wire::Result<()>>;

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
    ) -> BoxFuture<'a, crate::wire::Result<()>>;
}
