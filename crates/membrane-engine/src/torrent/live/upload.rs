//! The upload queue: blocks peers asked of us wait here for the upload caps (the
//! torrent's, then the session's), and go to the peer's connection to be read and sent.
//!
//! Each peer has its own queue, and when the caps hold the upload back, the next block goes
//! to the peer whose turn it is by weight (weighted fair queueing): a peer's weight is an even
//! share ([`EVEN_SHARE`] of the upload split among the peers asking) plus the rest in
//! proportion to what it sends us. One queue for all, first come first served, gave the
//! upload to whoever kept the most requests open: in a recorded real download, peers with
//! 2000-deep queues that sent nothing back took most of it, and the peer that sent us the
//! most got so little that it choked us again and again. While seeding nobody sends, so
//! every peer gets the same share. Without a cap every block goes at once, as before.

use std::{
    collections::{HashMap, VecDeque},
    net::SocketAddr,
    num::NonZeroU32,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

use tokio::sync::mpsc::{UnboundedReceiver, error::TryRecvError};

use crate::meta::ChunkInfo;
use crate::wire::WriterRequest;
use crate::wire::msg::{Message, Request};

use super::{
    LiveTorrent,
    limits::Owed,
    peers::{PeerCountersAtomic, PeerTx},
};

/// A block a peer asked for.
pub(crate) struct UploadRequest {
    pub addr: SocketAddr,
    pub counters: Arc<PeerCountersAtomic>,
    pub tx: PeerTx,
    pub chunk: ChunkInfo,
    /// What we owe the peer: a request dropped here without an answer is taken off it.
    pub owed: Arc<Owed>,
}

pub(crate) type UploadTx = tokio::sync::mpsc::UnboundedSender<UploadRequest>;

/// The part of the upload split evenly among the peers asking; the rest goes by what each
/// sends us. Enough for a newcomer (or a peer just unchoked) to see that we give back.
const EVEN_SHARE: f64 = 0.25;
/// How often the rates behind the weights are measured, and over about how long they
/// average.
const MEASURE_EVERY: Duration = Duration::from_secs(1);
const RATE_SPAN: f64 = 10.0;

/// One peer's waiting blocks and its place in the turns.
struct PeerQueue {
    counters: Arc<PeerCountersAtomic>,
    tx: PeerTx,
    owed: Arc<Owed>,
    blocks: VecDeque<ChunkInfo>,
    /// Where its last block ended, in virtual time (bytes over weight): where its next one
    /// starts.
    finish: f64,
    /// Bytes a second it sent us, averaged, and the count it was measured from.
    rate: f64,
    fetched: u64,
    weight: f64,
}

/// The turns: per-peer queues and the clock they are served by.
#[derive(Default)]
struct Turns {
    peers: HashMap<SocketAddr, PeerQueue>,
    /// Virtual time: the start of the block sent last.
    now: f64,
    measured: Option<Instant>,
}

impl Turns {
    fn push(&mut self, r: UploadRequest) {
        let q = self.peers.entry(r.addr).or_insert_with(|| PeerQueue {
            fetched: r.counters.fetched_bytes.load(Ordering::Relaxed),
            counters: r.counters.clone(),
            tx: r.tx.clone(),
            owed: r.owed.clone(),
            blocks: VecDeque::new(),
            finish: 0.0,
            rate: 0.0,
            weight: 1.0,
        });
        if q.tx.is_closed() && !r.tx.is_closed() {
            // The peer came back on a new connection.
            q.tx = r.tx;
            q.counters = r.counters;
            q.owed = r.owed;
            q.fetched = q.counters.fetched_bytes.load(Ordering::Relaxed);
            q.blocks.clear();
        }
        if q.blocks.is_empty() {
            // Idle until now: its turns start from the clock, with no credit saved up.
            q.finish = q.finish.max(self.now);
        }
        q.blocks.push_back(r.chunk);
    }

    fn is_empty(&self) -> bool {
        self.peers.values().all(|q| q.blocks.is_empty())
    }

    /// Drops what closed connections asked for, and refuses what peers we choke since
    /// asked for (a reject with the fast extension, else nothing) without waiting for the
    /// caps.
    fn sweep(&mut self, state: &LiveTorrent) {
        self.peers.retain(|addr, q| {
            if q.tx.is_closed() {
                return false;
            }
            if !q.blocks.is_empty() && !q.counters.unchoked.load(Ordering::Relaxed) {
                if state.peers.with_live(*addr, |l| l.fast).unwrap_or(false) {
                    for c in q.blocks.drain(..) {
                        let reject = Request::new(c.piece_index.get(), c.offset, c.size);
                        let _ = q.tx.send(WriterRequest::Message(Message::Reject(reject)));
                    }
                }
                q.owed.paid(q.blocks.len());
                q.blocks.clear();
            }
            true
        });
    }

    /// Measures what each peer sends us, at most once a [`MEASURE_EVERY`], and sets the
    /// weights from it.
    fn measure(&mut self, now: Instant) {
        let secs = match self.measured {
            Some(t) if now.saturating_duration_since(t) < MEASURE_EVERY => return,
            Some(t) => now.saturating_duration_since(t).as_secs_f64(),
            None => 0.0,
        };
        self.measured = Some(now);
        for q in self.peers.values_mut() {
            let fetched = q.counters.fetched_bytes.load(Ordering::Relaxed);
            if secs > 0.0 {
                let got = fetched.saturating_sub(q.fetched) as f64 / secs;
                q.rate += (got - q.rate) * (secs / RATE_SPAN).min(1.0);
            }
            q.fetched = fetched;
        }
        set_weights(self.peers.values_mut().map(|q| (q.rate, &mut q.weight)));
    }

    /// The peer whose block ends first in virtual time, and when that block starts.
    fn next(&self) -> Option<(SocketAddr, f64)> {
        self.peers
            .iter()
            .filter(|(_, q)| !q.blocks.is_empty())
            .map(|(a, q)| {
                let len = q.blocks.front().map_or(0, |c| c.size);
                (*a, q.finish, q.finish + f64::from(len) / q.weight)
            })
            .min_by(|a, b| a.2.total_cmp(&b.2).then(a.0.cmp(&b.0)))
            .map(|(a, start, _)| (a, start))
    }
}

/// Weights from rates (bytes a second each peer sends us): an even share of
/// [`EVEN_SHARE`], the rest by rate. All even when nobody sends.
fn set_weights<'a>(peers: impl Iterator<Item = (f64, &'a mut f64)>) {
    let peers: Vec<(f64, &mut f64)> = peers.collect();
    let n = peers.len() as f64;
    let total: f64 = peers.iter().map(|(r, _)| r.max(0.0)).sum();
    for (rate, w) in peers {
        *w = if total > 0.0 {
            EVEN_SHARE / n + (1.0 - EVEN_SHARE) * rate.max(0.0) / total
        } else {
            1.0 / n
        };
    }
}

