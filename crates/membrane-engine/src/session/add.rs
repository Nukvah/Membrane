//! Adding a torrent: from a .torrent file, a URL or a magnet link (its details from peers).

use crate::torrent::PeerStream;
use std::{
    borrow::Cow,
    collections::HashMap,
    net::SocketAddr,
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use crate::bencode::Encoder;
use crate::exchange::{MetadataFetch, MetadataFetched};
use crate::meta::CreateTorrentOptions;
use crate::meta::CreateTorrentResult;
use crate::meta::create_torrent;
use crate::meta::{Id20, Magnet, TorrentFile, TorrentInfo};
use crate::storage::BoxStorageFactory;
use crate::store::SavedTorrent;
use crate::torrent::Torrent;
use crate::torrent::TorrentShared;
use crate::torrent::{CheckKind, CheckingTorrent, TorrentHandle, TorrentMetadata, TorrentOptions};
use crate::traffic::LimitsConfig;
use crate::wire::PeerConnectionOptions;
use anyhow::{Context, bail};
use bytes::Bytes;
use futures::{FutureExt, StreamExt, future::BoxFuture};
use itertools::Itertools;
use parking_lot::RwLock;
use tracing::{Instrument, debug, debug_span, info, trace, warn};

use super::{ResolveMagnetResult, Session, TorrentId};

pub(super) struct ParsedTorrentFile {
    meta: TorrentFile,
    torrent_bytes: Bytes,
}

pub(super) fn torrent_from_bytes(bytes: Bytes) -> anyhow::Result<ParsedTorrentFile> {
    let meta = crate::meta::torrent_from_bytes(&bytes)?;
    Ok(ParsedTorrentFile {
        meta,
        torrent_bytes: bytes,
    })
}

/// A 40 character hex string is a v1 info hash. Checking the length alone
/// also matches URLs that happen to be 40 characters long, such as
/// https://example.com/dl/12345678.torrent.
pub(super) fn is_bare_info_hash(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) async fn torrent_from_url(
    reqwest_client: &reqwest::Client,
    url: &str,
) -> anyhow::Result<ParsedTorrentFile> {
    let response = reqwest_client
        .get(url)
        .send()
        .await
        .context("error downloading torrent metadata")?;
    if !response.status().is_success() {
        bail!("GET {} returned {}", url, response.status())
    }
    let b = response
        .bytes()
        .await
        .with_context(|| format!("error reading response body from {url}"))?;
    torrent_from_bytes(b).context("error decoding torrent")
}

pub(super) fn compute_only_files(
    info: &crate::meta::TorrentInfo,
    only_files: Option<Vec<usize>>,
) -> anyhow::Result<Option<Vec<usize>>> {
    let Some(only_files) = only_files else {
        return Ok(None);
    };
    let total_files = info.iter_file_lengths().count();
    if let Some(id) = only_files.iter().find(|&&id| id >= total_files) {
        bail!("file id {id} is out of range");
    }
    Ok(Some(only_files))
}

/// Options for adding new torrents to the session.
#[derive(Default)]
pub struct AddTorrentOptions {
    /// Start in paused state.
    pub paused: bool,
    /// An explicit list of file IDs to download.
    /// To see the file indices, run with "list_only".
    pub only_files: Option<Vec<usize>>,
    /// Allow writing on top of existing files, including when resuming a torrent.
    /// You probably want to set it, however for safety it's not default.
    ///
    /// Even when all the torrent pieces have been written, `overwrite` needs to
    /// be enabled in order to resume/seed the torrent.
    pub overwrite: bool,
    /// Only list the files in the torrent without starting it.
    pub list_only: bool,
    /// The output folder for the torrent. If not set, the session's default one will be used.
    pub output_folder: Option<String>,
    /// Peer connection options, timeouts etc. If not set, session's defaults will be used.
    pub peer_opts: Option<PeerConnectionOptions>,

    /// Force a refresh interval for polling trackers.
    pub force_tracker_interval: Option<Duration>,

    pub disable_trackers: bool,

    pub ratelimits: LimitsConfig,

    /// Initial peers to start of with.
    pub initial_peers: Option<Vec<SocketAddr>>,

    /// Max concurrent connected peers.
    pub peer_limit: Option<usize>,

    /// This is used to restore the session from serialized state.
    pub preferred_id: Option<usize>,

    pub storage_factory: Option<BoxStorageFactory>,

    // Custom trackers
    pub trackers: Option<Vec<String>>,

    /// Download pieces in order from the start (see
    /// `Torrent::membrane_set_sequential`).
    pub membrane_sequential: bool,
    /// Files to fetch before all others, in this order.
    pub membrane_high_priority: Vec<usize>,
    /// Files to fetch before anything else (Max).
    pub membrane_max_priority: Vec<usize>,
    /// Files the user renamed (file index → path inside the folder).
    pub membrane_renamed: HashMap<usize, PathBuf>,
    /// `trackers` is the whole list (a restored torrent's, with the user's additions and
    /// removals), not trackers to add to the torrent's own.
    pub membrane_replace_trackers: bool,
    /// The whole list of web seeds (a restored torrent's), in place of the torrent's own.
    pub membrane_web_seeds: Option<Vec<crate::webseed::WebSeed>>,
    /// Files to take from torrents already in the list (BEP 38, from
    /// `Session::membrane_find_reusable`), put in place before the first check.
    pub membrane_reuse: Vec<super::ReuseFile>,
    /// A restored torrent's files that came from another torrent: index → its name.
    pub membrane_reused: HashMap<usize, String>,
}

pub struct ListOnlyResponse {
    pub info_hash: Id20,
    pub info: crate::meta::TorrentInfo,
    pub only_files: Option<Vec<usize>>,
    pub output_folder: PathBuf,
    pub seen_peers: Vec<SocketAddr>,
    pub torrent_bytes: Bytes,
}

#[allow(clippy::large_enum_variant)]
pub enum AddTorrentResponse {
    AlreadyManaged(TorrentId, TorrentHandle),
    ListOnly(ListOnlyResponse),
    Added(TorrentId, TorrentHandle),
}

impl AddTorrentResponse {
    pub fn into_handle(self) -> Option<TorrentHandle> {
        match self {
            Self::AlreadyManaged(_, handle) => Some(handle),
            Self::ListOnly(_) => None,
            Self::Added(_, handle) => Some(handle),
        }
    }
}

pub enum AddTorrent<'a> {
    Url(Cow<'a, str>),
    TorrentFileBytes(Bytes),
}

impl<'a> AddTorrent<'a> {
    pub fn from_url(url: impl Into<Cow<'a, str>>) -> Self {
        Self::Url(url.into())
    }

    pub fn from_bytes(bytes: impl Into<Bytes>) -> Self {
        Self::TorrentFileBytes(bytes.into())
    }
}

pub(super) fn torrent_file_from_info_bytes(
    info_bytes: &[u8],
    trackers: &[url::Url],
    web_seeds: &[crate::webseed::WebSeed],
) -> anyhow::Result<Bytes> {
    let mut w = Vec::with_capacity(info_bytes.len() + 128);
    w.dict()?;
    w.key("announce")?;
    w.bytes(trackers.first().map_or("", |s| s.as_str()).as_bytes())?;
    // All trackers in one tier.
    w.key("announce-list")?;
    w.list()?;
    w.list()?;
    for t in trackers {
        w.bytes(t.as_str().as_bytes())?;
    }
    w.end()?;
    w.end()?;
    w.key("info")?;
    w.raw(info_bytes)?;
    // A magnet link's web seeds, kept in the saved torrent ("url-list" sorts after "info").
    let files: Vec<&str> = web_seeds
        .iter()
        .filter(|s| s.kind == crate::webseed::WebSeedKind::Files)
        .map(|s| s.url.as_str())
        .collect();
    if !files.is_empty() {
        w.key("url-list")?;
        w.list()?;
        for u in files {
            w.bytes(u.as_bytes())?;
        }
        w.end()?;
    }
    w.end()?;
    Ok(w.into())
}

pub(super) struct InternalAddResult {
    info_hash: Id20,
    metadata: Option<TorrentMetadata>,
    trackers: Vec<url::Url>,
    web_seeds: Vec<crate::webseed::WebSeed>,
    name: Option<String>,
}

impl Session {
    /// Add a torrent to the session.
    #[inline(never)]
    pub fn add_torrent<'a>(
        self: &'a Arc<Self>,
        add: AddTorrent<'a>,
        opts: Option<AddTorrentOptions>,
    ) -> BoxFuture<'a, anyhow::Result<AddTorrentResponse>> {
        async move {
            let mut opts = opts.unwrap_or_default();
            let mut add_res = match add {
                AddTorrent::Url(magnet)
                    if magnet.starts_with("magnet:") || is_bare_info_hash(&magnet) =>
                {
                    let magnet = Magnet::parse(&magnet)
                        .context("provided path is not a valid magnet URL")?;
                    let info_hash = magnet
                        .as_id20()
                        .context("magnet link didn't contain a BTv1 infohash")?;
                    if let Some(so) = magnet.get_select_only() {
                        // Only overwrite opts.only_files if user didn't specify
                        if opts.only_files.is_none() {
                            opts.only_files = Some(so);
                        }
                    }

                    InternalAddResult {
                        info_hash,
                        web_seeds: crate::webseed::collect::<&[u8]>(&[], &[], &magnet.web_seeds),
                        trackers: magnet
                            .trackers
                            .into_iter()
                            .filter_map(|t| url::Url::parse(&t).ok())
                            .collect(),
                        metadata: None,
                        name: magnet.name,
                    }
                }
                other => {
                    let torrent = match other {
                        AddTorrent::Url(url)
                            if url.starts_with("http://") || url.starts_with("https://") =>
                        {
                            torrent_from_url(&self.reqwest_client, &url).await?
                        }
                        AddTorrent::Url(url) => {
                            bail!(
                                "unsupported URL {:?}. Supporting magnet:, http:, and https",
                                url
                            )
                        }
                        AddTorrent::TorrentFileBytes(bytes) => {
                            torrent_from_bytes(bytes).context("error decoding torrent")?
                        }
                    };

                    let mut trackers = torrent
                        .meta
                        .trackers
                        .iter()
                        .unique()
                        .filter_map(|tracker| match std::str::from_utf8(tracker.as_ref()) {
                            Ok(url) => Some(url.to_owned()),
                            Err(_) => {
                                warn!("cannot parse tracker url as utf-8, ignoring");
                                None
                            }
                        })
                        .collect::<Vec<_>>();
                    if let Some(custom_trackers) = opts.trackers.clone() {
                        trackers.extend(custom_trackers);
                    }

                    InternalAddResult {
                        web_seeds: crate::webseed::collect(
                            &torrent.meta.url_list,
                            &torrent.meta.httpseeds,
                            &[],
                        ),
                        info_hash: torrent.meta.info_hash,
                        metadata: Some(TorrentMetadata::new(
                            torrent.meta.info,
                            torrent.torrent_bytes,
                        )?),
                        trackers: trackers
                            .iter()
                            .filter_map(|t| url::Url::parse(t).ok())
                            .collect(),
                        name: None,
                    }
                }
            };
            if opts.membrane_replace_trackers
                && let Some(saved) = &opts.trackers
            {
                add_res.trackers = saved
                    .iter()
                    .filter_map(|t| url::Url::parse(t).ok())
                    .collect();
            }
            if let Some(saved) = opts.membrane_web_seeds.take() {
                add_res.web_seeds = saved;
            }

            self.add_torrent_internal(add_res, opts).await
        }
        .instrument(debug_span!(parent: self.rs(), "add_torrent"))
        .boxed()
    }

    pub(super) fn get_default_subfolder_for_torrent(
        &self,
        info: &crate::meta::TorrentInfo,
        magnet_name: Option<&str>,
    ) -> anyhow::Result<Option<PathBuf>> {
        let files = info
            .iter_file_details()
            .map(|fd| Ok((fd.filename.to_pathbuf(), fd.len)))
            .collect::<anyhow::Result<Vec<(PathBuf, u64)>>>()?;
        if files.len() < 2 {
            return Ok(None);
        }

        fn check_valid(pb: &Path) -> anyhow::Result<()> {
            if pb.components().any(|x| !matches!(x, Component::Normal(_))) {
                bail!("path traversal in torrent name detected")
            }
            Ok(())
        }

        if let Some(name) = info.name()
            && !name.is_empty()
        {
            let pb = PathBuf::from(name.as_ref());
            check_valid(&pb)?;
            return Ok(Some(pb));
        };
        if let Some(name) = magnet_name {
            let pb = PathBuf::from(name);
            check_valid(&pb)?;
            return Ok(Some(pb));
        }
        // Let the subfolder name be the longest filename
        let longest = files
            .iter()
            .max_by_key(|(_, l)| l)
            .unwrap()
            .0
            .file_stem()
            .context("can't determine longest filename")?;
        Ok::<_, anyhow::Error>(Some(PathBuf::from(longest)))
    }

    pub(super) async fn add_torrent_internal(
        self: &Arc<Self>,
        add_res: InternalAddResult,
        mut opts: AddTorrentOptions,
    ) -> anyhow::Result<AddTorrentResponse> {
        let InternalAddResult {
            info_hash,
            metadata,
            trackers,
            web_seeds,
            name,
        } = add_res;

        let private = metadata.as_ref().is_some_and(|m| m.info.private());
        let membrane_info = Arc::new(crate::torrent::info::MembraneTorrentInfo::new(
            self.membrane_traffic.create(opts.ratelimits),
            self.membrane_picker.clone(),
            self.membrane_choker.clone(),
            self.membrane_wire.clone(),
        ));
        membrane_info.sequential.store(
            opts.membrane_sequential,
            std::sync::atomic::Ordering::Relaxed,
        );
        *membrane_info.high_priority_files.lock() =
            std::mem::take(&mut opts.membrane_high_priority);
        *membrane_info.max_priority_files.lock() = std::mem::take(&mut opts.membrane_max_priority);
        *membrane_info.renamed.lock() = std::mem::take(&mut opts.membrane_renamed);
        *membrane_info.reused.lock() = std::mem::take(&mut opts.membrane_reused);
        let reuse = std::mem::take(&mut opts.membrane_reuse);

        let make_peer_rx = || {
            self.make_peer_rx(super::peers::PeerRxFor {
                info_hash,
                trackers: trackers.clone(),
                announce: !opts.paused && !opts.list_only,
                force_tracker_interval: opts.force_tracker_interval,
                initial_peers: opts.initial_peers.clone().unwrap_or_default(),
                is_private: private,
                membrane: membrane_info.clone(),
            })
        };

        let mut seen_peers = Vec::new();
        let mut held = Vec::new();

        let (metadata, peer_rx) = {
            match metadata {
                Some(metadata) => {
                    let mut peer_rx = None;
                    if !opts.paused && !opts.list_only {
                        peer_rx = make_peer_rx();
                    }
                    (metadata, peer_rx)
                }
                None => {
                    membrane_info
                        .from_magnet
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                    let peer_rx = make_peer_rx().context(
                        "no known way to resolve peers (no DHT, no trackers, no initial_peers)",
                    )?;
                    let resolved_magnet = self
                        .resolve_magnet(info_hash, peer_rx, &trackers, &web_seeds, opts.peer_opts)
                        .await?;

                    // Add back seen_peers into the peer stream, as we consumed some peers
                    // while resolving the magnet.
                    seen_peers = resolved_magnet.seen_peers.clone();
                    held = resolved_magnet.held;
                    let peer_rx = Some(
                        futures::stream::select(
                            resolved_magnet.peer_rx,
                            futures::stream::iter(resolved_magnet.seen_peers),
                        )
                        .boxed(),
                    );
                    (resolved_magnet.metadata, peer_rx)
                }
            }
        };

        trace!("Torrent metadata: {:#?}", &metadata.info);

        let only_files = compute_only_files(&metadata.info, opts.only_files)?;

        let output_folder = match opts.output_folder {
            Some(o) => PathBuf::from(o),
            None => self.output_folder.join(
                self.get_default_subfolder_for_torrent(&metadata.info, name.as_deref())?
                    .unwrap_or_default(),
            ),
        };

        if opts.list_only {
            return Ok(AddTorrentResponse::ListOnly(ListOnlyResponse {
                info_hash,
                info: metadata.info,
                only_files,
                output_folder,
                seen_peers,
                torrent_bytes: metadata.torrent_bytes,
            }));
        }

        let storage_factory = opts
            .storage_factory
            .take()
            .or_else(|| self.default_storage_factory.as_ref().map(|f| f.clone_box()))
            .context("no storage: set SessionOptions::default_storage_factory")?;

        let id = if let Some(id) = opts.preferred_id {
            id
        } else if let Some(p) = self.persistence.as_ref() {
            p.next_id().await?
        } else {
            self.next_id
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        };

        let _permit = self.spawner.semaphore().acquire_owned().await?;

        let managed = |g: &super::SessionDatabase| {
            g.torrents.iter().find_map(|(eid, t)| {
                (t.info_hash() == info_hash || *eid == id).then(|| (*eid, t.clone()))
            })
        };
        if let Some((id, handle)) = managed(&self.db.read()) {
            return Ok(AddTorrentResponse::AlreadyManaged(id, handle));
        }

        let (managed_torrent, metadata) = {
            let span = debug_span!(parent: self.rs(), "torrent", id);
            let peer_opts = self.merge_peer_opts(opts.peer_opts);
            let metadata = Arc::new(metadata);
            let minfo = Arc::new(TorrentShared {
                id,
                span,
                info_hash,
                trackers: RwLock::new(trackers.into_iter().collect()),
                web_seeds: RwLock::new(
                    web_seeds
                        .into_iter()
                        .map(crate::webseed::WebSeedEntry::new)
                        .collect(),
                ),
                membrane: membrane_info,
                spawner: self.spawner.clone(),
                peer_id: self.peer_id,
                storage_factory,
                options: TorrentOptions {
                    force_tracker_interval: opts.force_tracker_interval,
                    peer_connect_timeout: peer_opts.connect_timeout,
                    peer_read_write_timeout: peer_opts.read_write_timeout,
                    peer_max_request_window: peer_opts.max_request_window,
                    allow_overwrite: opts.overwrite,
                    initial_peers: opts.initial_peers.clone().unwrap_or_default(),
                    peer_limit: opts.peer_limit.or(self.peer_limit),
                },
                connector: self.connector.clone(),
                session: Arc::downgrade(self),
                magnet_name: name,
                output_folder: RwLock::new(output_folder),
                client_name_and_version: self.client_name_and_version.clone(),
            });

            // Creating the files takes a while for a torrent with many thousands of them
            // (seconds on Windows): done before taking the lock, so the list (which reads
            // it every second) doesn't wait for it.
            let storage = self
                .spawner
                .block_in_place(|| minfo.storage_factory.create_and_init(&minfo, &metadata))?;
            let mut g = self.db.write();
            // Added by someone else in the meantime.
            if let Some((id, handle)) = managed(&g) {
                return Ok(AddTorrentResponse::AlreadyManaged(id, handle));
            }
            let checking = CheckingTorrent::new(
                minfo.clone(),
                metadata.clone(),
                only_files.clone(),
                storage,
                CheckKind::Saved,
            );
            checking.set_reuse(reuse);
            let handle = Torrent::new(minfo, metadata.clone(), checking, opts.paused, only_files);

            g.add_torrent(handle.clone(), id);
            (handle, metadata)
        };

        if let Some(p) = self.persistence.as_ref()
            && let Err(e) = p.store(SavedTorrent::of(&managed_torrent)).await
        {
            self.db.write().torrents.remove(&id);
            return Err(e);
        }

        let _e = managed_torrent.shared.span.clone().entered();

        managed_torrent
            .start(peer_rx, opts.paused)
            .context("error starting torrent")?;
        if !held.is_empty() && !opts.paused {
            self.spawn_handing_over(&managed_torrent, held);
        }

        if let Some(name) = metadata.info.name() {
            info!(?name, "added torrent");
        }

        Ok(AddTorrentResponse::Added(id, managed_torrent))
    }

    pub(super) async fn resolve_magnet(
        self: &Arc<Self>,
        info_hash: Id20,
        peer_rx: PeerStream,
        trackers: &[url::Url],
        web_seeds: &[crate::webseed::WebSeed],
        peer_opts: Option<PeerConnectionOptions>,
    ) -> anyhow::Result<ResolveMagnetResult> {
        let (incoming_tx, incoming) = tokio::sync::mpsc::unbounded_channel();
        let _fetching = Fetching::register(self, info_hash, incoming_tx);
        let fetched = self
            .membrane_metadata
            .fetch(MetadataFetch {
                info_hash,
                peer_id: self.peer_id,
                peers: peer_rx,
                peer_opts: self.merge_peer_opts(peer_opts),
                wire: self.membrane_wire.clone(),
                connect: self.connector.clone(),
                client_name: self.client_name_and_version.clone(),
                incoming,
            })
            .await;
        match fetched {
            MetadataFetched::Found {
                info_bytes,
                peers,
                seen,
                held,
            } => {
                let torrent =
                    torrent_file_from_info_bytes(info_bytes.as_ref(), trackers, web_seeds)?;
                let info = TorrentInfo::from_bytes(info_bytes)
                    .context("error decoding the metadata from peers")?;
                trace!(?info, "received metadata from peers");
                Ok(ResolveMagnetResult {
                    metadata: TorrentMetadata::new(info, torrent)?,
                    peer_rx: peers,
                    seen_peers: seen,
                    held,
                })
            }
            MetadataFetched::NotFound => {
                bail!("input address stream exhausted, no way to discover torrent metainfo")
            }
        }
    }

    pub async fn create_and_serve_torrent(
        self: &Arc<Self>,
        path: &Path,
        opts: CreateTorrentOptions<'_>,
    ) -> anyhow::Result<(CreateTorrentResult, TorrentHandle)> {
        if !path.exists() {
            bail!("path doesn't exist");
        }
        let torrent = create_torrent(path, opts, &self.spawner).await?;

        let bytes = torrent.as_bytes()?;

        let handle = self
            .add_torrent(
                AddTorrent::TorrentFileBytes(bytes.clone()),
                Some(AddTorrentOptions {
                    paused: false,
                    overwrite: true,
                    output_folder: Some(
                        torrent
                            .output_folder
                            .to_str()
                            .context("invalid utf-8")?
                            .to_owned(),
                    ),
                    ..Default::default()
                }),
            )
            .await?
            .into_handle()
            .context("error adding to session")?;

        Ok((torrent, handle))
    }
}

