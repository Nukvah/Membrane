//! Where pieces and blocks sit in a torrent: sizes, offsets, indexes.

use super::MetaError;

/// A block: the unit peers ask for. Only the last block of the last piece may be shorter.
pub const CHUNK_SIZE: u32 = 16 * 1024;

/// A piece index known to be inside the torrent.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ValidPieceIndex(u32);

impl ValidPieceIndex {
    pub const fn get(&self) -> u32 {
        self.0
    }
    pub const fn get_usize(&self) -> usize {
        self.0 as usize
    }
}

impl std::fmt::Display for ValidPieceIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::fmt::Debug for ValidPieceIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PieceInfo {
    pub piece_index: ValidPieceIndex,
    pub len: u32,
}

/// One block of one piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChunkInfo {
    pub piece_index: ValidPieceIndex,
    /// Its place within the piece.
    pub chunk_index: u32,
    /// Its place within the torrent.
    pub absolute_index: u32,
    pub size: u32,
    /// Bytes from the start of the piece.
    pub offset: u32,
}

/// The sizes of a torrent's pieces and blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lengths {
    total_length: u64,
    piece_length: u32,
    last_piece_id: u32,
    last_piece_length: u32,
    chunks_per_piece: u32,
}

impl Lengths {
    pub fn new(total_length: u64, piece_length: u32) -> Result<Self, MetaError> {
        if total_length == 0 {
            return Err(MetaError::ZeroLength);
        }
        if piece_length == 0 {
            return Err(MetaError::BadPieceLength(0));
        }
        let pieces = total_length.div_ceil(piece_length as u64);
        let pieces = u32::try_from(pieces).map_err(|_| MetaError::TooManyPieces)?;
        // Block indexes over the whole torrent must fit in a u32 too.
        let chunks_per_piece = piece_length.div_ceil(CHUNK_SIZE);
        if (pieces as u64) * (chunks_per_piece as u64) > u32::MAX as u64 {
            return Err(MetaError::TooManyPieces);
        }
        let rem = (total_length % piece_length as u64) as u32;
        Ok(Self {
            total_length,
            piece_length,
            last_piece_id: pieces - 1,
            last_piece_length: if rem == 0 { piece_length } else { rem },
            chunks_per_piece,
        })
    }

    pub const fn total_length(&self) -> u64 {
        self.total_length
    }
    pub const fn total_pieces(&self) -> u32 {
        self.last_piece_id + 1
    }
    pub const fn last_piece_id(&self) -> ValidPieceIndex {
        ValidPieceIndex(self.last_piece_id)
    }
    /// The length of every piece but the last.
    pub const fn default_piece_length(&self) -> u32 {
        self.piece_length
    }
    /// The blocks in every piece but the last.
    pub const fn default_chunks_per_piece(&self) -> u32 {
        self.chunks_per_piece
    }
    pub const fn piece_bitfield_bytes(&self) -> usize {
        self.total_pieces().div_ceil(8) as usize
    }
    pub const fn chunk_bitfield_bytes(&self) -> usize {
        self.total_chunks().div_ceil(8) as usize
    }
    pub const fn total_chunks(&self) -> u32 {
        self.last_piece_id * self.chunks_per_piece + self.chunks_per_piece(self.last_piece_id())
    }

    pub const fn validate_piece_index(&self, index: u32) -> Option<ValidPieceIndex> {
        if index > self.last_piece_id {
            return None;
        }
        Some(ValidPieceIndex(index))
    }

    pub const fn piece_length(&self, index: ValidPieceIndex) -> u32 {
        if index.0 == self.last_piece_id {
            self.last_piece_length
        } else {
            self.piece_length
        }
    }
    pub const fn piece_offset(&self, index: ValidPieceIndex) -> u64 {
        index.0 as u64 * self.piece_length as u64
    }
    pub const fn chunk_absolute_offset(&self, c: &ChunkInfo) -> u64 {
        self.piece_offset(c.piece_index) + c.offset as u64
    }
    pub const fn chunks_per_piece(&self, index: ValidPieceIndex) -> u32 {
        if index.0 == self.last_piece_id {
            return self.last_piece_length.div_ceil(CHUNK_SIZE);
        }
        self.chunks_per_piece
    }
    /// The piece's blocks as indexes over the whole torrent.
    pub const fn chunk_range(&self, index: ValidPieceIndex) -> std::ops::Range<usize> {
        let start = index.0 * self.chunks_per_piece;
        start as usize..(start + self.chunks_per_piece(index)) as usize
    }

