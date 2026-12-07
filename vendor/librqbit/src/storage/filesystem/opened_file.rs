use std::{
    fs::File,
    io::IoSlice,
    ops::DerefMut,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{Instant, SystemTime},
};

use anyhow::Context;
use parking_lot::{MappedRwLockReadGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::Error;

pub trait OurFileExt {
    fn pwrite_all_vectored(&self, offset: u64, bufs: [IoSlice<'_>; 2]) -> anyhow::Result<usize>;
    fn pread_exact(&self, offset: u64, buf: &mut [u8]) -> anyhow::Result<()>;
    fn pwrite_all(&self, offset: u64, buf: &[u8]) -> anyhow::Result<()>;
}

impl OurFileExt for File {
    #[cfg(unix)]
    fn pwrite_all_vectored(&self, offset: u64, bufs: [IoSlice<'_>; 2]) -> anyhow::Result<usize> {
        // off_t is 32 bits on 32-bit Android (and on 32-bit Linux built without
        // _FILE_OFFSET_BITS=64), so pwritev cannot address anything past 2 GiB there.
        // pwrite_all goes through pwrite64 and takes the u64 as is, so past that point
        // write the two buffers one after the other instead.
        match nix::libc::off_t::try_from(offset) {
            Ok(offset) => {
                nix::sys::uio::pwritev(self, &bufs, offset).context("error calling pwritev")
            }
            Err(_) => pwrite_all_unvectored(self, offset, bufs),
        }
    }

    #[cfg(not(unix))]
    fn pwrite_all_vectored(&self, offset: u64, bufs: [IoSlice<'_>; 2]) -> anyhow::Result<usize> {
        match (bufs[0].len(), bufs[1].len()) {
            (len, 0) if len > 0 => {
                self.pwrite_all(offset, &bufs[0])?;
                Ok(len)
            }
            (0, len) if len > 0 => {
                self.pwrite_all(offset, &bufs[1])?;
                Ok(len)
            }
            (0, 0) => Ok(0),
            (l0, l1) => {
                // concatenate the buffers in memory so that we issue one write call instead of 2
                // assumes the message is <= CHUNK_SIZE
                use librqbit_core::constants::CHUNK_SIZE;
                let mut buf = [0u8; CHUNK_SIZE as usize];

                buf.get_mut(..l0)
                    .context("buf too small")?
                    .copy_from_slice(&bufs[0]);
                buf.get_mut(l0..l0 + l1)
                    .context("buf too small")?
                    .copy_from_slice(&bufs[1]);
                self.pwrite_all(offset, &buf[..l0 + l1])?;
                Ok(l0 + l1)
            }
        }
    }

    #[cfg(unix)]
    fn pread_exact(&self, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        use std::os::unix::fs::FileExt;

        Ok(self.read_exact_at(buf, offset)?)
    }

    #[cfg(windows)]
    fn pread_exact(&self, mut offset: u64, mut buf: &mut [u8]) -> anyhow::Result<()> {
        use std::os::windows::fs::FileExt;
        while !buf.is_empty() {
            let n = self.seek_read(buf, offset)?;
            if n == 0 {
                return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "eof").into());
            }
            offset += n as u64;
            buf = &mut buf[n..];
        }
        Ok(())
    }

    #[cfg(not(any(windows, unix)))]
    fn pread_exact(&self, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        anyhow::bail!("pread_exact not implemented for your platform")
    }

    #[cfg(unix)]
    fn pwrite_all(&self, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        use std::os::unix::fs::FileExt;
        Ok(self.write_all_at(buf, offset)?)
    }

    #[cfg(windows)]
    fn pwrite_all(&self, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        use std::os::windows::fs::FileExt;

        let mut remaining = buf.len();
        let mut buf = buf;
        let mut offset = offset;
        while remaining > 0 {
            let written = self.seek_write(&buf[..remaining], offset)?;
            remaining -= written;
            offset += written as u64;
            buf = &buf[written..];
        }
        Ok(())
    }

    #[cfg(not(any(windows, unix)))]
    fn pwrite_all(&self, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        anyhow::bail!("pwrite_all not implemented for your platform")
    }
}

/// What pwrite_all_vectored() falls back to when the offset does not fit the platform's
/// pwritev: the same bytes, in two plain positional writes.
#[cfg(unix)]
fn pwrite_all_unvectored(
    file: &File,
    mut offset: u64,
    bufs: [IoSlice<'_>; 2],
) -> anyhow::Result<usize> {
    for buf in &bufs {
        file.pwrite_all(offset, buf)?;
        offset += buf.len() as u64;
    }
    Ok(bufs[0].len() + bufs[1].len())
}

/// Membrane: what went wrong with a file another program deleted or changed while
/// the torrent wasn't holding it open. The torrent stops with this as its error; the
/// owner rechecks or removes it. Membrane never keeps a file from other programs.
#[derive(Debug, thiserror::Error)]
pub enum OutsideChange {
    #[error("files missing: {0:?} is gone")]
    Gone(PathBuf),
    #[error("files changed: {0:?} was changed by another program")]
    Changed(PathBuf),
}

/// Length and modification time of a file, as Membrane left it when closing it.
type Stamp = (u64, Option<SystemTime>);

fn stamp(path: &std::path::Path) -> Option<Stamp> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()))
}

/// Opens an existing file of the torrent. Never creates it: a file that is gone was
/// removed by someone else, and recreating it would hide that.
///
/// On Windows the handle lets every other program read, write, rename and delete the
/// file (that is also Rust's default, spelled out here so it stays that way).
fn open_existing(path: &std::path::Path, writable: bool) -> std::io::Result<File> {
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

/// Milliseconds since the first call, for "when was this file last used".
fn now_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

#[derive(Default, Debug)]
struct OpenedFileLocked {
    /// None for padding files, and for a storage whose files were taken by `take()`.
    path: Option<PathBuf>,
    fd: Option<File>,
    /// The handle in `fd` was opened for writing.
    writable: bool,
    /// Set while the file is closed: how it looked when Membrane closed it.
    closed_as: Option<Stamp>,
    #[cfg(windows)]
    tried_marking_sparse: bool,
}

impl OpenedFileLocked {
    fn open(&mut self, writable: bool) -> anyhow::Result<()> {
        self.close();
        let path = self.path.as_ref().ok_or(Error::FsFileIsNone)?;
        let f = match open_existing(path, writable) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(OutsideChange::Gone(path.clone()).into());
            }
            Err(e) => {
                return Err(anyhow::Error::from(e).context(format!("error opening {path:?}")));
            }
        };
        if let Some(was) = self.closed_as {
            let m = f.metadata()?;
            if (m.len(), m.modified().ok()) != was {
                return Err(OutsideChange::Changed(path.clone()).into());
            }
        }
        self.fd = Some(f);
        self.writable = writable;
        self.closed_as = None;
        Ok(())
    }

    fn close(&mut self) {
        if self.fd.take().is_some() {
            // Read after the handle is gone: Windows may only update the time on close.
            self.closed_as = self.path.as_deref().and_then(stamp);
        }
    }
}

