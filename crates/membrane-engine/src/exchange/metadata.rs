//! A magnet link's metadata from peers (BEP 9), from librqbit's `peer_info_reader` and
//! `dht_utils`: each peer the DHT or a tracker finds is asked for the info dictionary, many
//! at once, and the first whole copy whose SHA-1 matches the info hash wins. Peers that
//! connect to us for the info hash meanwhile are asked too, and kept for the torrent (see
//! `held`).
//!
//! Changed from librqbit: a peer gets [`PEER_TIMEOUT`] to send it all (one that kept the
//! connection alive without answering held its slot for good), a reject ends that peer at
//! once, and the buffer grows as pieces arrive instead of being allocated to the size the
//! peer claims (up to 32 MiB for each of 128 peers at once).

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use super::held::Held;
use crate::bt::exchange::{MetadataFetch, MetadataFetched, MetadataFetcher};
use crate::bt::peer_wire::{
    BoxFuture, ConnectionKind, PeerConnectionOptions, PeerWire, WireConnect, WireHandler, WirePeer,
    WriterRequest,
};
use anyhow::{Context, bail};
use bytes::Bytes;
use futures::{FutureExt, StreamExt};
use futures::stream::FuturesUnordered;
use crate::meta::CHUNK_SIZE;
use crate::meta::Id20;
use crate::meta::{ChunkInfo, ValidPieceIndex};
use crate::meta::sha1::Sha1;
use parking_lot::Mutex;
use crate::wire::msg::{
    ExtendedHandshake, ExtendedMessage, Handshake, Message, MetadataOut, UtMetadata, UtMetadataData,
};
use tokio::sync::mpsc::UnboundedSender;
use tracing::{Instrument, debug, debug_span, trace};

/// Peers asked at the same time.
const AT_ONCE: usize = 128;

/// How long one peer gets, from connecting to the last piece.
pub const PEER_TIMEOUT: Duration = Duration::from_secs(60);

/// Incoming peers kept for the torrent at most.
const MAX_HELD: usize = 100;

/// The largest info dictionary taken (a torrent with a few hundred thousand files).
pub const MAX_SIZE: u32 = 32 * 1024 * 1024;

/// Fetches magnet links' metadata; see the module docs.
#[derive(Debug, Default, Clone, Copy)]
pub struct Metadata;

impl MetadataFetcher for Metadata {
    fn fetch(&self, fetch: MetadataFetch) -> BoxFuture<'static, MetadataFetched> {
        Box::pin(fetch_from_peers(fetch))
    }
}

async fn fetch_from_peers(fetch: MetadataFetch) -> MetadataFetched {
    let MetadataFetch {
        info_hash,
        peer_id,
        mut peers,
        peer_opts,
        wire,
        connect,
        client_name,
        mut incoming,
    } = fetch;
    let slots = Arc::new(tokio::sync::Semaphore::new(AT_ONCE));
    let mut seen = HashSet::new();
    let mut tried = Vec::new();
    let mut attempts = FuturesUnordered::new();
    let mut held: Vec<Held> = Vec::new();
    let attempt = |addr: SocketAddr| {
        let one = Attempt {
            addr,
            info_hash,
            peer_id,
            peer_opts,
            wire: wire.clone(),
            connect: connect.clone(),
            client_name: client_name.clone(),
        };
        let slots = slots.clone();
        async move {
            let _slot = slots.acquire_owned().await?;
            tokio::time::timeout(PEER_TIMEOUT, one.run())
                .instrument(debug_span!("metadata_from_peer", ?addr))
                .await
                .unwrap_or_else(|_| bail!("timed out"))
                .with_context(|| format!("no metadata from {addr}"))
        }
    };
    let mut peers_ended = false;
    let mut incoming_ended = false;

    loop {
        if peers_ended && attempts.is_empty() {
            debug!(?info_hash, tried = tried.len(), "no peer gave the metadata");
            return MetadataFetched::NotFound;
        }
        tokio::select! {
            done = attempts.next(), if !attempts.is_empty() => {
                match done {
                    Some(Ok(info_bytes)) => {
                        let held = held
                            .into_iter()
                            .filter(Held::is_connected)
                            .map(Held::into_peer)
                            .collect();
                        return MetadataFetched::Found { info_bytes, peers, seen: tried, held };
                    }
                    Some(Err(e)) => debug!("{e:#}"),
                    None => {}
                }
            }
            next = peers.next(), if !peers_ended => {
                match next {
                    Some(addr) => {
                        if seen.insert(addr) {
                            tried.push(addr);
                            attempts.push(attempt(addr).boxed());
                        }
                    }
                    None => peers_ended = true,
                }
            }
            next = incoming.recv(), if !incoming_ended => {
                match next {
                    // Asked even if we dialed it already: connecting in may be the only way
                    // it can be reached. Its address (an outgoing port) isn't worth dialing.
                    // Kept for the torrent (see `held`).
                    Some(peer) => {
                        held.retain(Held::is_connected);
                        if held.len() >= MAX_HELD {
                            debug!(addr = ?peer.addr, "holding enough incoming peers, closing");
                            continue;
                        }
                        let addr = peer.addr;
                        let (one, result) = Held::start(
                            peer,
                            info_hash,
                            peer_id,
                            peer_opts,
                            wire.clone(),
                            client_name.clone(),
                        );
                        held.push(one);
                        attempts.push(
                            async move {
                                tokio::time::timeout(PEER_TIMEOUT, result)
                                    .await
                                    .unwrap_or_else(|_| Ok(Err(anyhow::anyhow!("timed out"))))
                                    .unwrap_or_else(|_| Err(anyhow::anyhow!("connection ended")))
                                    .with_context(|| format!("no metadata from {addr} (connected to us)"))
                            }
                            .boxed(),
                        );
                    }
                    None => incoming_ended = true,
                }
            }
        }
    }
}

