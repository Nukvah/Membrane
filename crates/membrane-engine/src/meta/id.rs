//! Ids: a 20-byte v1 info hash or peer id, and a 32-byte v2 info hash.

use std::{fmt, str::FromStr};

/// An info hash (SHA-1 of a torrent's info dict) or a peer id.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Id20(pub [u8; 20]);

impl Id20 {
    pub const fn new(b: [u8; 20]) -> Self {
        Self(b)
    }

    pub fn from_bytes(b: &[u8]) -> anyhow::Result<Self> {
        Ok(Self(b.try_into().map_err(|_| {
            anyhow::anyhow!("an id is 20 bytes, not {}", b.len())
        })?))
    }

    /// Lowercase hex, as in magnet links and file names.
    pub fn as_string(&self) -> String {
        hex::encode(self.0)
    }
}

/// Hex, like `as_string` (file names use `{:?}`).
impl fmt::Debug for Id20 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Display for Id20 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// 40 hex digits, or 32 base32 letters (older magnet links).
impl FromStr for Id20 {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut out = [0u8; 20];
        match s.len() {
            40 => hex::decode_to_slice(s, &mut out)?,
            32 => {
                out = base32(s.as_bytes())
                    .ok_or_else(|| anyhow::anyhow!("bad base32 info hash {s:?}"))?
            }
            n => anyhow::bail!(
                "an info hash is 40 hex digits or 32 base32 letters, not {n} characters"
            ),
        }
        Ok(Self(out))
    }
}

/// RFC 4648 base32, 32 letters to 20 bytes; either case.
fn base32(s: &[u8]) -> Option<[u8; 20]> {
    let mut out = [0u8; 20];
    let (mut acc, mut bits, mut at) = (0u64, 0u32, 0usize);
    for &c in s {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a',
            b'2'..=b'7' => c - b'2' + 26,
            _ => return None,
        };
        acc = (acc << 5) | v as u64;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out[at] = (acc >> bits) as u8;
            at += 1;
        }
    }
    Some(out)
}

/// As a hex string; reads a hex string or 20 raw bytes.
impl serde::Serialize for Id20 {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.as_string())
    }
}

impl<'de> serde::Deserialize<'de> for Id20 {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl serde::de::Visitor<'_> for V {
            type Value = Id20;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an info hash")
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Id20, E> {
                v.parse().map_err(E::custom)
            }
            fn visit_bytes<E: serde::de::Error>(self, v: &[u8]) -> Result<Id20, E> {
                Id20::from_bytes(v).map_err(E::custom)
            }
        }
        d.deserialize_any(V)
    }
}

/// A BitTorrent v2 info hash: the SHA-256 of a torrent's info dict.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Id32(pub [u8; 32]);

impl Id32 {
    /// The first 20 bytes: what the handshake, trackers and the DHT use for a v2 torrent.
    pub fn truncate(&self) -> Id20 {
        Id20(self.0[..20].try_into().expect("20 of 32 bytes"))
    }

    pub fn as_string(&self) -> String {
        hex::encode(self.0)
    }
}

impl fmt::Debug for Id32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_string())
    }
}

impl fmt::Display for Id32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_hex_and_base32() {
        let hex: Id20 = "c12fe1c06bba254a9dc9f519b335aa7c1367a88a".parse().unwrap();
        let b32: Id20 = "YEX6DQDLXISUVHOJ6UM3GNNKPQJWPKEK".parse().unwrap();
        assert_eq!(hex, b32);
        assert_eq!(hex.as_string(), "c12fe1c06bba254a9dc9f519b335aa7c1367a88a");
        assert_eq!(format!("{hex:?}"), hex.as_string());
        assert!("zz".parse::<Id20>().is_err());
        assert!("YEX6DQDLXISUVHOJ6UM3GNNKPQJWPKE1".parse::<Id20>().is_err());
    }
}
