//! The peer table of a running torrent: every peer we know of, its state (queued,
//! connecting, live, dead, not needed), what a live one has, its counters and backoff,
//! and counts by state for the torrent and the session.
//!
//! The table is shared (the detail view, peer exchange, connections); the download loop
//! keeps each live peer's download side itself.

use crate::pieces::BF;
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::Duration,
};

use backon::{BackoffBuilder, ExponentialBackoff, ExponentialBuilder};
use dashmap::{DashMap, mapref::entry::Entry};
use serde::Serialize;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tracing::debug;

use crate::net::ConnectionKind;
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
    /// How fast it answers a request, in ms, smoothed; 0 until it has answered one asked
    /// while nothing else was waiting on it (the download loop keeps this).
    pub response_ms: AtomicU32,
}

impl PeerCountersAtomic {
    /// One timed request came back: blends it into `response_ms`, a quarter at a time.
    pub fn note_response(&self, took: std::time::Duration) {
        let ms = u32::try_from(took.as_millis()).unwrap_or(u32::MAX).max(1);
        let old = self.response_ms.load(Ordering::Relaxed);
        let new = if old == 0 { ms } else { old - old / 4 + ms / 4 };
        self.response_ms.store(new.max(1), Ordering::Relaxed);
    }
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
    /// Name and encryption come from the wire (`WireHandler::peer_info`).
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
    /// Its extension handshake named hole punching (BEP 55), and we speak it with this
    /// torrent: it can be a relay for us, and we for it.
    pub holepunch: bool,
    /// Its extension handshake said it only uploads (BEP 21): a partial seed, or a seed
    /// of the files it picked. It counts as a seed in peer exchange.
    pub upload_only: bool,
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
            holepunch: false,
            upload_only: false,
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
    /// The peer whose peer exchange named it as speaking hole punching: if dialing it fails,
    /// that peer can be asked for a rendezvous (BEP 55).
    pub introducer: Option<SocketAddr>,
    /// It had every piece when it was last live: once we have them too, there is nothing to
    /// trade, and dialing it again only wastes a connection.
    pub seed: bool,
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

    /// Moves it to `new`, keeping the counts and the rarest-first counts right. Returns the
    /// old state.
    pub fn set_state(&mut self, new: PeerState, table: &PeerStates) -> PeerState {
        if let PeerState::Live(l) = &self.state {
            self.seed = l.seeder;
        }
        table.leaving(&self.state);
        table.stats.leave(&self.state);
        table.stats.enter(&new);
        std::mem::replace(&mut self.state, new)
    }

    /// We reached it by dialing it.
    fn dialed(&self) -> bool {
        self.stats
            .counters
            .outgoing_connections
            .load(Ordering::Relaxed)
            > 0
    }

    /// Where other peers can reach it, and its flags, for peer exchange; `None` if it isn't
    /// live or nobody could reach it. A peer we dialed is reachable where we dialed it. One
    /// that connected to us may be behind a router: it is named only if it speaks hole
    /// punching, at the address a rendezvous through us finds it under (see
    /// [`PeerStates::find_for_rendezvous`]): where its uTP comes from, or for TCP where it
    /// listens.
    fn pex_entry(&self, total_pieces: usize) -> Option<(SocketAddr, u8)> {
        use crate::wire::msg::ext::pex_flags as f;
        // A web seed's address is made up: nobody else can dial it.
        if crate::webseed::is_web_seed(self.addr) {
            return None;
        }
        let live = self.get_live()?;
        let utp = live.connection_kind == ConnectionKind::Utp;
        let mut flags = 0;
        for (on, flag) in [
            (live.holepunch, f::HOLEPUNCH),
            (utp, f::UTP),
            (
                live.upload_only || live.has_full_torrent(total_pieces),
                f::SEED,
            ),
            (live.crypto != WireCrypto::Plain, f::ENCRYPTION),
        ] {
            if on {
                flags |= flag;
            }
        }
        if self.dialed() {
            return Some((self.outgoing_address?, flags | f::REACHABLE));
        }
        if !live.holepunch {
            return None;
        }
        Some((self.punch_address()?, flags))
    }

