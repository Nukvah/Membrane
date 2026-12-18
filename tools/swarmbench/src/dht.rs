//! A made-up DHT (BEP 5) on localhost, for the scenarios where the client finds its peers by
//! DHT alone: a magnet link with no tracker, as behind CGNAT with no one able to reach it.
//!
//! Each node is a UDP socket of its own on 127.A.B.1 (one /24 each, as some clients keep one
//! node per /24 in their table). A node's routing table is drawn once from all the nodes the way
//! a Kademlia table fills: up to 8 nodes in each distance bucket, more of them close to it, so a
//! lookup takes several hops, as on the real DHT. Some nodes never answer (gone, or behind a
//! NAT): they stay in other nodes' tables, as stale entries do. The rest answer each query one
//! round trip after it came, unless it is lost. The 8 answering nodes closest to the torrent's
//! info hash hold its peers and hand them out (`values`) to `get_peers`; every other node hands
//! out the 8 nodes of its table closest to what was asked.
//!
//! Only the client sends queries; the nodes never query each other or it. The swarm counts what
//! the client sent (queries, bytes, nodes asked) and when the first peers went out to it.

use std::collections::HashSet;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Context;
use serde_json::json;
use tokio::net::UdpSocket;

use crate::data::{B, Rng, V, decode};

/// Nodes per bucket, and per answer (BEP 5's K).
const K: usize = 8;
/// A token the nodes hand out with `get_peers` and take back with `announce_peer`.
const TOKEN: &[u8] = b"sbt1";

#[derive(Clone)]
pub struct DhtSpec {
    pub nodes: usize,
    /// Share of the nodes that never answer.
    pub dead: f64,
    /// Round trip to a node, milliseconds, spread on a log scale between the two.
    pub rtt_ms: (f64, f64),
    /// Share of queries lost (on the way there or back).
    pub loss: f64,
    /// How many nodes the client is handed to start from: one is a cold start from a
    /// bootstrap node; many is a table saved from an earlier run (stale entries and all).
    pub bootstrap: usize,
}

struct Node {
    id: [u8; 20],
    addr: SocketAddrV4,
    dead: bool,
    rtt: Duration,
    table: Vec<u32>,
}

#[derive(Default)]
struct Stats {
    queries: u64,
    pings: u64,
    find_nodes: u64,
    get_peers: u64,
    announces: u64,
    other: u64,
    bytes_in: u64,
    bytes_out: u64,
    asked: HashSet<u32>,
    first_query_unix: Option<f64>,
    first_values_unix: Option<f64>,
}

pub struct Dht {
    nodes: Vec<Node>,
    info_hash: [u8; 20],
    holders: HashSet<u32>,
    bootstrap: Vec<SocketAddrV4>,
    stats: Mutex<Stats>,
}

/// The peers to hand out right now (compact, 6 bytes each).
pub type Peers = Arc<dyn Fn() -> Vec<[u8; 6]> + Send + Sync>;

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn xor(a: &[u8; 20], b: &[u8; 20]) -> [u8; 20] {
    std::array::from_fn(|i| a[i] ^ b[i])
}

/// Bits two ids share from the top.
fn common_bits(a: &[u8; 20], b: &[u8; 20]) -> usize {
    let d = xor(a, b);
    d.iter()
        .position(|&x| x != 0)
        .map_or(160, |i| i * 8 + d[i].leading_zeros() as usize)
}

