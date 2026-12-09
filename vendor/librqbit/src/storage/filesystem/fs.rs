use std::{
    fs::OpenOptions,
    io::IoSlice,
    path::{Path, PathBuf},
};

use anyhow::Context;
use tracing::warn;

use crate::{
    storage::{StorageFactoryExt, filesystem::opened_file::OurFileExt},
    torrent_state::{ManagedTorrentShared, TorrentMetadata},
};

use crate::storage::{StorageFactory, TorrentStorage};

use super::opened_file::OpenedFile;

#[derive(Default, Clone, Copy)]
pub struct FilesystemStorageFactory {
    /// Membrane: reserve each file's full size on disk up front instead of leaving
    /// sparse files that fill in as pieces arrive.
    pub preallocate: bool,
}

impl StorageFactory for FilesystemStorageFactory {
    type Storage = FilesystemStorage;

    fn create(
        &self,
        shared: &ManagedTorrentShared,
        _metadata: &TorrentMetadata,
    ) -> anyhow::Result<FilesystemStorage> {
        Ok(FilesystemStorage {
            output_folder: shared.options.output_folder.clone(),
            opened_files: Default::default(),
            preallocate: self.preallocate,
            renamed: Default::default(),
        })
    }

    fn clone_box(&self) -> crate::storage::BoxStorageFactory {
        self.boxed()
    }

    fn on_disk(&self) -> bool {
        true
    }
}

pub struct FilesystemStorage {
    pub(crate) output_folder: PathBuf,
    pub(crate) opened_files: Vec<OpenedFile>,
    pub(crate) preallocate: bool,
    /// Membrane: files the user renamed, by file index → path inside the output folder.
    pub(crate) renamed: std::collections::HashMap<usize, PathBuf>,
}

impl FilesystemStorage {
    #[allow(dead_code)]
    pub(crate) fn take_fs(&self) -> anyhow::Result<Self> {
        Ok(Self {
            opened_files: self
                .opened_files
                .iter()
                .map(|f| f.take_clone())
                .collect::<anyhow::Result<Vec<_>>>()?,
            output_folder: self.output_folder.clone(),
            preallocate: self.preallocate,
            renamed: self.renamed.clone(),
        })
    }
}

impl TorrentStorage for FilesystemStorage {
    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        self.opened_files
            .get(file_id)
            .context("no such file")?
            .lock_read()?
            .pread_exact(offset, buf)
    }

    fn pwrite_all(&self, file_id: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        let of = self.opened_files.get(file_id).context("no such file")?;
        #[cfg(windows)]
        if !self.preallocate {
            return of.try_mark_sparse()?.pwrite_all(offset, buf);
        }
        #[cfg(windows)]
        return of.lock_for_writing()?.pwrite_all(offset, buf);
        #[cfg(not(windows))]
        return of.lock_for_writing()?.pwrite_all(offset, buf);
    }

    fn pwrite_all_vectored(
        &self,
        file_id: usize,
        offset: u64,
        bufs: [IoSlice<'_>; 2],
    ) -> anyhow::Result<usize> {
        let of = self.opened_files.get(file_id).context("no such file")?;
        #[cfg(windows)]
        if !self.preallocate {
            return of.try_mark_sparse()?.pwrite_all_vectored(offset, bufs);
        }
        #[cfg(windows)]
        return of.lock_for_writing()?.pwrite_all_vectored(offset, bufs);
        #[cfg(not(windows))]
        return of.lock_for_writing()?.pwrite_all_vectored(offset, bufs);
    }

    fn remove_file(&self, file_id: usize, filename: &Path) -> anyhow::Result<()> {
        if let Some(f) = self.opened_files.get(file_id) {
            f.release();
        }
        let filename = self.renamed.get(&file_id).map_or(filename, PathBuf::as_path);
        Ok(std::fs::remove_file(self.output_folder.join(filename))?)
    }

    fn ensure_file_length(&self, file_id: usize, len: u64) -> anyhow::Result<()> {
        let f = &self.opened_files.get(file_id).context("no such file")?;
        if self.preallocate {
            // Reserves the blocks (fallocate on Linux, the file's allocation size on
            // Windows), so a full disk shows up now rather than halfway through.
            let file = f.lock_for_writing()?;
            if file.metadata()?.len() < len {
                fs4::fs_std::FileExt::allocate(&*file, len)?;
            }
            return Ok(());
        }
        #[cfg(windows)]
        drop(f.try_mark_sparse()?);
        Ok(f.lock_for_writing()?.set_len(len)?)
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        Ok(Box::new(Self {
            opened_files: self
                .opened_files
                .iter()
                .map(|f| f.take_clone())
                .collect::<anyhow::Result<Vec<_>>>()?,
            output_folder: self.output_folder.clone(),
            preallocate: self.preallocate,
            renamed: self.renamed.clone(),
        }))
    }

    fn release_file_handles(&self, file_id: Option<usize>) {
        match file_id {
            Some(id) => {
                if let Some(f) = self.opened_files.get(id) {
                    f.try_release();
                }
            }
            None => self.opened_files.iter().for_each(OpenedFile::release),
        }
    }

    fn release_idle_file_handles(&self, idle: std::time::Duration) {
        for f in &self.opened_files {
            f.release_if_idle(idle);
        }
    }

    fn check_files_unchanged(&self) -> anyhow::Result<()> {
        for f in &self.opened_files {
            f.check_unchanged()?;
        }
        Ok(())
    }

    fn remove_directory_if_empty(&self, path: &Path) -> anyhow::Result<()> {
        let path = self.output_folder.join(path);
        if !path.is_dir() {
            anyhow::bail!("cannot remove dir: {path:?} is not a directory")
        }
        if std::fs::read_dir(&path)?.count() == 0 {
            std::fs::remove_dir(&path).with_context(|| format!("error removing {path:?}"))
        } else {
            warn!("did not remove {path:?} as it was not empty");
            Ok(())
        }
    }

    fn init(
        &mut self,
        shared: &ManagedTorrentShared,
        metadata: &TorrentMetadata,
    ) -> anyhow::Result<()> {
        let mut files = Vec::<OpenedFile>::new();
        self.renamed = shared
            .session
            .upgrade()
            .map(|s| s.membrane_renamed_files(shared.info_hash))
            .unwrap_or_default();
        for (idx, file_details) in metadata.file_infos.iter().enumerate() {
            let mut full_path = self.output_folder.clone();
            let relative_path = self
                .renamed
                .get(&idx)
                .unwrap_or(&file_details.relative_filename);
            full_path.push(relative_path);

            if file_details.attrs.padding {
                files.push(OpenedFile::new_dummy());
                continue;
            };
            std::fs::create_dir_all(full_path.parent().context("bug: no parent")?)?;
            let f = if shared.options.allow_overwrite {
                OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .read(true)
                    .write(true)
                    .open(&full_path)
                    .with_context(|| format!("error opening {full_path:?} in read/write mode"))?
            } else {
                // create_new does not seem to work with read(true), so calling this twice.
                OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&full_path)
                    .with_context(|| {
                        format!(
                            "error creating a new file (because allow_overwrite = false) {:?}",
                            full_path
                        )
                    })?;
                OpenOptions::new().read(true).write(true).open(&full_path)?
            };
            files.push(OpenedFile::new(full_path.clone(), f));
        }

        self.opened_files = files;
        Ok(())
    }
}