    /// Where its uTP reaches it: the address its uTP connection comes from, or for TCP the
    /// port it listens on (its uTP port too, unless a router changes it).
    pub fn punch_address(&self) -> Option<SocketAddr> {
        match self.get_live().map(|l| l.connection_kind) {
            Some(ConnectionKind::Utp) => Some(self.addr),
            _ => self.outgoing_address,
        }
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
    pub stats: AggregatePeerStatsAtomic,
    pub states: DashMap<SocketAddr, Peer>,
    /// How many live peers have each piece, for the picker's rarest first. Kept with every
    /// live peer's bitfield: added when it comes or grows, removed when the peer leaves.
    pub availability: Option<Arc<dyn PieceAvailability>>,
}

impl Drop for PeerStates {
    fn drop(&mut self) {
        for p in self.states.iter() {
            self.leaving(&p.state);
            self.stats.leave(&p.state);
        }
    }
}

/// Shards of a torrent's peer table. DashMap's default is four per CPU thread, each padded
/// to a cache line: 8 to 16 KB per torrent on a desktop CPU, kept even by a seed with no
/// peers. A torrent's table is small and its users few; four shards are plenty.
const PEER_TABLE_SHARDS: usize = 4;

/// An empty peer table.
pub(crate) fn peer_table() -> DashMap<SocketAddr, Peer> {
    DashMap::with_shard_amount(PEER_TABLE_SHARDS)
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
    /// peers we still need). `seeding`: we have every piece, so seeds are of no use to us.
    pub fn add_if_not_seen(
        &self,
        addr: SocketAddr,
        source: PeerSource,
        seeding: bool,
    ) -> Option<SocketAddr> {
        // Most addresses that trackers, the DHT and peer exchange name are known already.
        // `entry` reserves room before it looks, and on a table where peers come and go
        // that grew or rebuilt it again and again: memory the allocator never gave back.
        if self.states.contains_key(&addr) {
            return None;
        }
        // Any peer can name addresses in its peer exchange, so those get half the table at
        // most: the rest stays for what trackers and the DHT find.
        let waiting = self.stats.queued.load(Ordering::Relaxed) as usize
            + self.stats.dead.load(Ordering::Relaxed) as usize;
        if source == PeerSource::Pex && waiting >= MAX_KNOWN_PEERS / 2 {
            return None;
        }
        // A bounded table: unreachable peers leave after a few failed dials, and peers we
        // are done with make room, or a finished torrent would run out of peers to seed to.
        // While seeding, a seed we let go stays: forgotten, the next tracker reply or peer
        // exchange that names it has us dial it again, only to part at once (thousands of
        // times an hour in a swarm of seeds).
        if self.states.len() >= MAX_KNOWN_PEERS {
            let done_with = |seed_too: bool| {
                self.states
                    .iter()
                    .find(|e| {
                        let p = e.value();
                        matches!(p.state, PeerState::NotNeeded) && (seed_too || !p.seed)
                    })
                    .map(|e| *e.key())
            };
            let done_with =
                done_with(false).or_else(|| (!seeding).then(|| done_with(true)).flatten())?;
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
            introducer: None,
            seed: false,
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
                    introducer: None,
                    seed: false,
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

    /// Our live peers others can reach, with their flags, for peer exchange.
    pub fn pex_peers(&self, total_pieces: usize, out: &mut HashMap<SocketAddr, u8>) {
        out.clear();
        for p in self.states.iter() {
            if let Some((addr, flags)) = p.value().pex_entry(total_pieces) {
                out.insert(addr, flags);
            }
        }
    }

    /// The live peer a rendezvous names (BEP 55): by its address, or by the one our peer
    /// exchange gave for it (see [`Peer::pex_entry`]). Its key in the table, and whether it
    /// speaks hole punching.
    pub fn find_for_rendezvous(&self, addr: SocketAddr) -> Option<(SocketAddr, bool)> {
        let holepunch = |p: &Peer| p.get_live().map(|l| (p.addr, l.holepunch));
        if let Some(found) = self.with_peer(addr, holepunch).flatten() {
            return Some(found);
        }
        self.states
            .iter()
            .find(|p| p.value().get_live().is_some() && p.value().punch_address() == Some(addr))
            .and_then(|p| holepunch(p.value()))
    }

    /// Forgets a peer that waits to be dialed and never will be.
    pub fn drop_queued(&self, addr: SocketAddr) {
        if let Some((_, p)) = self
            .states
            .remove_if(&addr, |_, p| matches!(p.state, PeerState::Queued))
        {
            self.stats.leave(&p.state);
        }
    }

    /// Forgets a peer we are done with if the table is at its limit.
    pub fn drop_if_full(&self, addr: SocketAddr) {
        if self.states.len() > MAX_KNOWN_PEERS
            && let Some((_, p)) = self
                .states
                .remove_if(&addr, |_, p| matches!(p.state, PeerState::NotNeeded))
        {
            self.stats.leave(&p.state);
        }
    }

    /// Connections open or being opened to the household `addr` belongs to (see
    /// [`crate::net::household`]).
    pub fn household_size(&self, addr: std::net::IpAddr) -> usize {
        let home = crate::net::household(addr);
        self.states
            .iter()
            .filter(|p| matches!(p.state, PeerState::Live(_) | PeerState::Connecting(_)))
            .filter(|p| crate::net::household(p.addr.ip()) == home)
            .count()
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
            stats: Default::default(),
            states: peer_table(),
            availability: None,
        }
    }

    /// A known peer that connected to us; the receiver keeps its channel open.
    fn add_live_peer(peers: &PeerStates, addr: &str) -> (SocketAddr, PeerRx) {
        let addr: SocketAddr = addr.parse().unwrap();
        peers
            .add_if_not_seen(addr, Default::default(), false)
            .unwrap();
        let (tx, rx) = unbounded_channel();
        peers.add_incoming(addr, tx, ConnectionKind::Tcp).unwrap();
        (addr, rx)
    }

    fn live_seeders(peers: &PeerStates) -> u32 {
        peers.stats().live_seeders
    }

    #[test]
    fn made_up_peers_cannot_fill_the_table() {
        let peers = table();
        let addr = |i: usize| SocketAddr::from(([203, 0, (i >> 8) as u8, i as u8], 6881));
        let added = (0..2 * MAX_KNOWN_PEERS)
            .filter(|&i| {
                peers
                    .add_if_not_seen(addr(i), PeerSource::Pex, false)
                    .is_some()
            })
            .count();
        assert_eq!(added, MAX_KNOWN_PEERS / 2);
        // What a tracker finds still fits.
        assert!(
            peers
                .add_if_not_seen(addr(60_000), PeerSource::Tracker, false)
                .is_some()
        );
        // One that is never dialed makes room for another.
        peers.drop_queued(addr(0));
        peers.drop_queued(addr(1));
        assert_eq!(peers.states.len(), added - 1);
        assert_eq!(peers.stats().queued as usize, added - 1);
        assert!(
            peers
                .add_if_not_seen(addr(50_000), PeerSource::Pex, false)
                .is_some()
        );
    }

    #[test]
    fn peers_that_came_and_left_are_forgotten_once_the_table_is_full() {
        let peers = table();
        let addr = |i: usize| SocketAddr::from(([203, 0, (i >> 8) as u8, i as u8], 6881));
        for i in 0..2 * MAX_KNOWN_PEERS {
            let (tx, _rx) = unbounded_channel();
            peers
                .add_incoming(addr(i), tx, ConnectionKind::Tcp)
                .unwrap();
            peers
                .states
                .get_mut(&addr(i))
                .unwrap()
                .set_state(PeerState::NotNeeded, &peers);
            peers.drop_if_full(addr(i));
        }
        assert_eq!(peers.states.len(), MAX_KNOWN_PEERS);
    }

    #[test]
    fn connections_are_counted_by_address() {
        let peers = table();
        let mut open = Vec::new();
        for a in ["203.0.113.5:1", "203.0.113.5:2", "203.0.113.6:1"] {
            open.push(add_live_peer(&peers, a));
        }
        for a in [
            "[2001:db8:1:2::1]:1",
            "[2001:db8:1:2:ffff::9]:1",
            "[2001:db8:1:3::1]:1",
        ] {
            open.push(add_live_peer(&peers, a));
        }
        let n = |a: &str| peers.household_size(a.parse().unwrap());
        assert_eq!(n("203.0.113.5"), 2);
        assert_eq!(n("::ffff:203.0.113.6"), 1);
        assert_eq!(n("2001:db8:1:2::7"), 2);
        assert_eq!(n("198.51.100.1"), 0);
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
    fn a_full_table_keeps_seeds_we_let_go_while_seeding() {
        let peers = table();
        let let_go = |addr: SocketAddr, seed: bool| {
            let (tx, _rx) = unbounded_channel();
            peers
                .add_if_not_seen(addr, Default::default(), false)
                .unwrap();
            peers.add_incoming(addr, tx, ConnectionKind::Tcp).unwrap();
            let b = if seed { bits(0xff) } else { bits(0x0f) };
            peers.update_bitfield(addr, b, TOTAL_PIECES).unwrap();
            peers
                .with_peer_mut(addr, "test", |p| p.set_not_needed(&peers))
                .unwrap();
        };
        let addr = |i: usize| SocketAddr::from(([10, 0, (i >> 8) as u8, i as u8], 6881));
        for i in 0..MAX_KNOWN_PEERS - 1 {
            let_go(addr(i), true);
        }
        let leecher = addr(MAX_KNOWN_PEERS - 1);
        let_go(leecher, false);
        assert!(peers.with_peer(addr(0), |p| p.seed).unwrap());

        // A new peer takes the place of one that isn't a seed first.
        let new = |i: usize| SocketAddr::from(([192, 0, 2, i as u8], 6881));
        assert!(
            peers
                .add_if_not_seen(new(1), Default::default(), true)
                .is_some()
        );
        assert!(peers.with_peer(leecher, |_| ()).is_none());
        // Seeding, with only seeds to let go: the seeds stay, and the newcomer waits.
        peers
            .with_peer_mut(new(1), "test", |p| p.set_not_needed(&peers))
            .unwrap();
        peers
            .with_peer_mut(new(1), "test", |p| p.seed = true)
            .unwrap();
        assert!(
            peers
                .add_if_not_seen(new(2), Default::default(), true)
                .is_none()
        );
        assert_eq!(peers.states.len(), MAX_KNOWN_PEERS);
        // Downloading, a seed we let go makes room as before.
        assert!(
            peers
                .add_if_not_seen(new(2), Default::default(), false)
                .is_some()
        );
        assert_eq!(peers.states.len(), MAX_KNOWN_PEERS);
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

    #[test]
    fn peer_exchange_names_reachable_and_punchable_peers() {
        use crate::wire::msg::ext::pex_flags as f;
        let peers = table();
        let addr = |s: &str| -> SocketAddr { s.parse().unwrap() };
        let mut rxs = Vec::new();
        let mut live = |a: &str, kind, holepunch| {
            let (tx, rx) = unbounded_channel();
            rxs.push(rx);
            peers.add_incoming(addr(a), tx, kind).unwrap();
            peers.with_live_mut(addr(a), "test", |l| l.holepunch = holepunch);
        };
        // Dialed by us: reachable where we dialed it.
        live("198.51.100.1:1000", ConnectionKind::Tcp, false);
        peers.with_peer_mut(addr("198.51.100.1:1000"), "test", |p| {
            p.outgoing_address = Some(p.addr);
            p.stats
                .counters
                .outgoing_connections
                .store(1, Ordering::Relaxed);
        });
        // Came to us over uTP, speaks hole punching: named where its uTP comes from.
        live("198.51.100.2:2000", ConnectionKind::Utp, true);
        // Came to us over TCP, speaks hole punching: named where it listens.
        live("198.51.100.3:3000", ConnectionKind::Tcp, true);
        peers.with_peer_mut(addr("198.51.100.3:3000"), "test", |p| {
            p.outgoing_address = Some(addr("198.51.100.3:6881"))
        });
        // Came to us and can't be punched: not named.
        live("198.51.100.4:4000", ConnectionKind::Utp, false);
        // Over TCP without a listen port: nowhere to name it.
        live("198.51.100.5:5000", ConnectionKind::Tcp, true);

        let mut out = HashMap::new();
        peers.pex_peers(TOTAL_PIECES, &mut out);
        let want: HashMap<SocketAddr, u8> = [
            (addr("198.51.100.1:1000"), f::REACHABLE),
            (addr("198.51.100.2:2000"), f::HOLEPUNCH | f::UTP),
            (addr("198.51.100.3:6881"), f::HOLEPUNCH),
        ]
        .into();
        assert_eq!(out, want);

        // A rendezvous finds a peer by its address or by the one peer exchange gave.
        let find = |a| peers.find_for_rendezvous(addr(a));
        assert_eq!(
            find("198.51.100.2:2000"),
            Some((addr("198.51.100.2:2000"), true))
        );
        assert_eq!(
            find("198.51.100.3:6881"),
            Some((addr("198.51.100.3:3000"), true))
        );
        assert_eq!(
            find("198.51.100.4:4000"),
            Some((addr("198.51.100.4:4000"), false))
        );
        assert_eq!(find("198.51.100.9:9000"), None);
        // Not once it left.
        peers
            .with_peer_mut(addr("198.51.100.3:3000"), "test", |p| {
                p.set_not_needed(&peers)
            })
            .unwrap();
        assert_eq!(find("198.51.100.3:6881"), None);
    }
}
