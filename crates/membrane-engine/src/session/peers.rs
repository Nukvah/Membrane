//! Where a torrent finds peers: DHT, trackers, local discovery and given addresses.

use crate::torrent::PeerStream;
use std::{net::SocketAddr, sync::Arc, time::Duration};

use crate::meta::Id20;
use crate::torrent::Torrent;
use crate::tracker::TrackerStart;
use futures::{Stream, StreamExt, stream::BoxStream};
use tracing::{trace, warn};

use super::Session;

pub(super) fn merge_two_optional_streams<T>(
    s1: Option<impl Stream<Item = T> + Unpin + Send + 'static>,
    s2: Option<impl Stream<Item = T> + Unpin + Send + 'static>,
) -> Option<BoxStream<'static, T>> {
    match (s1, s2) {
        (Some(s1), None) => Some(Box::pin(s1)),
        (None, Some(s2)) => Some(Box::pin(s2)),
        (Some(s1), Some(s2)) => Some(Box::pin(futures::stream::select(s1, s2))),
        (None, None) => None,
    }
}

// Adapter from the torrent's stats to what the trackers announce.
pub(super) struct PeerRxTorrentInfo {
    pub(super) info_hash: Id20,
    pub(super) session: Arc<Session>,
}

impl crate::tracker::TorrentStatsProvider for PeerRxTorrentInfo {
    fn get(&self) -> crate::tracker::TrackerStats {
        let mt = self.session.with_torrents(|torrents| {
            for (_, mt) in torrents {
                if mt.info_hash() == self.info_hash {
                    return Some(mt.clone());
                }
            }
            None
        });
        let mt = match mt {
            Some(mt) => mt,
            None => {
                trace!(info_hash=?self.info_hash, "can't find torrent in the session, using default stats");
                return Default::default();
            }
        };
        let stats = mt.stats();

        use crate::torrent::TorrentStatsState as TS;
        use crate::tracker::TrackerStatsState as S;

        crate::tracker::TrackerStats {
            downloaded_bytes: stats.progress_bytes,
            total_bytes: stats.total_bytes,
            uploaded_bytes: stats.uploaded_bytes,
            torrent_state: match stats.state {
                TS::Initializing { .. } => S::Initializing,
                TS::Live => S::Live,
                TS::Paused => S::Paused,
                TS::Error => S::None,
            },
        }
    }
}

/// What [`Session::make_peer_rx`] needs to know about the torrent.
pub(super) struct PeerRxFor {
    pub info_hash: Id20,
    pub trackers: Vec<url::Url>,
    pub announce: bool,
    pub force_tracker_interval: Option<Duration>,
    pub initial_peers: Vec<SocketAddr>,
    pub is_private: bool,
    pub membrane: Arc<crate::torrent::info::MembraneTorrentInfo>,
}

impl Session {
    pub fn make_peer_rx_managed_torrent(
        self: &Arc<Self>,
        t: &Arc<Torrent>,
        announce: bool,
    ) -> Option<PeerStream> {
        let is_private = t.with_metadata(|m| m.info.private()).unwrap_or(false);
        self.make_peer_rx(PeerRxFor {
            info_hash: t.info_hash(),
            trackers: t.shared().trackers.read().iter().cloned().collect(),
            announce,
            force_tracker_interval: t.shared().options.force_tracker_interval,
            initial_peers: t.shared().options.initial_peers.clone(),
            is_private,
            membrane: t.shared().membrane.clone(),
        })
    }

    /// One stream of peers for a torrent from the DHT, local discovery, its trackers and
    /// the peers it was given.
    pub(super) fn make_peer_rx(self: &Arc<Self>, of: PeerRxFor) -> Option<PeerStream> {
        use crate::torrent::info::PeerSource;
        let PeerRxFor {
            info_hash,
            mut trackers,
            announce,
            force_tracker_interval,
            initial_peers,
            is_private,
            membrane,
        } = of;
        // Each source stamps its addresses so the peer table knows where they came from.
        let stamp = |source: PeerSource| {
            let m = membrane.clone();
            move |addr: SocketAddr| {
                m.stamp(source);
                addr
            }
        };
        let dht_rx = if is_private {
            None
        } else {
            self.dht.as_ref().map(|dht| {
                // Announces say whether we seed (BEP 33), so DHT scrapes count us right.
                let session = Arc::downgrade(self);
                let seed: crate::dht::IsSeed = Arc::new(move || {
                    session.upgrade().is_some_and(|s| {
                        let stats = crate::tracker::TorrentStatsProvider::get(&PeerRxTorrentInfo {
                            info_hash,
                            session: s,
                        });
                        stats.torrent_state == crate::tracker::TrackerStatsState::Live
                            && stats.total_bytes > 0
                            && stats.is_completed()
                    })
                });
                dht.get_peers(
                    info_hash,
                    if announce { self.announce_port } else { None },
                    Some(seed),
                )
                .map(stamp(PeerSource::Dht))
            })
        };

        let lsd_rx = if is_private {
            None
        } else {
            self.lsd.as_ref().map(|lsd| {
                lsd.announce(info_hash, if announce { self.announce_port } else { None })
                    .map(stamp(PeerSource::Lsd))
            })
        };

        if self.disable_trackers {
            trackers.clear();
        }

        if is_private && trackers.len() > 1 {
            warn!(
                ?info_hash,
                "private trackers are not fully implemented, so using only the first tracker"
            );
            trackers.truncate(1);
        } else if !self.disable_trackers {
            trackers.extend(self.trackers.iter().cloned());
        }

        let tracker_rx_stats = PeerRxTorrentInfo {
            info_hash,
            session: self.clone(),
        };
        let tracker_rx = self
            .membrane_trackers
            .start(TrackerStart {
                info_hash,
                peer_id: self.peer_id,
                trackers: trackers.into_iter().collect(),
                stats: Box::new(tracker_rx_stats),
                force_interval: force_tracker_interval,
                announce_port: self.announce_port().unwrap_or(4240),
                report: membrane.tracker_report.clone(),
            })
            .map(|s| s.map(stamp(PeerSource::Tracker)));

        let initial_peers_rx = if initial_peers.is_empty() {
            None
        } else {
            Some(futures::stream::iter(initial_peers).map(stamp(PeerSource::Other)))
        };
        merge_two_optional_streams(
            merge_two_optional_streams(
                merge_two_optional_streams(dht_rx, tracker_rx),
                initial_peers_rx,
            ),
            lsd_rx,
        )
    }
}
