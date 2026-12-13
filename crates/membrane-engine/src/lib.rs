//! Membrane's torrent engine. The parts below plug into [`bt`] through its traits.
//!
//! - [`storage`]: the torrent's files on disk.
//! - [`traffic`]: speed caps and byte counts.
//! - [`picker`]: which piece a peer downloads next.
//! - [`pieces`]: the piece map: which pieces we have and want, which blocks are written.
//! - [`choke`]: which peers we upload to.
//! - [`wire`]: the peer connections themselves, encrypted or not.
//! - [`tracker`]: announces to HTTP and UDP trackers.
//! - [`exchange`]: magnet links' metadata and peer exchange.
//! - [`store`]: the saved torrent list in the state folder.
//! - [`session`]: the torrent session: the list, listeners, adding and removing.
//! - [`torrent`]: one torrent: checking, paused, live, and its download loop.
//! - [`meta`]: info hashes, .torrent files, magnet links, piece and block lengths.
//! - [`bencode`]: the encoding of torrent files, tracker replies and extended messages.
//! - [`bt`]: derived from librqbit: the running torrents and the download loop.

pub mod bencode;
pub mod bt;
pub mod choke;
pub mod exchange;
pub mod identity;
pub mod meta;
pub mod picker;
pub mod pieces;
pub mod session;
pub mod storage;
pub mod store;
pub mod tasks;
pub mod torrent;
pub mod tracker;
pub mod traffic;
pub mod wire;

pub use dht;
