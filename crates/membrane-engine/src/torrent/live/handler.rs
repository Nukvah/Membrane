//! One peer connection's side of a running torrent: what the wire hands up from the
//! peer goes to the download loop as events, to the peer table (what it has, for the
//! detail view and peer exchange), or to the upload queue.

use crate::pieces::BF;
use std::{
    net::SocketAddr,
    num::NonZeroU32,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};

use anyhow::Context;
use tokio_util::sync::CancellationToken;
use tracing::{debug, debug_span, trace, warn};

use crate::meta::{CHUNK_SIZE, ChunkInfo, ValidPieceIndex};
use crate::net::ConnectionKind;
use crate::storage::OutsideChange;
use crate::tasks::spawn_until;
use crate::torrent::info::PeerSource;
use crate::wire::msg::ext::pex_flags;
use crate::wire::msg::{
    ExtendedHandshake, ExtendedMessage, Handshake, Message, MetadataOut, Piece, Request,
    UtMetadata, UtPex,
};
use crate::wire::{BoxFuture, WireHandler, WirePeerInfo, WriterRequest};

use super::{
    LiveTorrent,
    download::DlEvent,
    limits::{Owed, Rate},
    peers::{PeerCountersAtomic, PeerState, PeerTx},
};

/// A live connection to one peer, as the torrent sees it.
pub(super) struct PeerHandler {
    pub(super) state: Arc<LiveTorrent>,
    pub(super) counters: Arc<PeerCountersAtomic>,
    pub(super) addr: SocketAddr,
    /// It connected to us.
    pub(super) incoming: bool,
    pub(super) tx: PeerTx,
    /// Its first message came (a bitfield, or something else, which means it has nothing).
    pub(super) first_message: AtomicBool,
    /// Stops the tasks tied to this connection (peer exchange) when it ends.
    pub(super) cancel: CancellationToken,
    pub(super) client_name: String,
    /// We dialed it to punch a hole (BEP 55), at a relay's word.
    pub(super) punch: bool,
    /// Hash requests answered.
    hash_answers: Rate,
    /// Peer exchange and hole punching messages listened to.
    pex_heard: Rate,
    punches_heard: Rate,
    /// It is being sent our peers.
    pex_started: AtomicBool,
    /// What it asked and hasn't been sent an answer to.
    owed: Arc<Owed>,
    /// Extension handshakes, and messages with all its pieces, it sent.
    handshakes: AtomicU32,
    bitfields: AtomicU32,
    /// Events passed to the download loop since it last caught up with us.
    events: AtomicU32,
    /// It is asked for the piece layers a hybrid lacks (`super::layers`): it speaks v2 and
    /// hasn't refused one.
    asks_layers: AtomicBool,
    /// Hash requests sent to it and not answered yet.
    layers_asked: parking_lot::Mutex<Vec<crate::meta::HashRequest>>,
}

/// Hash requests answered per peer and second, at most: about 1 MiB of hashes, a whole
/// layer of a big torrent in a few seconds. Past it they're refused.
const HASH_ANSWERS_PER_SEC: u32 = 64;

/// Peer exchange messages listened to in a minute: BEP 11 allows one, some clients send a
/// few early on. The rest are ignored, or one peer could fill our table with made-up peers.
const PEX_PER_MIN: u32 = 10;
/// Hole punching messages listened to in a minute: each has us or another peer send packets.
const PUNCHES_PER_MIN: u32 = 60;
/// Extension handshakes one connection may bring. More than one is allowed (BEP 10: a
/// client's settings changed), an endless row of them is not.
const MAX_HANDSHAKES: u32 = 64;
/// Bitfields, "have all" and "have none" one connection may bring: one, by BEP 3 and 6. Each
/// costs us work and memory for every piece of the torrent, for 5 bytes of theirs.
const MAX_BITFIELDS: u32 = 4;
/// After this many events the connection waits for the download loop to catch up, or a peer
/// that sends small messages faster than the loop takes them would fill memory.
const EVENTS_AHEAD: u32 = 256;

impl PeerHandler {
    pub(super) fn new(
        state: &Arc<LiveTorrent>,
        addr: SocketAddr,
        incoming: bool,
        tx: PeerTx,
        counters: Arc<PeerCountersAtomic>,
    ) -> Self {
        Self {
            state: state.clone(),
            counters,
            addr,
            incoming,
            tx,
            first_message: AtomicBool::new(false),
            cancel: state.cancellation_token.child_token(),
            client_name: state.shared.client_name_and_version().to_owned(),
            punch: false,
            hash_answers: Rate::new(HASH_ANSWERS_PER_SEC, Duration::from_secs(1)),
            pex_heard: Rate::new(PEX_PER_MIN, Duration::from_secs(60)),
            punches_heard: Rate::new(PUNCHES_PER_MIN, Duration::from_secs(60)),
            pex_started: AtomicBool::new(false),
            owed: Default::default(),
            handshakes: AtomicU32::new(0),
            bitfields: AtomicU32::new(0),
            events: AtomicU32::new(0),
            asks_layers: AtomicBool::new(false),
            layers_asked: parking_lot::Mutex::new(Vec::new()),
        }
    }

