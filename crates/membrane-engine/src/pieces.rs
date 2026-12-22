//! A torrent's piece map: which pieces we have, which the user wants, which wait to be
//! fetched, and which blocks of the pieces under way are written.
//!
//! The map belongs to the torrent's download loop (see `torrent::live::download`),
//! which alone changes it; pausing takes it back. What the rest of the engine reads (our
//! pieces for uploads and bitfields, progress, per-file bytes, the detail view) is copied
//! to [`Published`] as it changes, so readers take no lock and never wait on the loop.

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    net::SocketAddr,
    sync::atomic::{AtomicU8, AtomicU64, Ordering},
};

use anyhow::bail;
use bitvec::{boxed::BitBox, domain::Domain, field::BitField, order::Msb0, slice::BitSlice};
use parking_lot::Mutex;

use crate::meta::{ChunkInfo, FileInfo, Lengths, ValidPieceIndex};
use crate::store::have::BoxHaveBits;

/// Bits in BitTorrent's order: piece 0 is the high bit of the first byte.
pub type BS = BitSlice<u8, Msb0>;
/// An owned [`BS`].
pub type BF = BitBox<u8, Msb0>;

/// Pieces or blocks, one bit each, in the wire's bit order.
pub type Bits = BitBox<u8, Msb0>;

/// A bitfield read 64 pieces at a time, so looking through a torrent of a hundred thousand
/// pieces for one costs a microsecond or two rather than a visit to each.
pub(crate) struct Words<'a> {
    /// The whole bytes.
    bytes: Cow<'a, [u8]>,
    /// The last, partly used byte, its spare bits clear.
    last: u8,
}

impl<'a> Words<'a> {
    pub(crate) fn of(bits: &'a BS) -> Self {
        match bits.domain() {
            Domain::Region {
                head: None,
                body,
                tail,
            } => Self {
                bytes: body.into(),
                last: tail.map_or(0, |t| t.load_value()),
            },
            // Shorter than a byte, or not starting at one: ours never do past the first piece.
            _ => Self {
                bytes: (bits.chunks(8))
                    .map(|c| c.load_be::<u8>() << (8 - c.len()))
                    .collect(),
                last: 0,
            },
        }
    }

    /// Pieces `at * 64` and the 63 after it, the first in the high bit; clear past the end.
    #[inline]
    pub(crate) fn get(&self, at: usize) -> u64 {
        let from = at * 8;
        if let Some(b) = (self.bytes.get(from..from + 8)).and_then(|b| b.try_into().ok()) {
            return u64::from_be_bytes(b);
        }
        let byte = |i: usize| match i.cmp(&self.bytes.len()) {
            std::cmp::Ordering::Less => self.bytes[i],
            std::cmp::Ordering::Equal => self.last,
            std::cmp::Ordering::Greater => 0,
        };
        u64::from_be_bytes(std::array::from_fn(|i| byte(from + i)))
    }
}

/// The pieces set in the words `word(first..)` gives, for a torrent of `pieces`, going up.
#[inline]
pub(crate) fn ones(
    pieces: usize,
    word: impl Fn(usize) -> u64,
    first: usize,
) -> impl Iterator<Item = usize> {
    (first..pieces.div_ceil(64)).flat_map(move |at| {
        let mut left = word(at);
        std::iter::from_fn(move || {
            let bit = left.leading_zeros();
            (bit < 64).then(|| {
                left &= !(1 << (63 - bit));
                at * 64 + bit as usize
            })
        })
    })
}

fn zeros(len: usize) -> Bits {
    Bits::from_bitslice(
        &Bits::from_boxed_slice(vec![0u8; len.div_ceil(8)].into_boxed_slice())[..len],
    )
}

/// Bytes we have, still need, and want, counting only whole verified pieces.
#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
pub struct Totals {
    /// Verified, wanted or not.
    pub have_bytes: u64,
    /// Wanted and not had yet.
    pub needed_bytes: u64,
    /// In the files the user picked.
    pub selected_bytes: u64,
}

