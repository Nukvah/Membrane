// Derived from librqbit 9.1.0 (Apache-2.0, see bt/LICENSE); changed by Membrane.
// The main logic of rqbit is here - connecting to peers, reading and writing messages
// to them, tracking peer state etc.
//
// ## Architecture
// There are many tasks cooperating to download the torrent. Tasks communicate both with message passing
// and shared memory.
//
// ### Shared locked state
// Shared state is access by almost all actors through RwLocks.
//
// There's one source of truth (TorrentStateLocked) for which chunks we have, need, and what peers are we waiting them from.
//
// Peer states that are important to the outsiders (tasks other than manage_peer) are in a sharded hash-map (DashMap)
//
// ### Tasks (actors)
// Peer adder task:
// - spawns new peers as they become known. It pulls them from a queue. The queue is filled in by DHT and torrent trackers.
//   Also gets updated when peers are reconnecting after errors.
//
// Each peer has one main task "manage_peer". It's composed of 2 futures running as one task through tokio::select:
// - "manage_peer" - this talks to the peer over network and calls callbacks on PeerHandler. The callbacks are not async,
//   and are supposed to finish quickly (apart from writing to disk, which is accounted for as "spawn_blocking").
// - "peer_chunk_requester" - this continuously sends requests for chunks to the peer.
//   it may steal chunks/pieces from other peers.
//
// ## Peer lifecycle
// State transitions:
// - queued (initial state) -> connected
// - connected -> live
// - ANY STATE -> dead (on error)
// - ANY STATE -> not_needed (when we don't need to talk to the peer anymore)
//
// When the peer dies, it's rescheduled with exponential backoff.
//
// > NOTE: deadlock notice:
// > peers and stateLocked are behind 2 different locks.
// > if you lock them in different order, this may deadlock.
// >
// > so don't lock them both at the same time at all, or at the worst lock them in the
// > same order (peers one first, then the global one).

mod membrane_detail;
pub mod peer;
pub mod peers;
pub mod stats;

use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet},
    net::{IpAddr, SocketAddr},
    num::NonZeroU32,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::Context;
use crate::bt::{spawn_utils::spawn_with_cancel, speed_estimator::SpeedEstimator};
use crate::meta::{CHUNK_SIZE, ChunkInfo, Id20, Lengths, ValidPieceIndex};
use parking_lot::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};
use crate::wire::msg::{
    ExtendedHandshake, ExtendedMessage, Handshake, Message, MetadataOut, Piece, Request,
    UtMetadata, UtPex,
};
use tokio::sync::{
    Notify, OwnedSemaphorePermit, Semaphore,
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};
use tokio_util::sync::CancellationToken;
use tracing::{Instrument, debug, debug_span, error, info, trace, warn};

use crate::bt::{
    Error,
    chunk_tracker::{ChunkMarkingResult, ChunkTracker, HaveNeededSelected},
    file_ops::FileOps,
    limits::Traffic,
    peer_connection::{PeerConnectionOptions, WriterRequest},
    peer_wire::{BoxFuture, WireHandler, WirePeer},
    piece_tracker::{AcquireRequest, AcquireResult, PieceTracker},
    session_stats::SessionStats,
    storage::OutsideChange,
    stream_connect::ConnectionKind,
    torrent_state::{peer::Peer, utils::atomic_inc},
    type_aliases::{BF, FilePriorities, FileStorage, PeerHandle},
};
use crate::session::CheckedIncomingConnection;

use self::{
    peer::{
        PeerRx, PeerState, PeerTx, RemoveInflightRequestResult,
        stats::atomic::PeerCountersAtomic as AtomicPeerCounters,
    },
    peers::PeerStates,
    stats::{atomic::AtomicStats, snapshot::StatsSnapshot},
};

use super::{
    ManagedTorrentShared, TorrentMetadata,
    paused::TorrentStatePaused,
    utils::{TimedExistence, timeit},
};

/// The order files are downloaded in. High priority files first (in the
/// order given), then everything else sorted by name, since many torrents list
/// their files in random order.
pub(crate) fn membrane_file_order(
    file_infos: &crate::bt::type_aliases::FileInfos,
    high: &[usize],
) -> (FilePriorities, usize) {
    let mut pri: Vec<usize> = high
        .iter()
        .copied()
        .filter(|&i| i < file_infos.len())
        .collect();
    let mut rest: Vec<usize> = (0..file_infos.len()).filter(|i| !pri.contains(i)).collect();
    rest.sort_unstable_by_key(|id| file_infos.get(*id).map(|fi| fi.relative_filename.as_path()));
    let first = pri.len();
    pri.extend(rest);
    (pri, first)
}

fn make_piece_bitfield(lengths: &Lengths) -> BF {
    BF::from_boxed_slice(vec![0; lengths.piece_bitfield_bytes()].into_boxed_slice())
}

pub(crate) struct TorrentStateLocked {
    // Coordinates piece state: what chunks we have, need, and what pieces are in-flight.
    // If this is None, the torrent was paused, and this live state is useless, and needs to be dropped.
    pub(crate) pieces: Option<PieceTracker>,

    // The sorted file list in which order to download them.
    file_priorities: FilePriorities,
    // How many of them are files to fetch first.
    membrane_first_files: usize,

    // If this is None, then it was already used
    fatal_errors_tx: Option<tokio::sync::oneshot::Sender<anyhow::Error>>,

    unflushed_bitv_bytes: u64,
}

impl TorrentStateLocked {
    pub(crate) fn get_chunks(&self) -> crate::bt::Result<&ChunkTracker> {
        self.pieces
            .as_ref()
            .map(|p| p.chunks())
            .ok_or(Error::ChunkTrackerEmpty)
    }

    pub(crate) fn get_pieces(&self) -> crate::bt::Result<&PieceTracker> {
        self.pieces.as_ref().ok_or(Error::ChunkTrackerEmpty)
    }

    pub(crate) fn get_pieces_mut(&mut self) -> crate::bt::Result<&mut PieceTracker> {
        self.pieces.as_mut().ok_or(Error::ChunkTrackerEmpty)
    }

    fn try_flush_bitv(&mut self, shared: &ManagedTorrentShared, flush_async: bool) {
        if self.unflushed_bitv_bytes == 0 {
            return;
        }
        trace!("trying to flush bitfield");
        if let Some(Err(e)) = self
            .pieces
            .as_mut()
            .map(|pt| pt.flush_have_pieces(flush_async))
        {
            warn!(id=?shared.id, info_hash = ?shared.info_hash, "error flushing bitfield: {e:#}");
        } else {
            trace!("flushed bitfield");
            self.unflushed_bitv_bytes = 0;
        }
    }
}

const FLUSH_BITV_EVERY_BYTES: u64 = 16 * 1024 * 1024;

/// How often to close idle file handles and look for files other programs
/// deleted or changed, and how long a file must go unused before its handle is closed,
/// so seeding doesn't keep files open for good.
const MEMBRANE_FILE_IDLE_CHECK: Duration = Duration::from_secs(10);
const MEMBRANE_FILE_IDLE_CLOSE: Duration = Duration::from_secs(30);

pub enum AddIncomingPeerResult {
    Added,
    AlreadyActive,
    ConcurrencyLimitReached,
}

pub struct TorrentStateLive {
    peers: PeerStates,
    pub(crate) shared: Arc<ManagedTorrentShared>,
    metadata: Arc<TorrentMetadata>,
    _locked: RwLock<TorrentStateLocked>,

    pub(crate) files: FileStorage,

    per_piece_locks: Vec<RwLock<()>>,

    stats: AtomicStats,
    lengths: Lengths,

    // Limits how many active (occupying network resources) peers there are at a moment in time.
    peer_semaphore: Arc<Semaphore>,
    // Same, across all torrents of the session (if the session sets a total limit).
    global_peer_semaphore: Option<Arc<Semaphore>>,

    // Dead peers waiting for their backoff to pass, ordered by when to retry them.
    // One task drains this queue, instead of one sleeping task per dead peer
    // (real swarms have thousands of unreachable peers, and each task cost ~2.5 KB).
    reconnect_queue: Mutex<BinaryHeap<Reverse<(Instant, SocketAddr)>>>,
    reconnect_notify: Notify,

    // The queue for peer manager to connect to them.
    peer_queue_tx: UnboundedSender<SocketAddr>,

    finished_notify: Notify,
    new_pieces_notify: Notify,

    /// Pieces that failed their hash check, per address of the peer that sent them; at
    /// [`BAD_DATA_BAN`] we take no more connections from that address.
    bad_data: Mutex<HashMap<IpAddr, u8>>,

    down_speed_estimator: SpeedEstimator,
    up_speed_estimator: SpeedEstimator,
    cancellation_token: CancellationToken,

    session_stats: Arc<SessionStats>,

    have_broadcast_tx: tokio::sync::broadcast::Sender<ValidPieceIndex>,

    ratelimit_upload_tx: tokio::sync::mpsc::UnboundedSender<(
        PeerHandle,
        tokio::sync::mpsc::UnboundedSender<WriterRequest>,
        ChunkInfo,
    )>,
    // Decides who we upload to (crate::bt::choke). Rounds run in task_choker.
    membrane_choker: parking_lot::Mutex<Box<dyn crate::bt::choke::Choker>>,
    membrane_choke_notify: Notify,

    // The torrent's own traffic is `shared.membrane.traffic`; this is the
    // session's, kept here so the hot paths don't upgrade a weak pointer per block.
    session_traffic: Option<Arc<dyn Traffic>>,
}

/// Held for as long as a peer connection lives.
pub(crate) struct PeerPermit {
    _torrent: OwnedSemaphorePermit,
    _global: Option<OwnedSemaphorePermit>,
}

impl TorrentStateLive {
    fn max_request_window(&self) -> usize {
        self.shared
            .options
            .peer_max_request_window
            .unwrap_or(DEFAULT_PEER_REQUEST_WINDOW)
            .max(1)
    }