    /// Asks it for piece layers the torrent still lacks, up to a few ranges open at once.
    fn ask_layers(&self) -> anyhow::Result<()> {
        let Some(l) = &self.state.layers else {
            return Ok(());
        };
        if !self.asks_layers.load(Ordering::Relaxed) || l.is_done() {
            return Ok(());
        }
        let mut asked = self.layers_asked.lock();
        for q in l.pick(&asked) {
            asked.push(q);
            self.tx
                .send(WriterRequest::Message(Message::HashRequest(q)))
                .context("the connection is gone")?;
        }
        Ok(())
    }

    /// Takes our hash request out of the open ones: whether we sent it.
    fn layers_answered(&self, q: &crate::meta::HashRequest) -> bool {
        let mut asked = self.layers_asked.lock();
        let Some(at) = asked.iter().position(|a| a == q) else {
            return false;
        };
        asked.swap_remove(at);
        true
    }

    fn on_hashes(&self, q: &crate::meta::HashRequest, hashes: &[u8]) -> anyhow::Result<()> {
        let Some(l) = &self.state.layers else {
            return Ok(());
        };
        if !self.layers_answered(q) {
            trace!(addr = ?self.addr, ?q, "ignoring hashes we didn't ask for");
            return Ok(());
        }
        match l.add(q, hashes) {
            Ok(Some(layers)) => self.state.piece_layers_in(layers),
            Ok(None) => {}
            Err(_) => anyhow::bail!("sent hashes that don't prove out to the file's root"),
        }
        self.ask_layers()
    }

    fn on_hash_reject(&self, q: &crate::meta::HashRequest) {
        if let Some(l) = &self.state.layers
            && self.layers_answered(q)
        {
            l.back(q);
            // It may not have them (a peer that got the torrent by v1 alone): ask others.
            self.asks_layers.store(false, Ordering::Relaxed);
            trace!(addr = ?self.addr, ?q, "peer refused a hash request");
        }
    }

    /// Answers a hash request (BEP 52) from our piece layers, or refuses it.
    fn on_hash_request(&self, q: crate::meta::HashRequest) -> anyhow::Result<()> {
        let within_limit = self.hash_answers.take() && self.owed.has_room();
        let answer = within_limit
            .then(|| self.state.metadata.info.answer_hashes(&q))
            .flatten();
        let msg = match answer {
            Some(hashes) => WriterRequest::Hashes(q, hashes),
            None => {
                trace!(addr = ?self.addr, ?q, within_limit, "refusing a hash request");
                WriterRequest::Message(Message::HashReject(q))
            }
        };
        self.owed.add(msg.answer_cost())?;
        self.tx.send(msg).context("the connection is gone")?;
        Ok(())
    }

    fn total_pieces(&self) -> usize {
        self.state.lengths.total_pieces() as usize
    }

    /// Passes an event to the download loop.
    fn dl(&self, ev: DlEvent) {
        self.events.fetch_add(1, Ordering::Relaxed);
        let _ = self.state.dl_tx.send(ev);
    }

    /// Waits until the download loop has taken what we passed it, once that is a lot.
    async fn let_loop_catch_up(&self) {
        if self.events.load(Ordering::Relaxed) < EVENTS_AHEAD {
            return;
        }
        self.events.store(0, Ordering::Relaxed);
        let (reply, caught_up) = tokio::sync::oneshot::channel();
        let _ = self.state.dl_tx.send(DlEvent::Sync { reply });
        let _ = caught_up.await;
    }

    fn warn_private(&self, what: &str) {
        debug!(
            id = self.state.shared.id,
            info_hash = ?self.state.shared.info_hash,
            "{} sent {what} for a private torrent, ignoring it", self.addr
        );
    }

    /// The block a request (or reject) names, if it is one.
    fn chunk_of(&self, r: &Request) -> Option<ChunkInfo> {
        let piece = self.state.lengths.validate_piece_index(r.index)?;
        self.state
            .lengths
            .chunk_info_from_received_data(piece, r.begin, r.length)
    }

    /// The block a peer asks for. Besides whole blocks, a block cut short where only padding
    /// follows: libtorrent asks for no padding bytes (in v2 and hybrid torrents).
    fn requested_chunk(&self, r: &Request) -> Option<ChunkInfo> {
        if let Some(c) = self.chunk_of(r) {
            return Some(c);
        }
        let piece = self.state.lengths.validate_piece_index(r.index)?;
        let full = self.chunk_of(&Request::new(
            r.index,
            r.begin,
            self.state
                .lengths
                .chunk_size(piece, r.begin / crate::meta::CHUNK_SIZE)?,
        ))?;
        if r.length == 0 || r.length >= full.size {
            return None;
        }
        let start = self.state.lengths.chunk_absolute_offset(&full);
        self.state
            .metadata
            .is_padding(start + u64::from(r.length)..start + u64::from(full.size))
            .then_some(ChunkInfo {
                size: r.length,
                ..full
            })
    }

