//! Scrapes (BEP 48, BEP 15) for torrents that aren't running: a paused or queued torrent
//! announces to nobody, so its trackers are asked for the swarm's counts instead, every
//! 30 minutes, all of a tracker's torrents in one request where it takes them.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use tracing::debug;
use url::Url;

use super::Session;
use crate::meta::Id20;
use crate::tracker::TrackerReport;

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

type Due = HashMap<Url, Vec<(Id20, Arc<TrackerReport>)>>;

impl Session {
    /// Scrapes the trackers of torrents that aren't running, until the session stops.
    pub(crate) async fn task_scrape(self: Arc<Self>) -> anyhow::Result<()> {
        if self.disable_trackers {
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
                let report = &t.shared().membrane.tracker_report;
                for url in t.shared().trackers.read().iter() {
                    let fresh = report
                        .scraped_at(url.as_str())
                        .is_some_and(|at| at.elapsed() < FRESH);
                    if fresh || failed.contains_key(url) {
                        continue;
                    }
                    due.entry(url.clone())
                        .or_default()
                        .push((t.info_hash(), report.clone()));
                }
            }
            due
        })
    }

    /// Scrapes each tracker and files the counts; returns the trackers that failed.
    async fn scrape(&self, due: Due) -> Vec<Url> {
        futures::stream::iter(due)
            .map(|(url, torrents)| async move {
                let hashes = torrents.iter().map(|(h, _)| *h).collect();
                let r = tokio::time::timeout(
                    TIMEOUT,
                    self.membrane_trackers.scrape(url.clone(), hashes),
                )
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("timed out")));
                match r {
                    Ok(counts) => {
                        for (hash, c) in counts {
                            for (_, report) in torrents.iter().filter(|(h, _)| *h == hash) {
                                report.scraped(url.as_str(), c);
                            }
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
