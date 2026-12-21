//! A magnet link's metadata (BEP 9). Every peer the DHT and the trackers find is asked for
//! the info dictionary, [`AT_ONCE`] at a time, and the first whole copy whose SHA-1 is the
//! info hash wins. A peer gets [`PEER_TIMEOUT`] for all of it, and one that rejects a piece
//! is dropped at once. Peers that connect to us for the info hash meanwhile are asked too,
//! and kept for the torrent (see `held`).

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, bail};
use bytes::Bytes;
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use parking_lot::Mutex;
use tokio::sync::{Semaphore, mpsc::UnboundedSender, oneshot};
use tracing::{Instrument, debug, debug_span, trace};

use super::held::Held;
use crate::exchange::{IncomingPeer, MetadataFetch, MetadataFetched, MetadataFetcher};
use crate::meta::sha1::Sha1;
use crate::meta::sha256::sha256;
use crate::meta::{CHUNK_SIZE, ChunkInfo, Id20, Id32, ValidPieceIndex};
use crate::wire::msg::{
    ExtendedHandshake, ExtendedMessage, Handshake, Message, MetadataOut, UtMetadata, UtMetadataData,
};
use crate::wire::{
    BoxFuture, ConnectionKind, PeerConnectionOptions, PeerWire, WireConnect, WireHandler, WirePeer,
    WriterRequest,
};

/// Peers asked at the same time.
const AT_ONCE: usize = 128;
/// Peers being asked or waiting for their turn: no more are taken from the DHT and the
/// trackers until some are done.
const MAX_WAITING: usize = 4 * AT_ONCE;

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
        Box::pin(search(fetch))
    }
}

/// One peer being asked: the info dictionary, or why not.
type Asking = BoxFuture<'static, anyhow::Result<Bytes>>;

/// What the info dictionary must hash to: a v1 or hybrid torrent's SHA-1, a v2-only
/// torrent's SHA-256.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InfoCheck {
    V1(Id20),
    V2(Id32),
}

impl InfoCheck {
    pub(crate) fn of(info_hash: Id20, v2: Option<Id32>) -> Self {
        match v2 {
            Some(v2) if v2.truncate() == info_hash => Self::V2(v2),
            _ => Self::V1(info_hash),
        }
    }

    fn matches(&self, info: &[u8]) -> bool {
        match self {
            Self::V1(h) => {
                let mut sha1 = Sha1::new();
                sha1.update(info);
                sha1.finish() == h.0
            }
            Self::V2(h) => sha256(info) == h.0,
        }
    }
}

/// What asking any peer of one search needs.
struct Search {
    info_hash: Id20,
    check: InfoCheck,
    peer_id: Id20,
    peer_opts: PeerConnectionOptions,
    wire: Arc<dyn PeerWire>,
    connect: Arc<dyn WireConnect>,
    client_name: String,
    slots: Arc<Semaphore>,
}

async fn search(fetch: MetadataFetch) -> MetadataFetched {
    let MetadataFetch {
        info_hash,
        info_hash_v2,
        peer_id,
        mut peers,
        peer_opts,
        wire,
        connect,
        client_name,
        mut incoming,
    } = fetch;
    let s = Search {
        info_hash,
        check: InfoCheck::of(info_hash, info_hash_v2),
        peer_id,
        peer_opts,
        wire,
        connect,
        client_name,
        slots: Arc::new(Semaphore::new(AT_ONCE)),
    };
    let mut dialed = Vec::new();
    let mut seen = HashSet::new();
    let mut held = Vec::new();
    let mut asking: FuturesUnordered<Asking> = FuturesUnordered::new();
    let (mut more_peers, mut more_incoming) = (true, true);
    loop {
        if !more_peers && asking.is_empty() {
            debug!(
                ?info_hash,
                dialed = dialed.len(),
                "no peer gave the metadata"
            );
            return MetadataFetched::NotFound;
        }
        tokio::select! {
            Some(asked) = asking.next() => match asked {
                Ok(info_bytes) => {
                    let held = held
                        .into_iter()
                        .filter(Held::is_connected)
                        .map(Held::into_peer)
                        .collect();
                    return MetadataFetched::Found { info_bytes, peers, seen: dialed, held };
                }
                Err(e) => debug!("{e:#}"),
            },
            next = peers.next(), if more_peers && asking.len() < MAX_WAITING => match next {
                Some(addr) => {
                    if seen.insert(addr) {
                        dialed.push(addr);
                        asking.push(s.dial(addr));
                    }
                }
                None => more_peers = false,
            },
            next = incoming.recv(), if more_incoming => match next {
                Some(peer) => asking.extend(s.hold(peer, &mut held)),
                None => more_incoming = false,
            },
        }
    }
}

