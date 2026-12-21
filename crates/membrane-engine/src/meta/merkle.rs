//! BitTorrent v2 Merkle trees (BEP 52): each file's tree has a leaf per 16 KiB block, the
//! SHA-256 of that block. Leaves past the end of the file are 32 zero bytes, up to a power of
//! two. A torrent's piece layer is the layer of the tree whose nodes each cover one piece.

use super::{CHUNK_SIZE, sha256::Sha256};

pub const HASH_LEN: usize = 32;

pub fn hash_pair(a: &[u8], b: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(a);
    h.update(b);
    h.finish()
}

/// The root of a tree of `2^levels` zero leaves.
pub fn zero_root(levels: u32) -> [u8; 32] {
    (0..levels).fold([0; 32], |h, _| hash_pair(&h, &h))
}

/// The root over `hashes` (a layer of 32-byte nodes), padded to a power of two with `pad`.
/// `hashes` must not be empty.
pub fn root_of_layer(hashes: &[u8], pad: [u8; 32]) -> [u8; 32] {
    debug_assert!(!hashes.is_empty() && hashes.len().is_multiple_of(HASH_LEN));
    let mut layer: Vec<[u8; 32]> = hashes
        .chunks_exact(HASH_LEN)
        .map(|h| h.try_into().expect("32 bytes"))
        .collect();
    let mut pad = pad;
    while layer.len() > 1 {
        if !layer.len().is_multiple_of(2) {
            layer.push(pad);
        }
        for i in 0..layer.len() / 2 {
            layer[i] = hash_pair(&layer[2 * i], &layer[2 * i + 1]);
        }
        layer.truncate(layer.len() / 2);
        pad = hash_pair(&pad, &pad);
    }
    layer[0]
}

/// The leaf levels below one node of the piece layer: log2 of the blocks in a piece.
/// `piece_length` must be a power of two of at least 16 KiB.
pub fn piece_levels(piece_length: u32) -> u32 {
    (piece_length / CHUNK_SIZE).trailing_zeros()
}

/// The root a file's piece layer gives: the piece layer padded with the roots of all-zero
/// pieces.
pub fn root_of_piece_layer(layer: &[u8], piece_length: u32) -> [u8; 32] {
    root_of_layer(layer, zero_root(piece_levels(piece_length)))
}

/// The root of `2^levels` zero leaves' worth of `pad` nodes: `pad` hashed with itself
/// `levels` times.
pub fn pad_at(pad: [u8; 32], levels: u32) -> [u8; 32] {
    (0..levels).fold(pad, |h, _| hash_pair(&h, &h))
}

/// The root over `hashes`, padded with `pad` to exactly `2^levels` nodes (there must be no
/// more than that). An empty `hashes` gives the root of padding alone.
pub fn subtree_root(hashes: &[u8], pad: [u8; 32], levels: u32) -> [u8; 32] {
    let n = hashes.len() / HASH_LEN;
    debug_assert!(n <= 1 << levels);
    if n == 0 {
        return pad_at(pad, levels);
    }
    let up = n.next_power_of_two().trailing_zeros();
    let mut r = root_of_layer(hashes, pad);
    for l in up..levels {
        r = hash_pair(&r, &pad_at(pad, l));
    }
    r
}

/// The root of a tree from some of its nodes and the uncles (proof) above them: `hashes`
/// are `2^k` neighbouring nodes, the `index`-th of their layer onwards (a multiple of
/// `2^k`), and `uncles` the sibling of their subtree's root, then of its parent, and so on.
pub fn root_from_proof(hashes: &[u8], index: u32, uncles: &[u8]) -> [u8; 32] {
    let count = (hashes.len() / HASH_LEN) as u32;
    let mut r = root_of_layer(hashes, [0; 32]);
    let mut at = index / count.max(1);
    for u in uncles.chunks_exact(HASH_LEN) {
        r = if at.is_multiple_of(2) {
            hash_pair(&r, u)
        } else {
            hash_pair(u, &r)
        };
        at /= 2;
    }
    r
}

/// Levels of a piece layer's tree kept from this one up (counted from the piece layer):
/// the nodes a proof needs above a range of up to 512 piece hashes, the most asked at once.
pub const UPPER_FROM: u32 = 9;

/// The root of a piece layer's tree, padded with `pad`, and its nodes from [`UPPER_FROM`]
/// up to below the root, a level after the other.
pub fn layer_tree(layer: &[u8], pad: [u8; 32]) -> ([u8; 32], Vec<[u8; 32]>) {
    let mut level: Vec<[u8; 32]> = layer
        .chunks_exact(HASH_LEN)
        .map(|h| h.try_into().expect("32 bytes"))
        .collect();
    level.resize(level.len().next_power_of_two(), pad);
    let mut upper = Vec::new();
    let mut l = 0;
    while level.len() > 1 {
        if l >= UPPER_FROM {
            upper.extend_from_slice(&level);
        }
        for i in 0..level.len() / 2 {
            level[i] = hash_pair(&level[2 * i], &level[2 * i + 1]);
        }
        level.truncate(level.len() / 2);
        l += 1;
    }
    (level[0], upper)
}

