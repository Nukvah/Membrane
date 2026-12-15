//! Checking a torrent's files when it starts, plugged into the torrent through
//! `TorrentChecker` trait (`SessionOptions::membrane_checker`).
//!
//! With saved progress, the torrent first makes sure the files it claims pieces of still
//! exist, then hashes a sample of those pieces (at least one per file, at most about 64 in
//! all); one wrong piece and the saved progress is thrown away. Without saved progress, or
//! after that, every piece is hashed.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

use super::TorrentStorage;
use crate::meta::FileInfos;
use crate::meta::sha1::Sha1;
use crate::pieces::{BF, BS};
use crate::torrent::TorrentMetadata;
use bitvec::{boxed::BitBox, order::Msb0, slice::BitSlice};

/// What a check works on.
pub struct CheckContext<'a> {
    pub metadata: &'a TorrentMetadata,
    pub files: &'a dyn TorrentStorage,
    /// The torrent's folder.
    pub output_folder: &'a Path,
    /// Files the user renamed: file index → path inside `output_folder`.
    pub renamed: &'a HashMap<usize, PathBuf>,
    /// Bytes checked so far, shown as progress while the torrent checks.
    pub checked_bytes: &'a AtomicU64,
    /// Set when the torrent is paused: a full check then stops with [`CheckPaused`].
    pub pause_requested: &'a AtomicBool,
}

/// What a full check stops with when the torrent is paused during it.
#[derive(Debug, thiserror::Error)]
#[error("initial check paused")]
pub struct CheckPaused;

/// Checks a torrent's files as it starts. Every call blocks, on a blocking thread.
pub trait TorrentChecker: Send + Sync {
    /// Saved progress says the `have` pieces are done: fail ("files missing: …") if a file
    /// holding any of them is gone or empty, instead of quietly downloading it again.
    fn ensure_files_present(&self, cx: &CheckContext<'_>, have: &BS) -> anyhow::Result<()>;

    /// Hashes a sample of the `have` pieces; false if any is wrong and the saved progress
    /// can't be trusted.
    fn spot_check(&self, cx: &CheckContext<'_>, have: &BS) -> bool;

    /// Hashes every piece; the ones complete and correct.
    fn full_check(&self, cx: &CheckContext<'_>) -> anyhow::Result<BF>;
}

/// Pieces sampled at most when checking saved progress, besides one per file.
const SPOT_CHECKS: usize = 64;

/// Bytes read from disk at a time while hashing.
const READ_SIZE: usize = 64 * 1024;

/// Membrane's checks.
#[derive(Debug, Default, Clone, Copy)]
pub struct Checker;

impl TorrentChecker for Checker {
    fn ensure_files_present(
        &self,
        cx: &CheckContext<'_>,
        have: &BitSlice<u8, Msb0>,
    ) -> anyhow::Result<()> {
        for (idx, fi) in cx.metadata.file_infos.iter().enumerate() {
            if fi.attrs.padding || fi.len == 0 {
                continue;
            }
            if !have.get(fi.piece_range_usize()).is_some_and(|s| s.any()) {
                continue;
            }
            let path = cx
                .output_folder
                .join(cx.renamed.get(&idx).unwrap_or(&fi.relative_filename));
            if std::fs::metadata(&path).map_or(0, |m| m.len()) == 0 {
                anyhow::bail!("files missing: {path:?} is gone");
            }
        }
        Ok(())
    }

    fn spot_check(&self, cx: &CheckContext<'_>, have: &BitSlice<u8, Msb0>) -> bool {
        let pieces = spot_check_pieces(&cx.metadata.file_infos, have, seed());
        let total = cx.metadata.lengths().total_length();
        let mut reader = PieceReader::new(cx);
        for (i, &piece) in pieces.iter().enumerate() {
            if !reader.piece_is_good(piece) {
                return false;
            }
            let progress = total / pieces.len() as u64 * (i as u64 + 1);
            cx.checked_bytes
                .store(progress.min(total), Ordering::Relaxed);
        }
        true
    }

    fn full_check(&self, cx: &CheckContext<'_>) -> anyhow::Result<BitBox<u8, Msb0>> {
        let lengths = cx.metadata.lengths();
        let count = lengths.total_pieces() as usize;
        let mut have = BitBox::from_boxed_slice(vec![0u8; lengths.piece_bitfield_bytes()].into());
        let mut reader = PieceReader::new(cx);
        for piece in 0..count {
            if cx.pause_requested.load(Ordering::Relaxed) {
                return Err(CheckPaused.into());
            }
            have.set(piece, reader.piece_is_good(piece));
            cx.checked_bytes
                .fetch_add(u64::from(reader.piece_len(piece)), Ordering::Relaxed);
        }
        Ok(have)
    }
}

/// Which pieces a spot check hashes: the first claimed piece of every file, plus up to
/// [`SPOT_CHECKS`] others picked at random, fewer the more there are (the n-th one is kept
/// with a chance of 1 in n, at most 1 in 50). In ascending order.
fn spot_check_pieces(files: &FileInfos, have: &BitSlice<u8, Msb0>, seed: u64) -> Vec<usize> {
    let mut rng = XorShift(seed | 1);
    let mut picked: Vec<usize> = files
        .iter()
        .filter_map(|fi| {
            let r = fi.piece_range_usize();
            have.get(r.clone())?.first_one().map(|p| p + r.start)
        })
        .collect();
    // A random sample of the rest (reservoir sampling), then thinned out.
    let mut sample = Vec::with_capacity(SPOT_CHECKS);
    for (seen, p) in have.iter_ones().filter(|p| !picked.contains(p)).enumerate() {
        if sample.len() < SPOT_CHECKS {
            sample.push(p);
        } else {
            let j = rng.below(seen as u64 + 1) as usize;
            if j < SPOT_CHECKS {
                sample[j] = p;
            }
        }
    }
    for (n, p) in sample.into_iter().enumerate() {
        if rng.below((n as u64 + 1).min(50)) == 0 {
            picked.push(p);
        }
    }
    picked.sort_unstable();
    picked.dedup();
    picked
}

fn seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0x9E37_79B9, |d| d.as_nanos() as u64)
}

struct XorShift(u64);

impl XorShift {
    /// A number below `n` (n > 0).
    fn below(&mut self, n: u64) -> u64 {
        let x = &mut self.0;
        *x ^= *x << 13;
        *x ^= *x >> 7;
        *x ^= *x << 17;
        *x % n
    }
}

/// Hashes pieces from the torrent's files. Remembers files that failed to read (gone,
/// too short), so their other pieces count as missing without trying again.
struct PieceReader<'a> {
    cx: &'a CheckContext<'a>,
    broken: Vec<bool>,
    buf: Vec<u8>,
}