    pub(crate) fn new(
        paused: TorrentStatePaused,
        fatal_errors_tx: tokio::sync::oneshot::Sender<anyhow::Error>,
        cancellation_token: CancellationToken,
    ) -> anyhow::Result<Arc<Self>> {
        let (peer_queue_tx, peer_queue_rx) = unbounded_channel();
        let session = paused
            .shared
            .session
            .upgrade()
            .context("session is dead, cannot start torrent")?;
        let session_stats = session.stats.clone();
        let down_speed_estimator = SpeedEstimator::default();
        let up_speed_estimator = SpeedEstimator::default();

        let have_bytes = paused.chunk_tracker.get_hns().have_bytes;
        let lengths = *paused.chunk_tracker.get_lengths();

        // Files marked high priority first, then the rest by name.
        let (file_priorities, membrane_first_files) = membrane_file_order(
            &paused.metadata.file_infos,
            &paused.shared.membrane.high_priority_files(),
        );

        let (have_broadcast_tx, _) = tokio::sync::broadcast::channel(128);

        let (ratelimit_upload_tx, ratelimit_upload_rx) = tokio::sync::mpsc::unbounded_channel::<(
            PeerHandle,
            tokio::sync::mpsc::UnboundedSender<WriterRequest>,
            ChunkInfo,
        )>();
        let session_traffic = paused.shared.session.upgrade().map(|s| s.traffic.clone());
        let picker = paused.shared.membrane.picker.create(lengths.total_pieces());
        let availability = picker.availability();

        let state = Arc::new(TorrentStateLive {
            shared: paused.shared.clone(),
            metadata: paused.metadata.clone(),
            peers: PeerStates {
                session_stats: session_stats.peers.clone(),
                stats: Default::default(),
                states: Default::default(),
                live_outgoing_peers: Default::default(),
                availability: Some(availability),
            },
            _locked: RwLock::new(TorrentStateLocked {
                pieces: Some(PieceTracker::new(paused.chunk_tracker, picker)),
                file_priorities,
                membrane_first_files,
                fatal_errors_tx: Some(fatal_errors_tx),
                unflushed_bitv_bytes: 0,
            }),
            files: paused.files,
            stats: AtomicStats {
                have_bytes: AtomicU64::new(have_bytes),
                ..Default::default()
            },
            lengths,
            peer_semaphore: Arc::new(Semaphore::new(
                paused.shared.options.peer_limit.unwrap_or(128),
            )),
            global_peer_semaphore: session.global_peer_semaphore.clone(),
            reconnect_queue: Mutex::new(BinaryHeap::new()),
            reconnect_notify: Notify::new(),
            new_pieces_notify: Notify::new(),
            bad_data: Mutex::new(HashMap::new()),
            peer_queue_tx,
            finished_notify: Notify::new(),
            down_speed_estimator,
            up_speed_estimator,
            cancellation_token,
            have_broadcast_tx,
            session_stats,
            per_piece_locks: (0..lengths.total_pieces())
                .map(|_| RwLock::new(()))
                .collect(),
            ratelimit_upload_tx,
            session_traffic,
            membrane_choker: parking_lot::Mutex::new(paused.shared.membrane.choker.create()),
            membrane_choke_notify: Notify::new(),
        });

        state.spawn(
            debug_span!(parent: state.shared.span.clone(), "choker"),
            format!("[{}]choker", state.shared.id),
            state.clone().membrane_task_choker(),
        );

        state.spawn(
            debug_span!(parent: state.shared.span.clone(), "speed_estimator_updater"),
            format!("[{}]speed_estimator_updater", state.shared.id),
            {
                let state = Arc::downgrade(&state);
                async move {
                    loop {
                        let state = match state.upgrade() {
                            Some(state) => state,
                            None => return Ok(()),
                        };
                        let now = Instant::now();
                        let stats = state.stats_snapshot();
                        let fetched = stats.fetched_bytes;
                        let remaining = state
                            .lock_read("get_remaining_bytes")
                            .get_chunks()?
                            .get_remaining_bytes();
                        state
                            .down_speed_estimator
                            .add_snapshot(fetched, Some(remaining), now);
                        state
                            .up_speed_estimator
                            .add_snapshot(stats.uploaded_bytes, None, now);
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            },
        );

        state.spawn(
            debug_span!(parent: state.shared.span.clone(), "file_handle_closer"),
            format!("[{}]file_handle_closer", state.shared.id),
            {
                let state = Arc::downgrade(&state);
                async move {
                    loop {
                        tokio::time::sleep(MEMBRANE_FILE_IDLE_CHECK).await;
                        let Some(state) = state.upgrade() else {
                            return Ok(());
                        };
                        state
                            .files
                            .release_idle_file_handles(MEMBRANE_FILE_IDLE_CLOSE);
                        if let Err(e) = state.files.check_files_unchanged() {
                            let _ = state.on_fatal_error(e);
                            return Ok(());
                        }
                    }
                }
            },
        );

        state.spawn(
            debug_span!(parent: state.shared.span.clone(), "peer_adder"),
            format!("[{}]peer_adder", state.shared.id),
            state.clone().task_peer_adder(peer_queue_rx),
        );

        state.spawn(
            debug_span!(parent: state.shared.span.clone(), "reconnect_scheduler"),
            format!("[{}]reconnect_scheduler", state.shared.id),
            state.clone().task_reconnect_scheduler(),
        );

        state.spawn(
            debug_span!(parent: state.shared.span.clone(), "upload_scheduler"),
            format!("[{}]upload_scheduler", state.shared.id),
            state.clone().task_upload_scheduler(ratelimit_upload_rx),
        );
        Ok(state)
    }

    #[track_caller]
    pub(crate) fn spawn(
        &self,
        span: tracing::Span,
        name: impl Into<Cow<'static, str>>,
        fut: impl std::future::Future<Output = crate::bt::Result<()>> + Send + 'static,
    ) {
        spawn_with_cancel(span, name, self.cancellation_token.clone(), fut);
    }

    pub fn down_speed_estimator(&self) -> &SpeedEstimator {
        &self.down_speed_estimator
    }

    pub fn up_speed_estimator(&self) -> &SpeedEstimator {
        &self.up_speed_estimator
    }

    pub(crate) fn add_incoming_peer(
        self: &Arc<Self>,
        checked_peer: CheckedIncomingConnection,
    ) -> anyhow::Result<AddIncomingPeerResult> {
        use dashmap::mapref::entry::Entry;
        if self.is_banned(checked_peer.addr.ip()) {
            anyhow::bail!("{} sent bad data before, not taking it", checked_peer.addr);
        }
        let (tx, rx) = unbounded_channel();
        let permit = match self.try_acquire_peer_permit() {
            Some(permit) => permit,
            None => {
                debug!("limit of live peers reached, dropping incoming peer");
                self.peers.with_peer(checked_peer.addr, |p| {
                    atomic_inc(&p.stats.counters.incoming_connections);
                });
                return Ok(AddIncomingPeerResult::ConcurrencyLimitReached);
            }
        };

        let counters = match self.peers.states.entry(checked_peer.addr) {
            Entry::Occupied(mut occ) => {
                let peer = occ.get_mut();
                if let Err(e) = peer.incoming_connection(
                    checked_peer.accepted.handshake.peer_id,
                    tx.clone(),
                    &self.peers,
                    checked_peer.kind,
                ) {
                    match e {
                        peer::IncomingConnectionResult::AlreadyActive => {
                            debug!(
                                addr = %checked_peer.addr,
                                kind = %checked_peer.kind,
                                "peer already active, ignoring incoming connection"
                            );
                            return Ok(AddIncomingPeerResult::AlreadyActive);
                        }
                    }
                }
                peer.stats.counters.clone()
            }
            Entry::Vacant(vac) => {
                atomic_inc(&self.peers.stats.seen);
                let peer = Peer::new_live_for_incoming_connection(
                    *vac.key(),
                    checked_peer.accepted.handshake.peer_id,
                    tx.clone(),
                    &self.peers,
                    checked_peer.kind,
                );
                let counters = peer.stats.counters.clone();
                vac.insert(peer);
                counters
            }
        };
        atomic_inc(&counters.incoming_connections);

        self.spawn(
            debug_span!(
                parent: self.shared.span.clone(),
                "manage_incoming_peer",
                addr = %checked_peer.addr
            ),
            format!(
                "[{}][addr={}]manage_incoming_peer",
                self.shared.id, checked_peer.addr
            ),
            self.clone()
                .task_manage_incoming_peer(checked_peer, counters, tx, rx, permit),
        );
        Ok(AddIncomingPeerResult::Added)
    }

    /// A full choke round every 10 s, and a round that only unchokes whenever a
    /// peer becomes interested.
    async fn membrane_task_choker(self: Arc<Self>) -> crate::bt::Result<()> {
        const ROUND: Duration = Duration::from_secs(10);
        let mut next_full = tokio::time::Instant::now();
        loop {
            let full = tokio::select! {
                _ = tokio::time::sleep_until(next_full) => true,
                _ = self.membrane_choke_notify.notified() => false,
            };
            if full {
                next_full = tokio::time::Instant::now() + ROUND;
            }
            self.membrane_choke_round(full);
        }
    }

    fn membrane_choke_round(&self, full: bool) {
        use crate::bt::choke::{ChokePeer, ChokeRound};
        let peers: Vec<ChokePeer> = self
            .peers
            .states
            .iter()
            .filter_map(|e| {
                let p = e.value();
                let l = p.get_live()?;
                Some(ChokePeer {
                    addr: p.addr,
                    interested: l.peer_interested,
                    unchoked: !l.am_choking,
                    downloaded: p.stats.counters.fetched_bytes.load(Ordering::Relaxed),
                    uploaded: p.stats.counters.uploaded_bytes.load(Ordering::Relaxed),
                })
            })
            .collect();
        let full_now = self.peer_semaphore.available_permits() == 0
            || self
                .global_peer_semaphore
                .as_ref()
                .is_some_and(|s| s.available_permits() == 0);
        let round = ChokeRound {
            now: Instant::now(),
            full,
            seeding: self.is_finished(),
            crowded: full_now && self.peers.stats.queued.load(Ordering::Relaxed) > 0,
        };
        let decision = self.membrane_choker.lock().round(round, &peers);
        if let Some(addr) = decision.drop {
            debug!(
                ?addr,
                "dropping a peer that gives and takes nothing, to make room"
            );
            self.peers.with_live(addr, |l| {
                let _ = l.tx.send(WriterRequest::Disconnect(Ok(())));
            });
        }
        let unchoke: HashSet<SocketAddr> = decision.unchoke.into_iter().collect();
        for p in peers {
            let want = unchoke.contains(&p.addr);
            if want == p.unchoked {
                continue;
            }
            self.peers.with_live_mut(p.addr, "choke round", |l| {
                l.am_choking = !want;
                let msg = if want {
                    Message::Unchoke
                } else {
                    Message::Choke
                };
                let _ = l.tx.send(WriterRequest::Message(msg));
            });
        }
    }

    async fn task_upload_scheduler(
        self: Arc<Self>,
        mut rx: tokio::sync::mpsc::UnboundedReceiver<(
            PeerHandle,
            tokio::sync::mpsc::UnboundedSender<WriterRequest>,
            ChunkInfo,
        )>,
    ) -> crate::bt::Result<()> {
        while let Some((addr, tx, ci)) = rx.recv().await {
            let len = NonZeroU32::new(ci.size).unwrap();
            tokio::select! {
                _ = tx.closed() => {
                    continue;
                }
                _ = self.shared.membrane.traffic.upload(len) => {}
            };
            if let Some(session) = &self.session_traffic {
                tokio::select! {
                    _ = tx.closed() => {
                        continue;
                    }
                    _ = session.upload(len) => {}
                }
            }
            // Choked while it waited for its turn: its requests are dropped,
            // or rejected with the fast extension.
            match self.peers.with_live(addr, |l| (l.am_choking, l.fast)) {
                None | Some((true, false)) => continue,
                Some((true, true)) => {
                    let reject = Request::new(ci.piece_index.get(), ci.offset, ci.size);
                    let _ = tx.send(WriterRequest::Message(Message::Reject(reject)));
                    continue;
                }
                Some((false, _)) => {}
            }
            let _ = tx.send(WriterRequest::ReadChunkRequest(ci));
        }
        Ok(())
    }

    async fn task_manage_incoming_peer(
        self: Arc<Self>,
        checked_peer: CheckedIncomingConnection,
        counters: Arc<AtomicPeerCounters>,
        tx: PeerTx,
        rx: PeerRx,
        permit: PeerPermit,
    ) -> crate::bt::Result<()> {
        let handler = PeerHandler {
            addr: checked_peer.addr,
            incoming: true,
            on_bitfield_notify: Default::default(),
            flow_control: Mutex::new(PeerFlowControl::new(self.max_request_window())),
            state: self.clone(),
            tx,
            counters,
            first_message_received: AtomicBool::new(false),
            cancel_token: self.cancellation_token.child_token(),
            client_name_and_version: self.shared.client_name_and_version().to_owned(),
        };
        let _token_guard = handler.cancel_token.clone().drop_guard();
        let options = PeerConnectionOptions {
            connect_timeout: self.shared.options.peer_connect_timeout,
            read_write_timeout: self.shared.options.peer_read_write_timeout,
            ..Default::default()
        };
        let peer = WirePeer {
            addr: checked_peer.addr,
            info_hash: self.shared.info_hash,
            peer_id: self.shared.peer_id,
            options,
        };
        let handler_ref = &&handler;
        let requester = handler.task_peer_chunk_requester();

        let res = tokio::select! {
            r = requester => {r}
            r = self.shared.membrane.wire.incoming(
                peer,
                handler_ref,
                checked_peer.kind,
                checked_peer.accepted,
                rx,
                self.have_broadcast_tx.subscribe()
            ) => {r}
        };

        match res {
            // We disconnected the peer ourselves as we don't need it
            Ok(()) => {
                handler.on_peer_died(None)?;
            }
            Err(e) => {
                debug!("error managing peer: {:#}", e);
                handler.on_peer_died(Some(e))?;
            }
        };
        drop(permit);
        Ok(())
    }

    async fn task_manage_outgoing_peer(
        self: Arc<Self>,
        addr: SocketAddr,
        permit: PeerPermit,
    ) -> crate::bt::Result<()> {
        let state = self;
        let Some((rx, tx)) = state.peers.mark_peer_connecting(addr)? else {
            // It connected to us while it waited in the queue.
            debug!(?addr, "peer already connected, not dialing it");
            return Ok(());
        };
        let counters = state
            .peers
            .with_peer(addr, |p| p.stats.counters.clone())
            .ok_or(Error::BugPeerNotFound)?;

        let handler = PeerHandler {
            addr,
            incoming: false,
            on_bitfield_notify: Default::default(),
            flow_control: Mutex::new(PeerFlowControl::new(state.max_request_window())),
            state: state.clone(),
            tx,
            counters,
            first_message_received: AtomicBool::new(false),
            cancel_token: state.cancellation_token.child_token(),
            client_name_and_version: state.shared.client_name_and_version().to_owned(),
        };
        let _token_guard = handler.cancel_token.clone().drop_guard();

        let options = PeerConnectionOptions {
            connect_timeout: state.shared.options.peer_connect_timeout,
            read_write_timeout: state.shared.options.peer_read_write_timeout,
            ..Default::default()
        };
        let peer = WirePeer {
            addr,
            info_hash: state.shared.info_hash,
            peer_id: state.shared.peer_id,
            options,
        };
        let handler_ref = &&handler;
        let requester = handler
            .task_peer_chunk_requester()
            .instrument(debug_span!("chunk_requester"));
        let conn_manager = state
            .shared
            .membrane
            .wire
            .outgoing(
                peer,
                handler_ref,
                &*state.shared.connector,
                rx,
                state.have_broadcast_tx.subscribe(),
            )
            .instrument(debug_span!("peer_connection"));

        handler
            .counters
            .outgoing_connection_attempts
            .fetch_add(1, Ordering::Relaxed);
        let res = tokio::select! {
            r = requester => {r}
            r = conn_manager => {r}
        };

        match res {
            // We disconnected the peer ourselves as we don't need it
            Ok(()) => {
                handler.on_peer_died(None)?;
            }
            Err(e) => {
                debug!("error managing peer: {:#}", e);
                handler.on_peer_died(Some(e))?;
            }
        }
        drop(permit);
        Ok(())
    }

    /// A slot for one more live peer, within both the torrent's and the session's limit.
    fn try_acquire_peer_permit(&self) -> Option<PeerPermit> {
        let torrent = self.peer_semaphore.clone().try_acquire_owned().ok()?;
        let global = match &self.global_peer_semaphore {
            Some(g) => Some(g.clone().try_acquire_owned().ok()?),
            None => None,
        };
        Some(PeerPermit {
            _torrent: torrent,
            _global: global,
        })
    }

    async fn acquire_peer_permit(&self) -> crate::bt::Result<PeerPermit> {
        let torrent = self.peer_semaphore.clone().acquire_owned().await?;
        let global = match &self.global_peer_semaphore {
            Some(g) => Some(g.clone().acquire_owned().await?),
            None => None,
        };
        Ok(PeerPermit {
            _torrent: torrent,
            _global: global,
        })
    }

    fn schedule_reconnect(&self, addr: SocketAddr, after: Duration) {
        self.reconnect_queue
            .lock()
            .push(Reverse((Instant::now() + after, addr)));
        self.reconnect_notify.notify_one();
    }

    /// Moves dead peers back to the connect queue once their backoff has passed.
    async fn task_reconnect_scheduler(self: Arc<Self>) -> crate::bt::Result<()> {
        loop {
            let next = self
                .reconnect_queue
                .lock()
                .peek()
                .map(|Reverse((at, _))| *at);
            match next {
                None => self.reconnect_notify.notified().await,
                Some(at) => {
                    tokio::select! {
                        _ = tokio::time::sleep_until(tokio::time::Instant::from_std(at)) => {}
                        _ = self.reconnect_notify.notified() => continue,
                    }
                }
            }

            let now = Instant::now();
            loop {
                let addr = {
                    let mut q = self.reconnect_queue.lock();
                    match q.peek() {
                        Some(Reverse((at, _))) if *at <= now => q.pop().map(|Reverse((_, a))| a),
                        _ => None,
                    }
                };
                let Some(handle) = addr else { break };
                let should_requeue = self
                    .peers
                    .with_peer_mut(handle, "dead_to_queued", |peer| match peer.get_state() {
                        PeerState::Dead => {
                            peer.set_state(PeerState::Queued, &self.peers);
                            true
                        }
                        // Peer reconnected (e.g. via incoming connection) while we were
                        // waiting, or isn't needed any more.
                        PeerState::Live(_)
                        | PeerState::Connecting(_)
                        | PeerState::Queued
                        | PeerState::NotNeeded => false,
                    })
                    .unwrap_or(false);
                if should_requeue {
                    self.peer_queue_tx
                        .send(handle)
                        .ok()
                        .ok_or(Error::TorrentIsNotLive)?;
                }
            }
        }
    }

    async fn task_peer_adder(
        self: Arc<Self>,
        mut peer_queue_rx: UnboundedReceiver<SocketAddr>,
    ) -> crate::bt::Result<()> {
        let state = self;
        loop {
            let addr = peer_queue_rx.recv().await.ok_or(Error::TorrentIsNotLive)?;
            let session = state
                .shared
                .session
                .upgrade()
                .ok_or(Error::SessionDestroyed)?;

            if session.ipv4_only && addr.is_ipv6() {
                debug!(?addr, "skipping ipv6 peer (ipv4_only=true)");
                continue;
            }

            if addr.port() == 0 {
                debug!(?addr, "skipping peer with port 0");
                continue;
            }

            if state.is_banned(addr.ip()) {
                debug!(?addr, "skipping peer that sent bad data");
                continue;
            }

            let permit = state.acquire_peer_permit().await?;
            state.spawn(
                debug_span!(parent: state.shared.span.clone(), "manage_peer", peer = ?addr),
                format!("[{}][addr={addr}]manage_peer", state.shared.id),
                state.clone().task_manage_outgoing_peer(addr, permit),
            );
        }
    }

    pub fn torrent(&self) -> &ManagedTorrentShared {
        &self.shared
    }

    pub fn info(&self) -> &crate::meta::TorrentInfo {
        &self.metadata.info
    }
    pub fn info_hash(&self) -> Id20 {
        self.shared.info_hash
    }
    pub fn peer_id(&self) -> Id20 {
        self.shared.peer_id
    }
    pub(crate) fn file_ops(&self) -> FileOps<'_> {
        FileOps::new(&self.metadata.info, &*self.files, &self.metadata.file_infos)
    }

    pub(crate) fn lock_read(
        &self,
        reason: &'static str,
    ) -> TimedExistence<RwLockReadGuard<'_, TorrentStateLocked>> {
        TimedExistence::new(timeit(reason, || self._locked.read()), reason)
    }
    pub(crate) fn lock_write(
        &self,
        reason: &'static str,
    ) -> TimedExistence<RwLockWriteGuard<'_, TorrentStateLocked>> {
        TimedExistence::new(timeit(reason, || self._locked.write()), reason)
    }

    fn set_peer_live(&self, handle: PeerHandle, h: Handshake, connection_kind: ConnectionKind) {
        self.peers.with_peer_mut(handle, "set_peer_live", |p| {
            p.connecting_to_live(h.peer_id, &self.peers, connection_kind);
            // Our wire always offers the fast extension, so it is on when the
            // peer offers it too.
            if let Some(l) = p.get_live_mut() {
                l.fast = h.supports_fast();
            }
        });
    }

    pub fn get_uploaded_bytes(&self) -> u64 {
        self.stats.uploaded_bytes.load(Ordering::Relaxed)
    }

    pub fn get_approx_have_bytes(&self) -> u64 {
        self.stats.have_bytes.load(Ordering::Relaxed)
    }

    pub fn get_hns(&self) -> Option<HaveNeededSelected> {
        self.lock_read("get_hns")
            .get_chunks()
            .ok()
            .map(|c| *c.get_hns())
    }

    fn transmit_haves(&self, index: ValidPieceIndex) {
        let _ = self.have_broadcast_tx.send(index);
    }

    /// A peer at this address sent us pieces that failed their hash check too often.
    fn is_banned(&self, ip: IpAddr) -> bool {
        self.bad_data
            .lock()
            .get(&ip)
            .is_some_and(|n| *n >= BAD_DATA_BAN)
    }

    fn on_bad_piece_from(&self, ip: IpAddr) {
        let mut g = self.bad_data.lock();
        let n = g.entry(ip).or_default();
        *n = n.saturating_add(1);
    }

    pub(crate) fn add_peer_if_not_seen(
        &self,
        addr: SocketAddr,
        source: crate::bt::membrane::PeerSource,
    ) -> crate::bt::Result<bool> {
        if self.is_banned(addr.ip()) {
            return Ok(false);
        }
        match self.peers.add_if_not_seen(addr, source) {
            Some(handle) => handle,
            None => return Ok(false),
        };

        self.peer_queue_tx
            .send(addr)
            .ok()
            .ok_or(Error::TorrentIsNotLive)?;
        Ok(true)
    }

    pub fn stats_snapshot(&self) -> StatsSnapshot {
        use Ordering::*;
        let downloaded_bytes = self.stats.downloaded_and_checked_bytes.load(Relaxed);
        StatsSnapshot {
            downloaded_and_checked_bytes: downloaded_bytes,
            downloaded_and_checked_pieces: self.stats.downloaded_and_checked_pieces.load(Relaxed),
            fetched_bytes: self.stats.fetched_bytes.load(Relaxed),
            uploaded_bytes: self.stats.uploaded_bytes.load(Relaxed),
            total_piece_download_ms: self.stats.total_piece_download_ms.load(Relaxed),
            peer_stats: self.peers.stats(),
        }
    }

    pub async fn wait_until_completed(&self) {
        if self.is_finished() {
            return;
        }
        self.finished_notify.notified().await;
    }

    /// Write the finished-pieces bitfield to disk (before quitting).
    pub(crate) fn flush_bitv(&self) {
        self.lock_write("flush_bitv")
            .try_flush_bitv(&self.shared, false);
    }

    pub fn pause(&self) -> anyhow::Result<TorrentStatePaused> {
        self.cancellation_token.cancel();

        let mut g = self.lock_write("pause");

        // It should be impossible to make a fatal error after pausing.
        g.fatal_errors_tx.take();

        // Save the finished-pieces bitfield now. Otherwise up to
        // FLUSH_BITV_EVERY_BYTES of progress is forgotten if the app quits while paused.
        g.try_flush_bitv(&self.shared, false);

        let piece_tracker = g
            .pieces
            .take()
            .context("bug: pausing already paused torrent")?;
        // into_chunks() will requeue any in-flight pieces
        let chunk_tracker = piece_tracker.into_chunks();

        let files = self.files.take()?;
        // A paused torrent holds no files open, so other programs can open,
        // move or delete them. They are reopened when the torrent next needs them.
        files.release_file_handles(None);

        Ok(TorrentStatePaused {
            shared: self.shared.clone(),
            metadata: self.metadata.clone(),
            files,
            chunk_tracker,
        })
    }

    fn on_fatal_error(&self, e: anyhow::Error) -> anyhow::Result<()> {
        let mut g = self.lock_write("fatal_error");
        let tx = g
            .fatal_errors_tx
            .take()
            .context("fatal_errors_tx already taken")?;
        let res = anyhow::anyhow!("fatal error: {:?}", e);
        if tx.send(e).is_err() {
            warn!(id=self.shared.id, info_hash=?self.shared.info_hash, "there's nowhere to send fatal error, receiver is dead");
        }
        Err(res)
    }

    pub(crate) fn update_only_files(&self, only_files: &HashSet<usize>) -> anyhow::Result<()> {
        let hns = self
            .lock_write("update_only_files")
            .get_pieces_mut()?
            .update_only_files(&self.metadata.file_infos, only_files)?;
        // With the state lock released. A dying peer holds its shard of the peer table
        // while it asks whether the torrent is finished (on_peer_died), so touching the
        // table under the state lock is the reverse order, and the two deadlock.
        if !hns.finished() {
            self.reconnect_all_not_needed_peers();
        }
        Ok(())
    }

    // If we have all selected pieces but not necessarily all pieces.
    pub(crate) fn is_finished(&self) -> bool {
        self.get_hns().map(|h| h.finished()).unwrap_or_default()
    }

    fn on_piece_completed(&self, id: ValidPieceIndex) -> anyhow::Result<()> {
        if let Err(e) = self.files.on_piece_completed(id) {
            debug!(?id, "file storage errored in on_piece_completed(): {e:#}");
        }
        let mut g = self.lock_write("on_piece_completed");
        let locked = &mut **g;
        let pieces = locked.get_pieces_mut()?;

        // if we have all the pieces of the file, reopen it read only
        for (idx, file_info) in self
            .metadata
            .file_infos
            .iter()
            .enumerate()
            .skip_while(|(_, fi)| !fi.piece_range.contains(&id.get()))
            .take_while(|(_, fi)| fi.piece_range.contains(&id.get()))
        {
            let remaining = pieces.update_file_have_on_piece_completed(id, idx, file_info);
            // Close the finished file's write handle; reads (seeding) reopen
            // it read-only, which other programs can open alongside.
            if remaining == 0 {
                self.files.release_file_handles(Some(idx));
            }
        }

        locked.unflushed_bitv_bytes += self.metadata.lengths().piece_length(id) as u64;
        if locked.unflushed_bitv_bytes >= FLUSH_BITV_EVERY_BYTES {
            locked.try_flush_bitv(&self.shared, true)
        }

        let chunks = locked.get_chunks()?;
        if chunks.is_finished() {
            if chunks.get_selected_pieces()[id.get_usize()] {
                locked.try_flush_bitv(&self.shared, false);
                info!(id=self.shared.id, info_hash=?self.shared.info_hash, "torrent finished downloading");
            }
            self.finished_notify.notify_waiters();

            // prevent deadlocks.
            drop(g);
            // There is not point being connected to peers that have all the torrent, when
            // we don't need anything from them, and they don't need anything from us.
            self.disconnect_all_peers_that_have_full_torrent();
        }
        Ok(())
    }

    fn disconnect_all_peers_that_have_full_torrent(&self) {
        for mut pe in self.peers.states.iter_mut() {
            if let PeerState::Live(l) = pe.value().get_state()
                && l.has_full_torrent(self.lengths.total_pieces() as usize)
            {
                let prev = pe.value_mut().set_not_needed(&self.peers);
                let _ = prev
                    .take_live_no_counters()
                    .unwrap()
                    .tx
                    .send(WriterRequest::Disconnect(Ok(())));
            }
        }
    }

    pub(crate) fn reconnect_all_not_needed_peers(&self) {
        self.peers
            .states
            .iter_mut()
            .filter_map(|mut p| p.value_mut().reconnect_not_needed_peer(&self.peers))
            .map(|socket_addr| self.peer_queue_tx.send(socket_addr))
            .take_while(|r| r.is_ok())
            .last();
    }
}

