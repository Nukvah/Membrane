//! Peers that connect to us while a magnet link's metadata is fetched: asked for the metadata
//! like the others, and then kept, so the torrent can take their connections over once it
//! starts. A peer behind a router can't be dialed back, and one that is let go may not
//! connect again for minutes.
//!
//! The connection runs on its own task with a [`Relay`] as its handler. Until the torrent
//! attaches, the relay asks for the metadata and notes what the peer says about itself (its
//! handshakes, which pieces it has, choking and interest); a peer that has no metadata to
//! give is kept all the same. On [`PeerLink::attach`] it replays those notes to the torrent's
//! handler and passes everything after them on.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::bail;
use bytes::Bytes;
use futures::FutureExt;
use parking_lot::Mutex;
use tokio::sync::{broadcast, mpsc::UnboundedSender, oneshot};
use tokio_util::sync::{CancellationToken, DropGuard};
use tracing::{Instrument, debug_span, trace};

use super::metadata::{InfoCheck, Received};
use crate::exchange::{HeldPeer, IncomingPeer, PeerLink};
use crate::meta::{ChunkInfo, Id20, ValidPieceIndex};
use crate::wire::msg::{
    ExtendedHandshake, ExtendedMessage, Handshake, Message, MetadataOut, UtMetadata,
};
use crate::wire::{
    BoxFuture, ConnectionKind, PeerConnectionOptions, PeerWire, WireHandler, WirePeer,
    WirePeerInfo, WriterRequest,
};

/// Haves noted before the torrent takes over; a peer that sends more is sending nonsense.
const MAX_HAVES: usize = 1 << 17;

/// A held connection, from the fetch's side.
pub(super) struct Held {
    pub addr: SocketAddr,
    pub kind: ConnectionKind,
    pub peer_id: Id20,
    relay: Arc<Relay>,
    writer: UnboundedSender<WriterRequest>,
    done: oneshot::Receiver<crate::wire::Result<()>>,
    /// Closes the connection when dropped.
    guard: DropGuard,
}

impl Held {
    /// Starts the connection's task. The receiver gets the metadata, or why this peer
    /// won't give it.
    pub fn start(
        peer: IncomingPeer,
        info_hash: Id20,
        check: InfoCheck,
        peer_id: Id20,
        options: PeerConnectionOptions,
        wire: Arc<dyn PeerWire>,
        client_name: String,
    ) -> (Self, oneshot::Receiver<anyhow::Result<Bytes>>) {
        let (result_tx, result_rx) = oneshot::channel();
        let (writer, writer_rx) = tokio::sync::mpsc::unbounded_channel();
        let (haves_tx, haves_rx) = broadcast::channel(64);
        let relay = Arc::new(Relay {
            check,
            writer: writer.clone(),
            client_name,
            haves: haves_tx,
            ended: AtomicBool::new(false),
            stage: Mutex::new(Stage::Fetching(Box::new(Fetching {
                said: Said::default(),
                received: None,
                result: Some(result_tx),
            }))),
        });
        let (done_tx, done) = oneshot::channel();
        let cancel = CancellationToken::new();
        let IncomingPeer {
            addr,
            kind,
            accepted,
        } = peer;
        let peer_id_theirs = accepted.handshake.peer_id;
        let wire_peer = WirePeer {
            addr,
            info_hash,
            peer_id,
            options,
        };
        let task_relay = relay.clone();
        let task_cancel = cancel.clone();
        tokio::spawn(
            async move {
                let r = tokio::select! {
                    r = wire.incoming(wire_peer, &*task_relay, kind, accepted, writer_rx, haves_rx) => r,
                    _ = task_cancel.cancelled() => Ok(()),
                };
                trace!(?r, "held connection ended");
                task_relay.end();
                let _ = done_tx.send(r);
            }
            .instrument(debug_span!("held_peer", ?addr)),
        );
        (
            Self {
                addr,
                kind,
                peer_id: peer_id_theirs,
                relay,
                writer,
                done,
                guard: cancel.drop_guard(),
            },
            result_rx,
        )
    }

    pub fn is_connected(&self) -> bool {
        !self.relay.ended.load(Ordering::Relaxed)
    }

    pub fn into_peer(self) -> HeldPeer {
        HeldPeer {
            addr: self.addr,
            kind: self.kind,
            peer_id: self.peer_id,
            writer: self.writer,
            link: Box::new(Link {
                relay: self.relay,
                done: self.done,
                guard: self.guard,
            }),
        }
    }
}

struct Link {
    relay: Arc<Relay>,
    done: oneshot::Receiver<crate::wire::Result<()>>,
    guard: DropGuard,
}

