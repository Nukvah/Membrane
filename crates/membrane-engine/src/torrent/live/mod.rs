//! A running torrent.
//!
//! - The download loop (`download`), one task, owns the piece map and the picker, every
//!   peer's download side, the choke rounds and dialing.
//! - Each peer connection is a task (`connect`); what the peer says goes through its
//!   handler (`handler`) to the download loop as events.
//! - Blocks peers ask of us wait in the upload queue (`upload`) for the upload caps.
//! - The peer table (`peers`) holds every known peer's state for the detail view, peer
//!   exchange and the connection limits.
//! - Peers that can't reach each other directly meet through a third (`holepunch`, BEP 55).
//!
//! See `STATE.md` for who owns what.

pub(crate) mod connect;
mod detail;
pub(crate) mod download;
mod handler;
mod holepunch;
pub(crate) mod layers;
pub(crate) mod limits;
pub mod peers;
pub mod stats;
mod superseed;
mod upload;

use crate::meta::FileInfos;
use crate::pieces::BF;
use crate::torrent::FileStorage;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    net::{IpAddr, SocketAddr},
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

use anyhow::Context;
use parking_lot::{MappedMutexGuard, Mutex, MutexGuard};
use tokio::sync::{Notify, Semaphore, mpsc::unbounded_channel};
use tokio_util::sync::CancellationToken;
use tracing::{debug, debug_span, info, warn};

use crate::meta::{Lengths, ValidPieceIndex};
use crate::pieces::{PieceMap, Published, Totals, Verified};
use crate::tasks::spawn_until;
use crate::torrent::file_ops::FileOps;
use crate::torrent::info::PeerSource;
use crate::traffic::Traffic;
use crate::wire::Error;
use crate::wire::WriterRequest;

use self::{
    download::DlEvent,
    peers::{PeerState, PeerStates},
    stats::{Counters, LiveStats, Speed},
};
use super::{TorrentMetadata, TorrentShared, paused::PausedTorrent};

/// The order files are downloaded in (see [`file_order`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FileOrder {
    /// Every file index: the Max files, the High files, then the rest.
    pub order: Vec<usize>,
    /// How many of `order` go first, each before the next (Max and High).
    pub first: usize,
    /// How many of those are Max: while one is unfinished, nothing else is fetched.
    pub max: usize,
}

/// The order files are downloaded in: the files on Max first, then those marked high
/// priority (each in the order given), then the rest by name, since many torrents list
/// their files in random order.
pub(crate) fn file_order(files: &FileInfos, max: &[usize], high: &[usize]) -> FileOrder {
    let mut order: Vec<usize> = Vec::new();
    for &i in max {
        if i < files.len() && !order.contains(&i) {
            order.push(i);
        }
    }
    let max = order.len();
    for &i in high {
        if i < files.len() && !order.contains(&i) {
            order.push(i);
        }
    }
    let first = order.len();
    let mut rest: Vec<usize> = (0..files.len()).filter(|i| !order.contains(i)).collect();
    rest.sort_unstable_by_key(|&i| files[i].relative_filename.as_path());
    order.extend(rest);
    FileOrder { order, first, max }
}

/// An empty bitfield the size of the torrent's.
fn make_piece_bitfield(lengths: &Lengths) -> BF {
    BF::from_boxed_slice(vec![0; lengths.piece_bitfield_bytes()].into_boxed_slice())
}

/// How often idle file handles are closed and files other programs deleted or changed are
/// looked for, and how long a file must go unused to be closed, so seeding doesn't keep
/// files open for good.
const FILE_IDLE_CHECK: Duration = Duration::from_secs(10);
const FILE_IDLE_CLOSE: Duration = Duration::from_secs(30);

/// How often speeds are sampled, and how often while nothing moves.
const SPEED_SAMPLE: Duration = Duration::from_millis(100);
const SPEED_IDLE: Duration = Duration::from_secs(1);

/// Requests kept out to one peer at most, unless the options say otherwise.
const DEFAULT_PEER_REQUEST_WINDOW: usize = 500;

/// Pieces failing their check after which a peer's address is shut out. More than one, as
/// a piece can mix blocks from several peers.
const BAD_DATA_BAN: u8 = 2;

