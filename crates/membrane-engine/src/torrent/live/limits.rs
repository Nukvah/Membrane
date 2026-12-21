//! What one peer connection can have us do and hold: strangers decide how much they send.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

/// The most a peer may be owed. Clients keep up to about 2000 requests open; past this the
/// peer asks and doesn't take the answers, which pile up in memory.
const MAX_OWED: usize = 8192;

/// What a peer asked and hasn't been sent an answer to, counted as
/// [`crate::wire::WriterRequest::answer_cost`] does.
#[derive(Debug, Default)]
pub(crate) struct Owed(AtomicUsize);

impl Owed {
    /// It asked for something more. An error ends the connection.
    pub fn add(&self, cost: usize) -> anyhow::Result<()> {
        if self.0.fetch_add(cost, Ordering::Relaxed) + cost > MAX_OWED {
            anyhow::bail!("peer asks for more than it takes");
        }
        Ok(())
    }

    /// Whether big answers (hashes) still go to it.
    pub fn has_room(&self) -> bool {
        self.0.load(Ordering::Relaxed) < MAX_OWED / 2
    }

    pub fn paid(&self, cost: usize) {
        let _ = self
            .0
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                Some(n.saturating_sub(cost))
            });
    }
}

/// At most `max` of something in each span of time.
#[derive(Debug)]
pub(super) struct Rate {
    max: u32,
    per: Duration,
    /// When the current span began, and how many in it so far.
    now: Mutex<(Instant, u32)>,
}

impl Rate {
    pub fn new(max: u32, per: Duration) -> Self {
        Self {
            max,
            per,
            now: Mutex::new((Instant::now(), 0)),
        }
    }

    /// One more: whether it is within the limit.
    pub fn take(&self) -> bool {
        let mut now = self.now.lock();
        if now.0.elapsed() >= self.per {
            *now = (Instant::now(), 0);
        }
        now.1 = now.1.saturating_add(1);
        now.1 <= self.max
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_peer_that_only_asks_is_let_go() {
        let owed = Owed::default();
        for _ in 0..MAX_OWED {
            owed.add(1).unwrap();
        }
        assert!(owed.add(1).is_err());
        let owed = Owed::default();
        for _ in 0..10 * MAX_OWED {
            owed.add(1).unwrap();
            owed.paid(1);
        }
        assert!(owed.has_room());
        owed.paid(5);
        owed.add(1).unwrap();
    }

    #[test]
    fn a_rate_starts_over_after_its_span() {
        let r = Rate::new(2, Duration::from_millis(50));
        assert_eq!([r.take(), r.take(), r.take()], [true, true, false]);
        std::thread::sleep(Duration::from_millis(60));
        assert!(r.take());
    }
}
