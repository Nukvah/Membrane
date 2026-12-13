// Derived from librqbit 9.1.0 (Apache-2.0, see bt/LICENSE); changed by Membrane.
//! Speed caps and byte counting, behind an interface. The engine itself lives in
//! membrane-engine (`traffic`); `bt` only calls it at the points where bytes move.
use futures::future::BoxFuture;
use serde::Deserialize;
use serde::Serialize;
use std::num::NonZeroU32;
use std::sync::Arc;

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
