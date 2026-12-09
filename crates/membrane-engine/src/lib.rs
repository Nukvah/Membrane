//! Membrane's own torrent engine (roadmap M7).
//!
//! The engine is librqbit with Membrane's changes, replaced here one part at a time. Each
//! part plugs into librqbit through the interface librqbit already has for it, so
//! `membrane-core` and the app don't change when a part moves over.
//!
//! - [`storage`]: the torrent's files on disk (M7.1).

pub mod storage;
