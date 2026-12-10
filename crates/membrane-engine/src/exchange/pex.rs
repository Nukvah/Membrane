//! Peer exchange (BEP 11), from librqbit's `torrent_state/live`: every minute each peer that
//! speaks it gets the peers we connected to since the last message and the ones that left,
//! at most 50 of each; the lists peers send us give new peers to try.
//!
//! Changed from librqbit: addresses on our own network (private, loopback, link-local) are
//! only sent to peers on our network too (librqbit meant to, but sent them anyway); a
//! peer's dropped list is no longer taken as peers to try; and from a peer on the internet,
//! addresses on its own network (which we can't reach) and unusable ones (port 0, multicast)
//! are skipped.

use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use crate::bt::exchange::{LivePeers, PeerExchange};
use crate::bt::peer_wire::{BoxFuture, WriterRequest};
use buffers::ByteBuf;
use peer_binary_protocol::extended::ut_pex::UtPex;
use tokio::sync::mpsc::UnboundedSender;
use tracing::trace;

/// At most this many added and this many dropped peers per message (BEP 11).
pub const MAX_PER_MESSAGE: usize = 50;

/// Between two messages to one peer (BEP 11 asks for at least a minute).
pub const INTERVAL: Duration = Duration::from_secs(60);

/// Before the first message, so a peer that leaves at once isn't sent anything.
pub const FIRST_DELAY: Duration = Duration::from_secs(10);

/// Peer exchange; see the module docs.
#[derive(Debug, Default, Clone, Copy)]
pub struct Pex;

/// On our side of a router: private, loopback, link-local or unique local.
pub(crate) fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_private() || a.is_loopback() || a.is_link_local(),
        IpAddr::V6(a) => {
            if let Some(v4) = a.to_ipv4_mapped() {
                return is_local(IpAddr::V4(v4));
            }
            a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local()
        }
    }
}

fn usable(addr: SocketAddr) -> bool {
    let ip = addr.ip();
    addr.port() != 0
        && !ip.is_unspecified()
        && !ip.is_multicast()
        && !matches!(ip, IpAddr::V4(a) if a.is_broadcast())
}

/// The added peers of a message worth trying.
pub(crate) fn peers_to_try(from: SocketAddr, msg: &UtPex<ByteBuf<'_>>) -> Vec<SocketAddr> {
    let from_local = is_local(from.ip());
    msg.added_peers()
        .map(|p| p.addr)
        .filter(|a| *a != from && usable(*a) && (from_local || !is_local(a.ip())))
        // A message may say more than BEP 11 allows; take no more than twice that.
        .take(2 * MAX_PER_MESSAGE)
        .collect()
}

/// What one peer was told, and what to tell it next.
#[derive(Debug, Default)]
pub(crate) struct Told {
    peers: HashSet<SocketAddr>,
}

impl Told {
    /// The next message, from our live peers now, or None if nothing changed. `to` is the
    /// peer it goes to.
    pub(crate) fn next(
        &mut self,
        to: SocketAddr,
        live: &HashSet<SocketAddr>,
    ) -> Option<UtPex<buffers::ByteBufOwned>> {
        let to_local = is_local(to.ip());
        let shown = |a: &&SocketAddr| **a != to && (to_local || !is_local(a.ip()));
        let added: Vec<SocketAddr> = live
            .iter()
            .filter(shown)
            .filter(|a| !self.peers.contains(a))
            .take(MAX_PER_MESSAGE)
            .copied()
            .collect();
        let dropped: Vec<SocketAddr> = self
            .peers
            .iter()
            .filter(|a| !live.contains(a))
            .take(MAX_PER_MESSAGE)
            .copied()
            .collect();
        if added.is_empty() && dropped.is_empty() {
            return None;
        }
        for a in &dropped {
            self.peers.remove(a);
        }
        self.peers.extend(added.iter().copied());
        trace!(%to, added = added.len(), dropped = dropped.len(), "peer exchange");
        Some(UtPex::from_addrs(
            added.iter().copied(),
            dropped.iter().copied(),
        ))
    }
}

impl PeerExchange for Pex {
    fn received(&self, from: SocketAddr, msg: &UtPex<ByteBuf<'_>>) -> Vec<SocketAddr> {
        peers_to_try(from, msg)
    }

