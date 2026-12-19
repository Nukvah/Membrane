//! The torrent's content, made up from a seed so nothing is stored: every byte comes from its
//! offset. Also bencode and the made-up `.torrent` file.

pub fn splitmix(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Fills `buf` with the bytes at `offset` in the torrent made from `seed`.
pub fn fill(seed: u64, offset: u64, buf: &mut [u8]) {
    let mut o = offset;
    let mut i = 0;
    while i < buf.len() {
        let word = splitmix(seed ^ (o >> 3)).to_le_bytes();
        let start = (o & 7) as usize;
        let n = (8 - start).min(buf.len() - i);
        buf[i..i + n].copy_from_slice(&word[start..start + n]);
        i += n;
        o += n as u64;
    }
}

/// A seeded random number generator, so a scenario is the same every run.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(splitmix(seed ^ 0x5EED))
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        splitmix(self.0)
    }
    /// In [0, 1).
    pub fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.f64()
    }
    /// Spread evenly on a log scale, as peer speeds are.
    pub fn log_range(&mut self, lo: f64, hi: f64) -> f64 {
        (lo.ln() + (hi.ln() - lo.ln()) * self.f64()).exp()
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
    pub fn chance(&mut self, p: f64) -> bool {
        self.f64() < p
    }
}

pub enum B {
    Int(i64),
    Bytes(Vec<u8>),
    List(Vec<B>),
    Dict(Vec<(&'static str, B)>),
}

impl B {
    pub fn str(s: &str) -> B {
        B::Bytes(s.as_bytes().to_vec())
    }

    pub fn encode(&self, out: &mut Vec<u8>) {
        match self {
            B::Int(i) => out.extend(format!("i{i}e").bytes()),
            B::Bytes(b) => {
                out.extend(format!("{}:", b.len()).bytes());
                out.extend(b);
            }
            B::List(l) => {
                out.push(b'l');
                l.iter().for_each(|v| v.encode(out));
                out.push(b'e');
            }
            B::Dict(d) => {
                let mut d: Vec<_> = d.iter().collect();
                d.sort_by_key(|(k, _)| *k);
                out.push(b'd');
                for (k, v) in d {
                    B::str(k).encode(out);
                    v.encode(out);
                }
                out.push(b'e');
            }
        }
    }

    pub fn to_vec(&self) -> Vec<u8> {
        let mut v = Vec::new();
        self.encode(&mut v);
        v
    }
}

/// The `.torrent` file, the info dictionary (for peers that hand out metadata) and the
/// info hash.
pub fn torrent(
    seed: u64,
    name: &str,
    size: u64,
    piece_len: u32,
    announce: &str,
    url_list: Option<&str>,
) -> (Vec<u8>, Vec<u8>, [u8; 20]) {
    let pieces = size.div_ceil(u64::from(piece_len));
    let mut hashes = Vec::with_capacity(pieces as usize * 20);
    let mut buf = vec![0u8; piece_len as usize];
    for p in 0..pieces {
        let off = p * u64::from(piece_len);
        let len = (size - off).min(u64::from(piece_len)) as usize;
        fill(seed, off, &mut buf[..len]);
        hashes.extend(sha1_smol::Sha1::from(&buf[..len]).digest().bytes());
    }
    let info = B::Dict(vec![
        ("name", B::str(name)),
        ("length", B::Int(size as i64)),
        ("piece length", B::Int(i64::from(piece_len))),
        ("pieces", B::Bytes(hashes)),
    ]);
    let info_bytes = info.to_vec();
    let hash = sha1_smol::Sha1::from(&info_bytes).digest().bytes();
    let mut top = vec![("announce", B::str(announce)), ("info", info)];
    if let Some(u) = url_list {
        top.push(("url-list", B::str(u)));
    }
    let meta = B::Dict(top);
    (meta.to_vec(), info_bytes, hash)
}

/// A decoded bencode value, as much as the extension messages need.
#[derive(Debug, PartialEq)]
pub enum V {
    Int(i64),
    Bytes(Vec<u8>),
    List(Vec<V>),
    Dict(Vec<(Vec<u8>, V)>),
}

impl V {
    pub fn get(&self, key: &str) -> Option<&V> {
        match self {
            V::Dict(d) => d.iter().find(|(k, _)| k == key.as_bytes()).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn bytes(&self) -> Option<&[u8]> {
        match self {
            V::Bytes(b) => Some(b),
            _ => None,
        }
    }

    pub fn int(&self) -> Option<i64> {
        match self {
            V::Int(i) => Some(*i),
            _ => None,
        }
    }
}

/// Decodes one value at the start of `b`; returns it and the bytes it took.
pub fn decode(b: &[u8]) -> Option<(V, usize)> {
    match *b.first()? {
        b'i' => {
            let end = b.iter().position(|&c| c == b'e')?;
            let n = std::str::from_utf8(&b[1..end]).ok()?.parse().ok()?;
            Some((V::Int(n), end + 1))
        }
        b'l' | b'd' => {
            let dict = b[0] == b'd';
            let mut at = 1;
            let (mut list, mut items) = (Vec::new(), Vec::new());
            while *b.get(at)? != b'e' {
                if dict {
                    let (k, n) = decode(&b[at..])?;
                    at += n;
                    let V::Bytes(k) = k else { return None };
                    let (v, n) = decode(&b[at..])?;
                    at += n;
                    items.push((k, v));
                } else {
                    let (v, n) = decode(&b[at..])?;
                    at += n;
                    list.push(v);
                }
            }
            Some((if dict { V::Dict(items) } else { V::List(list) }, at + 1))
        }
        b'0'..=b'9' => {
            let colon = b.iter().position(|&c| c == b':')?;
            let len: usize = std::str::from_utf8(&b[..colon]).ok()?.parse().ok()?;
            let bytes = b.get(colon + 1..colon + 1 + len)?;
            Some((V::Bytes(bytes.to_vec()), colon + 1 + len))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_is_the_same_whatever_the_start() {
        let mut whole = vec![0u8; 100];
        fill(7, 3, &mut whole);
        let mut part = vec![0u8; 50];
        fill(7, 53, &mut part);
        assert_eq!(&whole[50..], &part[..]);
    }

    #[test]
    fn decodes_what_it_encodes() {
        let b = B::Dict(vec![
            ("m", B::Dict(vec![("ut_metadata", B::Int(3))])),
            ("v", B::str("x")),
        ]);
        let enc = b.to_vec();
        let (v, n) = decode(&enc).unwrap();
        assert_eq!(n, enc.len());
        assert_eq!(
            v.get("m")
                .and_then(|m| m.get("ut_metadata"))
                .and_then(V::int),
            Some(3)
        );
        assert_eq!(decode(b"li1ei2ee").unwrap().1, 8);
    }
}
