//! Speed caps and byte counts.
//!
//! One [`Meter`] per scope: the session has one, and each torrent has its own. the torrent asks
//! the meter before it requests a block, when a block arrives and before it sends one, and
//! tells it what was sent. Everything that counts traffic (the data cap, Statistics) reads
//! the session's meter, so the numbers the caps see are the numbers the user sees.
//!
//! Pacing is a virtual-time bucket (GCRA): each byte moves the scope's "next free" time
//! forward by 1/rate, and a caller waits only when that time runs more than one bucket
//! ahead of now. Callers book their slot at once, in order, so there is no retry loop and
//! no part-taking for blocks bigger than the bucket.

use std::future::Future;
use std::num::NonZeroU32;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use futures::future::BoxFuture;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

/// Speed caps in bytes per second; `None` for no cap.
#[derive(Default, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct LimitsConfig {
    pub upload_bps: Option<NonZeroU32>,
    pub download_bps: Option<NonZeroU32>,
}

/// Paces and counts one scope's traffic: the whole session, or one torrent. A torrent's
/// blocks go through its own and then the session's.
pub trait Traffic: Send + Sync + std::fmt::Debug {
    /// Wait until `len` more bytes may be asked of peers.
    fn request(&self, len: NonZeroU32) -> BoxFuture<'_, ()>;
    /// Books `len` more bytes to ask of peers: when they may be asked, if not now.
    fn book_request(&self, len: NonZeroU32) -> Option<tokio::time::Instant>;
    /// A block of `len` bytes came in (asked for or not): count it, and wait until it fits
    /// the download rate. Waiting here holds a fast peer back through TCP flow control.
    fn arrived(&self, len: NonZeroU32) -> BoxFuture<'_, ()>;
    /// Wait until `len` more bytes may be sent.
    fn upload(&self, len: NonZeroU32) -> BoxFuture<'_, ()>;
    /// `len` bytes of piece data were sent.
    fn sent(&self, len: u32);
    fn set_limits(&self, limits: LimitsConfig);
    fn limits(&self) -> LimitsConfig;
    /// Piece bytes received and sent since this was made.
    fn transferred(&self) -> (u64, u64);
}

/// Makes the [`Traffic`] for the session and for each torrent. Required in
/// `SessionOptions::membrane_traffic`.
pub trait TrafficFactory: Send + Sync {
    fn create(&self, limits: LimitsConfig) -> Arc<dyn Traffic>;
}

type Wait<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

/// Smallest bucket: one 16 KiB block.
const MIN_BURST: u32 = 16 * 1024;

/// One rate: bytes per second, and how far ahead of now bookings may run before callers wait.
#[derive(Debug)]
struct Bucket {
    rate: f64,
    /// The bucket, as time: a tenth of a second (a whole second let a 600 KB/s cap run at
    /// 875 KB/s for a few seconds after a quiet moment), at least one block.
    ahead: Duration,
    /// Next free time.
    next: Instant,
}

impl Bucket {
    fn new(bps: NonZeroU32) -> Self {
        let burst = (bps.get() / 10).max(MIN_BURST);
        let ahead = Duration::from_secs_f64(f64::from(burst) / f64::from(bps.get()));
        Self {
            rate: f64::from(bps.get()),
            ahead,
            // Starts empty: a cap just set (or the engine just started) doesn't begin with
            // a burst over it.
            next: Instant::now() + ahead,
        }
    }

    /// Book `len` bytes; the time to wait until, if any.
    fn book(&mut self, len: u32, now: Instant) -> Option<Instant> {
        let start = self.next.max(now);
        self.next = start + Duration::from_secs_f64(f64::from(len) / self.rate);
        let allowed = self.next.checked_sub(self.ahead)?;
        (allowed > now).then_some(allowed)
    }
}

#[derive(Debug, Default)]
struct Lane {
    /// Whether there is a cap at all, so blocks without one never take the lock (every
    /// peer of every torrent goes through the session's lanes).
    on: AtomicBool,
    bucket: Mutex<Option<Bucket>>,
}

impl Lane {
    fn set(&self, bps: Option<NonZeroU32>) {
        let mut b = self.bucket.lock();
        *b = bps.map(Bucket::new);
        self.on.store(b.is_some(), Ordering::Relaxed);
    }

    /// Books `len` bytes: the time to wait until, if any.
    fn book(&self, len: NonZeroU32) -> Option<Instant> {
        if !self.on.load(Ordering::Relaxed) {
            return None;
        }
        let now = Instant::now();
        self.bucket
            .lock()
            .as_mut()
            .and_then(|b| b.book(len.get(), now))
    }

    fn wait(&self, len: NonZeroU32) -> Wait<'static> {
        match self.book(len) {
            // A zero-sized future: boxing it doesn't allocate.
            None => Box::pin(std::future::ready(())),
            Some(t) => Box::pin(tokio::time::sleep_until(t)),
        }
    }
}

/// Paces and counts one scope's traffic.
#[derive(Debug, Default)]
pub struct Meter {
    limits: Mutex<LimitsConfig>,
    /// Requests and arrivals have separate buckets of the same rate: requests are paced,
    /// but answers from many peers come back bunched, and without pacing them too
    /// 5-second averages reached 936 KB/s under a 600 KB/s cap.
    request: Lane,
    arrive: Lane,
    upload: Lane,
    received: AtomicU64,
    sent: AtomicU64,
}