    /// The connection ended, with `error` if it failed. Decides what becomes of the peer:
    /// kept for later, dialed again after its backoff, or forgotten.
    pub(super) fn on_peer_died(
        &self,
        error: Option<crate::wire::Error>,
    ) -> crate::wire::Result<()> {
        let peers = &self.state.peers;
        let addr = self.addr;
        let Some(mut entry) = peers.states.get_mut(&addr) else {
            warn!(
                id = self.state.shared.id,
                ?addr,
                "bug: peer not in the table, forgetting it"
            );
            return Ok(());
        };
        match entry.value_mut().take_state(peers) {
            PeerState::Connecting(_) => {
                if let Some(e) = &error
                    && self.state.recording.load(Ordering::Relaxed)
                {
                    self.dl(DlEvent::DialFailed {
                        why: dial_failure(e),
                    });
                    if self.punch {
                        self.dl(DlEvent::PunchStep {
                            what: crate::record::format::PUNCH_FAILED,
                            ms: 0,
                        });
                    }
                }
            }
            // Its pieces go back to the queue, or to a helper.
            PeerState::Live(_) => self.dl(DlEvent::PeerGone {
                addr,
                why: why_left(error.as_ref()),
            }),
            // Let go while live (a seed, when we finished): the download loop still counts
            // it, and would keep telling the closed connection to go every second.
            PeerState::NotNeeded => {
                entry.value_mut().set_state(PeerState::NotNeeded, peers);
                drop(entry);
                self.forget_if_full();
                self.dl(DlEvent::PeerGone {
                    addr,
                    why: why_left(error.as_ref()),
                });
                return Ok(());
            }
            s @ (PeerState::Queued | PeerState::Dead) => {
                warn!(
                    id = self.state.shared.id,
                    ?addr,
                    "bug: peer died in state {s:?}, forgetting it"
                );
                drop(entry);
                peers.drop_peer(addr);
                return Ok(());
            }
        }
        // We let it go: kept, in case it is needed again.
        if error.is_none() {
            entry.value_mut().set_state(PeerState::NotNeeded, peers);
            drop(entry);
            self.forget_if_full();
            return Ok(());
        }
        self.counters.errors.fetch_add(1, Ordering::Relaxed);
        if self.state.is_finished() {
            entry.value_mut().set_state(PeerState::NotNeeded, peers);
            drop(entry);
            self.forget_if_full();
            return Ok(());
        }
        entry.value_mut().set_state(PeerState::Dead, peers);
        // A peer that connected to us isn't dialed back; forgetting it keeps a long-seeding
        // torrent's table from growing with every peer that ever came.
        if self.incoming {
            drop(entry);
            peers.drop_peer(addr);
            return Ok(());
        }
        let backoff = entry.value_mut().stats.backoff.next();
        drop(entry);
        match backoff {
            Some(after) => {
                trace!(?addr, ?after, "will dial the peer again");
                self.dl(DlEvent::Reconnect { addr, after });
            }
            None => {
                debug!(?addr, "peer failed too often, forgetting it");
                peers.drop_peer(addr);
            }
        }
        Ok(())
    }

    /// A peer that connected to us and left is kept while the table has room: a seeding
    /// torrent would otherwise keep every one that ever came.
    fn forget_if_full(&self) {
        if self.incoming {
            self.state.peers.drop_if_full(self.addr);
        }
    }

    /// It asks us for a block.
    fn on_request(&self, request: Request) -> anyhow::Result<()> {
        // A peer we choke may have sent this before our choke reached it (BEP 3): dropped,
        // or rejected with the fast extension.
        if !self.counters.unchoked.load(Ordering::Relaxed) {
            if self
                .state
                .peers
                .with_live(self.addr, |l| l.fast)
                .unwrap_or(false)
            {
                self.owed.add(1)?;
                let _ = self
                    .tx
                    .send(WriterRequest::Message(Message::Reject(request)));
            }
            return Ok(());
        }
        let chunk = self
            .requested_chunk(&request)
            .with_context(|| format!("peer asked for a block that doesn't exist: {request:?}"))?;
        if !self.state.published.has(chunk.piece_index.get()) {
            anyhow::bail!("peer asked for a block of a piece we don't have: {chunk:?}");
        }
        self.owed.add(1)?;
        self.state
            .upload_tx
            .send(super::upload::UploadRequest {
                addr: self.addr,
                counters: self.counters.clone(),
                tx: self.tx.clone(),
                chunk,
                owed: self.owed.clone(),
            })
            .context("the upload queue is gone")?;
        Ok(())
    }

