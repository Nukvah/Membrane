//! The network under the peer connections: dual-stack sockets, listening, dialling.
//!
//! - [`socket`]: TCP and UDP sockets that take IPv4 and IPv6 on one port.
//! - [`listen`]: the TCP and uTP listeners incoming peers arrive on.
//! - [`connect`]: dialling a peer, TCP first and uTP after.

pub mod connect;
pub mod listen;
pub mod socket;

pub use connect::{ConnectionKind, ConnectionOptions};
pub use listen::{ListenerMode, ListenerOptions};
