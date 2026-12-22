//! Adding a torrent: from a .torrent file, a link to one, or a magnet link (its metadata
//! from peers). A preview fetches the same metadata without adding anything.

use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use anyhow::{Context, bail};
use bytes::Bytes;
use futures::{FutureExt, StreamExt, future::BoxFuture};
use parking_lot::RwLock;
use tracing::{Instrument, debug, debug_span, info, trace};

use crate::bencode::Encoder;
use crate::exchange::{HeldPeer, IncomingPeer, MetadataFetch, MetadataFetched};
use crate::meta::{
    CreateTorrentOptions, CreateTorrentResult, Id20, Id32, Magnet, TorrentFile, TorrentInfo,
    disk_name,
};
use crate::storage::BoxStorageFactory;
use crate::store::SavedTorrent;
use crate::torrent::info::Kept;
use crate::torrent::{
    CheckKind, CheckingTorrent, PeerStream, Torrent, TorrentHandle, TorrentMetadata,
    TorrentOptions, TorrentShared,
};
use crate::traffic::LimitsConfig;
use crate::webseed::{WebSeed, WebSeedEntry, WebSeedKind};

use super::peers::PeerSources;
use super::{ReuseFile, Session, TorrentId};

/// The largest .torrent file read. One with hundreds of thousands of files is under 50 MB.
pub const MAX_TORRENT_FILE: usize = 128 * 1024 * 1024;
/// Trackers taken from a torrent or magnet link: more than any real one has. Every tracker
/// is a task of its own.
const MAX_TRACKERS: usize = 500;

/// Where a torrent comes from.
pub enum AddFrom {
    /// A magnet link, a bare info hash (40 hex characters), or an http(s) link to a
    /// .torrent file.
    Link(String),
    /// The bytes of a .torrent file.
    File(Bytes),
    /// The same, read already.
    Read(Box<TorrentFile>, Bytes),
}

/// How a torrent is added. The default: all files, started, in the session's folder.
#[derive(Default)]
pub struct AddOptions {
    pub paused: bool,
    /// The files to download, by index. `None`: all (or a magnet link's `so`).
    pub only_files: Option<Vec<usize>>,
    /// Use the torrent's files where they already exist on disk (to resume or seed it).
    /// Off: adding fails if any of them exists, so nothing is written over unasked.
    pub overwrite: bool,
    /// Where its files go. `None`: a folder named after it in the session's folder (none
    /// for a single file).
    pub folder: Option<PathBuf>,
    /// Peers to try from the start.
    pub peers: Vec<SocketAddr>,
    /// Trackers to announce to besides its own.
    pub trackers: Vec<String>,
    /// Most peers connected at once. `None`: the session's limit.
    pub peer_limit: Option<usize>,
    /// Its own speed caps, under the session's.
    pub limits: LimitsConfig,
    /// Its files on disk. `None`: the session's storage.
    pub storage: Option<BoxStorageFactory>,
    /// Download pieces in order.
    pub sequential: bool,
    /// Files fetched before all others, in this order.
    pub high_priority: Vec<usize>,
    /// Files fetched before anything else.
    pub max_priority: Vec<usize>,
    /// Files the user renamed (index → path inside the folder).
    pub renamed: HashMap<usize, PathBuf>,
    /// Files to take from torrents in the list (BEP 38, from [`Session::find_reusable`]),
    /// put in place before the first check.
    pub reuse: Vec<ReuseFile>,
    /// What a torrent saved in an earlier run brings back.
    pub restored: Option<Restored>,
}

/// What a saved torrent brings back besides its [`AddOptions`].
pub struct Restored {
    /// Its place in the list.
    pub id: TorrentId,
    /// Its whole tracker list, the user's changes included, in place of the torrent's own.
    pub trackers: Option<Vec<String>>,
    /// Its whole list of web seeds, in place of the torrent's own.
    pub web_seeds: Option<Vec<WebSeed>>,
    /// Files that came from another torrent: index → that torrent's name.
    pub reused: HashMap<usize, String>,
}

/// What adding did.
pub enum Added {
    New(TorrentHandle),
    /// The torrent was in the list already (it is left as it was).
    AlreadyListed(TorrentHandle),
}

impl Added {
    pub fn torrent(self) -> TorrentHandle {
        match self {
            Self::New(t) | Self::AlreadyListed(t) => t,
        }
    }
}

