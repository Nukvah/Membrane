//! Piece layers from peers (BEP 52 hash request, hashes and hash reject): answering a peer's
//! request from the layers we have, and putting together the layers a v2 torrent lacks from
//! the answers, each checked against its file's root.
//!
//! A request names a file by its root, a layer of its tree (`base`, 0 for the 16 KiB
//! leaves), a range of that layer and how many layers of proof to add. Proof layers count
//! as libtorrent counts them: from the layer above `base`, so the first `log2(count) - 1`
//! give no hash (the range's own nodes prove them); then one uncle per layer.

use std::collections::{HashMap, HashSet};

use bytes::Bytes;

use super::torrent::PieceLayer;
use super::{MetaError, TorrentInfo, merkle};
use crate::bencode::{self, Encoder};

/// The most hashes answered or asked for in one message (16 KiB of them): with proof, the
/// message still fits a connection's buffer.
pub const MAX_HASHES: u32 = 512;

/// A range of one layer of a file's tree, asked for, answered or refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HashRequest {
    /// The file's `pieces root`.
    pub root: [u8; 32],
    /// The layer: 0 for the 16 KiB leaves.
    pub base: u32,
    /// The first node of the range, in the layer.
    pub index: u32,
    /// Nodes in the range.
    pub count: u32,
    pub proof_layers: u32,
}

impl HashRequest {
    /// Hashes an answer carries: the range, then one uncle per proof layer above it.
    pub fn answer_len(&self) -> usize {
        let uncles = (self.proof_layers + 1).saturating_sub(self.count.trailing_zeros());
        (self.count + uncles) as usize * merkle::HASH_LEN
    }
}

impl PieceLayer {
    /// The node `levels` above the piece layer, `j`-th of its level.
    fn node(&self, levels: u32, j: usize, pad: [u8; 32]) -> [u8; 32] {
        let n = self.hashes.len() / merkle::HASH_LEN;
        let width = n.next_power_of_two();
        if levels >= merkle::UPPER_FROM {
            let before: usize = (merkle::UPPER_FROM..levels).map(|l| width >> l).sum();
            if let Some(h) = self.upper.get(before + j) {
                return *h;
            }
        }
        let start = (j << levels).min(n) * merkle::HASH_LEN;
        let end = ((j + 1) << levels).min(n) * merkle::HASH_LEN;
        merkle::subtree_root(&self.hashes[start..end], pad, levels)
    }
}

impl TorrentInfo {
    /// The answer to a peer's hash request: the range and its proof. `None` to refuse it:
    /// not one of our files' piece layers, or out of range. Only ranges of the piece layer
    /// are answered (the leaves aren't kept), [`MAX_HASHES`] at most.
    pub fn answer_hashes(&self, q: &HashRequest) -> Option<Vec<u8>> {
        let c = self.v2_check.0.load();
        let layer = c.as_ref()?.layers.layer(&q.root)?;
        let piece_levels = merkle::piece_levels(self.lengths().default_piece_length());
        let n = layer.hashes.len() / merkle::HASH_LEN;
        let width = n.next_power_of_two();
        let depth = width.trailing_zeros();
        let ok = q.base == piece_levels
            && q.count.is_power_of_two()
            && (2..=MAX_HASHES).contains(&q.count)
            && q.count as usize <= width
            && q.index.is_multiple_of(q.count)
            && (q.index as usize) < width
            && q.proof_layers < depth;
        if !ok {
            return None;
        }
        let pad = merkle::zero_root(piece_levels);
        let mut out = Vec::with_capacity(q.answer_len());
        let (from, to) = (q.index as usize, (q.index + q.count) as usize);
        for i in from..to {
            match layer.hashes.get(i * 32..i * 32 + 32) {
                Some(h) => out.extend_from_slice(h),
                None => out.extend_from_slice(&pad),
            }
        }
        for level in q.count.trailing_zeros()..=q.proof_layers {
            out.extend_from_slice(&layer.node(level, (from >> level) ^ 1, pad));
        }
        Some(out)
    }
}

