//! KRPC (BEP 5): the DHT's messages, bencoded dictionaries over UDP.
//!
//! Queries carry `ro: 1` (BEP 43): we say we are a read-only node, so other nodes don't put
//! us in their tables. Behind CGNAT nobody could reach us anyway, and it spares them lookups
//! that would time out on us.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};

use crate::bencode::{self, Value};
use crate::meta::Id20;

/// A query we send.
pub enum Query<'a> {
    FindNode(&'a Id20),
    /// With `scrape`, the node also sends its bloom filters of seeds and peers (BEP 33).
    GetPeers {
        info_hash: &'a Id20,
        scrape: bool,
    },
    AnnouncePeer {
        info_hash: &'a Id20,
        port: u16,
        token: &'a [u8],
        /// We have the whole torrent (BEP 33), so scrapes count us as a seed.
        seed: bool,
    },
}

pub fn query(tid: u16, me: &Id20, q: &Query<'_>) -> Vec<u8> {
    let tid = tid.to_be_bytes();
    let mut a = vec![(&b"id"[..], Value::Bytes(&me.0))];
    let name: &[u8] = match q {
        Query::FindNode(t) => {
            a.push((b"target", Value::Bytes(&t.0)));
            b"find_node"
        }
        Query::GetPeers { info_hash, scrape } => {
            a.push((b"info_hash", Value::Bytes(&info_hash.0)));
            if *scrape {
                a.push((b"scrape", Value::Int(1)));
            }
            b"get_peers"
        }
        Query::AnnouncePeer {
            info_hash,
            port,
            token,
            seed,
        } => {
            a.push((b"info_hash", Value::Bytes(&info_hash.0)));
            // implied_port: the port the query came from, which is what a NAT shows others.
            a.push((b"implied_port", Value::Int(1)));
            a.push((b"port", Value::Int(i64::from(*port))));
            if *seed {
                a.push((b"seed", Value::Int(1)));
            }
            a.push((b"token", Value::Bytes(token)));
            b"announce_peer"
        }
    };
    bencode::encode(&Value::Dict(vec![
        (b"t", Value::Bytes(&tid)),
        (b"y", Value::Bytes(b"q")),
        (b"q", Value::Bytes(name)),
        (b"a", Value::Dict(a)),
        (b"ro", Value::Int(1)),
    ]))
}

/// What a node answered to one of our queries.
#[derive(Debug, Default)]
pub struct Response {
    pub id: Id20,
    pub nodes: Vec<(Id20, SocketAddr)>,
    pub values: Vec<SocketAddr>,
    pub token: Option<Vec<u8>>,
    /// Where the node sees us from (BEP 42).
    pub ip: Option<SocketAddr>,
    /// Bloom filters of the seeds and the peers it knows for the torrent (BEP 33).
    pub bf_seeds: Option<Box<[u8; BLOOM_BYTES]>>,
    pub bf_peers: Option<Box<[u8; BLOOM_BYTES]>>,
}

/// A BEP 33 bloom filter: 2048 bits.
pub const BLOOM_BYTES: usize = 256;

/// Nodes and peers read from one answer, and the longest token kept (it is sent back when we
/// announce). An answer that fits one packet on the wire has fewer than 200 peers; one in
/// pieces can be 64 KiB, thousands of made-up addresses.
const MAX_NODES: usize = 64;
const MAX_VALUES: usize = 256;
const MAX_TOKEN: usize = 256;

/// A query another node sent us.
pub struct Incoming<'a> {
    pub tid: &'a [u8],
    pub method: &'a [u8],
    pub target: Option<Id20>,
    pub info_hash: Option<Id20>,
    pub token: Option<&'a [u8]>,
}

pub enum Message<'a> {
    Response(u16, Response),
    /// An error reply, or a reply we can't read: the query got an answer all the same.
    Error(u16),
    Query(Incoming<'a>),
}

fn id_of(v: Option<&Value<'_>>) -> Option<Id20> {
    v.and_then(Value::bytes)
        .and_then(|b| <[u8; 20]>::try_from(b).ok())
        .map(Id20)
}

