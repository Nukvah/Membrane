//! The routing table: nodes we know, up to K in each bucket, a bucket being the nodes that
//! share the same number of leading bits with our id. Close to us a bucket holds few nodes,
//! far away it could hold millions, so we know our neighbourhood well and the rest sparsely,
//! which is what makes a lookup take only a few hops.
//!
//! Nodes whose id fits their address (BEP 42) are kept over nodes whose id doesn't: anyone
//! can pick an id next to a torrent to hide it, but not one that also fits an address they
//! don't have. Others are still taken, many clients don't follow BEP 42 yet.
//!
//! Only nodes that answered us count as good. Nodes from a saved table come in unverified:
//! good enough to start a lookup from, but replaced first.

use std::net::{IpAddr, SocketAddr};
use std::time::Instant;

use crate::meta::Id20;

pub const K: usize = 8;
/// A node that missed this many queries in a row is dropped.
const MAX_FAILS: u8 = 3;

pub fn distance(a: &Id20, b: &Id20) -> Id20 {
    Id20(std::array::from_fn(|i| a.0[i] ^ b.0[i]))
}

/// Leading bits two ids share (160 for the same id).
pub fn common_bits(a: &Id20, b: &Id20) -> usize {
    let d = distance(a, b);
    d.0.iter()
        .position(|&x| x != 0)
        .map_or(160, |i| i * 8 + d.0[i].leading_zeros() as usize)
}

