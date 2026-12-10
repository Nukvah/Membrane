//! Membrane: the connection itself moved to `membrane_engine::wire` (M7.4 part 4, see
//! `peer_wire`); what stays is its options.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_with::serde_as;

pub use crate::bt::peer_wire::WriterRequest;

#[serde_as]
#[derive(Default, Debug, Copy, Clone, Serialize, Deserialize, Eq, PartialEq)]
pub struct PeerConnectionOptions {
    #[serde_as(as = "Option<serde_with::DurationSeconds>")]
    pub connect_timeout: Option<Duration>,

    #[serde_as(as = "Option<serde_with::DurationSeconds>")]
    pub read_write_timeout: Option<Duration>,

    #[serde_as(as = "Option<serde_with::DurationSeconds>")]
    pub keep_alive_interval: Option<Duration>,

    /// The most chunk requests to keep outstanding per peer (default 128, and
    /// never more than the peer's reqq).
    pub max_request_window: Option<usize>,
}