impl Totals {
    pub const fn progress(&self) -> u64 {
        self.selected_bytes.saturating_sub(self.needed_bytes)
    }

    pub const fn total(&self) -> u64 {
        self.selected_bytes
    }

    pub const fn finished(&self) -> bool {
        self.needed_bytes == 0
    }
}

/// The pieces of the picked files (`wanted(file index)`); padding files are never wanted.
pub(crate) fn selected_pieces(
    lengths: &Lengths,
    files: &[FileInfo],
    wanted: impl Fn(usize) -> bool,
) -> Bits {
    let mut bits = zeros(lengths.total_pieces() as usize);
    for (i, f) in files.iter().enumerate() {
        if f.attrs.padding || !wanted(i) {
            continue;
        }
        if let Some(r) = bits.get_mut(f.piece_range_usize()) {
            r.fill(true);
        }
    }
    bits
}

/// What writing a block did to its piece.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Written {
    /// More blocks to go.
    Part,
    /// That was its last block: check it.
    Done,
    /// The piece was already whole (had, or being checked).
    Before,
}

/// A piece that passed its check.
pub(crate) struct Verified {
    /// Files that are now complete.
    pub files_done: Vec<usize>,
    /// Every wanted piece is had now.
    pub finished: bool,
    /// The piece was one the user wanted.
    pub wanted: bool,
}

/// The piece map. See the module docs.
pub(crate) struct PieceMap {
    lengths: Lengths,
    /// Verified pieces, saved to disk as they come (see `store::have`).
    have: BoxHaveBits,
    /// Pieces of the files the user picked.
    selected: Bits,
    /// Wanted, not had, and nobody fetching them: what the picker picks from.
    queued: Bits,
    /// Being fetched or checked: off the queue until let go, failed or verified.
    taken: Bits,
    /// Written blocks of pieces not had yet: being fetched, or let go part way (their
    /// blocks are kept for whoever takes the piece next).
    partial: HashMap<u32, Bits>,
    /// Verified bytes per file.
    per_file: Vec<u64>,
    /// Bytes of padding files in each piece that holds any: not counted as the torrent's
    /// bytes in the totals.
    padding: HashMap<u32, u32>,
    totals: Totals,
    /// Bytes verified since the have-bitfield was last saved.
    unsaved: u64,
    published: std::sync::Arc<Published>,
}

impl PieceMap {
    pub(crate) fn new(
        have: BoxHaveBits,
        selected: Bits,
        lengths: Lengths,
        files: &[FileInfo],
    ) -> anyhow::Result<Self> {
        let pieces = lengths.total_pieces() as usize;
        if have.bits().len() < pieces || selected.len() < pieces {
            bail!(
                "piece bitfields too short: have {}, selected {}, pieces {pieces}",
                have.bits().len(),
                selected.len()
            );
        }
        let mut queued = zeros(pieces);
        for i in 0..pieces {
            queued.set(i, selected[i] && !have.bits()[i]);
        }
        let per_file = files
            .iter()
            .map(|f| {
                f.piece_range
                    .clone()
                    .filter(|&p| have.bits()[p as usize])
                    .map(|p| lengths.size_of_piece_in_file(p, f.offset_in_torrent, f.len))
                    .sum()
            })
            .collect();
        let mut padding: HashMap<u32, u32> = HashMap::new();
        for f in files.iter().filter(|f| f.attrs.padding) {
            for p in f.piece_range.clone() {
                *padding.entry(p).or_default() +=
                    lengths.size_of_piece_in_file(p, f.offset_in_torrent, f.len) as u32;
            }
        }
        let mut map = Self {
            published: std::sync::Arc::new(Published::new(pieces, files.len())),
            padding,
            lengths,
            have,
            selected,
            queued,
            taken: zeros(pieces),
            partial: HashMap::new(),
            per_file,
            totals: Totals::default(),
            unsaved: 0,
        };
        map.recount();
        map.published.set_bits(&map.published.have, map.have.bits());
        map.published
            .set_bits(&map.published.selected, &map.selected);
        for (slot, n) in map.published.per_file.iter().zip(&map.per_file) {
            slot.store(*n, Ordering::Relaxed);
        }
        map.publish_totals();
        Ok(map)
    }