// What peer exchange tells other peers (see crate::bt::exchange).
impl crate::bt::exchange::LivePeers for TorrentStateLive {
    fn live_peers(&self, out: &mut HashSet<SocketAddr>) {
        out.clear();
        out.extend(self.peers.live_outgoing_peers.read().iter().copied());
    }
}

const DEFAULT_PEER_REQUEST_WINDOW: usize = 500;

/// What the chunk requester found when it went to ask for a block.
enum AddRequest {
    /// The block is now in flight with this peer: send the request.
    Added,
    /// The piece went to another peer or back to the queue meanwhile.
    NotOurs,
    /// Written already (a piece taken over, or resumed after a pause).
    Written,
    AlreadyRequested,
}

/// How long a peer with nothing to fetch waits before looking for a slow piece to take over.
/// Pieces failing their hash check after which a peer's address is shut out. More than one,
/// as a piece taken over from another peer mixes blocks from both.
const BAD_DATA_BAN: u8 = 2;

const RETRY_TAKE_OVER: Duration = Duration::from_millis(250);
/// A helper that found nothing to take over looks again this soon.
const HELP_RETRY: Duration = Duration::from_millis(50);

/// How many seconds of a peer's speed we keep asked for: enough to cover the round trip
/// and keep the line full, little enough that a slow peer doesn't sit on pieces that faster
/// peers could have fetched (libtorrent keeps 3 s).
const REQUEST_QUEUE_SECS: f64 = 2.0;
/// A helper's guess at its round trip, on top of its queue, when judging a hand-over.
const HAND_OVER_RTT: f64 = 0.05;
/// A block moves to a helper only if it would come at least this many times sooner from it:
/// between peers of about the same speed it would move back and forth.
const HAND_OVER_MARGIN: f64 = 2.0;
/// A helper whose speed isn't known yet counts as getting a block this long from now.
const HAND_OVER_UNKNOWN: f64 = 0.5;

