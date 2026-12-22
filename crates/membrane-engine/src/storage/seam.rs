//! What the torrent asks of its storage, and how a session makes one storage per torrent.
//! [`FileStorageFactory`](super::FileStorageFactory) is the one on disk; tests plug in
//! others (a disk that fails, say).
//!
//! Every call blocks and runs on a blocking thread or in the download loop's write path:
//! reads and writes go straight between a peer's buffer and the file at an offset, with no
//! copy through an async file layer and no lock across files.

use std::{io::IoSlice, path::Path, time::Duration};

use crate::meta::ValidPieceIndex;
use crate::torrent::{TorrentMetadata, TorrentShared};

/// A file another program deleted or changed while the torrent wasn't holding it open. A
/// storage returns it from reads, writes and [`TorrentStorage::check_files_unchanged`]; the
/// torrent then stops with it as its error, and the owner checks the files again or
/// removes the torrent. Membrane never keeps a file from other programs.
#[derive(Debug, thiserror::Error)]
pub enum OutsideChange {
    #[error("files missing: {0:?} is gone")]
    Gone(std::path::PathBuf),
    #[error("files changed: {0:?} was changed by another program")]
    Changed(std::path::PathBuf),
    #[error("files in the way: {0:?} is a different file")]
    InTheWay(std::path::PathBuf),
}

/// What the check that just ran says about a file, for [`TorrentStorage::prepare_file`]: a
/// file by the torrent's name isn't always the torrent's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileClaim {
    /// Some of its pieces are good.
    Ours,
    /// None is good (yet). A file longer than the torrent's is somebody else's.
    Unproven,
    /// None is good, and nothing was downloaded to it before: whatever it holds is
    /// somebody else's.
    New,
}

/// One torrent's files. Files are numbered as in the torrent's metadata.
pub trait TorrentStorage: Send + Sync {
    /// Opens or creates what the files need, once, before any read or write.
    fn init(&mut self, shared: &TorrentShared, metadata: &TorrentMetadata) -> anyhow::Result<()>;

    /// Fills `buf` from file `file_id` at `offset`.
    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()>;