/// Asking one peer.
struct Attempt {
    addr: SocketAddr,
    info_hash: Id20,
    peer_id: Id20,
    peer_opts: PeerConnectionOptions,
    wire: Arc<dyn PeerWire>,
    connect: Arc<dyn WireConnect>,
    client_name: String,
}

impl Attempt {
    async fn run(self) -> anyhow::Result<Bytes> {
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let (writer_tx, writer_rx) = tokio::sync::mpsc::unbounded_channel();
        let handler = Handler {
            info_hash: self.info_hash,
            writer_tx,
            result_tx: Mutex::new(Some(result_tx)),
            received: Mutex::new(None),
            client_name: self.client_name,
        };
        // Nobody sends haves on this connection.
        let (_haves_tx, haves_rx) = tokio::sync::broadcast::channel(1);
        let peer = WirePeer {
            addr: self.addr,
            info_hash: self.info_hash,
            peer_id: self.peer_id,
            options: self.peer_opts,
        };
        let connection = self
            .wire
            .outgoing(peer, &handler, &*self.connect, writer_rx, haves_rx);
        tokio::select! {
            result = result_rx => result.context("connection ended")?,
            ended = connection => match ended {
                Ok(()) => bail!("connection ended before the metadata"),
                Err(e) => Err(e.into()),
            }
        }
    }
}

/// The pieces of the info dictionary received so far.
pub(crate) struct Received {
    size: u32,
    pieces: Vec<bool>,
    left: usize,
    buffer: Vec<u8>,
}

impl Received {
    pub(crate) fn new(size: u32) -> anyhow::Result<Self> {
        if size == 0 || size > MAX_SIZE {
            bail!("metadata size {size} is out of range");
        }
        let count = size.div_ceil(CHUNK_SIZE) as usize;
        Ok(Self {
            size,
            pieces: vec![false; count],
            left: count,
            buffer: Vec::new(),
        })
    }

    pub(crate) fn piece_count(&self) -> u32 {
        self.pieces.len() as u32
    }

    fn piece_len(&self, piece: u32) -> usize {
        let start = piece * CHUNK_SIZE;
        (self.size - start).min(CHUNK_SIZE) as usize
    }

    /// Takes one piece; the whole dictionary once it is complete and its hash matches.
    pub(crate) fn add(
        &mut self,
        d: &UtMetadataData<'_>,
        info_hash: &Id20,
    ) -> anyhow::Result<Option<Bytes>> {
        let piece = d.piece();
        if piece as usize >= self.pieces.len() {
            bail!("piece {piece} out of range");
        }
        let len = self.piece_len(piece);
        if d.len() != len {
            bail!("piece {piece} is {} bytes, expected {len}", d.len());
        }
        if self.pieces[piece as usize] {
            bail!("piece {piece} received twice");
        }
        let start = (piece * CHUNK_SIZE) as usize;
        if self.buffer.len() < start + len {
            self.buffer.resize(start + len, 0);
        }
        d.copy_to_slice(&mut self.buffer[start..start + len]);
        self.pieces[piece as usize] = true;
        self.left -= 1;
        if self.left > 0 {
            return Ok(None);
        }
        let mut hash = Sha1::new();
        hash.update(&self.buffer);
        if hash.finish() != info_hash.0 {
            bail!("metadata doesn't match the info hash");
        }
        Ok(Some(Bytes::from(std::mem::take(&mut self.buffer))))
    }
}