enum HandOver {
    /// Ask for the block.
    Take,
    /// Already coming from elsewhere.
    Skip,
    /// The holder gets this block, and the ones before it, sooner.
    Stop,
}
/// Requests a peer gets before we know its speed, and at least after.
const START_REQUEST_WINDOW: usize = 16;
const MIN_REQUEST_WINDOW: usize = 4;

struct PeerFlowControl {
    i_am_choked: bool,
    /// The most requests we keep asked for: ours, or the peer's (reqq) if lower.
    max_window: usize,
    request_window: usize,
    /// Bytes a second this peer sends us, measured while it had requests.
    rate: f64,
    measure_start: Instant,
    measure_bytes: u64,
    last_block: Instant,
}

impl PeerFlowControl {
    fn new(max_request_window: usize) -> Self {
        let now = Instant::now();
        Self {
            i_am_choked: true,
            max_window: max_request_window,
            request_window: START_REQUEST_WINDOW.min(max_request_window),
            rate: 0.0,
            measure_start: now,
            measure_bytes: 0,
            last_block: now,
        }
    }

    /// A block came: updates the speed and the window. True if the window grew.
    fn on_block(&mut self, len: u32) -> bool {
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
            return false;
        }
        let rate = self.measure_bytes as f64 / secs;
        self.rate = if self.rate == 0.0 {
            rate
        } else {
            0.6 * self.rate + 0.4 * rate
        };
        self.measure_start = now;
        self.measure_bytes = 0;
        let old = self.request_window;
        // A float-to-int `as` saturates, and the clamp bounds it anyway.
        #[allow(clippy::cast_possible_truncation)]
        let wanted = (self.rate * REQUEST_QUEUE_SECS / 16384.0).ceil() as usize;
        self.request_window = wanted
            .clamp(MIN_REQUEST_WINDOW, self.max_window.max(MIN_REQUEST_WINDOW));
        self.request_window > old
    }
}

// All peer state that would never be used by other actors should pe put here.
// This state tracks a live peer.
struct PeerHandler {
    state: Arc<TorrentStateLive>,
    counters: Arc<AtomicPeerCounters>,
    // Semantically, we don't need a lock here, as this is only requested from
    // one future (requester + manage_peer).
    //
    // However as PeerConnectionHandler takes &self everywhere, we need shared mutability.
    // RefCell would do, but tokio is unhappy when we use it.
    flow_control: Mutex<PeerFlowControl>,

    // This is used to unpause chunk requester once the bitfield
    // is received.
    on_bitfield_notify: Notify,

    addr: SocketAddr,
    incoming: bool,
    tx: PeerTx,

    first_message_received: AtomicBool,

    cancel_token: CancellationToken,

    client_name_and_version: String,
}