/// A compact address: 6 bytes for IPv4, 18 for IPv6.
fn compact(b: &[u8]) -> Option<SocketAddr> {
    let (addr, port) = match b.len() {
        6 => {
            let ip = Ipv4Addr::new(b[0], b[1], b[2], b[3]);
            if ip.is_unspecified() || ip.is_broadcast() {
                return None;
            }
            (
                SocketAddr::V4(SocketAddrV4::new(ip, 0)),
                u16::from_be_bytes([b[4], b[5]]),
            )
        }
        18 => {
            let ip = Ipv6Addr::from(<[u8; 16]>::try_from(&b[..16]).ok()?);
            if ip.is_unspecified() || ip.is_multicast() {
                return None;
            }
            (
                SocketAddr::V6(SocketAddrV6::new(ip, 0, 0, 0)),
                u16::from_be_bytes([b[16], b[17]]),
            )
        }
        _ => return None,
    };
    (port != 0).then(|| SocketAddr::new(addr.ip(), port))
}

fn put_compact(out: &mut Vec<u8>, addr: &SocketAddr) {
    match addr {
        SocketAddr::V4(a) => out.extend_from_slice(&a.ip().octets()),
        SocketAddr::V6(a) => out.extend_from_slice(&a.ip().octets()),
    }
    out.extend_from_slice(&addr.port().to_be_bytes());
}

/// `nodes` (26 bytes each) or `nodes6` (38 bytes each).
fn nodes(b: &[u8], len: usize) -> impl Iterator<Item = (Id20, SocketAddr)> + '_ {
    b.chunks_exact(len)
        .filter_map(|c| Some((Id20(c[..20].try_into().ok()?), compact(&c[20..])?)))
}

pub fn parse(pkt: &[u8]) -> Option<Message<'_>> {
    let v = bencode::decode(pkt).ok()?;
    let tid = v.bytes_of("t")?;
    let tid16 = <[u8; 2]>::try_from(tid).ok().map(u16::from_be_bytes);
    match v.bytes_of("y")? {
        b"r" => {
            let tid = tid16?;
            let Some(r) = v.get("r") else {
                return Some(Message::Error(tid));
            };
            let Some(id) = id_of(r.get("id")) else {
                return Some(Message::Error(tid));
            };
            let nodes = nodes(r.bytes_of("nodes").unwrap_or_default(), 26)
                .filter(|(_, a)| a.is_ipv4())
                .chain(
                    nodes(r.bytes_of("nodes6").unwrap_or_default(), 38)
                        .filter(|(_, a)| a.is_ipv6()),
                )
                .take(MAX_NODES)
                .collect();
            let values = r
                .get("values")
                .and_then(Value::list)
                .unwrap_or_default()
                .iter()
                .filter_map(|p| compact(p.bytes()?))
                .take(MAX_VALUES)
                .collect();
            let token = r
                .bytes_of("token")
                .filter(|t| t.len() <= MAX_TOKEN)
                .map(<[u8]>::to_vec);
            let ip = v.bytes_of("ip").and_then(compact);
            let bloom = |k| {
                r.bytes_of(k)
                    .and_then(|b| <[u8; BLOOM_BYTES]>::try_from(b).ok())
                    .map(Box::new)
            };
            Some(Message::Response(
                tid,
                Response {
                    id,
                    nodes,
                    values,
                    token,
                    ip,
                    bf_seeds: bloom("BFsd"),
                    bf_peers: bloom("BFpe"),
                },
            ))
        }
        b"e" => Some(Message::Error(tid16?)),
        b"q" => {
            let a = v.get("a");
            // The borrowed parts outlive `v` only through `pkt`: copy the small ones out.
            let method = v.bytes_of("q")?;
            Some(Message::Query(Incoming {
                tid,
                method,
                target: id_of(a.and_then(|a| a.get("target"))),
                info_hash: id_of(a.and_then(|a| a.get("info_hash"))),
                token: a.and_then(|a| a.bytes_of("token")),
            }))
        }
        _ => None,
    }
}

/// Our reply to a query: our id, and for find_node and get_peers the closest nodes we know
/// (and a token for get_peers). `to` is where it goes, which the reply names (BEP 42).
pub fn reply(
    tid: &[u8],
    me: &Id20,
    to: SocketAddr,
    found: &[(Id20, SocketAddr)],
    token: Option<&[u8]>,
) -> Vec<u8> {
    let (mut n4, mut n6) = (Vec::new(), Vec::new());
    for (id, addr) in found {
        let out = if addr.is_ipv4() { &mut n4 } else { &mut n6 };
        out.extend_from_slice(&id.0);
        put_compact(out, addr);
    }
    let mut ip = Vec::with_capacity(18);
    put_compact(&mut ip, &to);
    let mut r = vec![(&b"id"[..], Value::Bytes(&me.0))];
    if !n4.is_empty() {
        r.push((b"nodes", Value::Bytes(&n4)));
    }
    if !n6.is_empty() {
        r.push((b"nodes6", Value::Bytes(&n6)));
    }
    if let Some(t) = token {
        r.push((b"token", Value::Bytes(t)));
    }
    bencode::encode(&Value::Dict(vec![
        (b"t", Value::Bytes(tid)),
        (b"y", Value::Bytes(b"r")),
        (b"ip", Value::Bytes(&ip)),
        (b"r", Value::Dict(r)),
    ]))
}

