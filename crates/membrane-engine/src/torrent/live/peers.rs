//! The peer table of a running torrent: every peer we know of, its state (queued,
//! connecting, live, dead, not needed), what a live one has, its counters and backoff,
//! and counts by state for the torrent and the session.
//!
//! The table is shared (the detail view, peer exchange, connections); the download loop
//! keeps each live peer's download side itself.

use crate::pieces::BF;
use std::{
    collections::HashSet,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::Duration,
};

use backon::{BackoffBuilder, ExponentialBackoff, ExponentialBuilder};
use dashmap::{DashMap, mapref::entry::Entry};
use parking_lot::RwLock;
use serde::Serialize;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tracing::debug;

use crate::bt::stream_connect::ConnectionKind;
use crate::picker::PieceAvailability;
use crate::torrent::info::PeerSource;
use crate::wire::Error;
use crate::wire::{WireCrypto, WriterRequest};

pub(crate) type PeerRx = UnboundedReceiver<WriterRequest>;
pub(crate) type PeerTx = UnboundedSender<WriterRequest>;

/// Most peers remembered per torrent (live, queued or waiting to be dialed again).
const MAX_KNOWN_PEERS: usize = 1000;

/// A failing peer is dialed again this many times in a row (after about 10 s, 1 min and
/// 6 min), then forgotten until a tracker, the DHT or peer exchange names it again.
/// Retrying unreachable peers for a day made memory grow steadily in real swarms.
const MAX_CONSECUTIVE_FAILURES: usize = 3;

fn backoff() -> ExponentialBackoff {
    ExponentialBuilder::new()
        .with_min_delay(Duration::from_secs(10))
        .with_factor(6.)
        .with_jitter()
        .with_max_delay(Duration::from_secs(3600))
        .with_max_times(MAX_CONSECUTIVE_FAILURES)
        .build()
}

/// One peer's counters, shared with its connection and the download loop.
#[derive(Default, Debug)]
pub(crate) struct PeerCountersAtomic {
    pub fetched_bytes: AtomicU64,
    pub uploaded_bytes: AtomicU64,
    pub total_time_connecting_ms: AtomicU64,
    pub incoming_connections: AtomicU32,
    pub outgoing_connection_attempts: AtomicU32,
    pub outgoing_connections: AtomicU32,
    pub errors: AtomicU32,
    pub fetched_chunks: AtomicU32,
    pub downloaded_and_checked_pieces: AtomicU32,
    pub downloaded_and_checked_bytes: AtomicU64,
    pub total_piece_download_ms: AtomicU64,
    pub times_stolen_from_me: AtomicU32,
    pub times_i_stole: AtomicU32,
    /// Blocks asked of it and not yet come (the download loop keeps this).
    pub asked: AtomicU32,
    /// We let it download from us (the download loop decides).
    pub unchoked: AtomicBool,
    /// It connected while we super-seeded, so it heard nothing of our pieces; cleared once
    /// it is told them all.
    pub hidden: AtomicBool,
}

impl PeerCountersAtomic {
    pub(crate) fn on_piece_completed(&self, piece_len: u64, elapsed: Duration) {
        let ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
        self.total_piece_download_ms
            .fetch_add(ms, Ordering::Release);
        self.downloaded_and_checked_pieces
            .fetch_add(1, Ordering::Release);
        self.downloaded_and_checked_bytes
            .fetch_add(piece_len, Ordering::Relaxed);
    }

    pub(crate) fn average_piece_download_time(&self) -> Option<Duration> {
        let pieces = self.downloaded_and_checked_pieces.load(Ordering::Acquire);
        let ms = self.total_piece_download_ms.load(Ordering::Acquire);
        if pieces == 0 || ms == 0 {
            return None;
        }
        Some(Duration::from_millis(ms / u64::from(pieces)))
    }
}

