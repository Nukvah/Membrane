//! Membrane: what each tracker last answered, for the Trackers tab.

use std::sync::Mutex;
use std::time::{Duration, Instant};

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
    /// When it will be asked again.
    pub next_announce: Option<Instant>,
}

/// Status of every tracker of one torrent. Shared between the announce tasks and
/// whoever shows it; outlives pauses, so the list keeps its order.
#[derive(Debug, Default)]
pub struct TrackerReport {
    trackers: Mutex<Vec<TrackerStatus>>,
    /// Wakes the announce tasks that wait for their next turn ("Force re-announce").
    kick: tokio::sync::Notify,
}

impl TrackerReport {
    /// Ask every tracker again now instead of at its next turn. Trackers that are
    /// backing off after an error are asked at their next retry.
    pub fn reannounce(&self) {
        self.kick.notify_waiters();
    }

    /// Wait until [`TrackerReport::reannounce`] is called.
    pub(crate) async fn kicked(&self) {
        self.kick.notified().await
    }

    pub fn snapshot(&self) -> Vec<TrackerStatus> {
        self.trackers.lock().unwrap().clone()
    }

    /// Adds the tracker if it isn't listed yet.
    pub fn register(&self, url: &str, state: TrackerState) {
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
                next_announce: None,
            }),
        }
    }

    pub(crate) fn update(&self, url: &str, f: impl FnOnce(&mut TrackerStatus)) {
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

    pub(crate) fn ok(&self, url: &str, seeders: u32, leechers: u32, peers: usize, next: Duration) {
        self.update(url, |t| {
            t.state = TrackerState::Working;
            t.seeders = Some(seeders);
            t.leechers = Some(leechers);
            t.peers = peers as u32;
            t.next_announce = Some(Instant::now() + next);
        })
    }

    pub(crate) fn failed(&self, url: &str, error: &anyhow::Error, retry_in: Option<Duration>) {
        let text = format!("{error:#}");
        self.update(url, |t| {
            t.state = TrackerState::Error(text);
            t.next_announce = retry_in.map(|d| Instant::now() + d);
        })
    }

    pub(crate) fn stop_all(&self, urls: &[String]) {
        let mut g = self.trackers.lock().unwrap();
        for t in g.iter_mut().filter(|t| urls.contains(&t.url)) {
            t.state = TrackerState::Stopped;
            t.next_announce = None;
        }
    }
}

/// Marks the trackers stopped when the announce stream is dropped (torrent paused).
pub(crate) struct StopOnDrop {
    pub report: std::sync::Arc<TrackerReport>,
    pub urls: Vec<String>,
}

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.report.stop_all(&self.urls);
    }
}
