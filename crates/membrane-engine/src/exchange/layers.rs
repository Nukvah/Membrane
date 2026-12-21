//! The piece layers a v2 torrent lacks (BEP 52), from peers: a v2-only torrent checks every
//! piece against them, so it gets them before it starts. Each peer the DHT and trackers find
//! is asked, [`AT_ONCE`] at a time, with hash requests for the ranges not in yet; every answer
//! is checked against the file's root, so any peer's will do. A peer that refuses one, or
//! sends a wrong one, is dropped.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, bail};
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use parking_lot::Mutex;
use tokio::sync::{Notify, Semaphore, mpsc::UnboundedSender};
use tracing::{Instrument, debug, debug_span, trace};

use crate::meta::{ChunkInfo, HashRequest, Id20, LayersWanted, ValidPieceIndex};
use crate::torrent::PeerStream;
use crate::wire::msg::{ExtendedHandshake, Handshake, Message};
use crate::wire::{
    BoxFuture, ConnectionKind, PeerConnectionOptions, PeerWire, WireConnect, WireHandler, WirePeer,
    WriterRequest,
};

/// Peers asked at the same time.
const AT_ONCE: usize = 16;

/// Requests open with one peer at once.
const PER_PEER: usize = 8;

/// How long one peer gets between answers.
const PEER_TIMEOUT: Duration = Duration::from_secs(30);

/// The most piece layers taken, all files together: the hashes of 2 million pieces, enough
/// for 2 TB in 1 MiB pieces.
pub const MAX_BYTES: u64 = 64 * 1024 * 1024;

/// Getting one torrent's piece layers.
pub struct LayersFetch {
    pub info_hash: Id20,
    pub peer_id: Id20,
    pub peers: PeerStream,
    pub wire: Arc<dyn PeerWire>,
    pub connect: Arc<dyn WireConnect>,
    pub client_name: String,
    pub want: LayersWanted,
}

/// The layers, and the peers tried, for the torrent to try for pieces.
pub struct LayersFetched {
    pub layers: Vec<([u8; 32], Vec<u8>)>,
    pub peers: PeerStream,
    pub seen: Vec<SocketAddr>,
}

/// What the peers being asked share.
struct Shared {
    want: Mutex<LayersWanted>,
    done: Notify,
}

pub async fn fetch(f: LayersFetch) -> anyhow::Result<LayersFetched> {
    if f.want.bytes() > MAX_BYTES {
        bail!(
            "the torrent's piece layers are {} MiB, more than the {} MiB taken",
            f.want.bytes() >> 20,
            MAX_BYTES >> 20
        );
    }
    let shared = Arc::new(Shared {
        want: Mutex::new(f.want),
        done: Notify::new(),
    });
    let slots = Arc::new(Semaphore::new(AT_ONCE));
    let mut peers = f.peers;
    let mut seen = HashSet::new();
    let mut dialed = Vec::new();
    let mut asking = FuturesUnordered::new();
    let mut more_peers = true;
    loop {
        if shared.want.lock().is_done() {
            break;
        }
        if !more_peers && asking.is_empty() {
            bail!("no peer sent the torrent's piece layers, and there are no more peers to ask");
        }
        tokio::select! {
            () = shared.done.notified() => {}
            Some(r) = asking.next() => {
                if let Err(e) = r {
                    debug!("{e:#}");
                }
            }
            next = peers.next(), if more_peers => match next {
                Some(addr) => {
                    if seen.insert(addr) {
                        dialed.push(addr);
                        let peer = WirePeer {
                            addr,
                            info_hash: f.info_hash,
                            peer_id: f.peer_id,
                            options: PeerConnectionOptions {
                                v2: true,
                                ..Default::default()
                            },
                        };
                        asking.push(ask(
                            peer,
                            shared.clone(),
                            slots.clone(),
                            f.wire.clone(),
                            f.connect.clone(),
                            f.client_name.clone(),
                        ));
                    }
                }
                None => more_peers = false,
            },
        }
    }
    drop(asking);
    let want = Arc::try_unwrap(shared)
        .map_err(|_| anyhow::anyhow!("piece layers still shared"))?
        .want
        .into_inner();
    debug!(peers = dialed.len(), "got the piece layers");
    Ok(LayersFetched {
        layers: want.into_layers(),
        peers,
        seen: dialed,
    })
}