/// Counts by peer state, for a torrent or the whole session.
#[derive(Debug, Default)]
pub struct AggregatePeerStatsAtomic {
    queued: AtomicU32,
    connecting: AtomicU32,
    live: AtomicU32,
    live_tcp: AtomicU32,
    live_utp: AtomicU32,
    live_seeders: AtomicU32,
    seen: AtomicU32,
    dead: AtomicU32,
    not_needed: AtomicU32,
    steals: AtomicU32,
}

/// A copy of [`AggregatePeerStatsAtomic`].
#[derive(Debug, Default, Clone, Copy, Serialize)]
pub struct AggregatePeerStats {
    pub queued: u32,
    pub connecting: u32,
    pub live: u32,
    pub live_tcp: u32,
    pub live_utp: u32,
    pub live_seeders: u32,
    pub seen: u32,
    pub dead: u32,
    pub not_needed: u32,
    pub steals: u32,
}

fn up(c: &AtomicU32) {
    c.fetch_add(1, Ordering::Relaxed);
}

fn down(c: &AtomicU32) {
    c.fetch_sub(1, Ordering::Relaxed);
}

impl AggregatePeerStatsAtomic {
    pub fn snapshot(&self) -> AggregatePeerStats {
        let n = |c: &AtomicU32| c.load(Ordering::Relaxed);
        AggregatePeerStats {
            queued: n(&self.queued),
            connecting: n(&self.connecting),
            live: n(&self.live),
            live_tcp: n(&self.live_tcp),
            live_utp: n(&self.live_utp),
            live_seeders: n(&self.live_seeders),
            seen: n(&self.seen),
            dead: n(&self.dead),
            not_needed: n(&self.not_needed),
            steals: n(&self.steals),
        }
    }

    fn by_state(&self, state: &PeerState) -> &AtomicU32 {
        match state {
            PeerState::Queued => &self.queued,
            PeerState::Connecting(_) => &self.connecting,
            PeerState::Live(_) => &self.live,
            PeerState::Dead => &self.dead,
            PeerState::NotNeeded => &self.not_needed,
        }
    }

    fn by_kind(&self, live: &LivePeerState) -> &AtomicU32 {
        match live.connection_kind {
            ConnectionKind::Tcp => &self.live_tcp,
            ConnectionKind::Utp => &self.live_utp,
        }
    }

    fn enter(&self, state: &PeerState) {
        if let PeerState::Live(l) = state {
            up(self.by_kind(l));
            if l.seeder {
                up(&self.live_seeders);
            }
        }
        up(self.by_state(state));
    }

    fn leave(&self, state: &PeerState) {
        if let PeerState::Live(l) = state {
            down(self.by_kind(l));
            if l.seeder {
                down(&self.live_seeders);
            }
        }
        down(self.by_state(state));
    }

    fn seeder_changed(&self, seeder: bool) {
        if seeder {
            up(&self.live_seeders);
        } else {
            down(&self.live_seeders);
        }
    }
}

#[derive(Debug, Default)]
pub(crate) enum PeerState {
    /// Waiting to be dialed.
    #[default]
    Queued,
    Connecting(PeerTx),
    Live(LivePeerState),
    /// Its connection failed: waiting out its backoff.
    Dead,
    /// We let it go (both of us have everything, or it connected to us and left).
    NotNeeded,
}