/// One file of a torrent. The handle is opened when the file is first read or written
/// and closed again when the torrent pauses, when the file is complete (so it comes
/// back read-only) and after it has not been used for a while, so that Membrane never
/// stands in the way of other programs opening, moving or deleting it.
#[derive(Debug)]
pub(crate) struct OpenedFile {
    file: RwLock<OpenedFileLocked>,
    last_used_ms: AtomicU64,
}

impl OpenedFile {
    pub fn new(path: PathBuf, f: File) -> Self {
        Self {
            file: RwLock::new(OpenedFileLocked {
                path: Some(path),
                fd: Some(f),
                writable: true,
                closed_as: None,
                #[cfg(windows)]
                tried_marking_sparse: false,
            }),
            last_used_ms: AtomicU64::new(now_ms()),
        }
    }

    pub fn new_dummy() -> Self {
        Self {
            file: RwLock::new(Default::default()),
            last_used_ms: AtomicU64::new(0),
        }
    }

    pub fn take_clone(&self) -> anyhow::Result<Self> {
        let f = std::mem::take(&mut *self.file.write());
        Ok(Self {
            file: RwLock::new(f),
            last_used_ms: AtomicU64::new(self.last_used_ms.load(Ordering::Relaxed)),
        })
    }

    fn touch(&self) {
        self.last_used_ms.store(now_ms(), Ordering::Relaxed);
    }

