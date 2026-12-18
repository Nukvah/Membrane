//! `swarmbench probe`: what the real DHT is like from this network, to fit the made-up one
//! (dht.rs). Unlike the rest of swarmbench this talks to the internet: the public bootstrap
//! nodes and whatever nodes they lead to.
//!
//!     swarmbench probe [--lookups N] [--hashes FILE] [--out FILE] [--start HOST:PORT,...]
//!
//! `--start` replaces the public bootstrap nodes (to try the probe on a `run dht-*` swarm's
//! made-up DHT, whose `ready` line names its nodes).
//!
//! Does N lookups (find_node) for random ids, the usual way (3 queries in flight, the 8 closest
//! nodes that answered decide when it ends), and for each info hash in FILE (40 hex digits a
//! line; keep the file out of the repository) a get_peers lookup, timing its first peers. Every
//! query is written down: its round, and its round trip or that it got no answer in 4 s. A node
//! that didn't answer is asked once more at the end: one that answers then was a lost packet,
//! one that never does is counted as dead.
//!
//! Writes the queries and a summary as JSON (default probe.json), and prints the summary with
//! the `DhtSpec` it suggests. Only our own id and the ids we look up are sent; nothing about the
//! machine or its torrents.

use std::collections::{HashMap, HashSet};
use std::net::{SocketAddr, SocketAddrV4, ToSocketAddrs};
use std::time::{Duration, Instant};

use anyhow::Context;
use serde_json::json;
use tokio::net::UdpSocket;

use crate::data::{B, Rng, V, decode};

const BOOTSTRAP: &[&str] = &[
    "router.bittorrent.com:6881",
    "dht.transmissionbt.com:6881",
    "router.utorrent.com:6881",
    "dht.libtorrent.org:25401",
];
const K: usize = 8;
const ALPHA: usize = 3;
const TIMEOUT: Duration = Duration::from_secs(4);

type Id = [u8; 20];

fn xor(a: &Id, b: &Id) -> Id {
    std::array::from_fn(|i| a[i] ^ b[i])
}

fn random_id(rng: &mut Rng) -> Id {
    let mut id = [0u8; 20];
    for c in id.chunks_mut(8) {
        c.copy_from_slice(&rng.next_u64().to_be_bytes()[..c.len()]);
    }
    id
}

struct Query {
    lookup: usize,
    hop: u32,
    addr: SocketAddrV4,
    sent: Instant,
    rtt_ms: Option<f64>,
    retry: bool,
}

struct Probe {
    sock: UdpSocket,
    me: Id,
    next_tid: u16,
    queries: Vec<Query>,
}

/// One answer: the nodes it named (id, address) and whether it carried peers.
struct Answer {
    nodes: Vec<(Id, SocketAddrV4)>,
    values: bool,
}

impl Probe {
    fn message(&mut self, q: &str, key: &'static str, target: &Id) -> (Vec<u8>, u16) {
        let tid = self.next_tid;
        self.next_tid = self.next_tid.wrapping_add(1);
        let m = B::Dict(vec![
            ("t", B::Bytes(tid.to_be_bytes().to_vec())),
            ("y", B::str("q")),
            ("q", B::str(q)),
            (
                "a",
                B::Dict(vec![
                    ("id", B::Bytes(self.me.to_vec())),
                    (key, B::Bytes(target.to_vec())),
                ]),
            ),
        ]);
        (m.to_vec(), tid)
    }