/// The piece layers a v2 torrent lacks, put together from peers' answers.
#[derive(Debug, Default)]
pub struct LayersWanted {
    files: Vec<Wanted>,
    /// Place in `files` by root: a torrent can have hundreds of thousands.
    index: HashMap<[u8; 32], usize>,
    /// Requests not answered yet.
    left: usize,
    base: u32,
}

#[derive(Debug)]
struct Wanted {
    root: [u8; 32],
    pieces: u32,
    /// Levels of the tree above the piece layer.
    depth: u32,
    /// Hashes asked for at once: the whole layer, or [`MAX_HASHES`].
    count: u32,
    hashes: Vec<u8>,
    /// Which ranges of `count` came.
    got: Vec<bool>,
}

impl LayersWanted {
    /// What `info` lacks: a layer for each file bigger than a piece, once per root (v2 and
    /// hybrid torrents).
    pub fn of(info: &TorrentInfo) -> Self {
        let piece_length = info.lengths().default_piece_length();
        let have = |root: &[u8; 32]| {
            info.v2_check
                .0
                .load()
                .as_ref()
                .is_some_and(|c| c.layers.get(root).is_some())
        };
        let mut files: Vec<Wanted> = Vec::new();
        let mut index = HashMap::new();
        if info.is_v2() {
            for f in info.iter_file_details() {
                let Some(root) = f.pieces_root() else {
                    continue;
                };
                if f.len <= piece_length as u64 || have(root) || index.contains_key(root) {
                    continue;
                }
                let pieces = f.len.div_ceil(piece_length as u64) as u32;
                let width = pieces.next_power_of_two();
                let count = width.min(MAX_HASHES);
                index.insert(*root, files.len());
                files.push(Wanted {
                    root: *root,
                    pieces,
                    depth: width.trailing_zeros(),
                    count,
                    hashes: Vec::new(),
                    got: vec![false; pieces.div_ceil(count) as usize],
                });
            }
        }
        Self {
            left: files.iter().map(|w| w.got.len()).sum(),
            files,
            index,
            base: merkle::piece_levels(piece_length),
        }
    }

    pub fn is_done(&self) -> bool {
        self.left == 0
    }

    /// Bytes of hashes all the layers take.
    pub fn bytes(&self) -> u64 {
        self.files
            .iter()
            .map(|w| u64::from(w.pieces) * merkle::HASH_LEN as u64)
            .sum()
    }

    /// The requests for every range that hasn't come yet.
    pub fn requests(&self) -> Vec<HashRequest> {
        let mut out = Vec::new();
        for w in &self.files {
            for (i, _) in w.got.iter().enumerate().filter(|(_, g)| !**g) {
                out.push(HashRequest {
                    root: w.root,
                    base: self.base,
                    index: i as u32 * w.count,
                    count: w.count,
                    // Uncles all the way up to below the root.
                    proof_layers: w.depth - 1,
                });
            }
        }
        out
    }

    /// Takes a peer's answer to one of [`Self::requests`]. An answer that doesn't prove out
    /// to the file's root is an error: the peer sent wrong hashes.
    pub fn add(&mut self, q: &HashRequest, hashes: &[u8]) -> Result<(), MetaError> {
        let base = self.base;
        let Some(&at) = self.index.get(&q.root) else {
            return Ok(());
        };
        let w = &mut self.files[at];
        let asked = q.base == base
            && q.count == w.count
            && q.proof_layers == w.depth - 1
            && q.index.is_multiple_of(w.count);
        let slot = (q.index / w.count) as usize;
        if !asked || w.got.get(slot) != Some(&false) {
            return Ok(());
        }
        let wrong = || MetaError::BadField("hashes from a peer");
        if hashes.len() != q.answer_len() {
            return Err(wrong());
        }
        let (range, uncles) = hashes.split_at(w.count as usize * merkle::HASH_LEN);
        if merkle::root_from_proof(range, q.index, uncles) != w.root {
            return Err(wrong());
        }
        if w.hashes.is_empty() {
            w.hashes = vec![0; w.pieces as usize * merkle::HASH_LEN];
        }
        let from = q.index as usize * merkle::HASH_LEN;
        let to = (from + range.len()).min(w.hashes.len());
        w.hashes[from..to].copy_from_slice(&range[..to - from]);
        w.got[slot] = true;
        self.left -= 1;
        Ok(())
    }

