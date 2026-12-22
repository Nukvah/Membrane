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
    BoxStorageFactory, FileClaim, OutsideChange, StorageFactory, StorageFactoryExt, TorrentStorage,
};

use std::{
    collections::{HashMap, HashSet},
    fs::OpenOptions,
    io::IoSlice,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use crate::meta::FileInfo;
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
            infos: Arc::from([]),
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
    /// The torrent's file list, shared with its metadata: where each file is comes from
    /// here when it is opened.
    infos: Arc<[FileInfo]>,
    preallocate: bool,
    /// Files the user renamed: file index → path inside `folder`.
    renamed: HashMap<usize, PathBuf>,
}

impl FileStorage {
    fn file(&self, id: usize) -> anyhow::Result<(&TorrentFile, PathBuf)> {
        let f = self.files.get(id).context("no such file")?;
        Ok((f, self.path(id)))
    }

    /// Where file `id` is on disk (empty for one this storage doesn't have).
    fn path(&self, id: usize) -> PathBuf {
        match (self.renamed.get(&id), self.infos.get(id)) {
            (Some(renamed), _) => self.folder.join(renamed),
            (None, Some(info)) => self.folder.join(&info.relative_filename),
            (None, None) => PathBuf::new(),
        }
    }

    /// Opens file `id` for the first time. One that isn't there is made when it is asked for
    /// ([`TorrentStorage::prepare_file`]) or something is written to it.
    fn first_open(&self, id: usize, allow_overwrite: bool) -> anyhow::Result<TorrentFile> {
        if self.infos.get(id).is_none_or(|i| i.attrs.padding) {
            return Ok(TorrentFile::padding());
        }
        let path = self.path(id);
        let f = match OpenOptions::new().read(true).write(true).open(&path) {
            Ok(_) if !allow_overwrite => anyhow::bail!("{path:?} already exists"),
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let file = TorrentFile::closed();
                file.not_there();
                return Ok(file);
            }
            Err(e) => return Err(e).with_context(|| format!("error opening {path:?}")),
        };
        // Closed again right away, like any file not in use: a torrent with tens of
        // thousands of files would otherwise hold that many handles (past the open
        // file limit on Linux) until they go idle.
        let file = TorrentFile::new(f);
        file.release(&path);
        Ok(file)
    }

    /// Where a write goes: sparse on Windows unless pre-allocating (elsewhere files are
    /// sparse by themselves).
    fn for_writing(
        &self,
        id: usize,
    ) -> anyhow::Result<parking_lot::MappedRwLockReadGuard<'_, std::fs::File>> {
        let (f, path) = self.file(id)?;
        #[cfg(windows)]
        if !self.preallocate {
            return f.for_writing_sparse(&path);
        }
        f.for_writing(&path)
    }
}

/// Whether a file has anything but zeros at its start: one that was only given its size (by
/// us or another client, before the first piece came) holds nothing yet.
fn holds_something(path: &Path, len: u64) -> anyhow::Result<bool> {
    if len == 0 {
        return Ok(false);
    }
    let mut start = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| {
            std::io::Read::read_to_end(&mut std::io::Read::take(f, 64 * 1024), &mut start)
        })
        .with_context(|| format!("error reading {path:?}"))?;
    Ok(start.iter().any(|b| *b != 0))
}

impl TorrentStorage for FileStorage {
    fn init(&mut self, shared: &TorrentShared, metadata: &TorrentMetadata) -> anyhow::Result<()> {
        self.renamed = shared.renamed_files();
        self.infos = metadata.file_infos.clone();
        // A folder that can't be made shows up now, not with the first piece.
        std::fs::create_dir_all(&self.folder)
            .with_context(|| format!("error creating {:?}", self.folder))?;
        self.files = (0..self.infos.len())
            .map(|id| self.first_open(id, shared.allow_overwrite()))
            .collect::<anyhow::Result<_>>()?;
        Ok(())
    }

