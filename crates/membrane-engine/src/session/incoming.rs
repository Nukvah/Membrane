//! Peers that connect to us: the listeners, and which torrent each peer wants.

use std::{
    collections::{HashMap, hash_map::Entry},
    net::{IpAddr, SocketAddr},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use anyhow::{Context, bail};
use futures::{StreamExt, stream::FuturesUnordered};
use tracing::{Instrument, debug, debug_span, trace, warn};

use crate::exchange::{IncomingPeer, pex::is_local};
use crate::meta::Id20;
use crate::net::{ConnectionKind, household, listen::Accept};
use crate::torrent::LiveTorrent;
use crate::torrent::info::is_public_ip;
use crate::wire::io::{BoxAsyncReadVectored, BoxAsyncWrite};

use super::Session;

/// A peer gets this long to send its handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// A torrent still checking its files gets this long to go live before its peer is let go.
const LIVE_WAIT: Duration = Duration::from_secs(5);
/// Handshakes read at a time from one address, so that a stranger who connects and says
/// nothing can't keep others out. Not on our own network.
const MAX_PER_HOUSEHOLD: usize = 16;

/// The peer hung up before its connection was taken: nothing is wrong with the listener.
fn hung_up(e: &anyhow::Error) -> bool {
    use std::io::ErrorKind::{ConnectionAborted, ConnectionReset};
    e.chain()
        .filter_map(|e| e.downcast_ref::<std::io::Error>())
        .any(|e| matches!(e.kind(), ConnectionAborted | ConnectionReset))
}

impl Session {
    /// Takes connections from one listener until the session stops, reading up to
    /// `at_once` handshakes at a time, and hands each peer to its torrent.
    pub(super) async fn accept_loop<A: Accept>(
        self: Arc<Self>,
        listener: A,
        at_once: usize,
    ) -> anyhow::Result<()> {
        let session = Arc::downgrade(&self);
        drop(self);
        let mut reading = FuturesUnordered::new();
        // How many of those are from each address.
        let mut from: HashMap<IpAddr, usize> = HashMap::new();
        loop {
            tokio::select! {
                accepted = listener.accept(), if reading.len() < at_once => {
                    let (addr, (read, write)) = match accepted {
                        Ok(a) => a,
                        Err(e) if hung_up(&e) => {
                            debug!("error accepting: {e:#}");
                            continue;
                        }
                        Err(e) => {
                            warn!("error accepting: {e:#}");
                            // Whatever went wrong, don't spin on a failing accept.
                            tokio::time::sleep(Duration::from_secs(10)).await;
                            continue;
                        }
                    };
                    trace!(%addr, "accepted a connection");
                    let home = (!is_local(addr.ip())).then(|| household(addr.ip()));
                    if let Some(home) = home {
                        let n = from.entry(home).or_default();
                        if *n >= MAX_PER_HOUSEHOLD {
                            debug!(%addr, "too many connections at once from this address");
                            continue;
                        }
                        *n += 1;
                    }
                    let session = session.upgrade().context("session is gone")?;
                    let span = debug_span!(parent: None, "incoming", %addr);
                    reading.push(
                        async move {
                            let found = session
                                .identify(addr, A::KIND, Box::new(read), Box::new(write))
                                .await;
                            if let Err(e) = &found {
                                debug!("incoming connection turned away: {e:#}");
                            }
                            (home, found)
                        }
                        .instrument(span),
                    );
                },
                // Every result is taken here: a pattern that didn't match would switch this
                // branch off until the next connection came in, and the peers behind it
                // would wait unanswered.
                Some((home, found)) = reading.next(), if !reading.is_empty() => {
                    if let Some(home) = home
                        && let Entry::Occupied(mut n) = from.entry(home)
                    {
                        *n.get_mut() -= 1;
                        if *n.get() == 0 {
                            n.remove();
                        }
                    }
                    // `None`: it went to a metadata fetch.
                    if let Ok(Some((live, peer))) = found {
                        let (addr, kind) = (peer.addr, peer.kind);
                        if let Err(e) = live.add_incoming_peer(peer) {
                            warn!(%addr, %kind, "error handing over an incoming peer: {e:#}");
                        }
                    }
                },
                else => continue,
            }
        }
    }

    /// Reads a peer's handshake (the wire decrypts it if need be) and finds the torrent it
    /// wants: a live one, or a magnet link still fetching its metadata (`None`: the peer
    /// went to that fetch).
    async fn identify(
        self: Arc<Self>,
        addr: SocketAddr,
        kind: ConnectionKind,
        read: BoxAsyncReadVectored,
        write: BoxAsyncWrite,
    ) -> anyhow::Result<Option<(Arc<LiveTorrent>, IncomingPeer)>> {
        let mut ours: Vec<Id20> = self
            .torrents
            .read()
            .values()
            .flat_map(|t| std::iter::once(t.info_hash()).chain(t.shared().info_hash_v2))
            .collect();
        ours.extend(self.fetching.lock().keys().copied());
        let accepted = self
            .wire
            .accept(read, write, ours, HANDSHAKE_TIMEOUT)
            .await?;
        let handshake = &accepted.handshake;
        trace!(%addr, ?handshake, "handshake");
        // A peer on the internet reached our port. Over uTP that proves nothing: a hole
        // punched connection (BEP 55) comes in over uTP from a peer that couldn't reach us
        // otherwise. So uTP counts only where TCP is off.
        if is_public_ip(addr.ip()) && (kind == ConnectionKind::Tcp || !self.dialer.tcp_enabled()) {
            self.incoming_public.fetch_add(1, Ordering::Relaxed);
            self.dialer.mark_reached();
        }
        if handshake.peer_id == self.peer_id {
            bail!("that was us");
        }

        let info_hash = handshake.info_hash;
        let peer = IncomingPeer {
            addr,
            kind,
            accepted,
        };
        let Some(torrent) = self.find(info_hash) else {
            let fetch = self.fetching.lock().get(&info_hash).cloned();
            let fetch = fetch.with_context(|| format!("no torrent {info_hash:?} here"))?;
            fetch
                .send(peer)
                .ok()
                .context("the metadata fetch just ended")?;
            return Ok(None);
        };
        let live = torrent
            .live_wait_initializing(LIVE_WAIT)
            .await
            .with_context(|| format!("torrent {} is not running", torrent.id()))?;
        Ok(Some((live, peer)))
    }
}