    pub(crate) fn lengths(&self) -> &Lengths {
        &self.lengths
    }

    pub(crate) fn have(&self) -> &BitSlice<u8, Msb0> {
        self.have.bits()
    }

    pub(crate) fn queued(&self) -> &BitSlice<u8, Msb0> {
        &self.queued
    }

    pub(crate) fn totals(&self) -> Totals {
        self.totals
    }

    pub(crate) fn per_file(&self) -> &[u64] {
        &self.per_file
    }

    pub(crate) fn published(&self) -> &std::sync::Arc<Published> {
        &self.published
    }

    fn has(&self, piece: u32) -> bool {
        self.have.bits().get(piece as usize).is_some_and(|b| *b)
    }

    fn is_selected(&self, piece: u32) -> bool {
        self.selected.get(piece as usize).is_some_and(|b| *b)
    }

    /// Whether `peer_has` has a piece we want and don't have.
    pub(crate) fn wants_any_of(&self, peer_has: &BitSlice<u8, Msb0>) -> bool {
        self.first_wanted_of(peer_has).is_some()
    }

    /// The first piece `peer_has` has that we want and don't have.
    pub(crate) fn first_wanted_of(&self, peer_has: &BitSlice<u8, Msb0>) -> Option<u32> {
        let [selected, have, theirs] =
            [&self.selected[..], self.have.bits(), peer_has].map(Words::of);
        ones(
            self.selected.len(),
            |at| selected.get(at) & !have.get(at) & theirs.get(at),
            0,
        )
        .next()
        .and_then(|i| u32::try_from(i).ok())
    }

    /// A peer starts on `piece`: off the queue.
    pub(crate) fn take(&mut self, piece: ValidPieceIndex) {
        self.queued.set(piece.get_usize(), false);
        self.taken.set(piece.get_usize(), true);
    }

    /// Nobody fetches `piece` any more: back on the queue if still wanted and not had,
    /// keeping the blocks written so far.
    pub(crate) fn requeue(&mut self, piece: ValidPieceIndex) {
        let i = piece.get();
        self.taken.set(i as usize, false);
        if !self.has(i) && self.is_selected(i) {
            self.queued.set(i as usize, true);
        }
    }

    /// The torrent stops: every wanted piece not had goes back on the queue. A piece
    /// whose blocks are all written was being checked, and the check's answer is lost:
    /// its blocks are fetched again.
    pub(crate) fn requeue_all(&mut self) {
        self.partial.retain(|_, b| !b.all());
        self.taken.fill(false);
        for i in self.selected.iter_ones().collect::<Vec<_>>() {
            if !self.have.bits()[i] {
                self.queued.set(i, true);
            }
        }
    }

    /// Whether this block is on disk (written, or its piece had).
    pub(crate) fn is_written(&self, chunk: &ChunkInfo) -> bool {
        let piece = chunk.piece_index.get();
        self.has(piece)
            || self
                .partial
                .get(&piece)
                .and_then(|b| b.get(chunk.chunk_index as usize).map(|b| *b))
                .unwrap_or(false)
    }

    pub(crate) fn block_written(&mut self, chunk: &ChunkInfo) -> Written {
        let piece = chunk.piece_index;
        if self.has(piece.get()) {
            return Written::Before;
        }
        let blocks = self.lengths.chunks_per_piece(piece) as usize;
        let bits = self
            .partial
            .entry(piece.get())
            .or_insert_with(|| zeros(blocks));
        if bits.all() {
            return Written::Before;
        }
        if let Some(mut b) = bits.get_mut(chunk.chunk_index as usize) {
            *b = true;
        }
        if bits.all() {
            Written::Done
        } else {
            Written::Part
        }
    }