/// The tree of `data` (a whole file) from its 16 KiB blocks: its piece layer and its root.
/// The piece layer is empty when the file fits in one piece; `None` for an empty file.
#[cfg(test)]
pub fn tree_of(data: &[u8], piece_length: u32) -> Option<(Vec<u8>, [u8; 32])> {
    if data.is_empty() {
        return None;
    }
    let leaves: Vec<u8> = data
        .chunks(CHUNK_SIZE as usize)
        .flat_map(super::sha256::sha256)
        .collect();
    let per_piece = (piece_length / CHUNK_SIZE) as usize * HASH_LEN;
    if data.len() <= piece_length as usize {
        // One piece: the root is over its blocks, padded to a power of two.
        return Some((Vec::new(), root_of_layer(&leaves, [0; 32])));
    }
    let layer: Vec<u8> = leaves
        .chunks(per_piece)
        .flat_map(|piece| {
            // A short last piece is padded with zero leaves to a full piece's worth.
            let mut p = piece.to_vec();
            p.resize(per_piece, 0);
            root_of_layer(&p, [0; 32])
        })
        .collect();
    let root = root_of_piece_layer(&layer, piece_length);
    Some((layer, root))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::sha256::sha256;

    #[test]
    fn small_trees_by_hand() {
        let a = sha256(&[1; 16384]);
        let b = sha256(&[2; 100]);
        // Two blocks: the root is their pair.
        let mut data = vec![1u8; 16384];
        data.extend_from_slice(&[2; 100]);
        assert_eq!(tree_of(&data, 65536).unwrap().1, hash_pair(&a, &b));
        // Three blocks: a fourth zero leaf.
        data.truncate(16384);
        data.extend_from_slice(&[1; 16384]);
        data.extend_from_slice(&[2; 100]);
        assert_eq!(
            tree_of(&data, 65536).unwrap().1,
            hash_pair(&hash_pair(&a, &a), &hash_pair(&b, &[0; 32]))
        );
        assert_eq!(zero_root(1), hash_pair(&[0; 32], &[0; 32]));
        assert_eq!(piece_levels(16384), 0);
        assert_eq!(piece_levels(4 << 20), 8);
    }

    #[test]
    fn piece_layer_root_matches_the_whole_tree() {
        // Five pieces of 32 KiB and a bit: the piece layer, padded to 8 with zero pieces,
        // gives the same root as the 16 KiB leaves padded to 16.
        let data: Vec<u8> = (0..5 * 32768 + 777).map(|i| (i % 251) as u8).collect();
        let (layer, root) = tree_of(&data, 32768).unwrap();
        assert_eq!(layer.len(), 6 * 32);
        let leaves: Vec<u8> = data.chunks(16384).flat_map(sha256).collect();
        assert_eq!(root, root_of_layer(&leaves, [0; 32]));
    }

    #[test]
    fn proofs_and_kept_nodes_match_the_tree() {
        // 1200 piece hashes: padded to 2048, kept levels from 9 (512 nodes wide) up.
        let pad = zero_root(1);
        let layer: Vec<u8> = (0..1200u32)
            .flat_map(|i| sha256(&i.to_le_bytes()))
            .collect();
        let root = root_of_layer(&layer, pad);
        let (r, upper) = layer_tree(&layer, pad);
        assert_eq!(r, root);
        // Levels 9 and 10: 4 + 2 nodes.
        assert_eq!(upper.len(), 6);
        assert_eq!(upper[0], subtree_root(&layer[..512 * 32], pad, 9));
        assert_eq!(upper[2], subtree_root(&layer[1024 * 32..], pad, 9));
        assert_eq!(upper[3], pad_at(pad, 9));
        assert_eq!(upper[5], subtree_root(&layer[1024 * 32..], pad, 10));
        // A range of 4 at 8, its uncles from level 2 up to below the root.
        let width = 2048usize;
        let node = |level: u32, j: usize| {
            let (a, b) = (j << level, (j + 1) << level);
            let a = (a * 32).min(layer.len());
            let b = (b * 32).min(layer.len());
            subtree_root(&layer[a..b], pad, level)
        };
        let uncles: Vec<u8> = (2..11).flat_map(|l| node(l, (8 >> l) ^ 1)).collect();
        assert_eq!(root_from_proof(&layer[8 * 32..12 * 32], 8, &uncles), root);
        assert_ne!(root_from_proof(&layer[12 * 32..16 * 32], 8, &uncles), root);
        assert_eq!(node(11, 0), root);
        assert_eq!(width.trailing_zeros(), 11);
    }
}