impl Dht {
    /// Draws the nodes and their tables from `seed`.
    pub fn build(spec: &DhtSpec, seed: u64, info_hash: [u8; 20], port: u16) -> Self {
        let mut rng = Rng::new(seed ^ 0xD47);
        let mut nodes: Vec<Node> = (0..spec.nodes)
            .map(|i| {
                let mut id = [0u8; 20];
                for c in id.chunks_mut(8) {
                    c.copy_from_slice(&rng.next_u64().to_be_bytes()[..c.len()]);
                }
                Node {
                    id,
                    addr: SocketAddrV4::new(
                        Ipv4Addr::new(127, 10 + (i / 256) as u8, (i % 256) as u8, 1),
                        port,
                    ),
                    dead: rng.chance(spec.dead),
                    rtt: Duration::from_secs_f64(
                        rng.log_range(spec.rtt_ms.0, spec.rtt_ms.1) / 1000.0,
                    ),
                    table: Vec::new(),
                }
            })
            .collect();
        // The bootstrap node always answers, as the well-known routers do.
        nodes[0].dead = false;
        let n = nodes.len();
        for i in 0..n {
            let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); 161];
            for j in 0..n {
                if i != j {
                    buckets[common_bits(&nodes[i].id, &nodes[j].id)].push(j as u32);
                }
            }
            let mut table = Vec::new();
            for mut b in buckets {
                // Up to K at random from each bucket (a partial shuffle).
                for k in 0..b.len().min(K) {
                    let r = k + rng.below(b.len() - k);
                    b.swap(k, r);
                }
                b.truncate(K);
                table.extend(b);
            }
            nodes[i].table = table;
        }
        let mut alive: Vec<u32> = (0..n as u32).filter(|&i| !nodes[i as usize].dead).collect();
        alive.sort_by_key(|&i| xor(&nodes[i as usize].id, &info_hash));
        let holders = alive.iter().take(K).copied().collect();
        let bootstrap = if spec.bootstrap <= 1 {
            vec![nodes[0].addr]
        } else {
            let mut all: Vec<u32> = (0..n as u32).collect();
            for k in 0..spec.bootstrap.min(n) {
                let r = k + rng.below(n - k);
                all.swap(k, r);
            }
            all.iter()
                .take(spec.bootstrap)
                .map(|&i| nodes[i as usize].addr)
                .collect()
        };
        Self {
            nodes,
            info_hash,
            holders,
            bootstrap,
            stats: Mutex::new(Stats::default()),
        }
    }

    /// The nodes the client starts from, as `ip:port,ip:port`.
    pub fn bootstrap_list(&self) -> String {
        self.bootstrap
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",")
    }

    /// Binds every node's socket and answers queries until the process ends.
    pub async fn start(self: &Arc<Self>, seed: u64, loss: f64, peers: Peers) -> anyhow::Result<()> {
        for i in 0..self.nodes.len() {
            let sock = UdpSocket::bind(self.nodes[i].addr)
                .await
                .with_context(|| format!("DHT node {} (open file limit?)", self.nodes[i].addr))?;
            let me = self.clone();
            let peers = peers.clone();
            let rng = Rng::new(seed ^ ((i as u64 + 1) * 0x2000_0003));
            tokio::spawn(async move { me.serve(i as u32, Arc::new(sock), rng, loss, peers).await });
        }
        Ok(())
    }

    async fn serve(
        self: Arc<Self>,
        idx: u32,
        sock: Arc<UdpSocket>,
        mut rng: Rng,
        loss: f64,
        peers: Peers,
    ) {
        let mut buf = vec![0u8; 2048];
        loop {
            let Ok((len, from)) = sock.recv_from(&mut buf).await else {
                continue;
            };
            let reply = self.answer(idx, &buf[..len], &peers);
            let node = &self.nodes[idx as usize];
            if node.dead || rng.chance(loss) {
                continue;
            }
            let Some((reply, values)) = reply else {
                continue;
            };
            let (sock, rtt, me) = (sock.clone(), node.rtt, self.clone());
            tokio::spawn(async move {
                tokio::time::sleep(rtt).await;
                if sock.send_to(&reply, from).await.is_ok() {
                    let mut s = me.stats.lock().unwrap();
                    s.bytes_out += reply.len() as u64;
                    if values {
                        s.first_values_unix.get_or_insert_with(unix_now);
                    }
                }
            });
        }
    }

    /// Counts the query and makes the node's reply, with whether it carries peers.
    fn answer(&self, idx: u32, pkt: &[u8], peers: &Peers) -> Option<(Vec<u8>, bool)> {
        let q = decode(pkt).map(|(v, _)| v);
        {
            let mut s = self.stats.lock().unwrap();
            s.bytes_in += pkt.len() as u64;
            s.queries += 1;
            s.first_query_unix.get_or_insert_with(unix_now);
            s.asked.insert(idx);
            match q.as_ref().and_then(|q| q.get("q")).and_then(V::bytes) {
                Some(b"ping") => s.pings += 1,
                Some(b"find_node") => s.find_nodes += 1,
                Some(b"get_peers") => s.get_peers += 1,
                Some(b"announce_peer") => s.announces += 1,
                _ => s.other += 1,
            }
        }
        let q = q?;
        if q.get("y").and_then(V::bytes) != Some(b"q") {
            return None;
        }
        let tid = q.get("t").and_then(V::bytes)?.to_vec();
        let args = q.get("a");
        let target = |key| -> Option<[u8; 20]> {
            args.and_then(|a| a.get(key))
                .and_then(V::bytes)
                .and_then(|b| b.try_into().ok())
        };
        let node = &self.nodes[idx as usize];
        let mut r = vec![("id", B::Bytes(node.id.to_vec()))];
        let mut values = false;
        match q.get("q").and_then(V::bytes)? {
            b"ping" => {}
            b"find_node" => r.push(("nodes", B::Bytes(self.closest(idx, &target("target")?)))),
            b"get_peers" => {
                let ih = target("info_hash")?;
                r.push(("token", B::Bytes(TOKEN.to_vec())));
                r.push(("nodes", B::Bytes(self.closest(idx, &ih))));
                if ih == self.info_hash && self.holders.contains(&idx) {
                    let list = peers();
                    if !list.is_empty() {
                        values = true;
                        r.push((
                            "values",
                            B::List(list.iter().map(|p| B::Bytes(p.to_vec())).collect()),
                        ));
                    }
                }
            }
            b"announce_peer" => {
                if args.and_then(|a| a.get("token")).and_then(V::bytes) != Some(TOKEN) {
                    return Some((error(tid, 203, "bad token"), false));
                }
            }
            _ => return Some((error(tid, 204, "method unknown"), false)),
        }
        let msg = B::Dict(vec![
            ("t", B::Bytes(tid)),
            ("y", B::str("r")),
            ("r", B::Dict(r)),
        ]);
        Some((msg.to_vec(), values))
    }

    /// The K nodes of `idx`'s table closest to `target`, compact (26 bytes each).
    fn closest(&self, idx: u32, target: &[u8; 20]) -> Vec<u8> {
        let mut t = self.nodes[idx as usize].table.clone();
        t.sort_by_key(|&j| xor(&self.nodes[j as usize].id, target));
        let mut out = Vec::with_capacity(K * 26);
        for &j in t.iter().take(K) {
            let n = &self.nodes[j as usize];
            out.extend(n.id);
            out.extend(n.addr.ip().octets());
            out.extend(n.addr.port().to_be_bytes());
        }
        out
    }

    /// What the client did on the DHT, for result.json.
    pub fn result(&self) -> serde_json::Value {
        let s = self.stats.lock().unwrap();
        json!({
            "dht_nodes": self.nodes.len(),
            "dht_queries": s.queries,
            "dht_pings": s.pings,
            "dht_find_nodes": s.find_nodes,
            "dht_get_peers": s.get_peers,
            "dht_announces": s.announces,
            "dht_other": s.other,
            "dht_nodes_asked": s.asked.len(),
            "dht_bytes_in": s.bytes_in,
            "dht_bytes_out": s.bytes_out,
            "dht_first_query_unix": s.first_query_unix,
            "dht_first_values_unix": s.first_values_unix,
        })
    }
}