    /// Sends one query per address at once and waits up to TIMEOUT for the answers.
    async fn ask(
        &mut self,
        lookup: usize,
        hop: u32,
        to: &[SocketAddrV4],
        get_peers: Option<&Id>,
        target: &Id,
        retry: bool,
    ) -> Vec<(SocketAddrV4, Answer)> {
        let mut waiting: HashMap<u16, usize> = HashMap::new();
        for &addr in to {
            let (pkt, tid) = match get_peers {
                Some(ih) => self.message("get_peers", "info_hash", ih),
                None => self.message("find_node", "target", target),
            };
            if self.sock.send_to(&pkt, addr).await.is_err() {
                continue;
            }
            waiting.insert(tid, self.queries.len());
            self.queries.push(Query {
                lookup,
                hop,
                addr,
                sent: Instant::now(),
                rtt_ms: None,
                retry,
            });
        }
        let mut out = Vec::new();
        let deadline = Instant::now() + TIMEOUT;
        let mut buf = vec![0u8; 4096];
        while !waiting.is_empty() {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let Ok(Ok((n, _))) = tokio::time::timeout(left, self.sock.recv_from(&mut buf)).await
            else {
                break;
            };
            let Some((v, _)) = decode(&buf[..n]) else {
                continue;
            };
            let Some(tid) = v
                .get("t")
                .and_then(V::bytes)
                .and_then(|t| <[u8; 2]>::try_from(t).ok())
                .map(u16::from_be_bytes)
            else {
                continue;
            };
            let Some(i) = waiting.remove(&tid) else {
                continue;
            };
            let q = &mut self.queries[i];
            q.rtt_ms = Some(q.sent.elapsed().as_secs_f64() * 1000.0);
            let r = v.get("r");
            let nodes = r
                .and_then(|r| r.get("nodes"))
                .and_then(V::bytes)
                .unwrap_or_default()
                .chunks_exact(26)
                .map(|c| {
                    let id: Id = c[..20].try_into().unwrap();
                    let ip = std::net::Ipv4Addr::new(c[20], c[21], c[22], c[23]);
                    (
                        id,
                        SocketAddrV4::new(ip, u16::from_be_bytes([c[24], c[25]])),
                    )
                })
                .filter(|(_, a)| a.port() != 0 && !a.ip().is_unspecified())
                .collect();
            let values = r.and_then(|r| r.get("values")).is_some();
            out.push((q.addr, Answer { nodes, values }));
        }
        out
    }

    /// An iterative lookup in rounds: each round asks up to ALPHA of the closest nodes not yet
    /// asked and waits for them. Ends when the K closest that answered were all asked. Returns
    /// the rounds it took and, for get_peers, when the first peers came.
    async fn lookup(
        &mut self,
        n: usize,
        start: &[SocketAddrV4],
        target: Id,
        get_peers: bool,
    ) -> (u32, Option<f64>) {
        let t0 = Instant::now();
        let mut known: Vec<(Id, SocketAddrV4)> = Vec::new();
        let mut asked: HashSet<SocketAddrV4> = HashSet::new();
        let mut answered: Vec<(Id, SocketAddrV4)> = Vec::new();
        let mut first_values = None;
        let ih = get_peers.then_some(target);
        // Hop 0: the starting nodes, ids unknown.
        let mut next: Vec<SocketAddrV4> = start.to_vec();
        let mut hop = 0;
        loop {
            asked.extend(next.iter().copied());
            for (from, a) in self.ask(n, hop, &next, ih.as_ref(), &target, false).await {
                if a.values && first_values.is_none() {
                    first_values = Some(t0.elapsed().as_secs_f64());
                }
                if let Some(k) = known.iter().find(|(_, x)| *x == from) {
                    answered.push(*k);
                }
                for nd in a.nodes {
                    if !known.iter().any(|(_, x)| *x == nd.1) {
                        known.push(nd);
                    }
                }
            }
            known.sort_by_key(|(id, _)| xor(id, &target));
            answered.sort_by_key(|(id, _)| xor(id, &target));
            answered.dedup();
            // Done when nothing closer than the K-th closest answer is left to ask.
            let bound = answered.get(K - 1).map(|(id, _)| xor(id, &target));
            next = known
                .iter()
                .filter(|(id, a)| !asked.contains(a) && bound.is_none_or(|b| xor(id, &target) < b))
                .take(ALPHA)
                .map(|(_, a)| *a)
                .collect();
            hop += 1;
            if known.is_empty() && hop < 3 {
                // No starting node answered (lost, or busy): ask them again.
                next = start.to_vec();
                continue;
            }
            if next.is_empty() || hop > 30 {
                return (hop, first_values);
            }
        }
    }
}

fn quantile(v: &mut [f64], q: f64) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    Some((v[((v.len() - 1) as f64 * q).round() as usize] * 10.0).round() / 10.0)
}

