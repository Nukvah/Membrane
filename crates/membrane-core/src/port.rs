//! Picking a listening port that both TCP and UDP (uTP) can open.
//!
//! The session binds TCP first and then UDP on the same number. With port 0 the OS picks a
//! TCP port that may sit in a range Windows reserves for UDP (os error 10013), and uTP
//! then doesn't listen at all. So Membrane picks the number itself and checks both.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, UdpSocket};

/// The range random ports come from. Above the usual registered ports and below the
/// Windows dynamic range, which is where its reservations (Hyper-V, WSL) cluster.
pub const RANDOM_RANGE: std::ops::RangeInclusive<u16> = 20000..=48000;

/// Whether TCP and UDP can both listen on `port` right now, on every interface.
pub fn port_free(port: u16) -> bool {
    if port == 0 {
        return false;
    }
    let both = |ip: std::net::IpAddr| {
        let addr = SocketAddr::new(ip, port);
        TcpListener::bind(addr).is_ok() && UdpSocket::bind(addr).is_ok()
    };
    // IPv4 always. IPv6 too where it exists: on Windows a [::] socket is IPv6-only, so a
    // port busy on IPv4 would still look free if only [::] were tried.
    let v6 = UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)).is_ok();
    both(Ipv4Addr::UNSPECIFIED.into()) && (!v6 || both(Ipv6Addr::UNSPECIFIED.into()))
}

/// A random port in [`RANDOM_RANGE`] that is free for TCP and UDP.
pub fn random_free_port() -> Option<u16> {
    let mut x = seed();
    let span = u64::from(RANDOM_RANGE.end() - RANDOM_RANGE.start()) + 1;
    for _ in 0..64 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let port = RANDOM_RANGE.start() + (x % span) as u16;
        if port_free(port) {
            return Some(port);
        }
    }
    None
}

/// The port to listen on: `wanted` if it is free, else a random free one.
/// Returns the port and whether it differs from `wanted`.
pub fn pick(wanted: Option<u16>) -> (u16, bool) {
    if let Some(p) = wanted
        && port_free(p)
    {
        return (p, false);
    }
    match random_free_port() {
        Some(p) => (p, wanted.is_some()),
        // Nothing free found: let the OS pick (TCP only may work).
        None => (0, true),
    }
}

fn seed() -> u64 {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1);
    (t ^ u64::from(std::process::id()).rotate_left(32)) | 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_a_free_port_and_skips_a_busy_one() {
        let (p, moved) = pick(None);
        assert!(RANDOM_RANGE.contains(&p));
        assert!(!moved);
        let busy = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, p)).unwrap();
        assert!(!port_free(p));
        let (q, moved) = pick(Some(p));
        assert_ne!(p, q);
        assert!(moved);
        drop(busy);
    }
}
