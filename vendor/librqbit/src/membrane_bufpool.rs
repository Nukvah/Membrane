//! Membrane: message buffers shared by all peer connections (M7.4).
//!
//! librqbit gave every connection its own read and write buffer of about 17 KiB each, held
//! for as long as the peer was connected: about 7 MB at 200 peers, most of them idle. Now a
//! connection takes a buffer only while it writes a message, or while a message it is
//! reading is not whole yet, and gives it back after.

use parking_lot::Mutex;

/// Holds one whole message (`MAX_MSG_LEN`, about 16.1 KiB).
pub(crate) const BUFLEN: usize = 17 * 1024;
const _: () = assert!(BUFLEN >= peer_binary_protocol::MAX_MSG_LEN);

/// Free buffers kept for reuse; more than this are freed.
const KEEP: usize = 32;

static FREE: Mutex<Vec<Box<[u8; BUFLEN]>>> = Mutex::new(Vec::new());

/// A buffer from the pool, given back when dropped.
pub(crate) struct PooledBuf(Option<Box<[u8; BUFLEN]>>);

impl PooledBuf {
    pub(crate) fn take() -> Self {
        let b = FREE.lock().pop();
        Self(Some(b.unwrap_or_else(|| Box::new([0u8; BUFLEN]))))
    }
}

impl Drop for PooledBuf {
    fn drop(&mut self) {
        if let Some(b) = self.0.take() {
            let mut free = FREE.lock();
            if free.len() < KEEP {
                free.push(b);
            }
        }
    }
}

impl std::ops::Deref for PooledBuf {
    type Target = [u8; BUFLEN];
    fn deref(&self) -> &Self::Target {
        self.0.as_deref().unwrap()
    }
}

impl std::ops::DerefMut for PooledBuf {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0.as_deref_mut().unwrap()
    }
}

/// Buffers taken now and kept free, for tests.
#[cfg(test)]
pub(crate) fn free_count() -> usize {
    FREE.lock().len()
}