pub struct LiveTorrent {
    peers: PeerStates,
    pub(crate) shared: Arc<TorrentShared>,
    metadata: Arc<TorrentMetadata>,
    /// The piece map, while the torrent runs. Only the download loop changes it; pausing
    /// takes it, and the bitfield is saved through it. Peers never lock it.
    pieces: Mutex<Option<PieceMap>>,
    /// What everyone else reads of the piece map.
    pub(crate) published: Arc<Published>,
    /// Where a fatal error (a failed write) goes, once.
    fatal_errors_tx: Mutex<Option<tokio::sync::oneshot::Sender<anyhow::Error>>>,
    pub(crate) files: FileStorage,
    stats: Counters,
    lengths: Lengths,
    /// Live peer connections of this torrent, and of the whole session (if it has a limit).
    peer_semaphore: Arc<Semaphore>,
    global_peer_semaphore: Option<Arc<Semaphore>>,
    /// Slots of each limit that dials leave to incoming peers (`connect::incoming_reserve`).
    dial_reserve: usize,
    global_dial_reserve: usize,
    finished_notify: Notify,
    /// Where peer connections send what they hear (see `download`).
    dl_tx: download::DlTx,
    /// Pieces that failed their check, per address of the peer that sent them; at
    /// [`BAD_DATA_BAN`] we take no more connections from that address.
    bad_data: Mutex<HashMap<IpAddr, u8>>,
    down_speed: Speed,
    up_speed: Speed,
    cancellation_token: CancellationToken,
    /// Pieces we just got, for every connection to announce. Made with the first
    /// connection: its 128 slots are allocated up front, and a seed may never see a peer.
    have_broadcast_tx: std::sync::OnceLock<tokio::sync::broadcast::Sender<ValidPieceIndex>>,
    upload_tx: upload::UploadTx,
    /// The session's traffic (the torrent's own is `shared.kept.traffic`), kept here so
    /// the hot paths don't upgrade a weak pointer per block.
    session_traffic: Option<Arc<dyn Traffic>>,
    /// Its swarm is being recorded (`crate::record`): peer connections report failed
    /// dials too.
    recording: std::sync::atomic::AtomicBool,
    /// Super-seeding (`superseed`): new connections don't hear what we have. Set here when
    /// the torrent starts with every piece; the download loop clears it when it ends.
    super_seeding: std::sync::atomic::AtomicBool,
    /// A hybrid added by magnet link getting its piece layers from its peers (`layers`).
    layers: Option<layers::LiveLayers>,
}

impl LiveTorrent {
    /// A hybrid's piece layers came from its peers (see `layers`): from now on it answers
    /// hash requests with them (and checks pieces against both hashes, if set), and its
    /// saved .torrent file keeps them.
    fn piece_layers_in(&self, layers: Vec<([u8; 32], Vec<u8>)>) {
        let m = &self.metadata;
        let attached = crate::meta::with_piece_layers(&m.torrent_bytes, &layers).and_then(|t| {
            let l = crate::meta::PieceLayers::from_torrent(&t, &m.info)?;
            Ok((t, l))
        });
        let torrent = match attached {
            Ok((t, l)) => {
                m.info.attach_piece_layers(l);
                t
            }
            Err(e) => {
                warn!(
                    id = self.shared.id,
                    "piece layers from peers not taken: {e:#}"
                );
                return;
            }
        };
        debug!(
            id = self.shared.id,
            all = m.info.has_v2_piece_layers(),
            "got the hybrid's piece layers from peers"
        );
        if let Some(session) = self.shared.session.upgrade() {
            let id = self.shared.id;
            tokio::spawn(async move { session.save_torrent_file(id, torrent).await });
        }
    }

