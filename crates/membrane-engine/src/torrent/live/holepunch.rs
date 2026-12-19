//! Hole punching (BEP 55): reaching peers that, like us, sit behind a router or a provider's
//! shared address, so that neither can connect to the other directly.
//!
//! Three roles, all over connections we already have:
//!
//! - **Relay**: a peer asks us for a rendezvous with another of our peers. We tell each of
//!   them to connect to the other ([`LiveTorrent::on_rendezvous`]).
//! - **Initiator**: dialing a peer failed, and a peer's exchange (BEP 11) named it as
//!   speaking hole punching. We ask that peer for a rendezvous ([`LiveTorrent::ask_rendezvous`]).
//! - **Target**: a relay tells us to connect to a peer. We dial it over uTP at once while it
//!   dials us, so that each router has seen a packet go out to the other and lets its
//!   packets in ([`LiveTorrent::on_punch_connect`], `crate::net::connect::Connector::punch`).
//!
//! Hole punching goes with peer exchange: it is off for private torrents and when the user
//! turned peer exchange off.

use std::net::{IpAddr, SocketAddr};

use tracing::debug;

use crate::exchange::pex::is_local;
use crate::wire::WriterRequest;
use crate::wire::msg::{ExtendedMessage, Holepunch, HolepunchError, Message};

use super::{LiveTorrent, download::DlEvent};

/// An address a relay may tell us to dial.
fn dialable(addr: SocketAddr) -> bool {
    let ip = addr.ip();
    addr.port() != 0
        && !ip.is_unspecified()
        && !ip.is_multicast()
        && !matches!(ip, IpAddr::V4(a) if a.is_broadcast())
}

impl LiveTorrent {
    /// We speak hole punching with this torrent's peers.
    pub(super) fn holepunch_allowed(&self) -> bool {
        !self.metadata.info.private()
            && !self
                .shared
                .session
                .upgrade()
                .is_some_and(|s| s.membrane_disable_pex)
    }

    /// Sends a hole punching message to a live peer that speaks it. Whether it went.
    fn send_holepunch(&self, to: SocketAddr, msg: Holepunch) -> bool {
        let tx = self
            .peers
            .with_live(to, |l| l.holepunch.then(|| l.tx.clone()))
            .flatten();
        tx.is_some_and(|tx| {
            tx.send(WriterRequest::Message(Message::Extended(
                ExtendedMessage::UtHolepunch(msg),
            )))
            .is_ok()
        })
    }

    /// A hole punching message from live peer `from`, which speaks it.
    pub(super) fn on_holepunch(&self, from: SocketAddr, msg: Holepunch) {
        match msg {
            Holepunch::Rendezvous(target) => self.on_rendezvous(from, target),
            Holepunch::Connect(addr) => self.on_punch_connect(from, addr),
            Holepunch::Error(addr, why) => {
                debug!(relay = %from, peer = %addr, ?why, "no rendezvous");
            }
        }
    }

    /// Relay: `from` wants to reach `target`, one of our live peers. Each is told to connect
    /// to the other, at the address its uTP comes from.
    pub(super) fn on_rendezvous(&self, from: SocketAddr, target: SocketAddr) {
        let from_punch = self
            .peers
            .with_peer(from, |p| p.punch_address())
            .flatten()
            .unwrap_or(from);
        let found = self.peers.find_for_rendezvous(target);
        let refuse = match found {
            _ if target == from || target == from_punch => Some(HolepunchError::NoSelf),
            Some((key, _)) if key == from => Some(HolepunchError::NoSelf),
            None => Some(HolepunchError::NotConnected),
            Some((_, false)) => Some(HolepunchError::NoSupport),
            Some((_, true)) => None,
        };
        if let Some(why) = refuse {
            debug!(%from, %target, ?why, "can't relay a rendezvous");
            self.send_holepunch(from, Holepunch::Error(target, why));
            return;
        }
        let Some((key, _)) = found else { return };
        let target_punch = self
            .peers
            .with_peer(key, |p| p.punch_address())
            .flatten()
            .unwrap_or(target);
        debug!(%from, target = %target_punch, "relaying a rendezvous");
        if self.send_holepunch(key, Holepunch::Connect(from_punch)) {
            self.send_holepunch(from, Holepunch::Connect(target_punch));
            self.note_punch(crate::record::format::PUNCH_RELAYED);
        }
    }

    /// Initiator: dialing `target` failed; ask `relay`, whose peer exchange named it, for a
    /// rendezvous.
    pub(super) fn ask_rendezvous(&self, relay: SocketAddr, target: SocketAddr) {
        if self.holepunch_allowed() && self.send_holepunch(relay, Holepunch::Rendezvous(target)) {
            debug!(%relay, %target, "asked for a rendezvous");
            self.note_punch(crate::record::format::PUNCH_ASKED);
        }
    }

    /// A hole punching step, for a swarm recording.
    fn note_punch(&self, what: u8) {
        if self.recording.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = self.dl_tx.send(DlEvent::PunchStep { what, ms: 0 });
        }
    }

    /// Target (or initiator, answered): relay `via` tells us to connect to `addr` now.
    pub(super) fn on_punch_connect(&self, via: SocketAddr, addr: SocketAddr) {
        // A relay on the internet doesn't get us to dial into our own network.
        let me = self.shared.session.upgrade().is_some_and(|s| s.is_me(addr));
        let ok = dialable(addr)
            && !me
            && (is_local(via.ip()) || !is_local(addr.ip()))
            && !self.is_banned(addr.ip());
        if !ok {
            debug!(relay = %via, peer = %addr, "not dialing where a relay said");
            return;
        }
        self.peers
            .add_if_not_seen(addr, crate::torrent::info::PeerSource::Pex, false);
        let _ = self.dl_tx.send(DlEvent::Punch { addr });
    }
}
