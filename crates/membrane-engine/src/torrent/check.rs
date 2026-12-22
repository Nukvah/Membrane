//! A torrent checking its files as it starts. The saved finished-pieces file is trusted
//! after a spot check; without one (or when it fails) every piece is hashed. The hashing
//! itself is the session's [`TorrentChecker`]. A paused torrent coming back takes its saved
//! pieces as they are and is checked when it is resumed.

use crate::torrent::FileStorage;
use crate::torrent::PeerStream;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use anyhow::Context;
use parking_lot::Mutex;
use size_format::SizeFormatterBinary as SF;
use tracing::{info, warn};

use crate::pieces::{PieceMap, selected_pieces};
use crate::storage::check::{CheckContext, TorrentChecker};
use crate::storage::{FileClaim, OutsideChange};
use crate::store::have::{BoxHaveBits, HaveStore};

use super::{PausedTorrent, TorrentMetadata, TorrentShared};

/// How a check starts out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckKind {
    /// A normal start: trust the saved pieces after a spot check.
    Saved,
    /// Resuming a torrent stopped by an error (a write failing on a full disk, files gone):
    /// the saved pieces still count if their files are there and pass the spot check, so a
    /// passing error doesn't cost a full check of a big torrent. Files gone: full check.
    AfterError,
    /// The user asked for a recheck: every piece from scratch.
    Full,
}

pub struct CheckingTorrent {
    pub(crate) files: FileStorage,
    pub(crate) shared: Arc<TorrentShared>,
    pub(crate) metadata: Arc<TorrentMetadata>,
    /// Whether each file is to be downloaded, `None` for all of them.
    wanted: Option<Vec<bool>>,
    /// Bytes hashed so far, the progress shown while checking.
    pub(crate) checked_bytes: AtomicU64,
    pause_requested: AtomicBool,
    running: AtomicBool,
    kind: CheckKind,
    /// The peers of a start asked for while the check ran, used when it ends.
    pub(crate) pending_peer_rx: Mutex<Option<PeerStream>>,
    /// Files to take from other torrents before checking (BEP 38), for a new torrent.
    reuse: Mutex<Vec<crate::session::ReuseFile>>,
}

impl CheckingTorrent {
    pub fn new(
        shared: Arc<TorrentShared>,
        metadata: Arc<TorrentMetadata>,
        only_files: Option<Vec<usize>>,
        files: FileStorage,
        kind: CheckKind,
    ) -> Self {
        let wanted = only_files.map(|only| {
            let mut wanted = vec![false; metadata.file_infos.len()];
            for i in only {
                if let Some(w) = wanted.get_mut(i) {
                    *w = true;
                }
            }
            wanted
        });
        Self {
            files,
            shared,
            metadata,
            wanted,
            checked_bytes: AtomicU64::new(0),
            pause_requested: AtomicBool::new(false),
            running: AtomicBool::new(false),
            kind,
            pending_peer_rx: Mutex::new(None),
            reuse: Mutex::new(Vec::new()),
        }
    }

    /// Files to put in place from other torrents before the check (BEP 38).
    pub(crate) fn set_reuse(&self, reuse: Vec<crate::session::ReuseFile>) {
        *self.reuse.lock() = reuse;
    }

    pub(crate) fn request_pause(&self) {
        self.pause_requested.store(true, Ordering::Relaxed);
    }

    pub(crate) fn clear_pause_request(&self) {
        self.pause_requested.store(false, Ordering::Relaxed);
    }

    pub(crate) fn is_pause_requested(&self) -> bool {
        self.pause_requested.load(Ordering::Relaxed)
    }

    /// Marks the check as running; false if it already is.
    pub(crate) fn try_start_check(&self) -> bool {
        !self.running.swap(true, Ordering::AcqRel)
    }

    /// Whether the check is running (or about to).
    pub(crate) fn is_check_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub(crate) fn finish_check(&self) {
        self.running.store(false, Ordering::Release);
    }

    fn wanted(&self, file: usize) -> bool {
        (self.wanted.as_ref()).is_none_or(|w| w.get(file).copied().unwrap_or(false))
    }