    /// While super-seeding a new connection hears nothing of our pieces (see `superseed`).
    fn hide_pieces(&self) -> bool {
        let hide = self.state.is_super_seeding();
        if hide {
            self.counters.hidden.store(true, Ordering::Relaxed);
        }
        hide
    }

    fn on_have(&self, piece: u32) -> anyhow::Result<()> {
        let total = self.total_pieces();
        self.check_piece_index(piece)?;
        self.state.peers.with_live_mut(self.addr, "have", |live| {
            // A peer with nothing may skip its bitfield.
            if live.bitfield.is_empty() {
                live.bitfield = super::make_piece_bitfield(&self.state.lengths);
            }
            let Some(mut bit) = live.bitfield.get_mut(piece as usize) else {
                return;
            };
            // Counted once for rarest first.
            if !*bit && let Some(a) = &self.state.peers.availability {
                a.add_one(piece);
            }
            *bit = true;
            drop(bit);
            self.state.peers.update_seeder_flag(live, total);
        });
        self.dl(DlEvent::Have {
            addr: self.addr,
            piece,
        });
        Ok(())
    }

    fn check_piece_index(&self, piece: u32) -> anyhow::Result<()> {
        self.state
            .lengths
            .validate_piece_index(piece)
            .with_context(|| format!("peer named piece {piece}, which the torrent doesn't have"))?;
        Ok(())
    }

    /// It said which pieces it has, all at once.
    fn count_bitfield(&self) -> anyhow::Result<()> {
        if self.bitfields.fetch_add(1, Ordering::Relaxed) >= MAX_BITFIELDS {
            anyhow::bail!("peer says which pieces it has over and over");
        }
        Ok(())
    }

    /// It no longer has a piece (BEP 54): gone from its bitfield and the rarity counts.
    fn on_dont_have(&self, piece: u32) -> anyhow::Result<()> {
        let total = self.total_pieces();
        self.check_piece_index(piece)?;
        let had = self
            .state
            .peers
            .with_live_mut(self.addr, "dont have", |live| {
                let Some(mut bit) = live.bitfield.get_mut(piece as usize) else {
                    return false;
                };
                let had = *bit;
                *bit = false;
                drop(bit);
                if had && let Some(a) = &self.state.peers.availability {
                    a.remove_one(piece);
                }
                self.state.peers.update_seeder_flag(live, total);
                had
            })
            .unwrap_or(false);
        if had {
            self.dl(DlEvent::DontHave {
                addr: self.addr,
                piece,
            });
        }
        Ok(())
    }

    fn set_bitfield(&self, bitfield: BF) {
        self.dl(DlEvent::Bitfield {
            addr: self.addr,
            bitfield: bitfield.clone(),
        });
        self.state
            .peers
            .update_bitfield(self.addr, bitfield, self.total_pieces());
    }

    async fn on_piece(&self, piece: Piece<'_>) -> anyhow::Result<()> {
        let len = u32::try_from(piece.len()).context("block too long")?;
        let chunk = self
            .state
            .lengths
            .validate_piece_index(piece.index)
            .and_then(|p| {
                self.state
                    .lengths
                    .chunk_info_from_received_data(p, piece.begin, len)
            })
            .with_context(|| format!("peer sent a block that doesn't exist: {piece:?}"))?;
        // Every block that arrives counts and is paced (see `crate::traffic`).
        if let Some(n) = NonZeroU32::new(len) {
            self.state.shared.kept.traffic.arrived(n).await;
            if let Some(session) = &self.state.session_traffic {
                session.arrived(n).await;
            }
        }
        let bytes = u64::from(len);
        self.counters
            .fetched_bytes
            .fetch_add(bytes, Ordering::Relaxed);
        self.counters.fetched_chunks.fetch_add(1, Ordering::Relaxed);
        self.state
            .stats
            .fetched_bytes
            .fetch_add(bytes, Ordering::Relaxed);

        // The download loop says whether the block is still wanted, and from us.
        let (reply, answer) = tokio::sync::oneshot::channel();
        self.dl(DlEvent::Block {
            addr: self.addr,
            chunk,
            reply,
        });
        // From here the loop may count the block as being written by us. If the connection
        // ends before it is (this future is dropped), the loop must hear so, or nobody
        // would ever fetch that block again and the piece would never finish.
        let unwritten = Unwritten {
            tx: Some(self.state.dl_tx.clone()),
            addr: self.addr,
            chunk,
        };
        match answer.await {
            Ok(Ok(true)) => {}
            // Not wanted any more, or the torrent stopped.
            Ok(Ok(false)) | Err(_) => {
                unwritten.disarm();
                return Ok(());
            }
            Ok(Err(e)) => {
                unwritten.disarm();
                anyhow::bail!("{e}: {chunk:?}")
            }
        }
        if let Some(d) = self
            .state
            .shared
            .session
            .upgrade()
            .and_then(|s| s.slow_writes)
        {
            tokio::time::sleep(d).await;
        }
        let result = self
            .state
            .shared
            .blocking
            .run(|| self.state.file_ops().write_chunk(&piece, &chunk))
            .await;
        unwritten.disarm();
        self.dl(DlEvent::Written {
            addr: self.addr,
            chunk,
            result,
        });
        Ok(())
    }