/// Dials a peer, once a slot is free, and asks it until the layers are in.
fn ask(
    peer: WirePeer,
    shared: Arc<Shared>,
    slots: Arc<Semaphore>,
    wire: Arc<dyn PeerWire>,
    connect: Arc<dyn WireConnect>,
    client_name: String,
) -> BoxFuture<'static, anyhow::Result<()>> {
    let addr = peer.addr;
    Box::pin(
        async move {
            let _slot = slots.acquire_owned().await?;
            if shared.want.lock().is_done() {
                return Ok(());
            }
            let (writer, writer_rx) = tokio::sync::mpsc::unbounded_channel();
            let (heard_tx, mut heard) = tokio::sync::mpsc::unbounded_channel();
            let asker = Asker {
                shared: shared.clone(),
                client_name,
                writer,
                asked: Mutex::new(Vec::new()),
                heard: heard_tx,
            };
            let (_haves_tx, haves) = tokio::sync::broadcast::channel(1);
            let connection = wire.outgoing(peer, &asker, &*connect, writer_rx, haves);
            tokio::pin!(connection);
            loop {
                tokio::select! {
                    ended = &mut connection => {
                        ended?;
                        bail!("connection ended");
                    }
                    () = shared.done.notified() => return Ok(()),
                    got = tokio::time::timeout(PEER_TIMEOUT, heard.recv()) => match got {
                        Ok(Some(())) => {}
                        Ok(None) => bail!("connection ended"),
                        Err(_) => bail!("no answer for {PEER_TIMEOUT:?}"),
                    },
                }
                if shared.want.lock().is_done() {
                    shared.done.notify_waiters();
                    return Ok(());
                }
            }
        }
        .instrument(debug_span!("piece_layers_from_peer", ?addr)),
    )
}

/// The handler of a connection asked for piece layers.
struct Asker {
    shared: Arc<Shared>,
    client_name: String,
    writer: UnboundedSender<WriterRequest>,
    /// Requests sent and not answered yet.
    asked: Mutex<Vec<HashRequest>>,
    /// Told of each answer.
    heard: UnboundedSender<()>,
}

impl Asker {
    /// Asks for ranges not in yet, up to [`PER_PEER`] open at once.
    fn ask_more(&self) -> anyhow::Result<()> {
        let wanted = self.shared.want.lock().requests();
        let mut asked = self.asked.lock();
        for q in wanted {
            if asked.len() >= PER_PEER {
                break;
            }
            if !asked.contains(&q) {
                asked.push(q);
                self.writer
                    .send(WriterRequest::Message(Message::HashRequest(q)))?;
            }
        }
        Ok(())
    }

    fn answered(&self, q: &HashRequest) -> anyhow::Result<()> {
        let mut asked = self.asked.lock();
        let at = asked
            .iter()
            .position(|a| a == q)
            .context("peer answered a hash request we didn't send")?;
        asked.swap_remove(at);
        Ok(())
    }
}

impl WireHandler for Asker {
    fn should_send_bitfield(&self) -> bool {
        false
    }

    fn serialize_bitfield_message_to_buf(&self, _buf: &mut [u8]) -> anyhow::Result<usize> {
        Ok(0)
    }

    fn on_handshake(&self, _handshake: Handshake, _kind: ConnectionKind) -> anyhow::Result<()> {
        // Sent after our bitfield (or "have none") and extension handshake.
        self.ask_more()
    }

    fn on_extended_handshake(&self, _hs: &ExtendedHandshake<'_>) -> anyhow::Result<()> {
        Ok(())
    }

    fn on_received_message<'a>(&'a self, msg: Message<'a>) -> BoxFuture<'a, anyhow::Result<()>> {
        let r = match msg {
            Message::Hashes(h) => (|| {
                self.answered(&h.req)?;
                self.shared.want.lock().add(&h.req, &h.to_vec())?;
                let _ = self.heard.send(());
                self.ask_more()
            })(),
            Message::HashReject(q) => Err(anyhow::anyhow!("peer refused hash request {q:?}")),
            other => {
                trace!(?other, "ignored while asking for piece layers");
                Ok(())
            }
        };
        Box::pin(std::future::ready(r))
    }

    fn should_transmit_have(&self, _id: ValidPieceIndex) -> bool {
        false
    }

    fn on_uploaded_bytes(&self, _bytes: u32) {}

    fn read_chunk<'a>(
        &'a self,
        _chunk: &'a ChunkInfo,
        _buf: &'a mut [u8],
    ) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async { bail!("no pieces are sent while asking for piece layers") })
    }

    fn client_name_and_version(&self) -> &str {
        &self.client_name
    }
}
