//! The piece layers a v2 torrent lacks (BEP 52), from peers: a v2-only torrent checks every
//! piece against them, so it gets them before it starts. Each peer the DHT and trackers find
//! is asked, [`AT_ONCE`] at a time, with hash requests for the ranges not in yet; every answer
//! is checked against the file's root, so any peer's will do. A peer that refuses one, or
//! sends a wrong one, is dropped.
//!
//! Each range goes to one peer at a time. A peer with room asks a second peer for a range
//! only once every missing range is out and that one has waited [`SECOND_AFTER`], so a slow
//! peer can't hold up the end, and a big layer isn't fetched once from every peer.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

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
/// Peers being asked or waiting for their turn, before more are taken from the DHT and the
/// trackers.
const MAX_WAITING: usize = 4 * AT_ONCE;

/// Requests open with one peer at once.
pub(crate) const PER_PEER: usize = 8;

/// How long a range waits on one peer before another may be asked for it too.
const SECOND_AFTER: Duration = Duration::from_secs(2);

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

/// What the peers being asked share (here, and in a running hybrid: `torrent::live::layers`).
pub(crate) struct Shared {
    pub(crate) want: Mutex<LayersWanted>,
    /// How many peers each range is out with now, and since when.
    out: Mutex<HashMap<HashRequest, (u32, Instant)>>,
    done: Notify,
}

impl Shared {
    pub(crate) fn new(want: LayersWanted) -> Self {
        Self {
            want: Mutex::new(want),
            out: Mutex::new(HashMap::new()),
            done: Notify::new(),
        }
    }

    /// Up to `room` ranges for a peer that has `mine` open: ranges nobody has asked for,
    /// in order; once there are none, a range out with one peer for [`SECOND_AFTER`].
    pub(crate) fn pick(&self, mine: &[HashRequest], room: usize) -> Vec<HashRequest> {
        let wanted = self.want.lock().requests();
        let mut out = self.out.lock();
        let now = Instant::now();
        let mut picked: Vec<HashRequest> = wanted
            .iter()
            .filter(|q| !out.contains_key(q))
            .take(room)
            .copied()
            .collect();
        if picked.is_empty() {
            picked = wanted
                .iter()
                .filter(|q| !mine.contains(q))
                .filter(|q| {
                    out.get(q)
                        .is_some_and(|&(n, at)| n == 1 && now - at >= SECOND_AFTER)
                })
                .take(room)
                .copied()
                .collect();
        }
        for q in &picked {
            out.entry(*q).or_insert((0, now)).0 += 1;
        }
        picked
    }

    /// A range is no longer out with one peer.
    pub(crate) fn back(&self, q: &HashRequest) {
        let mut out = self.out.lock();
        if let Some((n, _)) = out.get_mut(q) {
            *n -= 1;
            if *n == 0 {
                out.remove(q);
            }
        }
    }
}

pub async fn fetch(f: LayersFetch) -> anyhow::Result<LayersFetched> {
    if f.want.bytes() > MAX_BYTES {
        bail!(
            "the torrent's piece layers are {} MiB, more than the {} MiB taken",
            f.want.bytes() >> 20,
            MAX_BYTES >> 20
        );
    }
    let shared = Arc::new(Shared::new(f.want));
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
            next = peers.next(), if more_peers && asking.len() < MAX_WAITING => match next {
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
                started: Default::default(),
            };
            let (_haves_tx, haves) = tokio::sync::broadcast::channel(1);
            let connection = wire.outgoing(peer, &asker, &*connect, writer_rx, haves);
            tokio::pin!(connection);
            let mut last_heard = Instant::now();
            // A peer with room looks again now and then: a range out with a slow peer may be
            // its to ask for too (see `Shared::pick`).
            let mut tick = tokio::time::interval(Duration::from_millis(500));
            loop {
                tokio::select! {
                    ended = &mut connection => {
                        ended?;
                        bail!("connection ended");
                    }
                    () = shared.done.notified() => return Ok(()),
                    got = heard.recv() => match got {
                        Some(()) => last_heard = Instant::now(),
                        None => bail!("connection ended"),
                    },
                    _ = tick.tick() => {
                        if asker.asked.lock().is_empty() {
                            last_heard = Instant::now();
                        } else if last_heard.elapsed() > PEER_TIMEOUT {
                            bail!("no answer for {PEER_TIMEOUT:?}");
                        }
                        if asker.started.load(std::sync::atomic::Ordering::Relaxed) {
                            asker.ask_more()?;
                        }
                    }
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
    /// The handshakes are done, so requests can go out.
    started: std::sync::atomic::AtomicBool,
}

impl Asker {
    /// Asks for ranges not in yet, up to [`PER_PEER`] open at once.
    fn ask_more(&self) -> anyhow::Result<()> {
        let mut asked = self.asked.lock();
        let room = PER_PEER.saturating_sub(asked.len());
        if room == 0 {
            return Ok(());
        }
        for q in self.shared.pick(&asked, room) {
            asked.push(q);
            self.writer
                .send(WriterRequest::Message(Message::HashRequest(q)))?;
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
        self.shared.back(q);
        Ok(())
    }
}

impl Drop for Asker {
    /// What the peer still had open goes back to the others.
    fn drop(&mut self) {
        for q in self.asked.get_mut().drain(..) {
            self.shared.back(&q);
        }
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
        self.started
            .store(true, std::sync::atomic::Ordering::Relaxed);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::hashes::tests::{info_of, made, without_layers};

    fn shared(pieces: usize) -> (tempfile::TempDir, Shared) {
        let (dir, t) = made(pieces);
        let bare = info_of(&without_layers(&t));
        let shared = Shared {
            want: Mutex::new(LayersWanted::of(&bare)),
            out: Mutex::new(HashMap::new()),
            done: Notify::new(),
        };
        (dir, shared)
    }

    #[test]
    fn each_range_goes_to_one_peer_until_it_waits_too_long() {
        // 5000 pieces: ten ranges of 512.
        let (_dir, s) = shared(5000);
        let a = s.pick(&[], PER_PEER);
        assert_eq!(a.len(), PER_PEER);
        let b = s.pick(&[], PER_PEER);
        assert_eq!(b.len(), 2, "only the two ranges nobody has: {b:?}");
        assert!(b.iter().all(|q| !a.contains(q)));
        // Every range is out, and not for long: a third peer gets nothing.
        assert!(s.pick(&[], PER_PEER).is_empty());
        // Once a range has waited, a second peer may ask for it, but never a third.
        for (_, at) in s.out.lock().values_mut() {
            *at -= SECOND_AFTER;
        }
        let c = s.pick(&[], PER_PEER);
        assert_eq!(c.len(), PER_PEER);
        assert!(s.pick(&[], PER_PEER).len() == 2);
        assert!(s.pick(&[], PER_PEER).is_empty());
        // A peer that drops gives its ranges back: they stay out with the second peer only.
        for q in &a {
            s.back(q);
        }
        assert!(a.iter().all(|q| s.out.lock()[q].0 == 1));
    }
}
