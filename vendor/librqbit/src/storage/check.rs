//! Membrane: checking a torrent's files when it starts, behind a trait so Membrane's own
//! engine can do it (`SessionOptions::membrane_checker`). `DefaultChecker` is librqbit's
//! own code, used when the session has none.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

use rand::{RngExt, seq::IteratorRandom};

use crate::{
    file_ops::FileOps,
    storage::TorrentStorage,
    torrent_state::TorrentMetadata,
    type_aliases::{BF, BS},
};

/// What a check works on.
pub struct CheckContext<'a> {
    pub metadata: &'a TorrentMetadata,
    pub files: &'a dyn TorrentStorage,
    /// The torrent's folder.
    pub output_folder: &'a Path,
    /// Files the user renamed: file index → path inside `output_folder`.
    pub renamed: &'a HashMap<usize, PathBuf>,
    /// Bytes checked so far, shown as progress while the torrent is checking.
    pub checked_bytes: &'a AtomicU64,
    /// Set when the torrent is paused: a full check stops with an error.
    pub pause_requested: &'a AtomicBool,
}

/// Checks the files of a torrent as it starts. All methods block; they run on a
/// blocking thread.
pub trait TorrentChecker: Send + Sync {
    /// The saved progress says `have` pieces are done. Fail ("files missing: …") when a
    /// file holding any of them is gone or empty, instead of quietly downloading it again.
    fn ensure_files_present(&self, cx: &CheckContext<'_>, have: &BS) -> anyhow::Result<()>;

    /// Hash a sample of the `have` pieces. False if any of them is wrong, and the saved
    /// progress can't be trusted.
    fn spot_check(&self, cx: &CheckContext<'_>, have: &BS) -> bool;

    /// Hash every piece; the pieces that are complete and correct.
    fn full_check(&self, cx: &CheckContext<'_>) -> anyhow::Result<BF>;
}

const MAX_FASTRESUME_CHECKS: usize = 64;

/// librqbit's own checks.
pub struct DefaultChecker;

impl TorrentChecker for DefaultChecker {
    fn ensure_files_present(&self, cx: &CheckContext<'_>, have: &BS) -> anyhow::Result<()> {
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
            if std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) == 0 {
                anyhow::bail!("files missing: {path:?} is gone");
            }
        }
        Ok(())
    }

    fn spot_check(&self, cx: &CheckContext<'_>, have: &BS) -> bool {
        let lengths = cx.metadata.lengths();
        let fo = FileOps::new(&cx.metadata.info, cx.files, &cx.metadata.file_infos);
        let mut to_validate =
            BF::from_boxed_slice(vec![0u8; lengths.piece_bitfield_bytes()].into_boxed_slice());
        let mut queue = have.to_owned();

        // At least one piece from each file we claim to have pieces of.
        for fi in cx.metadata.file_infos.iter() {
            let offset = fi.piece_range_usize().start;
            if let Some(pid) = have
                .get(fi.piece_range_usize())
                .into_iter()
                .flat_map(|s| s.iter_ones())
                .map(|pid| pid + offset)
                .next()
            {
                to_validate.set(pid, true);
                queue.set(pid, false);
            }
        }
        // The rest with decreasing probability.
        let queue = queue.iter_ones().sample(&mut rand::rng(), MAX_FASTRESUME_CHECKS);
        for (tmp_id, piece_id) in queue.into_iter().enumerate() {
            let denom: u32 = (tmp_id + 1).min(50).try_into().unwrap();
            if rand::rng().random_ratio(1, denom) {
                to_validate.set(piece_id, true);
            }
        }

        let count = to_validate.count_ones();
        for (i, piece) in to_validate
            .iter_ones()
            .filter_map(|id| lengths.validate_piece_index(id.try_into().ok()?))
            .enumerate()
        {
            if fo.check_piece(piece).is_err() {
                return false;
            }
            #[allow(clippy::cast_possible_truncation)]
            let progress = (lengths.total_length() as f64 / count as f64 * (i + 1) as f64) as u64;
            cx.checked_bytes
                .store(progress.min(lengths.total_length()), Ordering::Relaxed);
        }
        true
    }

    fn full_check(&self, cx: &CheckContext<'_>) -> anyhow::Result<BF> {
        FileOps::new(&cx.metadata.info, cx.files, &cx.metadata.file_infos)
            .initial_check(cx.checked_bytes, cx.pause_requested)
    }
}
