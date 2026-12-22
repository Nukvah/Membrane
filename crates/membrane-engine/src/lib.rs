//! Membrane's torrent engine. [`torrent`] runs each torrent; the other parts plug into it
//! through the traits in their `seam` modules.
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
//! - [`tasks`]: background tasks and blocking work.
//! - [`identity`]: the client name and peer id peers and trackers see.
//! - [`net`]: dual-stack sockets, the listeners, and dialling peers.

pub mod bencode;
pub mod choke;
pub mod exchange;
pub mod identity;
pub mod meta;
pub mod net;
pub mod picker;
pub mod pieces;
pub mod record;
pub mod session;
pub mod storage;
pub mod store;
pub mod tasks;
pub mod torrent;
pub mod tracker;
pub mod traffic;
pub mod webseed;
pub mod wire;

pub mod dht;

#[cfg(any(test, fuzzing))]
pub mod fuzz;
