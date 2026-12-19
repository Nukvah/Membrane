//! The bloom filters of a DHT scrape (BEP 33): 2048 bits, two bits set per address, and
//! the swarm's size estimated from the bits left clear. Filters from several nodes are
//! joined by OR, which counts each address once.

use std::net::IpAddr;

use super::krpc::BLOOM_BYTES;

const M: f64 = (BLOOM_BYTES * 8) as f64;
const K: f64 = 2.0;

#[derive(Clone, PartialEq, Eq)]
pub struct Bloom(pub [u8; BLOOM_BYTES]);

impl Default for Bloom {
    fn default() -> Self {
        Self([0; BLOOM_BYTES])
    }
}

impl std::fmt::Debug for Bloom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Bloom(~{:.0})", self.estimate())
    }
}

impl Bloom {
    fn indexes(ip: IpAddr) -> [usize; 2] {
        let hash = match ip {
            IpAddr::V4(a) => crate::meta::sha1::sha1(&a.octets()),
            IpAddr::V6(a) => crate::meta::sha1::sha1(&a.octets()),
        };
        let at = |i: usize| (usize::from(hash[i]) | usize::from(hash[i + 1]) << 8) % M as usize;
        [at(0), at(2)]
    }

    pub fn insert(&mut self, ip: IpAddr) {
        for i in Self::indexes(ip) {
            self.0[i / 8] |= 1 << (i % 8);
        }
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        Self::indexes(ip)
            .iter()
            .all(|&i| self.0[i / 8] & (1 << (i % 8)) != 0)
    }

    pub fn union(&mut self, other: &[u8; BLOOM_BYTES]) {
        for (a, b) in self.0.iter_mut().zip(other) {
            *a |= b;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|&b| b == 0)
    }

    /// How many addresses it holds, about (BEP 33's formula). Past ~6000 it says little.
    pub fn estimate(&self) -> f64 {
        let zeros: u32 = self.0.iter().map(|b| b.count_zeros()).sum();
        // BEP 33 caps the zeros at m - 1, which makes an empty filter read 0.5.
        if f64::from(zeros) >= M {
            return 0.0;
        }
        let c = f64::from(zeros);
        (c / M).ln() / (K * (1.0 - 1.0 / M).ln())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    // BEP 33's test vector.
    #[test]
    fn bep33_test_vector() {
        let mut b = Bloom::default();
        for i in 0..=255u8 {
            b.insert(IpAddr::V4(Ipv4Addr::new(192, 0, 2, i)));
        }
        for i in 0..=0x3E7u16 {
            b.insert(IpAddr::V6(Ipv6Addr::new(0x2001, 0xDB8, 0, 0, 0, 0, 0, i)));
        }
        let want = "F6C3F5EAA07FFD91BDE89F777F26FB2BFF37BDB8FB2BBAA2FD3DDDE7BACFFF75EE7CCBAE\
                    FE5EEDB1FBFAFF67F6ABFF5E43DDBCA3FD9B9FFDF4FFD3E9DFF12D1BDF59DB53DBE9FA5B\
                    7FF3B8FDFCDE1AFB8BEDD7BE2F3EE71EBBBFE93BCDEEFE148246C2BC5DBFF7E7EFDCF24F\
                    D8DC7ADFFD8FFFDFDDFFF7A4BBEEDF5CB95CE81FC7FCFF1FF4FFFFDFE5F7FDCBB7FD79B3\
                    FA1FC77BFE07FFF905B7B7FFC7FEFEFFE0B8370BB0CD3F5B7F2BD93FEB4386CFDD6F7FD5\
                    BFAF2E9EBFFFFEECD67ADBF7C67F17EFD5D75EBA6FFEBA7FFF47A91EB1BFBB53E8ABFB57\
                    62ABE8FF237279BFEFBFEEF5FFC5FEBFDFE5ADFFADFEE1FB737FFFFBFD9F6AEFFEEE76B6\
                    FD8F72EF";
        let got: String = b.0.iter().map(|x| format!("{x:02X}")).collect();
        assert_eq!(got, want);
        assert!((b.estimate() - 1224.9308).abs() < 0.001, "{}", b.estimate());
        assert!(b.contains(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7))));
    }

    #[test]
    fn union_counts_each_address_once() {
        let ip = |i| IpAddr::V4(Ipv4Addr::new(10, 0, 0, i));
        let (mut a, mut b) = (Bloom::default(), Bloom::default());
        (0..50).for_each(|i| a.insert(ip(i)));
        (25..75).for_each(|i| b.insert(ip(i)));
        a.union(&b.0);
        assert!((a.estimate() - 75.0).abs() < 5.0, "{}", a.estimate());
        assert_eq!(Bloom::default().estimate(), 0.0);
    }
}
