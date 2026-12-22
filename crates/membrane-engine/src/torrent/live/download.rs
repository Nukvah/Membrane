//! The download loop: one task per torrent decides what to ask of which peer.
//!
//! Peer connections only read and write their socket. What a peer tells us about its
//! pieces and its choking, and every block it sends, comes here as a [`DlEvent`], in the
//! order the peer sent it; this task alone changes the piece state (which blocks are
//! written, which pieces are in flight and with whom) and sends the requests and cancels.
//! Nothing a peer does waits on a lock another peer holds.
//!
//! A block's data stays with its connection: the connection asks here whether to write
//! it ([`DlEvent::Block`]), writes it, and says when it is on disk ([`DlEvent::Written`]).
//! A finished piece is checked off this task, and the result comes back
//! ([`DlEvent::Checked`]).
//!
//! It also decides who we upload to (the choke rounds) and when to dial peers.
//!
//! It owns the piece map (`crate::pieces`) and the picker. The map sits in
//! `LiveTorrent` so that pausing can take it back; nothing else changes it, and the
//! rest of the engine (uploads, the detail view, stats) reads its published copy.

use crate::pieces::BF;
use std::net::SocketAddr;
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet, VecDeque},
    num::NonZeroU32,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

use tokio::sync::{mpsc::UnboundedReceiver, oneshot};
use tracing::{debug, error, info_span, trace, warn};

use crate::exchange::pex::connectable;
use crate::meta::{CHUNK_SIZE, ChunkInfo, ValidPieceIndex};
use crate::picker::{Pick, PickRequest, PiecePicker};
use crate::pieces::Written;
use crate::record::format::Flag;
use crate::wire::Error;
use crate::wire::WriterRequest;
use crate::wire::msg::{Message, Request};

use super::{
    LiveTorrent,
    peers::{PeerCountersAtomic, PeerState, PeerTx},
};

/// What a peer connection tells the download loop.
pub(crate) enum DlEvent {
    /// The handshake is done.
    PeerUp {
        addr: SocketAddr,
        tx: PeerTx,
        counters: Arc<PeerCountersAtomic>,
        /// Both sides offered the fast extension.
        fast: bool,
        /// What it is, for swarm recordings: `crate::record::format::PEER_*`.
        flags: u8,
    },
    /// The connection ended; `why` is a `crate::record::LEFT_*`.
    PeerGone {
        addr: SocketAddr,
        why: u8,
    },
    /// Dialing a peer failed before the handshake (`crate::record::DIAL_*`). Sent only
    /// while the swarm is recorded.
    DialFailed {
        why: u8,
    },
    /// A hole punching step (`crate::record::format::PUNCH_*`; `ms` for a dial that
    /// connected). Sent only while the swarm is recorded.
    PunchStep {
        what: u8,
        ms: u32,
    },
    /// Its pieces: a bitfield, "have all"/"have none", or an empty one when its first
    /// message was something else (BEP 3 lets a peer with nothing send no bitfield).
    Bitfield {
        addr: SocketAddr,
        bitfield: BF,
    },
    Have {
        addr: SocketAddr,
        piece: u32,
    },
    /// It no longer has a piece it had (BEP 54).
    DontHave {
        addr: SocketAddr,
        piece: u32,
    },
    Choked {
        addr: SocketAddr,
    },
    Unchoked {
        addr: SocketAddr,
    },
    /// It wants pieces from us, or no more.
    Interest {
        addr: SocketAddr,
        interested: bool,
    },
    /// It won't send a block we asked for (fast extension).
    Reject {
        addr: SocketAddr,
        chunk: ChunkInfo,
    },
    /// We sent it a block (only while super-seeding).
    Sent {
        addr: SocketAddr,
        chunk: ChunkInfo,
    },
    /// A block `Block` may have handed to its connection to write was not written: the
    /// connection ended first.
    NotWritten {
        addr: SocketAddr,
        chunk: ChunkInfo,
    },
    /// It said which client it is (peer id or extension handshake).
    Client {
        addr: SocketAddr,
        name: String,
    },
    /// Its extension handshake said it only uploads (BEP 21).
    UploadOnly {
        addr: SocketAddr,
    },
    /// Its extension handshake said how many requests it takes.
    MaxWindow {
        addr: SocketAddr,
        max: usize,
    },
    /// A block came: write it? `Err` drops the peer (it sent what we never asked for).
    Block {
        addr: SocketAddr,
        chunk: ChunkInfo,
        reply: oneshot::Sender<Result<bool, &'static str>>,
    },
    /// The block it was told to write is written (or the write failed).
    Written {
        addr: SocketAddr,
        chunk: ChunkInfo,
        result: anyhow::Result<()>,
    },
    /// A piece's check is done. `elapsed`: from picking it to its last block. `blocks`:
    /// each block's SHA-1, when it failed or an earlier copy of it failed.
    Checked {
        piece: ValidPieceIndex,
        result: anyhow::Result<bool>,
        elapsed: Duration,
        blocks: Option<Vec<[u8; 20]>>,
    },
    /// Which pieces we want changed (files picked): look for work again.
    Refresh,
    /// A connection that sent many events waits for this one to come up.
    Sync {
        reply: oneshot::Sender<()>,
    },
    /// Files in download order, and how many of them go first.
    FileOrder(super::FileOrder),
    /// A peer to dial: new (where we heard of it), or not needed before (`None`).
    Connect {
        addr: SocketAddr,
        source: Option<crate::torrent::info::PeerSource>,
    },
    /// A peer whose connection failed: dial it again after its backoff.
    Reconnect {
        addr: SocketAddr,
        after: Duration,
    },
    /// A relay told us to connect to this peer now, which dials us at the same moment: dial
    /// it over uTP at once to punch a hole (BEP 55).
    Punch {
        addr: SocketAddr,
    },
}

/// How long a peer with nothing to fetch waits before looking for a slow piece to take over.
const RETRY_TAKE_OVER: Duration = Duration::from_millis(250);
/// A helper that found nothing to take over looks again this soon.
const HELP_RETRY: Duration = Duration::from_millis(50);
/// How often idle peers are looked at, and the paced requests sent.
const TICK: Duration = Duration::from_millis(25);
/// Events taken in a row before the timers get their turn.
const EVENTS_AT_ONCE: usize = 1024;
/// How often a full choke round runs (see `crate::choke`).
const CHOKE_ROUND: Duration = Duration::from_secs(10);
/// How often finished torrents look for peers to drop.
const HOUSEKEEPING: Duration = Duration::from_secs(1);
/// A block's write should take well under this, even on a busy disk (`self_check`).
const WRITE_TOO_LONG: Duration = Duration::from_secs(10);
/// A peer that has a piece we want and unchoked us gets a request well within this
/// (`self_check`).
const IDLE_TOO_LONG: Duration = Duration::from_secs(30);
/// How often the pieces in flight are published for the detail view, when they changed.
const PUBLISH_INFLIGHT: Duration = Duration::from_millis(250);

/// How many seconds of a peer's speed we keep asked for: enough to cover the round trip
/// and keep the line full, little enough that a slow peer doesn't sit on pieces that faster
/// peers could have fetched (libtorrent keeps 3 s).
const REQUEST_QUEUE_SECS: f64 = 2.0;
/// A peer with requests out and no block for twice its usual gap, and at least this long,
/// has stalled: its blocks go to any helper.
const STALL_MIN: Duration = Duration::from_millis(500);
/// Requests a peer gets before we know its speed, and at least after.
const START_REQUEST_WINDOW: usize = 16;
const MIN_REQUEST_WINDOW: usize = 4;

/// A helper's guess at its round trip, on top of its queue, when judging a hand-over.
const HAND_OVER_RTT: f64 = 0.05;
/// Cancels awaiting their answer kept per peer at most (see `DlPeer::cancelled`).
const CANCELLED_MAX: usize = 4096;
/// A block moves to a helper only if it would come at least this many times sooner from it:
/// between peers of about the same speed it would move back and forth.
const HAND_OVER_MARGIN: f64 = 2.0;
/// A helper whose speed isn't known yet counts as getting a block this long from now.
const HAND_OVER_UNKNOWN: f64 = 0.5;

/// How fast a peer sends, and so how many requests it gets.
struct Flow {
    /// The most requests we keep asked for: ours, or the peer's (reqq) if lower.
    max_window: usize,
    window: usize,
    /// Bytes a second this peer sends us, measured while it had requests.
    rate: f64,
    measure_start: Instant,
    measure_bytes: u64,
    last_block: Instant,
}

impl Flow {
    fn new(max_window: usize) -> Self {
        let now = Instant::now();
        Self {
            max_window,
            window: START_REQUEST_WINDOW.min(max_window),
            rate: 0.0,
            measure_start: now,
            measure_bytes: 0,
            last_block: now,
        }
    }

    /// A block came: updates the speed and the window.
    fn on_block(&mut self, len: u32) {
        let now = Instant::now();
        // A pause with nothing asked for isn't the peer being slow.
        if now.duration_since(self.last_block) > Duration::from_secs(2) {
            self.measure_start = now;
            self.measure_bytes = 0;
        }
        self.last_block = now;
        self.measure_bytes += u64::from(len);
        let secs = now.duration_since(self.measure_start).as_secs_f64();
        if secs < 0.5 {
            return;
        }
        let rate = self.measure_bytes as f64 / secs;
        self.rate = if self.rate == 0.0 {
            rate
        } else {
            0.6 * self.rate + 0.4 * rate
        };
        self.measure_start = now;
        self.measure_bytes = 0;
        // A float-to-int `as` saturates, and the clamp bounds it anyway.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let wanted = (self.rate * REQUEST_QUEUE_SECS / f64::from(CHUNK_SIZE)).ceil() as usize;
        self.window = wanted.clamp(MIN_REQUEST_WINDOW, self.max_window.max(MIN_REQUEST_WINDOW));
    }

