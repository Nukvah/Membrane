//! Derived from librqbit 9.1.0's main crate (Apache-2.0, `LICENSE` in this folder) and
//! changed by Membrane: the torrent files on disk ([`storage`]) and the sockets
//! ([`listen`], [`stream_connect`]). Every file here carries that notice; the rest of the
//! engine is Membrane's own.

#![warn(clippy::cast_possible_truncation)]

pub(crate) mod listen;
pub mod storage;
pub(crate) mod stream_connect;

pub use listen::{ListenerMode, ListenerOptions};
pub use stream_connect::ConnectionOptions;