    /// Writes all of `buf` to file `file_id` at `offset`.
    fn pwrite_all(&self, file_id: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()>;

    /// Writes both slices one after the other from `offset` (a block that wraps around a
    /// peer's receive buffer); the bytes written.
    fn pwrite_all_vectored(
        &self,
        file_id: usize,
        offset: u64,
        bufs: [IoSlice<'_>; 2],
    ) -> anyhow::Result<usize> {
        let mut at = offset;
        for b in &bufs {
            self.pwrite_all(file_id, at, b)?;
            at += b.len() as u64;
        }
        Ok(usize::try_from(at - offset).unwrap_or(usize::MAX))
    }

    /// Deletes file `file_id`, found at `filename` (removing a torrent with its files).
    fn remove_file(&self, file_id: usize, filename: &Path) -> anyhow::Result<()>;

    /// Deletes the folder `path` if nothing is left in it.
    fn remove_directory_if_empty(&self, path: &Path) -> anyhow::Result<()>;

    /// Makes file `file_id` ready for use at the end of a check: with `length`, there and
    /// exactly that long; without, as it is, even if it isn't there (the first write to it
    /// makes it). Leaves it closed if it was. Fails with
    /// [`OutsideChange::InTheWay`] for a file that isn't the torrent's, by its `claim`.
    fn prepare_file(
        &self,
        file_id: usize,
        length: Option<u64>,
        claim: FileClaim,
    ) -> anyhow::Result<()>;

    /// [`TorrentStorage::init`] for a torrent that comes back as the session starts: may
    /// leave the files alone, for the torrent's check to prepare them.
    fn init_later(
        &mut self,
        shared: &TorrentShared,
        metadata: &TorrentMetadata,
    ) -> anyhow::Result<()> {
        self.init(shared, metadata)
    }

    /// Files were renamed inside the output folder ([`TorrentShared::renamed_files`]): takes
    /// those under their new names and leaves the others alone. False if it can't, or if the
    /// torrent moved: then it needs a new storage.
    fn files_renamed(&mut self, _shared: &TorrentShared) -> anyhow::Result<bool> {
        Ok(false)
    }

    /// Hands over the files to a new owner and leaves this one empty, so that whatever
    /// still holds it (a paused torrent's last task) can no longer touch them.
    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>>;

    /// A piece passed its check.
    fn on_piece_completed(&self, _piece: ValidPieceIndex) -> anyhow::Result<()> {
        Ok(())
    }

    /// Closes the handles of one file (`Some`) or of all (`None`) so other programs can
    /// use them freely; the next read or write opens the file again. Called when a file
    /// completes and when the torrent pauses.
    fn release_file_handles(&self, _file_id: Option<usize>) {}

    /// The engine itself replaced a closed file (a file reused from another torrent,
    /// BEP 38): take it as it is now rather than as changed by another program.
    fn accept_replaced_file(&self, _file_id: usize) {}

    /// Closes the handles of files nobody read or wrote for `idle`.
    fn release_idle_file_handles(&self, _idle: Duration) {}

    /// Fails with [`OutsideChange`] if another program deleted or changed a file while its
    /// handle was closed.
    fn check_files_unchanged(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

impl<S: TorrentStorage + ?Sized> TorrentStorage for Box<S> {
    fn init(&mut self, shared: &TorrentShared, metadata: &TorrentMetadata) -> anyhow::Result<()> {
        (**self).init(shared, metadata)
    }
    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        (**self).pread_exact(file_id, offset, buf)
    }
    fn pwrite_all(&self, file_id: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        (**self).pwrite_all(file_id, offset, buf)
    }
    fn pwrite_all_vectored(
        &self,
        file_id: usize,
        offset: u64,
        bufs: [IoSlice<'_>; 2],
    ) -> anyhow::Result<usize> {
        (**self).pwrite_all_vectored(file_id, offset, bufs)
    }
    fn remove_file(&self, file_id: usize, filename: &Path) -> anyhow::Result<()> {
        (**self).remove_file(file_id, filename)
    }
    fn remove_directory_if_empty(&self, path: &Path) -> anyhow::Result<()> {
        (**self).remove_directory_if_empty(path)
    }
    fn prepare_file(
        &self,
        file_id: usize,
        length: Option<u64>,
        claim: FileClaim,
    ) -> anyhow::Result<()> {
        (**self).prepare_file(file_id, length, claim)
    }
    fn init_later(
        &mut self,
        shared: &TorrentShared,
        metadata: &TorrentMetadata,
    ) -> anyhow::Result<()> {
        (**self).init_later(shared, metadata)
    }
    fn files_renamed(&mut self, shared: &TorrentShared) -> anyhow::Result<bool> {
        (**self).files_renamed(shared)
    }
    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        (**self).take()
    }
    fn on_piece_completed(&self, piece: ValidPieceIndex) -> anyhow::Result<()> {
        (**self).on_piece_completed(piece)
    }
    fn release_file_handles(&self, file_id: Option<usize>) {
        (**self).release_file_handles(file_id)
    }
    fn accept_replaced_file(&self, file_id: usize) {
        (**self).accept_replaced_file(file_id)
    }
    fn release_idle_file_handles(&self, idle: Duration) {
        (**self).release_idle_file_handles(idle)
    }
    fn check_files_unchanged(&self) -> anyhow::Result<()> {
        (**self).check_files_unchanged()
    }
}

/// Makes the storage of each torrent a session adds.
pub trait StorageFactory: Send + Sync + 'static {
    /// A storage for this torrent, not yet initialized.
    fn create(
        &self,
        shared: &TorrentShared,
        metadata: &TorrentMetadata,
    ) -> anyhow::Result<Box<dyn TorrentStorage>>;

    /// A storage for this torrent, ready for reads and writes.
    fn create_and_init(
        &self,
        shared: &TorrentShared,
        metadata: &TorrentMetadata,
    ) -> anyhow::Result<Box<dyn TorrentStorage>> {
        let mut s = self.create(shared, metadata)?;
        s.init(shared, metadata)?;
        Ok(s)
    }

    /// Its torrents' files are on disk, in their output folder: they can be checked,
    /// moved and renamed there, and saved progress means something.
    fn on_disk(&self) -> bool {
        false
    }

    fn clone_box(&self) -> BoxStorageFactory;
}

pub type BoxStorageFactory = Box<dyn StorageFactory>;

/// `factory.boxed()` for any factory.
pub trait StorageFactoryExt {
    fn boxed(self) -> BoxStorageFactory;
}

impl<F: StorageFactory> StorageFactoryExt for F {
    fn boxed(self) -> BoxStorageFactory {
        Box::new(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct OnDisk;

    impl StorageFactory for OnDisk {
        fn create(
            &self,
            _: &TorrentShared,
            _: &TorrentMetadata,
        ) -> anyhow::Result<Box<dyn TorrentStorage>> {
            anyhow::bail!("not needed")
        }
        fn on_disk(&self) -> bool {
            true
        }
        fn clone_box(&self) -> BoxStorageFactory {
            OnDisk.boxed()
        }
    }

    #[test]
    fn on_disk_survives_boxing_and_cloning() {
        let f = OnDisk.boxed();
        assert!(f.on_disk());
        assert!(f.clone_box().on_disk());
    }

    /// A storage that only counts the calls the defaults don't cover.
    #[derive(Default)]
    struct Counting {
        released: std::sync::atomic::AtomicUsize,
    }

    impl TorrentStorage for Counting {
        fn init(&mut self, _: &TorrentShared, _: &TorrentMetadata) -> anyhow::Result<()> {
            Ok(())
        }
        fn pread_exact(&self, _: usize, _: u64, _: &mut [u8]) -> anyhow::Result<()> {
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
        fn prepare_file(
            &self,
            _: usize,
            _: Option<u64>,
            _: super::FileClaim,
        ) -> anyhow::Result<()> {
            Ok(())
        }
        fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
            Ok(Box::<Counting>::default())
        }
        fn release_file_handles(&self, _: Option<usize>) {
            self.released
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        fn check_files_unchanged(&self) -> anyhow::Result<()> {
            Err(OutsideChange::Gone("Starfall.bin".into()).into())
        }
    }

    // What a torrent holds is a `Box<dyn TorrentStorage>`: a method the box doesn't
    // forward would silently fall back to the default and do nothing.
    #[test]
    fn a_boxed_storage_forwards_the_methods_with_defaults() {
        let inner = Box::<Counting>::default();
        let boxed: Box<dyn TorrentStorage> = Box::new(inner);
        boxed.release_file_handles(None);
        assert!(boxed.check_files_unchanged().is_err());
        let written = boxed
            .pwrite_all_vectored(0, 0, [IoSlice::new(b"Moon"), IoSlice::new(b"forge")])
            .unwrap();
        assert_eq!(written, 9);
    }
}
