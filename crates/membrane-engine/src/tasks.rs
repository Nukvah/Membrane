//! Background tasks, and blocking work (hashing, file I/O) on the async runtime.

use std::borrow::Cow;
use std::future::Future;
use std::sync::Arc;

use tokio::runtime::{Handle, RuntimeFlavor};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

/// Blocking work run on the runtime's own worker thread, which tokio hands over to the
/// other tasks meanwhile. A few jobs at a time, so hashing a big torrent can't take every
/// thread from the network. A single-threaded runtime can't hand its thread over (tokio
/// panics), so there the work just runs.
#[derive(Clone, Debug)]
pub struct Blocking {
    hand_over: bool,
    slots: Arc<Semaphore>,
}

impl Blocking {
    /// At most `at_once` jobs at a time (at least one) through [`Blocking::run`].
    pub fn new(at_once: usize) -> Self {
        Self {
            hand_over: Handle::current().runtime_flavor() != RuntimeFlavor::CurrentThread,
            slots: Arc::new(Semaphore::new(at_once.max(1))),
        }
    }

    /// Runs `f` at once, taking no slot: for callers that can't wait.
    pub fn now<R>(&self, f: impl FnOnce() -> R) -> R {
        if self.hand_over {
            tokio::task::block_in_place(f)
        } else {
            f()
        }
    }

    /// Runs `f` once a slot is free.
    pub async fn run<R>(&self, f: impl FnOnce() -> R) -> R {
        if !self.hand_over {
            return f();
        }
        let _slot = self.slots.acquire().await.expect("never closed");
        tokio::task::block_in_place(f)
    }

    /// The slots, for work that holds one across awaits.
    pub fn slots(&self) -> Arc<Semaphore> {
        self.slots.clone()
    }
}

/// A task that runs in `span` and logs the error it ends with, named `name` in the log.
#[track_caller]
pub fn spawn<E: std::fmt::Display + Send + 'static>(
    span: tracing::Span,
    name: impl Into<Cow<'static, str>>,
    task: impl Future<Output = Result<(), E>> + Send + 'static,
) -> tokio::task::JoinHandle<()> {
    let name = name.into();
    // Boxed: each async wrapper around a future keeps a copy of its size, so a 2 KB loop
    // spawned through `spawn_until` took a 12 KB task. Boxed, the task holds a pointer.
    let task = Box::pin(task);
    let logged = async move {
        if let Err(e) = task.await {
            tracing::error!("{name} finished with error: {e:#}");
        }
    };
    tokio::spawn(logged.instrument(span))
}

/// A [`spawn`]ed task that ends when `cancel` fires, if it hasn't ended before.
#[track_caller]
pub fn spawn_until<E: std::fmt::Display + Send + 'static>(
    span: tracing::Span,
    name: impl Into<Cow<'static, str>>,
    cancel: CancellationToken,
    task: impl Future<Output = Result<(), E>> + Send + 'static,
) -> tokio::task::JoinHandle<()> {
    // Boxed first, or `run_until_cancelled` would keep two copies of it.
    let task = Box::pin(task);
    spawn(span, name, async move {
        cancel.run_until_cancelled(task).await.unwrap_or(Ok(()))
    })
}