    /// A piece of the info dictionary (BEP 9), or a reject for one we can't send.
    fn send_metadata_piece(&self, piece: u32) -> anyhow::Result<()> {
        let info = self.state.metadata.info.raw_bytes();
        if info.is_empty() {
            anyhow::bail!("peer asked for the metadata, which we don't have");
        }
        let total_size = u32::try_from(info.len()).context("metadata over 4 GiB")?;
        let start = u64::from(piece) * u64::from(CHUNK_SIZE);
        let msg = if start >= u64::from(total_size) {
            MetadataOut::Reject(piece)
        } else {
            let start = piece * CHUNK_SIZE;
            let end = (start + CHUNK_SIZE).min(total_size);
            MetadataOut::Data {
                piece,
                total_size,
                data: info.slice(start as usize..end as usize),
            }
        };
        self.owed.add(1)?;
        self.tx
            .send(WriterRequest::UtMetadata(msg))
            .context("the connection is gone")?;
        Ok(())
    }

    /// Peer exchange is off for private torrents and when the user turned it off.
    fn pex_allowed(&self) -> bool {
        !self.state.metadata.info.private()
            && !self
                .state
                .shared
                .session
                .upgrade()
                .is_some_and(|s| !s.pex_enabled)
    }

    fn on_pex(&self, msg: &UtPex<'_>) {
        let Some(session) = self.state.shared.session.upgrade() else {
            return;
        };
        for p in session.pex.received(self.addr, msg) {
            let addr = p.addr;
            // A seed has nothing for us once we have every piece either.
            let seed = p.flags & pex_flags::SEED != 0;
            if session.is_me(addr) || (seed && self.state.is_finished()) {
                continue;
            }
            if let Err(e) = self.state.add_peer_if_not_seen(addr, PeerSource::Pex) {
                warn!(
                    id = self.state.shared.id,
                    ?addr,
                    "couldn't add a peer from peer exchange: {e:#}"
                );
            }
            // If dialing it fails, this peer can be asked for a rendezvous (BEP 55).
            if p.flags & pex_flags::HOLEPUNCH != 0 {
                self.state
                    .peers
                    .with_peer_mut(addr, "introducer", |peer| peer.introducer = Some(self.addr));
            }
        }
    }

    async fn on_message(&self, message: Message<'_>) -> anyhow::Result<()> {
        self.handle(message).await?;
        self.let_loop_catch_up().await;
        Ok(())
    }