    /// `piece` failed its check: its blocks are fetched again.
    pub(crate) fn piece_failed(&mut self, piece: ValidPieceIndex) {
        self.partial.remove(&piece.get());
        self.requeue(piece);
    }

    /// `piece` passed its check.
    pub(crate) fn piece_verified(
        &mut self,
        piece: ValidPieceIndex,
        files: &[FileInfo],
    ) -> Verified {
        let i = piece.get();
        self.partial.remove(&i);
        self.queued.set(i as usize, false);
        self.taken.set(i as usize, false);
        let wanted = self.is_selected(i);
        let mut files_done = Vec::new();
        if !self.has(i) {
            self.have.bits_mut().set(i as usize, true);
            self.published
                .set_bit(&self.published.have, i as usize, true);
            let len = self.data_len(i, self.lengths.piece_length(piece));
            self.totals.have_bytes += len;
            if wanted {
                self.totals.needed_bytes -= len;
            }
            self.unsaved += len;
            // The files this piece is in: they follow each other, with empty ones between.
            let at = self.lengths.piece_offset(piece);
            let first = files.partition_point(|f| f.offset_in_torrent + f.len <= at);
            for (f, info) in (files.iter().enumerate().skip(first))
                .take_while(|(_, f)| f.piece_range.start <= i)
                .filter(|(_, f)| f.piece_range.contains(&i))
            {
                self.per_file[f] +=
                    self.lengths
                        .size_of_piece_in_file(i, info.offset_in_torrent, info.len);
                if self.per_file[f] >= info.len {
                    files_done.push(f);
                }
                if let Some(slot) = self.published.per_file.get(f) {
                    slot.store(self.per_file[f], Ordering::Relaxed);
                }
            }
            self.publish_totals();
        }
        Verified {
            files_done,
            finished: self.totals.finished(),
            wanted,
        }
    }

    /// The user picked other files. Pieces being fetched or checked stay off the queue.
    pub(crate) fn select_files(&mut self, files: &[FileInfo], wanted: &HashSet<usize>) -> Totals {
        self.selected = selected_pieces(&self.lengths, files, |i| wanted.contains(&i));
        let have = self.have.bits();
        for i in 0..self.lengths.total_pieces() as usize {
            let queue = self.selected[i] && !have[i] && !self.taken[i];
            self.queued.set(i, queue);
        }
        self.recount();
        self.published
            .set_bits(&self.published.selected, &self.selected);
        self.publish_totals();
        self.totals
    }

    /// Saves the have-bitfield if enough came since the last save (`force`: whatever came).
    pub(crate) fn save(&mut self, force: bool) -> anyhow::Result<()> {
        const SAVE_EVERY: u64 = 16 * 1024 * 1024;
        if self.unsaved == 0 || (!force && self.unsaved < SAVE_EVERY) {
            return Ok(());
        }
        self.have.save()?;
        self.unsaved = 0;
        Ok(())
    }

    /// A piece's bytes that belong to files, padding left out.
    fn data_len(&self, piece: u32, len: u32) -> u64 {
        u64::from(len - self.padding.get(&piece).copied().unwrap_or(0).min(len))
    }

    fn recount(&mut self) {
        let mut t = Totals::default();
        let have = self.have.bits();
        for p in self.lengths.iter_piece_infos() {
            let i = p.piece_index.get_usize();
            let len = self.data_len(p.piece_index.get(), p.len);
            if have[i] {
                t.have_bytes += len;
            }
            if self.selected[i] {
                t.selected_bytes += len;
                if !have[i] {
                    t.needed_bytes += len;
                }
            }
        }
        self.totals = t;
    }

