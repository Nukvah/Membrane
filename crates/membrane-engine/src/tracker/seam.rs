//! What the session sees of trackers.
//!
//! A [`Trackers`] announces a torrent to its trackers and hands out the peers they return,
//! keeping a [`TrackerReport`] for the Trackers tab. A [`TrackersFactory`] makes it once per
//! session, with the session's HTTP client (and its proxy) and cancellation token.

use std::collections::HashSet;
use std::fmt::Debug;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::meta::Id20;
use futures::stream::BoxStream;
use url::Url;

use futures::future::BoxFuture;

/// What the torrent is doing, for the announce's events.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum TrackerStatsState {
    #[default]
    None,
    Initializing,
    Paused,
    Live,
}

/// The torrent's numbers an announce sends.
#[derive(Debug, Default, Clone, Copy)]
pub struct TrackerStats {
    pub uploaded_bytes: u64,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub torrent_state: TrackerStatsState,
}

impl TrackerStats {
    /// Bytes still to download ("left").
    pub fn left(&self) -> u64 {
        self.total_bytes.saturating_sub(self.downloaded_bytes)
    }

    pub fn is_completed(&self) -> bool {
        self.downloaded_bytes >= self.total_bytes
    }
}

/// The torrent's current numbers, asked before each announce.
pub trait TorrentStatsProvider: Send + Sync {
    fn get(&self) -> TrackerStats;
}

impl TorrentStatsProvider for () {
    fn get(&self) -> TrackerStats {
        Default::default()
    }
}

/// One torrent's announces.
pub struct TrackerStart {
    pub info_hash: Id20,
    /// A hybrid torrent's v2 info hash cut to 20 bytes: each announce goes under it too
    /// (BEP 52), its peers merged, its counts the larger.
    pub info_hash_v2: Option<Id20>,
    pub peer_id: Id20,
    pub trackers: HashSet<Url>,
    pub stats: Box<dyn TorrentStatsProvider>,
    /// Announce this often instead of what the tracker asks.
    pub force_interval: Option<Duration>,
    /// The port peers can reach us on (trackers don't take 0).
    pub announce_port: u16,
    pub report: Arc<TrackerReport>,
}

/// A tracker's counts for one torrent, from a scrape (BEP 48, BEP 15).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ScrapeCounts {
    pub seeders: u32,
    /// Finished downloads it has seen.
    pub completed: u32,
    pub leechers: u32,
}

pub trait Trackers: Send + Sync + Debug {
    /// Starts announcing; the stream yields the peers trackers return and stops the
    /// announces when dropped. None if no tracker is usable.
    fn start(&self, start: TrackerStart) -> Option<BoxStream<'static, SocketAddr>>;

    /// Asks one tracker for the counts of these torrents without announcing (for torrents
    /// that aren't running). The torrents it answered for, with their counts.
    fn scrape(
        &self,
        url: Url,
        hashes: Vec<Id20>,
    ) -> BoxFuture<'static, anyhow::Result<Vec<(Id20, ScrapeCounts)>>> {
        let _ = (url, hashes);
        Box::pin(async { anyhow::bail!("scrape is not supported") })
    }
}

/// What a session gives its trackers.
pub struct TrackerContext {
    /// The session's HTTP client.
    pub http: reqwest::Client,
    pub cancel: tokio_util::sync::CancellationToken,
    /// Where trackers say they see us ("external ip", BEP 24).
    pub public_ips: Arc<PublicIps>,
}

/// Our public addresses as others see us: peers (`yourip`) and trackers (BEP 24). A few are
/// kept, newest last (one may be wrong, and we may have IPv4 and IPv6).
#[derive(Debug, Default)]
pub struct PublicIps(Mutex<Vec<std::net::IpAddr>>);

impl PublicIps {
    pub fn seen(&self, ip: std::net::IpAddr) {
        if !crate::torrent::info::is_public_ip(ip) {
            return;
        }
        let mut mine = self.0.lock().unwrap();
        if let Some(i) = mine.iter().position(|&m| m == ip) {
            mine.remove(i);
        } else if mine.len() >= 4 {
            mine.remove(0);
        }
        mine.push(ip);
    }

    pub fn list(&self) -> Vec<std::net::IpAddr> {
        self.0.lock().unwrap().clone()
    }

    pub fn contains(&self, ip: &std::net::IpAddr) -> bool {
        self.0.lock().unwrap().contains(ip)
    }
}

