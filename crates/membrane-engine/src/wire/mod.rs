//! Peer connections: everything between a TCP or uTP stream and the torrent's
//! messages.
//!
//! - [`conn`]: one connection from start to end: handshakes, reading and writing messages,
//!   keep-alives and timeouts.
//! - [`read_buf`] and [`bufpool`]: message buffers shared by all connections.
//! - [`mse`] and [`crypto`]: encrypted connections.
//! - [`msg`]: the peer messages themselves.
//! - [`client`]: the peer's client name for the Peers tab.
//!
//! It plugs into `bt` as a [`PeerWire`]; `bt` decides what the messages mean.

mod bufpool;
mod client;
mod conn;
pub mod crypto;
mod error;
pub mod io;
mod mse;
pub mod msg;
mod read_buf;

pub use error::{Error, Result};

/// Timeouts and limits of peer connections; `None` takes the default.
#[derive(Default, Debug, Copy, Clone, PartialEq, Eq)]
pub struct PeerConnectionOptions {
    pub connect_timeout: Option<Duration>,
    pub read_write_timeout: Option<Duration>,
    pub keep_alive_interval: Option<Duration>,
    /// The most block requests to keep open per peer (never more than its reqq).
    pub max_request_window: Option<usize>,
}

use std::time::Duration;

use crate::bt::peer_wire::{
    Accepted, BoxAsyncReadVectored, BoxAsyncWrite, BoxFuture, ConnectionKind, PeerWire,
    WireConnect, WireCrypto, WireHandler, WirePeer, WriterRequest,
};
use crate::meta::{Id20, ValidPieceIndex};
use anyhow::{Context, bail};
use tokio::io::AsyncReadExt;

pub use crypto::Encryption;
use crypto::{DecryptRead, EncryptWrite};

pub(crate) async fn with_timeout<T>(
    name: &'static str,
    timeout: Duration,
    fut: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    match tokio::time::timeout(timeout, fut).await {
        Ok(v) => v,
        Err(_) => Err(Error::Timeout(name)),
    }
}

/// Membrane's [`PeerWire`], with the Encryption setting.
#[derive(Debug, Clone, Copy)]
pub struct Wire(pub Encryption);

impl Wire {
    fn conn<'a>(&self, peer: WirePeer, handler: &'a dyn WireHandler) -> conn::PeerConnection<'a> {
        conn::PeerConnection {
            handler,
            addr: peer.addr,
            info_hash: peer.info_hash,
            peer_id: peer.peer_id,
            options: peer.options,
            encryption: self.0,
        }
    }
}

/// A plain handshake starts with "\x13BitTorrent protocol"; anything else may be an
/// encrypted one.
async fn accept(
    policy: Encryption,
    mut reader: BoxAsyncReadVectored,
    mut writer: BoxAsyncWrite,
    info_hashes: Vec<Id20>,
    timeout: Duration,
) -> anyhow::Result<Accepted> {
    let mut first = [0u8; 20];
    with_timeout("reading", timeout, async {
        reader
            .read_exact(&mut first)
            .await
            .map_err(Error::ReadHandshake)
    })
    .await
    .context("error reading handshake")?;
    let plain = first[0] == 19 && &first[1..] == b"BitTorrent protocol";
    let mut encrypted_for = None;
    let mut crypto = WireCrypto::Plain;
    let first: Vec<u8> = if plain {
        if policy == Encryption::Required {
            bail!("plaintext peer, but encryption is required");
        }
        first.to_vec()
    } else {
        if policy == Encryption::Off {
            bail!("not a BitTorrent handshake, or an encrypted one with encryption off");
        }
        let hashes: Vec<[u8; 20]> = info_hashes.iter().map(|h| h.0).collect();
        let enc = with_timeout("encrypted handshake", timeout, async {
            mse::respond(&mut reader, &mut writer, first.to_vec(), &hashes, policy)
                .await
                .map_err(Error::Anyhow)
        })
        .await
        .context("encrypted handshake")?;
        crypto = WireCrypto::Handshake;
        if let Some(c) = enc.cipher {
            crypto = WireCrypto::Rc4;
            reader = Box::new(DecryptRead::new(reader, c.decrypt));
            writer = Box::new(EncryptWrite::new(writer, c.encrypt));
        }
        encrypted_for = Some(enc.info_hash);
        enc.leftover
    };
    let mut read_buf = read_buf::ReadBuf::new();
    let handshake = read_buf
        .read_handshake(&mut reader, &first, timeout)
        .await
        .context("error reading handshake")?;
    if encrypted_for.is_some_and(|ih| ih != handshake.info_hash.0) {
        bail!("encrypted handshake and handshake name different torrents");
    }
    Ok(Accepted {
        reader,
        writer,
        handshake,
        leftover: read_buf.into_leftover(),
        crypto,
    })
}

impl PeerWire for Wire {
    fn outgoing<'a>(
        &'a self,
        peer: WirePeer,
        handler: &'a dyn WireHandler,
        connect: &'a dyn WireConnect,
        outgoing: tokio::sync::mpsc::UnboundedReceiver<WriterRequest>,
        haves: tokio::sync::broadcast::Receiver<ValidPieceIndex>,
    ) -> BoxFuture<'a, Result<()>> {
        let c = self.conn(peer, handler);
        Box::pin(async move { c.manage_peer_outgoing(connect, outgoing, haves).await })
    }

    fn accept<'a>(
        &'a self,
        reader: BoxAsyncReadVectored,
        writer: BoxAsyncWrite,
        info_hashes: Vec<Id20>,
        timeout: Duration,
    ) -> BoxFuture<'a, anyhow::Result<Accepted>> {
        Box::pin(accept(self.0, reader, writer, info_hashes, timeout))
    }

    fn incoming<'a>(
        &'a self,
        peer: WirePeer,
        handler: &'a dyn WireHandler,
        kind: ConnectionKind,
        accepted: Accepted,
        outgoing: tokio::sync::mpsc::UnboundedReceiver<WriterRequest>,
        haves: tokio::sync::broadcast::Receiver<ValidPieceIndex>,
    ) -> BoxFuture<'a, Result<()>> {
        let c = self.conn(peer, handler);
        Box::pin(async move {
            c.manage_peer_incoming(outgoing, kind, accepted, haves)
                .await
        })
    }
}