    /// The file for reading, opened read-only if it was closed.
    pub fn lock_read(&self) -> anyhow::Result<MappedRwLockReadGuard<'_, File>> {
        self.touch();
        {
            let g = self.file.read();
            if g.fd.is_some() {
                return Ok(RwLockReadGuard::map(g, |f| f.fd.as_ref().unwrap()));
            }
        }
        let mut g = self.file.write();
        if g.fd.is_none() {
            g.open(false)?;
        }
        let g = RwLockWriteGuard::downgrade(g);
        Ok(RwLockReadGuard::map(g, |f| f.fd.as_ref().unwrap()))
    }

    /// The file for writing, (re)opened for writing if it was closed or read-only.
    pub fn lock_for_writing(&self) -> anyhow::Result<MappedRwLockReadGuard<'_, File>> {
        self.touch();
        {
            let g = self.file.read();
            if g.fd.is_some() && g.writable {
                return Ok(RwLockReadGuard::map(g, |f| f.fd.as_ref().unwrap()));
            }
        }
        let mut g = self.file.write();
        if g.fd.is_none() || !g.writable {
            g.open(true)?;
        }
        let g = RwLockWriteGuard::downgrade(g);
        Ok(RwLockReadGuard::map(g, |f| f.fd.as_ref().unwrap()))
    }

    #[allow(dead_code)]
    pub fn lock_write(&self) -> anyhow::Result<impl DerefMut<Target = File>> {
        self.touch();
        let mut g = self.file.write();
        if g.fd.is_none() || !g.writable {
            g.open(true)?;
        }
        Ok(RwLockWriteGuard::map(g, |f| f.fd.as_mut().unwrap()))
    }

    /// Close the handle now. Waits for a read or write in progress on this file.
    pub fn release(&self) {
        self.file.write().close();
    }

    /// Close the handle unless the file is in use right now.
    pub fn try_release(&self) {
        if let Some(mut g) = self.file.try_write() {
            g.close();
        }
    }

    /// Close the handle if the file has not been read or written for `idle`.
    pub fn release_if_idle(&self, idle: std::time::Duration) {
        if self.file.read().fd.is_none() {
            return;
        }
        let since = now_ms().saturating_sub(self.last_used_ms.load(Ordering::Relaxed));
        if since >= idle.as_millis() as u64 {
            self.try_release();
        }
    }

    /// Fails if the file is closed and another program deleted or changed it since.
    /// Empty files are skipped: they hold nothing yet (e.g. a file not selected).
    pub fn check_unchanged(&self) -> Result<(), OutsideChange> {
        let g = self.file.read();
        let (Some(path), None, Some(was)) = (&g.path, &g.fd, g.closed_as) else {
            return Ok(());
        };
        if was.0 == 0 {
            return Ok(());
        }
        match std::fs::metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Err(OutsideChange::Gone(path.clone()))
            }
            Err(_) => Ok(()),
            Ok(m) if (m.len(), m.modified().ok()) != was => {
                Err(OutsideChange::Changed(path.clone()))
            }
            Ok(_) => Ok(()),
        }
    }

    #[cfg(windows)]
    pub fn try_mark_sparse(&self) -> anyhow::Result<MappedRwLockReadGuard<'_, File>> {
        if !self.file.read().tried_marking_sparse {
            let mut g = self.file.write();
            if !g.tried_marking_sparse {
                if g.fd.is_none() || !g.writable {
                    g.open(true)?;
                }
                g.tried_marking_sparse = true;
                if let Some(f) = g.fd.as_ref() {
                    let marked = super::sparse::mark_file_sparse(f);
                    tracing::debug!(path=?g.path, marked, "marking sparse");
                }
            }
        }
        self.lock_for_writing()
    }
}

