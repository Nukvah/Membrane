//! The network under the peer connections: dual-stack sockets, listening, dialling.
//!
//! - [`socket`]: TCP and UDP sockets that take IPv4 and IPv6 on one port.
//! - [`listen`]: the TCP and uTP listeners incoming peers arrive on.
//! - [`connect`]: dialling a peer, TCP first and uTP after.
//! - [`lsd`]: local service discovery (BEP 14), peers on the same network.
//! - [`upnp`]: asking the home router to forward our port.
//! - [`priority`]: canonical peer priority (BEP 40).

use std::net::{IpAddr, Ipv6Addr};

pub mod connect;
pub mod fetch;
pub mod listen;
pub mod lsd;
pub mod priority;
pub mod socket;
pub mod upnp;
pub mod utp;

/// Whom an address belongs to, for counting connections: an IPv4 address itself, and for
/// IPv6 its /64 network, as every home gets one and any address in it.
pub(crate) fn household(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(v4) => v4.into(),
            None => {
                let mut s = a.segments();
                s[4..].fill(0);
                Ipv6Addr::from(s).into()
            }
        },
        v4 => v4,
    }
}

pub use connect::ConnectionKind;
pub use listen::{ListenerMode, ListenerOptions};