impl WireHandler for &'_ PeerHandler {
    fn on_connected(&self, connection_time: Duration) {
        self.counters
            .outgoing_connections
            .fetch_add(1, Ordering::Relaxed);
        #[allow(clippy::cast_possible_truncation)]
        self.counters
            .total_time_connecting_ms
            .fetch_add(connection_time.as_millis() as u64, Ordering::Relaxed);
    }

    fn on_received_message<'a>(
        &'a self,
        message: Message<'a>,
    ) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            // The first message must be "bitfield", but if it's not sent,
            // assume the bitfield is all zeroes and was sent.
            if !matches!(
                &message,
                Message::Bitfield(..) | Message::HaveAll | Message::HaveNone
            ) && !self.first_message_received.swap(true, Ordering::Relaxed)
            {
                self.on_bitfield_notify.notify_waiters();
            }

            match message {
                Message::Request(request) => {
                    self.on_download_request(request)
                        .context("on_download_request")?;
                }
                Message::Bitfield(b) => self
                    .on_bitfield(b)
                    .context("on_bitfield")?,
                // The fast extension (BEP 6).
                Message::HaveAll => self.on_have_all_or_none(true),
                Message::HaveNone => self.on_have_all_or_none(false),
                Message::Reject(request) => self.on_reject(request).context("on_reject")?,
                Message::Suggest(_) | Message::AllowedFast(_) => {
                    trace!("ignoring {message:?}: we pick pieces ourselves");
                }
                Message::Choke => self.on_i_am_choked(),
                Message::Unchoke => self.on_i_am_unchoked(),
                Message::Interested => self.on_peer_interested(),
                Message::Piece(piece) => {
                    // Count every block that arrives and pace it (see limits.rs).
                    if let Some(len) = u32::try_from(piece.len()).ok().and_then(NonZeroU32::new) {
                        self.state.shared.membrane.traffic.arrived(len).await;
                        if let Some(session) = &self.state.session_traffic {
                            session.arrived(len).await;
                        }
                    }
                    self.on_received_piece(piece)
                        .await
                        .context("on_received_piece")?
                }
                Message::KeepAlive => {
                    trace!("keepalive received");
                }
                Message::Have(h) => self.on_have(h),
                Message::NotInterested => {
                    // Frees its upload slot (see crate::bt::choke).
                    self.state.peers.mark_peer_interested(self.addr, false);
                }
                Message::Cancel(_) => {
                    trace!("received \"cancel\", but we don't process it yet")
                }
                Message::Extended(ExtendedMessage::UtMetadata(UtMetadata::Request(
                    metadata_piece_id,
                ))) => {
                    if self.state.metadata.info.private() {
                        warn!(
                            id = self.state.shared.id,
                            info_hash = ?self.state.shared.info_hash,
                            "received noncompliant ut_metadata message from {}, ignoring",
                            self.addr
                        );
                    } else {
                        self.send_metadata_piece(metadata_piece_id)
                            .with_context(|| {
                                format!("error sending metadata piece {metadata_piece_id}")
                            })?;
                    }
                }
                Message::Extended(ExtendedMessage::UtPex(pex)) => {
                    if self.state.metadata.info.private() {
                        warn!(
                            id = self.state.shared.id,
                            info_hash = ?self.state.shared.info_hash,
                            "received noncompliant PEX message from {}, ignoring",
                            self.addr
                        );
                    } else {
                        // Unless the user switched peer exchange off.
                        if self.pex_allowed() {
                            self.on_pex_message(pex);
                        }
                    }
                }
                message => {
                    warn!(
                        id = self.state.shared.id,
                        info_hash = ?self.state.shared.info_hash,
                        "received unsupported message {:?}, ignoring", message
                    );
                }
            };
            Ok(())
        })
    }

    fn serialize_bitfield_message_to_buf(&self, buf: &mut [u8]) -> anyhow::Result<usize> {
        let g = self.state.lock_read("serialize_bitfield_message_to_buf");
        let msg = Message::Bitfield(g.get_chunks()?.get_have_pieces().as_bytes());
        let len = msg.serialize(buf, &Default::default)?;
        trace!("sending: {:?}, length={}", &msg, len);
        Ok(len)
    }

    fn on_handshake(&self, handshake: Handshake, ckind: ConnectionKind) -> anyhow::Result<()> {
        self.state.set_peer_live(self.addr, handshake, ckind);
        Ok(())
    }

    fn on_uploaded_bytes(&self, bytes: u32) {
        self.counters
            .uploaded_bytes
            .fetch_add(bytes as u64, Ordering::Relaxed);
        self.state
            .stats
            .uploaded_bytes
            .fetch_add(bytes as u64, Ordering::Relaxed);
        self.state
            .session_stats
            .counters
            .uploaded_bytes
            .fetch_add(bytes as u64, Ordering::Relaxed);
        self.state.shared.membrane.traffic.sent(bytes);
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
                .spawner
                .block_in_place_with_semaphore(|| {
                    self.state.file_ops().read_chunk(self.addr, chunk, buf)
                })
                .await;
            // A file deleted or changed by another program stops the torrent
            // with an error, like a failed write does, instead of failing peer by peer.
            if let Err(e) = &r
                && e.downcast_ref::<OutsideChange>().is_some()
            {
                let _ = self.state.on_fatal_error(anyhow::anyhow!("{e:#}"));
            }
            r
        })
    }

    fn on_extended_handshake(&self, hs: &ExtendedHandshake<'_>) -> anyhow::Result<()> {
        if let Some(reqq) = hs.reqq.and_then(|reqq| usize::try_from(reqq).ok())
            && reqq > 0
        {
            let max_window = reqq.min(self.state.max_request_window());
            let mut flow = self.lock_flow_control("update request window");
            if flow.max_window != max_window {
                debug!(
                    reqq,
                    max_window, "updated peer request window from extended handshake"
                );
                flow.max_window = max_window;
                flow.request_window = flow.request_window.min(max_window);
                self.notify_request_slots_changed();
            }
        }

        // Membrane-engine's peer exchange sends the lists.
        let pex = self
            .state
            .torrent()
            .session
            .upgrade()
            .map(|s| s.membrane_pex.clone());
        if let Some(pex) = pex
            && self.pex_allowed()
            && hs.m.ut_pex.is_some()
        {
            spawn_with_cancel(
                debug_span!(
                    parent: self.state.shared.span.clone(),
                    "sending_pex_to_peer",
                    peer = ?self.addr,
                ),
                format!(
                    "[{}][addr={}]sending_pex_to_peer",
                    self.state.shared.id, self.addr
                ),
                self.cancel_token.clone(),
                pex.send_to(self.addr, self.state.clone(), self.tx.clone()),
            );
        }
        // Lets update outgoing Socket address for incoming connection
        if self.incoming
            && let Some(port) = hs.port()
        {
            let peer_ip = hs.ip_addr().unwrap_or(self.addr.ip());
            let outgoing_addr = SocketAddr::new(peer_ip, port);
            self.state
                .peers
                .with_peer_mut(self.addr, "update outgoing addr", |peer| {
                    peer.outgoing_address = Some(outgoing_addr)
                });
        }

        Ok(())
    }

    fn should_send_bitfield(&self) -> bool {
        self.state.get_approx_have_bytes() > 0
    }

    fn membrane_peer_info(&self, info: crate::bt::peer_wire::WirePeerInfo) {
        self.state
            .peers
            .with_live_mut(self.addr, "peer info", |live| {
                if info.client.is_some() {
                    live.client_name = info.client;
                }
                live.crypto = info.crypto;
            });
    }

    fn membrane_have_all(&self) -> bool {
        self.state
            .get_hns()
            .is_some_and(|h| h.have_bytes == self.state.lengths.total_length())
    }

    fn membrane_awaiting_data(&self) -> bool {
        self.state
            .peers
            .with_live(self.addr, |l| l.requested_inflight_count() > 0)
            .unwrap_or(true)
    }

    fn should_transmit_have(&self, id: ValidPieceIndex) -> bool {
        // A peer with nothing may send no bitfield at all (BEP 3): its bitfield is still
        // empty then, and it has none of our pieces, so it does get our haves.
        let have = self
            .state
            .peers
            .with_live(self.addr, |l| {
                l.bitfield.get(id.get_usize()).map(|p| *p).unwrap_or(false)
            })
            .unwrap_or(true);
        !have
    }

    fn update_my_extended_handshake(
        &self,
        handshake: &mut ExtendedHandshake<'_>,
    ) -> anyhow::Result<()> {
        let info_bytes = self.state.metadata.info.raw_bytes();
        if !info_bytes.is_empty()
            && let Ok(len) = info_bytes.len().try_into()
        {
            handshake.metadata_size = Some(len);
        }

        Ok(())
    }

    fn client_name_and_version(&self) -> &str {
        &self.client_name_and_version
    }
}

impl PeerHandler {
    fn on_peer_died(self, error: Option<crate::bt::Error>) -> crate::bt::Result<()> {
        let peers = &self.state.peers;
        let handle = self.addr;
        let mut pe = match peers.states.get_mut(&handle) {
            Some(peer) => TimedExistence::new(peer, "on_peer_died"),
            None => {
                warn!(
                    id = self.state.shared.id,
                    info_hash = ?self.state.shared.info_hash,
                    addr=?handle,
                    "bug: peer not found in table. Forgetting it forever"
                );
                return Ok(());
            }
        };
        let prev = pe.value_mut().take_state(peers);

        match prev {
            PeerState::Connecting(_) => {}
            PeerState::Live(live) => {
                let mut g = self.state.lock_write("mark_chunk_requests_canceled");

                // Release all pieces owned by this peer, so none stays in flight for a
                // dead peer.
                let released = g.get_pieces_mut()?.release_pieces_owned_by(self.addr);
                if released > 0 {
                    trace!(
                        "peer dead, released {} in-flight pieces back to queue",
                        released
                    );
                }

                // Also handle any active chunk-level inflight requests.
                let mut had_inflight = false;
                for req in live.inflight_requests() {
                    had_inflight = true;
                    trace!(
                        "peer dead, marking chunk request cancelled, index={}, chunk={}",
                        req.piece_index.get(),
                        req.chunk_index
                    );
                }

                if released > 0 || had_inflight {
                    self.state.new_pieces_notify.notify_waiters();
                }
            }
            PeerState::NotNeeded => {
                // Restore it as std::mem::take() replaced it above.
                pe.value_mut().set_state(PeerState::NotNeeded, peers);
                return Ok(());
            }
            s @ PeerState::Queued | s @ PeerState::Dead => {
                warn!(
                    id = self.state.shared.id,
                    info_hash = ?self.state.shared.info_hash,
                    addr = ?handle,
                    "bug: peer was in a wrong state {s:?}, ignoring it forever"
                );
                // Prevent deadlocks.
                drop(pe);
                self.state.peers.drop_peer(handle);
                return Ok(());
            }
        };

        let _error = match error {
            Some(e) => e,
            None => {
                trace!("peer died without errors, not re-queueing");
                pe.value_mut().set_state(PeerState::NotNeeded, peers);
                return Ok(());
            }
        };

        self.counters.errors.fetch_add(1, Ordering::Relaxed);

        if self.state.is_finished() {
            debug!("torrent finished, not re-queueing");
            pe.value_mut().set_state(PeerState::NotNeeded, peers);
            return Ok(());
        }

        pe.value_mut().set_state(PeerState::Dead, peers);

        if self.incoming {
            // Do not retry incoming peers, and forget them, so that the peer table
            // of a long-seeding torrent doesn't grow with every peer that ever
            // connected.
            debug!(
                peer = handle.to_string(),
                "incoming peer died, not re-queueing"
            );
            drop(pe);
            self.state.peers.drop_peer(handle);
            return Ok(());
        }

        let backoff = pe.value_mut().stats.backoff.next();

        // Prevent deadlocks.
        drop(pe);

        if let Some(dur) = backoff {
            trace!(peer = ?handle, ?dur, "will retry peer");
            self.state.schedule_reconnect(handle, dur);
        } else {
            debug!("dropping peer, backoff exhausted");
            self.state.peers.drop_peer(handle);
        };
        Ok(())
    }