impl Meter {
    pub fn new(limits: LimitsConfig) -> Self {
        let m = Self::default();
        m.set_limits(limits);
        m
    }
}

impl Traffic for Meter {
    fn request(&self, len: NonZeroU32) -> Wait<'_> {
        self.request.wait(len)
    }

    fn book_request(&self, len: NonZeroU32) -> Option<Instant> {
        self.request.book(len)
    }

    fn arrived(&self, len: NonZeroU32) -> Wait<'_> {
        self.received
            .fetch_add(u64::from(len.get()), Ordering::Relaxed);
        self.arrive.wait(len)
    }

    fn upload(&self, len: NonZeroU32) -> Wait<'_> {
        self.upload.wait(len)
    }

    fn sent(&self, len: u32) {
        self.sent.fetch_add(u64::from(len), Ordering::Relaxed);
    }

    fn set_limits(&self, limits: LimitsConfig) {
        let mut cur = self.limits.lock();
        if cur.download_bps != limits.download_bps {
            self.request.set(limits.download_bps);
            self.arrive.set(limits.download_bps);
        }
        if cur.upload_bps != limits.upload_bps {
            self.upload.set(limits.upload_bps);
        }
        *cur = limits;
    }

    fn limits(&self) -> LimitsConfig {
        *self.limits.lock()
    }

    fn transferred(&self) -> (u64, u64) {
        (
            self.received.load(Ordering::Relaxed),
            self.sent.load(Ordering::Relaxed),
        )
    }
}

/// Gives the session a [`Meter`] for the session and for each torrent.
#[derive(Debug, Default, Clone, Copy)]
pub struct MeterFactory;

impl TrafficFactory for MeterFactory {
    fn create(&self, limits: LimitsConfig) -> Arc<dyn Traffic> {
        Arc::new(Meter::new(limits))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: NonZeroU32 = NonZeroU32::new(16 * 1024).unwrap();

    fn cap(down: u32, up: u32) -> LimitsConfig {
        LimitsConfig {
            download_bps: NonZeroU32::new(down),
            upload_bps: NonZeroU32::new(up),
        }
    }

    /// Bytes `tasks` callers get through `lane` in `secs` seconds, each taking blocks as
    /// fast as it may.
    async fn through(meter: Arc<Meter>, tasks: usize, secs: u64, upload: bool) -> u64 {
        let done = Arc::new(AtomicU64::new(0));
        let end = Instant::now() + Duration::from_secs(secs);
        let mut set = tokio::task::JoinSet::new();
        for _ in 0..tasks {
            let (m, d) = (meter.clone(), done.clone());
            set.spawn(async move {
                loop {
                    if upload {
                        m.upload(BLOCK).await
                    } else {
                        m.request(BLOCK).await
                    }
                    if Instant::now() >= end {
                        break;
                    }
                    d.fetch_add(u64::from(BLOCK.get()), Ordering::Relaxed);
                }
            });
        }
        while set.join_next().await.is_some() {}
        done.load(Ordering::Relaxed)
    }

    #[tokio::test(start_paused = true)]
    async fn cap_holds_with_many_callers() {
        let rate = 600 * 1024;
        for upload in [false, true] {
            let m = Arc::new(Meter::new(cap(rate, rate)));
            let got = through(m, 50, 5, upload).await;
            // Five seconds at the rate; the bucket starts empty, so no burst on top.
            let most = 5 * u64::from(rate) + u64::from(BLOCK.get());
            assert!(got <= most, "{got} > {most}");
            assert!(got >= 5 * u64::from(rate) * 98 / 100, "{got} too slow");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn no_cap_does_not_wait() {
        let m = Meter::new(LimitsConfig::default());
        let t = Instant::now();
        for _ in 0..10_000 {
            m.request(BLOCK).await;
            m.upload(BLOCK).await;
        }
        assert_eq!(Instant::now(), t);
    }

    #[tokio::test(start_paused = true)]
    async fn big_blocks_wait_their_time() {
        // A block bigger than the bucket: no error, just a longer wait.
        let m = Meter::new(cap(MIN_BURST, 0));
        let t = Instant::now();
        for _ in 0..4 {
            m.request(NonZeroU32::new(4 * MIN_BURST).unwrap()).await;
        }
        let took = Instant::now() - t;
        assert!(
            took >= Duration::from_secs(15) && took <= Duration::from_secs(16),
            "{took:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn new_cap_applies_at_once() {
        let m = Arc::new(Meter::new(cap(16 * 1024, 0)));
        // Book far ahead under the slow cap.
        for _ in 0..20 {
            m.request(BLOCK).await;
        }
        m.set_limits(cap(10 * 1024 * 1024, 0));
        assert_eq!(m.limits().download_bps.unwrap().get(), 10 * 1024 * 1024);
        let got = through(m.clone(), 4, 2, false).await;
        assert!(got >= 18 * 1024 * 1024, "{got}");
        // Lifting the cap.
        m.set_limits(LimitsConfig::default());
        let t = Instant::now();
        m.request(BLOCK).await;
        assert_eq!(Instant::now(), t);
    }

    #[tokio::test(start_paused = true)]
    async fn counts_every_block() {
        let m = Meter::new(cap(1024 * 1024, 0));
        for _ in 0..100 {
            m.arrived(BLOCK).await;
        }
        m.sent(1000);
        m.sent(24);
        assert_eq!(m.transferred(), (100 * u64::from(BLOCK.get()), 1024));
    }
}