    async fn handle(&self, message: Message<'_>) -> anyhow::Result<()> {
        // The first message is the bitfield ("have all", "have none"). A peer with
        // nothing may send none (BEP 3): it has nothing yet.
        let first = !self.first_message.swap(true, Ordering::Relaxed);
        if first
            && !matches!(
                message,
                Message::Bitfield(_) | Message::HaveAll | Message::HaveNone
            )
        {
            self.dl(DlEvent::Bitfield {
                addr: self.addr,
                bitfield: super::make_piece_bitfield(&self.state.lengths),
            });
        }
        let addr = self.addr;
        match message {
            Message::Request(r) => self.on_request(r)?,
            Message::Piece(p) => self.on_piece(p).await?,
            Message::Have(piece) => {
                self.on_have(piece)?;
                // Now and then, so a range left with a slow peer goes to another.
                self.ask_layers()?;
            }
            Message::Bitfield(bits) => {
                let want = self.state.lengths.piece_bitfield_bytes();
                if bits.len() != want {
                    anyhow::bail!("bitfield of {} bytes, expected {want}", bits.len());
                }
                self.count_bitfield()?;
                self.set_bitfield(BF::from_boxed_slice(bits.into()));
            }
            // The fast extension (BEP 6).
            Message::HaveAll | Message::HaveNone => {
                self.count_bitfield()?;
                let mut bits = super::make_piece_bitfield(&self.state.lengths);
                if matches!(message, Message::HaveAll) {
                    bits[..self.total_pieces()].fill(true);
                }
                self.set_bitfield(bits);
            }
            Message::Reject(r) => {
                let chunk = self.chunk_of(&r).with_context(|| {
                    format!("peer rejected a request we can't have made: {r:?}")
                })?;
                self.dl(DlEvent::Reject { addr, chunk });
            }
            Message::Choke => self.dl(DlEvent::Choked { addr }),
            Message::Unchoke => self.dl(DlEvent::Unchoked { addr }),
            Message::Interested => self.dl(DlEvent::Interest {
                addr,
                interested: true,
            }),
            Message::NotInterested => self.dl(DlEvent::Interest {
                addr,
                interested: false,
            }),
            // We pick pieces ourselves, and send a block once read: nothing to do.
            Message::Suggest(_)
            | Message::AllowedFast(_)
            | Message::Cancel(_)
            | Message::KeepAlive => {}
            Message::Extended(ExtendedMessage::UtMetadata(UtMetadata::Request(piece))) => {
                if self.state.metadata.info.private() {
                    self.warn_private("a metadata request");
                } else {
                    self.send_metadata_piece(piece)?;
                }
            }
            Message::Extended(ExtendedMessage::UtPex(pex)) => {
                if self.state.metadata.info.private() {
                    self.warn_private("peer exchange");
                } else if self.pex_allowed() && self.pex_heard.take() {
                    self.on_pex(&pex);
                }
            }
            Message::Extended(ExtendedMessage::DontHave(piece)) => self.on_dont_have(piece)?,
            Message::HashRequest(q) => self.on_hash_request(q)?,
            Message::Hashes(h) => self.on_hashes(&h.req, &h.to_vec())?,
            Message::HashReject(q) => self.on_hash_reject(&q),
            // Only from a peer that named it in its extension handshake: one that didn't
            // couldn't be answered.
            Message::Extended(ExtendedMessage::UtHolepunch(h)) => {
                let speaks = self
                    .state
                    .peers
                    .with_live(addr, |l| l.holepunch)
                    .unwrap_or(false);
                if speaks && self.punches_heard.take() {
                    self.state.on_holepunch(addr, h);
                } else {
                    trace!(
                        ?addr,
                        "ignoring {h:?}: hole punching is off with it, or it asks too often"
                    );
                }
            }
            other => trace!(?addr, "ignoring {other:?}"),
        }
        Ok(())
    }
}

impl Drop for PeerHandler {
    /// The hash requests it still had open go to other peers.
    fn drop(&mut self) {
        if let Some(l) = &self.state.layers {
            for q in self.layers_asked.get_mut().drain(..) {
                l.back(&q);
            }
        }
    }
}

impl WireHandler for PeerHandler {
    fn on_connected(&self, connection_time: Duration) {
        self.counters
            .outgoing_connections
            .fetch_add(1, Ordering::Relaxed);
        let ms = u64::try_from(connection_time.as_millis()).unwrap_or(u64::MAX);
        if self.punch && self.state.recording.load(Ordering::Relaxed) {
            self.dl(DlEvent::PunchStep {
                what: crate::record::format::PUNCH_CONNECTED,
                ms: u32::try_from(ms).unwrap_or(u32::MAX),
            });
        }
        self.counters
            .total_time_connecting_ms
            .fetch_add(ms, Ordering::Relaxed);
    }

    fn should_send_bitfield(&self) -> bool {
        self.state.get_approx_have_bytes() > 0 && !self.hide_pieces()
    }

    fn have_all(&self) -> bool {
        self.state.totals().have_bytes == self.state.lengths.total_length() && !self.hide_pieces()
    }

    fn serialize_bitfield_message_to_buf(&self, buf: &mut [u8]) -> anyhow::Result<usize> {
        let have = self.state.published.have_bitfield();
        Ok(Message::Bitfield(&have).serialize(buf, &Default::default)?)
    }

    fn on_handshake(&self, handshake: Handshake, kind: ConnectionKind) -> anyhow::Result<()> {
        // Our wire always offers the fast extension: it is on when the peer offers it too.
        let fast = handshake.supports_fast();
        let flags = {
            use crate::record::format as f;
            let mut flags = 0;
            for (on, bit) in [
                (matches!(kind, ConnectionKind::Utp), f::PEER_UTP),
                (self.incoming, f::PEER_INCOMING),
                (fast, f::PEER_FAST),
                (handshake.supports_extended(), f::PEER_EXTENDED),
                (handshake.reserved & 1 != 0, f::PEER_DHT),
                (self.punch, f::PEER_PUNCHED),
            ] {
                if on {
                    flags |= bit;
                }
            }
            flags
        };
        self.state.peers.with_peer_mut(self.addr, "live", |p| {
            p.connecting_to_live(&self.state.peers, kind);
            if let Some(l) = p.get_live_mut() {
                l.fast = fast;
            }
        });
        self.dl(DlEvent::PeerUp {
            addr: self.addr,
            tx: self.tx.clone(),
            counters: self.counters.clone(),
            fast,
            flags,
        });
        if handshake.supports_v2() && self.state.layers.is_some() {
            self.asks_layers.store(true, Ordering::Relaxed);
            self.ask_layers()?;
        }
        Ok(())
    }