impl PeerLink for Link {
    fn attach(
        self: Box<Self>,
        handler: Arc<dyn WireHandler>,
        mut haves: broadcast::Receiver<ValidPieceIndex>,
    ) -> BoxFuture<'static, crate::wire::Result<()>> {
        let Link { relay, done, guard } = *self;
        Box::pin(async move {
            relay.attach(handler)?;
            let forward = async {
                loop {
                    match haves.recv().await {
                        Ok(have) => {
                            if relay.haves.send(have).is_err() {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
                // The torrent went away; wait for the connection to end.
                std::future::pending::<()>().await;
            };
            let result = tokio::select! {
                r = done => r.unwrap_or(Ok(())),
                _ = forward => unreachable!(),
            };
            drop(guard);
            result
        })
    }
}

/// What the peer told us before the torrent took over.
#[derive(Default)]
struct Said {
    handshake: Option<(Handshake, ConnectionKind)>,
    info: Option<WirePeerInfo>,
    extended: Option<ExtendedHandshake<'static>>,
    /// Its bitfield, or "have all" (`Some(true)`) or "have none".
    bitfield: Option<Vec<u8>>,
    all: Option<bool>,
    haves: Vec<u32>,
    unchoked: bool,
    interested: bool,
}

struct Fetching {
    said: Said,
    received: Option<Received>,
    result: Option<oneshot::Sender<anyhow::Result<Bytes>>>,
}

impl Fetching {
    fn fail(&mut self, why: anyhow::Error) {
        self.received = None;
        if let Some(tx) = self.result.take() {
            let _ = tx.send(Err(why));
        }
    }
}

enum Stage {
    Fetching(Box<Fetching>),
    Attached(Arc<dyn WireHandler>),
    Ended,
}

struct Relay {
    check: InfoCheck,
    writer: UnboundedSender<WriterRequest>,
    client_name: String,
    haves: broadcast::Sender<ValidPieceIndex>,
    ended: AtomicBool,
    stage: Mutex<Stage>,
}

impl Relay {
    fn target(&self) -> Option<Arc<dyn WireHandler>> {
        match &*self.stage.lock() {
            Stage::Attached(t) => Some(t.clone()),
            _ => None,
        }
    }

    fn end(&self) {
        self.ended.store(true, Ordering::Relaxed);
        // Lets go of the torrent's handler.
        *self.stage.lock() = Stage::Ended;
    }

    /// Replays what the peer said to `handler`, then hands it the connection. Under the
    /// stage lock, so no message slips in between.
    fn attach(&self, handler: Arc<dyn WireHandler>) -> crate::wire::Result<()> {
        let mut stage = self.stage.lock();
        let said = match std::mem::replace(&mut *stage, Stage::Attached(handler.clone())) {
            Stage::Fetching(f) => f.said,
            Stage::Ended => {
                *stage = Stage::Ended;
                return Err(crate::wire::Error::Anyhow(anyhow::anyhow!(
                    "the connection ended before the torrent took it over"
                )));
            }
            Stage::Attached(_) => unreachable!("attached twice"),
        };
        let replay = || -> anyhow::Result<()> {
            let Some((handshake, kind)) = said.handshake else {
                bail!("no handshake");
            };
            handler.on_handshake(handshake, kind)?;
            if let Some(info) = said.info {
                handler.peer_info(info);
            }
            if let Some(ext) = &said.extended {
                handler.on_extended_handshake(ext)?;
            }
            // These messages are handled without waiting.
            let send = |m: Message<'_>| -> anyhow::Result<()> {
                handler
                    .on_received_message(m)
                    .now_or_never()
                    .unwrap_or(Ok(()))
            };
            match (&said.bitfield, said.all) {
                (Some(b), _) => send(Message::Bitfield(b))?,
                (None, Some(true)) => send(Message::HaveAll)?,
                (None, Some(false)) => send(Message::HaveNone)?,
                (None, None) => {}
            }
            for have in &said.haves {
                send(Message::Have(*have))?;
            }
            if said.unchoked {
                send(Message::Unchoke)?;
            }
            if said.interested {
                send(Message::Interested)?;
            }
            Ok(())
        };
        replay().map_err(|e| {
            *stage = Stage::Ended;
            crate::wire::Error::Anyhow(e)
        })
    }

    fn on_fetching_message(&self, f: &mut Fetching, msg: Message<'_>) {
        match msg {
            Message::Extended(ExtendedMessage::UtMetadata(UtMetadata::Data(d))) => {
                let Some(received) = f.received.as_mut() else {
                    return;
                };
                match received.add(&d, &self.check) {
                    Ok(None) => {}
                    Ok(Some(bytes)) => {
                        f.received = None;
                        if let Some(tx) = f.result.take() {
                            let _ = tx.send(Ok(bytes));
                        }
                    }
                    Err(e) => f.fail(e),
                }
            }
            Message::Extended(ExtendedMessage::UtMetadata(UtMetadata::Reject(piece))) => {
                f.fail(anyhow::anyhow!("peer rejected metadata piece {piece}"));
            }
            Message::Bitfield(b) => {
                f.said.bitfield = Some(b.to_vec());
                f.said.all = None;
                f.said.haves.clear();
            }
            Message::HaveAll | Message::HaveNone => {
                f.said.bitfield = None;
                f.said.all = Some(matches!(msg, Message::HaveAll));
                f.said.haves.clear();
            }
            Message::Have(i) => {
                if f.said.haves.len() < MAX_HAVES {
                    f.said.haves.push(i);
                }
            }
            Message::Choke => f.said.unchoked = false,
            Message::Unchoke => f.said.unchoked = true,
            Message::Interested => f.said.interested = true,
            Message::NotInterested => f.said.interested = false,
            // Nothing to give yet, and nothing asked.
            _ => {}
        }
    }
}

impl WireHandler for Relay {
    fn should_send_bitfield(&self) -> bool {
        false
    }

    fn serialize_bitfield_message_to_buf(&self, _buf: &mut [u8]) -> anyhow::Result<usize> {
        Ok(0)
    }

    fn on_handshake(&self, handshake: Handshake, kind: ConnectionKind) -> anyhow::Result<()> {
        if let Some(t) = self.target() {
            return t.on_handshake(handshake, kind);
        }
        if let Stage::Fetching(f) = &mut *self.stage.lock() {
            f.said.handshake = Some((handshake, kind));
            if !handshake.supports_extended() {
                f.fail(anyhow::anyhow!("peer doesn't speak the extension protocol"));
            }
        }
        Ok(())
    }

    fn on_extended_handshake(&self, hs: &ExtendedHandshake<'_>) -> anyhow::Result<()> {
        if let Some(t) = self.target() {
            return t.on_extended_handshake(hs);
        }
        let mut stage = self.stage.lock();
        let Stage::Fetching(f) = &mut *stage else {
            return Ok(());
        };
        f.said.extended = Some(ExtendedHandshake {
            m: hs.m,
            p: hs.p,
            v: None,
            yourip: hs.yourip,
            ipv4: hs.ipv4,
            ipv6: hs.ipv6,
            reqq: hs.reqq,
            metadata_size: hs.metadata_size,
            upload_only: hs.upload_only,
        });
        if f.result.is_none() || f.received.is_some() {
            return Ok(());
        }
        let size = match (hs.m.ut_metadata, hs.metadata_size) {
            (Some(_), Some(size)) => size,
            _ => {
                f.fail(anyhow::anyhow!("peer doesn't send metadata"));
                return Ok(());
            }
        };
        match Received::new(size) {
            Ok(received) => {
                for piece in 0..received.piece_count() {
                    self.writer
                        .send(WriterRequest::UtMetadata(MetadataOut::Request(piece)))?;
                }
                f.received = Some(received);
            }
            Err(e) => f.fail(e),
        }
        Ok(())
    }

    fn on_received_message<'a>(&'a self, msg: Message<'a>) -> BoxFuture<'a, anyhow::Result<()>> {
        if let Some(t) = self.target() {
            return Box::pin(async move { t.on_received_message(msg).await });
        }
        if let Stage::Fetching(f) = &mut *self.stage.lock() {
            trace!(?msg, "received while fetching");
            self.on_fetching_message(f, msg);
        }
        Box::pin(std::future::ready(Ok(())))
    }

    fn should_transmit_have(&self, id: ValidPieceIndex) -> bool {
        self.target().is_some_and(|t| t.should_transmit_have(id))
    }

    fn on_uploaded_bytes(&self, bytes: u32) {
        if let Some(t) = self.target() {
            t.on_uploaded_bytes(bytes)
        }
    }

    fn on_answered(&self, cost: usize) {
        if let Some(t) = self.target() {
            t.on_answered(cost)
        }
    }

    fn on_block_sent(&self, chunk: &ChunkInfo) {
        if let Some(t) = self.target() {
            t.on_block_sent(chunk)
        }
    }

    fn read_chunk<'a>(
        &'a self,
        chunk: &'a ChunkInfo,
        buf: &'a mut [u8],
    ) -> BoxFuture<'a, anyhow::Result<()>> {
        match self.target() {
            Some(t) => Box::pin(async move { t.read_chunk(chunk, buf).await }),
            None => Box::pin(async { bail!("no pieces are sent while fetching metadata") }),
        }
    }

    fn awaiting_data(&self) -> bool {
        match self.target() {
            Some(t) => t.awaiting_data(),
            // A quiet peer is kept while the metadata comes from others.
            None => false,
        }
    }

    fn peer_info(&self, info: WirePeerInfo) {
        if let Some(t) = self.target() {
            return t.peer_info(info);
        }
        if let Stage::Fetching(f) = &mut *self.stage.lock() {
            f.said.info = Some(info);
        }
    }

    fn client_name_and_version(&self) -> &str {
        &self.client_name
    }
}