impl PeerState {
    pub fn take_live_no_counters(self) -> Option<LivePeerState> {
        match self {
            PeerState::Live(l) => Some(l),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(crate) struct LivePeerState {
    /// Name and encryption come from the wire (`WireHandler::membrane_peer_info`).
    pub client_name: Option<String>,
    pub crypto: WireCrypto,
    /// The pieces it has.
    pub bitfield: BF,
    /// `bitfield` covers the whole torrent. Kept with the bitfield (`update_seeder_flag`)
    /// so the seeder counts need no scan.
    pub seeder: bool,
    /// Its connection's writer.
    pub tx: PeerTx,
    /// Both sides offered the fast extension (BEP 6): every request is answered, with its
    /// block or a reject.
    pub fast: bool,
    pub connection_kind: ConnectionKind,
}

impl LivePeerState {
    fn new(tx: PeerTx, connection_kind: ConnectionKind) -> Self {
        Self {
            client_name: None,
            crypto: Default::default(),
            bitfield: BF::default(),
            seeder: false,
            tx,
            fast: false,
            connection_kind,
        }
    }

    pub fn has_full_torrent(&self, total_pieces: usize) -> bool {
        self.bitfield.get(..total_pieces).is_some_and(|s| s.all())
    }
}

#[derive(Debug)]
pub(crate) struct PeerStats {
    pub counters: Arc<PeerCountersAtomic>,
    pub backoff: ExponentialBackoff,
}

impl Default for PeerStats {
    fn default() -> Self {
        Self {
            counters: Default::default(),
            backoff: backoff(),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Peer {
    pub addr: SocketAddr,
    state: PeerState,
    pub stats: PeerStats,
    /// Where it listens, if we know: its address, or for a peer that connected to us,
    /// the port its extension handshake named.
    pub outgoing_address: Option<SocketAddr>,
    pub(crate) source: PeerSource,
}

impl Peer {
    pub fn get_state(&self) -> &PeerState {
        &self.state
    }

    pub fn get_live(&self) -> Option<&LivePeerState> {
        match &self.state {
            PeerState::Live(l) => Some(l),
            _ => None,
        }
    }

    pub fn get_live_mut(&mut self) -> Option<&mut LivePeerState> {
        match &mut self.state {
            PeerState::Live(l) => Some(l),
            _ => None,
        }
    }

    /// Moves it to `new`, keeping the counts, the rarest-first counts and the list of
    /// live peers we dialed (for peer exchange) right. Returns the old state.
    pub fn set_state(&mut self, new: PeerState, table: &PeerStates) -> PeerState {
        table.leaving(&self.state);
        table.stats.leave(&self.state);
        table.stats.enter(&new);
        if let Some(addr) = self.outgoing_address {
            if matches!(self.state, PeerState::Live(_)) {
                table.live_outgoing_peers.write().remove(&addr);
            }
            let dialed = self
                .stats
                .counters
                .outgoing_connections
                .load(Ordering::Relaxed)
                > 0;
            if matches!(new, PeerState::Live(_)) && dialed {
                table.live_outgoing_peers.write().insert(addr);
            }
        }
        std::mem::replace(&mut self.state, new)
    }

    pub fn take_state(&mut self, table: &PeerStates) -> PeerState {
        self.set_state(PeerState::default(), table)
    }

    pub fn set_not_needed(&mut self, table: &PeerStates) -> PeerState {
        self.set_state(PeerState::NotNeeded, table)
    }

    /// It connected to us. `Err` if it is connecting or live already.
    pub fn incoming_connection(
        &mut self,
        tx: PeerTx,
        table: &PeerStates,
        kind: ConnectionKind,
    ) -> Result<(), AlreadyActive> {
        if matches!(self.state, PeerState::Connecting(_) | PeerState::Live(_)) {
            return Err(AlreadyActive);
        }
        self.set_state(PeerState::Live(LivePeerState::new(tx, kind)), table);
        Ok(())
    }

    /// Our dial got through the handshake.
    pub fn connecting_to_live(&mut self, table: &PeerStates, kind: ConnectionKind) {
        if !matches!(self.state, PeerState::Connecting(_)) {
            return;
        }
        if let PeerState::Connecting(tx) = self.take_state(table) {
            self.set_state(PeerState::Live(LivePeerState::new(tx, kind)), table);
        }
    }

    /// We start dialing it: a channel for its writer. `None` if it is connecting or live
    /// already (it connected to us while it waited).
    fn start_connecting(&mut self, table: &PeerStates) -> Option<(PeerRx, PeerTx)> {
        if !matches!(self.state, PeerState::Queued | PeerState::NotNeeded) {
            return None;
        }
        let (tx, rx) = unbounded_channel();
        self.set_state(PeerState::Connecting(tx.clone()), table);
        Some((rx, tx))
    }

    /// A peer we let go is wanted again: where to dial it, if anywhere.
    pub(crate) fn reconnect_not_needed_peer(&mut self, table: &PeerStates) -> Option<SocketAddr> {
        if !matches!(self.state, PeerState::NotNeeded) {
            return None;
        }
        let addr = self.outgoing_address?;
        if addr == self.addr {
            self.set_state(PeerState::Queued, table);
        } else {
            debug!(peer = %self.addr, listen = %addr, "dialing the peer where it listens");
        }
        Some(addr)
    }
}

/// The peer is connecting or live already.
#[derive(Debug)]
pub(crate) struct AlreadyActive;

pub(crate) struct PeerStates {
    /// Live peers we dialed, for peer exchange.
    pub live_outgoing_peers: RwLock<HashSet<SocketAddr>>,
    pub stats: AggregatePeerStatsAtomic,
    pub states: DashMap<SocketAddr, Peer>,
    /// How many live peers have each piece, for the picker's rarest first. Kept with every
    /// live peer's bitfield: added when it comes or grows, removed when the peer leaves.
    pub availability: Option<Arc<dyn PieceAvailability>>,
}

impl Drop for PeerStates {
    fn drop(&mut self) {
        for (_, p) in std::mem::take(&mut self.states) {
            self.leaving(&p.state);
            self.stats.leave(&p.state);
            if let (Some(addr), PeerState::Live(_)) = (p.outgoing_address, &p.state) {
                self.live_outgoing_peers.write().remove(&addr);
            }
        }
    }
}

impl PeerStates {
    /// A peer leaves `state`; if it was live, its pieces no longer count.
    fn leaving(&self, state: &PeerState) {
        if let (PeerState::Live(l), Some(a)) = (state, &self.availability) {
            a.remove(&l.bitfield);
        }
    }

    pub fn stats(&self) -> AggregatePeerStats {
        self.stats.snapshot()
    }

    /// Adds a peer to dial, unless known. `None` if it was known (or the table is full of
    /// peers we still need).
    pub fn add_if_not_seen(&self, addr: SocketAddr, source: PeerSource) -> Option<SocketAddr> {
        // Most addresses that trackers, the DHT and peer exchange name are known already.
        // `entry` reserves room before it looks, and on a table where peers come and go
        // that grew or rebuilt it again and again: memory the allocator never gave back.
        if self.states.contains_key(&addr) {
            return None;
        }
        // A bounded table: unreachable peers leave after a few failed dials, and peers we
        // are done with make room, or a finished torrent would run out of peers to seed to.
        if self.states.len() >= MAX_KNOWN_PEERS {
            let done_with = self
                .states
                .iter()
                .find(|e| matches!(e.value().state, PeerState::NotNeeded))
                .map(|e| *e.key())?;
            self.drop_peer(done_with);
        }
        let Entry::Vacant(e) = self.states.entry(addr) else {
            return None;
        };
        e.insert(Peer {
            addr,
            state: PeerState::Queued,
            stats: Default::default(),
            outgoing_address: Some(addr),
            source,
        });
        up(&self.stats.queued);
        up(&self.stats.seen);
        Some(addr)
    }

    /// Adds a peer that connected to us, live. `Err` if it is connecting or live already.
    pub(crate) fn add_incoming(
        &self,
        addr: SocketAddr,
        tx: PeerTx,
        kind: ConnectionKind,
    ) -> Result<Arc<PeerCountersAtomic>, AlreadyActive> {
        let counters = match self.states.entry(addr) {
            Entry::Occupied(mut e) => {
                let peer = e.get_mut();
                peer.incoming_connection(tx, self, kind)?;
                peer.stats.counters.clone()
            }
            Entry::Vacant(e) => {
                let state = PeerState::Live(LivePeerState::new(tx, kind));
                self.stats.enter(&state);
                up(&self.stats.seen);
                let peer = Peer {
                    addr,
                    state,
                    stats: Default::default(),
                    outgoing_address: None,
                    source: PeerSource::Incoming,
                };
                let counters = peer.stats.counters.clone();
                e.insert(peer);
                counters
            }
        };
        counters
            .incoming_connections
            .fetch_add(1, Ordering::Relaxed);
        Ok(counters)
    }

    pub fn with_peer<R>(&self, addr: SocketAddr, f: impl FnOnce(&Peer) -> R) -> Option<R> {
        self.states.get(&addr).map(|e| f(e.value()))
    }

    /// `_why` names the caller where the table is locked, for reading the code.
    pub fn with_peer_mut<R>(
        &self,
        addr: SocketAddr,
        _why: &'static str,
        f: impl FnOnce(&mut Peer) -> R,
    ) -> Option<R> {
        self.states.get_mut(&addr).map(|mut e| f(e.value_mut()))
    }

    pub fn with_live<R>(&self, addr: SocketAddr, f: impl FnOnce(&LivePeerState) -> R) -> Option<R> {
        self.with_peer(addr, |p| p.get_live().map(f)).flatten()
    }

    pub fn with_live_mut<R>(
        &self,
        addr: SocketAddr,
        why: &'static str,
        f: impl FnOnce(&mut LivePeerState) -> R,
    ) -> Option<R> {
        self.with_peer_mut(addr, why, |p| p.get_live_mut().map(f))
            .flatten()
    }

    pub fn drop_peer(&self, addr: SocketAddr) -> Option<Peer> {
        let (_, p) = self.states.remove(&addr)?;
        self.stats.leave(&p.state);
        Some(p)
    }

    pub fn update_bitfield(
        &self,
        addr: SocketAddr,
        bitfield: BF,
        total_pieces: usize,
    ) -> Option<()> {
        self.with_live_mut(addr, "bitfield", |live| {
            if let Some(a) = &self.availability {
                a.remove(&live.bitfield);
                a.add(&bitfield);
            }
            live.bitfield = bitfield;
            self.update_seeder_flag(live, total_pieces);
        })
    }

    /// Call on every change of a live peer's bitfield: keeps the seeder counts right.
    pub fn update_seeder_flag(&self, live: &mut LivePeerState, total_pieces: usize) {
        let seeder = live.has_full_torrent(total_pieces);
        if seeder != live.seeder {
            live.seeder = seeder;
            self.stats.seeder_changed(seeder);
        }
    }

    /// Moves a queued peer to connecting. `None` when it connected to us while it waited
    /// in the queue, so it is live (or connecting) already.
    pub fn mark_peer_connecting(
        &self,
        addr: SocketAddr,
    ) -> crate::wire::Result<Option<(PeerRx, PeerTx)>> {
        self.with_peer_mut(addr, "connecting", |p| p.start_connecting(self))
            .ok_or(Error::BugPeerNotFound)
    }

    pub fn reset_peer_backoff(&self, addr: SocketAddr) {
        self.with_peer_mut(addr, "backoff", |p| p.stats.backoff = backoff());
    }

    /// Counts a takeover; the download loop cancels the old holder's requests.
    pub(crate) fn on_steal(&self, from: SocketAddr, to: SocketAddr) {
        self.with_peer(to, |p| up(&p.stats.counters.times_i_stole));
        self.with_peer(from, |p| up(&p.stats.counters.times_stolen_from_me));
        up(&self.stats.steals);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOTAL_PIECES: usize = 8;

    fn bits(byte: u8) -> BF {
        BF::from_boxed_slice(vec![byte].into_boxed_slice())
    }

    fn table() -> PeerStates {
        PeerStates {
            live_outgoing_peers: Default::default(),
            stats: Default::default(),
            states: Default::default(),
            availability: None,
        }
    }

    /// A known peer that connected to us; the receiver keeps its channel open.
    fn add_live_peer(peers: &PeerStates, addr: &str) -> (SocketAddr, PeerRx) {
        let addr: SocketAddr = addr.parse().unwrap();
        peers.add_if_not_seen(addr, Default::default()).unwrap();
        let (tx, rx) = unbounded_channel();
        peers.add_incoming(addr, tx, ConnectionKind::Tcp).unwrap();
        (addr, rx)
    }

    fn live_seeders(peers: &PeerStates) -> u32 {
        peers.stats().live_seeders
    }

    #[test]
    fn full_bitfield_counts_as_seeder_and_is_uncounted_on_disconnect() {
        let peers = table();
        let (addr, _rx) = add_live_peer(&peers, "127.0.0.1:1234");
        assert_eq!(live_seeders(&peers), 0);
        peers.update_bitfield(addr, bits(0), TOTAL_PIECES).unwrap();
        assert_eq!(live_seeders(&peers), 0);
        peers
            .update_bitfield(addr, bits(0xff), TOTAL_PIECES)
            .unwrap();
        assert_eq!(live_seeders(&peers), 1);
        // Not counted twice.
        peers
            .update_bitfield(addr, bits(0xff), TOTAL_PIECES)
            .unwrap();
        assert_eq!(live_seeders(&peers), 1);
        peers.drop_peer(addr).unwrap();
        assert_eq!(live_seeders(&peers), 0);
    }

    #[test]
    fn bitfield_completed_piece_by_piece_counts_as_seeder() {
        let peers = table();
        let (addr, _rx) = add_live_peer(&peers, "127.0.0.1:1234");
        peers.update_bitfield(addr, bits(0), TOTAL_PIECES).unwrap();
        for piece in 0..TOTAL_PIECES {
            peers
                .with_live_mut(addr, "test", |live| {
                    live.bitfield.set(piece, true);
                    peers.update_seeder_flag(live, TOTAL_PIECES);
                })
                .unwrap();
            let expected = u32::from(piece == TOTAL_PIECES - 1);
            assert_eq!(live_seeders(&peers), expected);
        }
    }

    #[test]
    fn seeder_is_uncounted_when_peer_leaves_live_state() {
        let peers = table();
        let (addr, _rx) = add_live_peer(&peers, "127.0.0.1:1234");
        peers
            .update_bitfield(addr, bits(0xff), TOTAL_PIECES)
            .unwrap();
        assert_eq!(live_seeders(&peers), 1);
        peers
            .with_peer_mut(addr, "test", |p| p.set_not_needed(&peers))
            .unwrap();
        assert_eq!(live_seeders(&peers), 0);
    }

    #[test]
    fn seeders_are_counted_per_peer() {
        let peers = table();
        let (a, _rx_a) = add_live_peer(&peers, "127.0.0.1:1234");
        let (b, _rx_b) = add_live_peer(&peers, "127.0.0.1:1235");
        peers.update_bitfield(a, bits(0xff), TOTAL_PIECES).unwrap();
        peers.update_bitfield(b, bits(0), TOTAL_PIECES).unwrap();
        assert_eq!(live_seeders(&peers), 1);
        peers.update_bitfield(b, bits(0xff), TOTAL_PIECES).unwrap();
        assert_eq!(live_seeders(&peers), 2);
        peers.drop_peer(a).unwrap();
        assert_eq!(live_seeders(&peers), 1);
    }

    #[test]
    fn queued_peer_that_connected_to_us_is_not_dialed() {
        // A peer waits in the dial queue, then connects to us first. When its turn comes,
        // it is left alone: no error, and it stays live.
        let peers = table();
        let (addr, _rx) = add_live_peer(&peers, "127.0.0.1:1234");
        assert!(peers.mark_peer_connecting(addr).unwrap().is_none());
        assert!(peers.with_live(addr, |_| ()).is_some());
        assert_eq!(peers.stats().live, 1);
    }

    #[test]
    fn a_peer_new_to_us_that_connects_counts_once() {
        let peers = table();
        let (tx, _rx) = unbounded_channel();
        let addr: SocketAddr = "127.0.0.1:1236".parse().unwrap();
        peers
            .add_incoming(addr, tx.clone(), ConnectionKind::Utp)
            .unwrap();
        let s = peers.stats();
        assert_eq!((s.seen, s.live, s.live_utp), (1, 1, 1));
        assert!(peers.add_incoming(addr, tx, ConnectionKind::Utp).is_err());
        assert_eq!(peers.stats().live, 1);
    }
}