impl Search {
    /// Dials `addr` and asks it, once a slot is free.
    fn dial(&self, addr: SocketAddr) -> Asking {
        let (tx, rx) = oneshot::channel();
        let (writer, writer_rx) = tokio::sync::mpsc::unbounded_channel();
        let asker = Asker {
            check: self.check,
            client_name: self.client_name.clone(),
            writer,
            received: Mutex::new(None),
            done: Mutex::new(Some(tx)),
        };
        let peer = WirePeer {
            addr,
            info_hash: self.info_hash,
            peer_id: self.peer_id,
            options: self.peer_opts,
        };
        let (wire, connect, slots) = (self.wire.clone(), self.connect.clone(), self.slots.clone());
        Box::pin(
            async move {
                let _slot = slots.acquire_owned().await?;
                // Nobody sends haves on this connection.
                let (_haves_tx, haves) = tokio::sync::broadcast::channel(1);
                let connection = wire.outgoing(peer, &asker, &*connect, writer_rx, haves);
                let asked = async {
                    tokio::select! {
                        got = rx => got.context("connection ended")?,
                        ended = connection => match ended {
                            Ok(()) => bail!("connection ended before the metadata"),
                            Err(e) => Err(e.into()),
                        },
                    }
                };
                tokio::time::timeout(PEER_TIMEOUT, asked)
                    .await
                    .unwrap_or_else(|_| bail!("timed out"))
                    .with_context(|| format!("no metadata from {addr}"))
            }
            .instrument(debug_span!("metadata_from_peer", ?addr)),
        )
    }

    /// Asks a peer that connected to us, and keeps it for the torrent. Asked even if we
    /// dialed it already: connecting in may be the only way it can be reached. Its address
    /// (an outgoing port) isn't worth dialing. `None` once enough are kept: it is closed.
    fn hold(&self, peer: IncomingPeer, held: &mut Vec<Held>) -> Option<Asking> {
        held.retain(Held::is_connected);
        let addr = peer.addr;
        if held.len() >= MAX_HELD {
            debug!(?addr, "holding enough incoming peers, closing");
            return None;
        }
        let (one, rx) = Held::start(
            peer,
            self.info_hash,
            self.check,
            self.peer_id,
            self.peer_opts,
            self.wire.clone(),
            self.client_name.clone(),
        );
        held.push(one);
        Some(Box::pin(async move {
            match tokio::time::timeout(PEER_TIMEOUT, rx).await {
                Ok(Ok(got)) => got,
                Ok(Err(_)) => Err(anyhow::anyhow!("connection ended")),
                Err(_) => Err(anyhow::anyhow!("timed out")),
            }
            .with_context(|| format!("no metadata from {addr} (connected to us)"))
        }))
    }
}

/// The pieces of the info dictionary received so far.
pub(crate) struct Received {
    size: u32,
    /// The pieces from the first on. Grows as they arrive: a peer may claim a size it never
    /// sends.
    data: Vec<u8>,
    /// Pieces that came before one that goes in front of them.
    early: HashMap<u32, Vec<u8>>,
    got: Vec<bool>,
    missing: usize,
}

impl Received {
    pub(crate) fn new(size: u32) -> anyhow::Result<Self> {
        if !(1..=MAX_SIZE).contains(&size) {
            bail!("metadata size {size} is out of range");
        }
        let pieces = size.div_ceil(CHUNK_SIZE) as usize;
        Ok(Self {
            size,
            data: Vec::new(),
            early: HashMap::new(),
            got: vec![false; pieces],
            missing: pieces,
        })
    }

    pub(crate) fn piece_count(&self) -> u32 {
        self.got.len() as u32
    }

    /// Takes one piece. The whole dictionary once the last one is in and its hash matches.
    pub(crate) fn add(
        &mut self,
        d: &UtMetadataData<'_>,
        check: &InfoCheck,
    ) -> anyhow::Result<Option<Bytes>> {
        let piece = d.piece();
        let Some(got) = self.got.get_mut(piece as usize) else {
            bail!("piece {piece} out of range");
        };
        if *got {
            bail!("piece {piece} received twice");
        }
        let start = (piece * CHUNK_SIZE) as usize;
        let end = (start + CHUNK_SIZE as usize).min(self.size as usize);
        if d.len() != end - start {
            bail!(
                "piece {piece} is {} bytes, expected {}",
                d.len(),
                end - start
            );
        }
        *got = true;
        if self.data.len() == start {
            self.data.resize(end, 0);
            d.copy_to_slice(&mut self.data[start..end]);
            let mut next = piece + 1;
            while let Some(p) = self.early.remove(&next) {
                self.data.extend_from_slice(&p);
                next += 1;
            }
        } else {
            let mut p = vec![0; end - start];
            d.copy_to_slice(&mut p);
            self.early.insert(piece, p);
        }
        self.missing -= 1;
        if self.missing > 0 {
            return Ok(None);
        }
        if !check.matches(&self.data) {
            bail!("metadata doesn't match the info hash");
        }
        Ok(Some(std::mem::take(&mut self.data).into()))
    }
}

