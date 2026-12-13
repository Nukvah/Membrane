//! Background tasks and blocking work (hashing, file I/O) on the async runtime.

use std::borrow::Cow;
use std::future::Future;
use std::sync::Arc;

use tokio::runtime::{Handle, RuntimeFlavor};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

/// Runs blocking work on the current worker thread (`block_in_place`), a few at a time so
/// the runtime keeps threads for network work. On a single-threaded runtime, where
/// `block_in_place` panics, the work just runs.
#[derive(Clone, Debug)]
pub struct BlockingSpawner {
    in_place: bool,
    slots: Arc<Semaphore>,
}

impl BlockingSpawner {
    /// At most `max_at_once` blocking jobs at a time (at least one).
    pub fn new(max_at_once: usize) -> Self {
        Self {
            in_place: Handle::current().runtime_flavor() != RuntimeFlavor::CurrentThread,
            slots: Arc::new(Semaphore::new(max_at_once.max(1))),
        }
    }

    /// Runs `f` now, without waiting for a slot: for callers that can't await.
    pub fn block_in_place<R>(&self, f: impl FnOnce() -> R) -> R {
        if self.in_place {
            tokio::task::block_in_place(f)
        } else {
            f()
        }
    }

    /// Runs `f` once a slot is free.
    pub async fn block_in_place_with_semaphore<R>(&self, f: impl FnOnce() -> R) -> R {
        if !self.in_place {
            return f();
        }
        let _slot = self.slots.acquire().await.expect("never closed");
        tokio::task::block_in_place(f)
    }

    /// The slots, for work that holds one across awaits.
    pub fn semaphore(&self) -> Arc<Semaphore> {
        self.slots.clone()
    }
}

/// Runs a task in `span`, logging the error it ends with, if any.
#[track_caller]
pub fn spawn<E: std::fmt::Display + Send + 'static>(
    span: tracing::Span,
    name: impl Into<Cow<'static, str>>,
    fut: impl Future<Output = Result<(), E>> + Send + 'static,
) -> tokio::task::JoinHandle<()> {
    let name = name.into();
    tokio::spawn(
        async move {
            if let Err(e) = fut.await {
                tracing::error!("{name} finished with error: {e:#}");
            }
        }
        .instrument(span),
    )
}

/// Like [`spawn`], and the task stops when `cancel` fires.
#[track_caller]
pub fn spawn_with_cancel<E: std::fmt::Display + Send + 'static>(
    span: tracing::Span,
    name: impl Into<Cow<'static, str>>,
    cancel: CancellationToken,
    fut: impl Future<Output = Result<(), E>> + Send + 'static,
) -> tokio::task::JoinHandle<()> {
    spawn(span, name, async move {
        tokio::select! {
            _ = cancel.cancelled() => Ok(()),
            r = fut => r,
        }
    })
}
