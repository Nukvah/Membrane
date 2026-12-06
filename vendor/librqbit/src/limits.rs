use arc_swap::ArcSwapOption;
use governor::DefaultDirectRateLimiter as RateLimiter;
use governor::Quota;
use serde::Deserialize;
use serde::Serialize;
use std::num::NonZeroU32;
use std::sync::Arc;

#[derive(Default, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct LimitsConfig {
    pub upload_bps: Option<NonZeroU32>,
    pub download_bps: Option<NonZeroU32>,
}

/// Smallest token bucket: one 16 KiB block. Larger requests are taken in parts of this.
const MIN_BURST: u32 = 16 * 1024;

struct Limit {
    limiter: ArcSwapOption<RateLimiter>,
    // Membrane: a second bucket with the same rate, taken when data arrives. Requests are
    // paced by `limiter`, but answers from many peers come back bunched, so without this
    // 5-second averages still reached 936 KB/s under a 600 KB/s cap.
    arrived: ArcSwapOption<RateLimiter>,
    current_bps: std::sync::atomic::AtomicU32,
}

impl Limit {
    fn new_inner(bps: Option<NonZeroU32>) -> Option<Arc<RateLimiter>> {
        let bps = bps?;
        // Membrane: a bucket of a whole second let a cap of 600 KB/s run at up to
        // 875 KB/s for a few seconds after a quiet moment. Keep a tenth of a second.
        let burst = NonZeroU32::new((bps.get() / 10).max(MIN_BURST)).unwrap();
        Some(Arc::new(RateLimiter::direct(
            Quota::per_second(bps).allow_burst(burst),
        )))
    }

    fn new(bps: Option<NonZeroU32>) -> Self {
        use std::sync::atomic::AtomicU32;
        Self {
            limiter: ArcSwapOption::new(Self::new_inner(bps)),
            arrived: ArcSwapOption::new(Self::new_inner(bps)),
            current_bps: AtomicU32::new(bps.map(|v| v.get()).unwrap_or(0)),
        }
    }

    async fn acquire(&self, size: NonZeroU32) -> crate::Result<()> {
        Self::take(&self.limiter, size).await
    }

    async fn take(bucket: &ArcSwapOption<RateLimiter>, size: NonZeroU32) -> crate::Result<()> {
        let lim = bucket.load().clone();
        if let Some(rl) = lim.as_ref() {
            // Membrane: the bucket can be smaller than a block now, so take big
            // blocks in bucket-sized parts.
            let mut left = size.get();
            while left > 0 {
                let part = left.min(MIN_BURST);
                rl.until_n_ready(NonZeroU32::new(part).unwrap()).await?;
                left -= part;
            }
        }
        Ok(())
    }

    fn set(&self, limit: Option<NonZeroU32>) {
        use std::sync::atomic::Ordering;
        self.limiter.swap(Self::new_inner(limit));
        self.arrived.swap(Self::new_inner(limit));
        self.current_bps
            .store(limit.map(|v| v.get()).unwrap_or(0), Ordering::Relaxed);
    }

    fn get(&self) -> Option<NonZeroU32> {
        use std::sync::atomic::Ordering;
        NonZeroU32::new(self.current_bps.load(Ordering::Relaxed))
    }
}

pub struct Limits {
    down: Limit,
    up: Limit,
}

impl Limits {
    pub fn new(config: LimitsConfig) -> Self {
        Self {
            down: Limit::new(config.download_bps),
            up: Limit::new(config.upload_bps),
        }
    }

    pub async fn prepare_for_upload(&self, len: NonZeroU32) -> crate::Result<()> {
        self.up.acquire(len).await
    }

    pub async fn prepare_for_download(&self, len: NonZeroU32) -> crate::Result<()> {
        self.down.acquire(len).await
    }

    /// Membrane: wait until `len` received bytes fit the download rate. Called before a
    /// received block is handled, so a fast peer is held back by TCP flow control.
    pub async fn throttle_arrived(&self, len: NonZeroU32) -> crate::Result<()> {
        Limit::take(&self.down.arrived, len).await
    }

    pub fn set_upload_bps(&self, bps: Option<NonZeroU32>) {
        self.up.set(bps);
    }

    pub fn set_download_bps(&self, bps: Option<NonZeroU32>) {
        self.down.set(bps);
    }

    pub fn get_upload_bps(&self) -> Option<NonZeroU32> {
        self.up.get()
    }

    pub fn get_download_bps(&self) -> Option<NonZeroU32> {
        self.down.get()
    }

    pub fn get_config(&self) -> LimitsConfig {
        LimitsConfig {
            upload_bps: self.get_upload_bps(),
            download_bps: self.get_download_bps(),
        }
    }
}