/// Sends the waiting blocks in turn (see the module docs) as the caps let them go.
pub(super) async fn run(
    state: Arc<LiveTorrent>,
    mut rx: UnboundedReceiver<UploadRequest>,
) -> crate::wire::Result<()> {
    let mut turns = Turns::default();
    loop {
        // Take every request already here, so the turn below sees them all.
        loop {
            match rx.try_recv() {
                Ok(r) => turns.push(r),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }
        turns.sweep(&state);
        if turns.is_empty() {
            match rx.recv().await {
                Some(r) => turns.push(r),
                None => return Ok(()),
            }
            continue;
        }
        turns.measure(Instant::now());
        let Some((addr, start)) = turns.next() else {
            continue;
        };
        let q = turns.peers.get_mut(&addr).expect("picked from the map");
        let Some(chunk) = q.blocks.pop_front() else {
            continue;
        };
        let tx = q.tx.clone();
        let counters = q.counters.clone();
        let owed = q.owed.clone();
        q.finish = start + f64::from(chunk.size) / q.weight;
        turns.now = start;
        let Some(len) = NonZeroU32::new(chunk.size) else {
            continue;
        };
        let session = state.session_traffic.clone();
        let wait = async {
            state.shared.kept.traffic.upload(len).await;
            if let Some(s) = &session {
                s.upload(len).await;
            }
        };
        tokio::select! {
            _ = tx.closed() => continue,
            _ = wait => {}
        }
        if !counters.unchoked.load(Ordering::Relaxed) {
            if state.peers.with_live(addr, |l| l.fast).unwrap_or(false) {
                let reject = Request::new(chunk.piece_index.get(), chunk.offset, chunk.size);
                let _ = tx.send(WriterRequest::Message(Message::Reject(reject)));
            } else {
                owed.paid(1);
            }
            continue;
        }
        let _ = tx.send(WriterRequest::ReadChunkRequest(chunk));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weights(rates: &[f64]) -> Vec<f64> {
        let mut w = vec![0.0; rates.len()];
        set_weights(rates.iter().copied().zip(w.iter_mut()));
        w
    }

    /// Takes turns as `run` does, without the caps: whose block goes, `n` times.
    fn serve(turns: &mut Turns, n: usize) -> Vec<SocketAddr> {
        (0..n)
            .map(|_| {
                let (addr, start) = turns.next().unwrap();
                let q = turns.peers.get_mut(&addr).unwrap();
                let c = q.blocks.pop_front().unwrap();
                q.finish = start + f64::from(c.size) / q.weight;
                turns.now = start;
                addr
            })
            .collect()
    }

    #[test]
    fn turns_follow_the_weights_and_a_deep_queue_does_not_win() {
        let lengths = crate::meta::Lengths::new(64 * 16384, 16384).unwrap();
        let piece = lengths.validate_piece_index(0).unwrap();
        let chunk = lengths.iter_chunk_infos(piece).next().unwrap();
        let giver: SocketAddr = "10.0.0.1:6881".parse().unwrap();
        let taker: SocketAddr = "10.0.0.2:6881".parse().unwrap();
        let mut turns = Turns::default();
        let mut keep = Vec::new();
        for (addr, blocks) in [(taker, 500), (giver, 20)] {
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            keep.push(rx);
            let counters = Arc::new(PeerCountersAtomic::default());
            for _ in 0..blocks {
                turns.push(UploadRequest {
                    addr,
                    counters: counters.clone(),
                    tx: tx.clone(),
                    chunk,
                    owed: Default::default(),
                });
            }
        }
        // The giver sends us 1 MB/s, the taker nothing: 0.875 and 0.125.
        turns.peers.get_mut(&giver).unwrap().rate = 1e6;
        set_weights(turns.peers.values_mut().map(|q| (q.rate, &mut q.weight)));
        let got = serve(&mut turns, 16);
        let to_giver = got.iter().filter(|a| **a == giver).count();
        assert_eq!(to_giver, 14, "{got:?}");
        // Once the giver has nothing waiting, the taker gets every block.
        let rest = serve(&mut turns, 20);
        assert_eq!(rest.iter().filter(|a| **a == giver).count(), 6);
        assert!(rest[6..].iter().all(|a| *a == taker));
    }

    #[test]
    fn nobody_sending_means_even_weights() {
        assert_eq!(weights(&[0.0, 0.0, 0.0, 0.0]), vec![0.25; 4]);
    }

    #[test]
    fn peers_that_send_us_more_get_more() {
        // One sends 3 MB/s, one 1 MB/s, two nothing.
        let w = weights(&[3e6, 1e6, 0.0, 0.0]);
        let even = EVEN_SHARE / 4.0;
        assert!((w[0] - (even + (1.0 - EVEN_SHARE) * 0.75)).abs() < 1e-9);
        assert!((w[1] - (even + (1.0 - EVEN_SHARE) * 0.25)).abs() < 1e-9);
        assert!((w[2] - even).abs() < 1e-9);
        assert!((w.iter().sum::<f64>() - 1.0).abs() < 1e-9);
    }
}
