//! Starting a session: listeners, DHT, local discovery, UPnP, and the saved torrents.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize},
    },
};

use crate::net::connect::Connector;
use crate::net::lsd::{LocalServiceDiscovery, LsdConfig};
use crate::net::upnp::Proto;
use crate::tasks::BlockingSpawner;
use crate::tracker::TrackerContext;
use anyhow::Context;
use dht::{DhtBuilder, DhtConfig, PersistentDht, dht_listen_addr};
use futures::{FutureExt, StreamExt, future::BoxFuture, stream::FuturesUnordered};
use parking_lot::RwLock;
use tracing::{Instrument, debug_span, error, info, warn};

use super::{AddTorrent, Session, SessionOptions};

impl Session {
    /// Create a new session with default options.
    /// The passed in folder will be used as a default unless overridden per torrent.
    /// It will run a DHT server/client, a TCP listener and .
    #[inline(never)]
    pub fn new(default_output_folder: PathBuf) -> BoxFuture<'static, anyhow::Result<Arc<Self>>> {
        Self::new_with_opts(default_output_folder, SessionOptions::default())
    }

    /// Create a new session with options.
    #[inline(never)]
    pub fn new_with_opts(
        default_output_folder: PathBuf,
        mut opts: SessionOptions,
    ) -> BoxFuture<'static, anyhow::Result<Arc<Self>>> {
        async move {
            let peer_id = opts
                .peer_id
                .unwrap_or_else(|| crate::identity::peer_id_for(env!("CARGO_PKG_VERSION")));
            let token = opts.cancellation_token.take().unwrap_or_default();

            let listen_result = if let Some(listen_opts) = opts.listen.take() {
                Some(
                    listen_opts
                        .start(
                            opts.root_span.as_ref().and_then(|s| s.id()),
                            token.child_token(),
                        )
                        .await
                        .context("error starting listeners")?,
                )
            } else {
                None
            };

            let dht = if let Some(dht_config) = opts.dht.take() {
                let dht = if let Some(persistence_config) = dht_config.persistence {
                    PersistentDht::create(
                        persistence_config,
                        dht_config.port,
                        opts.ipv4_only,
                        dht_config.bootstrap_addrs,
                        Some(token.clone()),
                        None,
                    )
                    .await
                    .context("error initializing persistent DHT")?
                } else {
                    let listen_addr = dht_listen_addr(dht_config.port, None, opts.ipv4_only);
                    DhtBuilder::with_config(DhtConfig {
                        bootstrap_addrs: dht_config.bootstrap_addrs,
                        cancellation_token: Some(token.child_token()),
                        listen_addr: Some(listen_addr),
                        ..Default::default()
                    })
                    .await
                    .context("error initializing DHT")?
                };

                Some(dht)
            } else {
                None
            };
            let peer_opts = opts
                .connect
                .as_ref()
                .and_then(|p| p.peer_opts)
                .unwrap_or_default();

            const DEFAULT_BLOCKING_THREADS_IF_NOT_SET: usize = 8;
            let spawner = BlockingSpawner::new(
                opts.runtime_worker_threads
                    .unwrap_or(DEFAULT_BLOCKING_THREADS_IF_NOT_SET),
            );

            let persistence = opts.membrane_store.take();
            let have_store: Arc<dyn crate::store::have::HaveStore> =
                match opts.fastresume_folder.take() {
                    Some(folder) => {
                        Arc::new(crate::store::have::HaveFolder::new(folder, spawner.clone()))
                    }
                    None => Arc::new(crate::store::have::NoHaveStore),
                };

            let client_name_and_version = opts
                .client_name_and_version
                .unwrap_or_else(|| crate::identity::client_name_and_version().to_owned());

            let reqwest_client = reqwest::Client::builder()
                .user_agent(&client_name_and_version)
                .build()
                .context("error building HTTP(S) client")?;

            let stream_connector = Arc::new(
                Connector::new(
                    opts.connect.as_ref().map(|c| c.enable_tcp).unwrap_or(true),
                    listen_result.as_ref().and_then(|l| l.utp_socket.clone()),
                    opts.ipv4_only,
                )
                .context("error creating peer connector")?,
            );

            let membrane_trackers = opts
                .membrane_trackers
                .context("no trackers: set SessionOptions::membrane_trackers")?
                .create(TrackerContext {
                    http: reqwest_client.clone(),
                    cancel: token.clone(),
                })
                .await
                .context("error starting trackers")?;

            let lsd = {
                if opts.disable_local_service_discovery {
                    None
                } else {
                    LocalServiceDiscovery::new(LsdConfig::default(), token.clone())
                        .inspect_err(|e| warn!("error starting local service discovery: {e:#}"))
                        .ok()
                }
            };

            let traffic_factory = opts
                .membrane_traffic
                .context("no traffic: set SessionOptions::membrane_traffic")?;
            let picker_factory = opts
                .membrane_picker
                .context("no piece picker: set SessionOptions::membrane_picker")?;
            let choker_factory = opts
                .membrane_choker
                .context("no choker: set SessionOptions::membrane_choker")?;
            let wire = opts
                .membrane_wire
                .context("no peer connections: set SessionOptions::membrane_wire")?;
            let membrane_metadata = opts
                .membrane_metadata
                .context("no magnet links: set SessionOptions::membrane_metadata")?;
            let membrane_pex = opts
                .membrane_pex
                .context("no peer exchange: set SessionOptions::membrane_pex")?;
            let session = Arc::new(Self {
                persistence,
                have_store,
                peer_id,
                dht,
                peer_opts,
                spawner: spawner.clone(),
                output_folder: default_output_folder,
                next_id: AtomicUsize::new(0),
                db: RwLock::new(Default::default()),
                _cancellation_token_drop_guard: token.clone().drop_guard(),
                cancellation_token: token,
                announce_port: listen_result.as_ref().and_then(|l| l.announce_port),
                listen_addr: listen_result.as_ref().map(|l| l.addr),
                default_storage_factory: opts.default_storage_factory,
                reqwest_client,
                connector: stream_connector,
                root_span: opts.root_span,
                concurrent_initialize_semaphore: Arc::new(tokio::sync::Semaphore::new(
                    opts.concurrent_init_limit.unwrap_or(3),
                )),
                membrane_trackers,
                traffic: traffic_factory.create(opts.ratelimits),
                membrane_traffic: traffic_factory,
                membrane_picker: picker_factory,
                membrane_choker: choker_factory,
                membrane_wire: wire,
                membrane_metadata,
                membrane_pex,
                ipv4_only: opts.ipv4_only,
                trackers: opts.trackers,
                disable_trackers: opts.disable_trackers,
                peer_limit: opts.peer_limit,
                global_peer_semaphore: opts
                    .peer_limit_total
                    .map(|n| Arc::new(tokio::sync::Semaphore::new(n.max(1)))),
                membrane_peer_limit_total: opts.peer_limit_total,
                membrane_record_swarm: opts.record_swarm,
                membrane_no_super_seed: opts.no_super_seed,
                membrane_slow_writes: opts.slow_writes,
                client_name_and_version,
                membrane_disable_pex: opts.disable_pex,
                membrane_incoming_public: AtomicU64::new(0),
                membrane_fetching: Default::default(),
                membrane_restoring: Default::default(),
                membrane_my_public_ips: Default::default(),
                membrane_checker: opts
                    .membrane_checker
                    .context("no checker: set SessionOptions::membrane_checker")?,

                lsd,
            });

            if let Some(mut listen) = listen_result {
                let upnp_protos: Vec<_> = [
                    listen.tcp_socket.as_ref().map(|_| Proto::Tcp),
                    listen.utp_socket.as_ref().map(|_| Proto::Udp),
                ]
                .into_iter()
                .flatten()
                .collect();
                if let Some(tcp) = listen.tcp_socket.take() {
                    let max_pending_incoming_handshake_checks =
                        listen.max_pending_incoming_handshake_checks;
                    session.spawn(
                        debug_span!(parent: session.rs(), "tcp_listen", addr = ?listen.addr),
                        "tcp_listen",
                        {
                            let this = session.clone();
                            async move {
                                this.task_listener(tcp, max_pending_incoming_handshake_checks)
                                    .await
                            }
                        },
                    );
                }
                if let Some(utp) = listen.utp_socket.take() {
                    let max_pending_incoming_handshake_checks =
                        listen.max_pending_incoming_handshake_checks;
                    session.spawn(
                        debug_span!(parent: session.rs(), "utp_listen", addr = ?listen.addr),
                        "utp_listen",
                        {
                            let this = session.clone();
                            async move {
                                this.task_listener(utp, max_pending_incoming_handshake_checks)
                                    .await
                            }
                        },
                    );
                }
                if listen.enable_upnp_port_forwarding
                    && let Some(announce_port) = listen.announce_port
                {
                    info!(port = announce_port, "starting UPnP port forwarder");
                    session.spawn(
                        debug_span!(parent: session.rs(), "upnp_forward", port = announce_port),
                        "upnp_forward",
                        Self::task_upnp_port_forwarder(announce_port, upnp_protos),
                    );
                }
            }

            if let Some(persistence) = session.persistence.clone() {
                info!("will use {persistence:?} for session persistence");
                // Torrents come back in the background: making the files of a torrent with
                // tens of thousands of them, or a few hundred torrents, takes seconds, and
                // the window shouldn't wait for that. They show up as they are added.
                let saved = persistence.load_all().await?;
                session
                    .membrane_restoring
                    .store(true, std::sync::atomic::Ordering::Release);
                let s = session.clone();
                session.spawn(
                    debug_span!(parent: session.rs(), "restore"),
                    "restore",
                    async move {
                        let started = std::time::Instant::now();
                        let count = saved.len();
                        s.restore(saved).await;
                        s.membrane_restoring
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
        .boxed()
    }

    /// Add the saved torrents back. A failed one is skipped, the rest still come back.
    async fn restore(self: &Arc<Self>, saved: Vec<crate::store::SavedTorrent>) {
        let mut futs = FuturesUnordered::new();
        for st in saved {
            let span = debug_span!(parent: self.rs(), "add_torrent", info_hash=?st.info_hash);
            let (add_torrent, opts) = match st.into_add_torrent() {
                Ok(r) => r,
                Err(e) => {
                    // One bad entry is skipped rather than stopping the session.
                    error!(parent: &span, "error restoring a saved torrent: {e:#}");
                    continue;
                }
            };
            // A torrent restored from its info hash (its .torrent file is gone or
            // damaged) waits for its details from peers, which can take forever.
            // The restore doesn't wait for it.
            if matches!(add_torrent, AddTorrent::Url(_)) {
                let s = self.clone();
                self.spawn(
                    span.clone(),
                    "restore_from_info_hash",
                    async move { s.add_torrent(add_torrent, Some(opts)).await.map(|_| ()) }
                        .instrument(span),
                );
                continue;
            }
            futs.push(self.add_torrent(add_torrent, Some(opts)).instrument(span));
        }
        while let Some(res) = futs.next().await {
            if let Err(e) = res {
                error!("error adding torrent to session: {e:#}");
            }
        }
    }
}
