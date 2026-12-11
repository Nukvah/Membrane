//! The running torrents (M7.5 part 3): librqbit 9.1.0's main crate with Membrane's changes,
//! moved here from `vendor/librqbit`. librqbit is Apache-2.0 (`LICENSE` in this folder); what
//! Membrane changed in it is listed in `vendor/README.md`. The session that holds them is
//! Membrane's own (`crate::session`, M7.5 part 4).
//!
//! The main type is [`ManagedTorrent`]. The parts that already were Membrane's (storage,
//! traffic, picker, choker, wire, trackers, exchange) plug in through the traits here.
//! Paths inside still say `librqbit` in a few places, and the client still introduces
//! itself as "rqbit 9.1.0" to peers and trackers, as before.

#![warn(clippy::cast_possible_truncation)]

#[macro_use]
pub(crate) mod stat_gen;

pub mod api;
pub(crate) mod api_error;
pub(crate) mod bitv;
pub mod bitv_factory;
pub mod choke;
pub(crate) mod chunk_tracker;
pub(crate) mod create_torrent_file;
pub(crate) mod error;
pub mod exchange;
pub mod file_info;
pub(crate) mod file_ops;
pub mod limits;
pub(crate) mod listen;
pub mod membrane;
pub(crate) mod merge_streams;
pub(crate) mod peer_connection;
pub mod peer_wire;
pub mod piece_picker;
pub(crate) mod piece_tracker;
pub mod session_persistence;
pub mod session_stats;
pub mod spawn_utils;

pub mod storage;
pub(crate) mod stream_connect;
pub(crate) mod torrent_state;
pub mod trackers;
pub(crate) mod type_aliases;
pub mod vectored_traits;

pub use error::{Error, Result};

pub(crate) use crate::session::Session;
pub use api_error::{ApiError, WithStatus, WithStatusError};
pub use create_torrent_file::{CreateTorrentOptions, CreateTorrentResult, create_torrent};
pub use dht;
pub use librqbit_core::spawn_utils::spawn as librqbit_spawn;
pub use listen::{ListenerMode, ListenerOptions};
pub use peer_connection::PeerConnectionOptions;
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