    /// Acquire a piece for this peer: take over a stuck one, reserve a queued one, or
    /// help with one in flight (then `true`).
    ///
    /// Returns the piece index to download, or None if no pieces are available.
    fn acquire_next_piece(&self) -> crate::bt::Result<Option<(ValidPieceIndex, bool)>> {
        if self.is_choked() {
            debug!("we are choked, can't acquire piece");
            return Ok(None);
        }

        // Steal info to process after releasing the peer lock
        let mut steal_info: Option<(SocketAddr, ValidPieceIndex)> = None;
        // How long this peer takes for a piece at the speed it sends now. The time from
        // reserving a piece to finishing it would also count the wait behind its queue.
        let rate = self.lock_flow_control("piece time").rate;
        let peer_avg_time = if rate > 0.0 {
            Some(Duration::from_secs_f64(
                f64::from(self.state.lengths.default_piece_length()) / rate,
            ))
        } else {
            self.counters.average_piece_download_time()
        };

        let result = self
            .state
            .peers
            .with_live_mut(self.addr, "acquire_next_piece", |live| {
                let mut g = self.state.lock_write("acquire_next_piece");

                let bf = &live.bitfield;
                // Extract references to disjoint fields
                let TorrentStateLocked {
                    pieces,
                    file_priorities,
                    membrane_first_files,
                    ..
                } = &mut **g;
                let pieces = pieces.as_mut().ok_or(Error::ChunkTrackerEmpty)?;
                let result = pieces.acquire_piece(AcquireRequest {
                    peer: self.addr,
                    peer_avg_time,
                    file_priorities,
                    first_files: *membrane_first_files,
                    file_infos: &self.state.metadata.file_infos,
                    peer_has_piece: |p| bf.get(p.get() as usize).map(|v| *v) == Some(true),
                    can_steal: |p| {
                        self.state.per_piece_locks[p.get_usize()]
                            .try_write()
                            .is_some()
                    },
                    sequential: self.state.shared.membrane.sequential(),
                });

                match result {
                    AcquireResult::Reserved(piece) => {
                        trace!("reserved piece {}", piece);
                        Ok(Some((piece, false)))
                    }
                    AcquireResult::Stolen { piece, from_peer } => {
                        debug!("stole piece {} from {}", piece, from_peer);
                        // Store steal info to process after releasing peer lock to avoid deadlock
                        steal_info = Some((from_peer, piece));
                        Ok(Some((piece, false)))
                    }
                    AcquireResult::Help(piece) => {
                        trace!("helping with piece {}", piece);
                        Ok(Some((piece, true)))
                    }
                    AcquireResult::NoneAvailable => Ok(None),
                }
            })
            .transpose()
            .map(|r| r.flatten());

        // Process steal notification outside the peer lock to avoid deadlock
        if let Some((from_peer, piece)) = steal_info {
            self.state.peers.on_steal(from_peer, self.addr, piece);
        }

        result
    }

    fn on_download_request(&self, request: Request) -> anyhow::Result<()> {
        // A choked peer's requests are dropped (BEP 3), not an error: it may have
        // sent them before our choke reached it.
        // With the fast extension it gets a reject instead.
        match self
            .state
            .peers
            .with_live(self.addr, |l| (l.am_choking, l.fast))
        {
            None | Some((true, false)) => {
                trace!("request from a peer we choke, ignoring");
                return Ok(());
            }
            Some((true, true)) => {
                trace!("request from a peer we choke, rejecting");
                let _ = self
                    .tx
                    .send(WriterRequest::Message(Message::Reject(request)));
                return Ok(());
            }
            Some((false, _)) => {}
        }
        let piece_index = match self.state.lengths.validate_piece_index(request.index) {
            Some(p) => p,
            None => {
                anyhow::bail!(
                    "received {:?}, but it is not a valid chunk request (piece index is invalid). Ignoring.",
                    request
                );
            }
        };

        let chunk_info = match self.state.lengths.chunk_info_from_received_data(
            piece_index,
            request.begin,
            request.length,
        ) {
            Some(d) => d,
            None => {
                anyhow::bail!(
                    "received {:?}, but it is not a valid chunk request (chunk data is invalid). Ignoring.",
                    request
                );
            }
        };

        if !self
            .state
            .lock_read("is_chunk_ready_to_upload")
            .get_chunks()?
            .is_chunk_ready_to_upload(&chunk_info)
        {
            anyhow::bail!(
                "got request for a chunk that is not ready to upload. chunk {:?}",
                chunk_info
            );
        }

        self.state
            .ratelimit_upload_tx
            .send((self.addr, self.tx.clone(), chunk_info))?;
        Ok(())
    }

    fn on_have(&self, have: u32) {
        self.state
            .peers
            .with_live_mut(self.addr, "on_have", |live| {
                // If bitfield wasn't allocated yet, let's do it. Some clients start empty so they never
                // send bitfields.
                if live.bitfield.is_empty() {
                    live.bitfield = make_piece_bitfield(&self.state.lengths);
                }
                match live.bitfield.get_mut(have as usize) {
                    Some(mut v) => {
                        // Count it once for rarest first.
                        if !*v && let Some(a) = &self.state.peers.availability {
                            a.add_one(have);
                        }
                        *v = true
                    }
                    None => {
                        warn!(
                            id = self.state.shared.id,
                            info_hash = ?self.state.shared.info_hash,
                            addr = ?self.addr,
                            "received have {} out of range",
                            have
                        );
                        return;
                    }
                };
                trace!("updated bitfield with have={}", have);
                self.state
                    .peers
                    .update_seeder_flag(live, self.state.lengths.total_pieces() as usize);
                if live.seeder {
                    debug!("peer has full torrent");
                }
            });
        self.on_bitfield_notify.notify_waiters();
    }

    fn on_bitfield(&self, bitfield: &[u8]) -> anyhow::Result<()> {
        if bitfield.len() != self.state.lengths.piece_bitfield_bytes() {
            anyhow::bail!(
                "dropping peer as its bitfield has unexpected size. Got {}, expected {}",
                bitfield.len(),
                self.state.lengths.piece_bitfield_bytes(),
            );
        }
        let bf = BF::from_boxed_slice(bitfield.into());
        self.set_bitfield(bf);
        Ok(())
    }

    /// "have all" or "have none" instead of a bitfield (fast extension).
    fn on_have_all_or_none(&self, all: bool) {
        let total = self.state.lengths.total_pieces() as usize;
        let mut bf = BF::from_boxed_slice(
            vec![0u8; self.state.lengths.piece_bitfield_bytes()].into_boxed_slice(),
        );
        if all {
            bf[..total].fill(true);
        }
        self.set_bitfield(bf);
    }

    fn set_bitfield(&self, bf: BF) {
        if let Some(true) = bf
            .get(..self.state.lengths.total_pieces() as usize)
            .map(|s| s.all())
        {
            debug!("peer has full torrent");
        }
        self.state
            .peers
            .update_bitfield(self.addr, bf, self.state.lengths.total_pieces() as usize);
        self.on_bitfield_notify.notify_waiters();
    }

    /// The peer won't send a block we asked for (fast extension). The piece goes
    /// back to the queue, with the rest of its requests to this peer cancelled, so that
    /// any peer can fetch what is missing.
    fn on_reject(&self, request: Request) -> anyhow::Result<()> {
        let Some(piece) = self.state.lengths.validate_piece_index(request.index) else {
            anyhow::bail!("peer rejected a request for a piece that doesn't exist: {request:?}");
        };
        let Some(chunk) =
            self.state
                .lengths
                .chunk_info_from_received_data(piece, request.begin, request.length)
        else {
            anyhow::bail!("peer rejected a request we can't have made: {request:?}");
        };
        // The piece goes back to the queue under the peer's lock, so the chunk requester
        // can't ask for another block of it in between.
        let released = self
            .state
            .peers
            .with_live_mut(self.addr, "reject", |l| {
                if !l.is_inflight(&chunk) {
                    return None;
                }
                let _ = l.remove_inflight_request(&chunk);
                l.cancel_inflight_requests_for_piece(piece);
                Some(self.release_pieces(&[piece]))
            })
            .flatten();
        match released {
            // A reject answering one of our cancels.
            None => trace!(?request, "reject for a request we no longer wait on"),
            Some(true) => self.state.new_pieces_notify.notify_waiters(),
            Some(false) => {}
        }
        Ok(())
    }

    /// Gives pieces this peer was fetching back to the queue. Whether any went;
    /// the caller wakes the other peers then (`new_pieces_notify`). Called with the
    /// peer's lock held, which comes before the state lock.
    fn release_pieces(&self, pieces: &[ValidPieceIndex]) -> bool {
        if pieces.is_empty() {
            return false;
        }
        let mut g = self.state.lock_write("membrane_release_pieces");
        let Ok(p) = g.get_pieces_mut() else {
            return false;
        };
        let mut released = false;
        for &piece in pieces {
            released |= p.release_piece_owned_by(piece, self.addr);
        }
        released
    }

    async fn wait_for_any_notify(&self, notify: &Notify, check: impl Fn() -> bool) {
        loop {
            // To remove possibility of races, we first grab a token, then check
            // if we need it, and only if so, await.
            let notified = notify.notified();
            if check() {
                return;
            }
            notified.await;
        }
    }

    async fn wait_for_bitfield(&self) {
        self.wait_for_any_notify(&self.on_bitfield_notify, || {
            self.state
                .peers
                .with_live(self.addr, |live| !live.bitfield.is_empty())
                .unwrap_or_default()
        })
        .await;
    }

    async fn wait_for_request_slot(&self) {
        loop {
            let Some(notify) = self.request_slots_changed() else {
                return;
            };
            let notified = notify.notified();
            if self.can_send_request() {
                return;
            }
            notified.await;
        }
    }