    pub fn iter_piece_infos(&self) -> impl Iterator<Item = PieceInfo> + 'static {
        let l = *self;
        (0..self.total_pieces()).map(move |i| {
            let piece_index = ValidPieceIndex(i);
            PieceInfo {
                piece_index,
                len: l.piece_length(piece_index),
            }
        })
    }

    /// The pieces that hold any of `len` bytes from `offset`; empty for an empty file.
    pub fn iter_pieces_within_offset(&self, offset: u64, len: u64) -> std::ops::Range<u32> {
        let start = offset.min(self.total_length);
        let end = (offset + len).min(self.total_length);
        let first = (start / self.piece_length as u64) as u32;
        if end == start {
            return first..first;
        }
        first..end.div_ceil(self.piece_length as u64) as u32
    }

    pub fn iter_chunk_infos(
        &self,
        index: ValidPieceIndex,
    ) -> impl DoubleEndedIterator<Item = ChunkInfo> + 'static {
        let len = self.piece_length(index);
        let first = index.0 * self.chunks_per_piece;
        (0..len.div_ceil(CHUNK_SIZE)).map(move |i| {
            let offset = i * CHUNK_SIZE;
            ChunkInfo {
                piece_index: index,
                chunk_index: i,
                absolute_index: first + i,
                size: (len - offset).min(CHUNK_SIZE),
                offset,
            }
        })
    }

    /// The block a peer's piece message carries, if `begin` and `size` match one exactly.
    pub fn chunk_info_from_received_data(
        &self,
        piece_index: ValidPieceIndex,
        begin: u32,
        size: u32,
    ) -> Option<ChunkInfo> {
        if !begin.is_multiple_of(CHUNK_SIZE) {
            return None;
        }
        let chunk_index = begin / CHUNK_SIZE;
        if size == 0 || self.chunk_size(piece_index, chunk_index)? != size {
            return None;
        }
        Some(ChunkInfo {
            piece_index,
            chunk_index,
            absolute_index: piece_index.0 * self.chunks_per_piece + chunk_index,
            size,
            offset: begin,
        })
    }

    pub fn chunk_size(&self, piece_index: ValidPieceIndex, chunk_index: u32) -> Option<u32> {
        let len = self.piece_length(piece_index);
        let offset = chunk_index.checked_mul(CHUNK_SIZE)?;
        if offset >= len {
            return None;
        }
        Some((len - offset).min(CHUNK_SIZE))
    }

    /// How many bytes of piece `piece_id` fall inside a file at `file_offset`.
    pub fn size_of_piece_in_file(&self, piece_id: u32, file_offset: u64, file_len: u64) -> u64 {
        let piece_start = piece_id as u64 * self.piece_length as u64;
        let piece_end = piece_start + self.piece_length as u64;
        let end = (file_offset + file_len).min(piece_end);
        end.saturating_sub(file_offset.max(piece_start))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_piece_and_block_are_short() {
        // 2.5 pieces of 40 KiB: blocks 16+16+8 per piece, last piece 20 KiB = 16+4.
        let l = Lengths::new(100 * 1024, 40 * 1024).unwrap();
        assert_eq!(l.total_pieces(), 3);
        assert_eq!(l.default_chunks_per_piece(), 3);
        let last = l.last_piece_id();
        assert_eq!(l.piece_length(last), 20 * 1024);
        assert_eq!(l.chunks_per_piece(last), 2);
        assert_eq!(l.total_chunks(), 8);
        let sizes: Vec<u32> = l.iter_chunk_infos(last).map(|c| c.size).collect();
        assert_eq!(sizes, [16384, 4096]);
        let c = l.iter_chunk_infos(last).nth(1).unwrap();
        assert_eq!((c.absolute_index, c.offset), (7, 16384));
        assert_eq!(l.chunk_absolute_offset(&c), 96 * 1024);
        assert_eq!(l.chunk_range(last), 6..8);
        assert_eq!(l.piece_bitfield_bytes(), 1);
    }

    #[test]
    fn received_blocks_must_match_exactly() {
        let l = Lengths::new(100 * 1024, 40 * 1024).unwrap();
        let p0 = l.validate_piece_index(0).unwrap();
        assert!(l.chunk_info_from_received_data(p0, 32768, 8192).is_some());
        assert!(l.chunk_info_from_received_data(p0, 32768, 16384).is_none());
        assert!(l.chunk_info_from_received_data(p0, 100, 16384).is_none());
        assert!(l.chunk_info_from_received_data(p0, 49152, 16384).is_none());
        assert!(l.validate_piece_index(3).is_none());
    }

    #[test]
    fn pieces_of_a_file() {
        let l = Lengths::new(100, 10).unwrap();
        assert_eq!(l.iter_pieces_within_offset(0, 10), 0..1);
        assert_eq!(l.iter_pieces_within_offset(5, 10), 0..2);
        assert_eq!(l.iter_pieces_within_offset(95, 0), 9..9);
        assert_eq!(l.size_of_piece_in_file(1, 5, 10), 5);
        assert_eq!(l.size_of_piece_in_file(3, 5, 10), 0);
    }

    #[test]
    fn refuses_empty_and_huge() {
        assert!(Lengths::new(0, 16384).is_err());
        assert!(Lengths::new(1 << 50, 16384).is_err());
    }
}
