//! Membrane's own DHT (BEP 5), as a read-only node (BEP 43).
//!
//! Behind CGNAT nobody can reach us, so we don't ask to be in other nodes' tables: we only
//! look things up. A lookup asks the closest nodes we know for the closest nodes they know,
//! a few at a time, until the K closest that answer have all answered; for `get_peers` they
//! hand out peers along the way, and those go to the torrent at once.
//!
//! What makes it fast from a cold or saved start:
//! - Bootstrap routers and saved nodes are asked right away, many at once, with no separate
//!   bootstrap phase to wait for.
//! - A node that hasn't answered in a second frees its slot for the next one (it still counts
//!   if it answers later); only after four seconds is it a miss. On a typical line about
//!   45 % of nodes from other tables are gone, and waiting the full time for each of those
//!   is most of a lookup.
//!
//! One task owns the socket and all the state; the rest of the engine talks to it through
//! a channel.

mod krpc;
mod store;
mod table;

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::Context;
use tokio::sync::mpsc;
use tokio_stream::wrappers::UnboundedReceiverStream;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use crate::meta::Id20;
use crate::net::socket::UdpSocket;
use krpc::{Message, Query};
use table::{K, Table, distance};

/// Queries in flight per lookup, not counting nodes that are only slow.
const ALPHA: usize = 4;
/// Bootstrap routers (no id known yet) asked at once per lookup.
const SEEDS_IN_FLIGHT: usize = 16;
/// Candidates a lookup keeps; farther ones are dropped.
const MAX_CANDIDATES: usize = 64;
/// No answer by now: the node's slot goes to the next one.
const SOFT_TIMEOUT: Duration = Duration::from_millis(600);
/// No answer by now: a miss.
const HARD_TIMEOUT: Duration = Duration::from_secs(4);
/// With this many peers found, a torrent's lookup repeats only every [`RERUN_SLOW`].
const ENOUGH_PEERS: usize = 8;
const RERUN_FAST: Duration = Duration::from_secs(60);
const RERUN_SLOW: Duration = Duration::from_secs(5 * 60);
/// A lookup that got no answer at all (bootstrap not resolved yet, or no network).
const RERUN_NOTHING: Duration = Duration::from_secs(5);
const SAVE_EVERY: Duration = Duration::from_secs(5 * 60);
const REFRESH_EVERY: Duration = Duration::from_secs(15 * 60);
const REFRESH_SMALL: Duration = Duration::from_secs(60);
const TOKEN_EVERY: Duration = Duration::from_secs(5 * 60);
const TICK: Duration = Duration::from_millis(100);

pub const DEFAULT_BOOTSTRAP: &[&str] = &[
    "router.bittorrent.com:6881",
    "dht.transmissionbt.com:6881",
    "router.utorrent.com:6881",
    "dht.libtorrent.org:25401",
];

/// Where the table is saved between runs. No file: nothing is saved.
#[derive(Clone, Debug, Default)]
pub struct DhtPersistenceConfig {
    pub config_filename: Option<PathBuf>,
}

pub struct DhtConfig {
    /// Bootstrap nodes (host:port); [`DEFAULT_BOOTSTRAP`] if `None`.
    pub bootstrap: Option<Vec<String>>,
    /// This port, else the saved one, else any.
    pub port: Option<u16>,
    pub ipv4_only: bool,
    pub persistence: Option<DhtPersistenceConfig>,
    pub cancel: CancellationToken,
}

enum Cmd {
    GetPeers {
        info_hash: Id20,
        announce_port: Option<u16>,
        tx: mpsc::UnboundedSender<SocketAddr>,
    },
    Seeds(Vec<SocketAddr>),
}

/// A handle on the DHT; the DHT stops when the last handle is dropped or on cancel.
pub struct Dht {
    tx: mpsc::UnboundedSender<Cmd>,
    nodes: Arc<AtomicUsize>,
    port: u16,
}

