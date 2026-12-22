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
//! IPv4 and IPv6 (BEP 32) share the socket but each has its own table and its own lookup:
//! an IPv4 node names IPv4 nodes, an IPv6 node IPv6 ones.
//!
//! One task owns the socket and all the state; the rest of the engine talks to it through
//! a channel.

mod bloom;
pub(crate) mod krpc;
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

use crate::exchange::pex::is_local;
use crate::meta::Id20;
use crate::net::socket::UdpSocket;
use krpc::{Message, Query};
use table::{K, Table, distance};

/// 0 for IPv4, 1 for IPv6: which table.
fn fam(a: &SocketAddr) -> usize {
    usize::from(a.is_ipv6())
}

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
/// Peers kept in mind per search, so each is handed on once. Past it the search forgets them:
/// one handed on again costs nothing.
const MAX_FOUND: usize = 4096;
/// Queries of other nodes answered a second. We are read-only, so few come; answers are
/// longer than queries, and one with a made-up sender must not have us flood someone.
const ANSWERS_PER_SEC: u32 = 50;
/// Queries waiting for their answer at once: a query is told apart by a 16-bit number.
const MAX_PENDING: usize = 60_000;
/// Nodes that must name the same address before we take it as ours.
pub const SEEN_AS_VOTES: usize = 3;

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
    /// The uTP socket's port, to share instead of binding one (`port` is then unused):
    /// the socket to send from and the DHT messages that arrive on it.
    pub shared: Option<(Arc<UdpSocket>, crate::net::utp::DhtPackets)>,
}

/// Whether we seed the torrent now: announces then say so (BEP 33).
pub type IsSeed = Arc<dyn Fn() -> bool + Send + Sync>;

/// A DHT scrape's estimate of a swarm (BEP 33): seeds and peers the closest nodes know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DhtScrape {
    pub seeds: u32,
    pub peers: u32,
}

enum Cmd {
    GetPeers {
        info_hash: Id20,
        announce_port: Option<u16>,
        seed: Option<IsSeed>,
        tx: mpsc::UnboundedSender<SocketAddr>,
    },
    Scrape {
        info_hash: Id20,
        tx: tokio::sync::oneshot::Sender<Option<DhtScrape>>,
    },
    Seeds(Vec<SocketAddr>),
}

/// A handle on the DHT; the DHT stops when the last handle is dropped or on cancel.
pub struct Dht {
    tx: mpsc::UnboundedSender<Cmd>,
    nodes: Arc<AtomicUsize>,
    public_ips: Arc<parking_lot::Mutex<Vec<IpAddr>>>,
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
        let (sock, packets) = match cfg.shared {
            Some((sock, packets)) => (sock, Some(packets)),
            None => {
                let sock = match cfg.port.or(saved.port).map(bind) {
                    Some(Ok(s)) => s,
                    // The saved port may be taken by now; an explicit one is an error.
                    Some(Err(e)) if cfg.port.is_some() => {
                        return Err(e).context("error binding the DHT port");
                    }
                    _ => bind(0).context("error binding the DHT port")?,
                };
                (Arc::new(sock), None)
            }
        };
        let port = sock.local_addr().port();

