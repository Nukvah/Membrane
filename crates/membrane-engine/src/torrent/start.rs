//! Starting a torrent: from an error to a new check, from a check to paused, from paused
//! to live, as far as the user's last ask (`Control::paused`) goes.

use crate::torrent::PeerStream;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, bail};
use parking_lot::RwLockWriteGuard;
use tokio_stream::StreamExt;
use tokio_util::sync::CancellationToken;
use tracing::{debug, debug_span, trace, warn};

use crate::session::Session;
use crate::storage::check::CheckPaused;
use crate::tasks::spawn_until;

use super::{CheckKind, CheckingTorrent, Control, LiveTorrent, Torrent, TorrentState};

type Guard<'a> = RwLockWriteGuard<'a, Control>;

impl Torrent {
    /// Start the torrent, or with `paused` only check it. `peers` are the addresses to try
    /// once it is live; a torrent started without them asks the session when its check ends.
    pub(crate) fn start(
        self: &Arc<Self>,
        peers: Option<PeerStream>,
        paused: bool,
    ) -> anyhow::Result<()> {
        if !paused
            && self
                .shared
                .kept
                .changing_files
                .load(std::sync::atomic::Ordering::Acquire)
        {
            bail!("its files are being moved");
        }
        let session = self
            .shared
            .session
            .upgrade()
            .context("session is dead, cannot start torrent")?;
        let token = session.cancellation_token().child_token();
        let mut g = self.control.write();
        g.paused = paused;
        self.advance(g, peers, &session, token)
    }

    /// Moves the torrent on from its current state until it is live, paused as asked,
    /// or checking in the background.
    fn advance(
        self: &Arc<Self>,
        mut g: Guard<'_>,
        peers: Option<PeerStream>,
        session: &Arc<Session>,
        token: CancellationToken,
    ) -> anyhow::Result<()> {
        loop {
            match &g.state {
                TorrentState::Live(_) => bail!("torrent is already live"),
                TorrentState::Error(_) => {
                    let metadata = self.metadata.load_full().context("no file list yet")?;
                    let files = self
                        .shared
                        .storage_factory
                        .create_and_init(self.shared(), &metadata)?;
                    g.state = TorrentState::Checking(Arc::new(CheckingTorrent::new(
                        self.shared.clone(),
                        metadata,
                        g.only_files.clone(),
                        files,
                        CheckKind::AfterError,
                    )));
                    self.state_changed.notify_waiters();
                }
                TorrentState::Checking(check) => {
                    let check = check.clone();
                    check.clear_pause_request();
                    if !check.try_start_check() {
                        // The running check moves it on when it ends, with these peers.
                        if let Some(peers) = peers {
                            *check.pending_peer_rx.lock() = Some(peers);
                        }
                        return Ok(());
                    }
                    drop(g);
                    self.spawn_check(check, peers, session.clone(), token);
                    return Ok(());
                }
                TorrentState::Paused(_) => {
                    if g.paused {
                        return Ok(());
                    }
                    let TorrentState::Paused(paused) = g.state.take() else {
                        unreachable!()
                    };
                    if paused.unchecked {
                        // It came back paused with its saved pieces: its files are checked now.
                        g.state = TorrentState::Checking(Arc::new(CheckingTorrent::new(
                            paused.shared,
                            paused.metadata,
                            g.only_files.clone(),
                            paused.files,
                            CheckKind::Saved,
                        )));
                        self.state_changed.notify_waiters();
                        continue;
                    }
                    let (errors_tx, errors_rx) = tokio::sync::oneshot::channel();
                    let live = LiveTorrent::new(paused, errors_tx, token.clone())?;
                    g.state = TorrentState::Live(live.clone());
                    self.state_changed.notify_waiters();
                    drop(g);
                    self.spawn_error_watch(errors_rx, token);
                    if let Some(peers) = peers {
                        spawn_peer_adder(&live, peers);
                    }
                    return Ok(());
                }
            }
        }
    }

