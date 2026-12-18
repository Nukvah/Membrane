//! The network between the client and the peers in the `utp-*` scenarios, where the peers
//! speak only uTP (BEP 29) and the client has to dial them, as behind CGNAT.
//!
//! Each peer's uTP socket sits behind a relay on the peer's address. The relay delays every
//! packet by half the peer's round trip each way, loses some at random, and puts them through
//! two links shared by all peers, like a home line: down (peers to client) at the scenario's
//! line speed and up (client to peers) at its upload speed. Each link has a queue of a few
//! hundred milliseconds, like a router's buffer; a packet that finds it full is dropped. How
//! long packets waited in each queue shows whether the sender fills the line without piling up
//! delay (LEDBAT's job), which on the up link is the client's own uTP.
//!
//! The peers' uTP is `librqbit-utp`, pinned: a fixed yardstick. Whether the client works with
//! other uTP stacks is the interop test's job.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Context;
use serde_json::json;
use tokio::net::UdpSocket;

use crate::data::Rng;

#[derive(Clone)]
pub struct UtpSpec {
    /// Share of packets lost, each way.
    pub loss: f64,
    /// Longest wait in the down and the up link's queue, milliseconds.
    pub down_queue_ms: f64,
    pub up_queue_ms: f64,
}

/// A line shared by all peers, with a queue in front of it.
pub struct Link {
    /// Bytes a second; `None` is no limit (and no queue).
    rate: Option<f64>,
    queue: Duration,
    free_at: Mutex<Instant>,
    /// Each packet's wait in the queue, milliseconds.
    waits: Mutex<Vec<f32>>,
    drops: AtomicU64,
}

impl Link {
    pub fn new(rate: Option<f64>, queue_ms: f64) -> Self {
        Self {
            rate,
            queue: Duration::from_secs_f64(queue_ms / 1000.0),
            free_at: Mutex::new(Instant::now()),
            waits: Mutex::new(Vec::new()),
            drops: AtomicU64::new(0),
        }
    }

    /// Puts a packet of `len` bytes on the link now: how long until it is through, or `None`
    /// if the queue is full and it is dropped.
    fn admit(&self, len: usize) -> Option<Duration> {
        let rate = self.rate?;
        let now = Instant::now();
        let mut free = self.free_at.lock().unwrap();
        let start = (*free).max(now);
        let wait = start - now;
        if wait > self.queue {
            self.drops.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        *free = start + Duration::from_secs_f64(len as f64 / rate);
        self.waits.lock().unwrap().push(wait.as_secs_f32() * 1000.0);
        Some(*free - now)
    }

    fn send_in(&self, len: usize) -> Option<Duration> {
        match self.rate {
            Some(_) => self.admit(len),
            None => Some(Duration::ZERO),
        }
    }

    fn summary(&self, name: &str) -> Vec<(String, serde_json::Value)> {
        let mut w = self.waits.lock().unwrap().clone();
        w.sort_by(f32::total_cmp);
        let q = |p: f64| {
            (!w.is_empty()).then(|| {
                let v = w[((w.len() - 1) as f64 * p).round() as usize];
                (f64::from(v) * 10.0).round() / 10.0
            })
        };
        vec![
            (format!("utp_{name}_queue_p50_ms"), json!(q(0.5))),
            (format!("utp_{name}_queue_p95_ms"), json!(q(0.95))),
            (format!("utp_{name}_packets"), json!(w.len())),
            (
                format!("utp_{name}_queue_drops"),
                json!(self.drops.load(Ordering::Relaxed)),
            ),
        ]
    }
}

pub struct Net {
    pub down: Link,
    pub up: Link,
    loss: f64,
    lost: AtomicU64,
}

impl Net {
    pub fn new(spec: &UtpSpec, down_rate: Option<f64>, up_rate: Option<f64>) -> Self {
        Self {
            down: Link::new(down_rate, spec.down_queue_ms),
            up: Link::new(up_rate, spec.up_queue_ms),
            loss: spec.loss,
            lost: AtomicU64::new(0),
        }
    }

    pub fn result(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut m: serde_json::Map<_, _> = self
            .down
            .summary("down")
            .into_iter()
            .chain(self.up.summary("up"))
            .collect();
        m.insert("utp_lost".into(), json!(self.lost.load(Ordering::Relaxed)));
        m
    }
}

/// Where peer `i`'s own uTP socket listens, behind its relay.
pub fn inner_addr(i: usize, port: u16) -> SocketAddr {
    SocketAddr::from((
        Ipv4Addr::new(127, 1, (i / 250) as u8, 1 + (i % 250) as u8),
        port,
    ))
}

/// Relays packets between the client and peer `i`'s uTP socket at `inner`: the client sees
/// the peer at `front`.
pub async fn relay(
    net: Arc<Net>,
    i: usize,
    front: SocketAddr,
    inner: SocketAddr,
    rtt: Duration,
    seed: u64,
) -> anyhow::Result<()> {
    let front = Arc::new(
        UdpSocket::bind(front)
            .await
            .with_context(|| format!("relay {front}"))?,
    );
    let back = Arc::new(
        UdpSocket::bind((
            Ipv4Addr::new(127, 2, (i / 250) as u8, 1 + (i % 250) as u8),
            0,
        ))
        .await?,
    );
    back.connect(inner).await?;
    let one_way = rtt / 2;
    let client: Arc<Mutex<Option<SocketAddr>>> = Arc::default();
    {
        // Client to peer: the up link.
        let (net, front, back, client) = (net.clone(), front.clone(), back.clone(), client.clone());
        let mut rng = Rng::new(seed ^ (i as u64 + 1).wrapping_mul(0x3000_0007));
        tokio::spawn(async move {
            let mut buf = vec![0u8; 65536];
            loop {
                let Ok((n, from)) = front.recv_from(&mut buf).await else {
                    continue;
                };
                *client.lock().unwrap() = Some(from);
                if rng.chance(net.loss) {
                    net.lost.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let Some(d) = net.up.send_in(n) else { continue };
                let (pkt, back) = (buf[..n].to_vec(), back.clone());
                tokio::spawn(async move {
                    tokio::time::sleep(d + one_way).await;
                    let _ = back.send(&pkt).await;
                });
            }
        });
    }
    // Peer to client: the down link.
    let mut rng = Rng::new(seed ^ (i as u64 + 1).wrapping_mul(0x4000_0009));
    tokio::spawn(async move {
        let mut buf = vec![0u8; 65536];
        loop {
            let Ok(n) = back.recv(&mut buf).await else {
                continue;
            };
            let Some(to) = *client.lock().unwrap() else {
                continue;
            };
            if rng.chance(net.loss) {
                net.lost.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            let Some(d) = net.down.send_in(n) else {
                continue;
            };
            let (pkt, front) = (buf[..n].to_vec(), front.clone());
            tokio::spawn(async move {
                tokio::time::sleep(d + one_way).await;
                let _ = front.send_to(&pkt, to).await;
            });
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_queue_drops() {
        // 1 MB/s, 10 ms of queue: about 10 packets of 1000 bytes wait, the rest are dropped.
        let l = Link::new(Some(1e6), 10.0);
        let through = (0..50).filter(|_| l.admit(1000).is_some()).count();
        assert!((10..=12).contains(&through), "{through}");
        assert_eq!(l.drops.load(Ordering::Relaxed), 50 - through as u64);
    }

    #[test]
    fn no_rate_no_queue() {
        let l = Link::new(None, 10.0);
        assert_eq!(l.send_in(1500), Some(Duration::ZERO));
        assert!(l.waits.lock().unwrap().is_empty());
    }
}
