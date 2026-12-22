//! One file of a torrent, opened only while it is used.

use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use crate::storage::OutsideChange;
use anyhow::Context;
use parking_lot::{MappedRwLockReadGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// Length and modification time of a file, as Membrane left it when closing it.
type Stamp = (u64, Option<SystemTime>);

fn stamp(path: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()))
}

/// Milliseconds since the first call, for "when was this file last used".
fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Opens an existing file of the torrent. Never creates it: a file that is gone was
/// removed by someone else, and recreating it would hide that. (One that was never there
/// is made by its first write, see [`TorrentFile::not_there`].)
///
/// On Windows the handle lets every other program read, write, rename and delete the
/// file (Rust's default too, spelled out so it stays that way).
fn open_existing(path: &Path, writable: bool) -> std::io::Result<File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true).write(writable);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
        o.share_mode(0x1 | 0x2 | 0x4);
    }
    o.open(path)
}

/// Makes a file (and its folder) that isn't there, or leaves it as it is.
pub(super) fn make(path: &Path) -> anyhow::Result<std::fs::Metadata> {
    std::fs::create_dir_all(path.parent().context("bug: file without a folder")?)?;
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .and_then(|f| f.metadata())
        .with_context(|| format!("error creating {path:?}"))
}

/// The path is not kept here: the storage works it out when it is needed, so a torrent
/// of 60,000 files doesn't hold 60,000 full paths while they sit closed.
#[derive(Default, Debug)]
struct Handle {
    /// False for padding files, and for a storage whose files were moved out by `take`.
    usable: bool,
    fd: Option<File>,
    /// `fd` was opened for writing.
    writable: bool,
    /// Set while the file is closed: how it looked when Membrane closed it.
    closed_as: Option<Stamp>,
    /// It isn't on disk and never was: nobody asked for it yet. The first write makes it.
    not_there: bool,
    /// Windows: marking the file sparse was tried once already.
    #[cfg(windows)]
    sparse_tried: bool,
}

impl Handle {
    fn open(&mut self, path: &Path, writable: bool) -> anyhow::Result<()> {
        self.close(path);
        anyhow::ensure!(self.usable, "file not available");
        let f = match open_existing(path, writable) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // One that was empty held nothing: deleting it lost nothing either.
                let was_empty = self.closed_as.is_some_and(|was| was.0 == 0);
                if !writable || !(self.not_there || was_empty) {
                    return Err(OutsideChange::Gone(path.to_owned()).into());
                }
                self.closed_as = None;
                make(path)?;
                open_existing(path, true).with_context(|| format!("error opening {path:?}"))?
            }
            Err(e) => return Err(anyhow::Error::from(e).context(format!("error opening {path:?}"))),
        };
        if let Some(was) = self.closed_as {
            let m = f.metadata()?;
            if (m.len(), m.modified().ok()) != was {
                return Err(OutsideChange::Changed(path.to_owned()).into());
            }
        }
        self.fd = Some(f);
        self.writable = writable;
        self.closed_as = None;
        self.not_there = false;
        Ok(())
    }

    fn close(&mut self, path: &Path) {
        if self.fd.take().is_some() {
            // Read after the handle is gone: Windows may only update the time on close.
            self.closed_as = stamp(path);
        }
    }
}

/// One file of a torrent. The handle is opened when the file is first read or written
/// and closed again when the torrent pauses, when the file is complete (it comes back
/// read-only) and after it has not been used for a while, so Membrane never stands in
/// the way of other programs opening, moving or deleting it.
#[derive(Debug)]
pub(crate) struct TorrentFile {
    handle: RwLock<Handle>,
    last_used_ms: AtomicU64,
}

impl TorrentFile {
    /// A file that was just created or opened for writing.
    pub fn new(f: File) -> Self {
        Self {
            handle: RwLock::new(Handle {
                usable: true,
                fd: Some(f),
                writable: true,
                ..Default::default()
            }),
            last_used_ms: AtomicU64::new(now_ms()),
        }
    }

    /// A file that wasn't opened yet.
    pub fn closed() -> Self {
        Self {
            handle: RwLock::new(Handle {
                usable: true,
                ..Default::default()
            }),
            last_used_ms: AtomicU64::new(0),
        }
    }

    /// The file isn't on disk, and needn't be before something is written to it.
    pub fn not_there(&self) {
        let mut g = self.handle.write();
        if g.usable && g.fd.is_none() {
            g.not_there = true;
            g.closed_as = None;
        }
    }

    /// The file looks like `found` now. Remembered if it is closed and was never opened, so
    /// that a change by another program shows from here on.
    pub fn seen_closed(&self, found: &std::fs::Metadata) {
        let mut g = self.handle.write();
        if g.usable && g.fd.is_none() && g.closed_as.is_none() {
            g.closed_as = Some((found.len(), found.modified().ok()));
            g.not_there = false;
        }
    }

