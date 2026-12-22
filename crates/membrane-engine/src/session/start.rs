//! Starting a session: listeners, DHT, local discovery, UPnP, and the saved torrents.

use std::sync::Arc;
use std::time::Instant;

use anyhow::Context;
use futures::StreamExt;
use tokio::sync::Semaphore;
use tracing::{debug_span, info, warn};

use crate::dht::{Dht, DhtConfig};
use crate::meta::Id20;
use crate::net::connect::Dialer;
use crate::net::lsd::{LocalServiceDiscovery, LsdConfig};
use crate::net::upnp::Proto;
use crate::store::SessionStore;
use crate::store::have::{HaveFolder, HaveStore, NoHaveStore};
use crate::tasks::Blocking;
use crate::tracker::{PublicIps, TrackerContext};

use super::{AddFrom, Session, SessionOptions};

/// Torrents that check their files at once.
const CHECKS_AT_ONCE: usize = 3;

/// Saved torrents read and added at once as the session starts.
const RESTORES_AT_ONCE: usize = 8;

impl Session {
    /// Starts a session: binds the listeners, joins the DHT, and brings back the saved
    /// torrents in the background ([`Session::restoring`] says when they are all back).
    pub async fn start(opts: SessionOptions) -> anyhow::Result<Arc<Self>> {
        let SessionOptions {
            parts,
            download_folder,
            store,
            have_folder,
            dht,
            listen,
            dial_tcp,
            ipv4_only,
            lsd,
            pex,
            trackers,
            peer_id,
            client_name,
            peer_limit,
            peer_limit_total,
            limits,
            blocking_at_once,
            record_swarm,
            no_super_seed,
            check_both_hashes,
            slow_writes,
        } = opts;
        let cancel = tokio_util::sync::CancellationToken::new();

        let mut listening = match listen {
            Some(l) => Some(
                l.start(None, cancel.child_token())
                    .await
                    .context("error starting listeners")?,
            ),
            None => None,
        };
        let utp = listening.as_ref().and_then(|l| l.utp_socket.clone());

        let dht = match dht {
            Some(d) => Some(
                Dht::start(DhtConfig {
                    bootstrap: d.bootstrap,
                    port: d.port,
                    ipv4_only,
                    persistence: d.persistence,
                    cancel: cancel.child_token(),
                    // One port for uTP and the DHT (see `net::utp`).
                    shared: utp.as_ref().map(|u| u.dht()),
                })
                .await
                .context("error starting the DHT")?,
            ),
            None => None,
        };

        let lsd = if lsd {
            LocalServiceDiscovery::new(LsdConfig::default(), cancel.clone())
                .inspect_err(|e| warn!("error starting local service discovery: {e:#}"))
                .ok()
        } else {
            None
        };

        let blocking = Blocking::new(blocking_at_once);
        let have_store: Arc<dyn HaveStore> = match have_folder {
            Some(folder) => Arc::new(HaveFolder::new(folder, blocking.clone())),
            None => Arc::new(NoHaveStore),
        };

        let client_name =
            client_name.unwrap_or_else(|| crate::identity::client_name_and_version().to_owned());
        let http = crate::net::fetch::client()
            .user_agent(&client_name)
            .build()
            .context("error building the HTTP client")?;
        let dialer = Arc::new(Dialer::new(dial_tcp, utp, ipv4_only)?);
        let public_ips = Arc::new(PublicIps::default());
        let tracker_runner = parts
            .trackers
            .create(TrackerContext {
                http: http.clone(),
                cancel: cancel.clone(),
                public_ips: public_ips.clone(),
            })
            .await
            .context("error starting trackers")?;

        let session = Arc::new(Self {
            torrents: Default::default(),
            next_id: Default::default(),
            restoring: Default::default(),
            store,
            have_store,
            download_folder,
            storage: parts.storage,
            checker: parts.checker,
            traffic: parts.traffic.create(limits),
            traffic_factory: parts.traffic,
            picker: parts.picker,
            choker: parts.choker,
            wire: parts.wire,
            trackers: tracker_runner,
            metadata: parts.metadata,
            pex: parts.pex,
            blocking,
            check_slots: Arc::new(Semaphore::new(CHECKS_AT_ONCE)),
            global_peer_semaphore: peer_limit_total.map(|n| Arc::new(Semaphore::new(n.max(1)))),
            peer_id: peer_id
                .unwrap_or_else(|| crate::identity::peer_id_for(env!("CARGO_PKG_VERSION"))),
            client_name,
            http,
            dialer,
            listen_addr: listening.as_ref().map(|l| l.addr),
            announce_port: listening.as_ref().and_then(|l| l.announce_port),
            dht,
            lsd,
            public_ips,
            incoming_public: Default::default(),
            fetching: Default::default(),
            ipv4_only,
            pex_enabled: pex,
            announce_to_trackers: trackers,
            peer_limit,
            peer_limit_total,
            record_swarm,
            no_super_seed,
            check_both_hashes,
            slow_writes,
            _cancel_on_drop: cancel.clone().drop_guard(),
            cancel,
        });

        session.spawn(debug_span!(parent: None, "scrape"), "scrape", {
            let s = session.clone();
            async move { s.scrape_loop().await }
        });

        if let Some(l) = listening.as_mut() {
            let at_once = l.max_pending_incoming_handshake_checks;
            let mut mapped = Vec::new();
            if let Some(tcp) = l.tcp_socket.take() {
                mapped.push(Proto::Tcp);
                let s = session.clone();
                session.spawn(
                    debug_span!(parent: None, "tcp_listen", addr = ?l.addr),
                    "tcp_listen",
                    async move { s.accept_loop(tcp, at_once).await },
                );
            }
            if let Some(utp) = l.utp_socket.take() {
                mapped.push(Proto::Udp);
                let s = session.clone();
                session.spawn(
                    debug_span!(parent: None, "utp_listen", addr = ?l.addr),
                    "utp_listen",
                    async move { s.accept_loop(utp, at_once).await },
                );
            }
            if l.enable_upnp_port_forwarding
                && let Some(port) = l.announce_port
            {
                info!(port, "starting UPnP port forwarding");
                session.spawn(
                    debug_span!(parent: None, "upnp_forward", port),
                    "upnp_forward",
                    crate::net::upnp::keep_mapped(port, mapped),
                );
            }
        }

        if let Some(store) = session.store.clone() {
            // Torrents come back in the background: reading a few hundred .torrent files, or
            // making the files of a torrent with tens of thousands of them, takes seconds,
            // and the window shouldn't wait for that. They show up as they are added.
            session
                .restoring
                .store(true, std::sync::atomic::Ordering::Release);
            let s = session.clone();
            session.spawn(
                debug_span!(parent: None, "restore"),
                "restore",
                async move {
                    let started = Instant::now();
                    let count = s.restore(store).await;
                    s.restoring
                        .store(false, std::sync::atomic::Ordering::Release);
                    info!(
                        "restored {count} saved torrents in {} ms",
                        started.elapsed().as_millis()
                    );
                    Ok(())
                },
            );
        }

        Ok(session)
    }