impl Session {
    /// Gives the torrent the peers that connected to us while its metadata was fetched,
    /// once it is live (after its files are checked).
    fn spawn_handing_over(&self, torrent: &TorrentHandle, held: Vec<crate::exchange::HeldPeer>) {
        /// Longer than a new torrent's check takes; the peers give up on a silent
        /// connection after a couple of minutes.
        const WAIT: Duration = Duration::from_secs(60);
        let torrent = torrent.clone();
        crate::tasks::spawn_with_cancel(
            debug_span!(parent: torrent.shared.span.clone(), "hand_over_held_peers"),
            "hand_over_held_peers",
            self.cancellation_token.child_token(),
            async move {
                let Some(live) = torrent.live_wait_initializing(WAIT).await else {
                    debug!(
                        count = held.len(),
                        "torrent not live, letting held peers go"
                    );
                    return Ok(());
                };
                debug!(count = held.len(), "taking over held peers");
                for peer in held {
                    let addr = peer.addr;
                    if let Err(e) = live.add_held_peer(peer) {
                        debug!(?addr, "not taking held peer: {e:#}");
                    }
                }
                Ok::<_, anyhow::Error>(())
            },
        );
    }
}

/// Sends the peers that connect for an info hash to its metadata fetch, while it runs.
struct Fetching<'a> {
    session: &'a Session,
    info_hash: Id20,
    tx: tokio::sync::mpsc::UnboundedSender<crate::exchange::IncomingPeer>,
}