/// A torrent's metadata, fetched without adding it.
pub struct Preview {
    pub info_hash: Id20,
    pub info: TorrentInfo,
    /// A whole .torrent file (made up for a magnet link, with its trackers and web seeds).
    pub torrent_bytes: Bytes,
}

/// What a source says about the torrent before its files are known.
struct Found {
    /// The info hash on the wire (a v2-only magnet link's cut to 20 bytes).
    info_hash: Id20,
    /// A v2-only magnet link's whole v2 info hash, which its metadata is checked against.
    info_hash_v2: Option<Id32>,
    /// `None` for a magnet link until peers send it.
    metadata: Option<TorrentMetadata>,
    trackers: Vec<url::Url>,
    web_seeds: Vec<WebSeed>,
    /// A magnet link's `dn`.
    name: Option<String>,
    /// A magnet link's `so`.
    only_files: Option<Vec<usize>>,
}

/// A 40 character hex string is a v1 info hash. The length alone would also take links
/// that happen to be 40 characters long (https://example.com/dl/12345678.torrent).
fn is_bare_info_hash(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn parse_urls<S: AsRef<str>>(urls: impl IntoIterator<Item = S>) -> Vec<url::Url> {
    let mut seen = HashSet::new();
    urls.into_iter()
        .filter_map(|u| url::Url::parse(u.as_ref()).ok())
        .filter(|u| seen.insert(u.clone()))
        .collect()
}

impl Found {
    async fn of(from: AddFrom, http: &reqwest::Client) -> anyhow::Result<Self> {
        let read = |bytes: Bytes| {
            let file = crate::meta::torrent_from_bytes(&bytes).context("error decoding torrent")?;
            anyhow::Ok((file, bytes))
        };
        let (file, bytes) = match from {
            AddFrom::Link(link) if link.starts_with("magnet:") || is_bare_info_hash(&link) => {
                let magnet = Magnet::parse(&link).context("not a valid magnet link")?;
                return Ok(Self {
                    info_hash: magnet.info_hash(),
                    info_hash_v2: magnet.as_id32().filter(|_| magnet.as_id20().is_none()),
                    metadata: None,
                    web_seeds: crate::webseed::collect::<&[u8]>(&[], &[], &magnet.web_seeds),
                    only_files: magnet.get_select_only(),
                    trackers: parse_urls(magnet.trackers.iter().take(MAX_TRACKERS)),
                    name: magnet.name,
                });
            }
            AddFrom::Link(link) if link.starts_with("http://") || link.starts_with("https://") => {
                read(download(http, &link).await?)?
            }
            AddFrom::Link(link) => {
                bail!("unsupported link {link:?}: magnet, http and https links work")
            }
            AddFrom::File(bytes) => read(bytes)?,
            AddFrom::Read(file, bytes) => (*file, bytes),
        };
        Ok(Self {
            info_hash: file.info_hash,
            info_hash_v2: None,
            trackers: parse_urls(
                file.trackers
                    .iter()
                    .filter_map(|t| std::str::from_utf8(t).ok())
                    .take(MAX_TRACKERS),
            ),
            web_seeds: crate::webseed::collect(&file.url_list, &file.httpseeds, &[]),
            metadata: Some(TorrentMetadata::new(file.info, bytes)?),
            name: None,
            only_files: None,
        })
    }
}

/// A hybrid torrent's v2 info hash, cut to 20 bytes as the wire, trackers and the DHT use it.
fn hybrid_v2_hash(info: &TorrentInfo) -> Option<Id20> {
    info.is_v1()
        .then(|| info.info_hash_v2())
        .flatten()
        .map(|h| h.truncate())
}

async fn download(http: &reqwest::Client, url: &str) -> anyhow::Result<Bytes> {
    use crate::net::fetch;

    let at = url::Url::parse(url).context("not a web address")?;
    let response = fetch::get(http, fetch::Origin::User, &at, at.clone(), |r| r)
        .await
        .context("error downloading the torrent")?;
    if !response.status().is_success() {
        bail!("GET {url} returned {}", response.status())
    }
    fetch::read(response, MAX_TORRENT_FILE)
        .await
        .map(Bytes::from)
        .with_context(|| format!("error reading the torrent from {url}"))
}

/// A .torrent file around an info dictionary from peers: its trackers in one tier, and its
/// web seeds, so the saved torrent keeps them.
fn torrent_file(
    info: &[u8],
    trackers: &[url::Url],
    web_seeds: &[WebSeed],
) -> anyhow::Result<Bytes> {
    let mut w = Vec::with_capacity(info.len() + 128);
    w.dict()?;
    w.key("announce")?;
    w.bytes(trackers.first().map_or("", |s| s.as_str()).as_bytes())?;
    w.key("announce-list")?;
    w.list()?;
    w.list()?;
    for t in trackers {
        w.bytes(t.as_str().as_bytes())?;
    }
    w.end()?;
    w.end()?;
    w.key("info")?;
    w.raw(info)?;
    // Keys in order: "url-list" comes after "info".
    let files: Vec<&str> = web_seeds
        .iter()
        .filter(|s| s.kind == WebSeedKind::Files)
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

/// The folder a torrent of several files gets inside the session's folder: its name, else
/// the magnet link's, else the name of its biggest file. `None` for a single file.
pub(super) fn own_folder(
    info: &TorrentInfo,
    magnet_name: Option<&str>,
) -> anyhow::Result<Option<PathBuf>> {
    // Padding doesn't count: a one-file v2 torrent has padding after its file, and still
    // goes straight into the download folder, as other clients put it.
    let files = || info.iter_file_details().filter(|f| !f.attrs().padding);
    if files().nth(1).is_none() {
        return Ok(None);
    }
    let named = info
        .name()
        .filter(|n| !n.is_empty())
        .map(|n| n.into_owned())
        .or(magnet_name.map(str::to_owned));
    let folder = match named {
        Some(name) => name,
        None => {
            let biggest = files().max_by_key(|f| f.len).expect("two or more");
            let biggest = biggest.filename.to_pathbuf();
            let stem = biggest.file_stem().context("a file without a name")?;
            stem.to_string_lossy().into_owned()
        }
    };
    Ok(Some(PathBuf::from(&*disk_name(&folder))))
}

fn check_only_files(info: &TorrentInfo, only: &Option<Vec<usize>>) -> anyhow::Result<()> {
    let count = info.iter_file_lengths().count();
    if let Some(bad) = only.iter().flatten().find(|&&i| i >= count) {
        bail!("file {bad} is out of range");
    }
    Ok(())
}

/// What a metadata fetch from peers brought.
struct Fetched {
    metadata: TorrentMetadata,
    /// The peer stream, carrying on, with the peers seen during the fetch in front.
    peers: PeerStream,
    /// Peers that connected to us during the fetch, for the torrent to take over.
    held: Vec<HeldPeer>,
}

impl Session {
    /// Adds a torrent to the list and starts it (or only checks it, when paused).
    pub fn add(
        self: &Arc<Self>,
        from: AddFrom,
        opts: AddOptions,
    ) -> BoxFuture<'_, anyhow::Result<Added>> {
        async move {
            let mut found = Found::of(from, &self.http).await?;
            if let Some(restored) = &opts.restored {
                if let Some(trackers) = &restored.trackers {
                    found.trackers = parse_urls(trackers);
                }
                if let Some(seeds) = &restored.web_seeds {
                    found.web_seeds = seeds.clone();
                }
            } else {
                for t in parse_urls(&opts.trackers) {
                    if !found.trackers.contains(&t) {
                        found.trackers.push(t);
                    }
                }
            }
            self.add_found(found, opts).await
        }
        .instrument(debug_span!(parent: None, "add_torrent"))
        .boxed()
    }

    /// Fetches a torrent's metadata (from peers for a magnet link) without adding it.
    pub async fn preview(
        self: &Arc<Self>,
        from: AddFrom,
        peers: Vec<SocketAddr>,
    ) -> anyhow::Result<Preview> {
        let found = Found::of(from, &self.http).await?;
        let metadata = match found.metadata {
            Some(m) => m,
            None => {
                let kept = self.new_kept(LimitsConfig::default());
                let peer_stream = self
                    .peer_stream(PeerSources {
                        info_hash: found.info_hash,
                        info_hash_v2: None,
                        trackers: found.trackers.clone(),
                        announce: false,
                        given: peers,
                        private: false,
                        kept,
                    })
                    .context("no way to find peers (no DHT, no trackers, no peers given)")?;
                self.fetch_metadata(
                    found.info_hash,
                    found.info_hash_v2,
                    peer_stream,
                    &found.trackers,
                    &found.web_seeds,
                )
                .await?
                .metadata
            }
        };
        Ok(Preview {
            info_hash: found.info_hash,
            info: metadata.info,
            torrent_bytes: metadata.torrent_bytes,
        })
    }

    fn new_kept(&self, limits: LimitsConfig) -> Arc<Kept> {
        Arc::new(Kept::new(
            self.traffic_factory.create(limits),
            self.picker.clone(),
            self.choker.clone(),
            self.wire.clone(),
        ))
    }

    async fn add_found(
        self: &Arc<Self>,
        found: Found,
        mut opts: AddOptions,
    ) -> anyhow::Result<Added> {
        let Found {
            info_hash,
            info_hash_v2,
            metadata,
            trackers,
            web_seeds,
            name,
            only_files: magnet_only_files,
        } = found;
        if let Some(t) = self.find(info_hash) {
            return Ok(Added::AlreadyListed(t));
        }
        let only_files = opts.only_files.take().or(magnet_only_files);
        let restored = opts.restored.take();
        // The saved .torrent file a restored torrent came from.
        let saved_file = (metadata.as_ref())
            .filter(|_| restored.is_some())
            .map(|m| m.torrent_bytes.clone());

        let kept = self.new_kept(opts.limits);
        kept.sequential.store(opts.sequential, Ordering::Relaxed);
        *kept.high_priority_files.lock() = std::mem::take(&mut opts.high_priority);
        *kept.max_priority_files.lock() = std::mem::take(&mut opts.max_priority);
        *kept.renamed.lock() = std::mem::take(&mut opts.renamed);
        if let Some(r) = &restored {
            *kept.reused.lock() = r.reused.clone();
        }

        let private = metadata.as_ref().is_some_and(|m| m.info.private());
        let hybrid_v2 = metadata.as_ref().and_then(|m| hybrid_v2_hash(&m.info));
        let sources = || PeerSources {
            info_hash,
            info_hash_v2: hybrid_v2,
            trackers: trackers.clone(),
            announce: !opts.paused,
            given: opts.peers.clone(),
            private,
            kept: kept.clone(),
        };
        let (metadata, peers, held) = match metadata {
            Some(m) => {
                let peers = if opts.paused {
                    None
                } else {
                    self.peer_stream(sources())
                };
                (m, peers, Vec::new())
            }
            None => {
                kept.from_magnet.store(true, Ordering::Relaxed);
                let peers = self
                    .peer_stream(sources())
                    .context("no way to find peers (no DHT, no trackers, no peers given)")?;
                let fetched = self
                    .fetch_metadata(info_hash, info_hash_v2, peers, &trackers, &web_seeds)
                    .await?;
                (fetched.metadata, Some(fetched.peers), fetched.held)
            }
        };
        // A hybrid torrent found by its v2 info hash alone goes on by its v1 one, which every
        // peer knows.
        let info_hash = metadata.info.info_hash();
        // A v2-only torrent checks its pieces against its piece layers: they come first.
        let (metadata, peers) = if metadata.info.has_all_piece_layers() {
            (metadata, peers)
        } else {
            let peers = match peers {
                Some(p) => p,
                None => self
                    .peer_stream(sources())
                    .context("no way to find peers (no DHT, no trackers, no peers given)")?,
            };
            let (metadata, peers) = self.fetch_layers(info_hash, peers, metadata).await?;
            (metadata, Some(peers))
        };
        trace!(info = ?metadata.info, "torrent metadata");
        check_only_files(&metadata.info, &only_files)?;

        let folder = match opts.folder.take() {
            Some(f) => f,
            None => self
                .download_folder
                .join(own_folder(&metadata.info, name.as_deref())?.unwrap_or_default()),
        };
        let storage = opts
            .storage
            .take()
            .unwrap_or_else(|| self.storage.clone_box());
        let id = match (&restored, &self.store) {
            (Some(r), _) => r.id,
            (None, Some(store)) => store.next_id().await?,
            (None, None) => self.next_id.fetch_add(1, Ordering::Relaxed),
        };

        let _slot = self.blocking.slots().acquire_owned().await?;
        let listed = |list: &HashMap<TorrentId, TorrentHandle>| {
            list.iter()
                .find(|(lid, t)| t.info_hash() == info_hash || **lid == id)
                .map(|(_, t)| t.clone())
        };
        if let Some(t) = listed(&self.torrents.read()) {
            return Ok(Added::AlreadyListed(t));
        }

        let mut metadata = metadata;
        metadata.info.set_check_both(self.check_both_hashes);
        let metadata = Arc::new(metadata);
        let info_hash_v2 = hybrid_v2_hash(&metadata.info);
        let shared = Arc::new(TorrentShared {
            id,
            info_hash_v2,
            span: debug_span!(parent: None, "torrent", id),
            info_hash,
            trackers: RwLock::new(trackers.into_iter().collect()),
            web_seeds: RwLock::new(web_seeds.into_iter().map(WebSeedEntry::new).collect()),
            kept,
            blocking: self.blocking.clone(),
            peer_id: self.peer_id,
            storage_factory: storage,
            options: TorrentOptions {
                allow_overwrite: opts.overwrite,
                initial_peers: opts.peers,
                peer_limit: opts.peer_limit.or(self.peer_limit),
            },
            dialer: self.dialer.clone(),
            session: Arc::downgrade(self),
            magnet_name: name,
            output_folder: RwLock::new(folder),
            client_name_and_version: self.client_name.clone(),
        });
        // Making the files takes a while for a torrent of many thousands (seconds on
        // Windows): done before taking the list's lock, which the window reads every second.
        // One that comes back at start has its files already: its check looks at them.
        let files = self.blocking.now(|| {
            if restored.is_none() {
                return shared.storage_factory.create_and_init(&shared, &metadata);
            }
            let mut files = shared.storage_factory.create(&shared, &metadata)?;
            files.init_later(&shared, &metadata)?;
            Ok(files)
        })?;
        let torrent = {
            let mut list = self.torrents.write();
            if let Some(t) = listed(&list) {
                return Ok(Added::AlreadyListed(t));
            }
            let checking = CheckingTorrent::new(
                shared.clone(),
                metadata.clone(),
                only_files.clone(),
                files,
                CheckKind::Saved,
            );
            checking.set_reuse(std::mem::take(&mut opts.reuse));
            let torrent = Torrent::new(shared, metadata.clone(), checking, opts.paused, only_files);
            list.insert(id, torrent.clone());
            torrent
        };

        // Restored from its saved file: only the list can differ, and the file, megabytes with
        // many pieces, needn't be read and compared.
        let is_saved = (saved_file.as_ref())
            .is_some_and(|b| b.as_ptr_range() == metadata.torrent_bytes.as_ptr_range());
        if let Some(store) = &self.store
            && let saved = SavedTorrent::of(&torrent)
            && let Err(e) = match is_saved {
                true => store.update(saved).await,
                false => store.store(saved).await,
            }
        {
            self.torrents.write().remove(&id);
            return Err(e);
        }

        let _in_span = torrent.shared.span.clone().entered();
        torrent
            .start(peers, opts.paused)
            .context("error starting torrent")?;
        if !held.is_empty() && !opts.paused {
            self.hand_over(&torrent, held);
        }
        if let Some(name) = metadata.info.name() {
            info!(?name, "added torrent");
        }
        Ok(Added::New(torrent))
    }

    /// Gets a magnet link's metadata from peers. Peers that connect to us for the torrent
    /// meanwhile go to the fetch too.
    async fn fetch_metadata(
        self: &Arc<Self>,
        info_hash: Id20,
        info_hash_v2: Option<Id32>,
        peers: PeerStream,
        trackers: &[url::Url],
        web_seeds: &[WebSeed],
    ) -> anyhow::Result<Fetched> {
        let (incoming_tx, incoming) = tokio::sync::mpsc::unbounded_channel();
        let _routed = RoutedHere::new(self, info_hash, incoming_tx);
        let fetched = self
            .metadata
            .fetch(MetadataFetch {
                info_hash,
                info_hash_v2,
                peer_id: self.peer_id,
                peers,
                peer_opts: Default::default(),
                wire: self.wire.clone(),
                connect: self.dialer.clone(),
                client_name: self.client_name.clone(),
                incoming,
            })
            .await;
        let MetadataFetched::Found {
            info_bytes,
            peers,
            seen,
            held,
        } = fetched
        else {
            bail!("no peer had the torrent's metadata, and there are no more peers to ask")
        };
        let torrent = torrent_file(&info_bytes, trackers, web_seeds)?;
        let info = TorrentInfo::from_bytes(info_bytes)
            .context("error decoding the metadata from peers")?;
        Ok(Fetched {
            metadata: TorrentMetadata::new(info, torrent)?,
            peers: futures::stream::select(peers, futures::stream::iter(seen)).boxed(),
            held,
        })
    }

    /// Gets the piece layers a v2 torrent lacks from peers, and puts them in its .torrent
    /// file (so it has them when restored).
    async fn fetch_layers(
        self: &Arc<Self>,
        info_hash: Id20,
        peers: PeerStream,
        metadata: TorrentMetadata,
    ) -> anyhow::Result<(TorrentMetadata, PeerStream)> {
        let want = crate::meta::LayersWanted::of(&metadata.info);
        debug!(bytes = want.bytes(), "getting the piece layers from peers");
        let fetched = crate::exchange::layers::fetch(crate::exchange::layers::LayersFetch {
            info_hash,
            peer_id: self.peer_id,
            peers,
            wire: self.wire.clone(),
            connect: self.dialer.clone(),
            client_name: self.client_name.clone(),
            want,
        })
        .await?;
        let TorrentMetadata {
            info,
            torrent_bytes,
            ..
        } = metadata;
        let torrent = crate::meta::with_piece_layers(&torrent_bytes, &fetched.layers)?;
        let metadata = TorrentMetadata::new(info, torrent)?;
        if !metadata.info.has_all_piece_layers() {
            bail!("the piece layers from peers don't match the torrent");
        }
        let peers = futures::stream::select(fetched.peers, futures::stream::iter(fetched.seen));
        Ok((metadata, peers.boxed()))
    }

    /// Makes a .torrent file of `path`, then adds it to seed what is there.
    pub async fn create_and_seed(
        self: &Arc<Self>,
        path: &Path,
        opts: CreateTorrentOptions<'_>,
    ) -> anyhow::Result<(CreateTorrentResult, TorrentHandle)> {
        if !path.exists() {
            bail!("{} doesn't exist", path.display());
        }
        let made = crate::meta::create_torrent(path, opts, &self.blocking).await?;
        let added = self
            .add(
                AddFrom::File(made.as_bytes()?),
                AddOptions {
                    overwrite: true,
                    folder: Some(made.output_folder.clone()),
                    ..Default::default()
                },
            )
            .await?;
        Ok((made, added.torrent()))
    }

    /// Gives the torrent the peers that connected to us while its metadata was fetched,
    /// once it is live (after its files are checked).
    fn hand_over(&self, torrent: &TorrentHandle, held: Vec<HeldPeer>) {
        /// Longer than a new torrent's check takes; the peers give up on a silent
        /// connection after a couple of minutes.
        const WAIT: Duration = Duration::from_secs(60);
        let torrent = torrent.clone();
        crate::tasks::spawn_until(
            debug_span!(parent: torrent.shared.span.clone(), "hand_over_held_peers"),
            "hand_over_held_peers",
            self.cancel.child_token(),
            async move {
                let Some(live) = torrent.live_wait_initializing(WAIT).await else {
                    debug!(
                        count = held.len(),
                        "torrent not live, letting held peers go"
                    );
                    return Ok::<_, anyhow::Error>(());
                };
                debug!(count = held.len(), "taking over held peers");
                for peer in held {
                    let addr = peer.addr;
                    if let Err(e) = live.add_held_peer(peer) {
                        debug!(?addr, "not taking held peer: {e:#}");
                    }
                }
                Ok(())
            },
        );
    }
}

/// Peers that connect for an info hash go to its metadata fetch while this lives.
struct RoutedHere<'a> {
    session: &'a Session,
    info_hash: Id20,
    tx: tokio::sync::mpsc::UnboundedSender<IncomingPeer>,
}