    fn publish_totals(&self) {
        let p = &self.published;
        p.have_bytes
            .store(self.totals.have_bytes, Ordering::Relaxed);
        p.needed_bytes
            .store(self.totals.needed_bytes, Ordering::Relaxed);
        p.selected_bytes
            .store(self.totals.selected_bytes, Ordering::Relaxed);
    }
}

/// What the rest of the engine may read of a [`PieceMap`] while the loop runs, without a
/// lock. Each value is current on its own; together they may be a moment apart.
pub struct Published {
    pieces: usize,
    have: Box<[AtomicU8]>,
    selected: Box<[AtomicU8]>,
    have_bytes: AtomicU64,
    needed_bytes: AtomicU64,
    selected_bytes: AtomicU64,
    per_file: Box<[AtomicU64]>,
    /// Pieces being fetched and from whom (the holder), for the detail view.
    inflight: Mutex<Vec<(u32, SocketAddr)>>,
}

impl Published {
    fn new(pieces: usize, files: usize) -> Self {
        let bytes = |n: usize| (0..n.div_ceil(8)).map(|_| AtomicU8::new(0)).collect();
        Self {
            pieces,
            have: bytes(pieces),
            selected: bytes(pieces),
            have_bytes: AtomicU64::new(0),
            needed_bytes: AtomicU64::new(0),
            selected_bytes: AtomicU64::new(0),
            per_file: (0..files).map(|_| AtomicU64::new(0)).collect(),
            inflight: Mutex::new(Vec::new()),
        }
    }

    fn set_bits(&self, dst: &[AtomicU8], src: &BitSlice<u8, Msb0>) {
        for (i, byte) in dst.iter().enumerate() {
            let mut v = 0u8;
            for bit in 0..8 {
                let at = i * 8 + bit;
                // Bits past the last piece stay clear (a saved bitfield may have them set).
                if at < self.pieces && src.get(at).is_some_and(|b| *b) {
                    v |= 0x80 >> bit;
                }
            }
            byte.store(v, Ordering::Release);
        }
    }

    fn set_bit(&self, dst: &[AtomicU8], i: usize, on: bool) {
        let mask = 0x80u8 >> (i % 8);
        if on {
            dst[i / 8].fetch_or(mask, Ordering::Release);
        } else {
            dst[i / 8].fetch_and(!mask, Ordering::Release);
        }
    }

    fn get_bit(bytes: &[AtomicU8], i: usize) -> bool {
        bytes
            .get(i / 8)
            .is_some_and(|b| b.load(Ordering::Acquire) & (0x80 >> (i % 8)) != 0)
    }

    fn copy(bytes: &[AtomicU8], pieces: usize) -> Bits {
        let raw: Box<[u8]> = bytes.iter().map(|b| b.load(Ordering::Acquire)).collect();
        let bits = Bits::from_boxed_slice(raw);
        Bits::from_bitslice(&bits[..pieces.min(bits.len())])
    }

    /// Whether we have `piece` (verified), so may upload it.
    pub fn has(&self, piece: u32) -> bool {
        Self::get_bit(&self.have, piece as usize)
    }

    /// Our pieces as a wire bitfield (spare bits of the last byte clear).
    pub fn have_bitfield(&self) -> Vec<u8> {
        self.have
            .iter()
            .map(|b| b.load(Ordering::Acquire))
            .collect()
    }

    pub fn have_bits(&self) -> Bits {
        Self::copy(&self.have, self.pieces)
    }

    pub fn selected_bits(&self) -> Bits {
        Self::copy(&self.selected, self.pieces)
    }

    pub fn totals(&self) -> Totals {
        Totals {
            have_bytes: self.have_bytes.load(Ordering::Relaxed),
            needed_bytes: self.needed_bytes.load(Ordering::Relaxed),
            selected_bytes: self.selected_bytes.load(Ordering::Relaxed),
        }
    }