impl Dht {
    pub async fn start(cfg: DhtConfig) -> anyhow::Result<Self> {
        let path = cfg.persistence.and_then(|p| p.config_filename);
        let saved = path.as_deref().and_then(store::load).unwrap_or_default();
        let me = saved.id.unwrap_or_else(|| Id20(rand::random()));
        let ip: IpAddr = if cfg.ipv4_only {
            Ipv4Addr::UNSPECIFIED.into()
        } else {
            Ipv6Addr::UNSPECIFIED.into()
        };
        let bind = |port| UdpSocket::bind(SocketAddr::new(ip, port), true);
        let sock = match cfg.port.or(saved.port).map(bind) {
            Some(Ok(s)) => s,
            // The saved port may be taken by now; an explicit one is an error.
            Some(Err(e)) if cfg.port.is_some() => {
                return Err(e).context("error binding the DHT port");
            }
            _ => bind(0).context("error binding the DHT port")?,
        };
        let port = sock.local_addr().port();

        let mut table = Table::new(me);
        for (id, addr) in &saved.nodes {
            if addr.is_ipv4() {
                table.add(*id, *addr, false);
            }
        }
        let nodes = Arc::new(AtomicUsize::new(table.len()));
        let (tx, rx) = mpsc::unbounded_channel();

        let hosts = cfg
            .bootstrap
            .unwrap_or_else(|| DEFAULT_BOOTSTRAP.iter().map(|s| s.to_string()).collect());
        let seeds_tx = tx.clone();
        tokio::spawn(async move {
            let each = hosts.into_iter().map(|h| {
                let tx = seeds_tx.clone();
                async move {
                    match tokio::net::lookup_host(&h).await {
                        Ok(a) => {
                            let _ = tx.send(Cmd::Seeds(a.filter(SocketAddr::is_ipv4).collect()));
                        }
                        Err(e) => debug!("DHT bootstrap {h}: {e}"),
                    }
                }
            });
            futures::future::join_all(each).await;
        });

        let now = Instant::now();
        let worker = Worker {
            sock,
            me,
            table,
            nodes: nodes.clone(),
            seeds: Vec::new(),
            pending: HashMap::new(),
            next_tid: rand::random(),
            next_id: 0,
            lookups: HashMap::new(),
            searches: HashMap::new(),
            refresh: None,
            next_refresh: now,
            secret: rand::random(),
            old_secret: rand::random(),
            next_token: now + TOKEN_EVERY,
            path,
            next_save: now + SAVE_EVERY,
        };
        tokio::spawn(worker.run(rx, cfg.cancel));
        Ok(Self { tx, nodes, port })
    }

    /// Peers for `info_hash`, as they are found, for as long as the stream is kept; with
    /// `announce_port`, we also tell the closest nodes we have the torrent.
    pub fn get_peers(
        &self,
        info_hash: Id20,
        announce_port: Option<u16>,
    ) -> UnboundedReceiverStream<SocketAddr> {
        let (tx, rx) = mpsc::unbounded_channel();
        let _ = self.tx.send(Cmd::GetPeers {
            info_hash,
            announce_port,
            tx,
        });
        UnboundedReceiverStream::new(rx)
    }

