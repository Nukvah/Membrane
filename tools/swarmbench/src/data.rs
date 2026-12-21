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
    /// A dictionary with keys made at run time (file names, Merkle roots).
    Map(Vec<(Vec<u8>, B)>),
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
            B::Map(d) => {
                let mut d: Vec<_> = d.iter().collect();
                d.sort_by(|a, b| a.0.cmp(&b.0));
                out.push(b'd');
                for (k, v) in d {
                    B::Bytes(k.clone()).encode(out);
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

/// Which BitTorrent version the made-up torrent is (BEP 52).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Version {
    /// SHA-1 piece hashes only.
    #[default]
    V1,
    /// A Merkle tree per file only; the wire uses the SHA-256 info hash cut to 20 bytes.
    V2,
    /// Both: the wire uses the v1 info hash.
    Hybrid,
}

/// The made-up `.torrent` file and what the peers need to stand for it.
pub struct Torrent {
    pub file: Vec<u8>,
    /// The info dictionary, for peers that hand out metadata.
    pub info: Vec<u8>,
    /// The info hash on the wire: v1, or the v2 one cut to 20 bytes for a v2-only torrent.
    pub info_hash: [u8; 20],
    /// The whole v2 info hash, for a `btmh` magnet link.
    pub info_hash_v2: Option<[u8; 32]>,
    /// The file's Merkle tree from the piece layer up (padded to a power of two), for
    /// answering hash requests: `tree[0]` is the piece layer, the last level the root.
    pub tree: Vec<Vec<[u8; 32]>>,
}

const BLOCK_LEN: usize = 16 * 1024;

fn sha256(b: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(b).into()
}

pub fn hash_pair(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let mut buf = [0u8; 64];
    buf[..32].copy_from_slice(a);
    buf[32..].copy_from_slice(b);
    sha256(&buf)
}

/// The root of `levels` levels of all-zero leaves: the pad of a piece layer.
pub fn zero_root(levels: u32) -> [u8; 32] {
    (0..levels).fold([0; 32], |h, _| hash_pair(&h, &h))
}

/// The tree over `nodes`, padded to a power of two with `pad` (itself hashed up a level at
/// a time): every level, the root last.
fn tree_over(nodes: Vec<[u8; 32]>, pad: [u8; 32]) -> Vec<Vec<[u8; 32]>> {
    let width = nodes.len().next_power_of_two();
    let mut level = nodes;
    level.resize(width, pad);
    let mut out = vec![level];
    while out.last().unwrap().len() > 1 {
        let up = out
            .last()
            .unwrap()
            .chunks(2)
            .map(|p| hash_pair(&p[0], &p[1]))
            .collect();
        out.push(up);
    }
    out
}

/// The `.torrent` file of `version`, the info dictionary (for peers that hand out
/// metadata) and the info hashes.
pub fn torrent(
    seed: u64,
    name: &str,
    size: u64,
    piece_len: u32,
    announce: &str,
    url_list: Option<&str>,
    version: Version,
) -> Torrent {
    let pieces = size.div_ceil(u64::from(piece_len));
    let mut hashes = Vec::with_capacity(pieces as usize * 20);
    let mut layer = Vec::with_capacity(pieces as usize);
    let blocks_per_piece = piece_len as usize / BLOCK_LEN;
    let piece_levels = blocks_per_piece.trailing_zeros();
    let mut buf = vec![0u8; piece_len as usize];
    for p in 0..pieces {
        let off = p * u64::from(piece_len);
        let len = (size - off).min(u64::from(piece_len)) as usize;
        fill(seed, off, &mut buf[..len]);
        if version != Version::V2 {
            hashes.extend(sha1_smol::Sha1::from(&buf[..len]).digest().bytes());
        }
        if version != Version::V1 {
            // Leaves past the end of the file are zeros, not hashes of zeros (BEP 52).
            let leaves = buf[..len].chunks(BLOCK_LEN).map(sha256).collect();
            let mut t = tree_over(leaves, [0; 32]);
            while t.len() <= piece_levels as usize {
                let top = *t.last().unwrap().last().unwrap();
                let pad = zero_root(t.len() as u32 - 1);
                t.push(vec![hash_pair(&top, &pad)]);
            }
            layer.push(t[piece_levels as usize][0]);
        }
    }
    let tree = if version == Version::V1 {
        Vec::new()
    } else {
        tree_over(layer.clone(), zero_root(piece_levels))
    };
    let mut info = vec![
        ("name", B::str(name)),
        ("piece length", B::Int(i64::from(piece_len))),
    ];
    if version != Version::V2 {
        info.push(("length", B::Int(size as i64)));
        info.push(("pieces", B::Bytes(hashes)));
    }
    if version != Version::V1 {
        let root = tree.last().unwrap()[0];
        let leaf = B::Dict(vec![
            ("length", B::Int(size as i64)),
            ("pieces root", B::Bytes(root.to_vec())),
        ]);
        info.push(("meta version", B::Int(2)));
        info.push((
            "file tree",
            B::Map(vec![(
                name.as_bytes().to_vec(),
                B::Map(vec![(Vec::new(), leaf)]),
            )]),
        ));
    }
    let info = B::Dict(info);
    let info_bytes = info.to_vec();
    let v2 = (version != Version::V1).then(|| sha256(&info_bytes));
    let info_hash = match (version, v2) {
        (Version::V2, Some(h)) => h[..20].try_into().unwrap(),
        _ => sha1_smol::Sha1::from(&info_bytes).digest().bytes(),
    };
    let mut top = vec![("announce", B::str(announce)), ("info", info)];
    if let Some(u) = url_list {
        top.push(("url-list", B::str(u)));
    }
    if let (Some(root), true) = (tree.last(), pieces > 1) {
        let flat: Vec<u8> = layer.iter().flatten().copied().collect();
        top.push((
            "piece layers",
            B::Map(vec![(root[0].to_vec(), B::Bytes(flat))]),
        ));
    }
    Torrent {
        file: B::Dict(top).to_vec(),
        info: info_bytes,
        info_hash,
        info_hash_v2: v2,
        tree,
    }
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
