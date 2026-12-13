// Derived from librqbit 9.1.0 (Apache-2.0, see bt/LICENSE); changed by Membrane.
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Instant,
};

use anyhow::Context;

use size_format::SizeFormatterBinary as SF;
use tracing::{info, trace, warn};

use crate::bt::{
    bitv::BitV,
    bitv_factory::BitVFactory,
    chunk_tracker::{ChunkTracker, compute_selected_pieces},
    storage::check::{CheckContext, TorrentChecker},
    type_aliases::FileStorage,
};

use super::{ManagedTorrentShared, TorrentMetadata, paused::TorrentStatePaused};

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

pub struct TorrentStateInitializing {
    pub(crate) files: FileStorage,
    pub(crate) shared: Arc<ManagedTorrentShared>,
    pub(crate) metadata: Arc<TorrentMetadata>,
    pub(crate) only_files: Option<Vec<usize>>,
    pub(crate) checked_bytes: AtomicU64,
    pause_requested: AtomicBool,
    check_running: AtomicBool,
    kind: CheckKind,
    /// The peers of a start asked for while the check ran, used when it ends.
    pub(crate) pending_peer_rx: parking_lot::Mutex<Option<crate::bt::type_aliases::PeerStream>>,
}

impl TorrentStateInitializing {
    pub fn new(
        shared: Arc<ManagedTorrentShared>,
        metadata: Arc<TorrentMetadata>,
        only_files: Option<Vec<usize>>,
        files: FileStorage,
        kind: CheckKind,
    ) -> Self {
        Self {
            shared,
            metadata,
            only_files,
            files,
            checked_bytes: AtomicU64::new(0),
            pause_requested: AtomicBool::new(false),
            check_running: AtomicBool::new(false),
            kind,
            pending_peer_rx: Default::default(),
        }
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

    pub(crate) fn try_start_check(&self) -> bool {
        self.check_running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// Whether the check is running (or about to).
    pub(crate) fn is_check_running(&self) -> bool {
        self.check_running.load(Ordering::Acquire)
    }

    pub(crate) fn finish_check(&self) {
        self.check_running.store(false, Ordering::Release);
    }

    fn check_context<'a>(
        &'a self,
        folder: &'a std::path::Path,
        renamed: &'a std::collections::HashMap<usize, std::path::PathBuf>,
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

    async fn validate_fastresume(
        &self,
        checker: &dyn TorrentChecker,
        folder: &std::path::Path,
        renamed: &std::collections::HashMap<usize, std::path::PathBuf>,
        bitv_factory: &dyn BitVFactory,
        have_pieces: Option<Box<dyn BitV>>,
    ) -> Option<Box<dyn BitV>> {
        let hp = have_pieces?;
        let actual = hp.as_bytes().len();
        let expected = self.metadata.lengths().piece_bitfield_bytes();
        if actual != expected {
            warn!(
                actual,
                expected,
                "the bitfield loaded isn't of correct length, ignoring it, will do full check"
            );
            return None;
        }

        let good = self
            .shared
            .spawner
            .block_in_place_with_semaphore(|| {
                checker.spot_check(&self.check_context(folder, renamed), hp.as_slice())
            })
            .await;

        if !good {
            warn!(
                id = ?self.shared.id,
                info_hash = ?self.shared.info_hash,
                "data corrupted, ignoring fastresume data"
            );
            if let Err(e) = bitv_factory.clear(self.shared.info_hash).await {
                warn!(id=?self.shared.id, info_hash = ?self.shared.info_hash, "error clearing bitfield: {e:#}");
            }
            self.checked_bytes.store(0, Ordering::Relaxed);
            return None;
        }

        Some(hp)
    }

    pub async fn check(&self) -> anyhow::Result<TorrentStatePaused> {
        let id = self.shared.info_hash;
        let session = self.shared.session.upgrade().context("session is dead")?;
        let bitv_factory = session.bitv_factory.clone();
        let checker = session.membrane_checker.clone();
        drop(session);
        let renamed = self.shared.membrane_renamed_files();
        let folder = self.shared.output_folder();
        let clear = |why: &'static str| {
            let bitv_factory = bitv_factory.clone();
            async move {
                if let Err(e) = bitv_factory.clear(id).await {
                    warn!(id=?self.shared.id, info_hash = ?self.shared.info_hash, error=?e, "error clearing bitfield ({why})");
                }
            }
        };
        let mut have_pieces = if self.kind == CheckKind::Full {
            clear("full check").await;
            None
        } else {
            bitv_factory
                .load(id)
                .await
                .context("error loading have_pieces")?
        };

        // If the saved state says we have pieces of a file but the file is gone
        // (folder moved, drive unplugged), stop with an error instead of silently
        // rechecking and downloading everything again. Resuming after the error does
        // the full check.
        if let Some(hp) = have_pieces.as_ref() {
            let present = checker.ensure_files_present(&self.check_context(&folder, &renamed), hp.as_slice());
            match (present, self.kind) {
                (Ok(()), _) => {}
                (Err(e), CheckKind::AfterError) => {
                    info!("resuming after an error with files gone ({e:#}): full check");
                    clear("files gone").await;
                    have_pieces = None;
                }
                (Err(e), _) => return Err(e),
            }
        }

        let have_pieces = self
            .validate_fastresume(&*checker, &folder, &renamed, &*bitv_factory, have_pieces)
            .await;

        let have_pieces = match have_pieces {
            Some(h) => h,
            None => {
                info!("Doing initial checksum validation, this might take a while...");
                let have_pieces = self
                    .shared
                    .spawner
                    .block_in_place_with_semaphore(|| {
                        checker.full_check(&self.check_context(&folder, &renamed))
                    })
                    .await?;
                bitv_factory
                    .store_initial_check(id, have_pieces)
                    .await
                    .context("error storing initial check bitfield")?
            }
        };

        let selected_pieces = compute_selected_pieces(
            self.metadata.lengths(),
            |idx| {
                self.only_files
                    .as_ref()
                    .map(|o| o.contains(&idx))
                    .unwrap_or(true)
            },
            &self.metadata.file_infos,
        );

        let chunk_tracker = ChunkTracker::new(
            have_pieces.into_dyn(),
            selected_pieces,
            *self.metadata.lengths(),
            &self.metadata.file_infos,
        )
        .context("error creating chunk tracker")?;

        let hns = chunk_tracker.get_hns();

        info!(
            torrent=?self.shared.id,
            "Initial check results: have {}, needed {}, total selected {}",
            SF::new(hns.have_bytes),
            SF::new(hns.needed_bytes),
            SF::new(hns.selected_bytes)
        );

        // Ensure file lengths are correct, and reopen read-only.
        self.shared
            .spawner
            .block_in_place_with_semaphore(|| {
                for (idx, fi) in self.metadata.file_infos.iter().enumerate() {
                    if self
                        .only_files
                        .as_ref()
                        .map(|v| v.contains(&idx))
                        .unwrap_or(true)
                    {
                        let now = Instant::now();
                        if fi.attrs.padding {
                            continue;
                        }
                        if let Err(err) = self.files.ensure_file_length(idx, fi.len) {
                            warn!(
                                id=?self.shared.id, info_hash = ?self.shared.info_hash,
                                "Error setting length for file {:?} to {}: {:#?}",
                                fi.relative_filename, fi.len, err
                            );
                        } else {
                            trace!(
                                "Set length for file {:?} to {} in {:?}",
                                fi.relative_filename,
                                SF::new(fi.len),
                                now.elapsed()
                            );
                        }
                    }
                }
                Ok::<_, anyhow::Error>(())
            })
            .await?;

        let paused = TorrentStatePaused {
            shared: self.shared.clone(),
            metadata: self.metadata.clone(),
            files: self.files.take()?,
            chunk_tracker,
        };
        Ok(paused)
    }
}