    /// Nodes in the routing table.
    pub fn node_count(&self) -> usize {
        self.nodes.load(Ordering::Relaxed)
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    New,
    Sent,
    /// Past the soft timeout: skipped, but an answer still counts.
    Slow,
    Done,
    Failed,
}

struct Cand {
    id: Id20,
    addr: SocketAddr,
    state: State,
    token: Option<Vec<u8>>,
}

struct Lookup {
    target: Id20,
    /// The torrent search it serves (`get_peers`); `None`: `find_node`.
    search: Option<u64>,
    /// Sorted by distance to `target`.
    cands: Vec<Cand>,
    /// Addresses with no id yet (bootstrap routers), still to ask.
    seeds: Vec<SocketAddr>,
    asked: HashSet<SocketAddr>,
    flying: usize,
    seeds_flying: usize,
    answers: usize,
}

impl Lookup {
    fn add_cand(&mut self, id: Id20, addr: SocketAddr, state: State, token: Option<Vec<u8>>) {
        if let Some(c) = self.cands.iter_mut().find(|c| c.addr == addr) {
            if state == State::Done {
                c.id = id;
                c.state = state;
                c.token = token;
            }
            return;
        }
        if self.cands.iter().any(|c| c.id == id)
            || (state == State::New && self.asked.contains(&addr))
        {
            return;
        }
        let d = distance(&id, &self.target);
        let at = self
            .cands
            .partition_point(|c| distance(&c.id, &self.target) <= d);
        if at >= MAX_CANDIDATES {
            return;
        }
        self.cands.insert(
            at,
            Cand {
                id,
                addr,
                state,
                token,
            },
        );
        self.cands.truncate(MAX_CANDIDATES);
    }
}

struct Search {
    info_hash: Id20,
    announce_port: Option<u16>,
    tx: mpsc::UnboundedSender<SocketAddr>,
    found: HashSet<SocketAddr>,
    lookup: Option<u64>,
    next_run: Instant,
}

struct Pending {
    addr: SocketAddr,
    lookup: Option<u64>,
    seed: bool,
    sent: Instant,
    slow: bool,
}

struct Worker {
    sock: UdpSocket,
    me: Id20,
    table: Table,
    nodes: Arc<AtomicUsize>,
    /// Resolved bootstrap addresses.
    seeds: Vec<SocketAddr>,
    pending: HashMap<u16, Pending>,
    next_tid: u16,
    next_id: u64,
    lookups: HashMap<u64, Lookup>,
    searches: HashMap<u64, Search>,
    /// The running `find_node` on our own id, which fills the table near us.
    refresh: Option<u64>,
    next_refresh: Instant,
    secret: [u8; 16],
    old_secret: [u8; 16],
    next_token: Instant,
    path: Option<PathBuf>,
    next_save: Instant,
}

impl Worker {
    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Cmd>, cancel: CancellationToken) {
        let mut buf = vec![0u8; 2048];
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                r = self.sock.recv_from(&mut buf) => match r {
                    Ok((n, from)) => self.on_packet(&buf[..n], from),
                    // Windows reports an ICMP "port unreachable" from an earlier send here.
                    Err(e) => debug!("DHT recv: {e}"),
                },
                c = rx.recv() => match c {
                    Some(c) => self.on_cmd(c),
                    None => break,
                },
                _ = tick.tick() => self.on_tick(),
            }
        }
        self.save();
    }

    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn send(&mut self, addr: SocketAddr, q: &Query<'_>, lookup: Option<u64>, seed: bool) -> bool {
        if !addr.is_ipv4() {
            return false;
        }
        let mut tid = self.next_tid;
        while self.pending.contains_key(&tid) {
            tid = tid.wrapping_add(1);
        }
        self.next_tid = tid.wrapping_add(1);
        let pkt = krpc::query(tid, &self.me, q);
        if let Err(e) = self.sock.try_send_to(&pkt, addr) {
            debug!("DHT send to {addr}: {e}");
            return false;
        }
        self.pending.insert(
            tid,
            Pending {
                addr,
                lookup,
                seed,
                sent: Instant::now(),
                slow: false,
            },
        );
        true
    }

    fn on_cmd(&mut self, c: Cmd) {
        match c {
            Cmd::GetPeers {
                info_hash,
                announce_port,
                tx,
            } => {
                let id = self.id();
                self.searches.insert(
                    id,
                    Search {
                        info_hash,
                        announce_port,
                        tx,
                        found: HashSet::new(),
                        lookup: None,
                        next_run: Instant::now(),
                    },
                );
                self.run_search(id);
            }
            Cmd::Seeds(addrs) => {
                let new: Vec<SocketAddr> = addrs
                    .into_iter()
                    .filter(|a| !self.seeds.contains(a))
                    .collect();
                self.seeds.extend(&new);
                if self.table.good() >= K {
                    return;
                }
                let ids: Vec<u64> = self.lookups.keys().copied().collect();
                for lid in ids {
                    if let Some(l) = self.lookups.get_mut(&lid) {
                        l.seeds.extend(new.iter().filter(|a| !l.asked.contains(a)));
                    }
                    self.step(lid);
                }
                let now = Instant::now();
                for s in self.searches.values_mut() {
                    if s.lookup.is_none() && s.found.is_empty() {
                        s.next_run = now;
                    }
                }
                if self.refresh.is_none() {
                    self.next_refresh = now;
                }
            }
        }
    }

    fn start_lookup(&mut self, target: Id20, search: Option<u64>) -> u64 {
        let lid = self.id();
        let mut l = Lookup {
            target,
            search,
            cands: Vec::new(),
            seeds: Vec::new(),
            asked: HashSet::new(),
            flying: 0,
            seeds_flying: 0,
            answers: 0,
        };
        for (id, addr) in self.table.closest(&target, 2 * K) {
            l.add_cand(id, addr, State::New, None);
        }
        if self.table.good() < K {
            l.seeds = self.seeds.clone();
            // Popped from the end: ask them in the order given.
            l.seeds.reverse();
        }
        self.lookups.insert(lid, l);
        self.step(lid);
        lid
    }

    fn run_search(&mut self, sid: u64) {
        let Some(s) = self.searches.get(&sid) else {
            return;
        };
        let target = s.info_hash;
        let lid = self.start_lookup(target, Some(sid));
        // `start_lookup` may have finished it already (nothing to ask).
        if self.lookups.contains_key(&lid)
            && let Some(s) = self.searches.get_mut(&sid)
        {
            s.lookup = Some(lid);
        }
    }

    /// Sends what the lookup can send now, and ends it once it's done.
    fn step(&mut self, lid: u64) {
        let Some(mut l) = self.lookups.remove(&lid) else {
            return;
        };
        while l.seeds_flying < SEEDS_IN_FLIGHT {
            let Some(a) = l.seeds.pop() else { break };
            if l.asked.insert(a) && self.send_query(&l, a, lid, true) {
                l.seeds_flying += 1;
            }
        }
        let mut live = 0;
        let mut open = false;
        let mut slow = false;
        for i in 0..l.cands.len() {
            if live >= K {
                break;
            }
            match l.cands[i].state {
                State::Failed => {}
                State::Slow => slow = true,
                State::Done => live += 1,
                State::Sent => {
                    live += 1;
                    open = true;
                }
                State::New => {
                    if l.flying >= ALPHA {
                        live += 1;
                        open = true;
                        continue;
                    }
                    let addr = l.cands[i].addr;
                    l.asked.insert(addr);
                    if self.send_query(&l, addr, lid, false) {
                        l.cands[i].state = State::Sent;
                        l.flying += 1;
                        live += 1;
                        open = true;
                    } else {
                        l.cands[i].state = State::Failed;
                    }
                }
            }
        }
        let seeds_left = !l.seeds.is_empty() || l.seeds_flying > 0;
        let done = !open && (live >= K || (!seeds_left && !slow));
        if done {
            self.finish(l);
        } else {
            self.lookups.insert(lid, l);
        }
    }

    fn send_query(&mut self, l: &Lookup, addr: SocketAddr, lid: u64, seed: bool) -> bool {
        let target = l.target;
        let q = if l.search.is_some() {
            Query::GetPeers(&target)
        } else {
            Query::FindNode(&target)
        };
        self.send(addr, &q, Some(lid), seed)
    }

    fn finish(&mut self, l: Lookup) {
        let now = Instant::now();
        let Some(sid) = l.search else {
            self.refresh = None;
            let every = if self.table.good() < K {
                REFRESH_SMALL
            } else {
                REFRESH_EVERY
            };
            self.next_refresh = now + every;
            return;
        };
        let Some(s) = self.searches.get_mut(&sid) else {
            return;
        };
        s.lookup = None;
        s.next_run = now
            + if l.answers == 0 {
                RERUN_NOTHING
            } else if s.found.len() >= ENOUGH_PEERS {
                RERUN_SLOW
            } else {
                RERUN_FAST
            };
        let (info_hash, port) = (s.info_hash, s.announce_port);
        if let Some(port) = port {
            for c in l.cands.iter().filter(|c| c.state == State::Done).take(K) {
                if let Some(token) = &c.token {
                    let q = Query::AnnouncePeer {
                        info_hash: &info_hash,
                        port,
                        token,
                    };
                    self.send(c.addr, &q, None, false);
                }
            }
        }
    }

    fn on_packet(&mut self, pkt: &[u8], from: SocketAddr) {
        match krpc::parse(pkt) {
            Some(Message::Response(tid, r)) => self.on_answer(tid, from, Some(r)),
            Some(Message::Error(tid)) => self.on_answer(tid, from, None),
            Some(Message::Query(q)) => {
                let out = self.answer(&q, from);
                let _ = self.sock.try_send_to(&out, from);
            }
            None => {}
        }
    }

    fn on_answer(&mut self, tid: u16, from: SocketAddr, r: Option<krpc::Response>) {
        match self.pending.get(&tid) {
            Some(p) if p.addr == from => {}
            _ => return,
        }
        let Some(p) = self.pending.remove(&tid) else {
            return;
        };
        if let Some(r) = &r {
            self.table.add(r.id, from, true);
            for &(id, addr) in &r.nodes {
                self.table.add(id, addr, false);
            }
        }
        let Some(lid) = p.lookup else { return };
        let Some(l) = self.lookups.get_mut(&lid) else {
            return;
        };
        if !p.slow {
            if p.seed {
                l.seeds_flying -= 1;
            } else {
                l.flying -= 1;
            }
        }
        l.answers += 1;
        match r {
            Some(r) => {
                l.add_cand(r.id, from, State::Done, r.token);
                for (id, addr) in r.nodes {
                    if id != self.me {
                        l.add_cand(id, addr, State::New, None);
                    }
                }
                if let Some(s) = l.search.and_then(|sid| self.searches.get_mut(&sid)) {
                    for v in r.values {
                        if s.found.insert(v) {
                            let _ = s.tx.send(v);
                        }
                    }
                }
            }
            None => {
                if let Some(c) = l.cands.iter_mut().find(|c| c.addr == from) {
                    c.state = State::Done;
                }
            }
        }
        self.step(lid);
    }

    fn token(&self, secret: &[u8; 16], ip: IpAddr) -> [u8; 8] {
        let mut h = crate::meta::sha1::Sha1::new();
        h.update(secret);
        match ip {
            IpAddr::V4(v4) => h.update(&v4.octets()),
            IpAddr::V6(v6) => h.update(&v6.octets()),
        }
        let d = h.finish();
        d[..8].try_into().expect("a SHA-1 is 20 bytes")
    }

    /// Our answer to another node's query. We are read-only, so few should come: nodes we
    /// asked something sometimes ask back.
    fn answer(&self, q: &krpc::Incoming<'_>, from: SocketAddr) -> Vec<u8> {
        match q.method {
            b"ping" => krpc::reply(q.tid, &self.me, &[], None),
            b"find_node" => match q.target {
                Some(t) => krpc::reply(q.tid, &self.me, &self.table.closest(&t, K), None),
                None => krpc::error(q.tid, 203, "no target"),
            },
            b"get_peers" => match q.info_hash {
                Some(ih) => {
                    let token = self.token(&self.secret, from.ip());
                    krpc::reply(q.tid, &self.me, &self.table.closest(&ih, K), Some(&token))
                }
                None => krpc::error(q.tid, 203, "no info_hash"),
            },
            b"announce_peer" => {
                let ip = from.ip();
                let ok = q.token.is_some_and(|t| {
                    t == self.token(&self.secret, ip) || t == self.token(&self.old_secret, ip)
                });
                // Read-only: we keep no peers, but a valid announce gets its answer.
                if ok {
                    krpc::reply(q.tid, &self.me, &[], None)
                } else {
                    krpc::error(q.tid, 203, "bad token")
                }
            }
            _ => krpc::error(q.tid, 204, "method unknown"),
        }
    }

    fn on_tick(&mut self) {
        let now = Instant::now();
        let mut touched = HashSet::new();
        let mut gone = Vec::new();
        for (&tid, p) in &mut self.pending {
            let age = now.duration_since(p.sent);
            if !p.slow && age >= SOFT_TIMEOUT {
                p.slow = true;
                if let Some(l) = p.lookup.and_then(|lid| self.lookups.get_mut(&lid)) {
                    if p.seed {
                        l.seeds_flying -= 1;
                    } else {
                        l.flying -= 1;
                        if let Some(c) = l.cands.iter_mut().find(|c| c.addr == p.addr)
                            && c.state == State::Sent
                        {
                            c.state = State::Slow;
                        }
                    }
                    touched.insert(p.lookup.unwrap_or_default());
                }
            }
            if age >= HARD_TIMEOUT {
                gone.push(tid);
            }
        }
        for tid in gone {
            let Some(p) = self.pending.remove(&tid) else {
                continue;
            };
            self.table.failed(p.addr);
            if let Some(l) = p.lookup.and_then(|lid| self.lookups.get_mut(&lid)) {
                if let Some(c) = l.cands.iter_mut().find(|c| c.addr == p.addr)
                    && c.state == State::Slow
                {
                    c.state = State::Failed;
                }
                touched.insert(p.lookup.unwrap_or_default());
            }
        }
        for lid in touched {
            self.step(lid);
        }

        // Torrents that went away, and lookups that are due again.
        let closed: Vec<u64> = self
            .searches
            .iter()
            .filter(|(_, s)| s.tx.is_closed())
            .map(|(&id, _)| id)
            .collect();
        for sid in closed {
            if let Some(lid) = self.searches.remove(&sid).and_then(|s| s.lookup) {
                self.lookups.remove(&lid);
            }
        }
        let due: Vec<u64> = self
            .searches
            .iter()
            .filter(|(_, s)| s.lookup.is_none() && s.next_run <= now)
            .map(|(&id, _)| id)
            .collect();
        for sid in due {
            self.run_search(sid);
        }

        if self.refresh.is_none() && now >= self.next_refresh {
            // Far enough in the future that a finish right away doesn't loop.
            self.next_refresh = now + REFRESH_SMALL;
            let lid = self.start_lookup(self.me, None);
            if self.lookups.contains_key(&lid) {
                self.refresh = Some(lid);
            }
        }
        if now >= self.next_token {
            self.old_secret = self.secret;
            self.secret = rand::random();
            self.next_token = now + TOKEN_EVERY;
        }
        if now >= self.next_save {
            self.next_save = now + SAVE_EVERY;
            self.save();
        }
        self.nodes.store(self.table.len(), Ordering::Relaxed);
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        let mut nodes: Vec<_> = self.table.nodes().collect();
        // Nodes that answered first, so a reader that stops early gets the best ones.
        nodes.sort_by_key(|n| (n.seen.is_none(), n.fails));
        let nodes: Vec<_> = nodes.iter().map(|n| (n.id, n.addr)).collect();
        let text = store::to_json(&self.me, self.sock.local_addr().port(), &nodes);
        if let Err(e) = store::save(path, &text) {
            warn!("error saving the DHT table to {}: {e}", path.display());
        }
    }
}