    /// Its speed now: one that has sent nothing for a while, or little since its last
    /// measure, is slower than that measure says. The average lags by seconds, and a holder
    /// that slows down near the end would keep the last blocks while faster peers sit idle.
    fn rate_now(&self, now: Instant) -> f64 {
        let mut rate = self.rate;
        let since = now.duration_since(self.last_block).as_secs_f64();
        if since > 0.25 {
            rate = rate.min(f64::from(CHUNK_SIZE) / since);
        }
        let measuring = now.duration_since(self.measure_start).as_secs_f64();
        if measuring > 0.25 {
            rate = rate.min(self.measure_bytes.max(u64::from(CHUNK_SIZE)) as f64 / measuring);
        }
        rate
    }

    /// No block for twice its usual gap (and `STALL_MIN`). Only meaningful while it has
    /// requests out.
    fn stalled(&self, now: Instant) -> bool {
        let usual = if self.rate > 0.0 {
            Duration::from_secs_f64(2.0 * f64::from(CHUNK_SIZE) / self.rate).max(STALL_MIN)
        } else {
            STALL_MIN
        };
        now.duration_since(self.last_block) > usual
    }
}

/// The piece a peer is working through.
struct Cursor {
    piece: ValidPieceIndex,
    /// Helping its holder: from the far end, taking only blocks it gets sooner.
    helping: bool,
    chunks: Vec<ChunkInfo>,
    next: usize,
    /// Requests made for it.
    asked: usize,
}

/// What the loop knows of one connected peer.
struct DlPeer {
    tx: PeerTx,
    counters: Arc<PeerCountersAtomic>,
    bitfield: BF,
    /// Its bitfield (or first other message) came: we know what it has.
    known: bool,
    /// It chokes us.
    choked: bool,
    fast: bool,
    /// We told it we are interested.
    interested: bool,
    /// It told us it is interested.
    peer_interested: bool,
    /// It said it only uploads (BEP 21): once we are finished, there is nothing to trade.
    upload_only: bool,
    /// We let it download from us (published in `counters.unchoked` for the upload side).
    unchoked: bool,
    /// Blocks asked of it, not yet come.
    requests: HashSet<ChunkInfo>,
    /// Blocks that may still come after we cancelled them; such a block is no error.
    late: u32,
    /// With the fast extension, the cancels whose answer (the block or a reject) has not
    /// come yet. A peer answers in order, so the first reject of such a block answers the
    /// cancel, not a request for it we made again since: taking it for the new request's
    /// refusal cancelled the piece and asked again, over and over (a reject storm that ran
    /// for seconds at the end of a download and piled up hundreds of MiB of messages).
    cancelled: HashSet<ChunkInfo>,
    flow: Flow,
    cursor: Option<Cursor>,
    /// Nothing to fetch: look again then.
    retry_at: Option<Instant>,
    /// Since when it has had a piece we want, unchoked us, and had no request from us
    /// (`self_check`); `None` while it hasn't.
    idle_since: Option<Instant>,
    /// A block asked while nothing else was asked of the peer, and when: the time until it
    /// comes is how fast the peer answers (published in `counters.response_ms`).
    probe: Option<(ChunkInfo, Instant)>,
}

/// A block being written.
struct Writing {
    /// The peer whose connection writes it.
    addr: SocketAddr,
    since: Instant,
    /// `self_check` said it took too long.
    reported: bool,
}

impl DlPeer {
    fn send(&self, msg: Message<'static>) {
        let _ = self.tx.send(WriterRequest::Message(msg));
    }

    fn set_requests_count(&self) {
        self.counters.asked.store(
            u32::try_from(self.requests.len()).unwrap_or(u32::MAX),
            Ordering::Relaxed,
        );
    }

    fn has(&self, piece: u32) -> bool {
        self.bitfield.get(piece as usize).is_some_and(|b| *b)
    }

    /// Cancels one request; whether it was out.
    fn cancel(&mut self, chunk: &ChunkInfo) -> bool {
        if !self.requests.remove(chunk) {
            return false;
        }
        self.send(Message::Cancel(Request::new(
            chunk.piece_index.get(),
            chunk.offset,
            chunk.size,
        )));
        self.late = self.late.saturating_add(1);
        if self.fast {
            // A peer that never answers its cancels doesn't keep growing this.
            if self.cancelled.len() >= CANCELLED_MAX {
                self.cancelled.clear();
            }
            self.cancelled.insert(*chunk);
        }
        self.set_requests_count();
        true
    }

    /// Cancels every request for `piece`.
    fn cancel_piece(&mut self, piece: ValidPieceIndex) {
        let gone: Vec<ChunkInfo> = self
            .requests
            .iter()
            .filter(|c| c.piece_index == piece)
            .copied()
            .collect();
        for c in &gone {
            self.cancel(c);
        }
        if self.cursor.as_ref().is_some_and(|c| c.piece == piece) {
            self.cursor = None;
        }
    }

    /// Our requests for `piece`, lowest offset first.
    fn requests_for_piece(&self, piece: ValidPieceIndex) -> Vec<u32> {
        let mut v: Vec<u32> = self
            .requests
            .iter()
            .filter(|r| r.piece_index == piece)
            .map(|r| r.offset)
            .collect();
        v.sort_unstable();
        v
    }
}

/// Whether a helper asks for a block.
enum HandOver {
    /// Ask for the block.
    Take,
    /// Already coming from elsewhere, sooner.
    Skip,
    /// The holder gets this block, and the ones before it, sooner.
    Stop,
}

pub(crate) struct DownloadLoop {
    state: Arc<LiveTorrent>,
    rx: UnboundedReceiver<DlEvent>,
    peers: HashMap<SocketAddr, DlPeer>,
    /// Blocks being written, and the peer whose connection writes each.
    writing: HashMap<ChunkInfo, Writing>,
    /// Who wrote blocks of each piece not yet checked.
    /// Who wrote each block of each piece not yet checked.
    writers: HashMap<ValidPieceIndex, Vec<Option<SocketAddr>>>,
    /// Pieces with blocks from several peers that failed their check: each block's writer
    /// and SHA-1 then. Once the piece passes, the blocks that differ tell who sent bad data.
    suspects: HashMap<ValidPieceIndex, Vec<WrittenBlock>>,
    /// Requests booked under a speed cap, sent when their time comes.
    paced: VecDeque<(tokio::time::Instant, SocketAddr, ChunkInfo)>,
    finished: bool,
    choker: Box<dyn crate::choke::Choker>,
    /// Peers to dial, in order, as connection slots free up.
    dial: VecDeque<SocketAddr>,
    /// Failed peers waiting out their backoff, soonest first. Kept here rather than one
    /// sleeping task per peer: real swarms have thousands of unreachable peers.
    reconnects: BinaryHeap<Reverse<(Instant, SocketAddr)>>,
    /// Which piece each peer fetches next, and who fetches what now.
    picker: Box<dyn PiecePicker>,
    /// The files that go first, and how many of them are on Max.
    order: super::FileOrder,
    /// The place of each piece in the order of the other files (`picker::piece_ranks`), worked
    /// out with the first piece asked for: a torrent that only seeds never needs it.
    ranks: Option<Option<Box<[u32]>>>,
    /// Pieces in flight changed since they were last published.
    inflight_changed: bool,
    inflight_published: Instant,
    /// The swarm recording, if one runs (`crate::record`).
    rec: Option<crate::record::Recorder>,
    /// Super-seeding, while it lasts (`super::superseed`).
    superseed: Option<super::superseed::SuperSeed>,
}

impl DownloadLoop {
    pub(crate) fn new(
        state: Arc<LiveTorrent>,
        rx: UnboundedReceiver<DlEvent>,
        picker: Box<dyn PiecePicker>,
        order: super::FileOrder,
    ) -> Self {
        Self {
            state: state.clone(),
            rx,
            peers: HashMap::new(),
            writing: HashMap::new(),
            writers: HashMap::new(),
            suspects: HashMap::new(),
            paced: VecDeque::new(),
            finished: false,
            choker: state.shared.kept.choker.create(),
            dial: VecDeque::new(),
            reconnects: BinaryHeap::new(),
            picker,
            order,
            ranks: None,
            inflight_changed: false,
            inflight_published: Instant::now(),
            rec: None,
            superseed: state
                .is_super_seeding()
                .then(|| super::superseed::SuperSeed::new(state.lengths.total_pieces() as usize)),
        }
    }

