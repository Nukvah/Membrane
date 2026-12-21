//! Checking a piece: SHA-1 for v1 and hybrid torrents; for v2-only torrents, the Merkle root
//! of the piece's 16 KiB blocks against the file's piece layer (BEP 52).
//!
//! A v2 piece holds bytes of one file only, then padding up to the piece's end. Padding isn't
//! hashed in v2; in v1 it is, as zeros.

use std::collections::HashSet;

use bytes::Bytes;

use super::{CHUNK_SIZE, MetaError, PieceLayers, TorrentInfo, merkle, sha1::Sha1, sha256::Sha256};
use crate::bencode;

/// Hashes a piece's bytes, given in order.
pub enum PieceHasher {
    V1(Sha1),
    V2 {
        /// One SHA-256 per full block so far.
        leaves: Vec<[u8; 32]>,
        block: Sha256,
        in_block: usize,
    },
}

impl PieceHasher {
    /// The next bytes of the piece; `padding` for bytes of a padding file.
    pub fn update(&mut self, mut data: &[u8], padding: bool) {
        match self {
            Self::V1(h) => h.update(data),
            Self::V2 { .. } if padding => {}
            Self::V2 {
                leaves,
                block,
                in_block,
            } => {
                while !data.is_empty() {
                    let n = data.len().min(CHUNK_SIZE as usize - *in_block);
                    block.update(&data[..n]);
                    *in_block += n;
                    data = &data[n..];
                    if *in_block == CHUNK_SIZE as usize {
                        leaves.push(std::mem::replace(block, Sha256::new()).finish());
                        *in_block = 0;
                    }
                }
            }
        }
    }
}

/// What a v2-only torrent needs to check its pieces: the piece layers, and the file each
/// piece belongs to.
#[derive(Debug, Clone)]
pub(super) struct V2Check {
    pub(super) layers: PieceLayers,
    /// First piece and index (in the file list) of each file with data, by first piece.
    starts: Vec<(u32, u32)>,
}

impl PieceLayers {
    /// The piece layers of a whole .torrent file, checked against `info`.
    pub fn from_torrent(torrent: &Bytes, info: &TorrentInfo) -> Result<Self, MetaError> {
        let mut found = None;
        bencode::for_each_entry::<MetaError>(torrent, |k, v| {
            if k == b"piece layers" && found.is_none() {
                found = Some(v);
            }
            Ok(())
        })?;
        let v = found.map(bencode::decode).transpose()?;
        Self::read(torrent, v.as_ref(), info)
    }
}

impl TorrentInfo {
    /// Gives a v2 torrent the piece layers it checks its pieces with (v2-only) and answers
    /// peers' hash requests with (v2 and hybrid).
    pub fn attach_piece_layers(&mut self, layers: PieceLayers) {
        if !self.is_v2() {
            return;
        }
        let starts = self
            .iter_file_details_ext()
            .enumerate()
            .filter(|(_, f)| f.details.pieces_root().is_some())
            .map(|(i, f)| (f.pieces.start, i as u32))
            .collect();
        self.v2_check = Some(Box::new(V2Check { layers, starts }));
    }

    /// Every file bigger than a piece has its piece layer, so every piece can be checked.
    /// Always true for v1 and hybrid torrents.
    pub fn has_all_piece_layers(&self) -> bool {
        if self.is_v1() {
            return true;
        }
        let Some(c) = &self.v2_check else {
            return false;
        };
        let piece = self.lengths().default_piece_length() as u64;
        let mut seen = HashSet::new();
        self.iter_file_details()
            .filter(|f| f.len > piece)
            .filter_map(|f| f.pieces_root())
            .filter(|r| seen.insert(*r))
            .all(|r| c.layers.get(r).is_some())
    }

    pub fn piece_hasher(&self) -> PieceHasher {
        if self.is_v1() {
            PieceHasher::V1(Sha1::new())
        } else {
            PieceHasher::V2 {
                leaves: Vec::with_capacity(
                    (self.lengths().default_piece_length() / CHUNK_SIZE) as usize,
                ),
                block: Sha256::new(),
                in_block: 0,
            }
        }
    }

    /// Whether the piece hashed to what it must; `None` if there's nothing to compare with
    /// (a piece past the end, a v2 piece layer not known).
    pub fn piece_matches(&self, piece: u32, hasher: PieceHasher) -> Option<bool> {
        match hasher {
            PieceHasher::V1(h) => self.compare_hash(piece, h.finish()),
            PieceHasher::V2 {
                mut leaves,
                block,
                in_block,
            } => {
                if in_block > 0 {
                    leaves.push(block.finish());
                }
                self.v2_piece_matches(piece, leaves)
            }
        }
    }

    fn v2_piece_matches(&self, piece: u32, mut leaves: Vec<[u8; 32]>) -> Option<bool> {
        let c = self.v2_check.as_ref()?;
        let at = c.starts.partition_point(|(first, _)| *first <= piece);
        let (first, idx) = *c.starts.get(at.checked_sub(1)?)?;
        let f = self.file_details(idx as usize)?;
        let piece_length = self.lengths().default_piece_length();
        let in_file = (piece - first) as u64;
        if in_file * piece_length as u64 >= f.len || leaves.is_empty() {
            return Some(false);
        }
        let root = f.pieces_root()?;
        let flat = |l: &[[u8; 32]]| l.concat();
        if f.len <= piece_length as u64 {
            // The file's only piece: its root, over its own blocks.
            return Some(merkle::root_of_layer(&flat(&leaves), [0; 32]) == *root);
        }
        let layer = c.layers.get(root)?;
        let want = layer.get(in_file as usize * 32..in_file as usize * 32 + 32)?;
        let per_piece = (piece_length / CHUNK_SIZE) as usize;
        if leaves.len() > per_piece {
            return Some(false);
        }
        leaves.resize(per_piece, [0; 32]);
        Some(merkle::root_of_layer(&flat(&leaves), [0; 32]) == want)
    }
}