#[cfg(test)]
mod tests {
    use std::io::{IoSlice, Read};

    use librqbit_core::constants::CHUNK_SIZE;
    use peer_binary_protocol::DoubleBufHelper;
    use tempfile::TempDir;

    use crate::storage::filesystem::opened_file::OurFileExt;

    // Writes every split of a random buffer at `offset` with `write`, and checks the file
    // holds exactly those bytes there.
    fn check_pwrite_all_vectored(
        name: &str,
        offset: u64,
        write: impl Fn(&std::fs::File, u64, [IoSlice<'_>; 2]) -> anyhow::Result<usize>,
    ) {
        use std::io::Seek;

        let td = TempDir::with_prefix(name).unwrap();
        let mut tmp_buf = [0u8; CHUNK_SIZE as usize];
        for bufsize in [10000usize, CHUNK_SIZE as usize] {
            let mut buf = vec![0u8; bufsize];
            rand::fill(&mut buf[..]);
            for split_point in [0, bufsize / 2, bufsize] {
                let path = td.path().join(format!("file_{bufsize}_{split_point}"));
                let file = std::fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&path)
                    .unwrap();
                let (first, second) = buf.split_at(split_point);
                let bufs = DoubleBufHelper::new(first, second).as_ioslices(bufsize);
                assert_eq!(write(&file, offset, bufs).unwrap(), bufsize, "{path:?}");

                let mut file = std::fs::File::open(&path).unwrap();
                assert_eq!(
                    file.metadata().unwrap().len(),
                    offset + bufsize as u64,
                    "{path:?}"
                );
                file.seek(std::io::SeekFrom::Start(offset)).unwrap();
                file.read_exact(&mut tmp_buf[..bufsize]).unwrap();
                assert_eq!(&tmp_buf[..bufsize], buf);
            }
        }
    }

    #[test]
    fn test_pwrite_all_vectored() {
        check_pwrite_all_vectored("test_pwrite_all_vectored", 0, |f, offset, bufs| {
            f.pwrite_all_vectored(offset, bufs)
        });
    }

    // 2 GiB is where a 32-bit off_t runs out. On a 64-bit host this still goes through
    // pwritev, so it cannot reproduce the 32-bit failure; on a 32-bit target the same
    // test takes the fallback.
    //
    // Unix only, and not because the code under test is: writing at this offset leaves a
    // 2 GiB hole, which is free where files are sparse by default and is not on NTFS,
    // where Windows zero-fills it -- six files of it, more than a CI runner has room or
    // time for. Windows takes the seek_write path below, whose offset is a u64 with no
    // such boundary, so there is nothing there for this test to find.
    #[cfg(unix)]
    #[test]
    fn test_pwrite_all_vectored_past_2gib() {
        check_pwrite_all_vectored(
            "test_pwrite_all_vectored_past_2gib",
            1u64 << 31,
            |f, offset, bufs| f.pwrite_all_vectored(offset, bufs),
        );
    }

    // The fallback itself, at an offset a 32-bit off_t cannot hold: the path a 32-bit
    // Android device takes for every write past 2 GiB into a file.
    #[cfg(unix)]
    #[test]
    fn test_pwrite_all_unvectored_past_2gib() {
        check_pwrite_all_vectored(
            "test_pwrite_all_unvectored_past_2gib",
            (1u64 << 31) + 12345,
            super::pwrite_all_unvectored,
        );
    }

    mod membrane_handles {
        use std::time::Duration;

        use tempfile::TempDir;

        use super::super::{OpenedFile, OurFileExt, OutsideChange};

        fn opened(td: &TempDir, name: &str, content: &[u8]) -> OpenedFile {
            let path = td.path().join(name);
            std::fs::write(&path, content).unwrap();
            let f = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
                .unwrap();
            OpenedFile::new(path, f)
        }

        fn is_open(f: &OpenedFile) -> bool {
            f.file.read().fd.is_some()
        }

        #[test]
        fn reopens_read_only_then_for_writing() {
            let td = TempDir::with_prefix("membrane_reopen").unwrap();
            let f = opened(&td, "Starfall.bin", b"moonforge");
            f.release();
            assert!(!is_open(&f));

            let mut buf = [0u8; 4];
            f.lock_read().unwrap().pread_exact(0, &mut buf).unwrap();
            assert_eq!(&buf, b"moon");
            assert!(!f.file.read().writable, "a read must not open the file for writing");

            f.lock_for_writing().unwrap().pwrite_all(0, b"MOON").unwrap();
            assert!(f.file.read().writable);
            f.release();
            f.lock_read().unwrap().pread_exact(0, &mut buf).unwrap();
            assert_eq!(&buf, b"MOON");
        }

        #[test]
        fn a_deleted_file_is_an_error_and_is_not_recreated() {
            let td = TempDir::with_prefix("membrane_gone").unwrap();
            let f = opened(&td, "Starfall.bin", b"moonforge");
            f.release();
            std::fs::remove_file(td.path().join("Starfall.bin")).unwrap();

            assert!(matches!(f.check_unchanged(), Err(OutsideChange::Gone(_))));
            let e = f.lock_for_writing().err().expect("opening a deleted file");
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
            let f = opened(&td, "Starfall.bin", b"moonforge");
            f.release();
            assert!(f.check_unchanged().is_ok());
            std::fs::write(td.path().join("Starfall.bin"), b"something longer").unwrap();

            assert!(matches!(f.check_unchanged(), Err(OutsideChange::Changed(_))));
            let e = f.lock_read().err().expect("reading a changed file");
            assert!(format!("{e:#}").contains("files changed"));
        }

        #[test]
        fn idle_handles_are_closed_busy_ones_are_not() {
            let td = TempDir::with_prefix("membrane_idle").unwrap();
            let f = opened(&td, "Starfall.bin", b"moonforge");
            f.release_if_idle(Duration::from_secs(3600));
            assert!(is_open(&f));

            {
                let _in_use = f.lock_read().unwrap();
                f.release_if_idle(Duration::ZERO);
                assert!(is_open(&f), "closed a file in the middle of a read");
            }
            f.release_if_idle(Duration::ZERO);
            assert!(!is_open(&f));
        }

        #[test]
        fn taken_storage_keeps_working_and_the_old_one_does_not() {
            let td = TempDir::with_prefix("membrane_take").unwrap();
            let old = opened(&td, "Starfall.bin", b"moonforge");
            let new = old.take_clone().unwrap();
            new.release();
            let mut buf = [0u8; 4];
            assert!(old.lock_read().is_err());
            new.lock_read().unwrap().pread_exact(0, &mut buf).unwrap();
        }

        // What 7-Zip and many other programs do: open for reading and let others only
        // read. That fails while anyone holds the file open for writing.
        #[cfg(windows)]
        #[test]
        fn others_can_open_the_file_while_we_read_it() {
            use std::os::windows::fs::OpenOptionsExt;
            let td = TempDir::with_prefix("membrane_share").unwrap();
            let f = opened(&td, "Starfall.bin", b"moonforge");
            f.release();
            let _ours = f.lock_read().unwrap();
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0x1)
                .open(td.path().join("Starfall.bin"))
                .expect("a read-only, share-read open next to ours");
            std::fs::rename(td.path().join("Starfall.bin"), td.path().join("Moonforge.bin"))
                .expect("renaming the file while we have it open");
        }
    }
}