    // The job of this is to request chunks and also to keep peer alive.
    // The moment this ends, the peer is disconnected.
    async fn task_peer_chunk_requester(&self) -> crate::bt::Result<()> {
        let handle = self.addr;
        self.wait_for_bitfield().await;

        let mut interested = false;
        let update_interest =
            |h: &PeerHandler, new_value: bool, current: &mut bool| -> crate::bt::Result<()> {
                if new_value != *current {
                    h.tx.send(if new_value {
                        WriterRequest::Message(Message::Interested)
                    } else {
                        WriterRequest::Message(Message::NotInterested)
                    })
                    .ok()
                    .ok_or(Error::PeerTaskDead)?;
                    *current = new_value;
                }
                Ok(())
            };

        loop {
            // If we have full torrent, we don't need to request more pieces.
            // However we might still need to seed them to the peer.
            if self.state.is_finished() {
                update_interest(self, false, &mut interested)?;
                if self
                    .state
                    .peers
                    .is_peer_not_interested_and_has_full_torrent(
                        self.addr,
                        self.state.lengths.total_pieces() as usize,
                    )
                {
                    debug!("nothing left to do, neither of us is interested, disconnecting peer");
                    self.tx
                        .send(WriterRequest::Disconnect(Ok(())))
                        .ok()
                        .ok_or(Error::PeerTaskDead)?;
                    // wait until the receiver gets the message so that it doesn't finish with an error.
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    return Ok(());
                } else {
                    // TODO: wait for a notification of interest, e.g. update of selected files or change
                    // in peer interest.
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    continue;
                }
            }

            // Interested only in a peer that has a piece we need (BEP 3).
            // Checked while not interested, and when there is nothing to pick; its haves
            // (and a bitfield) wake us.
            if !interested {
                let bitfield_notify = self.on_bitfield_notify.notified();
                let new_piece_notify = self.state.new_pieces_notify.notified();
                if !self.peer_has_wanted() {
                    let _ = tokio::time::timeout(Duration::from_secs(5), async {
                        tokio::select! {
                            _ = bitfield_notify => {}
                            _ = new_piece_notify => {}
                        }
                    })
                    .await;
                    continue;
                }
            }
            update_interest(self, true, &mut interested)?;
            self.wait_for_request_slot().await;

            // Take over a stuck piece, reserve a queued one, or help with one in flight.
            let new_piece_notify = self.state.new_pieces_notify.notified();
            let (next, helping) = match self.acquire_next_piece()? {
                Some(next) => next,
                None => {
                    debug!("no pieces to request");
                    if !self.peer_has_wanted() {
                        update_interest(self, false, &mut interested)?;
                        continue;
                    }
                    // Everything it has that we want is being fetched from others: one of
                    // those pieces may soon be slow enough to take over, so look again soon.
                    match tokio::time::timeout(RETRY_TAKE_OVER, new_piece_notify).await {
                        Ok(()) => debug!("woken up, new pieces might be available"),
                        Err(_) => debug!("woken up by sleep timer"),
                    }
                    continue;
                }
            };

            // A helper starts from the far end, where the holder gets to last.
            let chunks: Vec<ChunkInfo> = if helping {
                self.state.lengths.iter_chunk_infos(next).rev().collect()
            } else {
                self.state.lengths.iter_chunk_infos(next).collect()
            };
            let mut asked = 0usize;
            for chunk in chunks {
                // A piece taken over from another peer, or after a pause, may
                // have blocks written already. Don't download them twice.
                if self
                    .state
                    .lock_read("is_chunk_downloaded")
                    .get_pieces()?
                    .chunks()
                    .is_chunk_downloaded(&chunk)
                {
                    continue;
                }
                let request = Request {
                    index: next.get(),
                    begin: chunk.offset,
                    length: chunk.size,
                };

                self.wait_for_request_slot().await;

                let len = NonZeroU32::new(request.length).unwrap();
                self.state.shared.membrane.traffic.request(len).await;
                if let Some(session) = &self.state.session_traffic {
                    session.request(len).await;
                }

                self.wait_for_request_slot().await;

                // A helper takes a block from the holder only if it would get it sooner:
                // the holder keeps the blocks it gets to first.
                if helping {
                    match self.hand_over(next, &chunk)? {
                        HandOver::Take => {}
                        HandOver::Skip => continue,
                        HandOver::Stop => break,
                    }
                }

                // The piece may have been taken from us meanwhile (a faster peer
                // took it over, the peer rejected a block, or it choked us). Then the rest
                // of it is no longer ours to ask for. Checked under the peer's lock, which
                // a takeover needs to cancel our requests, so none slips through.
                let added = self
                    .state
                    .peers
                    .with_live_mut(handle, "add chunk request", |live| {
                        let g = self.state.lock_read("add chunk request");
                        let pieces = g.get_pieces()?;
                        Ok::<_, Error>(if !pieces.is_fetching(next, handle) {
                            AddRequest::NotOurs
                        } else if pieces.chunks().is_chunk_downloaded(&chunk) {
                            AddRequest::Written
                        } else if live.add_inflight_request(chunk) {
                            AddRequest::Added
                        } else {
                            AddRequest::AlreadyRequested
                        })
                    });
                match added.transpose()? {
                    Some(AddRequest::Added) => asked += 1,
                    Some(AddRequest::NotOurs) => {
                        trace!(piece = next.get(), "piece no longer ours, picking another");
                        break;
                    }
                    Some(AddRequest::Written) => continue,
                    Some(AddRequest::AlreadyRequested) if helping => continue,
                    Some(AddRequest::AlreadyRequested) => {
                        // This request was already in-flight for this peer for this chunk.
                        // This might happen in theory, but not very likely.
                        //
                        // Example:
                        // someone stole a piece from us, and then died, the piece became "needed" again, and we reserved it
                        // all before the piece request was processed by us.
                        warn!(
                            id = self.state.shared.id,
                            info_hash = ?self.state.shared.info_hash,
                            addr = ?self.addr,
                            "we already requested {:?} previously",
                            chunk
                        );
                        continue;
                    }
                    // peer died
                    None => return Ok(()),
                };

                if self
                    .tx
                    .send(WriterRequest::Message(Message::Request(request)))
                    .is_err()
                {
                    return Ok(());
                }
            }
            // Nothing to take over from the holder yet: stop helping for now, and look
            // again a little later (the holder's queue drains, or it slows down).
            if helping && asked == 0 {
                let new_piece_notify = self.state.new_pieces_notify.notified();
                // Blocks still on their way from us keep us a helper, or they'd be dropped.
                let _ = self.state.peers.with_live_mut(handle, "stop helping", |l| {
                    l.requests_for_piece(next).is_empty() && self.release_pieces(&[next])
                });
                let _ = tokio::time::timeout(HELP_RETRY, new_piece_notify).await;
            }
        }
    }

    /// Whether this peer, helping with `piece`, should ask for `chunk`; if the holder has
    /// asked for it but would get it later than we would, its request is cancelled.
    fn hand_over(&self, piece: ValidPieceIndex, chunk: &ChunkInfo) -> crate::bt::Result<HandOver> {
        let fetchers = {
            let g = self.state.lock_read("hand_over");
            let pieces = g.get_pieces()?;
            if pieces.chunks().is_chunk_downloaded(chunk) {
                return Ok(HandOver::Skip);
            }
            pieces.fetchers(piece)
        };
        let Some((&holder, others)) = fetchers.split_first() else {
            return Ok(HandOver::Stop);
        };
        if holder == self.addr || !others.contains(&self.addr) {
            // Taken over by us, or no longer ours to help with.
            return Ok(HandOver::Take);
        }
        // When our block would come: behind what we have asked for, at our speed.
        let (rate, queued) = {
            let f = self.lock_flow_control("hand_over");
            (f.rate, self.requested_inflight_count().unwrap_or(0))
        };
        let ours = if rate > 0.0 {
            (queued as f64 + 1.0) * f64::from(CHUNK_SIZE) / rate + HAND_OVER_RTT
        } else {
            HAND_OVER_UNKNOWN
        };
        // Each other fetcher that asked for this block: when it would come from it.
        // The holder works from the start of the piece, helpers from the end.
        let mut cancel = Vec::new();
        for &f in &fetchers {
            if f == self.addr {
                continue;
            }
            let Some(rank) = self.state.peers.with_live(f, |l| {
                let asked = l.requests_for_piece(piece);
                let i = asked.iter().position(|o| *o == chunk.offset)?;
                Some(if f == holder { i } else { asked.len() - 1 - i })
            }) else {
                continue;
            };
            let Some(rank) = rank else { continue };
            let their_rate = self.peer_rate_now(f);
            let theirs = if their_rate > 0.0 {
                (rank as f64 + 1.0) * f64::from(CHUNK_SIZE) / their_rate
            } else {
                f64::INFINITY
            };
            trace!(piece = piece.get(), off = chunk.offset, rank, ours, theirs, %f, "hand_over");
            if theirs <= ours * HAND_OVER_MARGIN {
                // Sooner from them. The holder gets to its earlier blocks sooner still: stop.
                return Ok(if f == holder {
                    HandOver::Stop
                } else {
                    HandOver::Skip
                });
            }
            cancel.push(f);
        }
        for f in cancel {
            self.state.peers.with_live_mut(f, "hand_over", |l| {
                l.cancel_inflight_request(chunk);
            });
        }
        Ok(HandOver::Take)
    }

    /// A peer's download speed now: one that has sent nothing for a while is slower
    /// than its last measure says.
    fn peer_rate_now(&self, addr: PeerHandle) -> f64 {
        self.state
            .peers
            .with_peer(addr, |p| {
                let c = &p.stats.counters;
                let rate = c.rate_bps.load(Ordering::Relaxed) as f64;
                let since = crate::bt::torrent_state::live::peer::stats::atomic::clock_ms()
                    .saturating_sub(c.last_block_ms.load(Ordering::Relaxed))
                    as f64
                    / 1000.0;
                if since > 0.25 {
                    rate.min(f64::from(CHUNK_SIZE) / since)
                } else {
                    rate
                }
            })
            .unwrap_or(0.0)
    }

    fn on_i_am_choked(&self) {
        self.lock_flow_control("i_am_choked = true").i_am_choked = true;
        // Without the fast extension a choke drops every request we made
        // (BEP 3): give their pieces back now instead of waiting for another peer to take
        // them over. With it, each request still gets its block or a reject.
        let released = self
            .state
            .peers
            .with_live_mut(self.addr, "choked", |l| {
                !l.fast && self.release_pieces(&l.membrane_forget_all())
            })
            .unwrap_or_default();
        if released {
            self.state.new_pieces_notify.notify_waiters();
        }
        self.notify_request_slots_changed();
    }

    fn on_peer_interested(&self) {
        trace!("peer is interested");
        self.state.peers.mark_peer_interested(self.addr, true);
        // Unchoke it now if there is a free slot.
        self.state.membrane_choke_notify.notify_one();
    }

    fn on_i_am_unchoked(&self) {
        trace!("we are unchoked");
        self.lock_flow_control("i_am_choked = false").i_am_choked = false;
        self.notify_request_slots_changed();
    }