    /// The layers, by root, once [`Self::is_done`].
    pub fn into_layers(self) -> Vec<([u8; 32], Vec<u8>)> {
        self.files.into_iter().map(|w| (w.root, w.hashes)).collect()
    }
}

/// `torrent` (a whole .torrent file) with these piece layers added to the ones it has.
pub fn with_piece_layers(
    torrent: &[u8],
    layers: &[([u8; 32], Vec<u8>)],
) -> Result<Bytes, MetaError> {
    let given: HashSet<&[u8]> = layers.iter().map(|(r, _)| &r[..]).collect();
    let mut entries: Vec<(&[u8], &[u8])> = Vec::new();
    let mut all: Vec<(&[u8], &[u8])> = Vec::new();
    bencode::for_each_entry::<MetaError>(torrent, |k, v| {
        if k != b"piece layers" {
            entries.push((k, v));
            return Ok(());
        }
        bencode::for_each_entry::<MetaError>(v, |root, layer| {
            let layer = bencode::decode(layer)?
                .bytes()
                .ok_or(MetaError::BadField("piece layers"))?;
            if !given.contains(root) {
                all.push((root, layer));
            }
            Ok(())
        })?;
        Ok(())
    })?;
    all.extend(layers.iter().map(|(r, l)| (&r[..], &l[..])));
    all.sort_by_key(|(root, _)| *root);
    // Writing to a Vec doesn't fail.
    let mut field = Vec::new();
    let _ = field.dict();
    for (root, layer) in all {
        let _ = field.bytes(root);
        let _ = field.bytes(layer);
    }
    let _ = field.end();
    entries.push((b"piece layers", &field));
    entries.sort_by_key(|(k, _)| *k);
    let mut out = Vec::with_capacity(torrent.len() + field.len());
    let _ = out.dict();
    for (k, v) in entries {
        let _ = out.bytes(k);
        let _ = out.raw(v);
    }
    let _ = out.end();
    Ok(out.into())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::meta::{CreateTorrentOptions, TorrentVersion, create_torrent, torrent_from_bytes};

    /// A v2 torrent of one file of `pieces` 16 KiB pieces and a bit, made by us.
    pub(crate) fn made(pieces: usize) -> (tempfile::TempDir, Bytes) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Atlas.bin");
        let data: Vec<u8> = (0..pieces * 16384 - 900).map(|i| (i % 253) as u8).collect();
        std::fs::write(&path, data).unwrap();
        let opts = CreateTorrentOptions {
            piece_length: Some(16384),
            version: TorrentVersion::V2,
            ..Default::default()
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let t = rt
            .block_on(async { create_torrent(&path, opts, &crate::tasks::Blocking::new(1)).await })
            .unwrap()
            .as_bytes()
            .unwrap();
        (dir, t)
    }

    pub(crate) fn without_layers(t: &[u8]) -> Bytes {
        let mut out = Vec::new();
        let _ = out.dict();
        bencode::for_each_entry::<MetaError>(t, |k, v| {
            if k != b"piece layers" {
                let _ = out.bytes(k);
                let _ = out.raw(v);
            }
            Ok(())
        })
        .unwrap();
        let _ = out.end();
        out.into()
    }

    pub(crate) fn info_of(t: &Bytes) -> TorrentInfo {
        let info = torrent_from_bytes(t).unwrap().info;
        info.attach_piece_layers(super::super::PieceLayers::from_torrent(t, &info).unwrap());
        info
    }

    /// Fetches every layer `bare` lacks from `seed`, as a peer would.
    fn fetch(seed: &TorrentInfo, bare: &TorrentInfo) -> LayersWanted {
        let mut want = LayersWanted::of(bare);
        for q in want.requests() {
            let answer = seed.answer_hashes(&q).expect("answered");
            want.add(&q, &answer).unwrap();
        }
        want
    }

    #[test]
    fn layers_come_from_a_peer_whole_or_in_proven_ranges() {
        // 3 pieces: one request for all 4; 1300: three of 512, with proof.
        for pieces in [3, 1300] {
            let (_dir, t) = made(pieces);
            let seed = info_of(&t);
            let bare_bytes = without_layers(&t);
            let bare = info_of(&bare_bytes);
            assert!(!bare.has_all_piece_layers());
            let want = LayersWanted::of(&bare);
            assert_eq!(want.requests().len(), pieces.div_ceil(512));
            assert_eq!(want.bytes(), pieces as u64 * 32);
            let want = fetch(&seed, &bare);
            assert!(want.is_done());
            let back = with_piece_layers(&bare_bytes, &want.into_layers()).unwrap();
            assert_eq!(back, t, "{pieces} pieces");
            assert!(info_of(&back).has_all_piece_layers());
        }
    }

    #[test]
    fn wrong_hashes_are_refused_and_bad_requests_rejected() {
        let (_dir, t) = made(1300);
        let seed = info_of(&t);
        let bare = info_of(&without_layers(&t));
        let mut want = LayersWanted::of(&bare);
        let q = want.requests()[1];
        let mut answer = seed.answer_hashes(&q).unwrap();
        // 512 hashes and uncles at levels 9 and 10.
        assert_eq!(answer.len(), (512 + 2) * 32);
        answer[40] ^= 1;
        assert!(want.add(&q, &answer).is_err());
        assert!(want.add(&q, &answer[..100]).is_err());
        let ok = |q: HashRequest| seed.answer_hashes(&q).is_some();
        assert!(ok(q));
        assert!(!ok(HashRequest { base: 1, ..q }));
        assert!(!ok(HashRequest {
            count: 1024,
            index: 0,
            ..q
        }));
        assert!(!ok(HashRequest { count: 3, ..q }));
        assert!(!ok(HashRequest { index: 100, ..q }));
        assert!(!ok(HashRequest { index: 2048, ..q }));
        assert!(!ok(HashRequest {
            proof_layers: 11,
            ..q
        }));
        assert!(!ok(HashRequest { root: [7; 32], ..q }));
        // What libtorrent answers to ranges of 2 and 4 (counted by hand there).
        let small = |index, count, proof_layers| {
            seed.answer_hashes(&HashRequest {
                index,
                count,
                proof_layers,
                ..q
            })
            .map(|a| a.len() / 32)
        };
        assert_eq!(small(0, 2, 1), Some(3));
        assert_eq!(small(4, 4, 2), Some(5));
        assert_eq!(small(0, 4, 0), Some(4));
    }

    #[test]
    fn many_files_do_not_take_minutes() {
        // Looking each file up among the others is 5 billion comparisons for 100,000 files.
        const FILES: usize = 100_000;
        let mut info = b"d9:file treed1:ad".to_vec();
        for n in 0..FILES {
            info.extend(format!("6:{n:06}d0:d6:lengthi20000e11:pieces root32:{n:032}ee").bytes());
        }
        info.extend(b"ee12:meta versioni2e4:name8:Starfall12:piece lengthi16384ee");
        let started = std::time::Instant::now();
        let info = TorrentInfo::from_bytes(info.into()).unwrap();
        let wanted = LayersWanted::of(&info);
        assert_eq!(wanted.requests().len(), FILES);
        assert!(!wanted.is_done());
        assert!(started.elapsed() < std::time::Duration::from_secs(30));
    }
}