    fn on_extended_handshake(&self, hs: &ExtendedHandshake<'_>) -> anyhow::Result<()> {
        if self.handshakes.fetch_add(1, Ordering::Relaxed) >= MAX_HANDSHAKES {
            anyhow::bail!("peer sends extension handshakes over and over");
        }
        if let Some(max) = hs.reqq.and_then(|n| usize::try_from(n).ok())
            && max > 0
        {
            self.dl(DlEvent::MaxWindow {
                addr: self.addr,
                max,
            });
        }
        // It only uploads (BEP 21): a seed of what it picked.
        if hs.upload_only.is_some_and(|n| n != 0) {
            self.state
                .peers
                .with_live_mut(self.addr, "upload only", |l| l.upload_only = true);
            self.dl(DlEvent::UploadOnly { addr: self.addr });
        }
        // Send it peer lists, if it takes them.
        if hs.m.ut_pex.is_some()
            && self.pex_allowed()
            && let Some(session) = self.state.shared.session.upgrade()
            // Once, however many handshakes it sends.
            && !self.pex_started.swap(true, Ordering::Relaxed)
        {
            spawn_until(
                debug_span!(parent: self.state.shared.span.clone(), "pex_to_peer", peer = ?self.addr),
                format!("[{}][addr={}]pex_to_peer", self.state.shared.id, self.addr),
                self.cancel.clone(),
                session
                    .pex
                    .send_to(self.addr, self.state.clone(), self.tx.clone()),
            );
        }
        // Where it sees us, if it is on the internet: so peer exchange doesn't have us dial
        // ourselves.
        if let Some(ip) = hs.yourip
            && crate::torrent::info::is_public_ip(self.addr.ip())
            && let Some(session) = self.state.shared.session.upgrade()
        {
            session.seen_as(ip);
        }
        // It can be a relay for us and we for it (BEP 55).
        if hs.m.ut_holepunch.is_some() && self.state.holepunch_allowed() {
            self.state
                .peers
                .with_live_mut(self.addr, "holepunch", |l| l.holepunch = true);
        }
        // Where a peer that connected to us listens, for peer exchange.
        if self.incoming
            && let Some(port) = hs.port()
        {
            let listen = SocketAddr::new(hs.ip_addr().unwrap_or(self.addr.ip()), port);
            self.state
                .peers
                .with_peer_mut(self.addr, "listen address", |p| {
                    p.outgoing_address = Some(listen)
                });
        }
        Ok(())
    }

    fn on_received_message<'a>(&'a self, msg: Message<'a>) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(self.on_message(msg))
    }

    fn should_transmit_have(&self, id: ValidPieceIndex) -> bool {
        // No bitfield yet means it has nothing, so it does get our haves.
        !self
            .state
            .peers
            .with_live(self.addr, |l| {
                l.bitfield.get(id.get_usize()).is_some_and(|b| *b)
            })
            .unwrap_or(false)
    }

    fn on_answered(&self, cost: usize) {
        self.owed.paid(cost);
    }

    fn on_block_sent(&self, chunk: &ChunkInfo) {
        if self.state.is_super_seeding() {
            self.dl(DlEvent::Sent {
                addr: self.addr,
                chunk: *chunk,
            });
        }
    }

    fn on_uploaded_bytes(&self, bytes: u32) {
        let n = u64::from(bytes);
        self.counters.uploaded_bytes.fetch_add(n, Ordering::Relaxed);
        self.state
            .stats
            .uploaded_bytes
            .fetch_add(n, Ordering::Relaxed);
        self.state.shared.kept.traffic.sent(bytes);
        if let Some(session) = &self.state.session_traffic {
            session.sent(bytes);
        }
    }

    fn read_chunk<'a>(
        &'a self,
        chunk: &'a ChunkInfo,
        buf: &'a mut [u8],
    ) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let r = self
                .state
                .shared
                .blocking
                .run(|| self.state.file_ops().read_chunk(chunk, buf))
                .await;
            // A file another program deleted or changed stops the torrent, as a failed
            // write does, instead of failing peer by peer.
            if let Err(e) = &r
                && e.downcast_ref::<OutsideChange>().is_some()
            {
                let _ = self.state.on_fatal_error(anyhow::anyhow!("{e:#}"));
            }
            r
        })
    }

    fn update_my_extended_handshake(&self, hs: &mut ExtendedHandshake<'_>) -> anyhow::Result<()> {
        let info = self.state.metadata.info.raw_bytes();
        if !info.is_empty() {
            hs.metadata_size = u32::try_from(info.len()).ok();
        }
        if !self.state.holepunch_allowed() {
            hs.m.ut_holepunch = None;
        }
        // We only upload now (BEP 21): every piece we want is here. A peer that also only
        // uploads can then let us go at once, and others need not wait on us for pieces.
        // Not while super-seeding, which hides that we have every piece.
        if self.state.is_finished() && !self.state.is_super_seeding() {
            hs.upload_only = Some(1);
        }
        // Where we listen, for the peer's exchange. Not on a uTP connection we opened: it
        // comes from our listening port already, and the port a router gave it is the one
        // others must use to reach (or punch through to) us there.
        let outgoing_utp = !self.incoming
            && self
                .state
                .peers
                .with_live(self.addr, |l| l.connection_kind == ConnectionKind::Utp)
                .unwrap_or(false);
        if !outgoing_utp && let Some(session) = self.state.shared.session.upgrade() {
            hs.p = session.announce_port().map(u32::from);
        }
        Ok(())
    }

    fn awaiting_data(&self) -> bool {
        self.counters.asked.load(Ordering::Relaxed) > 0
    }

    fn peer_info(&self, info: WirePeerInfo) {
        if let Some(name) = &info.client {
            self.dl(DlEvent::Client {
                addr: self.addr,
                name: name.clone(),
            });
        }
        self.state
            .peers
            .with_live_mut(self.addr, "peer info", |live| {
                if info.client.is_some() {
                    live.client_name = info.client;
                }
                live.crypto = info.crypto;
            });
    }

    fn client_name_and_version(&self) -> &str {
        &self.client_name
    }
}