    /// Adds the saved torrents back, a few at a time, and returns how many were saved. One
    /// that fails is skipped; the rest still come back.
    async fn restore(self: &Arc<Self>, store: Arc<dyn SessionStore>) -> usize {
        let saved = store.saved().await;
        let count = saved.len();
        futures::stream::iter(saved)
            .for_each_concurrent(RESTORES_AT_ONCE, |info_hash| {
                // A task each: adding blocks the task it runs in, and the others in it would
                // sit on the session's blocking slots meanwhile, which every check needs.
                let (s, store) = (self.clone(), store.clone());
                let span = debug_span!(parent: None, "restore_torrent", ?info_hash);
                let task = crate::tasks::spawn_until(
                    span,
                    "restore_torrent",
                    self.cancel.child_token(),
                    async move { s.restore_one(&*store, info_hash).await },
                );
                async move {
                    let _ = task.await;
                }
            })
            .await;
        count
    }

    async fn restore_one(
        self: &Arc<Self>,
        store: &dyn SessionStore,
        info_hash: Id20,
    ) -> anyhow::Result<()> {
        let Some(torrent) = store.load(info_hash).await else {
            return Ok(());
        };
        let (from, opts) = torrent.into_add();
        // One saved without its .torrent file (it was missing or damaged) waits for its
        // metadata from peers, which may never come: the restore doesn't wait for it.
        if matches!(from, AddFrom::Link(_)) {
            let s = self.clone();
            self.spawn(
                tracing::Span::current(),
                "restore_from_info_hash",
                async move { s.add(from, opts).await.map(|_| ()) },
            );
            return Ok(());
        }
        self.add(from, opts).await?;
        Ok(())
    }
}
