//! Peer connections of a running torrent: dialing out, taking peers that connected to us,
//! and taking over connections held while a magnet link's metadata was fetched. Each
//! connection runs as one task, holding a slot under the torrent's and the session's peer
//! limits for as long as it lives.

use std::{
    net::SocketAddr,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use anyhow::Context;
use tokio::sync::{OwnedSemaphorePermit, mpsc::unbounded_channel};
use tracing::{Instrument, debug, debug_span};

use crate::exchange::HeldPeer;
use crate::exchange::IncomingPeer;
use crate::net::connect::Punch;
use crate::wire::Error;
use crate::wire::PeerConnectionOptions;
use crate::wire::{WireConnect, WirePeer};

use super::{
    LiveTorrent,
    handler::{PeerHandler, dial_failure},
    peers::PeerState,
};

/// The wire's connect timeout when the session sets none.
const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Dialing a peer that can be hole punched gives up this soon (see `dial_peer`).
const PUNCHABLE_CONNECT_TIMEOUT: Duration = Duration::from_secs(4);

/// Peers that connect to us from one address at most (a provider may put many homes behind
/// one), so that one stranger can't take every slot. Not on our own network.
const MAX_PER_HOUSEHOLD: usize = 8;

/// The dial didn't reach the peer at all (as opposed to a failed handshake).
fn couldnt_reach(e: &Error) -> bool {
    use crate::record::{DIAL_REFUSED, DIAL_TIMEOUT};
    matches!(dial_failure(e), DIAL_REFUSED | DIAL_TIMEOUT)
}

/// Held for as long as a peer connection lives.
pub(crate) struct PeerPermit {
    _torrent: OwnedSemaphorePermit,
    _global: Option<OwnedSemaphorePermit>,
}

/// Slots out of a peer limit that our own dials leave free, so that peers that reach us
/// (and peers we punch a hole to) still find room: a dial in progress takes a slot too,
/// and behind a carrier-grade NAT an incoming peer is a rare chance.
pub(crate) fn incoming_reserve(limit: usize) -> usize {
    limit / 8
}

impl LiveTorrent {
    /// A slot for one more peer we dial ourselves, leaving the incoming reserve free.
    pub(crate) fn try_acquire_dial_permit(&self) -> Option<PeerPermit> {
        let room = |s: &tokio::sync::Semaphore, reserve: usize| s.available_permits() > reserve;
        if !room(&self.peer_semaphore, self.dial_reserve)
            || self
                .global_peer_semaphore
                .as_ref()
                .is_some_and(|g| !room(g, self.global_dial_reserve))
        {
            return None;
        }
        self.try_acquire_peer_permit()
    }

    /// A slot for one more live peer, within both the torrent's and the session's limit.
    pub(crate) fn try_acquire_peer_permit(&self) -> Option<PeerPermit> {
        let torrent = self.peer_semaphore.clone().try_acquire_owned().ok()?;
        let global = match &self.global_peer_semaphore {
            Some(g) => Some(g.clone().try_acquire_owned().ok()?),
            None => None,
        };
        Some(PeerPermit {
            _torrent: torrent,
            _global: global,
        })
    }

    /// At the peer limit (no slot left to dial), with known peers waiting for a connection.
    pub(crate) fn is_crowded(&self) -> bool {
        let full = self.peer_semaphore.available_permits() <= self.dial_reserve
            || self
                .global_peer_semaphore
                .as_ref()
                .is_some_and(|s| s.available_permits() <= self.global_dial_reserve);
        full && self.peers.stats().queued > 0
    }

    fn wire_peer(&self, addr: SocketAddr) -> WirePeer {
        self.wire_peer_with(addr, None)
    }

    fn wire_peer_with(&self, addr: SocketAddr, connect_timeout: Option<Duration>) -> WirePeer {
        WirePeer {
            addr,
            info_hash: self.shared.info_hash,
            peer_id: self.shared.peer_id,
            options: PeerConnectionOptions {
                connect_timeout,
                v2: self.metadata.info.is_v2(),
                ..Default::default()
            },
        }
    }

    /// A connection ended (`error` if it failed): what becomes of the peer is
    /// `on_peer_died`'s, and its slot frees up. Its tasks (peer exchange) stop.
    fn peer_ended(
        handler: &PeerHandler,
        error: Option<crate::wire::Error>,
        permit: PeerPermit,
    ) -> crate::wire::Result<()> {
        handler.cancel.cancel();
        if let Some(e) = &error {
            debug!("peer connection ended: {e:#}");
        }
        let relay = match &error {
            Some(e) if !handler.punch && couldnt_reach(e) => handler
                .state
                .peers
                .with_peer(handler.addr, |p| {
                    matches!(p.get_state(), PeerState::Connecting(_))
                        .then_some(p.introducer)
                        .flatten()
                })
                .flatten(),
            _ => None,
        };
        handler.on_peer_died(error)?;
        drop(permit);
        // Maybe it is behind a router: ask the peer that named it for a rendezvous.
        if let Some(relay) = relay {
            handler.state.ask_rendezvous(relay, handler.addr);
        }
        Ok(())
    }

    /// A peer connected to us.
    pub(crate) fn add_incoming_peer(self: &Arc<Self>, checked: IncomingPeer) -> anyhow::Result<()> {
        let addr = checked.addr;
        if self.is_banned(addr.ip()) {
            anyhow::bail!("{addr} sent bad data before, not taking it");
        }
        if !crate::exchange::pex::is_local(addr.ip())
            && self.peers.household_size(addr.ip()) >= MAX_PER_HOUSEHOLD
        {
            debug!(%addr, "enough connections from this address, dropping another");
            return Ok(());
        }
        let Some(permit) = self.try_acquire_peer_permit() else {
            debug!(%addr, "at the peer limit, dropping an incoming peer");
            self.peers.with_peer(addr, |p| {
                p.stats
                    .counters
                    .incoming_connections
                    .fetch_add(1, Ordering::Relaxed);
            });
            return Ok(());
        };
        let (tx, rx) = unbounded_channel();
        let Ok(counters) = self.peers.add_incoming(addr, tx.clone(), checked.kind) else {
            debug!(%addr, kind = %checked.kind, "peer already connected, dropping its new connection");
            return Ok(());
        };
        let state = self.clone();
        self.spawn(
            debug_span!(parent: self.shared.span.clone(), "manage_incoming_peer", %addr),
            format!("[{}][addr={addr}]manage_incoming_peer", self.shared.id),
            async move {
                let handler = PeerHandler::new(&state, addr, true, tx, counters);
                let _stop = handler.cancel.clone().drop_guard();
                let error = state
                    .shared
                    .kept
                    .wire
                    .incoming(
                        // The hash it asked for: a hybrid's v1 or v2 one.
                        WirePeer {
                            info_hash: checked.accepted.handshake.info_hash,
                            ..state.wire_peer(addr)
                        },
                        &handler,
                        checked.kind,
                        checked.accepted,
                        rx,
                        state.subscribe_haves(),
                    )
                    .await
                    .err();
                Self::peer_ended(&handler, error, permit)
            },
        );
        Ok(())
    }

    /// Takes over a connection a peer opened while the metadata was fetched.
    pub(crate) fn add_held_peer(self: &Arc<Self>, held: HeldPeer) -> anyhow::Result<()> {
        let addr = held.addr;
        if self.is_banned(addr.ip()) {
            anyhow::bail!("{addr} sent bad data before, not taking it");
        }
        let permit = self
            .try_acquire_peer_permit()
            .context("at the peer limit")?;
        let tx = held.writer.clone();
        let counters = self
            .peers
            .add_incoming(addr, tx.clone(), held.kind)
            .map_err(|_| anyhow::anyhow!("peer already connected"))?;
        let state = self.clone();
        self.spawn(
            debug_span!(parent: self.shared.span.clone(), "manage_held_peer", %addr),
            format!("[{}][addr={addr}]manage_held_peer", self.shared.id),
            async move {
                let handler = Arc::new(PeerHandler::new(&state, addr, true, tx, counters));
                let _stop = handler.cancel.clone().drop_guard();
                let error = held
                    .link
                    .attach(handler.clone(), state.subscribe_haves())
                    .await
                    .err();
                Self::peer_ended(&handler, error, permit)
            },
        );
        Ok(())
    }

    /// Dials a queued peer (the download loop decides when). `punch`: over uTP only, to
    /// punch a hole at a relay's word (BEP 55).
    pub(crate) async fn dial_peer(
        self: Arc<Self>,
        addr: SocketAddr,
        permit: PeerPermit,
        punch: bool,
    ) -> crate::wire::Result<()> {
        let Some((rx, tx)) = self.peers.mark_peer_connecting(addr)? else {
            debug!(
                ?addr,
                "peer connected to us while it waited, not dialing it"
            );
            return Ok(());
        };
        let (counters, punchable) = self
            .peers
            .with_peer(addr, |p| (p.stats.counters.clone(), p.introducer.is_some()))
            .ok_or(Error::BugPeerNotFound)?;
        // A peer that may be behind a router gets less time: if it doesn't answer, a hole
        // punch through the peer that named it comes sooner.
        let mut connect_timeout = None;
        if punchable && !punch {
            let t = connect_timeout.unwrap_or(DEFAULT_CONNECT_TIMEOUT);
            connect_timeout = Some(t.min(PUNCHABLE_CONNECT_TIMEOUT));
        }
        counters
            .outgoing_connection_attempts
            .fetch_add(1, Ordering::Relaxed);
        let mut handler = PeerHandler::new(&self, addr, false, tx, counters);
        handler.punch = punch;
        let _stop = handler.cancel.clone().drop_guard();
        let punching = Punch(&self.shared.dialer);
        let web_seed = self.web_seed_connect(addr);
        let connector: &dyn WireConnect = if let Some(w) = &web_seed {
            w
        } else if punch {
            &punching
        } else {
            &*self.shared.dialer
        };
        // A web seed's pipe carries the plain protocol: there is nothing to hide it from.
        let plain = crate::wire::Wire(crate::wire::Encryption::Off);
        let wire: &dyn crate::wire::PeerWire = if web_seed.is_some() {
            &plain
        } else {
            &*self.shared.kept.wire
        };
        let error = wire
            .outgoing(
                self.wire_peer_with(addr, connect_timeout),
                &handler,
                connector,
                rx,
                self.subscribe_haves(),
            )
            .instrument(debug_span!("peer_connection"))
            .await
            .err();
        Self::peer_ended(&handler, error, permit)
    }
}

impl LiveTorrent {
    /// How to reach the web seed at a made-up address, if it is one.
    fn web_seed_connect(&self, addr: SocketAddr) -> Option<crate::webseed::WebSeedConnect> {
        let seed = self
            .shared
            .web_seeds
            .read()
            .get(crate::webseed::index(addr)?)?
            .clone();
        let client = self.shared.session.upgrade()?.http.clone();
        Some(crate::webseed::WebSeedConnect::new(
            seed,
            &self.metadata.info,
            self.shared.info_hash,
            client,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::incoming_reserve;

    #[test]
    fn dials_leave_room_for_incoming_peers() {
        assert_eq!(incoming_reserve(128), 16);
        assert_eq!(incoming_reserve(50), 6);
        // A tiny limit is all for dials.
        assert_eq!(incoming_reserve(4), 0);
    }
}