    pub(crate) async fn run(mut self) -> crate::wire::Result<()> {
        self.finished = self.state.is_finished();
        self.start_recording();
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut housekeeping = tokio::time::interval(HOUSEKEEPING);
        housekeeping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut choke = tokio::time::interval(CHOKE_ROUND);
        choke.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            // With no peer and nothing to dial, the timers have nothing to do: the loop then
            // sleeps until an event (a peer connecting in, an address to dial). A library
            // of idle seeds would otherwise wake 40 times a second per torrent.
            let idle = self.is_idle();
            tokio::select! {
                ev = self.rx.recv() => {
                    let Some(ev) = ev else { return Ok(()) };
                    self.on_event(ev)?;
                    // Take what else is waiting before looking at timers, but not without
                    // end: a peer that never stops talking would hold the timers up.
                    for _ in 0..EVENTS_AT_ONCE {
                        let Ok(ev) = self.rx.try_recv() else { break };
                        self.on_event(ev)?;
                    }
                }
                _ = tick.tick(), if !idle => self.on_tick()?,
                _ = housekeeping.tick(), if !idle => {
                    self.record_second();
                    self.on_housekeeping();
                }
                _ = choke.tick(), if !idle => self.choke_round(true),
            }
        }
    }

    /// Nothing for the timers to do: no peer, nobody to dial now or later, no block being
    /// written or request waiting to go out, nothing to publish, no recording.
    fn is_idle(&self) -> bool {
        self.peers.is_empty()
            && self.dial.is_empty()
            && self.reconnects.is_empty()
            && self.paced.is_empty()
            && self.writing.is_empty()
            && !self.inflight_changed
            && self.rec.is_none()
    }

    fn on_event(&mut self, ev: DlEvent) -> crate::wire::Result<()> {
        match ev {
            DlEvent::PeerUp {
                addr,
                tx,
                counters,
                fast,
                flags,
            } => {
                if let Some(rec) = &mut self.rec {
                    let source = self
                        .state
                        .peers
                        .with_peer(addr, |p| p.source)
                        .unwrap_or_default();
                    rec.peer_up(addr, source, flags);
                    // Its peer id may have named its client before it was up.
                    let client = self
                        .state
                        .peers
                        .with_peer(addr, |p| p.get_live().and_then(|l| l.client_name.clone()));
                    if let Some(name) = client.flatten() {
                        rec.client(addr, &name);
                    }
                }
                let max = self.state.max_request_window();
                counters.asked.store(0, Ordering::Relaxed);
                counters.unchoked.store(false, Ordering::Relaxed);
                self.peers.insert(
                    addr,
                    DlPeer {
                        tx,
                        counters,
                        bitfield: BF::default(),
                        known: false,
                        choked: true,
                        fast,
                        interested: false,
                        peer_interested: false,
                        upload_only: false,
                        unchoked: false,
                        requests: HashSet::new(),
                        late: 0,
                        cancelled: HashSet::new(),
                        flow: Flow::new(max),
                        cursor: None,
                        retry_at: None,
                        idle_since: None,
                        probe: None,
                    },
                );
                // Super-seeding: a peer with nothing may never send a bitfield, and hears
                // none from us, so offer it pieces now rather than wait on each other.
                if let Some(ss) = &mut self.superseed {
                    let step =
                        ss.on_bitfield(addr, std::iter::empty(), &[], Instant::now(), |_| false);
                    self.super_step(step);
                }
            }
            DlEvent::PeerGone { addr, why } => {
                if let Some(rec) = &mut self.rec {
                    rec.peer_gone(addr, why);
                }
                if let Some(p) = self.peers.remove(&addr) {
                    if let Some(ss) = &mut self.superseed {
                        ss.on_gone(addr, p.bitfield.iter_ones().map(|i| i as u32));
                    }
                    p.counters.asked.store(0, Ordering::Relaxed);
                    let released = self.picker.release_peer(addr);
                    if !released.is_empty() {
                        self.inflight_changed = true;
                        let mut map = self.state.pieces()?;
                        for piece in &released {
                            if let Some(piece) = self.state.lengths.validate_piece_index(*piece) {
                                map.requeue(piece);
                            }
                        }
                    }
                    if !released.is_empty() || !p.requests.is_empty() {
                        self.wake_idle();
                    }
                }
            }
            DlEvent::DialFailed { why } => {
                if let Some(rec) = &mut self.rec {
                    rec.dial_failed(why);
                }
            }
            DlEvent::PunchStep { what, ms } => {
                if let Some(rec) = &mut self.rec {
                    rec.punch(what, ms);
                }
            }
            DlEvent::Bitfield { addr, bitfield } => {
                if let Some(rec) = &mut self.rec {
                    rec.pieces(addr, bitfield.iter().by_vals());
                }
                if let Some(p) = self.peers.get_mut(&addr) {
                    let old: Vec<u32> = p.bitfield.iter_ones().map(|i| i as u32).collect();
                    p.bitfield = bitfield;
                    p.known = true;
                    if let Some(ss) = &mut self.superseed {
                        let new: Vec<u32> = p.bitfield.iter_ones().map(|i| i as u32).collect();
                        let step =
                            ss.on_bitfield(addr, old.into_iter(), &new, Instant::now(), |i| {
                                p.has(i)
                            });
                        self.super_step(step);
                    }
                    self.reveal(addr);
                    self.fill(addr)?;
                }
            }
            DlEvent::Have { addr, piece } => {
                if let Some(rec) = &mut self.rec {
                    rec.have(addr, piece, self.state.published.has(piece));
                }
                let total = self.state.lengths.total_pieces() as usize;
                if let Some(p) = self.peers.get_mut(&addr) {
                    if p.bitfield.is_empty() {
                        p.bitfield = super::make_piece_bitfield(&self.state.lengths);
                    }
                    let had = p.has(piece);
                    if (piece as usize) < total {
                        p.bitfield.set(piece as usize, true);
                    }
                    p.known = true;
                    if let Some(ss) = &mut self.superseed
                        && (piece as usize) < total
                    {
                        let step = ss.on_have(addr, piece, had, Instant::now(), |i| p.has(i));
                        self.super_step(step);
                        let Some(p) = self.peers.get_mut(&addr) else {
                            return Ok(());
                        };
                        if !p.interested || p.retry_at.is_some() || p.cursor.is_none() {
                            self.fill(addr)?;
                        }
                        return Ok(());
                    }
                    // A peer we wait on anyway learns nothing new from one more piece.
                    if !p.interested || p.retry_at.is_some() || p.cursor.is_none() {
                        self.fill(addr)?;
                    }
                }
            }
            DlEvent::Sent { addr, chunk } => {
                if let Some(ss) = &mut self.superseed
                    && let Some(p) = self.peers.get(&addr)
                {
                    let blocks = self.state.lengths.chunks_per_piece(chunk.piece_index);
                    let step = ss.on_sent(
                        addr,
                        chunk.piece_index.get(),
                        chunk.chunk_index,
                        blocks,
                        Instant::now(),
                        |i| p.has(i),
                    );
                    self.super_step(step);
                }
            }
            DlEvent::Choked { addr } => {
                self.record_flag(addr, Flag::ChokedUs);
                self.on_choked(addr)?;
            }
            DlEvent::Interest { addr, interested } => {
                self.record_flag(
                    addr,
                    if interested {
                        Flag::Interested
                    } else {
                        Flag::NotInterested
                    },
                );
                self.on_interest(addr, interested);
            }
            DlEvent::Unchoked { addr } => {
                self.record_flag(addr, Flag::UnchokedUs);
                if let Some(p) = self.peers.get_mut(&addr) {
                    p.choked = false;
                    self.fill(addr)?;
                }
            }
            DlEvent::Reject { addr, chunk } => {
                if let Some(rec) = &mut self.rec {
                    rec.reject(addr);
                }
                self.on_reject(addr, chunk)?;
            }
            DlEvent::NotWritten { addr, chunk } => self.on_not_written(addr, chunk)?,
            DlEvent::Client { addr, name } => {
                if let Some(rec) = &mut self.rec {
                    rec.client(addr, &name);
                }
            }
            DlEvent::DontHave { addr, piece } => self.on_dont_have(addr, piece)?,
            DlEvent::UploadOnly { addr } => {
                if let Some(p) = self.peers.get_mut(&addr) {
                    p.upload_only = true;
                }
            }
            DlEvent::MaxWindow { addr, max } => {
                if let Some(rec) = &mut self.rec {
                    rec.reqq(addr, max);
                }
                if let Some(p) = self.peers.get_mut(&addr) {
                    let max = max.min(self.state.max_request_window());
                    p.flow.max_window = max;
                    p.flow.window = p.flow.window.min(max);
                }
            }
            DlEvent::Block { addr, chunk, reply } => {
                if let Some(rec) = &mut self.rec {
                    rec.block(addr, &chunk);
                }
                let r = self.on_block(addr, &chunk)?;
                let _ = reply.send(r);
                if r.is_ok() {
                    self.fill(addr)?;
                }
            }
            DlEvent::Written {
                addr,
                chunk,
                result,
            } => self.on_written(addr, chunk, result)?,
            DlEvent::Checked {
                piece,
                result,
                elapsed,
                blocks,
            } => self.on_checked(piece, result, elapsed, blocks)?,
            DlEvent::Connect { addr, source } => {
                if let Some(rec) = &mut self.rec
                    && let Some(source) = source
                {
                    rec.found(source);
                }
                self.dial.push_back(addr);
                self.dial_queued();
            }
            DlEvent::Reconnect { addr, after } => {
                self.reconnects
                    .push(Reverse((Instant::now() + after, addr)));
            }
            DlEvent::Punch { addr } => self.punch(addr),
            DlEvent::Sync { reply } => {
                let _ = reply.send(());
            }
            DlEvent::FileOrder(order) => {
                self.order = order;
                self.wake_idle();
            }
            DlEvent::Refresh => {
                self.finished = self.state.is_finished();
                self.wake_idle();
                let addrs: Vec<SocketAddr> = self.peers.keys().copied().collect();
                for a in addrs {
                    self.fill(a)?;
                }
            }
        }
        Ok(())
    }

    /// Starts recording the swarm if the session records and the torrent downloads.
    fn start_recording(&mut self) {
        use crate::record::{Recorder, RecordingStart, format as f};
        if self.finished {
            return;
        }
        let Some(session) = self.state.shared.session.upgrade() else {
            return;
        };
        let Some(dir) = session.record_swarm.clone() else {
            return;
        };
        let published = &self.state.published;
        let count = |b: crate::pieces::Bits| u32::try_from(b.count_ones()).unwrap_or(u32::MAX);
        let m = &self.state.shared.kept;
        let mut flags = 0;
        for (on, bit) in [
            (m.from_magnet.load(Ordering::Relaxed), f::FLAG_MAGNET),
            (session.listen_addr().is_some(), f::FLAG_LISTENING),
            (session.dht().is_some(), f::FLAG_DHT),
            (session.pex_enabled, f::FLAG_PEX),
            (session.has_lsd(), f::FLAG_LSD),
            (m.sequential(), f::FLAG_SEQUENTIAL),
        ] {
            if on {
                flags |= bit;
            }
        }
        self.rec = Recorder::start(
            &dir,
            RecordingStart {
                piece_len: self.state.lengths.default_piece_length(),
                pieces: self.state.lengths.total_pieces(),
                flags,
                have: count(published.have_bits()),
                wanted: count(published.selected_bits()),
                app_version: crate::identity::version_of(session.client_name()),
            },
        );
        self.state
            .recording
            .store(self.rec.is_some(), Ordering::Relaxed);
    }

    /// Once a second while recording: samples, and the end of the recording.
    fn record_second(&mut self) {
        use crate::record::{PeerNow, TrackerNow};
        let Some(rec) = &mut self.rec else {
            return;
        };
        let peers: Vec<PeerNow> = self
            .peers
            .iter()
            .map(|(addr, p)| PeerNow {
                addr: *addr,
                choked: p.choked,
                asked: p.requests.len(),
                rate: p.flow.rate,
                fetched: p.counters.fetched_bytes.load(Ordering::Relaxed),
                uploaded: p.counters.uploaded_bytes.load(Ordering::Relaxed),
            })
            .collect();
        let trackers: Vec<TrackerNow> = self
            .state
            .shared
            .kept
            .tracker_report
            .snapshot()
            .iter()
            .map(|t| TrackerNow {
                answers: t.answers,
                seeds: t.seeders.unwrap_or(0),
                leechers: t.leechers.unwrap_or(0),
                peers: t.peers,
                interval_s: u32::try_from(t.interval.as_secs()).unwrap_or(u32::MAX),
            })
            .collect();
        let session = self.state.shared.session.upgrade();
        let cap = |a: Option<NonZeroU32>, b: Option<NonZeroU32>| match (a, b) {
            (Some(a), Some(b)) => a.min(b).get(),
            (Some(x), None) | (None, Some(x)) => x.get(),
            (None, None) => 0,
        };
        let mine = self.state.shared.kept.traffic.limits();
        let all = self
            .state
            .session_traffic
            .as_ref()
            .map(|t| t.limits())
            .unwrap_or_default();
        let to_u32 = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let limits = [
            cap(mine.download_bps, all.download_bps),
            cap(mine.upload_bps, all.upload_bps),
            to_u32(self.state.shared.options.peer_limit.unwrap_or(0)),
            to_u32(
                session
                    .as_ref()
                    .and_then(|s| s.peer_limit_total)
                    .unwrap_or(0),
            ),
        ];
        let incoming = session.as_ref().map_or(0, |s| {
            u32::try_from(s.incoming_public()).unwrap_or(u32::MAX)
        });
        if !rec.second(&peers, &trackers, limits, incoming) {
            self.rec = None;
            self.state.recording.store(false, Ordering::Relaxed);
        }
    }

    fn record_flag(&mut self, addr: SocketAddr, flag: Flag) {
        if let Some(rec) = &mut self.rec {
            rec.flag(addr, flag);
        }
    }

    /// Dials queued peers while there are connection slots (the torrent's and the session's).
    fn dial_queued(&mut self) {
        let Some(session) = self.state.shared.session.upgrade() else {
            return;
        };
        while let Some(&addr) = self.dial.front() {
            // A web seed's made-up IPv6 address is no network address (see `crate::webseed`).
            let v6 = addr.is_ipv6() && !crate::webseed::is_web_seed(addr);
            if (session.ipv4_only && v6)
                || !(connectable(addr) || crate::webseed::is_web_seed(addr))
            {
                trace!(?addr, "not dialing");
                self.dial.pop_front();
                // Left in the table it would take up room for good.
                self.state.peers.drop_queued(addr);
                continue;
            }
            if self.state.is_banned(addr.ip()) {
                debug!(?addr, "skipping peer that sent bad data");
                self.dial.pop_front();
                self.state.peers.drop_queued(addr);
                continue;
            }
            let Some(permit) = self.state.try_acquire_dial_permit() else {
                return;
            };
            self.dial.pop_front();
            self.spawn_dial(addr, permit, false);
        }
    }

    fn spawn_dial(&self, addr: SocketAddr, permit: super::connect::PeerPermit, punch: bool) {
        let state = &self.state;
        state.spawn(
            tracing::debug_span!(parent: state.shared.span.clone(), "manage_peer", peer = ?addr, punch),
            format!("[{}][addr={addr}]manage_peer", state.shared.id),
            state.clone().dial_peer(addr, permit, punch),
        );
    }

    /// Dials a peer at once to punch a hole (`DlEvent::Punch`), unless it is connected or
    /// being dialed already. Without a free connection slot, the chance is let go: the peer
    /// dials us at this moment, and later would be too late.
    fn punch(&mut self, addr: SocketAddr) {
        let Some(session) = self.state.shared.session.upgrade() else {
            return;
        };
        if session.ipv4_only && addr.is_ipv6() {
            return;
        }
        let ready = self
            .state
            .peers
            .with_peer_mut(addr, "punch", |peer| match peer.get_state() {
                PeerState::Dead => {
                    peer.set_state(PeerState::Queued, &self.state.peers);
                    true
                }
                PeerState::Queued | PeerState::NotNeeded => true,
                PeerState::Connecting(_) | PeerState::Live(_) => false,
            })
            .unwrap_or(false);
        if !ready {
            return;
        }
        let Some(permit) = self.state.try_acquire_peer_permit() else {
            debug!(?addr, "at the peer limit, not punching a hole to the peer");
            return;
        };
        self.spawn_dial(addr, permit, true);
    }

    /// Failed peers whose backoff has passed go back to the dial queue, unless they came
    /// back (connected to us) or aren't needed any more.
    fn requeue_due(&mut self) {
        let now = Instant::now();
        while let Some(Reverse((at, _))) = self.reconnects.peek() {
            if *at > now {
                break;
            }
            let Some(Reverse((_, addr))) = self.reconnects.pop() else {
                break;
            };
            let requeue = self
                .state
                .peers
                .with_peer_mut(addr, "dead_to_queued", |peer| match peer.get_state() {
                    PeerState::Dead => {
                        peer.set_state(PeerState::Queued, &self.state.peers);
                        true
                    }
                    _ => false,
                })
                .unwrap_or(false);
            if requeue {
                self.dial.push_back(addr);
            }
        }
    }

    fn on_tick(&mut self) -> crate::wire::Result<()> {
        self.publish_inflight();
        self.requeue_due();
        self.dial_queued();
        // Paced requests whose time has come.
        let now = tokio::time::Instant::now();
        let mut released = Vec::new();
        while let Some(&(at, addr, chunk)) = self.paced.front() {
            if at > now {
                break;
            }
            self.paced.pop_front();
            if !released.contains(&addr) {
                released.push(addr);
            }
            if let Some(p) = self.peers.get(&addr)
                && p.requests.contains(&chunk)
            {
                p.send(Message::Request(Request::new(
                    chunk.piece_index.get(),
                    chunk.offset,
                    chunk.size,
                )));
                if let Some(rec) = &mut self.rec {
                    rec.asked(addr, &chunk);
                }
            }
        }
        // `fill` asks a peer for nothing more while one of its requests waits here. Once
        // the last has left, ask again: a waiting request whose block came from another
        // peer meanwhile leaves nothing in flight, and no block would arrive to ask
        // again. The download then sat still until something else happened (a pause
        // test stalled for 3 s at a time, with both seeds unchoked).
        for addr in released {
            if !self.paced.iter().any(|(_, a, _)| *a == addr) {
                self.fill(addr)?;
            }
        }
        if let Some(rec) = &mut self.rec {
            rec.tick(
                self.peers
                    .iter()
                    .map(|(a, p)| (*a, p.choked, p.requests.len(), p.flow.rate)),
            );
        }
        let now = Instant::now();
        let due: Vec<SocketAddr> = self
            .peers
            .iter()
            .filter(|(_, p)| p.retry_at.is_some_and(|t| t <= now))
            .map(|(a, _)| *a)
            .collect();
        for a in due {
            if let Some(p) = self.peers.get_mut(&a) {
                p.retry_at = None;
            }
            self.fill(a)?;
        }
        Ok(())
    }

    /// Who fetches which piece, for the detail view.
    fn publish_inflight(&mut self) {
        if !self.inflight_changed || self.inflight_published.elapsed() < PUBLISH_INFLIGHT {
            return;
        }
        let mut v = Vec::new();
        self.picker
            .for_each_inflight(&mut |piece, f| v.push((piece, f.peer)));
        self.state.published.set_inflight(v);
        self.inflight_changed = false;
        self.inflight_published = Instant::now();
    }

    /// Finished: drop peers that neither need us nor have anything for us: seeds, and
    /// peers that said they only upload (BEP 21).
    fn on_housekeeping(&mut self) {
        if let Err(e) = self.self_check() {
            debug!("self-check skipped: {e:#}");
        }
        self.tell_the_picky();
        if !self.finished {
            return;
        }
        let total = self.state.lengths.total_pieces() as usize;
        for (addr, p) in &self.peers {
            if !p.peer_interested && p.known && (p.upload_only || p.bitfield.count_ones() == total)
            {
                debug!(?addr, "nothing left to do, neither of us is interested");
                if let Some(rec) = &mut self.rec {
                    rec.dropping(*addr, false);
                }
                let _ = p.tx.send(WriterRequest::Disconnect(Ok(())));
            }
        }
    }

    /// Super-seeding: peers that want none of what they were offered hear about everything.
    fn tell_the_picky(&mut self) {
        let Some(ss) = &mut self.superseed else {
            return;
        };
        let now = Instant::now();
        let picky: Vec<_> = (self.peers.iter())
            .filter(|(addr, p)| !p.peer_interested && ss.wants_no_offer(addr, now))
            .map(|(addr, _)| *addr)
            .collect();
        let steps: Vec<_> = (picky.into_iter())
            .map(|addr| {
                debug!(
                    ?addr,
                    "wants none of the pieces offered: telling it about all"
                );
                ss.tell_all(addr, |i| self.peers.get(&addr).is_some_and(|p| p.has(i)))
            })
            .collect();
        for step in steps {
            self.super_step(step);
        }
    }

    /// Looks for states that should never last, and logs each as an error starting with
    /// "self-check failed": a block written for too long, or a peer that has a piece we
    /// want, unchoked us, and gets no request from us. Either one stops a download short of
    /// 100% for good if it lasts. Only reports: a fix here would hide the bug. The bench
    /// counts these lines and fails a run with any.
    fn self_check(&mut self) -> crate::wire::Result<()> {
        let now = Instant::now();
        let id = self.state.shared.id;
        for (chunk, w) in &mut self.writing {
            let age = now.duration_since(w.since);
            if !w.reported && age >= WRITE_TOO_LONG {
                w.reported = true;
                error!(
                    id,
                    addr = ?w.addr,
                    piece = chunk.piece_index.get(),
                    offset = chunk.offset,
                    "self-check failed: block still being written after {}s",
                    age.as_secs()
                );
            }
        }
        let map = self.state.pieces()?;
        for (addr, p) in &mut self.peers {
            let wanted = (!self.finished && p.known && !p.choked && p.requests.is_empty())
                .then(|| map.first_wanted_of(&p.bitfield))
                .flatten()
                .filter(|_| !self.paced.iter().any(|(_, a, _)| a == addr));
            let Some(piece) = wanted else {
                p.idle_since = None;
                continue;
            };
            let since = *p.idle_since.get_or_insert(now);
            let idle = now.duration_since(since);
            if idle < IDLE_TOO_LONG {
                continue;
            }
            // Again in another while, if it stays so.
            p.idle_since = Some(now);
            let blocks_writing = self
                .writing
                .keys()
                .filter(|c| c.piece_index.get() == piece)
                .count();
            error!(
                id,
                ?addr,
                piece,
                fetchers = ?self.picker.fetchers(piece),
                blocks_writing,
                "self-check failed: peer idle for {}s though it unchoked us and has a piece we want",
                idle.as_secs()
            );
        }
        Ok(())
    }

    fn on_interest(&mut self, addr: SocketAddr, interested: bool) {
        let Some(p) = self.peers.get_mut(&addr) else {
            return;
        };
        let became = interested && !p.peer_interested;
        let lost = !interested && p.peer_interested;
        p.peer_interested = interested;
        // Unchoke it now if there is a free slot.
        if became {
            self.choke_round(false);
        }
        if lost
            && let Some(ss) = &mut self.superseed
            && let Some(p) = self.peers.get(&addr)
        {
            let step = ss.on_not_interested(addr, Instant::now(), |i| p.has(i));
            self.super_step(step);
        }
    }

    /// Who we upload to: the choker decides, we send the chokes and unchokes.
    fn choke_round(&mut self, full: bool) {
        use crate::choke::{ChokePeer, ChokeRound};
        let crowded = self.state.is_crowded();
        // Our address as peers see it, for canonical priority (BEP 40): only a crowded
        // torrent's full round may drop a peer, the one place it is used.
        let me = match self.state.shared.session.upgrade() {
            Some(s) if crowded && full => {
                let v4: SocketAddr = (std::net::Ipv4Addr::UNSPECIFIED, 0).into();
                let v6: SocketAddr = (std::net::Ipv6Addr::UNSPECIFIED, 0).into();
                [s.my_public_addr_for(v4), s.my_public_addr_for(v6)]
            }
            _ => [None, None],
        };
        let priority = |addr: SocketAddr| {
            let v4 = match addr.ip() {
                std::net::IpAddr::V4(_) => true,
                std::net::IpAddr::V6(a) => a.to_ipv4_mapped().is_some(),
            };
            let mine = if v4 { me[0] } else { me[1] }?;
            crate::net::priority::peer_priority(mine, addr)
        };
        let peers: Vec<ChokePeer> = self
            .peers
            .iter()
            .map(|(addr, p)| ChokePeer {
                priority: priority(*addr),
                addr: *addr,
                interested: p.peer_interested,
                unchoked: p.unchoked,
                downloaded: p.counters.fetched_bytes.load(Ordering::Relaxed),
                uploaded: p.counters.uploaded_bytes.load(Ordering::Relaxed),
            })
            .collect();
        let round = ChokeRound {
            now: Instant::now(),
            full,
            seeding: self.finished,
            crowded,
        };
        let decision = self.choker.round(round, &peers);
        if let Some(addr) = decision.drop
            && let Some(p) = self.peers.get(&addr)
        {
            debug!(
                ?addr,
                "dropping a peer that gives and takes nothing, to make room"
            );
            if let Some(rec) = &mut self.rec {
                rec.dropping(addr, false);
            }
            let _ = p.tx.send(WriterRequest::Disconnect(Ok(())));
        }
        let unchoke: HashSet<SocketAddr> = decision.unchoke.into_iter().collect();
        for (addr, p) in &mut self.peers {
            let want = unchoke.contains(addr);
            if want == p.unchoked {
                continue;
            }
            p.unchoked = want;
            p.counters.unchoked.store(want, Ordering::Relaxed);
            if let Some(rec) = &mut self.rec {
                rec.flag(*addr, if want { Flag::WeUnchoke } else { Flag::WeChoke });
            }
            p.send(if want {
                Message::Unchoke
            } else {
                Message::Choke
            });
        }
    }

    /// Carries out what super-seeding decided.
    fn super_step(&mut self, step: super::superseed::Step) {
        use super::superseed::Step;
        match step {
            Step::Nothing => {}
            Step::Offer(addr, pieces) => {
                if let Some(p) = self.peers.get(&addr) {
                    for piece in pieces {
                        p.send(Message::Have(piece));
                    }
                }
            }
            Step::Done => {
                let Some(ss) = self.superseed.take() else {
                    return;
                };
                self.state.super_seeding.store(false, Ordering::Relaxed);
                debug!("every piece is out: super-seeding ends");
                let total = self.state.lengths.total_pieces();
                for (addr, p) in &self.peers {
                    p.counters.hidden.store(false, Ordering::Relaxed);
                    for piece in (0..total).filter(|i| !ss.told(addr, *i) && !p.has(*i)) {
                        p.send(Message::Have(piece));
                    }
                }
            }
        }
    }

    /// A peer that connected while we super-seeded but came up here only after it ended
    /// hears now about every piece it lacks.
    fn reveal(&self, addr: SocketAddr) {
        if self.superseed.is_some() {
            return;
        }
        if let Some(p) = self.peers.get(&addr)
            && p.counters.hidden.swap(false, Ordering::Relaxed)
        {
            for piece in (0..self.state.lengths.total_pieces()).filter(|i| !p.has(*i)) {
                p.send(Message::Have(piece));
            }
        }
    }

    /// Pieces became free: idle peers look again now.
    fn wake_idle(&mut self) {
        let now = Instant::now();
        for p in self.peers.values_mut() {
            if p.retry_at.is_some() {
                p.retry_at = Some(now);
            }
        }
    }

    fn on_choked(&mut self, addr: SocketAddr) -> crate::wire::Result<()> {
        let Some(p) = self.peers.get_mut(&addr) else {
            return Ok(());
        };
        p.choked = true;
        // Without the fast extension a choke drops every request we made (BEP 3): give
        // their pieces back now instead of waiting for another peer to take them over.
        // With it, each request still gets its block or a reject.
        if p.fast {
            return Ok(());
        }
        let mut pieces: Vec<ValidPieceIndex> = p.requests.iter().map(|r| r.piece_index).collect();
        pieces.sort_unstable_by_key(|p| p.get());
        pieces.dedup();
        p.late = p
            .late
            .saturating_add(u32::try_from(p.requests.len()).unwrap_or(u32::MAX));
        p.requests.clear();
        p.cursor = None;
        p.set_requests_count();
        if self.release(addr, &pieces)? {
            self.wake_idle();
        }
        Ok(())
    }

    /// The connection that was to write a block ended first: the block is missing again.
    /// Left marked as being written, it would be turned down from every peer, and its
    /// piece could never finish nor be taken over.
    fn on_not_written(&mut self, addr: SocketAddr, chunk: ChunkInfo) -> crate::wire::Result<()> {
        if self.writing.get(&chunk).map(|w| w.addr) != Some(addr) {
            return Ok(());
        }
        self.writing.remove(&chunk);
        debug!(?addr, ?chunk, "block not written, the connection ended");
        // Whoever holds the piece asks for it again.
        self.wake_idle();
        if let Some(holder) = self
            .picker
            .inflight(chunk.piece_index.get())
            .map(|f| f.peer)
            && holder != addr
        {
            self.fill(holder)?;
        }
        Ok(())
    }

    /// The peer won't send a block we asked for. The piece goes back to the queue, with
    /// the rest of its requests to this peer cancelled, so that any peer can fetch what is
    /// missing.
    /// A peer lost a piece (BEP 54): our requests for it won't be answered, so the piece
    /// goes back to the queue (or to a helper) now rather than when they time out.
    fn on_dont_have(&mut self, addr: SocketAddr, piece: u32) -> crate::wire::Result<()> {
        let Some(index) = self.state.lengths.validate_piece_index(piece) else {
            return Ok(());
        };
        let Some(p) = self.peers.get_mut(&addr) else {
            return Ok(());
        };
        if let Some(mut bit) = p.bitfield.get_mut(piece as usize) {
            *bit = false;
        }
        let asked = p.requests.iter().any(|c| c.piece_index == index);
        if !asked && p.cursor.as_ref().is_none_or(|c| c.piece != index) {
            return Ok(());
        }
        p.cancel_piece(index);
        p.set_requests_count();
        if self.release(addr, &[index])? {
            self.wake_idle();
        }
        self.fill(addr)
    }

    fn on_reject(&mut self, addr: SocketAddr, chunk: ChunkInfo) -> crate::wire::Result<()> {
        let Some(p) = self.peers.get_mut(&addr) else {
            return Ok(());
        };
        if p.cancelled.remove(&chunk) {
            // The answer to our cancel; a request for it made since still stands.
            p.late = p.late.saturating_sub(1);
            return Ok(());
        }
        if !p.requests.remove(&chunk) {
            trace!(?chunk, "reject for a request we no longer wait on");
            return Ok(());
        }
        p.set_requests_count();
        p.cancel_piece(chunk.piece_index);
        if self.release(addr, &[chunk.piece_index])? {
            self.wake_idle();
        }
        self.fill(addr)
    }

    /// Gives pieces this peer was fetching back to the queue (or to a helper). Whether any
    /// went back.
    fn release(
        &mut self,
        addr: SocketAddr,
        pieces: &[ValidPieceIndex],
    ) -> crate::wire::Result<bool> {
        if pieces.is_empty() {
            return Ok(false);
        }
        let mut map = self.state.pieces()?;
        let mut released = false;
        for &piece in pieces {
            let i = piece.get();
            self.inflight_changed = true;
            // A helper just stops; a holder hands the piece to its first helper, if any.
            if self.picker.stop_helping(i, addr)
                || self.picker.inflight(i).is_none_or(|f| f.peer != addr)
                || self.picker.promote_helper(i)
            {
                continue;
            }
            self.picker.finish(i);
            map.requeue(piece);
            released = true;
        }
        Ok(released)
    }

    /// A block came from `addr`: whether its connection writes it.
    fn on_block(
        &mut self,
        addr: SocketAddr,
        chunk: &ChunkInfo,
    ) -> crate::wire::Result<Result<bool, &'static str>> {
        let Some(p) = self.peers.get_mut(&addr) else {
            return Ok(Ok(false));
        };
        // A block whose request we cancelled (handed to another peer) still counts if it
        // comes first.
        // The block answers a cancel, if one waits, else the request.
        let late = if p.cancelled.remove(chunk) {
            p.late = p.late.saturating_sub(1);
            true
        } else if p.requests.remove(chunk) {
            p.set_requests_count();
            if let Some((asked, at)) = p.probe
                && asked == *chunk
            {
                p.probe = None;
                p.counters.note_response(at.elapsed());
            }
            false
        } else if p.late > 0 {
            // Any block, not necessarily the one cancelled, but no more than we cancelled.
            p.late -= 1;
            true
        } else {
            return Ok(Err("peer sent us a block we did not ask for"));
        };
        p.flow.on_block(chunk.size);

        let accept = {
            let fetchers = self.picker.fetchers(chunk.piece_index.get());
            let fetching = if late {
                !fetchers.is_empty()
            } else {
                fetchers.contains(&addr)
            };
            fetching && !self.writing.contains_key(chunk) && !self.state.pieces()?.is_written(chunk)
        };
        if !accept {
            trace!(?chunk, late, "block no longer needed");
            return Ok(Ok(false));
        }
        self.writing.insert(
            *chunk,
            Writing {
                addr,
                since: Instant::now(),
                reported: false,
            },
        );
        // The other peers asked for it need not send it.
        for (a, other) in &mut self.peers {
            if *a != addr {
                other.cancel(chunk);
            }
        }
        Ok(Ok(true))
    }

    fn on_written(
        &mut self,
        addr: SocketAddr,
        chunk: ChunkInfo,
        result: anyhow::Result<()>,
    ) -> crate::wire::Result<()> {
        self.writing.remove(&chunk);
        if let Err(e) = result {
            error!(
                id = self.state.shared.id,
                info_hash = ?self.state.shared.info_hash,
                "FATAL: error writing chunk to disk: {e:#}"
            );
            let _ = self.state.on_fatal_error(e);
            return Err(Error::TorrentIsNotLive);
        }
        let piece = chunk.piece_index;
        let w = self.writers.entry(piece).or_default();
        let i = chunk.chunk_index as usize;
        if w.len() <= i {
            w.resize(i + 1, None);
        }
        w[i] = Some(addr);
        let took = match self.state.pieces()?.block_written(&chunk) {
            Written::Done => {
                trace!(piece = piece.get(), "piece done, will check it");
                // Out of flight, so no one takes it over while it is checked.
                self.inflight_changed = true;
                Some(self.picker.finish(piece.get()))
            }
            Written::Part | Written::Before => None,
        };
        let Some(time) = took else {
            return Ok(());
        };
        // None of its blocks are needed from anyone now.
        for p in self.peers.values_mut() {
            p.cancel_piece(piece);
        }
        let state = self.state.clone();
        let started = Instant::now();
        let elapsed = time.unwrap_or_default();
        let suspect = self.suspects.contains_key(&piece);
        self.state.spawn(
            info_span!(parent: self.state.shared.span.clone(), "check_piece", piece = piece.get()),
            format!("[{}]check_piece {}", self.state.shared.id, piece.get()),
            async move {
                let (result, blocks) = state
                    .shared
                    .blocking
                    .run(|| {
                        let result = state.file_ops().check_piece(piece);
                        // Read again block by block only when someone is to be blamed.
                        let blocks = match result {
                            Ok(false) => block_hashes(&state, piece),
                            Ok(true) if suspect => block_hashes(&state, piece),
                            _ => None,
                        };
                        (result, blocks)
                    })
                    .await;
                trace!(piece = piece.get(), took = ?started.elapsed(), "checked");
                let _ = state.dl_tx.send(DlEvent::Checked {
                    piece,
                    result,
                    elapsed,
                    blocks,
                });
                Ok(())
            },
        );
        Ok(())
    }

    fn on_checked(
        &mut self,
        piece: ValidPieceIndex,
        result: anyhow::Result<bool>,
        elapsed: Duration,
        blocks: Option<Vec<[u8; 20]>>,
    ) -> crate::wire::Result<()> {
        let by_block = self.writers.remove(&piece).unwrap_or_default();
        // Each writer once, in the order they first wrote.
        let mut writers: Vec<SocketAddr> = Vec::new();
        for w in by_block.iter().flatten() {
            if !writers.contains(w) {
                writers.push(*w);
            }
        }
        let index = piece.get();
        match result {
            Err(e) => {
                // A piece that can't be read back goes back to the queue, and the torrent
                // stops with the error, as on a failed write.
                self.state.pieces()?.piece_failed(piece);
                error!(
                    id = self.state.shared.id,
                    info_hash = ?self.state.shared.info_hash,
                    "FATAL: error reading piece={index} back to check it: {e:#}"
                );
                let _ = self
                    .state
                    .on_fatal_error(e.context(format!("error checking piece {index}")));
                return Err(Error::TorrentIsNotLive);
            }
            Ok(true) => {
                let verified = {
                    let mut map = self.state.pieces()?;
                    let v = map.piece_verified(piece, &self.state.metadata.file_infos);
                    // Saved now and then, and at once when the download is done.
                    self.state.save_bitv(&mut map, v.finished && v.wanted);
                    v
                };
                let piece_len = u64::from(self.state.lengths.piece_length(piece));
                if let Some(last) = writers.last()
                    && let Some(p) = self.peers.get(last)
                {
                    p.counters.on_piece_completed(piece_len, elapsed);
                }
                for w in &writers {
                    self.state.peers.reset_peer_backoff(*w);
                }
                if let Some(earlier) = self.suspects.remove(&piece) {
                    self.blame(index, &earlier, blocks.as_deref());
                }
                trace!(piece = index, "successfully downloaded and verified");
                if let Some(rec) = &mut self.rec {
                    rec.piece_done(index);
                }
                self.state.on_piece_verified(piece, &verified);
                self.state.transmit_haves(piece);
                if !self.finished && self.state.is_finished() {
                    self.finished = true;
                    if let Some(rec) = &mut self.rec {
                        rec.finished();
                    }
                    // Not interested in anyone any more.
                    let addrs: Vec<SocketAddr> = self.peers.keys().copied().collect();
                    for a in addrs {
                        self.fill(a)?;
                    }
                }
            }
            Ok(false) if writers.len() > 1 => {
                // Blocks from several peers: a failed check can't tell which was bad.
                // Fetched again from one peer, which a second failure then blames.
                warn!(
                    id = self.state.shared.id,
                    info_hash = ?self.state.shared.info_hash,
                    "checksum for piece={index} from several peers did not validate"
                );
                // Remember who wrote each block and what, to compare with the good copy.
                // A peer whose block failed before stays a suspect for the next try.
                if let Some(hashes) = blocks {
                    let noted = hashes
                        .into_iter()
                        .enumerate()
                        .map(|(i, h)| (by_block.get(i).copied().flatten(), h))
                        .collect();
                    self.suspects.insert(piece, noted);
                }
                if let Some(rec) = &mut self.rec {
                    for w in &writers {
                        rec.bad_data(*w, false);
                    }
                }
                self.state.pieces()?.piece_failed(piece);
                self.picker.single_source(index);
                self.wake_idle();
            }
            Ok(false) => {
                let addr = writers.first().copied();
                warn!(
                    id = self.state.shared.id,
                    info_hash = ?self.state.shared.info_hash,
                    ?addr,
                    "checksum for piece={index} did not validate, disconnecting peer"
                );
                self.state.pieces()?.piece_failed(piece);
                if let Some(addr) = addr {
                    if let Some(rec) = &mut self.rec {
                        rec.bad_data(addr, true);
                        rec.dropping(addr, true);
                    }
                    self.state.on_bad_piece_from(addr.ip());
                    if let Some(p) = self.peers.get(&addr) {
                        let _ = p.tx.send(WriterRequest::Disconnect(Err(anyhow::anyhow!(
                            "sent a piece that failed its check"
                        ))));
                    }
                }
                self.wake_idle();
            }
        }
        Ok(())
    }

    /// A piece that failed with blocks from several peers has now passed: the blocks that
    /// differ from the good copy were bad, and their senders are blamed like the sender of
    /// a whole bad piece.
    fn blame(&mut self, index: u32, earlier: &[WrittenBlock], good: Option<&[[u8; 20]]>) {
        let Some(good) = good else {
            return;
        };
        let bad = differing_blocks(earlier, good);
        if bad.is_empty() {
            // The same bytes failed before and pass now: not a peer's fault.
            warn!(
                id = self.state.shared.id,
                piece = index,
                "piece failed its check with the same blocks it now passes with"
            );
            return;
        }
        let mut blamed: Vec<SocketAddr> = Vec::new();
        for (_, who) in &bad {
            if let Some(w) = who
                && !blamed.contains(w)
            {
                blamed.push(*w);
            }
        }
        warn!(
            id = self.state.shared.id,
            piece = index,
            blocks = ?bad.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
            peers = ?blamed,
            "found who sent the bad blocks of a piece from several peers"
        );
        for addr in blamed {
            if let Some(rec) = &mut self.rec {
                rec.bad_data(addr, true);
                rec.dropping(addr, true);
            }
            self.state.on_bad_piece_from(addr.ip());
            if let Some(p) = self.peers.get(&addr) {
                let _ = p.tx.send(WriterRequest::Disconnect(Err(anyhow::anyhow!(
                    "sent a block that failed its check"
                ))));
            }
        }
    }

    /// Asks `addr` for blocks until its window is full, picking pieces as needed, and
    /// keeps our interest in it up to date.
    fn fill(&mut self, addr: SocketAddr) -> crate::wire::Result<()> {
        let Some(p) = self.peers.get(&addr) else {
            return Ok(());
        };
        if !p.known {
            return Ok(());
        }
        // Interested only in a peer that has a piece we need (BEP 3). Looked at again
        // when it has nothing for us to pick.
        if (!p.interested || self.finished) && !self.update_interest(addr)? {
            return Ok(());
        }
        let Some(p) = self.peers.get_mut(&addr) else {
            return Ok(());
        };
        if p.choked {
            return Ok(());
        }
        p.retry_at = None;
        // A cap books each request; while some wait for their time, ask for no more.
        if self.paced.iter().any(|(_, a, _)| *a == addr) {
            return Ok(());
        }

        loop {
            let Some(p) = self.peers.get_mut(&addr) else {
                return Ok(());
            };
            if p.requests.len() >= p.flow.window {
                return Ok(());
            }
            // The next block of the piece it works on, or the next piece.
            let next = match &mut p.cursor {
                Some(c) if c.next < c.chunks.len() => {
                    c.next += 1;
                    Some((c.piece, c.helping, c.chunks[c.next - 1]))
                }
                _ => None,
            };
            let Some((piece, helping, chunk)) = next else {
                if !self.next_piece(addr)? {
                    return Ok(());
                }
                continue;
            };
            // The piece may have been taken from us meanwhile (a faster peer took it
            // over, the peer rejected a block, or it choked us).
            if !self.picker.fetchers(piece.get()).contains(&addr) {
                if let Some(p) = self.peers.get_mut(&addr) {
                    p.cursor = None;
                }
                continue;
            }
            if self.writing.contains_key(&chunk) || self.state.pieces()?.is_written(&chunk) {
                continue;
            }
            if helping {
                match self.hand_over(addr, piece, &chunk) {
                    HandOver::Take => {}
                    HandOver::Skip => continue,
                    HandOver::Stop => {
                        if let Some(p) = self.peers.get_mut(&addr)
                            && let Some(c) = &mut p.cursor
                        {
                            c.next = c.chunks.len();
                        }
                        continue;
                    }
                }
            }
            if self
                .peers
                .get(&addr)
                .is_none_or(|p| p.requests.contains(&chunk))
            {
                continue;
            }
            let at = self.book(chunk.size);
            let Some(p) = self.peers.get_mut(&addr) else {
                return Ok(());
            };
            p.requests.insert(chunk);
            p.set_requests_count();
            let alone = p.requests.len() == 1;
            if let Some(c) = &mut p.cursor {
                c.asked += 1;
            }
            match at {
                None => {
                    p.send(Message::Request(Request::new(
                        piece.get(),
                        chunk.offset,
                        chunk.size,
                    )));
                    // Paced requests leave later and queue behind others: not timed.
                    if alone {
                        p.probe = Some((chunk, Instant::now()));
                    }
                    if let Some(rec) = &mut self.rec {
                        rec.asked(addr, &chunk);
                    }
                }
                Some(at) => {
                    self.paced.push_back((at, addr, chunk));
                    return Ok(());
                }
            }
        }
    }

    /// Tells the peer whether we are interested: whether it has a piece we need. Returns
    /// that.
    fn update_interest(&mut self, addr: SocketAddr) -> crate::wire::Result<bool> {
        let Some(p) = self.peers.get_mut(&addr) else {
            return Ok(false);
        };
        let wants = !self.finished && self.state.pieces()?.wants_any_of(&p.bitfield);
        if wants != p.interested {
            p.interested = wants;
            p.send(if wants {
                Message::Interested
            } else {
                Message::NotInterested
            });
        }
        Ok(wants)
    }

    /// Books a request under the torrent's and the session's download caps: when it may
    /// be sent, if not now.
    fn book(&self, len: u32) -> Option<tokio::time::Instant> {
        let len = NonZeroU32::new(len)?;
        let a = self.state.shared.kept.traffic.book_request(len);
        let b = self
            .state
            .session_traffic
            .as_ref()
            .and_then(|s| s.book_request(len));
        a.max(b)
    }

    /// Gives `addr` its next piece; false if there is none (it looks again later).
    fn next_piece(&mut self, addr: SocketAddr) -> crate::wire::Result<bool> {
        let Some(p) = self.peers.get_mut(&addr) else {
            return Ok(false);
        };
        // A helper that found nothing to take over stops helping for now, and looks again
        // a little later (the holder's queue drains, or it slows down). Blocks still on
        // their way from it keep it a helper, or they'd be dropped.
        if let Some(c) = p.cursor.take()
            && c.helping
            && c.asked == 0
        {
            let piece = c.piece;
            if p.requests_for_piece(piece).is_empty() {
                self.release(addr, &[piece])?;
            }
            if let Some(p) = self.peers.get_mut(&addr) {
                p.retry_at = Some(Instant::now() + HELP_RETRY);
            }
            return Ok(false);
        }
        if let Some((piece, chunks)) = self.unasked_held(addr)? {
            trace!(
                ?addr,
                piece = piece.get(),
                blocks = chunks.len(),
                "asks for the rest of its piece"
            );
            if let Some(p) = self.peers.get_mut(&addr) {
                p.cursor = Some(Cursor {
                    piece,
                    helping: false,
                    chunks,
                    next: 0,
                    asked: 0,
                });
            }
            return Ok(true);
        }
        let Some(p) = self.peers.get(&addr) else {
            return Ok(false);
        };
        // How long this peer takes for a piece at the speed it sends now. The time from
        // reserving a piece to finishing it would also count the wait behind its queue.
        let peer_avg_time = if p.flow.rate > 0.0 {
            Some(Duration::from_secs_f64(
                f64::from(self.state.lengths.default_piece_length()) / p.flow.rate,
            ))
        } else {
            p.counters.average_piece_download_time()
        };
        let writing = &self.writing;
        let lengths = self.state.lengths;
        let pick = {
            let mut map = self.state.pieces()?;
            let pick = self.picker.pick(PickRequest {
                peer: addr,
                peer_avg_time,
                queued: map.queued(),
                have: map.have(),
                first_files: &self.order.first,
                max_files: self.order.max,
                ranks: self
                    .ranks
                    .get_or_insert_with(|| {
                        let files = &self.state.metadata.file_infos;
                        crate::picker::piece_ranks(files, lengths.total_pieces())
                    })
                    .as_deref(),
                file_infos: &self.state.metadata.file_infos,
                file_have_bytes: map.per_file(),
                peer_has: &p.bitfield,
                // A block of it being written would land after the takeover.
                can_steal: &|piece| !writing.keys().any(|c| c.piece_index.get() == piece),
                sequential: self.state.shared.kept.sequential(),
            });
            let valid = |p: u32| lengths.validate_piece_index(p);
            match pick {
                Pick::Reserved(p) => match valid(p) {
                    Some(piece) => {
                        map.take(piece);
                        Pick::Reserved(p)
                    }
                    None => Pick::None,
                },
                Pick::Stolen { piece, .. } | Pick::Help(piece) if valid(piece).is_none() => {
                    Pick::None
                }
                other => other,
            }
        };
        if !matches!(pick, Pick::None) {
            self.inflight_changed = true;
        }
        let valid = |p: u32| lengths.validate_piece_index(p);
        let (piece, helping) = match pick {
            Pick::Reserved(piece) => {
                let Some(piece) = valid(piece) else {
                    return Ok(false);
                };
                trace!(?addr, piece = piece.get(), "reserved piece");
                (piece, false)
            }
            Pick::Stolen { piece, from_peer } => {
                let Some(piece) = valid(piece) else {
                    return Ok(false);
                };
                debug!(?addr, piece = piece.get(), from = ?from_peer, "took over piece");
                self.state.peers.on_steal(from_peer, addr);
                if let Some(from) = self.peers.get_mut(&from_peer) {
                    from.cancel_piece(piece);
                }
                (piece, false)
            }
            Pick::Help(piece) => {
                let Some(piece) = valid(piece) else {
                    return Ok(false);
                };
                trace!(?addr, piece = piece.get(), "helping");
                (piece, true)
            }
            Pick::None => {
                if !self.update_interest(addr)? {
                    return Ok(false);
                }
                if let Some(p) = self.peers.get_mut(&addr) {
                    // Everything it has that we want is being fetched from others: one of
                    // those pieces may soon be slow enough to take over, so look again soon.
                    p.retry_at = Some(Instant::now() + RETRY_TAKE_OVER);
                }
                return Ok(false);
            }
        };
        let mut chunks: Vec<ChunkInfo> = self.state.lengths.iter_chunk_infos(piece).collect();
        // A helper starts from the far end, where the holder gets to last.
        if helping {
            chunks.reverse();
        }
        if let Some(p) = self.peers.get_mut(&addr) {
            p.cursor = Some(Cursor {
                piece,
                helping,
                chunks,
                next: 0,
                asked: 0,
            });
        }
        Ok(true)
    }

    /// A piece `addr` holds with blocks that nobody asks for, and those blocks. The peer
    /// became its holder when the one before it left or gave it up (its first helper takes
    /// over), or a helper that had taken some of its blocks stopped: its cursor is past
    /// them, and no other peer helps a holder faster than itself.
    fn unasked_held(
        &self,
        addr: SocketAddr,
    ) -> crate::wire::Result<Option<(ValidPieceIndex, Vec<ChunkInfo>)>> {
        let mut held = Vec::new();
        self.picker.for_each_inflight(&mut |piece, f| {
            if f.peer == addr {
                held.push(piece);
            }
        });
        if held.is_empty() {
            return Ok(None);
        }
        let map = self.state.pieces()?;
        for piece in held {
            let Some(piece) = self.state.lengths.validate_piece_index(piece) else {
                continue;
            };
            let chunks: Vec<ChunkInfo> = self
                .state
                .lengths
                .iter_chunk_infos(piece)
                .filter(|c| {
                    !self.writing.contains_key(c)
                        && !map.is_written(c)
                        && !self.peers.values().any(|p| p.requests.contains(c))
                })
                .collect();
            if !chunks.is_empty() {
                return Ok(Some((piece, chunks)));
            }
        }
        Ok(None)
    }

    /// Whether `addr`, helping with `piece`, should ask for `chunk`; the requests of
    /// fetchers that would get it later are cancelled.
    fn hand_over(
        &mut self,
        addr: SocketAddr,
        piece: ValidPieceIndex,
        chunk: &ChunkInfo,
    ) -> HandOver {
        let fetchers = self.picker.fetchers(piece.get());
        let Some((&holder, others)) = fetchers.split_first() else {
            return HandOver::Stop;
        };
        if holder == addr || !others.contains(&addr) {
            // Taken over by us, or no longer ours to help with.
            return HandOver::Take;
        }
        let now = Instant::now();
        let Some(me) = self.peers.get(&addr) else {
            return HandOver::Stop;
        };
        // When our block would come: behind what we have asked for, at our speed.
        let ours = if me.flow.rate > 0.0 {
            (me.requests.len() as f64 + 1.0) * f64::from(CHUNK_SIZE) / me.flow.rate + HAND_OVER_RTT
        } else {
            HAND_OVER_UNKNOWN
        };
        // Each other fetcher that asked for this block: when it would come from it.
        // The holder works from the start of the piece, helpers from the end.
        let mut cancel = Vec::new();
        for &f in &fetchers {
            if f == addr {
                continue;
            }
            let Some(other) = self.peers.get(&f) else {
                continue;
            };
            let asked = other.requests_for_piece(piece);
            let Some(i) = asked.iter().position(|o| *o == chunk.offset) else {
                continue;
            };
            let rank = if f == holder { i } else { asked.len() - 1 - i };
            let rate = other.flow.rate_now(now);
            // A stalled peer may not send again for seconds: any helper is sooner.
            let theirs = if other.flow.stalled(now) {
                f64::INFINITY
            } else if rate > 0.0 {
                (rank as f64 + 1.0) * f64::from(CHUNK_SIZE) / rate
            } else {
                f64::INFINITY
            };
            trace!(piece = piece.get(), off = chunk.offset, rank, ours, theirs, %f, "hand over");
            if theirs <= ours * HAND_OVER_MARGIN {
                // Sooner from them. The holder gets to its earlier blocks sooner still: stop.
                return if f == holder {
                    HandOver::Stop
                } else {
                    HandOver::Skip
                };
            }
            cancel.push(f);
        }
        for f in cancel {
            if let Some(other) = self.peers.get_mut(&f) {
                other.cancel(chunk);
            }
        }
        HandOver::Take
    }
}

