//! The torrent's files on disk, plugged into the torrent through its `StorageFactory` and
//! `TorrentStorage` traits.
//!
//! [`check`] checks the files when a torrent starts.
//!
//! Files are opened only while they are used: closed when the torrent pauses, when a file
//! completes (reads reopen it read-only) and after 30 s unused, so other programs can open,
//! move or delete them. A file another program deleted or changed stops the torrent with
//! [`OutsideChange`] instead of being recreated. Renamed
//! files are opened under their new name. Files are sparse unless pre-allocation is on.

pub mod check;
mod file;
mod io;
mod seam;

pub use seam::{
    BoxStorageFactory, OutsideChange, StorageFactory, StorageFactoryExt, TorrentStorage,
};

use std::{
    collections::HashMap,
    fs::OpenOptions,
    io::IoSlice,
    path::{Path, PathBuf},
    time::Duration,
};

use crate::torrent::TorrentMetadata;
use crate::torrent::TorrentShared;
use anyhow::Context;

use file::TorrentFile;

/// Makes a [`FileStorage`] for each torrent.
#[derive(Debug, Default, Clone, Copy)]
pub struct FileStorageFactory {
    /// Reserve each file's full size on disk when the torrent starts, instead of sparse
    /// files that fill in as pieces arrive (a full disk then shows up at once).
    pub preallocate: bool,
}

impl StorageFactory for FileStorageFactory {
    fn create(
        &self,
        shared: &TorrentShared,
        _: &TorrentMetadata,
    ) -> anyhow::Result<Box<dyn TorrentStorage>> {
        Ok(Box::new(FileStorage {
            folder: shared.output_folder().to_owned(),
            files: Vec::new(),
            preallocate: self.preallocate,
            renamed: HashMap::new(),
        }))
    }

    fn clone_box(&self) -> BoxStorageFactory {
        self.boxed()
    }

    fn on_disk(&self) -> bool {
        true
    }
}

/// The files of one torrent, under its output folder.
pub struct FileStorage {
    folder: PathBuf,
    /// One per file of the torrent, by file index; padding files never open.
    files: Vec<TorrentFile>,
    preallocate: bool,
    /// Files the user renamed: file index → path inside `folder`.
    renamed: HashMap<usize, PathBuf>,
}

impl FileStorage {
    fn file(&self, id: usize) -> anyhow::Result<&TorrentFile> {
        self.files.get(id).context("no such file")
    }

    /// Where a write goes: sparse on Windows unless pre-allocating (elsewhere files are
    /// sparse by themselves).
    fn for_writing(
        &self,
        id: usize,
    ) -> anyhow::Result<parking_lot::MappedRwLockReadGuard<'_, std::fs::File>> {
        let f = self.file(id)?;
        #[cfg(windows)]
        if !self.preallocate {
            return f.for_writing_sparse();
        }
        f.for_writing()
    }
}

impl TorrentStorage for FileStorage {
    fn init(&mut self, shared: &TorrentShared, metadata: &TorrentMetadata) -> anyhow::Result<()> {
        self.renamed = shared.membrane_renamed_files();
        let mut files = Vec::with_capacity(metadata.file_infos.len());
        for (idx, info) in metadata.file_infos.iter().enumerate() {
            if info.attrs.padding {
                files.push(TorrentFile::padding());
                continue;
            }
            let path = self
                .folder
                .join(self.renamed.get(&idx).unwrap_or(&info.relative_filename));
            std::fs::create_dir_all(path.parent().context("bug: file without a folder")?)?;
            let f = if shared.allow_overwrite() {
                OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .read(true)
                    .write(true)
                    .open(&path)
            } else {
                OpenOptions::new()
                    .create_new(true)
                    .read(true)
                    .write(true)
                    .open(&path)
            }
            .with_context(|| format!("error opening {path:?}"))?;
            // Closed again right away, like any file not in use: a torrent with tens of
            // thousands of files would otherwise hold that many handles (past the open
            // file limit on Linux) until they go idle.
            let file = TorrentFile::new(path, f);
            file.release();
            files.push(file);
        }
        self.files = files;
        Ok(())
    }

    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        Ok(io::read_exact_at(
            &*self.file(file_id)?.for_reading()?,
            offset,
            buf,
        )?)
    }

    fn pwrite_all(&self, file_id: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        Ok(io::write_all_at(&*self.for_writing(file_id)?, offset, buf)?)
    }

    fn pwrite_all_vectored(
        &self,
        file_id: usize,
        offset: u64,
        bufs: [IoSlice<'_>; 2],
    ) -> anyhow::Result<usize> {
        Ok(io::write_two_at(
            &*self.for_writing(file_id)?,
            offset,
            bufs,
        )?)
    }

    fn remove_file(&self, file_id: usize, filename: &Path) -> anyhow::Result<()> {
        if let Some(f) = self.files.get(file_id) {
            f.release();
        }
        let name = self
            .renamed
            .get(&file_id)
            .map_or(filename, PathBuf::as_path);
        Ok(std::fs::remove_file(self.folder.join(name))?)
    }

    fn remove_directory_if_empty(&self, path: &Path) -> anyhow::Result<()> {
        let path = self.folder.join(path);
        anyhow::ensure!(path.is_dir(), "cannot remove {path:?}: not a folder");
        if std::fs::read_dir(&path)?.next().is_none() {
            std::fs::remove_dir(&path).with_context(|| format!("error removing {path:?}"))
        } else {
            tracing::warn!("did not remove {path:?}: not empty");
            Ok(())
        }
    }

    fn ensure_file_length(&self, file_id: usize, len: u64) -> anyhow::Result<()> {
        let f = self.file(file_id)?;
        if self.preallocate {
            // Reserves the blocks (fallocate on Linux, the allocation size on Windows), so a
            // full disk shows up now rather than halfway through.
            let file = f.for_writing()?;
            if file.metadata()?.len() < len {
                fs4::fs_std::FileExt::allocate(&*file, len)?;
            }
            return Ok(());
        }
        Ok(self.for_writing(file_id)?.set_len(len)?)
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        Ok(Box::new(Self {
            folder: self.folder.clone(),
            files: self.files.iter().map(TorrentFile::take).collect(),
            preallocate: self.preallocate,
            renamed: self.renamed.clone(),
        }))
    }

    fn accept_replaced_file(&self, file_id: usize) {
        if let Ok(f) = self.file(file_id) {
            f.accept_replaced();
        }
    }

    fn release_file_handles(&self, file_id: Option<usize>) {
        match file_id {
            Some(id) => self
                .files
                .get(id)
                .into_iter()
                .for_each(TorrentFile::try_release),
            None => self.files.iter().for_each(TorrentFile::release),
        }
    }

    fn release_idle_file_handles(&self, idle: Duration) {
        self.files.iter().for_each(|f| f.release_if_idle(idle));
    }

    fn check_files_unchanged(&self) -> anyhow::Result<()> {
        for f in &self.files {
            f.check_unchanged()?;
        }
        Ok(())
    }
}