    async fn on_received_piece(&self, piece: Piece<'_>) -> anyhow::Result<()> {
        let piece_index = self
            .state
            .lengths
            .validate_piece_index(piece.index)
            .with_context(|| format!("peer sent an invalid piece {}", piece.index))?;
        let chunk_info = match self.state.lengths.chunk_info_from_received_data(
            piece_index,
            piece.begin,
            piece.len().try_into().context("bug")?,
        ) {
            Some(i) => i,
            None => {
                anyhow::bail!("peer sent us an invalid piece {:?}", piece,);
            }
        };

        // Peer chunk/byte counters.
        self.counters
            .fetched_bytes
            .fetch_add(piece.len() as u64, Ordering::Relaxed);
        self.counters.fetched_chunks.fetch_add(1, Ordering::Relaxed);
        let (grew, rate) = {
            let mut f = self.lock_flow_control("measure peer speed");
            (
                f.on_block(u32::try_from(piece.len()).unwrap_or(u32::MAX)),
                f.rate,
            )
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        self.counters.rate_bps.store(rate as u64, Ordering::Relaxed);
        self.counters.last_block_ms.store(
            crate::bt::torrent_state::live::peer::stats::atomic::clock_ms(),
            Ordering::Relaxed,
        );
        if grew {
            self.notify_request_slots_changed();
        }

        // A block whose request we cancelled (handed to another peer) still counts if it
        // comes first: `late`.
        let late = self
            .state
            .peers
            .with_live_mut(self.addr, "inflight_requests.remove", |h| {
                match h.remove_inflight_request(&chunk_info) {
                    RemoveInflightRequestResult::Expected => Ok(false),
                    RemoveInflightRequestResult::LateCanceled => {
                        trace!(?piece, "block came after we cancelled it");
                        Ok(true)
                    }
                    RemoveInflightRequestResult::Unexpected => anyhow::bail!(
                        "peer sent us a piece we did not ask. Inflight requests: {:?}. Got: {:?}",
                        h.inflight_requests_debug(),
                        piece,
                    ),
                }
            })
            .context("peer not found")??;


        // This one is used to calculate download speed.
        self.state
            .stats
            .fetched_bytes
            .fetch_add(piece.len() as u64, Ordering::Relaxed);
        self.state
            .session_stats
            .counters
            .fetched_bytes
            .fetch_add(piece.len() as u64, Ordering::Relaxed);

        fn write_to_disk(
            state: &TorrentStateLive,
            addr: PeerHandle,
            counters: &AtomicPeerCounters,
            piece: &Piece<'_>,
            chunk_info: &ChunkInfo,
            late: bool,
        ) -> anyhow::Result<()> {
            let index = piece.index;

            // One block of a piece at a time: its holder and helpers may both be sending,
            // and a piece being checked must not change under the check.
            let _ppl_guard = state
                .per_piece_locks
                .get(piece.index as usize)
                .map(|l| l.write());
            {
                let g = state.lock_read("check_fetching");
                let pieces = g.get_pieces()?;
                let fetching = if late {
                    !pieces.fetchers(chunk_info.piece_index).is_empty()
                } else {
                    pieces.is_fetching(chunk_info.piece_index, addr)
                };
                if !fetching {
                    debug!(
                        "piece {} is no longer ours to fetch (taken over or done), ignoring",
                        chunk_info.piece_index
                    );
                    return Ok(());
                }
                if pieces.chunks().is_chunk_downloaded(chunk_info) {
                    trace!(?chunk_info, "block already came from another peer");
                    return Ok(());
                }
            }

            match state.file_ops().write_chunk(addr, piece, chunk_info) {
                Ok(()) => {}
                Err(e) => {
                    error!(
                        id = state.shared.id,
                        info_hash = ?state.shared.info_hash,
                        "FATAL: error writing chunk to disk: {e:#}"
                    );
                    return state.on_fatal_error(e);
                }
            };

            let (full_piece_download_time, others) = {
                let mut g = state.lock_write("mark_chunk_downloaded");
                let pieces = g.get_pieces_mut()?;
                let others: Vec<PeerHandle> = pieces
                    .fetchers(chunk_info.piece_index)
                    .into_iter()
                    .filter(|p| *p != addr)
                    .collect();
                let chunk_marking_result = pieces.mark_chunk_downloaded(piece);
                trace!(?piece, chunk_marking_result=?chunk_marking_result);

                match chunk_marking_result {
                    Some(ChunkMarkingResult::Completed) => {
                        trace!("piece={} done, will write and checksum", piece.index);
                        // Remove from inflight to prevent others from stealing it during hash check.
                        (pieces.take_inflight(chunk_info.piece_index), others)
                    }
                    Some(ChunkMarkingResult::PreviouslyCompleted) => {
                        debug!("piece={} was done by someone else, ignoring", piece.index);
                        return Ok(());
                    }
                    Some(ChunkMarkingResult::NotCompleted) => (None, others),
                    None => {
                        anyhow::bail!(
                            "bogus data received: {:?}, cannot map this to a chunk, dropping peer",
                            piece
                        );
                    }
                }
            };

            // The other peers asked for this block need not send it; for a finished piece,
            // none of its blocks.
            let done = full_piece_download_time.is_some();
            for other in &others {
                state
                    .peers
                    .with_live_mut(*other, "cancel duplicate", |live| {
                        if done {
                            live.cancel_inflight_requests_for_piece(chunk_info.piece_index);
                        } else {
                            live.cancel_inflight_request(chunk_info);
                        }
                    });
            }

            let full_piece_download_time = match full_piece_download_time {
                Some(t) => t,
                None => return Ok(()),
            };
            // Blocks from more than one peer: a failed check can't tell which was bad.
            let mixed = !others.is_empty();

            // A piece that can't be read back for its check goes back to the
            // queue, and the torrent stops with the error, as on a failed write.
            let hash_ok = match state.file_ops().check_piece(chunk_info.piece_index) {
                Ok(ok) => ok,
                Err(e) => {
                    state
                        .lock_write("check_piece_failed")
                        .get_pieces_mut()?
                        .mark_piece_hash_failed(chunk_info.piece_index);
                    error!(
                        id = state.shared.id,
                        info_hash = ?state.shared.info_hash,
                        "FATAL: error reading piece={index} back to check it: {e:#}"
                    );
                    return state
                        .on_fatal_error(e.context(format!("error checking piece {index}")));
                }
            };
            match hash_ok {
                true => {
                    {
                        let mut g = state.lock_write("mark_piece_downloaded");
                        g.get_pieces_mut()?
                            .mark_piece_hash_ok(chunk_info.piece_index);
                    }

                    // Global piece counters.
                    let piece_len = state.lengths.piece_length(chunk_info.piece_index) as u64;
                    state
                        .stats
                        .downloaded_and_checked_bytes
                        // This counter is used to compute "is_finished", so using
                        // stronger ordering.
                        .fetch_add(piece_len, Ordering::Release);
                    state
                        .stats
                        .downloaded_and_checked_pieces
                        // This counter is used to compute "is_finished", so using
                        // stronger ordering.
                        .fetch_add(1, Ordering::Release);
                    state
                        .stats
                        .have_bytes
                        .fetch_add(piece_len, Ordering::Relaxed);
                    #[allow(clippy::cast_possible_truncation)]
                    state.stats.total_piece_download_ms.fetch_add(
                        full_piece_download_time.as_millis() as u64,
                        Ordering::Relaxed,
                    );

                    // Per-peer piece counters.
                    counters.on_piece_completed(piece_len, full_piece_download_time);
                    state.peers.reset_peer_backoff(addr);

                    trace!(piece = index, "successfully downloaded and verified");

                    state.on_piece_completed(chunk_info.piece_index)?;

                    state.transmit_haves(chunk_info.piece_index);
                }
                false if mixed => {
                    // Fetched again from one peer, which a second failure then blames.
                    warn!(
                        id = state.shared.id,
                        info_hash = ?state.shared.info_hash,
                        "checksum for piece={} from several peers did not validate", index
                    );
                    let mut g = state.lock_write("mark_piece_broken");
                    let pieces = g.get_pieces_mut()?;
                    pieces.mark_piece_hash_failed(chunk_info.piece_index);
                    pieces.single_source(chunk_info.piece_index);
                    drop(g);
                    state.new_pieces_notify.notify_waiters();
                }
                false => {
                    warn!(
                        id = state.shared.id,
                        info_hash = ?state.shared.info_hash,
                        ?addr,
                        "checksum for piece={} did not validate. disconnecting peer.", index
                    );
                    state
                        .lock_write("mark_piece_broken")
                        .get_pieces_mut()?
                        .mark_piece_hash_failed(chunk_info.piece_index);
                    state.on_bad_piece_from(addr.ip());
                    state.new_pieces_notify.notify_waiters();
                    anyhow::bail!("i am probably a bogus peer. dying.")
                }
            };
            Ok(())
        }

        self.state
            .shared
            .spawner
            .block_in_place_with_semaphore(|| {
                write_to_disk(&self.state, self.addr, &self.counters, &piece, &chunk_info, late)
            })
            .await
            .with_context(|| format!("error processing received chunk {chunk_info:?}"))?;

        Ok(())
    }

    fn send_metadata_piece(&self, piece_id: u32) -> anyhow::Result<()> {
        let data = self.state.metadata.info.raw_bytes();
        let metadata_size = data.len();
        if metadata_size == 0 {
            anyhow::bail!("peer requested for info metadata but we don't have it")
        }
        let total_pieces: usize = (metadata_size as u64)
            .div_ceil(CHUNK_SIZE as u64)
            .try_into()?;

        if piece_id as usize >= total_pieces {
            // A reject (BEP 9) instead of dropping the peer.
            self.tx
                .send(WriterRequest::UtMetadata(MetadataOut::Reject(piece_id)))
                .context("error sending UtMetadata: channel closed")?;
            return Ok(());
        }

        let offset = piece_id * CHUNK_SIZE;
        let end = (offset + CHUNK_SIZE).min(data.len().try_into()?);
        let total_size: u32 = data
            .len()
            .try_into()
            .context("can't send metadata: len doesn't fit into u32")?;
        let data = data.slice(offset as usize..end as usize);

        self.tx
            .send(WriterRequest::UtMetadata(MetadataOut::Data {
                piece: piece_id,
                total_size,
                data,
            }))
            .context("error sending UtMetadata: channel closed")?;
        Ok(())
    }

    /// Peer exchange is off for private torrents and when the user turned it off.
    fn pex_allowed(&self) -> bool {
        !self.state.metadata.info.private()
            && !self
                .state
                .torrent()
                .session
                .upgrade()
                .is_some_and(|s| s.membrane_disable_pex)
    }

    fn on_pex_message(&self, msg: UtPex<'_>) {
        // Membrane-engine's peer exchange picks the peers worth trying.
        let Some(session) = self.state.torrent().session.upgrade() else {
            return;
        };
        for addr in session.membrane_pex.received(self.addr, &msg) {
            self.state
                .add_peer_if_not_seen(addr, crate::bt::membrane::PeerSource::Pex)
                .map_err(|error| {
                    warn!(
                        id = self.state.shared.id,
                        info_hash = ?self.state.shared.info_hash,
                        ?addr,
                        "failed to add peer: {error:#}"
                    );
                    error
                })
                .ok();
        }
    }

    /// Whether the peer has a piece we still need.
    fn peer_has_wanted(&self) -> bool {
        self.state
            .peers
            .with_live(self.addr, |live| {
                self.state
                    .lock_read("peer_has_wanted")
                    .get_chunks()
                    .is_ok_and(|c| c.membrane_wants_any_of(&live.bitfield))
            })
            .unwrap_or(false)
    }

    fn is_choked(&self) -> bool {
        self.lock_flow_control("is_choked").i_am_choked
    }

    fn requested_inflight_count(&self) -> Option<usize> {
        self.state
            .peers
            .with_live(self.addr, |live| live.requested_inflight_count())
    }

    fn can_send_request(&self) -> bool {
        let (i_am_choked, request_window) = {
            let flow = self.lock_flow_control("can_send_request");
            (flow.i_am_choked, flow.request_window)
        };

        if i_am_choked {
            return false;
        }

        self.requested_inflight_count()
            .is_some_and(|requested| requested < request_window)
    }

    fn lock_flow_control(
        &self,
        reason: &'static str,
    ) -> TimedExistence<MutexGuard<'_, PeerFlowControl>> {
        TimedExistence::new(timeit(reason, || self.flow_control.lock()), reason)
    }

    fn request_slots_changed(&self) -> Option<Arc<Notify>> {
        self.state
            .peers
            .with_live(self.addr, |live| live.request_slots_changed())
    }

    fn notify_request_slots_changed(&self) {
        if let Some(notify) = self.request_slots_changed() {
            notify.notify_waiters();
        }
    }
}