pub fn error(tid: &[u8], code: i64, text: &str) -> Vec<u8> {
    bencode::encode(&Value::Dict(vec![
        (b"t", Value::Bytes(tid)),
        (b"y", Value::Bytes(b"e")),
        (
            b"e",
            Value::List(vec![Value::Int(code), Value::Bytes(text.as_bytes())]),
        ),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_get_peers_reply() {
        let me = Id20([1; 20]);
        let node = (Id20([2; 20]), "10.0.0.2:6881".parse().unwrap());
        let node6 = (Id20([5; 20]), "[2001:db8::5]:6881".parse().unwrap());
        let us = "203.0.113.9:4000".parse().unwrap();
        let pkt = reply(&7u16.to_be_bytes(), &me, us, &[node, node6], Some(b"tok"));
        let Some(Message::Response(tid, r)) = parse(&pkt) else {
            panic!("not a response")
        };
        assert_eq!(tid, 7);
        assert_eq!(r.id, me);
        assert_eq!(r.nodes, vec![node, node6]);
        assert_eq!(r.ip, Some(us));
        assert_eq!(r.token.as_deref(), Some(&b"tok"[..]));
    }

    #[test]
    fn a_query_reads_back() {
        let me = Id20([3; 20]);
        let ih = Id20([4; 20]);
        let pkt = query(
            9,
            &me,
            &Query::GetPeers {
                info_hash: &ih,
                scrape: false,
            },
        );
        let Some(Message::Query(q)) = parse(&pkt) else {
            panic!("not a query")
        };
        assert_eq!(q.method, b"get_peers");
        assert_eq!(q.info_hash, Some(ih));
        assert_eq!(q.tid, &9u16.to_be_bytes());
        assert!(pkt.windows(7).any(|w| w == b"2:roi1e"));
    }

    #[test]
    fn ipv6_values() {
        let pkt = b"d1:rd2:id20:aaaaaaaaaaaaaaaaaaaa6:valuesl18:\x20\x01\x0d\xb8\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x07\x1a\xe1ee1:t2:\x00\x051:y1:re";
        let Some(Message::Response(5, r)) = parse(pkt) else {
            panic!("not a response")
        };
        assert_eq!(r.values, vec!["[2001:db8::7]:6881".parse().unwrap()]);
    }

    #[test]
    fn values_and_bad_addresses() {
        // A reply with two peers, one of them port 0 (dropped).
        let pkt = b"d1:rd2:id20:aaaaaaaaaaaaaaaaaaaa6:valuesl6:\x7f\x00\x00\x01\x1a\xe16:\x7f\x00\x00\x02\x00\x00ee1:t2:\x00\x051:y1:re";
        let Some(Message::Response(5, r)) = parse(pkt) else {
            panic!("not a response")
        };
        assert_eq!(r.values, vec!["127.0.0.1:6881".parse().unwrap()]);
    }

    #[test]
    fn an_answer_full_of_made_up_addresses_is_cut() {
        let nodes: Vec<u8> = (0..2000u32)
            .flat_map(|i| {
                let mut n = vec![3u8; 20];
                n.extend_from_slice(&(0x0a00_0001 + i).to_be_bytes());
                n.extend_from_slice(&[0x1a, 0xe1]);
                n
            })
            .collect();
        let value = [10, 0, 0, 1, 0x1a, 0xe1];
        let pkt = bencode::encode(&Value::Dict(vec![
            (b"t", Value::Bytes(&[0, 1])),
            (b"y", Value::Bytes(b"r")),
            (
                b"r",
                Value::Dict(vec![
                    (b"id", Value::Bytes(&[9; 20])),
                    (b"nodes", Value::Bytes(&nodes)),
                    (b"token", Value::Bytes(&[0; 5000])),
                    (b"values", Value::List(vec![Value::Bytes(&value); 5000])),
                ]),
            ),
        ]));
        let Some(Message::Response(1, r)) = parse(&pkt) else {
            panic!("not read");
        };
        assert_eq!((r.nodes.len(), r.values.len()), (MAX_NODES, MAX_VALUES));
        assert_eq!(r.token, None);
    }
}
