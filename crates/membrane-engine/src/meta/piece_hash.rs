//! Checking a piece: SHA-1 for v1 and hybrid torrents; for v2-only torrents, the Merkle root
//! of the piece's 16 KiB blocks against the file's piece layer (BEP 52).
//!
//! A v2 piece holds bytes of one file only, then padding up to the piece's end. Padding isn't
//! hashed in v2; in v1 it is, as zeros.
//!
//! A hybrid torrent is checked by SHA-1 alone, unless asked to check both
//! ([`TorrentInfo::set_check_both`]): then a piece is also hashed into its v2 tree, and one
//! that passes one check and fails the other shows the torrent's two halves describe
//! different data ([`PieceVerdict::Inconsistent`]).

use std::{collections::HashSet, sync::Arc};

use bytes::Bytes;

use super::{CHUNK_SIZE, MetaError, PieceLayers, TorrentInfo, merkle, sha1::Sha1, sha256::Sha256};
use crate::bencode;

/// Hashes a piece's bytes, given in order.
pub enum PieceHasher {
    V1(Sha1),
    /// A hybrid checked both ways: the SHA-1, and the v2 leaves.
    Both(Box<(PieceHasher, PieceHasher)>),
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
            Self::Both(b) => {
                b.0.update(data, padding);
                b.1.update(data, padding);
            }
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

/// How a piece's check came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PieceVerdict {
    Good,
    Bad,
    /// Nothing to compare with.
    Unknown,
    /// A hybrid's piece passed one check and failed the other: the torrent's v1 and v2
    /// halves describe different data.
    Inconsistent,
}

/// A torrent's [`V2Check`], set once its piece layers are in (maybe while it runs).
#[derive(Default)]
pub(crate) struct V2Slot(pub(super) arc_swap::ArcSwapOption<V2Check>);

impl Clone for V2Slot {
    fn clone(&self) -> Self {
        Self(arc_swap::ArcSwapOption::new(self.0.load_full()))
    }
}

impl std::fmt::Debug for V2Slot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("V2Slot").field(&self.0.load()).finish()
    }
}

/// What a v2 torrent needs to check its pieces: the piece layers, and the file each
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
    pub fn attach_piece_layers(&self, layers: PieceLayers) {
        if !self.is_v2() {
            return;
        }
        let starts = self
            .iter_file_details_ext()
            .enumerate()
            .filter(|(_, f)| f.details.pieces_root().is_some())
            .map(|(i, f)| (f.pieces.start, i as u32))
            .collect();
        self.v2_check
            .0
            .store(Some(Arc::new(V2Check { layers, starts })));
    }

    /// Every file bigger than a piece has its piece layer, so every piece can be checked.
    /// Always true for v1 and hybrid torrents, which can check them with SHA-1.
    pub fn has_all_piece_layers(&self) -> bool {
        self.is_v1() || self.has_v2_piece_layers()
    }

    /// Every file bigger than a piece has its piece layer, hybrids too: false for a
    /// hybrid fetched by magnet until it got them from peers.
    pub fn has_v2_piece_layers(&self) -> bool {
        if !self.is_v2() {
            return false;
        }
        let c = self.v2_check.0.load();
        let Some(c) = c.as_ref() else {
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

    /// Checks hybrid pieces against both their SHA-1 and their v2 tree (when its piece
    /// layers are known), not SHA-1 alone.
    pub fn set_check_both(&mut self, on: bool) {
        self.check_both = on;
    }

    pub fn piece_hasher(&self) -> PieceHasher {
        if self.is_v1() && self.check_both && self.v2_check.0.load().is_some() {
            PieceHasher::Both(Box::new((PieceHasher::V1(Sha1::new()), self.v2_hasher())))
        } else if self.is_v1() {
            PieceHasher::V1(Sha1::new())
        } else {
            self.v2_hasher()
        }
    }

    fn v2_hasher(&self) -> PieceHasher {
        PieceHasher::V2 {
            leaves: Vec::with_capacity(
                (self.lengths().default_piece_length() / CHUNK_SIZE) as usize,
            ),
            block: Sha256::new(),
            in_block: 0,
        }
    }

    /// Whether the piece hashed to what it must; `None` if there's nothing to compare with
    /// (a piece past the end, a v2 piece layer not known). A hybrid's piece whose two
    /// checks disagree doesn't match.
    pub fn piece_matches(&self, piece: u32, hasher: PieceHasher) -> Option<bool> {
        match self.piece_verdict(piece, hasher) {
            PieceVerdict::Good => Some(true),
            PieceVerdict::Bad | PieceVerdict::Inconsistent => Some(false),
            PieceVerdict::Unknown => None,
        }
    }

    /// Like [`Self::piece_matches`], telling a hybrid whose halves disagree apart.
    pub fn piece_verdict(&self, piece: u32, hasher: PieceHasher) -> PieceVerdict {
        let one = |h| match self.piece_matches_one(piece, h) {
            Some(true) => PieceVerdict::Good,
            Some(false) => PieceVerdict::Bad,
            None => PieceVerdict::Unknown,
        };
        match hasher {
            PieceHasher::Both(b) => {
                let (v1, v2) = *b;
                match (one(v1), one(v2)) {
                    (a, b) if a == b => a,
                    (PieceVerdict::Good, PieceVerdict::Bad)
                    | (PieceVerdict::Bad, PieceVerdict::Good) => PieceVerdict::Inconsistent,
                    // One half has nothing to compare with: the other decides.
                    (PieceVerdict::Unknown, x) | (x, PieceVerdict::Unknown) => x,
                    _ => PieceVerdict::Bad,
                }
            }
            h => one(h),
        }
    }

    fn piece_matches_one(&self, piece: u32, hasher: PieceHasher) -> Option<bool> {
        match hasher {
            PieceHasher::Both(_) => None,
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
        let c = self.v2_check.0.load();
        let c = c.as_ref()?;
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