fn error(tid: Vec<u8>, code: i64, text: &str) -> Vec<u8> {
    B::Dict(vec![
        ("t", B::Bytes(tid)),
        ("y", B::str("e")),
        ("e", B::List(vec![B::Int(code), B::str(text)])),
    ])
    .to_vec()
}

/// A peer's address, compact, if it is IPv4.
pub fn compact(a: SocketAddr) -> Option<[u8; 6]> {
    let SocketAddr::V4(a) = a else { return None };
    let mut c = [0u8; 6];
    c[..4].copy_from_slice(&a.ip().octets());
    c[4..].copy_from_slice(&a.port().to_be_bytes());
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> DhtSpec {
        DhtSpec {
            nodes: 300,
            dead: 0.3,
            rtt_ms: (20.0, 200.0),
            loss: 0.0,
            bootstrap: 1,
        }
    }

    /// Walks the made-up DHT as a client would (always asking the closest node not yet asked)
    /// and counts the hops to a node holding the peers.
    #[test]
    fn a_lookup_reaches_the_holders_in_a_few_hops() {
        let ih = [0x5a; 20];
        let d = Dht::build(&spec(), 7, ih, 6881);
        assert_eq!(d.holders.len(), K);
        let by_addr = |b: &[u8]| {
            d.nodes
                .iter()
                .position(|n| n.id[..] == b[..20])
                .map(|i| i as u32)
        };
        let mut known = vec![0u32];
        let mut asked = HashSet::new();
        for hop in 1..=20 {
            known.sort_by_key(|&j| xor(&d.nodes[j as usize].id, &ih));
            let Some(&next) = known
                .iter()
                .find(|&&j| !asked.contains(&j) && !d.nodes[j as usize].dead)
            else {
                panic!("ran out of nodes")
            };
            asked.insert(next);
            if d.holders.contains(&next) {
                assert!(hop >= 2, "found at once: the DHT is too flat");
                return;
            }
            for c in d.closest(next, &ih).chunks(26) {
                if let Some(j) = by_addr(c)
                    && !known.contains(&j)
                {
                    known.push(j);
                }
            }
        }
        panic!("no holder within 20 hops");
    }

    #[test]
    fn answers_get_peers_with_values_only_at_holders() {
        let ih = [0x11; 20];
        let d = Dht::build(&spec(), 3, ih, 6881);
        let peers: Peers = Arc::new(|| vec![[127, 0, 1, 1, 0x1a, 0xe1]]);
        let q = |id: &[u8; 20]| {
            B::Dict(vec![
                ("t", B::str("aa")),
                ("y", B::str("q")),
                ("q", B::str("get_peers")),
                (
                    "a",
                    B::Dict(vec![
                        ("id", B::Bytes(id.to_vec())),
                        ("info_hash", B::Bytes(ih.to_vec())),
                    ]),
                ),
            ])
            .to_vec()
        };
        let holder = *d.holders.iter().next().unwrap();
        let other = (0..300u32).find(|i| !d.holders.contains(i)).unwrap();
        let (r, values) = d.answer(holder, &q(&[0; 20]), &peers).unwrap();
        assert!(values);
        let (v, _) = decode(&r).unwrap();
        assert!(v.get("r").and_then(|r| r.get("values")).is_some());
        let (_, values) = d.answer(other, &q(&[0; 20]), &peers).unwrap();
        assert!(!values);
        assert_eq!(d.stats.lock().unwrap().get_peers, 2);
    }
}