impl<'a> PieceReader<'a> {
    fn new(cx: &'a CheckContext<'a>) -> Self {
        Self {
            cx,
            broken: vec![false; cx.metadata.file_infos.len()],
            buf: vec![0; READ_SIZE],
        }
    }

    fn piece_len(&self, piece: usize) -> u32 {
        let lengths = self.cx.metadata.lengths();
        lengths
            .validate_piece_index(piece as u32)
            .map_or(0, |p| lengths.piece_length(p))
    }

    /// The piece is complete on disk and matches its hash.
    fn piece_is_good(&mut self, piece: usize) -> bool {
        let lengths = self.cx.metadata.lengths();
        let Some(index) = lengths.validate_piece_index(piece as u32) else {
            return false;
        };
        let start = lengths.piece_offset(index);
        let end = start + u64::from(lengths.piece_length(index));
        let mut hash = Sha1::new();
        let files = &self.cx.metadata.file_infos;
        // Files are in torrent order: start at the first one that ends after the piece starts.
        let first = files.partition_point(|fi| fi.offset_in_torrent + fi.len <= start);
        for (idx, fi) in files.iter().enumerate().skip(first) {
            let (f_start, f_end) = (fi.offset_in_torrent, fi.offset_in_torrent + fi.len);
            if f_start >= end {
                break;
            }
            if fi.len == 0 {
                continue;
            }
            if self.broken[idx] {
                return false;
            }
            let mut pos = start.max(f_start) - f_start;
            let stop = end.min(f_end) - f_start;
            while pos < stop {
                let n = (stop - pos).min(self.buf.len() as u64) as usize;
                let chunk = &mut self.buf[..n];
                if fi.attrs.padding {
                    chunk.fill(0);
                } else if let Err(e) = self.cx.files.pread_exact(idx, pos, chunk) {
                    tracing::debug!(file = ?fi.relative_filename, pos, "can't read: {e:#}");
                    self.broken[idx] = true;
                    return false;
                }
                hash.update(chunk);
                pos += n as u64;
            }
        }
        self.cx
            .metadata
            .info
            .compare_hash(piece as u32, hash.finish())
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use crate::meta::FileInfo;
    use bitvec::{bitvec, order::Msb0};

    use super::spot_check_pieces;

    fn file(name: &str, pieces: std::ops::Range<u32>) -> FileInfo {
        FileInfo {
            relative_filename: name.into(),
            offset_in_torrent: 0,
            piece_range: pieces,
            attrs: Default::default(),
            len: 1,
        }
    }

    #[test]
    fn spot_check_takes_one_piece_of_every_file_and_a_bounded_sample() {
        let files = vec![
            file("Starfall/a.flac", 0..10),
            file("Starfall/b.flac", 10..5000),
        ];
        let mut have = bitvec![u8, Msb0; 0; 5000];
        have[3..].fill(true);
        for seed in 1..20 {
            let picked = spot_check_pieces(&files, &have, seed);
            assert!(picked.contains(&3), "first piece of the first file");
            assert!(picked.contains(&10), "first piece of the second file");
            assert!(picked.len() <= 2 + 64);
            assert!(picked.iter().all(|&p| have[p]), "only pieces we claim");
            assert!(picked.windows(2).all(|w| w[0] < w[1]), "sorted, no repeats");
        }
    }

    #[test]
    fn spot_check_of_nothing_is_nothing() {
        let files = vec![file("Mirelle.bin", 0..8)];
        assert!(spot_check_pieces(&files, &bitvec![u8, Msb0; 0; 8], 7).is_empty());
    }
}
