//! The network under the peer connections: dual-stack sockets, listening, dialling.
//!
//! - [`socket`]: TCP and UDP sockets that take IPv4 and IPv6 on one port.
//! - [`listen`]: the TCP and uTP listeners incoming peers arrive on.
//! - [`connect`]: dialling a peer, TCP first and uTP after.
//! - [`lsd`]: local service discovery (BEP 14), peers on the same network.
//! - [`upnp`]: asking the home router to forward our port.
//! - [`priority`]: canonical peer priority (BEP 40).

pub mod connect;
pub mod listen;
pub mod lsd;
pub mod priority;
pub mod socket;
pub mod upnp;
pub mod utp;

pub use connect::{ConnectionKind, ConnectionOptions};
pub use listen::{ListenerMode, ListenerOptions};