struct Handler {
    info_hash: Id20,
    writer_tx: UnboundedSender<WriterRequest>,
    result_tx: Mutex<Option<tokio::sync::oneshot::Sender<anyhow::Result<Bytes>>>>,
    received: Mutex<Option<Received>>,
    client_name: String,
}

impl Handler {
    fn on_message(&self, msg: Message<'_>) -> anyhow::Result<()> {
        trace!(?msg, "received");
        match msg {
            Message::Extended(ExtendedMessage::UtMetadata(UtMetadata::Data(d))) => {
                let done = self
                    .received
                    .lock()
                    .as_mut()
                    .context("metadata before the extension handshake")?
                    .add(&d, &self.info_hash)?;
                if let Some(bytes) = done
                    && let Some(tx) = self.result_tx.lock().take()
                {
                    let _ = tx.send(Ok(bytes));
                }
            }
            Message::Extended(ExtendedMessage::UtMetadata(UtMetadata::Reject(piece))) => {
                bail!("peer rejected metadata piece {piece}");
            }
            _ => {}
        }
        Ok(())
    }
}

impl WireHandler for Handler {
    fn should_send_bitfield(&self) -> bool {
        false
    }

    fn serialize_bitfield_message_to_buf(&self, _buf: &mut [u8]) -> anyhow::Result<usize> {
        Ok(0)
    }

    fn on_handshake(&self, handshake: Handshake, _kind: ConnectionKind) -> anyhow::Result<()> {
        if !handshake.supports_extended() {
            bail!("peer doesn't speak the extension protocol, needed for metadata");
        }
        Ok(())
    }

    fn on_extended_handshake(&self, hs: &ExtendedHandshake<'_>) -> anyhow::Result<()> {
        if hs.m.ut_metadata.is_none() {
            bail!("peer doesn't send metadata");
        }
        let size = hs
            .metadata_size
            .context("peer didn't say the metadata size")?;
        let received = Received::new(size)?;
        let count = received.piece_count();
        *self.received.lock() = Some(received);
        for piece in 0..count {
            self.writer_tx
                .send(WriterRequest::UtMetadata(MetadataOut::Request(piece)))?;
        }
        Ok(())
    }

    fn on_received_message<'a>(&'a self, msg: Message<'a>) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move { self.on_message(msg) })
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
        Box::pin(async { bail!("no pieces are sent while fetching metadata") })
    }

    fn client_name_and_version(&self) -> &str {
        &self.client_name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info_hash_of(b: &[u8]) -> Id20 {
        let mut h = Sha1::new();
        h.update(b);
        Id20::new(h.finish())
    }

    fn piece(i: u32, total: u32, data: &[u8]) -> UtMetadataData<'_> {
        UtMetadataData::from_bytes(i, total, data)
    }

    #[test]
    fn pieces_in_any_order() {
        let data: Vec<u8> = (0..40_000u32).map(|i| (i % 251) as u8).collect();
        let hash = info_hash_of(&data);
        let mut r = Received::new(data.len() as u32).unwrap();
        assert_eq!(r.piece_count(), 3);
        let total = data.len() as u32;
        assert!(
            r.add(&piece(2, total, &data[32768..]), &hash)
                .unwrap()
                .is_none()
        );
        assert!(
            r.add(&piece(0, total, &data[..16384]), &hash)
                .unwrap()
                .is_none()
        );
        let done = r.add(&piece(1, total, &data[16384..32768]), &hash).unwrap();
        assert_eq!(done.unwrap().as_ref(), &data[..]);
    }

    #[test]
    fn wrong_pieces_are_refused() {
        let data = vec![7u8; 20_000];
        let hash = info_hash_of(&data);
        let total = data.len() as u32;
        let mut r = Received::new(total).unwrap();
        // Too short, out of range, twice.
        assert!(r.add(&piece(1, total, &data[..100]), &hash).is_err());
        assert!(r.add(&piece(2, total, &data[..100]), &hash).is_err());
        r.add(&piece(0, total, &data[..16384]), &hash).unwrap();
        assert!(r.add(&piece(0, total, &data[..16384]), &hash).is_err());
    }

    #[test]
    fn a_wrong_hash_is_refused() {
        let data = vec![1u8; 100];
        let mut r = Received::new(100).unwrap();
        let other = info_hash_of(b"Moonforge");
        assert!(r.add(&piece(0, 100, &data), &other).is_err());
    }

    #[test]
    fn sizes_out_of_range() {
        assert!(Received::new(0).is_err());
        assert!(Received::new(MAX_SIZE + 1).is_err());
        // Nothing is allocated for the claimed size up front.
        assert!(Received::new(MAX_SIZE).unwrap().buffer.capacity() == 0);
    }
}