/// Tells the download loop that a block it may have handed to this connection to write
/// never got written: dropped with the connection's reader, between the loop's answer and
/// the write. Forgotten once the block is written or turned down.
struct Unwritten {
    tx: Option<super::download::DlTx>,
    addr: SocketAddr,
    chunk: ChunkInfo,
}

impl Unwritten {
    /// Written, or turned down: nothing to report.
    fn disarm(mut self) {
        self.tx = None;
    }
}

impl Drop for Unwritten {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(DlEvent::NotWritten {
                addr: self.addr,
                chunk: self.chunk,
            });
        }
    }
}

/// Who ended a live connection, for swarm recordings.
fn why_left(error: Option<&crate::wire::Error>) -> u8 {
    use crate::record::{LEFT_ERROR, LEFT_THEM, LEFT_TIMEOUT, LEFT_US};
    use crate::wire::Error as E;
    match error {
        None | Some(E::Disconnect | E::DisconnectWithSource(_)) => LEFT_US,
        Some(E::Timeout(_)) => LEFT_TIMEOUT,
        Some(E::PeerDisconnected | E::PeerDisconnectedReadingHandshake) => LEFT_THEM,
        Some(E::Read(e) | E::Write(e)) if io_closed(e) => LEFT_THEM,
        Some(_) => LEFT_ERROR,
    }
}

/// Why a dial failed, for swarm recordings.
pub(super) fn dial_failure(error: &crate::wire::Error) -> u8 {
    use crate::record::{DIAL_HANDSHAKE, DIAL_OTHER, DIAL_REFUSED, DIAL_TIMEOUT};
    use crate::wire::Error as E;
    match error {
        E::Timeout(_) => DIAL_TIMEOUT,
        E::TcpConnect(_) | E::UtpConnect(_) | E::Connect { .. } => {
            if format!("{error:#}").contains("timed out") {
                DIAL_TIMEOUT
            } else {
                DIAL_REFUSED
            }
        }
        E::WriteHandshake(_)
        | E::ReadHandshake(_)
        | E::DeserializeHandshake(_)
        | E::PeerDisconnectedReadingHandshake
        | E::WrongInfoHash => DIAL_HANDSHAKE,
        _ => DIAL_OTHER,
    }
}

fn io_closed(e: &std::io::Error) -> bool {
    use std::io::ErrorKind as K;
    matches!(
        e.kind(),
        K::ConnectionReset | K::ConnectionAborted | K::BrokenPipe | K::UnexpectedEof
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk() -> ChunkInfo {
        let lengths = crate::meta::Lengths::new(1 << 20, 1 << 18).unwrap();
        lengths
            .iter_chunk_infos(lengths.validate_piece_index(0).unwrap())
            .next()
            .unwrap()
    }

    #[test]
    fn a_block_dropped_before_its_write_is_reported() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let addr: SocketAddr = "10.0.0.1:6881".parse().unwrap();
        let chunk = chunk();
        // The connection ends between the loop's answer and the write.
        drop(Unwritten {
            tx: Some(tx.clone()),
            addr,
            chunk,
        });
        match rx.try_recv() {
            Ok(DlEvent::NotWritten { addr: a, chunk: c }) => assert_eq!((a, c), (addr, chunk)),
            _ => panic!("expected NotWritten"),
        }
        // Written (or turned down): nothing to report, and the sender is let go.
        Unwritten {
            tx: Some(tx),
            addr,
            chunk,
        }
        .disarm();
        assert!(matches!(
            rx.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)
        ));
    }
}