        let families = if cfg.ipv4_only { 1 } else { 2 };
        let mut tables = [Table::new(me), Table::new(me)];
        for (id, addr) in &saved.nodes {
            if fam(addr) < families {
                tables[fam(addr)].add(*id, *addr, false);
            }
        }
        let nodes = Arc::new(AtomicUsize::new(tables[0].len() + tables[1].len()));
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
                            let a = a.filter(|a| fam(a) < families).collect();
                            let _ = tx.send(Cmd::Seeds(a));
                        }
                        Err(e) => debug!("DHT bootstrap {h}: {e}"),
                    }
                }
            });
            futures::future::join_all(each).await;
        });

        let public_ips = Arc::default();
        let now = Instant::now();
        let worker = Worker {
            public_ips: Arc::clone(&public_ips),
            seen_as: HashMap::new(),
            sock,
            packets,
            me,
            tables,
            families,
            nodes: nodes.clone(),
            seeds: Vec::new(),
            pending: HashMap::new(),
            next_tid: rand::random(),
            next_id: 0,
            lookups: HashMap::new(),
            searches: HashMap::new(),
            refresh: [None; 2],
            next_refresh: [now; 2],
            secret: rand::random(),
            old_secret: rand::random(),
            next_token: now + TOKEN_EVERY,
            path,
            next_save: now + SAVE_EVERY,
            answered: (now, 0),
        };
        tokio::spawn(worker.run(rx, cfg.cancel));
        Ok(Self {
            tx,
            nodes,
            public_ips,
            port,
        })
    }

    /// Peers for `info_hash`, as they are found, for as long as the stream is kept; with
    /// `announce_port`, we also tell the closest nodes we have the torrent.
    pub fn get_peers(
        &self,
        info_hash: Id20,
        announce_port: Option<u16>,
        seed: Option<IsSeed>,
    ) -> UnboundedReceiverStream<SocketAddr> {
        let (tx, rx) = mpsc::unbounded_channel();
        let _ = self.tx.send(Cmd::GetPeers {
            info_hash,
            announce_port,
            seed,
            tx,
        });
        UnboundedReceiverStream::new(rx)
    }

    /// Asks the nodes closest to `info_hash` how many seeds and peers they know (BEP 33),
    /// without announcing. `None` if no node answered with a count.
    pub async fn scrape(&self, info_hash: Id20) -> Option<DhtScrape> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.tx.send(Cmd::Scrape { info_hash, tx }).ok()?;
        rx.await.ok().flatten()
    }

    /// Nodes in the routing tables, IPv4 and IPv6.
    pub fn node_count(&self) -> usize {
        self.nodes.load(Ordering::Relaxed)
    }

    /// Our address on the internet, as nodes say they see it (BEP 42's `ip`): one per
    /// family at most, once [`SEEN_AS_VOTES`] nodes agree.
    pub fn public_ips(&self) -> Vec<IpAddr> {
        self.public_ips.lock().clone()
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
    /// Which table: see [`fam`].
    fam: usize,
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

/// A scrape's filters so far (BEP 33).
#[derive(Default)]
struct Scrape {
    seeds: bloom::Bloom,
    peers: bloom::Bloom,
    /// Peers from nodes that sent no filters, counted as peers unless a seed filter has them.
    plain: HashSet<IpAddr>,
    reply: Option<tokio::sync::oneshot::Sender<Option<DhtScrape>>>,
}

impl Scrape {
    fn result(&self) -> Option<DhtScrape> {
        let mut peers = self.peers.clone();
        for &ip in &self.plain {
            if !self.seeds.contains(ip) {
                peers.insert(ip);
            }
        }
        if self.seeds.is_empty() && peers.is_empty() {
            return None;
        }
        let n = |b: &bloom::Bloom| b.estimate().round() as u32;
        Some(DhtScrape {
            seeds: n(&self.seeds),
            peers: n(&peers),
        })
    }
}

struct Search {
    info_hash: Id20,
    announce_port: Option<u16>,
    seed: Option<IsSeed>,
    /// Where found peers go; `None` for a scrape.
    tx: Option<mpsc::UnboundedSender<SocketAddr>>,
    /// A scrape (one run, then it ends).
    scrape: Option<Scrape>,
    found: HashSet<SocketAddr>,
    /// The running lookup on each table.
    lookup: [Option<u64>; 2],
    /// Answers in this run, both tables.
    answers: usize,
    next_run: Instant,
}

impl Search {
    fn idle(&self) -> bool {
        self.lookup.iter().all(Option::is_none)
    }

    /// Nobody waits for it any more.
    fn closed(&self) -> bool {
        match (&self.tx, &self.scrape) {
            (Some(tx), _) => tx.is_closed(),
            (None, Some(sc)) => sc.reply.as_ref().is_none_or(|r| r.is_closed()),
            (None, None) => true,
        }
    }
}

struct Pending {
    addr: SocketAddr,
    lookup: Option<u64>,
    seed: bool,
    sent: Instant,
    slow: bool,
}

struct Worker {
    /// What nodes say our address is, and how many said so.
    seen_as: HashMap<IpAddr, usize>,
    public_ips: Arc<parking_lot::Mutex<Vec<IpAddr>>>,
    sock: Arc<UdpSocket>,
    /// With a shared socket, the DHT's messages come from the uTP socket's reader.
    packets: Option<crate::net::utp::DhtPackets>,
    me: Id20,
    tables: [Table; 2],
    /// 1: IPv4 only; 2: IPv6 too.
    families: usize,
    nodes: Arc<AtomicUsize>,
    /// Resolved bootstrap addresses.
    seeds: Vec<SocketAddr>,
    pending: HashMap<u16, Pending>,
    next_tid: u16,
    next_id: u64,
    lookups: HashMap<u64, Lookup>,
    searches: HashMap<u64, Search>,
    /// The running `find_node` on our own id, per table, which fills it near us.
    refresh: [Option<u64>; 2],
    next_refresh: [Instant; 2],
    secret: [u8; 16],
    old_secret: [u8; 16],
    next_token: Instant,
    path: Option<PathBuf>,
    next_save: Instant,
    /// Queries of others answered in the current second, and when it began.
    answered: (Instant, u32),
}

/// Whether a node may tell us about `addr`: a node on the internet has nothing to say about
/// addresses on our own network, and would only have us knock on our router's doors.
fn told_by(from: SocketAddr, addr: SocketAddr) -> bool {
    is_local(from.ip()) || !is_local(addr.ip())
}

impl Worker {
    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Cmd>, cancel: CancellationToken) {
        let mut buf = vec![0u8; 2048];
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut packets = self.packets.take();
        let sock = self.sock.clone();
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                r = async { packets.as_mut()?.recv().await }, if packets.is_some() => match r {
                    Some((p, from)) => self.on_packet(&p, from),
                    // The uTP socket is gone: the session is ending.
                    None => break,
                },
                r = sock.recv_from(&mut buf), if packets.is_none() => match r {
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
        if fam(&addr) >= self.families || self.pending.len() >= MAX_PENDING {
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
                seed,
                tx,
            } => {
                let id = self.id();
                self.searches.insert(
                    id,
                    Search {
                        info_hash,
                        announce_port,
                        seed,
                        tx: Some(tx),
                        scrape: None,
                        found: HashSet::new(),
                        lookup: [None; 2],
                        answers: 0,
                        next_run: Instant::now(),
                    },
                );
                self.run_search(id);
            }
            Cmd::Scrape { info_hash, tx } => {
                let id = self.id();
                self.searches.insert(
                    id,
                    Search {
                        info_hash,
                        announce_port: None,
                        seed: None,
                        tx: None,
                        scrape: Some(Scrape {
                            reply: Some(tx),
                            ..Default::default()
                        }),
                        found: HashSet::new(),
                        lookup: [None; 2],
                        answers: 0,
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
                let ids: Vec<u64> = self.lookups.keys().copied().collect();
                for lid in ids {
                    if let Some(l) = self.lookups.get_mut(&lid) {
                        if self.tables[l.fam].good() >= K {
                            continue;
                        }
                        let f = l.fam;
                        l.seeds
                            .extend(new.iter().filter(|a| fam(a) == f && !l.asked.contains(a)));
                    }
                    self.step(lid);
                }
                let now = Instant::now();
                for s in self.searches.values_mut() {
                    if s.idle() && s.found.is_empty() {
                        s.next_run = now;
                    }
                }
                for f in 0..self.families {
                    if self.refresh[f].is_none() && self.tables[f].good() < K {
                        self.next_refresh[f] = now;
                    }
                }
            }
        }
    }

    /// Whether table `f` has anything to start a lookup from.
    fn usable(&self, f: usize) -> bool {
        f < self.families && (self.tables[f].len() > 0 || self.seeds.iter().any(|a| fam(a) == f))
    }

    fn start_lookup(&mut self, target: Id20, search: Option<u64>, f: usize) -> u64 {
        let lid = self.id();
        let mut l = Lookup {
            target,
            fam: f,
            search,
            cands: Vec::new(),
            seeds: Vec::new(),
            asked: HashSet::new(),
            flying: 0,
            seeds_flying: 0,
            answers: 0,
        };
        for (id, addr) in self.tables[f].closest(&target, 2 * K) {
            l.add_cand(id, addr, State::New, None);
        }
        if self.tables[f].good() < K {
            l.seeds = self.seeds.iter().copied().filter(|a| fam(a) == f).collect();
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
        let fams: Vec<usize> = (0..self.families).filter(|&f| self.usable(f)).collect();
        if fams.is_empty() {
            // Nothing to ask yet; the bootstrap answer starts it.
            if let Some(s) = self.searches.get_mut(&sid) {
                s.next_run = Instant::now() + RERUN_NOTHING;
            }
            return;
        }
        if let Some(s) = self.searches.get_mut(&sid) {
            s.answers = 0;
            // Marked running first, so a lookup that ends at once still finishes the run.
            for &f in &fams {
                s.lookup[f] = Some(0);
            }
        }
        for f in fams {
            let lid = self.start_lookup(target, Some(sid), f);
            if self.lookups.contains_key(&lid)
                && let Some(s) = self.searches.get_mut(&sid)
            {
                s.lookup[f] = Some(lid);
            }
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
        let q = match l.search {
            Some(sid) => Query::GetPeers {
                info_hash: &target,
                scrape: self.searches.get(&sid).is_some_and(|s| s.scrape.is_some()),
            },
            None => Query::FindNode(&target),
        };
        self.send(addr, &q, Some(lid), seed)
    }

    fn finish(&mut self, l: Lookup) {
        let now = Instant::now();
        let Some(sid) = l.search else {
            self.refresh[l.fam] = None;
            let every = if self.tables[l.fam].good() < K {
                REFRESH_SMALL
            } else {
                REFRESH_EVERY
            };
            self.next_refresh[l.fam] = now + every;
            return;
        };
        let Some(s) = self.searches.get_mut(&sid) else {
            return;
        };
        s.lookup[l.fam] = None;
        s.answers += l.answers;
        // A scrape ends with its one run: the counts go back, and the search with them.
        if s.idle() && s.scrape.is_some() {
            if let Some(mut s) = self.searches.remove(&sid)
                && let Some(sc) = s.scrape.as_mut()
                && let Some(reply) = sc.reply.take()
            {
                let _ = reply.send(sc.result());
            }
            return;
        }
        if s.idle() {
            s.next_run = now
                + if s.answers == 0 {
                    RERUN_NOTHING
                } else if s.found.len() >= ENOUGH_PEERS {
                    RERUN_SLOW
                } else {
                    RERUN_FAST
                };
        }
        let (info_hash, port) = (s.info_hash, s.announce_port);
        let seed = s.seed.as_ref().is_some_and(|f| f());
        if let Some(port) = port {
            for c in l.cands.iter().filter(|c| c.state == State::Done).take(K) {
                if let Some(token) = &c.token {
                    let q = Query::AnnouncePeer {
                        info_hash: &info_hash,
                        port,
                        token,
                        seed,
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
                if self.answered.0.elapsed() >= Duration::from_secs(1) {
                    self.answered = (Instant::now(), 0);
                }
                self.answered.1 += 1;
                if self.answered.1 > ANSWERS_PER_SEC {
                    return;
                }
                let out = self.answer(&q, from);
                let _ = self.sock.try_send_to(&out, from);
            }
            None => {}
        }
    }

    fn on_answer(&mut self, tid: u16, from: SocketAddr, mut r: Option<krpc::Response>) {
        match self.pending.get(&tid) {
            Some(p) if p.addr == from => {}
            _ => return,
        }
        let Some(p) = self.pending.remove(&tid) else {
            return;
        };
        if let Some(ip) = r.as_ref().and_then(|r| r.ip) {
            self.vote(ip.ip());
        }
        if let Some(r) = &mut r {
            r.nodes.retain(|(_, a)| told_by(from, *a));
            r.values.retain(|a| told_by(from, *a));
            self.tables[fam(&from)].add(r.id, from, true);
            for &(id, addr) in &r.nodes {
                if fam(&addr) < self.families {
                    self.tables[fam(&addr)].add(id, addr, false);
                }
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
                    if id != self.me && fam(&addr) == l.fam {
                        l.add_cand(id, addr, State::New, None);
                    }
                }
                if let Some(s) = l.search.and_then(|sid| self.searches.get_mut(&sid)) {
                    if let Some(sc) = &mut s.scrape {
                        match (&r.bf_seeds, &r.bf_peers) {
                            (None, None) => sc.plain.extend(r.values.iter().map(|v| v.ip())),
                            (seeds, peers) => {
                                if let Some(b) = seeds {
                                    sc.seeds.union(b);
                                }
                                if let Some(b) = peers {
                                    sc.peers.union(b);
                                }
                            }
                        }
                    }
                    for v in r.values {
                        if s.found.len() >= MAX_FOUND {
                            s.found.clear();
                        }
                        if s.found.insert(v)
                            && let Some(tx) = &s.tx
                        {
                            let _ = tx.send(v);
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

    fn vote(&mut self, ip: IpAddr) {
        if !crate::torrent::info::is_public_ip(ip) || self.seen_as.len() > 64 {
            return;
        }
        let n = self.seen_as.entry(ip).or_default();
        *n += 1;
        if *n != SEEN_AS_VOTES {
            return;
        }
        // The most named address of each family.
        let mut best: [Option<(IpAddr, usize)>; 2] = [None, None];
        for (&ip, &n) in &self.seen_as {
            let f = usize::from(ip.is_ipv6());
            if n >= SEEN_AS_VOTES && best[f].is_none_or(|(_, m)| n > m) {
                best[f] = Some((ip, n));
            }
        }
        *self.public_ips.lock() = best.into_iter().flatten().map(|(ip, _)| ip).collect();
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
        let table = &self.tables[fam(&from)];
        match q.method {
            b"ping" => krpc::reply(q.tid, &self.me, from, &[], None),
            b"find_node" => match q.target {
                Some(t) => krpc::reply(q.tid, &self.me, from, &table.closest(&t, K), None),
                None => krpc::error(q.tid, 203, "no target"),
            },
            b"get_peers" => match q.info_hash {
                Some(ih) => {
                    let token = self.token(&self.secret, from.ip());
                    krpc::reply(q.tid, &self.me, from, &table.closest(&ih, K), Some(&token))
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
                    krpc::reply(q.tid, &self.me, from, &[], None)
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
            self.tables[fam(&p.addr)].failed(p.addr);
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
            .filter(|(_, s)| s.closed())
            .map(|(&id, _)| id)
            .collect();
        for sid in closed {
            if let Some(s) = self.searches.remove(&sid) {
                for lid in s.lookup.into_iter().flatten() {
                    self.lookups.remove(&lid);
                }
            }
        }
        let due: Vec<u64> = self
            .searches
            .iter()
            .filter(|(_, s)| s.idle() && s.next_run <= now)
            .map(|(&id, _)| id)
            .collect();
        for sid in due {
            self.run_search(sid);
        }

        for f in 0..self.families {
            if self.refresh[f].is_none() && now >= self.next_refresh[f] && self.usable(f) {
                // Far enough in the future that a finish right away doesn't loop.
                self.next_refresh[f] = now + REFRESH_SMALL;
                let lid = self.start_lookup(self.me, None, f);
                if self.lookups.contains_key(&lid) {
                    self.refresh[f] = Some(lid);
                }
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
        self.nodes.store(
            self.tables[0].len() + self.tables[1].len(),
            Ordering::Relaxed,
        );
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        let mut nodes: Vec<_> = self.tables.iter().flat_map(Table::nodes).collect();
        // Nodes that answered first, so a reader that stops early gets the best ones.
        nodes.sort_by_key(|n| (n.seen.is_none(), n.fails));
        let nodes: Vec<_> = nodes.iter().map(|n| (n.id, n.addr)).collect();
        let text = store::to_json(&self.me, self.sock.local_addr().port(), &nodes);
        if let Err(e) = store::save(path, &text) {
            warn!("error saving the DHT table to {}: {e}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bencode::{self, Value};
    use futures::StreamExt;

    /// A one-node DHT on `bind`: answers every query, and get_peers with `peer`.
    async fn fake_node(bind: &str, peer: SocketAddr) -> Option<SocketAddr> {
        let sock = tokio::net::UdpSocket::bind(bind).await.ok()?;
        let addr = sock.local_addr().ok()?;
        tokio::spawn(async move {
            let mut buf = [0u8; 1500];
            while let Ok((n, from)) = sock.recv_from(&mut buf).await {
                let Some(Message::Query(q)) = krpc::parse(&buf[..n]) else {
                    continue;
                };
                let mut value = Vec::new();
                let mut ip = Vec::new();
                for (out, a) in [
                    (&mut value, peer),
                    (&mut ip, "203.0.113.5:4000".parse().unwrap()),
                ] {
                    match a {
                        SocketAddr::V4(a) => out.extend_from_slice(&a.ip().octets()),
                        SocketAddr::V6(a) => out.extend_from_slice(&a.ip().octets()),
                    }
                    out.extend_from_slice(&a.port().to_be_bytes());
                }
                let mut r = vec![(&b"id"[..], Value::Bytes(&[9u8; 20]))];
                if q.method == b"get_peers" {
                    r.push((b"token", Value::Bytes(b"tk")));
                    r.push((b"values", Value::List(vec![Value::Bytes(&value)])));
                }
                let pkt = bencode::encode(&Value::Dict(vec![
                    (b"t", Value::Bytes(q.tid)),
                    (b"y", Value::Bytes(b"r")),
                    (b"ip", Value::Bytes(&ip)),
                    (b"r", Value::Dict(r)),
                ]));
                let _ = sock.send_to(&pkt, from).await;
            }
        });
        Some(addr)
    }

    async fn finds_a_peer_through(bind: &str, peer: &str, ipv4_only: bool) {
        let peer: SocketAddr = peer.parse().unwrap();
        let Some(node) = fake_node(bind, peer).await else {
            return; // no IPv6 here
        };
        let dht = Dht::start(DhtConfig {
            bootstrap: Some(vec![node.to_string()]),
            port: None,
            ipv4_only,
            persistence: None,
            cancel: CancellationToken::new(),
            shared: None,
        })
        .await
        .unwrap();
        let mut peers = dht.get_peers(Id20([1; 20]), Some(4000), None);
        let got = tokio::time::timeout(Duration::from_secs(3), peers.next()).await;
        assert_eq!(got.ok().flatten(), Some(peer));
        // The table took the node in, and enough answers named our address.
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(dht.node_count(), 1);
    }

    /// A one-node DHT whose get_peers answers carry bloom filters of 10 seeds and 30 peers
    /// (BEP 33), and say whether the query asked for a scrape.
    async fn scraped_node(asked: mpsc::UnboundedSender<bool>) -> SocketAddr {
        let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = sock.local_addr().unwrap();
        let (mut seeds, mut peers) = (bloom::Bloom::default(), bloom::Bloom::default());
        (0..10).for_each(|i| seeds.insert(IpAddr::from([198, 51, 100, i])));
        (0..30).for_each(|i| peers.insert(IpAddr::from([203, 0, 113, i])));
        tokio::spawn(async move {
            let mut buf = [0u8; 1500];
            while let Ok((n, from)) = sock.recv_from(&mut buf).await {
                let Some(Message::Query(q)) = krpc::parse(&buf[..n]) else {
                    continue;
                };
                let mut r = vec![(&b"id"[..], Value::Bytes(&[9u8; 20]))];
                if q.method == b"get_peers" {
                    let v = bencode::decode(&buf[..n]).unwrap();
                    let scrape = v.get("a").and_then(|a| a.int_of::<i64>("scrape")) == Some(1);
                    let _ = asked.send(scrape);
                    r.push((b"BFpe", Value::Bytes(&peers.0)));
                    r.push((b"BFsd", Value::Bytes(&seeds.0)));
                    r.push((b"token", Value::Bytes(b"tk")));
                }
                let pkt = bencode::encode(&Value::Dict(vec![
                    (b"t", Value::Bytes(q.tid)),
                    (b"y", Value::Bytes(b"r")),
                    (b"r", Value::Dict(r)),
                ]));
                let _ = sock.send_to(&pkt, from).await;
            }
        });
        addr
    }

    #[tokio::test]
    async fn scrape_estimates_seeds_and_peers() {
        let (tx, mut asked) = mpsc::unbounded_channel();
        let node = scraped_node(tx).await;
        let dht = Dht::start(DhtConfig {
            bootstrap: Some(vec![node.to_string()]),
            port: None,
            ipv4_only: true,
            persistence: None,
            cancel: CancellationToken::new(),
            shared: None,
        })
        .await
        .unwrap();
        let got = tokio::time::timeout(Duration::from_secs(5), dht.scrape(Id20([1; 20])))
            .await
            .unwrap();
        assert_eq!(
            got,
            Some(DhtScrape {
                seeds: 10,
                peers: 30
            })
        );
        assert_eq!(asked.recv().await, Some(true));
        // A plain search doesn't ask for the filters.
        let _peers = dht.get_peers(Id20([2; 20]), None, None);
        while let Ok(Some(scrape)) =
            tokio::time::timeout(Duration::from_secs(2), asked.recv()).await
        {
            if !scrape {
                return;
            }
        }
        panic!("no plain get_peers");
    }

    #[test]
    fn scrape_counts_plain_values_as_peers_unless_seeds() {
        let mut sc = Scrape::default();
        assert_eq!(sc.result(), None);
        let seed = IpAddr::from([198, 51, 100, 1]);
        sc.seeds.insert(seed);
        sc.plain.insert(seed);
        sc.plain.insert(IpAddr::from([203, 0, 113, 1]));
        assert_eq!(sc.result(), Some(DhtScrape { seeds: 1, peers: 1 }));
    }

    #[tokio::test]
    async fn finds_a_peer_over_ipv4() {
        finds_a_peer_through("127.0.0.1:0", "10.1.2.3:6881", true).await;
    }

    #[tokio::test]
    async fn finds_a_peer_over_ipv6() {
        if std::net::UdpSocket::bind("[::1]:0").is_err() {
            return;
        }
        finds_a_peer_through("[::1]:0", "[2001:db8::3]:6881", false).await;
    }

    #[tokio::test]
    async fn learns_our_address_from_three_nodes() {
        let node = fake_node("127.0.0.1:0", "10.1.2.3:6881".parse().unwrap())
            .await
            .unwrap();
        let dht = Dht::start(DhtConfig {
            bootstrap: Some(vec![node.to_string()]),
            port: None,
            ipv4_only: true,
            persistence: None,
            cancel: CancellationToken::new(),
            shared: None,
        })
        .await
        .unwrap();
        // Three lookups, three answers from the node.
        let _keep: Vec<_> = (1..=3u8)
            .map(|i| dht.get_peers(Id20([i; 20]), None, None))
            .collect();
        for _ in 0..30 {
            if !dht.public_ips().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(
            dht.public_ips(),
            vec!["203.0.113.5".parse::<IpAddr>().unwrap()]
        );
    }

    #[test]
    fn a_node_on_the_internet_says_nothing_about_our_network() {
        let (far, near) = (
            "203.0.113.9:6881".parse().unwrap(),
            "192.168.1.7:6881".parse().unwrap(),
        );
        let router = "192.168.1.1:80".parse().unwrap();
        let peer = "198.51.100.4:6881".parse().unwrap();
        assert!(!told_by(far, router));
        assert!(!told_by(far, "127.0.0.1:9000".parse().unwrap()));
        assert!(told_by(far, peer));
        assert!(told_by(near, router));
        assert!(told_by(near, peer));
    }

    /// Someone who sends queries in another's name gets few answers sent there.
    #[tokio::test]
    async fn a_flood_of_queries_gets_few_answers() {
        let dht = Dht::start(DhtConfig {
            bootstrap: Some(Vec::new()),
            port: None,
            ipv4_only: true,
            persistence: None,
            cancel: CancellationToken::new(),
            shared: None,
        })
        .await
        .unwrap();
        let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let q = krpc::query(1, &Id20([7; 20]), &Query::FindNode(&Id20([1; 20])));
        for _ in 0..400 {
            sock.send_to(&q, ("127.0.0.1", dht.port())).await.unwrap();
            tokio::task::yield_now().await;
        }
        let mut answers = 0;
        let mut buf = [0u8; 1500];
        while tokio::time::timeout(Duration::from_millis(300), sock.recv_from(&mut buf))
            .await
            .is_ok()
        {
            answers += 1;
        }
        // The burst may fall into two of our seconds.
        assert!((1..=2 * ANSWERS_PER_SEC).contains(&answers), "{answers}");
    }
}