    fn context<'a>(
        &'a self,
        folder: &'a Path,
        renamed: &'a HashMap<usize, PathBuf>,
    ) -> CheckContext<'a> {
        CheckContext {
            metadata: &self.metadata,
            files: &*self.files,
            output_folder: folder,
            renamed,
            checked_bytes: &self.checked_bytes,
            pause_requested: &self.pause_requested,
        }
    }

    /// For a torrent that stays paused: its saved pieces, without looking at the files (that
    /// waits until it starts). `None` if it needs a check now.
    pub async fn take_saved(&self) -> anyhow::Result<Option<PausedTorrent>> {
        if self.kind != CheckKind::Saved || !self.reuse.lock().is_empty() {
            return Ok(None);
        }
        let session = self.shared.session.upgrade().context("session is dead")?;
        let saved = session.have_store.clone();
        drop(session);
        let have = saved
            .load(self.shared.info_hash)
            .await
            .context("error loading the finished pieces")?;
        match have {
            Some(h) if h.bytes().len() == self.metadata.lengths().piece_bitfield_bytes() => {
                self.paused_with(self.piece_map(h)?, true).map(Some)
            }
            _ => Ok(None),
        }
    }

    fn piece_map(&self, have: BoxHaveBits) -> anyhow::Result<PieceMap> {
        let lengths = *self.metadata.lengths();
        let selected = selected_pieces(&lengths, &self.metadata.file_infos, |i| self.wanted(i));
        PieceMap::new(have, selected, lengths, &self.metadata.file_infos)
            .context("error creating the piece map")
    }

    fn paused_with(&self, pieces: PieceMap, unchecked: bool) -> anyhow::Result<PausedTorrent> {
        Ok(PausedTorrent {
            shared: self.shared.clone(),
            metadata: self.metadata.clone(),
            files: self.files.take()?,
            pieces: Box::new(pieces),
            unchecked,
        })
    }

    /// Checks the files and returns the paused torrent with its piece map.
    pub async fn check(&self) -> anyhow::Result<PausedTorrent> {
        let hash = self.shared.info_hash;
        let session = self.shared.session.upgrade().context("session is dead")?;
        let saved = session.have_store.clone();
        let checker = session.checker.clone();
        drop(session);
        let renamed = self.shared.renamed_files();
        let folder = self.shared.output_folder();
        let reuse = std::mem::take(&mut *self.reuse.lock());
        let mut placed = HashSet::new();
        if !reuse.is_empty() {
            let files = &self.metadata.file_infos;
            placed = self
                .shared
                .blocking
                .run(|| {
                    crate::session::reuse_place(
                        &folder,
                        &renamed,
                        files,
                        |i| self.wanted(i),
                        &reuse,
                    )
                })
                .await;
            for &i in &placed {
                self.files.accept_replaced_file(i);
            }
            let mut map = self.shared.kept.reused.lock();
            for r in reuse.iter().filter(|r| placed.contains(&r.file)) {
                map.insert(r.file, r.from_name.clone());
            }
        }
        let cx = self.context(&folder, &renamed);

        let mut have = match saved.load(hash).await {
            // Not needed for a full check.
            Err(_) if self.kind == CheckKind::Full => None,
            loaded => loaded.context("error loading the finished pieces")?,
        };
        // Never checked before, or only to find another file in the way.
        let first = have.is_none() && placed.is_empty();
        if self.kind == CheckKind::Full {
            forget(&*saved, self, "full check").await;
            have = None;
        }

        // The saved progress has pieces of a file that is gone (folder moved, drive
        // unplugged): stop with an error rather than quietly download it all again.
        // Resuming after that error checks everything.
        let mut suspect = Vec::new();
        if let Some(h) = &have {
            let looked = self
                .shared
                .blocking
                .run(|| checker.look_at_files(&cx, h.bits(), h.saved_at()))
                .await;
            match looked {
                Ok(files) => suspect = files,
                Err(e) if self.kind != CheckKind::AfterError => return Err(e),
                Err(e) => {
                    info!("resuming after an error with files gone ({e:#}): full check");
                    forget(&*saved, self, "files gone").await;
                    have = None;
                }
            }
        }
        let have = match have {
            Some(h) => self.trust_saved(&*checker, &cx, &*saved, h, &suspect).await,
            None => None,
        };
        let have = match have {
            Some(h) => h,
            None => {
                info!("checking every piece, this may take a while");
                let bits = self.shared.blocking.run(|| checker.full_check(&cx)).await?;
                saved
                    .store_checked(hash, bits)
                    .await
                    .context("error saving the check's result")?
            }
        };

        let pieces = self.piece_map(have)?;
        if !placed.is_empty() {
            // Only files the check found whole count as reused.
            let per_file = pieces.per_file();
            let files = &self.metadata.file_infos;
            self.shared.kept.reused.lock().retain(|&i, _| {
                !placed.contains(&i) || per_file.get(i) == files.get(i).map(|f| &f.len)
            });
            if let Some(s) = self.shared.session.upgrade() {
                s.save_id(self.shared.id).await;
            }
        }
        let t = pieces.totals();
        info!(
            torrent = ?self.shared.id,
            "checked: have {}, need {}, selected {}",
            SF::new(t.have_bytes),
            SF::new(t.needed_bytes),
            SF::new(t.selected_bytes)
        );

        if let Err(e) = self.prepare_files(pieces.per_file(), first).await {
            // Looked at from the start again next time: with saved pieces, however few, the
            // file would count as the torrent's.
            if first {
                drop(pieces);
                forget(&*saved, self, "another file is in the way").await;
            }
            return Err(e);
        }
        self.paused_with(pieces, false)
    }

    /// The saved pieces, if they are the right size and a sample of them hashes right.
    async fn trust_saved(
        &self,
        checker: &dyn TorrentChecker,
        cx: &CheckContext<'_>,
        saved: &dyn HaveStore,
        mut have: BoxHaveBits,
        suspect: &[usize],
    ) -> Option<BoxHaveBits> {
        let expected = self.metadata.lengths().piece_bitfield_bytes();
        if have.bytes().len() != expected {
            warn!(
                len = have.bytes().len(),
                expected, "the saved pieces are for another size, checking everything"
            );
            return None;
        }
        let unproven = have.unproven();
        if !unproven.is_empty() {
            let bad = self
                .shared
                .blocking
                .run(|| checker.bad_pieces(cx, &unproven))
                .await;
            info!(
                id = ?self.shared.id,
                looked_at = unproven.len(),
                bad = bad.len(),
                "not stopped cleanly last time: looked at the last pieces again"
            );
            for p in bad {
                have.bits_mut().set(p, false);
            }
            have.proved();
            if let Err(e) = have.save() {
                warn!(id = ?self.shared.id, "error saving the finished pieces: {e:#}");
            }
        }
        let good = self
            .shared
            .blocking
            .run(|| checker.spot_check(cx, have.bits(), suspect))
            .await;
        if !good {
            warn!(id = ?self.shared.id, "saved pieces failed the spot check, checking everything");
            forget(saved, self, "spot check failed").await;
            self.checked_bytes.store(0, Ordering::Relaxed);
            return None;
        }
        // The changed files are fine: the next start needn't look closer at them again.
        if !suspect.is_empty()
            && let Err(e) = have.confirm()
        {
            warn!(id = ?self.shared.id, "error saving the finished pieces: {e:#}");
        }
        Some(have)
    }

    /// Makes sure the wanted files are there, at their full length. One not wanted isn't
    /// made, unless it gets the end of a piece it shares with a wanted neighbour.
    ///
    /// Stops at a file that isn't the torrent's instead of writing over it. `good`: bytes of
    /// good pieces per file; `first`: the torrent was never checked before.
    async fn prepare_files(&self, good: &[u64], first: bool) -> anyhow::Result<()> {
        // In a torrent of several files, a good file can have no good piece (one shared with
        // a neighbour that isn't there yet), and they have a folder of their own.
        let mut real = (self.metadata.file_infos.iter()).filter(|f| !f.attrs.padding);
        let alone = real.next().is_some() && real.next().is_none();
        self.shared
            .blocking
            .run(|| {
                for (i, fi) in self.metadata.file_infos.iter().enumerate() {
                    if fi.attrs.padding {
                        continue;
                    }
                    let length = self.wanted(i).then_some(fi.len);
                    let claim = match good.get(i).copied() {
                        Some(1..) => FileClaim::Ours,
                        _ if first && alone => FileClaim::New,
                        _ => FileClaim::Unproven,
                    };
                    if let Err(e) = self.files.prepare_file(i, length, claim) {
                        // A new torrent whose files can't be made says so at once.
                        if e.is::<OutsideChange>() || (first && length.is_some()) {
                            return Err(e);
                        }
                        warn!(id = ?self.shared.id, "can't prepare {:?} ({} bytes): {e:#}", fi.relative_filename, fi.len);
                    }
                }
                Ok::<_, anyhow::Error>(())
            })
            .await
    }
}

/// Deletes the saved finished pieces.
async fn forget(saved: &dyn HaveStore, t: &CheckingTorrent, why: &str) {
    if let Err(e) = saved.clear(t.shared.info_hash).await {
        warn!(id = ?t.shared.id, "error clearing the saved pieces ({why}): {e:#}");
    }
}
