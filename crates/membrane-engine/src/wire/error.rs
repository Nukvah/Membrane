//! Why a peer connection (or a task of the torrent behind it) ended.

use crate::wire::msg::{DecodeError, EncodeError};

#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("error connecting over TCP: {0:#}")]
    TcpConnect(#[source] librqbit_dualstack_sockets::Error),
    #[error("error connecting over uTP: {0:#}")]
    UtpConnect(#[source] librqbit_utp::Error),
    #[error("can't connect, all connection methods disabled")]
    ConnectDisabled,
    #[error("error connecting: TCP={tcp:#} uTP={utp:#}")]
    Connect {
        tcp: librqbit_dualstack_sockets::Error,
        utp: librqbit_utp::Error,
    },

    #[error("wrong info hash")]
    WrongInfoHash,
    #[error("connecting to ourselves")]
    ConnectingToOurselves,
    #[error("error writing handshake: {0:#}")]
    WriteHandshake(#[source] std::io::Error),
    #[error("error reading handshake: {0:#}")]
    ReadHandshake(#[source] std::io::Error),
    #[error("error decoding handshake: {0:#}")]
    DeserializeHandshake(#[source] DecodeError),
    #[error("peer disconnected while reading handshake")]
    PeerDisconnectedReadingHandshake,

    #[error("error writing: {0:#}")]
    Write(#[source] std::io::Error),
    #[error("timeout {0}")]
    Timeout(&'static str),
    #[error("peer disconnected")]
    PeerDisconnected,
    #[error(transparent)]
    ProtoSerialize(#[from] EncodeError),
    #[error("error decoding message: {0:#}")]
    Deserialize(#[from] DecodeError),
    #[error("bug: make_contiguous() called on a contiguous buffer; start={start} len={len}")]
    BugReadBufMakeContiguous { start: u16, len: u16 },
    #[error("read buffer is full. need_additional_bytes={need_additional_bytes}")]
    ReadBufFull { need_additional_bytes: u16 },

    #[error("error reading a block to send: {0:#}")]
    ReadChunk(#[source] anyhow::Error),
    #[error("disconnect requested")]
    Disconnect,
    #[error("disconnecting peer, reason: {0:#}")]
    DisconnectWithSource(#[source] anyhow::Error),
    #[error("torrent is not live")]
    TorrentIsNotLive,
    #[error("bug: peer not found")]
    BugPeerNotFound,
    #[error("semaphore closed")]
    SemaphoreClosed(#[from] tokio::sync::AcquireError),
    #[error(transparent)]
    Meta(#[from] crate::meta::MetaError),
    #[error(transparent)]
    Anyhow(anyhow::Error),
}

pub type Result<T> = core::result::Result<T, Error>;