/// Where a connection's events go.
pub(crate) type DlTx = tokio::sync::mpsc::UnboundedSender<DlEvent>;

/// Each block's SHA-1, read back from disk; `None` if it can't be read.
fn block_hashes(state: &LiveTorrent, piece: ValidPieceIndex) -> Option<Vec<[u8; 20]>> {
    let ops = state.file_ops();
    let mut buf = vec![0u8; CHUNK_SIZE as usize];
    state
        .lengths
        .iter_chunk_infos(piece)
        .map(|c| {
            let buf = &mut buf[..c.size as usize];
            ops.read_chunk(&c, buf).ok()?;
            Some(crate::meta::sha1::sha1(buf))
        })
        .collect()
}

/// A block of a failed piece: who wrote it, and its SHA-1.
type WrittenBlock = (Option<SocketAddr>, [u8; 20]);

/// The blocks of a failed copy that differ from the good one, with who wrote them.
fn differing_blocks(
    earlier: &[WrittenBlock],
    good: &[[u8; 20]],
) -> Vec<(usize, Option<SocketAddr>)> {
    earlier
        .iter()
        .zip(good)
        .enumerate()
        .filter(|(_, ((_, then), now))| then != *now)
        .map(|(i, ((who, _), _))| (i, *who))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_that_changed_names_its_sender() {
        let starfall: SocketAddr = "10.0.0.1:6881".parse().unwrap();
        let moonforge: SocketAddr = "10.0.0.2:6881".parse().unwrap();
        let earlier = [
            (Some(starfall), [1; 20]),
            (Some(moonforge), [9; 20]),
            (Some(starfall), [3; 20]),
        ];
        let good = [[1; 20], [2; 20], [3; 20]];
        assert_eq!(
            differing_blocks(&earlier, &good),
            vec![(1, Some(moonforge))]
        );
        // Nothing differs: the failure wasn't a peer's.
        assert!(differing_blocks(&earlier[..1], &good[..1]).is_empty());
    }
}