/// The handler of a connection we dialed to ask for the metadata.
struct Asker {
    check: InfoCheck,
    client_name: String,
    writer: UnboundedSender<WriterRequest>,
    /// Set by the peer's extended handshake.
    received: Mutex<Option<Received>>,
    done: Mutex<Option<oneshot::Sender<anyhow::Result<Bytes>>>>,
}

impl Asker {
    fn on_metadata(&self, m: UtMetadata<'_>) -> anyhow::Result<()> {
        let d = match m {
            UtMetadata::Data(d) => d,
            UtMetadata::Reject(piece) => bail!("peer rejected metadata piece {piece}"),
            UtMetadata::Request(_) => return Ok(()),
        };
        let mut received = self.received.lock();
        let received = received
            .as_mut()
            .context("metadata before the extension handshake")?;
        if let Some(info) = received.add(&d, &self.check)?
            && let Some(done) = self.done.lock().take()
        {
            let _ = done.send(Ok(info));
        }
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
        let mut asked = self.received.lock();
        if asked.is_some() {
            // It says hello again (its settings changed): it was asked already.
            return Ok(());
        }
        let received = Received::new(size)?;
        let pieces = received.piece_count();
        *asked = Some(received);
        drop(asked);
        for piece in 0..pieces {
            self.writer
                .send(WriterRequest::UtMetadata(MetadataOut::Request(piece)))?;
        }
        Ok(())
    }

    fn on_received_message<'a>(&'a self, msg: Message<'a>) -> BoxFuture<'a, anyhow::Result<()>> {
        trace!(?msg, "received");
        let r = match msg {
            Message::Extended(ExtendedMessage::UtMetadata(m)) => self.on_metadata(m),
            _ => Ok(()),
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
        Box::pin(async { bail!("no pieces are sent while fetching metadata") })
    }

    fn client_name_and_version(&self) -> &str {
        &self.client_name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info_hash_of(b: &[u8]) -> InfoCheck {
        let mut h = Sha1::new();
        h.update(b);
        InfoCheck::V1(Id20::new(h.finish()))
    }

    fn piece(i: u32, total: u32, data: &[u8]) -> UtMetadataData<'_> {
        UtMetadataData::from_bytes(i, total, data)
    }

    #[test]
    fn pieces_in_any_order() {
        let data: Vec<u8> = (0..40_000u32).map(|i| (i % 251) as u8).collect();
        let hash = info_hash_of(&data);
        let total = data.len() as u32;
        let mut r = Received::new(total).unwrap();
        assert_eq!(r.piece_count(), 3);
        let add = |r: &mut Received, i, range: std::ops::Range<usize>| {
            r.add(&piece(i, total, &data[range]), &hash).unwrap()
        };
        assert!(add(&mut r, 2, 32768..40_000).is_none());
        assert!(add(&mut r, 0, 0..16384).is_none());
        let done = add(&mut r, 1, 16384..32768);
        assert_eq!(done.unwrap().as_ref(), &data[..]);
    }

    #[test]
    fn a_late_piece_alone_takes_no_room_for_the_ones_before_it() {
        let block = vec![3u8; CHUNK_SIZE as usize];
        let mut r = Received::new(MAX_SIZE).unwrap();
        let last = r.piece_count() - 1;
        let hash = info_hash_of(b"Moonforge");
        assert!(
            r.add(&piece(last, MAX_SIZE, &block), &hash)
                .unwrap()
                .is_none()
        );
        assert_eq!(r.data.capacity(), 0);
    }

    #[test]
    fn a_peer_that_says_hello_again_is_not_asked_again() {
        let (writer, mut asked) = tokio::sync::mpsc::unbounded_channel();
        let asker = Asker {
            check: info_hash_of(b"Starfall"),
            client_name: String::new(),
            writer,
            received: Mutex::new(None),
            done: Mutex::new(None),
        };
        let mut hs = ExtendedHandshake {
            metadata_size: Some(3 * CHUNK_SIZE),
            ..Default::default()
        };
        hs.m.ut_metadata = Some(2);
        for _ in 0..5 {
            asker.on_extended_handshake(&hs).unwrap();
        }
        let requests = std::iter::from_fn(|| asked.try_recv().ok()).count();
        assert_eq!(requests, 3);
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
        assert_eq!(Received::new(MAX_SIZE).unwrap().data.capacity(), 0);
    }
}
