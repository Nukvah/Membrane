//! Canonical peer priority (BEP 40): a number both ends of a connection work out alike from
//! their two addresses. When a torrent must let a peer go to make room, it lets go of the
//! one with the lowest priority, so the peers of a swarm agree on which links to keep.

use std::net::{IpAddr, SocketAddr};

/// CRC-32C (Castagnoli), bit by bit: this runs a few times per choke round.
fn crc32c(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0x82F6_3B78
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Masks both addresses: whole bytes up to `base` (2 for IPv4, 6 for IPv6) and one more for
/// each further byte they share, the rest `& 0x55`.
fn masked<const N: usize>(a: [u8; N], b: [u8; N], base: usize) -> ([u8; N], [u8; N]) {
    let shared = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let whole = if shared >= base { shared + 1 } else { base }.min(N);
    let mask = |mut v: [u8; N]| {
        v[whole..].iter_mut().for_each(|x| *x &= 0x55);
        v
    };
    (mask(a), mask(b))
}

fn sorted_crc(a: &[u8], b: &[u8]) -> u32 {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    crc32c(&[lo, hi].concat())
}

/// The priority of the link between us (`me`, as the peer sees us) and `peer`. `None` when
/// one is IPv4 and the other IPv6.
pub fn peer_priority(me: SocketAddr, peer: SocketAddr) -> Option<u32> {
    let (a, b) = (canonical(me.ip()), canonical(peer.ip()));
    if a == b {
        return Some(sorted_crc(
            &me.port().to_be_bytes(),
            &peer.port().to_be_bytes(),
        ));
    }
    match (a, b) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            let (a, b) = masked(a.octets(), b.octets(), 2);
            Some(sorted_crc(&a, &b))
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => {
            let (a, b) = masked(a.octets(), b.octets(), 6);
            Some(sorted_crc(&a, &b))
        }
        _ => None,
    }
}

/// An IPv4 address seen through an IPv6 socket counts as IPv4.
fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn crc32c_check_value() {
        assert_eq!(crc32c(b"123456789"), 0xE306_9283);
    }

    // The examples in BEP 40.
    #[test]
    fn bep40_examples() {
        let me = at("123.213.32.10:6881");
        assert_eq!(peer_priority(me, at("98.76.54.32:6881")), Some(0xec2d_7224));
        assert_eq!(
            peer_priority(me, at("123.213.32.234:6881")),
            Some(0x9956_8189)
        );
    }

    #[test]
    fn both_ends_agree() {
        for (a, b) in [
            ("123.213.32.10:1", "98.76.54.32:2"),
            ("10.0.0.1:6881", "10.0.0.1:6882"),
            ("[2001:db8::1]:1", "[2001:db8:0:1::5]:2"),
            ("1.2.3.4:5", "[::ffff:1.2.9.9]:6"),
        ] {
            let (a, b) = (at(a), at(b));
            assert_eq!(peer_priority(a, b), peer_priority(b, a));
            assert!(peer_priority(a, b).is_some());
        }
        assert_eq!(peer_priority(at("1.2.3.4:5"), at("[2001:db8::1]:5")), None);
    }

    #[test]
    fn ipv6_mask_grows_with_the_shared_prefix() {
        // Same /48: the 7th byte counts whole, so a change in it changes the priority...
        let me = at("[2001:db8:1:ff00::1]:1");
        let p = |s| peer_priority(me, at(s)).unwrap();
        assert_ne!(p("[2001:db8:1:aa00::1]:1"), p("[2001:db8:1:ab00::1]:1"));
        // ...while in another /48 only its 0x55 bits do.
        assert_eq!(p("[2001:db8:2:aa00::1]:1"), p("[2001:db8:2:8800::1]:1"));
    }
}
