//! The routing table: nodes we know, up to K in each bucket, a bucket being the nodes that
//! share the same number of leading bits with our id. Close to us a bucket holds few nodes,
//! far away it could hold millions, so we know our neighbourhood well and the rest sparsely,
//! which is what makes a lookup take only a few hops.
//!
//! Only nodes that answered us count as good. Nodes from a saved table come in unverified:
//! good enough to start a lookup from, but replaced first.

use std::net::SocketAddr;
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

#[derive(Clone, Debug)]
pub struct Node {
    pub id: Id20,
    pub addr: SocketAddr,
    /// When it last answered us; `None` for a node we haven't heard from yet.
    pub seen: Option<Instant>,
    pub fails: u8,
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
                };
            }
            return;
        }
        let node = Node {
            id,
            addr,
            seen: seen.then_some(now),
            fails: 0,
        };
        if b.len() < K {
            b.push(node);
            return;
        }
        if !seen {
            return;
        }
        // Full: a node that keeps missing goes first, then one never heard from.
        let worst = b
            .iter()
            .enumerate()
            .max_by_key(|(_, n)| (n.fails, n.seen.is_none()))
            .filter(|(_, n)| n.fails > 0 || n.seen.is_none())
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