    fn send_to(
        &self,
        to: SocketAddr,
        live: Arc<dyn LivePeers>,
        tx: UnboundedSender<WriterRequest>,
    ) -> BoxFuture<'static, anyhow::Result<()>> {
        Box::pin(async move {
            tokio::time::sleep(FIRST_DELAY).await;
            let mut told = Told::default();
            let mut now = HashSet::new();
            let mut interval = tokio::time::interval(INTERVAL);
            loop {
                interval.tick().await;
                if tx.is_closed() {
                    return Ok(());
                }
                live.live_peers(&mut now);
                if let Some(msg) = told.next(to, &now)
                    && tx.send(WriterRequest::UtPex(msg)).is_err()
                {
                    // The peer is gone.
                    return Ok(());
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    fn roundtrip(msg: &UtPex<buffers::ByteBufOwned>) -> (Vec<SocketAddr>, Vec<SocketAddr>) {
        let b = msg.as_borrowed();
        let mut added: Vec<_> = b.added_peers().map(|p| p.addr).collect();
        let mut dropped: Vec<_> = b.dropped_peers().map(|p| p.addr).collect();
        added.sort();
        dropped.sort();
        (added, dropped)
    }

    #[test]
    fn added_then_dropped_then_nothing() {
        let to = a("203.0.113.9:6881");
        let mut told = Told::default();
        let live: HashSet<_> = [a("198.51.100.1:1000"), a("198.51.100.2:2000"), to].into();
        let (added, dropped) = roundtrip(&told.next(to, &live).unwrap());
        // Not the peer itself.
        assert_eq!(added, vec![a("198.51.100.1:1000"), a("198.51.100.2:2000")]);
        assert!(dropped.is_empty());
        assert!(told.next(to, &live).is_none());

        let live: HashSet<_> = [a("198.51.100.2:2000"), a("198.51.100.3:3000")].into();
        let (added, dropped) = roundtrip(&told.next(to, &live).unwrap());
        assert_eq!(added, vec![a("198.51.100.3:3000")]);
        assert_eq!(dropped, vec![a("198.51.100.1:1000")]);
    }

    #[test]
    fn local_addresses_stay_local() {
        let live: HashSet<_> = [a("192.168.1.20:5000"), a("198.51.100.1:1000")].into();
        let mut to_internet = Told::default();
        let (added, _) = roundtrip(&to_internet.next(a("203.0.113.9:6881"), &live).unwrap());
        assert_eq!(added, vec![a("198.51.100.1:1000")]);
        // And it isn't sent later either.
        assert!(to_internet.next(a("203.0.113.9:6881"), &live).is_none());

        let mut to_lan = Told::default();
        let (added, _) = roundtrip(&to_lan.next(a("192.168.1.30:6881"), &live).unwrap());
        assert_eq!(added.len(), 2);
    }

    #[test]
    fn at_most_fifty_at_a_time() {
        let to = a("203.0.113.9:6881");
        let live: HashSet<_> = (1..=120u16)
            .map(|i| SocketAddr::from(([198, 51, 100, (i % 250) as u8], 1000 + i)))
            .collect();
        let mut told = Told::default();
        let mut total = 0;
        while let Some(m) = told.next(to, &live) {
            let (added, _) = roundtrip(&m);
            assert!(added.len() <= MAX_PER_MESSAGE);
            total += added.len();
        }
        assert_eq!(total, 120);
    }

    #[test]
    fn what_a_message_gives() {
        let from = a("203.0.113.9:6881");
        let msg = UtPex::from_addrs(
            [
                a("198.51.100.1:1000"),
                a("10.0.0.5:2000"),
                a("198.51.100.2:0"),
                a("224.0.0.1:3000"),
                from,
            ]
            .into_iter(),
            [a("198.51.100.7:7000")].into_iter(),
        );
        // Only the usable added peer; never the dropped one.
        assert_eq!(
            peers_to_try(from, &msg.as_borrowed()),
            vec![a("198.51.100.1:1000")]
        );
        // From a peer on our network, its network's addresses are fine.
        let lan = a("10.0.0.9:6881");
        assert_eq!(
            peers_to_try(lan, &msg.as_borrowed()),
            vec![a("198.51.100.1:1000"), a("10.0.0.5:2000"), from]
        );
    }
}