/// CRC-32C (Castagnoli), which BEP 42 uses.
fn crc32c(b: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &x in b {
        crc ^= u32::from(x);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0x82f6_3b78
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// BEP 42: the first 21 bits of a node's id come from its address. Addresses on a local
/// network are exempt.
pub fn id_fits(id: &Id20, ip: IpAddr) -> bool {
    if !crate::torrent::info::is_public_ip(ip) {
        return true;
    }
    let r = id.0[19] & 7;
    let crc = match ip {
        IpAddr::V4(v4) => {
            let mut b = (u32::from(v4) & 0x030f_3fff).to_be_bytes();
            b[0] |= r << 5;
            crc32c(&b)
        }
        IpAddr::V6(v6) => {
            let mut b = (u64::from_be_bytes(v6.octets()[..8].try_into().expect("8 bytes"))
                & 0x0103_070f_1f3f_7fff)
                .to_be_bytes();
            b[0] |= r << 5;
            crc32c(&b)
        }
    };
    let c = crc.to_be_bytes();
    id.0[0] == c[0] && id.0[1] == c[1] && (id.0[2] & 0xf8) == (c[2] & 0xf8)
}

#[derive(Clone, Debug)]
pub struct Node {
    pub id: Id20,
    pub addr: SocketAddr,
    /// When it last answered us; `None` for a node we haven't heard from yet.
    pub seen: Option<Instant>,
    pub fails: u8,
    /// Its id fits its address (BEP 42).
    pub fits: bool,
}

pub struct Table {
    me: Id20,
    buckets: Vec<Vec<Node>>,
}

impl Table {
    pub fn new(me: Id20) -> Self {
        Self {
            me,
            buckets: vec![Vec::new(); 161],
        }
    }

    pub fn len(&self) -> usize {
        self.buckets.iter().map(Vec::len).sum()
    }

    /// Nodes that answered us at least once and missed nothing since.
    pub fn good(&self) -> usize {
        self.buckets
            .iter()
            .flatten()
            .filter(|n| n.seen.is_some() && n.fails == 0)
            .count()
    }

    /// A node answered us (`seen`) or came from a saved table (not seen).
    pub fn add(&mut self, id: Id20, addr: SocketAddr, seen: bool) {
        if id == self.me {
            return;
        }
        let now = Instant::now();
        let b = &mut self.buckets[common_bits(&self.me, &id)];
        if let Some(n) = b.iter_mut().find(|n| n.id == id || n.addr == addr) {
            if seen {
                *n = Node {
                    id,
                    addr,
                    seen: Some(now),
                    fails: 0,
                    fits: id_fits(&id, addr.ip()),
                };
            }
            return;
        }
        let node = Node {
            id,
            addr,
            seen: seen.then_some(now),
            fails: 0,
            fits: id_fits(&id, addr.ip()),
        };
        if b.len() < K {
            b.push(node);
            return;
        }
        if !seen {
            return;
        }
        // Full: a node that keeps missing goes first, then one never heard from, then (for a
        // node whose id fits) one whose id doesn't.
        let fits = node.fits;
        let worst = b
            .iter()
            .enumerate()
            .max_by_key(|(_, n)| (n.fails, n.seen.is_none(), !n.fits))
            .filter(|(_, n)| n.fails > 0 || n.seen.is_none() || (fits && !n.fits))
            .map(|(i, _)| i);
        if let Some(i) = worst {
            b[i] = node;
        }
    }

    /// A query to `addr` went unanswered.
    pub fn failed(&mut self, addr: SocketAddr) {
        for b in &mut self.buckets {
            if let Some(i) = b.iter().position(|n| n.addr == addr) {
                b[i].fails += 1;
                if b[i].fails >= MAX_FAILS {
                    b.swap_remove(i);
                }
                return;
            }
        }
    }

    /// The `n` nodes closest to `target`, nodes that keep missing last.
    pub fn closest(&self, target: &Id20, n: usize) -> Vec<(Id20, SocketAddr)> {
        let mut all: Vec<&Node> = self.buckets.iter().flatten().collect();
        all.sort_by_key(|x| (x.fails > 0, distance(&x.id, target)));
        all.iter().take(n).map(|x| (x.id, x.addr)).collect()
    }

    pub fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.buckets.iter().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(first: u8) -> Id20 {
        let mut b = [0u8; 20];
        b[0] = first;
        Id20(b)
    }

    fn addr(i: u8) -> SocketAddr {
        SocketAddr::from(([10, 0, 0, i], 6881))
    }

    #[test]
    fn buckets_fill_up_to_k_and_take_answering_nodes_over_silent_ones() {
        let mut t = Table::new(id(0));
        // All in bucket 0 (first bit set).
        for i in 0..10u8 {
            t.add(id(0x80 | i), addr(i), false);
        }
        assert_eq!(t.len(), K);
        t.add(id(0x90), addr(50), true);
        assert_eq!(t.len(), K);
        assert!(t.nodes().any(|n| n.addr == addr(50)));
    }

    #[test]
    fn bep42_examples() {
        // The table in BEP 42: address, last byte of the id, first three bytes.
        for (ip, r, start) in [
            ("124.31.75.21", 0x01, [0x5f, 0xbf, 0xbf]),
            ("21.75.31.124", 0x56, [0x5a, 0x3c, 0xe9]),
            ("65.23.51.170", 0x16, [0xa5, 0xd4, 0x32]),
            ("84.124.73.14", 0x41, [0x1b, 0x03, 0x21]),
            ("43.213.53.83", 0x5a, [0xe5, 0x6f, 0x6c]),
        ] {
            let mut b = [0u8; 20];
            b[..3].copy_from_slice(&start);
            b[19] = r;
            assert!(id_fits(&Id20(b), ip.parse().unwrap()), "{ip}");
            b[0] ^= 1;
            assert!(!id_fits(&Id20(b), ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn a_fitting_id_takes_the_place_of_one_that_does_not() {
        // All in bucket 0: their first bit differs from ours.
        let mut t = Table::new(id(0x9b));
        let ip = |i: u8| SocketAddr::from(([84, 124, 73, i], 6881));
        for i in 0..K as u8 {
            t.add(id(i), ip(i), true);
        }
        let mut good = [0u8; 20];
        good[..3].copy_from_slice(&[0x1b, 0x03, 0x21]);
        good[19] = 0x41;
        t.add(
            Id20(good),
            SocketAddr::from(([84, 124, 73, 14], 6881)),
            true,
        );
        assert!(t.nodes().any(|n| n.id == Id20(good)));
        assert_eq!(t.len(), K);
    }

    #[test]
    fn three_misses_and_a_node_is_gone() {
        let mut t = Table::new(id(0));
        t.add(id(0x40), addr(1), true);
        for _ in 0..3 {
            t.failed(addr(1));
        }
        assert_eq!(t.len(), 0);
    }

    #[test]
    fn closest_first() {
        let mut t = Table::new(id(0));
        for i in 1..20u8 {
            t.add(id(i), addr(i), true);
        }
        let c = t.closest(&id(5), 3);
        assert_eq!(c[0].0, id(5));
        assert_eq!(c.len(), 3);
    }
}