impl<'a> RoutedHere<'a> {
    fn new(
        session: &'a Session,
        info_hash: Id20,
        tx: tokio::sync::mpsc::UnboundedSender<IncomingPeer>,
    ) -> Self {
        session.fetching.lock().insert(info_hash, tx.clone());
        Self {
            session,
            info_hash,
            tx,
        }
    }
}

impl Drop for RoutedHere<'_> {
    fn drop(&mut self) {
        let mut fetching = self.session.fetching.lock();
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
    use super::*;

    #[test]
    fn bare_info_hashes() {
        assert!(is_bare_info_hash(
            "08ada5a7a6183aae1e09d831df6748d566095a10"
        ));
        assert!(is_bare_info_hash(
            "08ADA5A7A6183AAE1E09D831DF6748D566095A10"
        ));
        // 40 characters, but a link.
        assert!(!is_bare_info_hash(
            "https://example.com/dl/123456780.torrent"
        ));
        assert!(!is_bare_info_hash(
            "08ada5a7a6183aae1e09d831df6748d566095a1"
        ));
    }

    #[test]
    fn trackers_parse_once_in_order() {
        let got = parse_urls([
            "udp://b.example:80",
            "not a url",
            "http://a.example/a",
            "udp://b.example:80",
        ]);
        let got: Vec<&str> = got.iter().map(|u| u.as_str()).collect();
        assert_eq!(got, ["udp://b.example:80", "http://a.example/a"]);
    }

    #[test]
    fn the_folder_is_always_inside_the_save_folder() {
        let info = |name: &str| {
            let mut i = format!(
                "d5:filesld6:lengthi5e4:pathl5:a.bineed6:lengthi5e4:pathl5:b.bineee4:name{}:{name}12:piece lengthi32768e6:pieces20:",
                name.len()
            )
            .into_bytes();
            i.extend([0; 20]);
            i.push(b'e');
            TorrentInfo::from_bytes(i.into()).unwrap()
        };
        for name in ["../../Startup", "/etc/cron.d", "..", "."] {
            let f = own_folder(&info(name), None).unwrap().unwrap();
            let parts: Vec<_> = f.components().collect();
            assert!(
                matches!(parts[..], [std::path::Component::Normal(_)]),
                "{name}: {f:?}"
            );
        }
        let f = own_folder(&info("Starfall"), None).unwrap().unwrap();
        assert_eq!(f, PathBuf::from("Starfall"));
    }

    #[test]
    fn made_up_torrent_file_keeps_trackers_and_web_seeds() {
        let info = b"d4:name7:Starfalle";
        let trackers = parse_urls(["http://t.example/announce"]);
        let seeds =
            crate::webseed::collect::<&[u8]>(&[], &[], &["http://s.example/files/".to_owned()]);
        let file = torrent_file(info, &trackers, &seeds).unwrap();
        let text = String::from_utf8_lossy(&file);
        assert!(text.contains("8:announce25:http://t.example/announce"));
        assert!(text.contains("4:infod4:name7:Starfalle"));
        assert!(text.contains("8:url-listl23:http://s.example/files/e"));
    }

    #[test]
    fn a_one_file_v2_torrent_goes_straight_into_the_folder() {
        for (name, raw) in [
            (
                "v2",
                &include_bytes!("../meta/testdata/libtorrent-v2single.torrent")[..],
            ),
            (
                "hybrid",
                &include_bytes!("../meta/testdata/libtorrent-hybridsingle.torrent")[..],
            ),
        ] {
            let t = crate::meta::torrent_from_bytes(&bytes::Bytes::from_static(raw)).unwrap();
            assert_eq!(own_folder(&t.info, None).unwrap(), None, "{name}");
        }
        let t = crate::meta::torrent_from_bytes(&bytes::Bytes::from_static(include_bytes!(
            "../meta/testdata/libtorrent-v2.torrent"
        )))
        .unwrap();
        assert!(own_folder(&t.info, None).unwrap().is_some());
    }

    #[tokio::test]
    async fn a_torrent_file_that_never_ends_is_given_up() {
        use tokio::io::AsyncWriteExt;
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}/x.torrent", l.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await;
            let junk = vec![b'x'; 1 << 20];
            while s.write_all(&junk).await.is_ok() {}
        });
        let http = crate::net::fetch::client().build().unwrap();
        let e = download(&http, &at).await.unwrap_err();
        assert!(format!("{e:#}").contains("too long"), "{e:#}");
    }
}
