//! Peers that connect to us: which torrent they want, and the listeners.

use crate::wire::io::{BoxAsyncReadVectored, BoxAsyncWrite};
use std::{
    net::SocketAddr,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use crate::exchange::IncomingPeer;
use crate::meta::Id20;
use crate::net::{ConnectionKind, listen::Accept};
use crate::torrent::LiveTorrent;
use anyhow::{Context, bail};
use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use tracing::{Instrument, debug, debug_span, trace, warn};

use super::{CheckedIncomingConnection, Session};

impl Session {
    pub(super) async fn check_incoming_connection(
        self: Arc<Self>,
        addr: SocketAddr,
        kind: ConnectionKind,
        reader: BoxAsyncReadVectored,
        writer: BoxAsyncWrite,
    ) -> anyhow::Result<Option<(Arc<LiveTorrent>, CheckedIncomingConnection)>> {
        let rwtimeout = self
            .peer_opts
            .read_write_timeout
            .unwrap_or_else(|| Duration::from_secs(10));

        // The handshake, encrypted or not, is read by the wire (see `peer_wire`).
        let mut hashes: Vec<Id20> = self
            .db
            .read()
            .torrents
            .values()
            .map(|t| t.info_hash())
            .collect();
        hashes.extend(self.membrane_fetching.lock().keys().copied());
        let accepted = self
            .membrane_wire
            .accept(reader, writer, hashes, rwtimeout)
            .await?;
        let h = &accepted.handshake;
        trace!("received handshake from {addr}: {:?}", h);
        // A peer on the internet reached our port. Over uTP that proves nothing: a hole
        // punched connection (BEP 55) comes in over uTP from a peer that couldn't reach us
        // otherwise. So uTP counts only where TCP is off.
        if crate::torrent::info::is_public_ip(addr.ip())
            && (kind == ConnectionKind::Tcp || !self.connector.tcp_enabled())
        {
            self.membrane_incoming_public
                .fetch_add(1, Ordering::Relaxed);
            self.connector.mark_reached();
        }

        if h.peer_id == self.peer_id {
            bail!("seems like we are connecting to ourselves, ignoring");
        }

        let found = self
            .db
            .read()
            .torrents
            .iter()
            .find(|(_, t)| t.info_hash() == h.info_hash)
            .map(|(id, t)| (*id, t.clone()));
        let Some((id, torrent)) = found else {
            // A magnet link still fetching its metadata.
            let info_hash = h.info_hash;
            let fetch = self.membrane_fetching.lock().get(&info_hash).cloned();
            let fetch =
                fetch.with_context(|| format!("didn't find a matching torrent {info_hash:?}"))?;
            fetch
                .send(IncomingPeer {
                    addr,
                    kind,
                    accepted,
                })
                .ok()
                .context("the metadata fetch just ended")?;
            return Ok(None);
        };

        let live = torrent
            .live_wait_initializing(Duration::from_secs(5))
            .await
            .with_context(|| format!("torrent {id} is not live, ignoring connection"))?;

        Ok(Some((
            live,
            CheckedIncomingConnection {
                addr,
                kind,
                accepted,
            },
        )))
    }

    pub(super) async fn task_listener<A: Accept>(
        self: Arc<Self>,
        l: A,
        max_pending_incoming_handshake_checks: usize,
    ) -> anyhow::Result<()> {
        let mut futs = FuturesUnordered::new();
        let session = Arc::downgrade(&self);
        drop(self);

        loop {
            tokio::select! {
                r = l.accept(), if futs.len() < max_pending_incoming_handshake_checks => {
                    match r {
                        Ok((addr, (read, write))) => {
                            trace!("accepted connection from {addr}");
                            let session = session.upgrade().context("session is dead")?;
                            let span = debug_span!(parent: session.rs(), "incoming", addr=%addr);
                            futs.push(
                                session.check_incoming_connection(addr, A::KIND, Box::new(read), Box::new(write))
                                    .map_err(|e| {
                                        debug!("error checking incoming connection: {e:#}");
                                        e
                                    })
                                    .instrument(span)
                            );
                        }
                        Err(e) => {
                            warn!("error accepting: {e:#}");
                            // Whatever is the reason, ensure we are not stuck trying to
                            // accept indefinitely.
                            tokio::time::sleep(Duration::from_secs(10)).await;
                            continue
                        }
                    }
                },
                // Every result is taken here: a pattern that didn't match would switch this
                // branch off until the next connection came in, and the checked connections
                // behind it would wait unanswered.
                Some(done) = futs.next(), if !futs.is_empty() => {
                    // Errors are logged above; `None` went to a metadata fetch.
                    if let Ok(Some((live, checked))) = done {
                        let (addr, kind) = (checked.addr, checked.kind);
                        if let Err(e) = live.add_incoming_peer(checked) {
                            warn!(?addr, ?kind, "error handing over incoming connection: {e:#}");
                        }
                    }
                },
                else => continue
            }
        }
    }

    pub(super) async fn task_upnp_port_forwarder(
        port: u16,
        protos: Vec<crate::net::upnp::Proto>,
    ) -> anyhow::Result<()> {
        crate::net::upnp::keep_mapped(port, protos).await
    }
}