    pub fn per_file(&self) -> Vec<u64> {
        self.per_file
            .iter()
            .map(|n| n.load(Ordering::Relaxed))
            .collect()
    }

    pub fn inflight(&self) -> Vec<(u32, SocketAddr)> {
        self.inflight.lock().clone()
    }

    pub(crate) fn set_inflight(&self, v: Vec<(u32, SocketAddr)>) {
        *self.inflight.lock() = v;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use crate::meta::FileInfo;
    use crate::meta::{CHUNK_SIZE, ChunkInfo, Lengths, ValidPieceIndex};

    use super::{Bits, PieceMap, Totals, Written, selected_pieces, zeros};

    fn file(name: &str, offset: u64, pieces: std::ops::Range<u32>, len: u64) -> FileInfo {
        FileInfo {
            relative_filename: name.into(),
            offset_in_torrent: offset,
            piece_range: pieces,
            len,
            attrs: Default::default(),
        }
    }

    /// Three pieces of two blocks, in one file, all wanted.
    fn map() -> (PieceMap, Vec<FileInfo>, Lengths) {
        let piece_len = CHUNK_SIZE * 2;
        let l = Lengths::new(u64::from(piece_len) * 3, piece_len).unwrap();
        let files = vec![file("Moonforge.bin", 0, 0..3, u64::from(piece_len) * 3)];
        let selected = selected_pieces(&l, &files, |_| true);
        let m = PieceMap::new(Box::new(zeros(3)), selected, l, &files).unwrap();
        (m, files, l)
    }

    fn piece(l: &Lengths, i: u32) -> ValidPieceIndex {
        l.validate_piece_index(i).unwrap()
    }

    fn block(l: &Lengths, p: ValidPieceIndex, n: usize) -> ChunkInfo {
        l.iter_chunk_infos(p).nth(n).unwrap()
    }

    #[test]
    fn a_piece_is_done_with_its_last_block_and_had_once_verified() {
        let (mut m, files, l) = map();
        let p = piece(&l, 1);
        m.take(p);
        assert_eq!(m.block_written(&block(&l, p, 1)), Written::Part);
        assert!(m.is_written(&block(&l, p, 1)));
        assert!(!m.is_written(&block(&l, p, 0)));
        assert_eq!(m.block_written(&block(&l, p, 0)), Written::Done);
        assert_eq!(m.block_written(&block(&l, p, 0)), Written::Before);

        let v = m.piece_verified(p, &files);
        assert!(!v.finished && v.wanted && v.files_done.is_empty());
        assert!(m.published().has(1) && !m.published().has(0));
        assert_eq!(m.published().have_bitfield(), vec![0b0100_0000]);
        assert_eq!(m.totals().have_bytes, u64::from(CHUNK_SIZE) * 2);
        assert_eq!(m.published().per_file(), vec![u64::from(CHUNK_SIZE) * 2]);
        assert_eq!(m.block_written(&block(&l, p, 0)), Written::Before);
    }

    #[test]
    fn the_last_piece_finishes_the_file_and_the_torrent() {
        let (mut m, files, l) = map();
        for i in 0..3 {
            let v = m.piece_verified(piece(&l, i), &files);
            assert_eq!(v.finished, i == 2);
            assert_eq!(v.files_done, if i == 2 { vec![0] } else { vec![] });
        }
        assert!(m.published().totals().finished());
        assert!(m.queued().not_any());
    }

    #[test]
    fn a_piece_of_many_small_files_counts_for_each_past_an_empty_one() {
        // Piece 0: "a", an empty file and the start of "b"; piece 1: the rest of "b", and "c".
        let len = u64::from(CHUNK_SIZE);
        let l = Lengths::new(2 * len, CHUNK_SIZE).unwrap();
        let files = vec![
            file("a", 0, 0..1, 100),
            file("empty", 100, 0..0, 0),
            file("b", 100, 0..2, len),
            file("c", len + 100, 1..2, len - 100),
        ];
        let all = selected_pieces(&l, &files, |_| true);
        let mut m = PieceMap::new(Box::new(zeros(2)), all, l, &files).unwrap();
        assert_eq!(m.piece_verified(piece(&l, 0), &files).files_done, [0]);
        assert_eq!(m.published().per_file(), [100, 0, len - 100, 0]);
        assert_eq!(m.piece_verified(piece(&l, 1), &files).files_done, [2, 3]);
        assert_eq!(m.published().per_file(), [100, 0, len, len - 100]);
    }

    #[test]
    fn words_read_as_the_bits_they_come_from() {
        for len in [0, 1, 7, 8, 9, 63, 64, 65, 72, 200] {
            let mut bits = zeros(len);
            for i in (0..len).filter(|i| i % 3 == 0 || i % 7 == 1) {
                bits.set(i, true);
            }
            let from_words = |b: &super::BS| {
                let w = super::Words::of(b);
                super::ones(len + 70, |at| w.get(at), 0).collect::<Vec<_>>()
            };
            assert_eq!(from_words(&bits), bits.iter_ones().collect::<Vec<_>>());
            if len > 3 {
                let part = &bits[3..];
                assert_eq!(from_words(part), part.iter_ones().collect::<Vec<_>>());
            }
        }
    }

    #[test]
    fn a_failed_piece_is_fetched_again_from_scratch() {
        let (mut m, _, l) = map();
        let p = piece(&l, 0);
        m.take(p);
        m.block_written(&block(&l, p, 0));
        m.block_written(&block(&l, p, 1));
        m.piece_failed(p);
        assert!(m.queued()[0]);
        assert!(!m.is_written(&block(&l, p, 0)));
    }

    #[test]
    fn a_piece_let_go_keeps_its_blocks() {
        let (mut m, _, l) = map();
        let p = piece(&l, 0);
        m.take(p);
        m.block_written(&block(&l, p, 0));
        m.requeue(p);
        assert!(m.queued()[0]);
        assert!(m.is_written(&block(&l, p, 0)));
    }

    #[test]
    fn a_piece_paused_during_its_hash_check_is_fetched_again() {
        let (mut m, _, l) = map();
        let p = piece(&l, 0);
        let q = piece(&l, 1);
        m.take(p);
        m.take(q);
        m.block_written(&block(&l, p, 0));
        m.block_written(&block(&l, p, 1));
        m.block_written(&block(&l, q, 0));
        m.requeue_all();
        assert!(
            m.queued()[0] && m.queued()[1],
            "both queued again after the pause"
        );
        assert!(
            !m.is_written(&block(&l, p, 0)),
            "its blocks are fetched again, since nobody checks it otherwise"
        );
        assert!(
            m.is_written(&block(&l, q, 0)),
            "a piece part way keeps its blocks"
        );
    }

    #[test]
    fn selecting_a_file_again_leaves_a_busy_piece_alone() {
        let (mut m, files, l) = map();
        let p = piece(&l, 0);
        m.take(p);
        m.block_written(&block(&l, p, 0));
        m.select_files(&files, &HashSet::new());
        assert!(m.queued().not_any());
        m.select_files(&files, &HashSet::from([0]));
        assert!(!m.queued()[0], "in flight, not queued too");
        assert!(m.queued()[1] && m.queued()[2]);
        assert!(
            m.is_written(&block(&l, p, 0)),
            "the block already written is kept"
        );
    }

    #[test]
    fn a_piece_of_a_file_no_longer_wanted_is_not_queued_again() {
        let (mut m, files, l) = map();
        let (a, b) = (piece(&l, 0), piece(&l, 1));
        m.take(a);
        m.take(b);
        m.select_files(&files, &HashSet::new());
        m.requeue(a);
        m.piece_failed(b);
        m.requeue_all();
        assert!(m.queued().not_any());
    }

    #[test]
    fn a_piece_being_checked_is_not_queued_when_its_file_is_picked_again() {
        let (mut m, files, l) = map();
        let p = piece(&l, 0);
        m.take(p);
        m.block_written(&block(&l, p, 0));
        assert_eq!(m.block_written(&block(&l, p, 1)), Written::Done);
        m.select_files(&files, &HashSet::new());
        m.select_files(&files, &HashSet::from([0]));
        assert!(!m.queued()[0], "being checked");
        m.piece_verified(p, &files);
        assert!(!m.queued()[0], "a piece we have is never handed out again");
    }

    #[test]
    fn padding_is_not_counted_in_the_totals() {
        // A file of 100 bytes, padding to the end of its piece, then a file of a piece.
        let pl = CHUNK_SIZE;
        let l = Lengths::new(2 * u64::from(pl), pl).unwrap();
        let mut pad = file(".pad", 100, 0..1, u64::from(pl) - 100);
        pad.attrs.padding = true;
        let files = vec![
            file("a", 0, 0..1, 100),
            pad,
            file("b", u64::from(pl), 1..2, u64::from(pl)),
        ];
        let m = PieceMap::new(
            Box::new(zeros(2)),
            selected_pieces(&l, &files, |_| true),
            l,
            &files,
        )
        .unwrap();
        assert_eq!(m.totals.selected_bytes, 100 + u64::from(pl));
        assert_eq!(m.totals.needed_bytes, 100 + u64::from(pl));
    }

    #[test]
    fn totals_follow_the_files_picked() {
        let piece_len = CHUNK_SIZE * 2 + 1;
        let total = u64::from(piece_len) * 2 + 1;
        let l = Lengths::new(total, piece_len).unwrap();
        let pl = u64::from(piece_len);
        let files = vec![
            file("0", 0, 0..1, pl),
            file("1", pl, 1..2, 1),
            file("2", pl + 1, 1..1, 0),
            file("3", pl + 1, 1..3, pl),
        ];
        let mut m = PieceMap::new(
            Box::new(zeros(3)),
            selected_pieces(&l, &files, |_| true),
            l,
            &files,
        )
        .unwrap();
        let t = |have, needed, selected| Totals {
            have_bytes: have,
            needed_bytes: needed,
            selected_bytes: selected,
        };
        let mut pick = |f: &[usize]| {
            let t = m.select_files(&files, &f.iter().copied().collect());
            (t, m.queued().iter().by_vals().collect::<Vec<_>>())
        };
        assert_eq!(pick(&[0, 1, 2, 3]), (t(0, total, total), vec![true; 3]));
        assert_eq!(pick(&[0]), (t(0, pl, pl), vec![true, false, false]));
        assert_eq!(pick(&[1]), (t(0, pl, pl), vec![false, true, false]));
        assert_eq!(pick(&[2]), (t(0, 0, 0), vec![false; 3]));
        assert_eq!(pick(&[3]), (t(0, pl + 1, pl + 1), vec![false, true, true]));
        assert_eq!(pick(&[0, 3]), (t(0, total, total), vec![true; 3]));
    }

    #[test]
    fn a_resumed_torrent_counts_what_it_had() {
        let (_, files, l) = map();
        let mut have: Bits = zeros(3);
        have.set(0, true);
        have.set(2, true);
        let m = PieceMap::new(
            Box::new(have),
            selected_pieces(&l, &files, |_| true),
            l,
            &files,
        )
        .unwrap();
        let two = u64::from(CHUNK_SIZE) * 2;
        assert_eq!(m.totals().have_bytes, two * 2);
        assert_eq!(m.totals().needed_bytes, two);
        assert_eq!(m.per_file(), &[two * 2]);
        assert_eq!(m.published().have_bitfield(), vec![0b1010_0000]);
        assert_eq!(m.queued().iter_ones().collect::<Vec<_>>(), vec![1]);
        assert!(m.is_written(&block(&l, piece(&l, 2), 1)));
    }
}
