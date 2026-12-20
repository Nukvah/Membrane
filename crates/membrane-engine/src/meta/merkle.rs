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
}