    /// A padding file: never read or written.
    pub fn padding() -> Self {
        Self {
            handle: RwLock::new(Handle::default()),
            last_used_ms: AtomicU64::new(0),
        }
    }

    /// Moves the file out, leaving this one unusable (pausing a torrent does this).
    pub fn take(&self) -> Self {
        Self {
            handle: RwLock::new(std::mem::take(&mut *self.handle.write())),
            last_used_ms: AtomicU64::new(self.last_used_ms.load(Ordering::Relaxed)),
        }
    }

    fn touch(&self) {
        self.last_used_ms.store(now_ms(), Ordering::Relaxed);
    }

    /// The file for reading, opened read-only if it was closed.
    pub fn for_reading(&self, path: &Path) -> anyhow::Result<MappedRwLockReadGuard<'_, File>> {
        self.locked(path, false)
    }

    /// The file for writing, (re)opened for writing if it was closed or read-only.
    pub fn for_writing(&self, path: &Path) -> anyhow::Result<MappedRwLockReadGuard<'_, File>> {
        self.locked(path, true)
    }

    fn locked(&self, path: &Path, write: bool) -> anyhow::Result<MappedRwLockReadGuard<'_, File>> {
        self.touch();
        let ready = |h: &Handle| h.fd.is_some() && (h.writable || !write);
        {
            let g = self.handle.read();
            if ready(&g) {
                return Ok(RwLockReadGuard::map(g, |h| h.fd.as_ref().unwrap()));
            }
        }
        let mut g = self.handle.write();
        if !ready(&g) {
            g.open(path, write)?;
        }
        let g = RwLockWriteGuard::downgrade(g);
        Ok(RwLockReadGuard::map(g, |h| h.fd.as_ref().unwrap()))
    }

    /// Windows: the file for writing, marked sparse the first time, so a file that fills
    /// in piece by piece doesn't take its full size on disk at once.
    #[cfg(windows)]
    pub fn for_writing_sparse(
        &self,
        path: &Path,
    ) -> anyhow::Result<MappedRwLockReadGuard<'_, File>> {
        if !self.handle.read().sparse_tried {
            let mut g = self.handle.write();
            if !g.sparse_tried {
                if g.fd.is_none() || !g.writable {
                    g.open(path, true)?;
                }
                g.sparse_tried = true;
                if let Some(f) = g.fd.as_ref() {
                    let marked = super::io::mark_sparse(f);
                    tracing::debug!(?path, marked, "marking sparse");
                }
            }
        }
        self.for_writing(path)
    }

    /// The file was replaced while closed, by the engine: remember it as it is now.
    pub fn accept_replaced(&self, path: &Path) {
        let mut g = self.handle.write();
        g.close(path);
        if g.usable {
            g.closed_as = stamp(path);
            g.not_there = false;
        }
    }

    /// Close the handle now. Waits for a read or write in progress on this file.
    pub fn release(&self, path: &Path) {
        self.handle.write().close(path);
    }

    /// Close the handle unless the file is in use right now.
    pub fn try_release(&self, path: &Path) {
        if let Some(mut g) = self.handle.try_write() {
            g.close(path);
        }
    }

    /// Whether there is a file to open: not for padding, nor once [`TorrentFile::take`] moved
    /// it out.
    pub fn is_usable(&self) -> bool {
        self.handle.read().usable
    }

    /// Whether the handle is open (only then is there anything to release).
    pub fn is_open(&self) -> bool {
        self.handle.read().fd.is_some()
    }

    /// Close the handle if the file has not been read or written for `idle`.
    pub fn release_if_idle(&self, path: &Path, idle: Duration) {
        if self.handle.read().fd.is_none() {
            return;
        }
        let since = now_ms().saturating_sub(self.last_used_ms.load(Ordering::Relaxed));
        if since >= idle.as_millis() as u64 {
            self.try_release(path);
        }
    }

    /// Fails if the file is closed and another program deleted or changed it since.
    /// Empty files are skipped: they hold nothing yet (a file not selected, say).
    /// `path` is only asked for when there is something to check.
    pub fn check_unchanged(&self, path: impl FnOnce() -> PathBuf) -> Result<(), OutsideChange> {
        let g = self.handle.read();
        let (true, None, Some(was)) = (g.usable, &g.fd, g.closed_as) else {
            return Ok(());
        };
        if was.0 == 0 {
            return Ok(());
        }
        let path = path();
        match std::fs::metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(OutsideChange::Gone(path)),
            Err(_) => Ok(()),
            Ok(m) if (m.len(), m.modified().ok()) != was => Err(OutsideChange::Changed(path)),
            Ok(_) => Ok(()),
        }
    }

    #[cfg(test)]
    fn is_writable(&self) -> bool {
        self.handle.read().writable
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::storage::OutsideChange;
    use tempfile::TempDir;

    use std::path::PathBuf;

    use super::TorrentFile;
    use crate::storage::io::{read_exact_at, write_all_at};

    fn opened(td: &TempDir, name: &str, content: &[u8]) -> (TorrentFile, PathBuf) {
        let path = td.path().join(name);
        std::fs::write(&path, content).unwrap();
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        (TorrentFile::new(f), path)
    }

    #[test]
    fn reopens_read_only_then_for_writing() {
        let td = TempDir::with_prefix("membrane_reopen").unwrap();
        let (f, p) = opened(&td, "Starfall.bin", b"moonforge");
        f.release(&p);
        assert!(!f.is_open());

        let mut buf = [0u8; 4];
        read_exact_at(&f.for_reading(&p).unwrap(), 0, &mut buf).unwrap();
        assert_eq!(&buf, b"moon");
        assert!(
            !f.is_writable(),
            "a read must not open the file for writing"
        );

        write_all_at(&f.for_writing(&p).unwrap(), 0, b"MOON").unwrap();
        assert!(f.is_writable());
        f.release(&p);
        read_exact_at(&f.for_reading(&p).unwrap(), 0, &mut buf).unwrap();
        assert_eq!(&buf, b"MOON");
    }

    #[test]
    fn a_deleted_file_is_an_error_and_is_not_recreated() {
        let td = TempDir::with_prefix("membrane_gone").unwrap();
        let (f, p) = opened(&td, "Starfall.bin", b"moonforge");
        f.release(&p);
        std::fs::remove_file(td.path().join("Starfall.bin")).unwrap();

        assert!(matches!(
            f.check_unchanged(|| p.clone()),
            Err(OutsideChange::Gone(_))
        ));
        let e = f.for_writing(&p).expect_err("opening a deleted file");
        assert!(matches!(
            e.downcast_ref::<OutsideChange>(),
            Some(OutsideChange::Gone(_))
        ));
        assert!(format!("{e:#}").contains("files missing"));
        assert!(!td.path().join("Starfall.bin").exists());
    }

    #[test]
    fn a_file_changed_while_closed_is_an_error() {
        let td = TempDir::with_prefix("membrane_changed").unwrap();
        let (f, p) = opened(&td, "Starfall.bin", b"moonforge");
        f.release(&p);
        assert!(f.check_unchanged(|| p.clone()).is_ok());
        std::fs::write(td.path().join("Starfall.bin"), b"something longer").unwrap();

        assert!(matches!(
            f.check_unchanged(|| p.clone()),
            Err(OutsideChange::Changed(_))
        ));
        let e = f.for_reading(&p).expect_err("reading a changed file");
        assert!(format!("{e:#}").contains("files changed"));
    }

    #[test]
    fn idle_handles_are_closed_busy_ones_are_not() {
        let td = TempDir::with_prefix("membrane_idle").unwrap();
        let (f, p) = opened(&td, "Starfall.bin", b"moonforge");
        f.release_if_idle(&p, Duration::from_secs(3600));
        assert!(f.is_open());
        {
            let _in_use = f.for_reading(&p).unwrap();
            f.release_if_idle(&p, Duration::ZERO);
            assert!(f.is_open(), "closed a file in the middle of a read");
        }
        f.release_if_idle(&p, Duration::ZERO);
        assert!(!f.is_open());
    }

    #[test]
    fn a_taken_file_keeps_working_and_the_old_one_does_not() {
        let td = TempDir::with_prefix("membrane_take").unwrap();
        let (old, p) = opened(&td, "Starfall.bin", b"moonforge");
        let new = old.take();
        new.release(&p);
        let mut buf = [0u8; 4];
        assert!(old.for_reading(&p).is_err());
        read_exact_at(&new.for_reading(&p).unwrap(), 0, &mut buf).unwrap();
    }

    // What 7-Zip and many other programs do: open for reading and let others only read.
    // That fails while anyone holds the file open for writing.
    #[cfg(windows)]
    #[test]
    fn others_can_open_the_file_while_we_read_it() {
        use std::os::windows::fs::OpenOptionsExt;
        let td = TempDir::with_prefix("membrane_share").unwrap();
        let (f, p) = opened(&td, "Starfall.bin", b"moonforge");
        f.release(&p);
        let _ours = f.for_reading(&p).unwrap();
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0x1)
            .open(td.path().join("Starfall.bin"))
            .expect("a read-only, share-read open next to ours");
        std::fs::rename(
            td.path().join("Starfall.bin"),
            td.path().join("Moonforge.bin"),
        )
        .expect("renaming the file while we have it open");
    }
}