pub trait TrackersFactory: Send + Sync + Debug {
    fn create(&self, ctx: TrackerContext) -> BoxFuture<'_, anyhow::Result<Arc<dyn Trackers>>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrackerState {
    /// Asking it for the first time.
    Updating,
    /// Last announce worked.
    Working,
    /// Last announce failed; the text says why.
    Error(String),
    /// The torrent is paused, so it isn't being asked.
    Stopped,
}

#[derive(Debug, Clone)]
pub struct TrackerStatus {
    pub url: String,
    pub state: TrackerState,
    /// Seeders and leechers the tracker reported in its last answer.
    pub seeders: Option<u32>,
    pub leechers: Option<u32>,
    /// Peers handed out in the last answer.
    pub peers: u32,
    /// Answers so far, and the interval the last one asked for (for swarm recordings).
    pub answers: u32,
    pub interval: Duration,
    /// When it will be asked again.
    pub next_announce: Option<Instant>,
    /// When the seeders and leechers came from a scrape (the torrent wasn't running).
    pub scraped: Option<Instant>,
}

/// Status of every tracker of one torrent. Shared between the announce tasks and
/// whoever shows it; outlives pauses, so the list keeps its order.
#[derive(Debug, Default)]
pub struct TrackerReport {
    trackers: Mutex<Vec<TrackerStatus>>,
    /// Wakes the announce tasks that wait for their next turn ("Force re-announce").
    kick: tokio::sync::Notify,
    /// Trackers the user removed; their announce tasks end.
    removed: Mutex<HashSet<String>>,
    gone: tokio::sync::Notify,
    /// Trackers asked to announce now on their own (the Trackers page's Announce).
    asked: Mutex<HashSet<String>>,
    ask: tokio::sync::Notify,
}

impl TrackerReport {
    /// Ask every tracker again now instead of at its next turn, also one waiting to retry
    /// after an error.
    pub fn reannounce(&self) {
        self.kick.notify_waiters();
    }

    /// Wait until [`TrackerReport::reannounce`] is called.
    pub async fn kicked(&self) {
        self.kick.notified().await
    }

    /// Ask one tracker again now, like [`TrackerReport::reannounce`].
    pub fn reannounce_one(&self, url: &str) {
        self.asked.lock().unwrap().insert(url.to_owned());
        self.ask.notify_waiters();
    }

    /// Returns once [`TrackerReport::reannounce`] is called, or
    /// [`TrackerReport::reannounce_one`] for `url`.
    pub async fn kicked_for(&self, url: &str) {
        let one = async {
            loop {
                let ask = self.ask.notified();
                tokio::pin!(ask);
                ask.as_mut().enable();
                if self.asked.lock().unwrap().remove(url) {
                    return;
                }
                ask.await;
            }
        };
        tokio::select! {
            _ = self.kicked() => {}
            _ = one => {}
        }
    }

    pub fn snapshot(&self) -> Vec<TrackerStatus> {
        self.trackers.lock().unwrap().clone()
    }

    /// Takes a tracker off the list and ends its announce task, if one runs.
    pub fn remove(&self, url: &str) {
        self.trackers.lock().unwrap().retain(|t| t.url != url);
        self.removed.lock().unwrap().insert(url.to_owned());
        self.gone.notify_waiters();
    }

    /// Returns once [`TrackerReport::remove`] is called for `url`.
    pub async fn removed(&self, url: &str) {
        loop {
            let gone = self.gone.notified();
            tokio::pin!(gone);
            gone.as_mut().enable();
            if self.removed.lock().unwrap().contains(url) {
                return;
            }
            gone.await;
        }
    }

    /// Adds the tracker if it isn't listed yet.
    pub fn register(&self, url: &str, state: TrackerState) {
        self.removed.lock().unwrap().remove(url);
        let mut g = self.trackers.lock().unwrap();
        match g.iter_mut().find(|t| t.url == url) {
            Some(t) => {
                t.state = state;
                t.next_announce = None;
            }
            None => g.push(TrackerStatus {
                url: url.to_owned(),
                state,
                seeders: None,
                leechers: None,
                peers: 0,
                answers: 0,
                interval: Duration::ZERO,
                next_announce: None,
                scraped: None,
            }),
        }
    }