    /// Runs `check` (a few torrents at a time) and moves the torrent on when it ends. One
    /// that is to stay paused only takes its saved pieces, without waiting for its turn.
    fn spawn_check(
        self: &Arc<Self>,
        check: Arc<CheckingTorrent>,
        peers: Option<PeerStream>,
        session: Arc<Session>,
        token: CancellationToken,
    ) {
        let t = self.clone();
        let span = debug_span!(parent: self.shared.span.clone(), "check");
        spawn_until(span, "check", token.clone(), async move {
            let saved = if t.is_paused() {
                check.take_saved().await
            } else {
                Ok(None)
            };
            let result = match saved {
                Ok(Some(paused)) => Ok(paused),
                Ok(None) => {
                    let _permit = session
                        .check_slots
                        .clone()
                        .acquire_owned()
                        .await
                        .context("check semaphore closed")?;
                    check.check().await
                }
                Err(e) => Err(e),
            };
            check.finish_check();
            // No open files while waiting (paused, failed or queued); they reopen when needed.
            match &result {
                Ok(paused) => paused.files.release_file_handles(None),
                Err(_) => check.files.release_file_handles(None),
            }

            let mut g = t.control.write();
            // A recheck or a removal replaced it meanwhile.
            if !matches!(&g.state, TorrentState::Checking(c) if Arc::ptr_eq(c, &check)) {
                debug!("the check ended after the torrent moved on");
                return Ok(());
            }
            let peers = peers.or_else(|| check.pending_peer_rx.lock().take());
            match result {
                Ok(paused) => {
                    g.state = TorrentState::Paused(paused);
                    t.state_changed.notify_waiters();
                    let peers = match peers {
                        None if !g.paused => session.peers_for(&t, true),
                        peers => peers,
                    };
                    t.advance(g, peers, &session, token)
                }
                Err(e) if e.downcast_ref::<CheckPaused>().is_some() => {
                    // Paused, unless it was started again before the check saw it: then
                    // check again from the start.
                    if check.is_pause_requested() || g.paused {
                        debug!("check paused");
                        t.state_changed.notify_waiters();
                        return Ok(());
                    }
                    t.advance(g, peers, &session, token)
                }
                Err(e) => {
                    let report = anyhow::anyhow!("{e:?}");
                    g.state = TorrentState::Error(e);
                    t.state_changed.notify_waiters();
                    Err(report)
                }
            }
        });
    }

    /// Stops the torrent with the first fatal error its live parts report.
    fn spawn_error_watch(
        self: &Arc<Self>,
        errors: tokio::sync::oneshot::Receiver<anyhow::Error>,
        token: CancellationToken,
    ) {
        let span = debug_span!(parent: self.shared.span.clone(), "error_watch");
        let id = self.shared.id;
        let t = Arc::downgrade(self);
        spawn_until::<anyhow::Error>(span, "error_watch", token, async move {
            let Ok(e) = errors.await else {
                return Ok(());
            };
            match t.upgrade() {
                Some(t) => t.stop_with_error(e),
                None => warn!(id, "torrent gone before its error could stop it: {e:#}"),
            }
            Ok(())
        });
    }
}

/// Hands addresses from `peers` (trackers, DHT, the user) to the live torrent until the
/// stream ends or the torrent stops.
fn spawn_peer_adder(live: &Arc<LiveTorrent>, mut peers: PeerStream) {
    let weak = Arc::downgrade(live);
    live.spawn(
        debug_span!(parent: live.torrent().span.clone(), "peer_adder"),
        format!("[{}]peer_adder", live.shared.id),
        async move {
            loop {
                match tokio::time::timeout(Duration::from_secs(5), peers.next()).await {
                    Ok(Some(addr)) => {
                        trace!(?addr, "new peer address");
                        let Some(live) = weak.upgrade() else {
                            return Ok(());
                        };
                        let source = live.shared.kept.take_stamp();
                        live.add_peer_if_not_seen(addr, source)?;
                    }
                    Ok(None) => return Ok(()),
                    // No addresses for a while: stop if the torrent did.
                    Err(_) if weak.strong_count() == 0 => return Ok(()),
                    Err(_) => {}
                }
            }
        },
    );
}
