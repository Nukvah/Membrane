//! Membrane's own torrent engine (roadmap M7).
//!
//! The engine is librqbit with Membrane's changes, replaced here one part at a time. Each
//! part plugs into librqbit through the interface librqbit already has for it, so
//! `membrane-core` and the app don't change when a part moves over.
//!
//! - [`storage`]: the torrent's files on disk (M7.1).
//! - [`traffic`]: speed caps and byte counts (M7.2).
//! - [`picker`]: which piece a peer downloads next (M7.3).
//! - [`choke`]: which peers we upload to (M7.4).
//! - [`wire`]: the peer connections themselves, encrypted or not (M7.4).
//! - [`tracker`]: announces to HTTP and UDP trackers (M7.5).
//! - [`exchange`]: magnet links' metadata and peer exchange (M7.5).
//! - [`store`]: the saved torrent list in the state folder (M7.5).
//! - [`session`]: the torrent session: the list, listeners, adding and removing (M7.5).
//! - [`bt`]: the rest, moved over from librqbit: the running torrents and the download loop (M7.5).

pub mod bt;
pub mod choke;
pub mod exchange;
pub mod picker;
pub mod session;
pub mod storage;
pub mod store;
pub mod tracker;
pub mod traffic;
pub mod wire;