    pub(crate) fn new(
        paused: PausedTorrent,
        fatal_errors_tx: tokio::sync::oneshot::Sender<anyhow::Error>,
        cancellation_token: CancellationToken,
    ) -> anyhow::Result<Arc<Self>> {
        let session = paused
            .shared
            .session
            .upgrade()
            .context("session is dead, cannot start torrent")?;
        let lengths = *paused.pieces.lengths();
        let all_had = paused.pieces.published().totals().have_bytes == lengths.total_length();
        let order = file_order(
            &paused.metadata.file_infos,
            &paused.shared.kept.max_priority_files(),
            &paused.shared.kept.high_priority_files(),
        );
        let picker = paused.shared.kept.picker.create(lengths.total_pieces());
        let (dl_tx, dl_rx) = unbounded_channel();
        let (upload_tx, upload_rx) = unbounded_channel();

        let peer_limit = paused.shared.options.peer_limit.unwrap_or(128);
        let state = Arc::new(LiveTorrent {
            peers: PeerStates {
                stats: Default::default(),
                states: peers::peer_table(),
                availability: Some(picker.availability()),
            },
            shared: paused.shared.clone(),
            metadata: paused.metadata.clone(),
            published: paused.pieces.published().clone(),
            stats: Counters::default(),
            pieces: Mutex::new(Some(*paused.pieces)),
            fatal_errors_tx: Mutex::new(Some(fatal_errors_tx)),
            files: paused.files,
            lengths,
            peer_semaphore: Arc::new(Semaphore::new(peer_limit)),
            global_peer_semaphore: session.global_peer_semaphore.clone(),
            dial_reserve: connect::incoming_reserve(peer_limit),
            global_dial_reserve: session
                .peer_limit_total
                .map_or(0, |n| connect::incoming_reserve(n.max(1))),
            finished_notify: Notify::new(),
            dl_tx,
            bad_data: Mutex::new(HashMap::new()),
            down_speed: Speed::default(),
            up_speed: Speed::default(),
            cancellation_token,
            have_broadcast_tx: std::sync::OnceLock::new(),
            upload_tx,
            session_traffic: Some(session.traffic.clone()),
            recording: Default::default(),
            super_seeding: std::sync::atomic::AtomicBool::new(all_had && !session.no_super_seed),
            layers: layers::LiveLayers::of(&paused.metadata.info),
        });

        state.spawn(
            debug_span!(parent: state.shared.span.clone(), "download"),
            format!("[{}]download", state.shared.id),
            download::DownloadLoop::new(state.clone(), dl_rx, picker, order).run(),
        );
        state.spawn(
            debug_span!(parent: state.shared.span.clone(), "speed"),
            format!("[{}]speed", state.shared.id),
            Self::measure_speed(Arc::downgrade(&state)),
        );
        state.spawn(
            debug_span!(parent: state.shared.span.clone(), "file_handles"),
            format!("[{}]file_handles", state.shared.id),
            Self::watch_files(Arc::downgrade(&state)),
        );
        state.spawn(
            debug_span!(parent: state.shared.span.clone(), "upload"),
            format!("[{}]upload", state.shared.id),
            upload::run(state.clone(), upload_rx),
        );
        state.add_web_seeds();
        Ok(state)
    }

    /// Samples the byte counts ten times a second for the speeds and the time left.
    async fn measure_speed(state: std::sync::Weak<Self>) -> crate::wire::Result<()> {
        let mut last = None;
        while let Some(state) = state.upgrade() {
            let now = Instant::now();
            let fetched = state.stats.fetched_bytes.load(Ordering::Relaxed);
            let uploaded = state.stats.uploaded_bytes.load(Ordering::Relaxed);
            let remaining = state.published.totals().needed_bytes;
            state.down_speed.sample(fetched, Some(remaining), now);
            state.up_speed.sample(uploaded, None, now);
            // Nothing moved and both speeds are down to zero: look once a second, not ten
            // times (a library of idle seeds). The next sample still spans the real time.
            let still = last == Some((fetched, uploaded))
                && state.down_speed.bytes_per_second() == 0
                && state.up_speed.bytes_per_second() == 0;
            last = Some((fetched, uploaded));
            drop(state);
            tokio::time::sleep(if still { SPEED_IDLE } else { SPEED_SAMPLE }).await;
        }
        Ok(())
    }

    /// Closes idle file handles, and stops the torrent if another program deleted or
    /// changed one of its files.
    async fn watch_files(state: std::sync::Weak<Self>) -> crate::wire::Result<()> {
        loop {
            tokio::time::sleep(FILE_IDLE_CHECK).await;
            let Some(state) = state.upgrade() else {
                return Ok(());
            };
            state.files.release_idle_file_handles(FILE_IDLE_CLOSE);
            if let Err(e) = state.files.check_files_unchanged() {
                let _ = state.on_fatal_error(e);
                return Ok(());
            }
        }
    }

    /// Runs a task that stops with the torrent.
    #[track_caller]
    pub(crate) fn spawn(
        &self,
        span: tracing::Span,
        name: impl Into<Cow<'static, str>>,
        fut: impl std::future::Future<Output = crate::wire::Result<()>> + Send + 'static,
    ) {
        spawn_until(span, name, self.cancellation_token.clone(), fut);
    }

    fn max_request_window(&self) -> usize {
        DEFAULT_PEER_REQUEST_WINDOW
    }

