//! Peer exchange (BEP 11). Every minute, each peer that speaks it hears which peers we
//! connected to since our last message and which ones left, up to 50 of each, every one
//! with its flags (the hole punching one too, so a peer that can't reach one of ours can
//! ask us for a rendezvous, BEP 55). The peers a peer tells us about are tried.
//!
//! Addresses on our own network (private, loopback, link-local) go only to peers on our
//! network. From a peer on the internet, addresses on its network (we can't reach them) and
//! unusable ones (port 0, multicast) are skipped. A dropped list is never taken as peers to
//! try.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc::UnboundedSender;
use tracing::trace;

use crate::exchange::{LivePeers, PeerExchange};
use crate::wire::msg::ext::PexPeerInfo;
use crate::wire::msg::{PexOut, UtPex};
use crate::wire::{BoxFuture, WriterRequest};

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
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(v4) => is_local(v4.into()),
            None => a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local(),
        },
    }
}

/// Whether `peer` may hear about `addr`, or we may try `addr` that `peer` told us about:
/// a local address only between peers on one network, and never the peer itself.
fn shared_with(peer: SocketAddr, addr: SocketAddr) -> bool {
    addr != peer && (is_local(peer.ip()) || !is_local(addr.ip()))
}

/// An address someone could connect to.
pub(crate) fn connectable(addr: SocketAddr) -> bool {
    let ip = addr.ip();
    let broadcast = matches!(ip, IpAddr::V4(a) if a.is_broadcast());
    addr.port() != 0 && !ip.is_unspecified() && !ip.is_multicast() && !broadcast
}

/// The peers worth trying from a message `from` sent, with their flags.
pub(crate) fn peers_to_try(from: SocketAddr, msg: &UtPex<'_>) -> Vec<PexPeerInfo> {
    msg.added_peers()
        .filter(|p| connectable(p.addr) && shared_with(from, p.addr))
        // A message may hold more than BEP 11 allows; no more than twice that is taken.
        .take(2 * MAX_PER_MESSAGE)
        .collect()
}

/// The peers one peer has heard about from us.
#[derive(Debug, Default)]
pub(crate) struct Told {
    peers: HashSet<SocketAddr>,
}

impl Told {
    /// The next message to `to`, from our live peers and their flags. `None` if nothing
    /// changed since the last one.
    pub(crate) fn next(
        &mut self,
        to: SocketAddr,
        live: &HashMap<SocketAddr, u8>,
    ) -> Option<PexOut> {
        let added: Vec<(SocketAddr, u8)> = live
            .iter()
            .map(|(&a, &flags)| (a, flags))
            .filter(|&(a, _)| shared_with(to, a) && !self.peers.contains(&a))
            .take(MAX_PER_MESSAGE)
            .collect();
        let dropped: Vec<SocketAddr> = self
            .peers
            .iter()
            .copied()
            .filter(|a| !live.contains_key(a))
            .take(MAX_PER_MESSAGE)
            .collect();
        if added.is_empty() && dropped.is_empty() {
            return None;
        }
        for a in &dropped {
            self.peers.remove(a);
        }
        self.peers.extend(added.iter().map(|&(a, _)| a));
        trace!(%to, added = added.len(), dropped = dropped.len(), "peer exchange");
        Some(PexOut::from_addrs(added.into_iter(), dropped.into_iter()))
    }
}

impl PeerExchange for Pex {
    fn received(&self, from: SocketAddr, msg: &UtPex<'_>) -> Vec<PexPeerInfo> {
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
            let mut now = HashMap::new();
            let mut tick = tokio::time::interval(INTERVAL);
            // Ends when the connection does: nobody reads the writer any more.
            while !tx.is_closed() {
                tick.tick().await;
                live.live_peers(&mut now);
                if let Some(msg) = told.next(to, &now)
                    && tx.send(WriterRequest::UtPex(msg)).is_err()
                {
                    break;
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    /// Live peers without flags.
    fn plain<const N: usize>(addrs: [SocketAddr; N]) -> HashMap<SocketAddr, u8> {
        addrs.into_iter().map(|a| (a, 0)).collect()
    }

    fn addrs(peers: Vec<PexPeerInfo>) -> Vec<SocketAddr> {
        peers.into_iter().map(|p| p.addr).collect()
    }

    fn roundtrip(msg: &PexOut) -> (Vec<SocketAddr>, Vec<SocketAddr>) {
        let b = msg.as_received();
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
        let live = plain([a("198.51.100.1:1000"), a("198.51.100.2:2000"), to]);
        let (added, dropped) = roundtrip(&told.next(to, &live).unwrap());
        // Not the peer itself.
        assert_eq!(added, vec![a("198.51.100.1:1000"), a("198.51.100.2:2000")]);
        assert!(dropped.is_empty());
        assert!(told.next(to, &live).is_none());

        let live = plain([a("198.51.100.2:2000"), a("198.51.100.3:3000")]);
        let (added, dropped) = roundtrip(&told.next(to, &live).unwrap());
        assert_eq!(added, vec![a("198.51.100.3:3000")]);
        assert_eq!(dropped, vec![a("198.51.100.1:1000")]);
    }

    #[test]
    fn local_addresses_stay_local() {
        let live = plain([a("192.168.1.20:5000"), a("198.51.100.1:1000")]);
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
        let live: HashMap<_, _> = (1..=120u16)
            .map(|i| {
                (
                    SocketAddr::from(([198, 51, 100, (i % 250) as u8], 1000 + i)),
                    0,
                )
            })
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
    fn flags_go_along() {
        let to = a("203.0.113.9:6881");
        let live = HashMap::from([(a("198.51.100.1:1000"), 0x08u8)]);
        let msg = Told::default().next(to, &live).unwrap();
        let got: Vec<_> = msg.as_received().added_peers().collect();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].flags, 0x08);
    }

    #[test]
    fn what_a_message_gives() {
        let from = a("203.0.113.9:6881");
        let msg = PexOut::from_addrs(
            [
                a("198.51.100.1:1000"),
                a("10.0.0.5:2000"),
                a("198.51.100.2:0"),
                a("224.0.0.1:3000"),
                from,
            ]
            .into_iter()
            .map(|a| (a, 0)),
            [a("198.51.100.7:7000")].into_iter(),
        );
        // Only the usable added peer; never the dropped one.
        assert_eq!(
            addrs(peers_to_try(from, &msg.as_received())),
            vec![a("198.51.100.1:1000")]
        );
        // From a peer on our network, its network's addresses are fine.
        let lan = a("10.0.0.9:6881");
        assert_eq!(
            addrs(peers_to_try(lan, &msg.as_received())),
            vec![a("198.51.100.1:1000"), a("10.0.0.5:2000"), from]
        );
    }
}
