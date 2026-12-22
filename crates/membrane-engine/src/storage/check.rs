//! Checking a torrent's files when it starts, plugged into the torrent through
//! `TorrentChecker` trait (`Parts::checker`).
//!
//! With saved progress, the torrent first looks at the files it claims pieces of: one that
//! is gone stops it, one that is too short or changed since the progress was saved is
//! suspect. Then it hashes a few pieces of every suspect file and a small sample of the
//! rest; one wrong piece and the saved progress is thrown away. Without saved progress, or
//! after that, every piece is hashed.
//!
//! The sample doesn't grow with the number of files: a piece of every file is most of a
//! torrent of many small files, read again at every start.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::SystemTime,
};

use super::TorrentStorage;
use crate::meta::FileInfo;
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
    ///
    /// Returns the suspect files (indexes, ascending): too short for the pieces they
    /// should hold, or changed at or after `saved_at`, when the progress was saved (`None`:
    /// not known, so all of them).
    fn look_at_files(
        &self,
        cx: &CheckContext<'_>,
        have: &BS,
        saved_at: Option<SystemTime>,
    ) -> anyhow::Result<Vec<usize>>;

    /// Hashes the first and last `have` pieces of each suspect file and a sample of the
    /// others; false if any is wrong and the saved progress can't be trusted.
    fn spot_check(&self, cx: &CheckContext<'_>, have: &BS, suspect: &[usize]) -> bool;

    /// Hashes these pieces; the bad ones.
    fn bad_pieces(&self, cx: &CheckContext<'_>, pieces: &[usize]) -> Vec<usize>;

    /// Hashes every piece; the ones complete and correct.
    fn full_check(&self, cx: &CheckContext<'_>) -> anyhow::Result<BF>;
}

/// Files whose first claimed piece is sampled when checking saved progress.
const SPOT_FILES: usize = 16;

/// Pieces drawn at most from all over the torrent for the same sample, then thinned out.
const SPOT_CHECKS: usize = 64;

/// Bytes read from disk at a time while hashing.
const READ_SIZE: usize = 64 * 1024;

/// Membrane's checks.
#[derive(Debug, Default, Clone, Copy)]
pub struct Checker;

impl TorrentChecker for Checker {
    fn look_at_files(
        &self,
        cx: &CheckContext<'_>,
        have: &BitSlice<u8, Msb0>,
        saved_at: Option<SystemTime>,
    ) -> anyhow::Result<Vec<usize>> {
        let mut suspect = Vec::new();
        for (idx, fi) in cx.metadata.file_infos.iter().enumerate() {
            if fi.attrs.padding || fi.len == 0 {
                continue;
            }
            let Some(pieces) = have.get(fi.piece_range_usize()).filter(|s| s.any()) else {
                continue;
            };
            let path = cx
                .output_folder
                .join(cx.renamed.get(&idx).unwrap_or(&fi.relative_filename));
            let meta = match std::fs::metadata(&path) {
                Ok(m) if m.len() > 0 => m,
                _ => anyhow::bail!("files missing: {path:?} is gone"),
            };
            let short = meta.len() < fi.len && pieces.all();
            let later = match (meta.modified(), saved_at) {
                (Ok(changed), Some(saved)) => changed >= saved,
                _ => true,
            };
            if short || later {
                suspect.push(idx);
            }
        }
        Ok(suspect)
    }

    fn spot_check(
        &self,
        cx: &CheckContext<'_>,
        have: &BitSlice<u8, Msb0>,
        suspect: &[usize],
    ) -> bool {
        let pieces = spot_check_pieces(&cx.metadata.file_infos, have, suspect, seed());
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

    fn bad_pieces(&self, cx: &CheckContext<'_>, pieces: &[usize]) -> Vec<usize> {
        let mut reader = PieceReader::new(cx);
        (pieces.iter().copied())
            .filter(|&p| !reader.piece_is_good(p))
            .collect()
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

/// Which pieces a spot check hashes, in ascending order:
/// - the first and last claimed piece of every `suspect` file;
/// - the first claimed piece of up to [`SPOT_FILES`] files picked at random;
/// - up to [`SPOT_CHECKS`] others picked at random, fewer the more there are (the n-th one
///   is kept with a chance of 1 in n, at most 1 in 50).
fn spot_check_pieces(
    files: &[FileInfo],
    have: &BitSlice<u8, Msb0>,
    suspect: &[usize],
    seed: u64,
) -> Vec<usize> {
    let mut rng = XorShift(seed | 1);
    let claimed = |fi: &FileInfo| {
        let r = fi.piece_range_usize();
        let own = have.get(r.clone())?;
        Some((r.start + own.first_one()?, r.start + own.last_one()?))
    };
    let mut picked: Vec<usize> = suspect
        .iter()
        .filter_map(|&i| claimed(files.get(i)?))
        .flat_map(|(first, last)| [first, last])
        .collect();
    let firsts = files.iter().filter_map(|fi| claimed(fi).map(|c| c.0));
    picked.extend(rng.sample(firsts, SPOT_FILES));
    picked.sort_unstable();
    picked.dedup();

    let rest = have
        .iter_ones()
        .filter(|p| picked.binary_search(p).is_err());
    let sample = rng.sample(rest, SPOT_CHECKS);
    for (n, p) in sample.into_iter().enumerate() {
        if rng.below((n as u64 + 1).min(50)) == 0 {
            picked.push(p);
        }
    }
    picked.sort_unstable();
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

    /// Up to `count` of `items`, each as likely as any other (reservoir sampling).
    fn sample(&mut self, items: impl Iterator<Item = usize>, count: usize) -> Vec<usize> {
        let mut sample = Vec::with_capacity(count);
        for (seen, p) in items.enumerate() {
            if sample.len() < count {
                sample.push(p);
            } else {
                let j = self.below(seen as u64 + 1) as usize;
                if j < count {
                    sample[j] = p;
                }
            }
        }
        sample
    }
}

/// Hashes pieces from the torrent's files. Remembers files that failed to read (gone,
/// too short), so their other pieces count as missing without trying again.
struct PieceReader<'a> {
    cx: &'a CheckContext<'a>,
    broken: Vec<bool>,
    /// Files read so far that are still open. Those before the piece being read are closed as
    /// it goes: a check of tens of thousands of files would otherwise hold them all open, and
    /// past the open file limit the rest would count as missing.
    open: Vec<usize>,
    buf: Vec<u8>,
}

impl<'a> PieceReader<'a> {
    fn new(cx: &'a CheckContext<'a>) -> Self {
        Self {
            cx,
            broken: vec![false; cx.metadata.file_infos.len()],
            open: Vec::new(),
            buf: vec![0; READ_SIZE],
        }
    }

    /// Closes the files read so far, but for those from `first` on.
    fn close_before(&mut self, first: usize) {
        let files = self.cx.files;
        self.open.retain(|&f| {
            let keep = f >= first;
            if !keep {
                files.release_file_handles(Some(f));
            }
            keep
        });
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
        let mut hash = self.cx.metadata.info.piece_hasher();
        let files = &self.cx.metadata.file_infos;
        // Files are in torrent order: start at the first one that ends after the piece starts.
        let first = files.partition_point(|fi| fi.offset_in_torrent + fi.len <= start);
        self.close_before(first);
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
            if !fi.attrs.padding && self.open.last() != Some(&idx) {
                self.open.push(idx);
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
                hash.update(chunk, fi.attrs.padding);
                pos += n as u64;
            }
        }
        self.cx
            .metadata
            .info
            .piece_matches(piece as u32, hash)
            .unwrap_or(false)
    }
}

impl Drop for PieceReader<'_> {
    fn drop(&mut self) {
        self.close_before(usize::MAX);
    }
}

#[cfg(test)]
mod tests {
    use crate::meta::FileInfo;
    use bitvec::{bitvec, order::Msb0};
    use parking_lot::Mutex;
    use std::collections::HashSet;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{
        CheckContext, Checker, SPOT_CHECKS, SPOT_FILES, TorrentChecker, spot_check_pieces,
    };
    use crate::storage::{FileClaim, TorrentStorage};
    use crate::torrent::{TorrentMetadata, TorrentShared};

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
    fn spot_check_of_a_few_files_takes_one_piece_of_each_and_a_bounded_sample() {
        let files = vec![
            file("Starfall/a.flac", 0..10),
            file("Starfall/b.flac", 10..5000),
        ];
        let mut have = bitvec![u8, Msb0; 0; 5000];
        have[3..].fill(true);
        for seed in 1..20 {
            let picked = spot_check_pieces(&files, &have, &[], seed);
            assert!(picked.contains(&3), "first piece of the first file");
            assert!(picked.contains(&10), "first piece of the second file");
            assert!(picked.len() <= 2 + SPOT_CHECKS);
            assert!(picked.iter().all(|&p| have[p]), "only pieces we claim");
            assert!(picked.windows(2).all(|w| w[0] < w[1]), "sorted, no repeats");
        }
    }

    #[test]
    fn spot_check_of_many_files_stays_small_but_takes_every_suspect_one() {
        let files: Vec<_> = (0..20_000)
            .map(|i| file("Moonforge/page.jpg", i * 3..i * 3 + 3))
            .collect();
        let have = bitvec![u8, Msb0; 1; 60_000];
        for seed in 1..20 {
            let picked = spot_check_pieces(&files, &have, &[], seed);
            assert!(picked.len() >= SPOT_FILES);
            assert!(picked.len() <= SPOT_FILES + SPOT_CHECKS);

            let picked = spot_check_pieces(&files, &have, &[7, 19_999], seed);
            for p in [21, 23, 59_997, 59_999] {
                assert!(picked.contains(&p), "piece {p} of a suspect file");
            }
        }
    }

    #[test]
    fn spot_check_of_nothing_is_nothing() {
        let files = vec![file("Mirelle.bin", 0..8)];
        assert!(spot_check_pieces(&files, &bitvec![u8, Msb0; 0; 8], &[0], 7).is_empty());
    }

    /// Files that open when read and stay open until released.
    #[derive(Default)]
    struct Handles {
        open: Mutex<HashSet<usize>>,
        most: AtomicUsize,
    }

    impl TorrentStorage for Handles {
        fn init(&mut self, _: &TorrentShared, _: &TorrentMetadata) -> anyhow::Result<()> {
            Ok(())
        }
        fn pread_exact(&self, file: usize, _: u64, _: &mut [u8]) -> anyhow::Result<()> {
            let mut open = self.open.lock();
            open.insert(file);
            self.most.fetch_max(open.len(), Ordering::Relaxed);
            Ok(())
        }
        fn pwrite_all(&self, _: usize, _: u64, _: &[u8]) -> anyhow::Result<()> {
            Ok(())
        }
        fn remove_file(&self, _: usize, _: &Path) -> anyhow::Result<()> {
            Ok(())
        }
        fn remove_directory_if_empty(&self, _: &Path) -> anyhow::Result<()> {
            Ok(())
        }
        fn prepare_file(&self, _: usize, _: Option<u64>, _: FileClaim) -> anyhow::Result<()> {
            Ok(())
        }
        fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
            anyhow::bail!("not used")
        }
        fn release_file_handles(&self, file: Option<usize>) {
            self.open.lock().remove(&file.unwrap());
        }
    }

    #[test]
    fn a_full_check_holds_only_the_files_of_one_piece_open() {
        // 500 files of 10,000 bytes, so one or two to a piece of 16 KiB, or parts of three.
        let mut t = b"d4:infod5:filesl".to_vec();
        for i in 0..500 {
            t.extend(format!("d6:lengthi10000e4:pathl8:page {i:03}ee").bytes());
        }
        let pieces = 5_000_000usize.div_ceil(16384);
        t.extend(
            format!(
                "e4:name9:Moonforge12:piece lengthi16384e6:pieces{}:",
                pieces * 20
            )
            .bytes(),
        );
        t.extend(vec![0; pieces * 20]);
        t.extend(b"ee");
        let t = bytes::Bytes::from(t);
        let info = crate::meta::torrent_from_bytes(&t).unwrap().info;
        let metadata = TorrentMetadata::new(info, t).unwrap();
        let files = Handles::default();
        let cx = CheckContext {
            metadata: &metadata,
            files: &files,
            output_folder: Path::new(""),
            renamed: &Default::default(),
            checked_bytes: &Default::default(),
            pause_requested: &Default::default(),
        };
        assert!(
            Checker.full_check(&cx).unwrap().not_any(),
            "every hash is wrong"
        );
        assert!(files.most.load(Ordering::Relaxed) <= 3);
        assert!(files.open.lock().is_empty(), "left open");
    }
}
