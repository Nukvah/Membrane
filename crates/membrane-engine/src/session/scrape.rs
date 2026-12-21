//! Scrapes for torrents that aren't running: a paused or queued torrent announces to
//! nobody, so its trackers (BEP 48, BEP 15) and the DHT (BEP 33) are asked for the swarm's
//! counts instead, every 30 minutes, all of a tracker's torrents in one request where it
//! takes them. A hybrid torrent is asked for under both info hashes, and the larger counts
//! kept: peers that announce under both are in both.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use tracing::debug;
use url::Url;

use super::Session;
use crate::meta::Id20;
use crate::tracker::{ScrapeCounts, TrackerReport};

/// The first scrape waits for the saved torrents to come back.
const FIRST: Duration = Duration::from_secs(30);
/// How often torrents due a scrape are looked for.
const LOOK: Duration = Duration::from_secs(60);
/// A tracker's counts are asked again after this long, and one that failed is left alone
/// this long.
const FRESH: Duration = Duration::from_secs(30 * 60);
/// One tracker's scrape may take this long.
const TIMEOUT: Duration = Duration::from_secs(60);
/// Trackers scraped at once.
const AT_ONCE: usize = 8;
/// DHT scrapes at once (each is a lookup of a few dozen queries).
const DHT_AT_ONCE: usize = 4;
/// One DHT scrape may take this long.
const DHT_TIMEOUT: Duration = Duration::from_secs(30);

type Due = HashMap<Url, Vec<(Id20, Arc<TrackerReport>)>>;

impl Session {
    /// Scrapes the trackers of torrents that aren't running, until the session stops.
    pub(crate) async fn scrape_loop(self: Arc<Self>) -> anyhow::Result<()> {
        if !self.announce_to_trackers {
            return Ok(());
        }
        tokio::time::sleep(FIRST).await;
        let mut failed: HashMap<Url, Instant> = HashMap::new();
        loop {
            failed.retain(|_, at| at.elapsed() < FRESH);
            let due = self.due_for_scrape(&failed);
            for url in self.scrape(due).await {
                failed.insert(url, Instant::now());
            }
            self.scrape_dht().await;
            tokio::time::sleep(LOOK).await;
        }
    }

    /// The torrents that aren't running and whose counts are older than [`FRESH`], by
    /// tracker. Trackers that failed lately are left out.
    fn due_for_scrape(&self, failed: &HashMap<Url, Instant>) -> Due {
        self.with_torrents(|torrents| {
            let mut due = Due::new();
            for (_, t) in torrents {
                if t.live().is_some() {
                    continue;
                }
                let report = &t.shared().kept.tracker_report;
                for url in t.shared().trackers.read().iter() {
                    let fresh = report
                        .scraped_at(url.as_str())
                        .is_some_and(|at| at.elapsed() < FRESH);
                    if fresh || failed.contains_key(url) {
                        continue;
                    }
                    let hashes = std::iter::once(t.info_hash()).chain(t.shared().info_hash_v2);
                    let entry = due.entry(url.clone()).or_default();
                    entry.extend(hashes.map(|h| (h, report.clone())));
                }
            }
            due
        })
    }

    /// Asks the DHT for the swarm of each public torrent that isn't running and wasn't
    /// scraped in the last [`FRESH`]. A torrent the DHT knows nothing of is asked again after
    /// [`FRESH`] too (its time is kept, its counts cleared).
    async fn scrape_dht(&self) {
        let Some(dht) = &self.dht else {
            return;
        };
        let due: Vec<crate::torrent::TorrentHandle> = self.with_torrents(|torrents| {
            torrents
                .filter(|(_, t)| t.live().is_none())
                .filter(|(_, t)| !t.with_metadata(|m| m.info.private()).unwrap_or(false))
                .filter(|(_, t)| {
                    t.shared()
                        .kept
                        .dht_scrape
                        .lock()
                        .is_none_or(|(_, at)| at.elapsed() >= FRESH)
                })
                .map(|(_, t)| t.clone())
                .collect()
        });
        futures::stream::iter(due)
            .for_each_concurrent(DHT_AT_ONCE, |t| async move {
                let ask = |h| async move {
                    tokio::time::timeout(DHT_TIMEOUT, dht.scrape(h))
                        .await
                        .ok()
                        .flatten()
                };
                let mut got = ask(t.info_hash()).await;
                if let Some(v2) = t.shared().info_hash_v2
                    && let Some(b) = ask(v2).await
                {
                    got = Some(match got {
                        Some(a) => crate::dht::DhtScrape {
                            seeds: a.seeds.max(b.seeds),
                            peers: a.peers.max(b.peers),
                        },
                        None => b,
                    });
                }
                debug!(info_hash = ?t.info_hash(), ?got, "DHT scrape");
                let mut slot = t.shared().kept.dht_scrape.lock();
                // Nothing this time: the old counts stay, timed now, so it waits its turn.
                let old = slot.take().and_then(|(c, _)| c);
                *slot = Some((got.or(old), Instant::now()));
            })
            .await;
    }

    /// Scrapes each tracker and files the counts; returns the trackers that failed.
    async fn scrape(&self, due: Due) -> Vec<Url> {
        futures::stream::iter(due)
            .map(|(url, torrents)| async move {
                let hashes = torrents.iter().map(|(h, _)| *h).collect();
                let r = tokio::time::timeout(TIMEOUT, self.trackers.scrape(url.clone(), hashes))
                    .await
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("timed out")));
                match r {
                    Ok(counts) => {
                        // One torrent's counts under both of a hybrid's hashes: the larger.
                        let mut by_report: Vec<(&Arc<TrackerReport>, ScrapeCounts)> = Vec::new();
                        for (hash, c) in counts {
                            for (_, report) in torrents.iter().filter(|(h, _)| *h == hash) {
                                match by_report.iter_mut().find(|(r, _)| Arc::ptr_eq(r, report)) {
                                    Some((_, m)) => {
                                        m.seeders = m.seeders.max(c.seeders);
                                        m.completed = m.completed.max(c.completed);
                                        m.leechers = m.leechers.max(c.leechers);
                                    }
                                    None => by_report.push((report, c)),
                                }
                            }
                        }
                        for (report, c) in by_report {
                            report.scraped(url.as_str(), c);
                        }
                        None
                    }
                    Err(e) => {
                        debug!(tracker = %url, "scrape failed: {e:#}");
                        Some(url)
                    }
                }
            })
            .buffer_unordered(AT_ONCE)
            .filter_map(|failed| async move { failed })
            .collect()
            .await
    }
}
