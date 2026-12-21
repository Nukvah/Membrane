//! Where a torrent finds peers: the DHT, local discovery, its trackers and the peers it
//! was given, merged into one stream. A hybrid torrent asks the DHT and its trackers under
//! both info hashes (BEP 52).

use std::{collections::HashSet, net::SocketAddr, sync::Arc};

use futures::{StreamExt, stream::BoxStream};
use tracing::{trace, warn};

use crate::meta::Id20;
use crate::torrent::info::{Kept, PeerSource};
use crate::torrent::{PeerStream, Torrent, TorrentStatsState};
use crate::tracker::{TorrentStatsProvider, TrackerStart, TrackerStats, TrackerStatsState};

use super::Session;

/// The port announced when we don't listen: some trackers refuse port 0.
const NO_PORT: u16 = 4240;

/// A torrent's numbers as trackers and the DHT are told them, looked up in the session
/// on each announce.
pub(super) struct StatsOf {
    pub info_hash: Id20,
    pub session: Arc<Session>,
}

impl TorrentStatsProvider for StatsOf {
    fn get(&self) -> TrackerStats {
        let Some(torrent) = self.session.find(self.info_hash) else {
            trace!(info_hash = ?self.info_hash, "torrent gone, announcing empty stats");
            return Default::default();
        };
        let stats = torrent.stats();
        TrackerStats {
            downloaded_bytes: stats.progress_bytes,
            total_bytes: stats.total_bytes,
            uploaded_bytes: stats.uploaded_bytes,
            torrent_state: match stats.state {
                TorrentStatsState::Initializing { .. } => TrackerStatsState::Initializing,
                TorrentStatsState::Live => TrackerStatsState::Live,
                TorrentStatsState::Paused => TrackerStatsState::Paused,
                TorrentStatsState::Error => TrackerStatsState::None,
            },
        }
    }
}

/// What [`Session::peer_stream`] needs to know of a torrent.
pub(super) struct PeerSources {
    pub info_hash: Id20,
    /// A hybrid's v2 info hash cut to 20 bytes.
    pub info_hash_v2: Option<Id20>,
    pub trackers: Vec<url::Url>,
    /// Tell trackers, the DHT and local discovery our port (we take connections for it).
    pub announce: bool,
    /// Peers handed in.
    pub given: Vec<SocketAddr>,
    /// A private torrent asks only its tracker.
    pub private: bool,
    pub kept: Arc<Kept>,
}

impl Session {
    /// A stream of peers for a listed torrent.
    pub(crate) fn peers_for(self: &Arc<Self>, t: &Torrent, announce: bool) -> Option<PeerStream> {
        self.peer_stream(PeerSources {
            info_hash: t.info_hash(),
            info_hash_v2: t.shared().info_hash_v2,
            trackers: t.shared().trackers.read().iter().cloned().collect(),
            announce,
            given: t.shared().options.initial_peers.clone(),
            private: t.with_metadata(|m| m.info.private()).unwrap_or(false),
            kept: t.shared().kept.clone(),
        })
    }

    /// The tracker announces for `trackers` of a torrent. `None` when it has none.
    pub(super) fn announce_to(
        self: &Arc<Self>,
        info_hash: Id20,
        info_hash_v2: Option<Id20>,
        trackers: HashSet<url::Url>,
        kept: &Kept,
    ) -> Option<PeerStream> {
        if !self.announce_to_trackers {
            return None;
        }
        self.trackers.start(TrackerStart {
            info_hash,
            info_hash_v2,
            peer_id: self.peer_id,
            trackers,
            stats: Box::new(StatsOf {
                info_hash,
                session: self.clone(),
            }),
            force_interval: None,
            announce_port: self.announce_port.unwrap_or(NO_PORT),
            report: kept.tracker_report.clone(),
        })
    }

    /// All of a torrent's peer sources as one stream. Each address comes out stamped with
    /// its source in `kept`, for the peer table. `None` when there is no source at all.
    pub(super) fn peer_stream(self: &Arc<Self>, of: PeerSources) -> Option<PeerStream> {
        let PeerSources {
            info_hash,
            info_hash_v2,
            mut trackers,
            announce,
            given,
            private,
            kept,
        } = of;
        let port = announce.then_some(self.announce_port).flatten();
        let mut sources: Vec<(PeerSource, BoxStream<'static, SocketAddr>)> = Vec::new();

        if !private {
            if let Some(dht) = &self.dht {
                // Announces say whether we seed (BEP 33), so DHT scrapes count us right.
                let session = Arc::downgrade(self);
                let seed: crate::dht::IsSeed = Arc::new(move || {
                    session.upgrade().is_some_and(|session| {
                        let s = StatsOf { info_hash, session }.get();
                        s.torrent_state == TrackerStatsState::Live
                            && s.total_bytes > 0
                            && s.is_completed()
                    })
                });
                for h in std::iter::once(info_hash).chain(info_hash_v2) {
                    sources.push((
                        PeerSource::Dht,
                        dht.get_peers(h, port, Some(seed.clone())).boxed(),
                    ));
                }
            }
            if let Some(lsd) = &self.lsd {
                sources.push((PeerSource::Lsd, lsd.announce(info_hash, port).boxed()));
            }
        }

        if private && trackers.len() > 1 {
            warn!(
                ?info_hash,
                "a private torrent announces to its first tracker only"
            );
            trackers.truncate(1);
        }
        let trackers = trackers.into_iter().collect();
        if let Some(s) = self.announce_to(info_hash, info_hash_v2, trackers, &kept) {
            sources.push((PeerSource::Tracker, s));
        }
        if !given.is_empty() {
            sources.push((PeerSource::Other, futures::stream::iter(given).boxed()));
        }

        if sources.is_empty() {
            return None;
        }
        let stamped = sources.into_iter().map(|(source, s)| {
            let kept = kept.clone();
            s.map(move |addr| {
                kept.stamp(source);
                addr
            })
        });
        Some(futures::stream::select_all(stamped).boxed())
    }
}