    /// Speeds, time left and peer counts.
    pub fn live_stats(&self) -> LiveStats {
        LiveStats {
            download_bps: self.down_speed.bytes_per_second(),
            upload_bps: self.up_speed.bytes_per_second(),
            time_remaining: self.down_speed.time_remaining(),
            peers: self.peers.stats(),
        }
    }

    pub fn torrent(&self) -> &TorrentShared {
        &self.shared
    }

    pub(crate) fn file_ops(&self) -> FileOps<'_> {
        FileOps::new(&self.metadata.info, &*self.files, &self.metadata.file_infos)
    }

    /// The piece map, for the download loop. `Err` once the torrent is paused.
    pub(crate) fn pieces(&self) -> crate::wire::Result<MappedMutexGuard<'_, PieceMap>> {
        MutexGuard::try_map(self.pieces.lock(), Option::as_mut).map_err(|_| Error::TorrentIsNotLive)
    }

    pub fn get_uploaded_bytes(&self) -> u64 {
        self.stats.uploaded_bytes.load(Ordering::Relaxed)
    }

    pub fn get_approx_have_bytes(&self) -> u64 {
        self.published.totals().have_bytes
    }

    /// Bytes had, needed and wanted.
    pub fn totals(&self) -> Totals {
        self.published.totals()
    }

    /// Super-seeding: we tell peers about our pieces one at a time (see `superseed`).
    pub(crate) fn is_super_seeding(&self) -> bool {
        self.super_seeding.load(Ordering::Relaxed)
    }

    /// Every wanted piece is had.
    pub(crate) fn is_finished(&self) -> bool {
        self.published.totals().finished()
    }

    /// Tells every connection to announce a piece we just got.
    fn transmit_haves(&self, piece: ValidPieceIndex) {
        // No channel yet: no connection has ever subscribed, so no one is left out.
        if let Some(tx) = self.have_broadcast_tx.get() {
            let _ = tx.send(piece);
        }
    }

    /// Pieces we get from now on, for a new connection to announce.
    pub(crate) fn subscribe_haves(&self) -> tokio::sync::broadcast::Receiver<ValidPieceIndex> {
        self.have_broadcast_tx
            .get_or_init(|| tokio::sync::broadcast::channel(128).0)
            .subscribe()
    }

    /// A peer at this address sent pieces that failed their check too often.
    fn is_banned(&self, ip: IpAddr) -> bool {
        self.bad_data
            .lock()
            .get(&ip)
            .is_some_and(|n| *n >= BAD_DATA_BAN)
    }

    fn on_bad_piece_from(&self, ip: IpAddr) {
        let mut bad = self.bad_data.lock();
        let n = bad.entry(ip).or_default();
        *n = n.saturating_add(1);
    }

    /// A peer to dial, unless known already or banned. Whether it was new.
    pub(crate) fn add_peer_if_not_seen(
        &self,
        addr: SocketAddr,
        source: PeerSource,
    ) -> crate::wire::Result<bool> {
        if self.is_banned(addr.ip())
            || self
                .peers
                .add_if_not_seen(addr, source, self.is_finished())
                .is_none()
        {
            return Ok(false);
        }
        self.dl_tx
            .send(DlEvent::Connect {
                addr,
                source: Some(source),
            })
            .map_err(|_| Error::TorrentIsNotLive)?;
        Ok(true)
    }

    /// Dials the torrent's web seeds, unless it has every wanted piece already: each is a
    /// peer at a made-up address (see `crate::webseed`).
    pub(crate) fn add_web_seeds(&self) {
        if self.is_finished() {
            return;
        }
        let wanted: Vec<usize> = self
            .shared
            .web_seeds
            .read()
            .iter()
            .enumerate()
            .filter(|(_, w)| !w.removed())
            .map(|(i, _)| i)
            .take(crate::webseed::MAX_WEB_SEEDS)
            .collect();
        for i in wanted {
            let _ = self.add_peer_if_not_seen(crate::webseed::addr(i), PeerSource::Other);
        }
    }

    /// Dials one web seed added while the torrent runs.
    pub(crate) fn add_web_seed(&self, i: usize) {
        if !self.is_finished() {
            let _ = self.add_peer_if_not_seen(crate::webseed::addr(i), PeerSource::Other);
        }
    }

    pub async fn wait_until_completed(&self) {
        let notified = self.finished_notify.notified();
        if self.is_finished() {
            return;
        }
        notified.await;
    }

    /// Writes the finished-pieces bitfield to disk (before quitting).
    pub(crate) fn flush_bitv(&self) {
        if let Ok(mut p) = self.pieces() {
            self.save_bitv(&mut p, true);
        }
    }

    pub(crate) fn save_bitv(&self, pieces: &mut PieceMap, force: bool) {
        if let Err(e) = pieces.save(force) {
            warn!(id = ?self.shared.id, info_hash = ?self.shared.info_hash, "error saving bitfield: {e:#}");
        }
    }

    /// Stops the torrent: its tasks end, and the piece map and files are handed back.
    pub fn pause(&self) -> anyhow::Result<PausedTorrent> {
        self.cancellation_token.cancel();
        // No fatal error after pausing.
        self.fatal_errors_tx.lock().take();
        let mut pieces = self
            .pieces
            .lock()
            .take()
            .context("bug: pausing a torrent already paused")?;
        // Saved now, or recent progress is forgotten if the app quits while paused.
        self.save_bitv(&mut pieces, true);
        // Pieces being fetched go back on the queue.
        pieces.requeue_all();
        self.published.set_inflight(Vec::new());
        let files = self.files.take()?;
        // A paused torrent holds no files open, so other programs can open, move or
        // delete them. They are reopened when the torrent next needs them.
        files.release_file_handles(None);
        Ok(PausedTorrent {
            shared: self.shared.clone(),
            metadata: self.metadata.clone(),
            files,
            pieces: Box::new(pieces),
            unchecked: false,
        })
    }

    /// Stops the torrent with an error (once); always returns that error.
    fn on_fatal_error(&self, e: anyhow::Error) -> anyhow::Result<()> {
        let tx = self
            .fatal_errors_tx
            .lock()
            .take()
            .context("fatal_errors_tx already taken")?;
        let res = anyhow::anyhow!("fatal error: {e:?}");
        if tx.send(e).is_err() {
            warn!(id = self.shared.id, info_hash = ?self.shared.info_hash, "nowhere to send a fatal error");
        }
        Err(res)
    }

    /// The user picked other files to download.
    pub(crate) fn update_only_files(&self, only_files: &HashSet<usize>) -> anyhow::Result<()> {
        let totals = self
            .pieces()?
            .select_files(&self.metadata.file_infos, only_files);
        if !totals.finished() {
            self.reconnect_all_not_needed_peers();
        }
        let _ = self.dl_tx.send(DlEvent::Refresh);
        Ok(())
    }

    /// A piece passed its check and is in the piece map (whose lock is not held).
    fn on_piece_verified(&self, piece: ValidPieceIndex, v: &Verified) {
        if let Err(e) = self.files.on_piece_completed(piece) {
            debug!(?piece, "storage: {e:#}");
        }
        // Finished files are closed; reads (seeding) reopen them read-only, which other
        // programs can open alongside.
        for &f in &v.files_done {
            self.files.release_file_handles(Some(f));
        }
        if v.finished {
            if v.wanted {
                info!(id = self.shared.id, info_hash = ?self.shared.info_hash, "torrent finished downloading");
            }
            self.finished_notify.notify_waiters();
            // Peers with the whole torrent have nothing for us, and want nothing from us.
            self.disconnect_all_peers_that_have_full_torrent();
        }
    }

    fn disconnect_all_peers_that_have_full_torrent(&self) {
        let total = self.lengths.total_pieces() as usize;
        for mut p in self.peers.states.iter_mut() {
            if let PeerState::Live(l) = p.value().get_state()
                && l.has_full_torrent(total)
                && let Some(live) = p
                    .value_mut()
                    .set_not_needed(&self.peers)
                    .take_live_no_counters()
            {
                let _ = live.tx.send(WriterRequest::Disconnect(Ok(())));
            }
        }
    }

    /// Peers we let go as not needed are dialed again (the user picked more files).
    pub(crate) fn reconnect_all_not_needed_peers(&self) {
        let addrs: Vec<SocketAddr> = self
            .peers
            .states
            .iter_mut()
            .filter_map(|mut p| p.value_mut().reconnect_not_needed_peer(&self.peers))
            .collect();
        for addr in addrs {
            let _ = self.dl_tx.send(DlEvent::Connect { addr, source: None });
        }
    }
}

impl crate::exchange::LivePeers for LiveTorrent {
    fn live_peers(&self, out: &mut HashMap<SocketAddr, u8>) {
        self.peers
            .pex_peers(self.lengths.total_pieces() as usize, out);
    }
}
