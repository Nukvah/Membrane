//! The running torrents and the download loop. Derived from librqbit 9.1.0's main crate
//! (Apache-2.0, `LICENSE` in this folder) and changed by Membrane; every file here carries
//! that notice. The session that holds the torrents is in [`crate::session`].
//!
//! The main type is [`ManagedTorrent`]. Membrane's other modules (storage, traffic, picker,
//! choker, wire, trackers, exchange) plug in through the traits here. The client introduces
//! itself as "Membrane x.y.z" to peers and trackers, with a "-MBxyz0-" peer id.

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

/// The two letters of Membrane's Azureus-style peer id ("-MB0100-…" for 0.1.0). No other
/// known client uses them (checked against the libtorrent, Transmission and WebTorrent lists).
pub const PEER_ID_CODE: [u8; 2] = *b"MB";

/// What the client calls itself when the app doesn't say: the engine crate's version.
pub const fn client_name_and_version() -> &'static str {
    concat!("Membrane ", env!("CARGO_PKG_VERSION"))
}

/// What the client calls itself to peers (extension handshake "v") and trackers (HTTP
/// User-Agent) for an app version like "0.1.0".
pub fn client_name_for(version: &str) -> String {
    format!("Membrane {version}")
}

/// A fresh peer id for an app version like "0.1.0": "-MB0100-" and twelve random bytes.
/// Each part above 35 shows as 35 (Z), the highest one version digit can hold.
pub fn peer_id_for(version: &str) -> librqbit_core::hash_id::Id20 {
    let mut parts = version
        .split(['.', '-', '+'])
        .map(|p| p.parse::<u8>().map_or(0, |n| n.min(35)));
    let mut next = || parts.next().unwrap_or(0);
    let v = (next(), next(), next(), next());
    generate_azereus_style(PEER_ID_CODE, v)
}

#[cfg(test)]
mod identity_tests {
    use super::*;

    #[test]
    fn peer_id_carries_membrane_and_its_version() {
        assert_eq!(&peer_id_for("0.1.0").0[..8], b"-MB0100-");
        assert_eq!(&peer_id_for("1.12.3").0[..8], b"-MB1C30-");
        assert_eq!(&peer_id_for("2.0.0-beta").0[..8], b"-MB2000-");
        assert_eq!(&peer_id_for("200.0.0").0[..8], b"-MBZ000-");
        assert_ne!(peer_id_for("0.1.0"), peer_id_for("0.1.0"));
        assert_eq!(client_name_for("0.1.0"), "Membrane 0.1.0");
        assert!(client_name_and_version().starts_with("Membrane "));
    }
}
