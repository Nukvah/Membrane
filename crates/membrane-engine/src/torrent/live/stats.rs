//! A torrent's byte counts and speeds, and what the app reads of them.

use std::{
    collections::VecDeque,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use parking_lot::Mutex;

use super::peers::AggregatePeerStats;

/// Piece bytes received from and sent to peers since the torrent started.
#[derive(Default, Debug)]
pub(crate) struct Counters {
    pub fetched_bytes: AtomicU64,
    pub uploaded_bytes: AtomicU64,
}

/// A speed over the last few samples of a growing byte count, and the time left at it.
pub struct Speed {
    samples: Mutex<VecDeque<(u64, Instant)>>,
    window: usize,
    bytes_per_second: AtomicU64,
    remaining_ms: AtomicU64,
}

impl Speed {
    /// Speeds over the last `window` intervals between samples.
    pub fn new(window: usize) -> Self {
        Self {
            samples: Mutex::new(VecDeque::with_capacity(window.max(1) + 1)),
            window: window.max(1) + 1,
            bytes_per_second: AtomicU64::new(0),
            remaining_ms: AtomicU64::new(0),
        }
    }

    /// The byte count now, and how many bytes are left (for the time left).
    pub fn sample(&self, bytes: u64, remaining: Option<u64>, now: Instant) {
        let (first_bytes, first_at) = {
            let mut s = self.samples.lock();
            if s.len() == self.window {
                s.pop_front();
            }
            s.push_back((bytes, now));
            match s.front() {
                Some(&first) if s.len() > 1 => first,
                _ => return,
            }
        };
        let secs = now.duration_since(first_at).as_secs_f64();
        let grew = bytes.saturating_sub(first_bytes);
        if secs <= 0.0 {
            return;
        }
        let bps = grew as f64 / secs;
        let left_ms = match remaining {
            Some(left) if grew > 0 => left as f64 / bps * 1000.0,
            _ => 0.0,
        };
        // Float to int `as` saturates.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        {
            self.bytes_per_second.store(bps as u64, Ordering::Relaxed);
            self.remaining_ms.store(left_ms as u64, Ordering::Relaxed);
        }
    }

    pub fn bytes_per_second(&self) -> u64 {
        self.bytes_per_second.load(Ordering::Relaxed)
    }

    /// At this speed; `None` while nothing moves.
    pub fn time_remaining(&self) -> Option<Duration> {
        match self.remaining_ms.load(Ordering::Relaxed) {
            0 => None,
            ms => Some(Duration::from_millis(ms)),
        }
    }
}

impl Default for Speed {
    fn default() -> Self {
        Self::new(5)
    }
}

/// A running torrent's speeds and peers.
#[derive(Debug, Default, Clone)]
pub struct LiveStats {
    pub download_bps: u64,
    pub upload_bps: u64,
    pub time_remaining: Option<Duration>,
    pub peers: AggregatePeerStats,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TorrentStatsState {
    /// Checking its files. `paused`: a pause stopped the check (not while a paused
    /// torrent's check still runs).
    Initializing {
        paused: bool,
    },
    Live,
    Paused,
    Error,
}

#[derive(Debug)]
pub struct TorrentStats {
    pub state: TorrentStatsState,
    /// Verified bytes per file.
    pub file_progress: Vec<u64>,
    pub error: Option<String>,
    /// Verified bytes of the files picked (while checking: bytes checked).
    pub progress_bytes: u64,
    pub uploaded_bytes: u64,
    /// Bytes of the files picked.
    pub total_bytes: u64,
    pub finished: bool,
    pub live: Option<LiveStats>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_and_time_left_over_the_window() {
        let s = Speed::new(2);
        let t = Instant::now();
        s.sample(0, Some(1000), t);
        assert_eq!(s.bytes_per_second(), 0);
        s.sample(100, Some(900), t + Duration::from_secs(1));
        assert_eq!(s.bytes_per_second(), 100);
        assert_eq!(s.time_remaining(), Some(Duration::from_secs(9)));
        s.sample(300, Some(700), t + Duration::from_secs(2));
        assert_eq!(s.bytes_per_second(), 150);
        // The first sample has left the window.
        s.sample(300, Some(700), t + Duration::from_secs(3));
        assert_eq!(s.bytes_per_second(), 100);
        s.sample(300, Some(700), t + Duration::from_secs(5));
        assert_eq!(s.bytes_per_second(), 0);
        assert_eq!(s.time_remaining(), None);
    }
}