impl<'a> Fetching<'a> {
    fn register(
        session: &'a Session,
        info_hash: Id20,
        tx: tokio::sync::mpsc::UnboundedSender<crate::exchange::IncomingPeer>,
    ) -> Self {
        session
            .membrane_fetching
            .lock()
            .insert(info_hash, tx.clone());
        Self {
            session,
            info_hash,
            tx,
        }
    }
}

impl Drop for Fetching<'_> {
    fn drop(&mut self) {
        let mut fetching = self.session.membrane_fetching.lock();
        // The same magnet link added twice at once: the later fetch keeps its place.
        if fetching
            .get(&self.info_hash)
            .is_some_and(|tx| tx.same_channel(&self.tx))
        {
            fetching.remove(&self.info_hash);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_bare_info_hash;

    #[test]
    fn test_is_bare_info_hash() {
        assert!(is_bare_info_hash(
            "08ada5a7a6183aae1e09d831df6748d566095a10"
        ));
        assert!(is_bare_info_hash(
            "08ADA5A7A6183AAE1E09D831DF6748D566095A10"
        ));
        // 40 characters, but a URL.
        assert!(!is_bare_info_hash(
            "https://example.com/dl/123456780.torrent"
        ));
        assert!(!is_bare_info_hash(
            "08ada5a7a6183aae1e09d831df6748d566095a1"
        ));
    }
}