pub async fn run(
    lookups: usize,
    hashes: Option<String>,
    out: String,
    start: Option<String>,
) -> anyhow::Result<()> {
    let mut rng = Rng::new(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos() as u64,
    );
    let hashes: Vec<Id> = match hashes {
        Some(f) => std::fs::read_to_string(&f)
            .with_context(|| f.clone())?
            .lines()
            .filter_map(|l| {
                let l = l.trim();
                (l.len() == 40)
                    .then(|| {
                        (0..20)
                            .map(|i| u8::from_str_radix(&l[2 * i..2 * i + 2], 16).ok())
                            .collect::<Option<Vec<u8>>>()
                    })
                    .flatten()
                    .and_then(|v| v.try_into().ok())
            })
            .collect(),
        None => Vec::new(),
    };
    let custom: Vec<String> = start
        .map(|s| s.split(',').map(str::to_owned).collect())
        .unwrap_or_default();
    let start: Vec<SocketAddrV4> = if custom.is_empty() {
        BOOTSTRAP.iter().map(|s| s.to_string()).collect()
    } else {
        custom
    }
    .iter()
    .filter_map(|h| h.to_socket_addrs().ok())
    .flatten()
    .filter_map(|a| match a {
        SocketAddr::V4(a) => Some(a),
        SocketAddr::V6(_) => None,
    })
    .collect();
    anyhow::ensure!(!start.is_empty(), "could not resolve any bootstrap node");
    let mut p = Probe {
        sock: UdpSocket::bind("0.0.0.0:0").await?,
        me: random_id(&mut rng),
        next_tid: 1,
        queries: Vec::new(),
    };
    let mut hops = Vec::new();
    for n in 0..lookups {
        let (h, _) = p.lookup(n, &start, random_id(&mut rng), false).await;
        eprintln!("lookup {n}: {h} rounds, {} queries so far", p.queries.len());
        hops.push(f64::from(h));
    }
    let mut first_peers = Vec::new();
    for (i, ih) in hashes.iter().enumerate() {
        let (h, first) = p.lookup(lookups + i, &start, *ih, true).await;
        eprintln!("get_peers {i}: {h} rounds, first peers {first:?} s");
        first_peers.push(first);
    }
    // Ask each node that never answered once more: lost packet or dead node?
    let silent: Vec<SocketAddrV4> = {
        let answered: HashSet<SocketAddrV4> = p
            .queries
            .iter()
            .filter(|q| q.rtt_ms.is_some())
            .map(|q| q.addr)
            .collect();
        let mut s: Vec<_> = p
            .queries
            .iter()
            .filter(|q| !answered.contains(&q.addr))
            .map(|q| q.addr)
            .collect();
        s.sort();
        s.dedup();
        s
    };
    let target = random_id(&mut rng);
    for chunk in silent.chunks(50) {
        p.ask(usize::MAX, 0, chunk, None, &target, true).await;
    }

    let first: Vec<&Query> = p.queries.iter().filter(|q| !q.retry).collect();
    let nodes: HashSet<SocketAddrV4> = first.iter().map(|q| q.addr).collect();
    let alive: HashSet<SocketAddrV4> = p
        .queries
        .iter()
        .filter(|q| q.rtt_ms.is_some())
        .map(|q| q.addr)
        .collect();
    let dead = 1.0 - alive.len() as f64 / nodes.len().max(1) as f64;
    // Of the first queries to nodes that answered at some point, the share that got no answer.
    let to_alive: Vec<&&Query> = first.iter().filter(|q| alive.contains(&q.addr)).collect();
    let loss = to_alive.iter().filter(|q| q.rtt_ms.is_none()).count() as f64
        / to_alive.len().max(1) as f64;
    let mut rtts: Vec<f64> = p.queries.iter().filter_map(|q| q.rtt_ms).collect();
    let (p10, p50, p90) = (
        quantile(&mut rtts, 0.1),
        quantile(&mut rtts, 0.5),
        quantile(&mut rtts, 0.9),
    );
    let r2 = |x: f64| (x * 1000.0).round() / 1000.0;
    let summary = json!({
        "lookups": lookups,
        "queries": first.len(),
        "nodes": nodes.len(),
        "dead_share": r2(dead),
        "loss_share": r2(loss),
        "rtt_ms_p10": p10,
        "rtt_ms_p50": p50,
        "rtt_ms_p90": p90,
        "rounds_median": quantile(&mut hops, 0.5),
        "get_peers_first_s": first_peers,
        // For scenario.rs's dht(): spread the round trips from p10 to p90. A query lost on
        // its retry too counts its node as dead, so the loss share reads a little low.
        "suggested_spec": {"dead": r2(dead), "loss": r2(loss), "rtt_ms": [p10, p90]},
    });
    let queries: Vec<_> = p
        .queries
        .iter()
        .map(|q| {
            json!({"lookup": if q.lookup == usize::MAX { None } else { Some(q.lookup) },
                        "round": q.hop, "rtt_ms": q.rtt_ms.map(|r| (r * 10.0).round() / 10.0),
                        "retry": q.retry})
        })
        .collect();
    std::fs::write(
        &out,
        serde_json::to_vec_pretty(&json!({"summary": summary, "queries": queries}))?,
    )?;
    println!("{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
}
