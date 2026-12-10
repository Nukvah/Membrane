//! The torrent session and the running torrents (M7.5 part 3): librqbit 9.1.0's main crate
//! with Membrane's changes, moved here from `vendor/librqbit`. librqbit is Apache-2.0
//! (`LICENSE` in this folder); what Membrane changed in it is listed in `vendor/README.md`.
//!
//! The main type is [`Session`]. The parts that already were Membrane's (storage, traffic,
//! picker, choker, wire, trackers, exchange) plug in through the traits here, as before.
//! Paths inside still say `librqbit` in a few places, and the client still introduces
//! itself as "rqbit 9.1.0" to peers and trackers, as before.

#![warn(clippy::cast_possible_truncation)]

macro_rules! aframe {
    ($e:expr) => {{
        #[cfg(feature = "async-bt")]
        {
            async_backtrace::frame!($e)
        }
        #[cfg(not(feature = "async-bt"))]
        {
            $e
        }
    }};
}

#[macro_use]
mod stat_gen;

pub mod api;
mod api_error;
mod bitv;
mod bitv_factory;
pub mod choke;
mod chunk_tracker;
mod create_torrent_file;
mod error;
pub mod exchange;
pub mod file_info;
mod file_ops;
mod ip_ranges;
pub mod limits;
mod listen;
pub mod membrane;
mod merge_streams;
mod peer_connection;
pub mod peer_wire;
pub mod piece_picker;
mod piece_tracker;
mod session;
mod session_persistence;
pub mod session_stats;
pub mod spawn_utils;

pub mod storage;
mod stream_connect;
mod torrent_state;
pub mod trackers;
mod type_aliases;
pub mod vectored_traits;

pub use error::{Error, Result};

pub use api_error::{ApiError, WithStatus, WithStatusError};
pub use create_torrent_file::{CreateTorrentOptions, CreateTorrentResult, create_torrent};
pub use dht;
pub use librqbit_core::spawn_utils::spawn as librqbit_spawn;
pub use listen::{ListenerMode, ListenerOptions};
pub use peer_connection::PeerConnectionOptions;
pub use session::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, ListOnlyResponse,
    SUPPORTED_SCHEMES, Session, SessionOptions, SessionPersistenceConfig,
};
pub use stream_connect::ConnectionOptions;
pub use torrent_state::{
    ManagedTorrent, ManagedTorrentShared, ManagedTorrentState, TorrentMetadata, TorrentStats,
    TorrentStatsState,
};
pub use type_aliases::FileInfos;

pub use buffers::*;
pub use clone_to_owned::CloneToOwned;
pub use librqbit_core::magnet::*;
pub use librqbit_core::peer_id::*;
pub use librqbit_core::torrent_metainfo::*;

/// The librqbit version this code came from.
pub const fn version() -> &'static str {
    "9.1.0"
}

pub const fn client_name_and_version() -> &'static str {
    "rqbit 9.1.0"
}

pub fn try_increase_nofile_limit() -> anyhow::Result<u64> {
    Ok(rlimit::increase_nofile_limit(1024 * 1024)?)
}
