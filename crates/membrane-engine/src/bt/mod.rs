//! The running torrents and the download loop. Derived from librqbit 9.1.0's main crate
//! (Apache-2.0, `LICENSE` in this folder) and changed by Membrane; every file here carries
//! that notice. The session that holds the torrents is in [`crate::session`].
//!
//! The main type is [`ManagedTorrent`]. Membrane's other modules (storage, traffic, picker,
//! choker, wire, trackers, exchange) plug in through the traits here. The client introduces
//! itself as "rqbit 9.1.0" to peers and trackers.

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