    pub fn update(&self, url: &str, f: impl FnOnce(&mut TrackerStatus)) {
        if let Some(t) = self
            .trackers
            .lock()
            .unwrap()
            .iter_mut()
            .find(|t| t.url == url)
        {
            f(t)
        }
    }

    pub fn ok(&self, url: &str, seeders: u32, leechers: u32, peers: usize, next: Duration) {
        self.update(url, |t| {
            t.state = TrackerState::Working;
            t.seeders = Some(seeders);
            t.leechers = Some(leechers);
            t.peers = u32::try_from(peers).unwrap_or(u32::MAX);
            t.answers = t.answers.wrapping_add(1);
            t.interval = next;
            t.next_announce = Some(Instant::now() + next);
            t.scraped = None;
        })
    }

    /// A scrape's counts, for a torrent that isn't running. Registers the tracker (stopped)
    /// if it isn't listed yet; a tracker the user removed stays off the list.
    pub fn scraped(&self, url: &str, counts: ScrapeCounts) {
        if self.removed.lock().unwrap().contains(url) {
            return;
        }
        if !self.trackers.lock().unwrap().iter().any(|t| t.url == url) {
            self.register(url, TrackerState::Stopped);
        }
        self.update(url, |t| {
            t.seeders = Some(counts.seeders);
            t.leechers = Some(counts.leechers);
            t.scraped = Some(Instant::now());
        })
    }

    /// When this tracker was last scraped, if its counts come from one.
    pub fn scraped_at(&self, url: &str) -> Option<Instant> {
        self.trackers
            .lock()
            .unwrap()
            .iter()
            .find(|t| t.url == url)
            .and_then(|t| t.scraped)
    }

    pub fn failed(&self, url: &str, error: &anyhow::Error, retry_in: Option<Duration>) {
        let text = format!("{error:#}");
        self.update(url, |t| {
            t.state = TrackerState::Error(text);
            t.next_announce = retry_in.map(|d| Instant::now() + d);
        })
    }

    pub fn stop_all(&self, urls: &[String]) {
        let mut g = self.trackers.lock().unwrap();
        for t in g.iter_mut().filter(|t| urls.contains(&t.url)) {
            t.state = TrackerState::Stopped;
            t.next_announce = None;
        }
    }
}

/// Marks the trackers stopped when the announce stream is dropped (torrent paused).
#[derive(Debug)]
pub struct StopOnDrop {
    pub report: std::sync::Arc<TrackerReport>,
    pub urls: Vec<String>,
}

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.report.stop_all(&self.urls);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn removing_a_tracker_ends_its_wait_and_drops_it() {
        let report = Arc::new(TrackerReport::default());
        report.register("udp://a.test:1/announce", TrackerState::Updating);
        report.register("udp://b.test:1/announce", TrackerState::Updating);
        let r = report.clone();
        let waiting = tokio::spawn(async move { r.removed("udp://a.test:1/announce").await });
        tokio::task::yield_now().await;
        report.remove("udp://a.test:1/announce");
        tokio::time::timeout(Duration::from_secs(1), waiting)
            .await
            .expect("the wait ends")
            .unwrap();
        let left: Vec<String> = report.snapshot().into_iter().map(|t| t.url).collect();
        assert_eq!(left, ["udp://b.test:1/announce"]);
        // Added again: no longer counted as removed.
        report.register("udp://a.test:1/announce", TrackerState::Updating);
        assert!(
            !report
                .removed
                .lock()
                .unwrap()
                .contains("udp://a.test:1/announce")
        );
    }

    #[tokio::test]
    async fn announce_one_wakes_only_that_tracker() {
        let report = Arc::new(TrackerReport::default());
        let (r1, r2) = (report.clone(), report.clone());
        let a = tokio::spawn(async move { r1.kicked_for("udp://a.test:1/announce").await });
        let mut b = tokio::spawn(async move { r2.kicked_for("udp://b.test:1/announce").await });
        tokio::task::yield_now().await;
        report.reannounce_one("udp://a.test:1/announce");
        tokio::time::timeout(Duration::from_secs(1), a)
            .await
            .expect("a is asked")
            .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut b)
                .await
                .is_err(),
            "b keeps waiting"
        );
        // Announce now still asks every tracker.
        report.reannounce();
        tokio::time::timeout(Duration::from_secs(1), b)
            .await
            .expect("b is asked")
            .unwrap();
    }
}