    /// Opens nothing: on Windows, opening every file of a torrent of tens of thousands took
    /// ten seconds, and the other torrents waited for it.
    fn init_later(
        &mut self,
        shared: &TorrentShared,
        metadata: &TorrentMetadata,
    ) -> anyhow::Result<()> {
        self.renamed = shared.renamed_files();
        self.infos = metadata.file_infos.clone();
        self.files = (self.infos.iter())
            .map(|info| match info.attrs.padding {
                true => TorrentFile::padding(),
                false => TorrentFile::closed(),
            })
            .collect();
        Ok(())
    }

    fn files_renamed(&mut self, shared: &TorrentShared) -> anyhow::Result<bool> {
        if *shared.output_folder() != self.folder {
            return Ok(false);
        }
        let before = std::mem::replace(&mut self.renamed, shared.renamed_files());
        let changed = (before.keys())
            .chain(self.renamed.keys())
            .filter(|id| before.get(id) != self.renamed.get(id))
            .copied()
            .collect::<HashSet<_>>();
        for id in changed {
            let file = self.first_open(id, shared.allow_overwrite())?;
            *self.files.get_mut(id).context("no such file")? = file;
        }
        Ok(true)
    }

    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        Ok(io::read_exact_at(
            &*{
                let (f, path) = self.file(file_id)?;
                f.for_reading(&path)?
            },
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
            f.release(&self.path(file_id));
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

    fn prepare_file(
        &self,
        file_id: usize,
        length: Option<u64>,
        claim: FileClaim,
    ) -> anyhow::Result<()> {
        let (f, path) = self.file(file_id)?;
        // Taken away (the torrent was removed): not made again.
        anyhow::ensure!(f.is_usable(), "file not available");
        let found = match std::fs::metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if length.is_none() {
                    f.not_there();
                    return Ok(());
                }
                file::make(&path)?
            }
            Err(e) => return Err(e).with_context(|| format!("error looking at {path:?}")),
        };
        let own_len = self.infos.get(file_id).map_or(u64::MAX, |i| i.len);
        let in_the_way = match claim {
            FileClaim::Ours => false,
            FileClaim::Unproven => found.len() > own_len,
            FileClaim::New => found.len() > own_len || holds_something(&path, found.len())?,
        };
        if in_the_way {
            return Err(OutsideChange::InTheWay(path).into());
        }
        // At every start but the first it already is this long: opening each file of a big
        // torrent takes a while, and setting the same length again would mark it as changed.
        let Some(len) = length.filter(|&len| len != found.len()) else {
            f.seen_closed(&found);
            return Ok(());
        };
        let was_open = f.is_open();
        if self.preallocate {
            // Reserves the blocks (fallocate on Linux, the allocation size on Windows), so a
            // full disk shows up now rather than halfway through.
            let file = f.for_writing(&path)?;
            if found.len() < len {
                fs4::fs_std::FileExt::allocate(&*file, len)?;
            }
        } else {
            self.for_writing(file_id)?.set_len(len)?;
        }
        if !was_open {
            f.release(&path);
        }
        Ok(())
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        Ok(Box::new(Self {
            folder: self.folder.clone(),
            files: self.files.iter().map(TorrentFile::take).collect(),
            infos: self.infos.clone(),
            preallocate: self.preallocate,
            renamed: self.renamed.clone(),
        }))
    }

    fn accept_replaced_file(&self, file_id: usize) {
        if let Ok((f, path)) = self.file(file_id) {
            f.accept_replaced(&path);
        }
    }

    fn release_file_handles(&self, file_id: Option<usize>) {
        match file_id {
            Some(id) => {
                if let Some(f) = self.files.get(id) {
                    f.try_release(&self.path(id));
                }
            }
            // Paths are worked out only for the files that are open.
            None => {
                for (id, f) in self.files.iter().enumerate() {
                    if f.is_open() {
                        f.release(&self.path(id));
                    }
                }
            }
        }
    }

    fn release_idle_file_handles(&self, idle: Duration) {
        for (id, f) in self.files.iter().enumerate() {
            if f.is_open() {
                f.release_if_idle(&self.path(id), idle);
            }
        }
    }

    fn check_files_unchanged(&self) -> anyhow::Result<()> {
        for (id, f) in self.files.iter().enumerate() {
            f.check_unchanged(|| self.path(id))?;
        }
        Ok(())
    }
}
