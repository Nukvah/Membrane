//! Each torrent's finished pieces between runs: `<info hash>.bitv` in the state folder,
//! the bitfield as peers see it. A piece is marked in memory at once; a writer task puts
//! the newest copy on disk, so a slow disk never holds up the download loop.
//!
//! The pieces themselves reach the disk when the system gets to it, up to half a minute after
//! they were written. If the power goes before that, the `.bitv` file names pieces that are
//! not there. So while a torrent downloads, `<info hash>.older` holds the pieces of a minute
//! or more ago: found at the next start, it says which pieces to look at again. It is deleted
//! when the torrent stops as it should.

use std::collections::HashMap;
use std::fs::File;
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant, SystemTime};

use anyhow::Context;
use parking_lot::Mutex;
use tokio::sync::{mpsc, watch};
use tracing::{debug_span, error, warn};

use crate::meta::Id20;
use crate::pieces::{BF, BS};
use crate::tasks::Blocking;

/// A torrent's finished pieces.
pub trait HaveBits: Send + Sync {
    fn bits(&self) -> &BS;
    fn bits_mut(&mut self) -> &mut BS;
    fn bytes(&self) -> &[u8];
    /// Write the bits as they are now, soon, if they changed since they were last written.
    fn save(&mut self) -> anyhow::Result<()>;
    /// When the bits were last written, as they were read: a file of the torrent changed
    /// after that needs a closer look. `None` if that isn't known.
    fn saved_at(&self) -> Option<SystemTime> {
        None
    }
    /// Write the bits again though they didn't change: the files were looked at just now,
    /// so [`HaveBits::saved_at`] moves on.
    fn confirm(&mut self) -> anyhow::Result<()> {
        Ok(())
    }
    /// Pieces that came shortly before the computer or Membrane stopped unexpectedly: they
    /// may never have reached the disk.
    fn unproven(&self) -> Vec<usize> {
        Vec::new()
    }
    /// The [`HaveBits::unproven`] pieces were looked at, and the bad ones taken out.
    fn proved(&mut self) {}
}

/// How long the system may take to put written pieces on the disk, with room to spare
/// (Linux writes what is 30 seconds old, Windows within a few seconds).
const ON_DISK_AFTER: Duration = Duration::from_secs(60);

pub type BoxHaveBits = Box<dyn HaveBits>;

/// Bits kept only in memory.
impl HaveBits for BF {
    fn bits(&self) -> &BS {
        self
    }
    fn bits_mut(&mut self) -> &mut BS {
        self
    }
    fn bytes(&self) -> &[u8] {
        self.as_raw_slice()
    }
    fn save(&mut self) -> anyhow::Result<()> {
        Ok(())
    }
}

/// Bits backed by a file: [`HaveBits::save`] (and dropping it) hands a copy to the writer.
///
/// The file is only written when the bits changed, so its time says when the torrent last
/// got a piece, and files of the torrent changed later stand out at the next start.
struct HaveFile {
    bits: BF,
    /// Changed since the last copy went to the writer.
    changed: bool,
    saved_at: Option<SystemTime>,
    unproven: Vec<usize>,
    /// The `.older` file is still needed after this closes: `unproven` wasn't looked at.
    keep_older: Arc<AtomicBool>,
    writer: mpsc::UnboundedSender<BF>,
}

impl HaveFile {
    async fn open(path: PathBuf, blocking: Blocking) -> anyhow::Result<(Self, WriterLink)> {
        let bytes = tokio::fs::read(&path)
            .await
            .with_context(|| format!("error reading {path:?}"))?;
        let (file, saved_at) = blocking
            .run(|| {
                let file = std::fs::OpenOptions::new().write(true).open(&path)?;
                let saved_at = file.metadata().and_then(|m| m.modified()).ok();
                Ok::<_, std::io::Error>((file, saved_at))
            })
            .await
            .with_context(|| format!("error opening {path:?}"))?;
        let bits = BF::from_boxed_slice(bytes.into_boxed_slice());
        let older_path = path.with_extension("older");
        let older = tokio::fs::read(&older_path).await.ok();
        let unproven: Vec<usize> = match &older {
            Some(older) => {
                // One cut off itself says nothing about the pieces past its end.
                let older = BS::from_slice(older);
                (bits.iter_ones())
                    .filter(|&i| older.get(i).is_none_or(|b| !*b))
                    .collect()
            }
            None => Vec::new(),
        };
        let keep_older = Arc::new(AtomicBool::new(!unproven.is_empty()));
        let (writer, copies) = mpsc::unbounded_channel();
        let (running, ended) = watch::channel(());
        let cancelled = Arc::new(Mutex::new(false));
        let task = Writer {
            file,
            blocking,
            older_there: older.is_some(),
            older_path,
            waiting: (Instant::now(), bits.clone()),
            keep_older: keep_older.clone(),
            cancelled: cancelled.clone(),
            _running: running,
        };
        crate::tasks::spawn(
            debug_span!("have_writer", ?path),
            format!("writing {path:?}"),
            task.run(path, copies),
        );
        let have = Self {
            bits,
            changed: false,
            saved_at,
            unproven,
            keep_older,
            writer,
        };
        Ok((have, WriterLink { ended, cancelled }))
    }
}

/// Writes the copies of one [`HaveFile`] to disk.
struct Writer {
    file: File,
    blocking: Blocking,
    older_path: PathBuf,
    older_there: bool,
    /// The pieces to go to the `.older` file next, and since when they are had.
    waiting: (Instant, BF),
    keep_older: Arc<AtomicBool>,
    /// See [`WriterLink::cancelled`].
    cancelled: Arc<Mutex<bool>>,
    /// Dropped with the writer: [`WriterLink::ended`].
    _running: watch::Sender<()>,
}

/// What the [`HaveFolder`] knows of a [`Writer`].
struct WriterLink {
    /// Closes once the last copy is on the disk, after the [`HaveFile`] is dropped.
    ended: watch::Receiver<()>,
    /// The file isn't this writer's any more: it must not touch it. Locked during a write.
    cancelled: Arc<Mutex<bool>>,
}

impl Writer {
    /// Writes each copy that comes in (only the newest if several wait) and syncs it. A
    /// failed write deletes the file, so the next start checks the files instead of
    /// trusting it.
    async fn run(
        mut self,
        path: PathBuf,
        mut copies: mpsc::UnboundedReceiver<BF>,
    ) -> anyhow::Result<()> {
        while let Some(mut bits) = copies.recv().await {
            while let Ok(newer) = copies.try_recv() {
                bits = newer;
            }
            let blocking = self.blocking.clone();
            if let Err(e) = blocking.run(|| self.write(bits)).await {
                error!(?path, "error saving finished pieces: {e:#}");
                if *self.cancelled.lock() {
                    break;
                }
                if let Err(e) = tokio::fs::remove_file(&path).await {
                    error!(?path, "error deleting the finished-pieces file: {e:#}");
                }
                break;
            }
        }
        if self.older_there && !self.keep_older.load(Ordering::Acquire) {
            let blocking = self.blocking.clone();
            blocking
                .run(|| {
                    let cancelled = self.cancelled.lock();
                    if !*cancelled {
                        let _ = std::fs::remove_file(&self.older_path);
                    }
                })
                .await;
        }
        Ok(())
    }

    fn write(&mut self, bits: BF) -> anyhow::Result<()> {
        let cancelled = self.cancelled.clone();
        let cancelled = cancelled.lock();
        if *cancelled {
            return Ok(());
        }
        // Before the first new piece is claimed, and once a minute from then on.
        if !self.older_there || self.waiting.0.elapsed() >= ON_DISK_AFTER {
            super::write_synced(&self.older_path, self.waiting.1.as_raw_slice())?;
            self.older_there = true;
            self.waiting = (Instant::now(), bits.clone());
        }
        write_at_start(&self.file, bits.as_raw_slice())?;
        self.file.sync_all()?;
        Ok(())
    }
}

impl HaveBits for HaveFile {
    fn bits(&self) -> &BS {
        &self.bits
    }
    fn bits_mut(&mut self) -> &mut BS {
        self.changed = true;
        &mut self.bits
    }
    fn bytes(&self) -> &[u8] {
        self.bits.as_raw_slice()
    }
    fn save(&mut self) -> anyhow::Result<()> {
        if !self.changed {
            return Ok(());
        }
        self.confirm()
    }
    fn saved_at(&self) -> Option<SystemTime> {
        self.saved_at
    }
    fn unproven(&self) -> Vec<usize> {
        self.unproven.clone()
    }
    fn proved(&mut self) {
        self.unproven = Vec::new();
        self.keep_older.store(false, Ordering::Release);
    }
    fn confirm(&mut self) -> anyhow::Result<()> {
        self.writer
            .send(self.bits.clone())
            .context("the writer stopped")?;
        self.changed = false;
        Ok(())
    }
}

impl Drop for HaveFile {
    fn drop(&mut self) {
        let _ = self.save();
    }
}

fn write_at_start(file: &File, buf: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::FileExt::write_all_at(file, buf, 0)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let (mut buf, mut offset) = (buf, 0u64);
        while !buf.is_empty() {
            let n = file.seek_write(buf, offset)?;
            if n == 0 {
                return Err(std::io::ErrorKind::WriteZero.into());
            }
            offset += n as u64;
            buf = &buf[n..];
        }
        Ok(())
    }
}

/// Where the session keeps every torrent's finished pieces.
#[async_trait::async_trait]
pub trait HaveStore: Send + Sync {
    /// The saved pieces, `None` if there are none.
    async fn load(&self, info_hash: Id20) -> anyhow::Result<Option<BoxHaveBits>>;
    async fn clear(&self, info_hash: Id20) -> anyhow::Result<()>;
    /// Saves the result of a full check and keeps it up to date from then on.
    async fn store_checked(&self, info_hash: Id20, bits: BF) -> anyhow::Result<BoxHaveBits>;
}

/// Without a state folder: nothing is kept, every start checks the files.
pub struct NoHaveStore;

#[async_trait::async_trait]
impl HaveStore for NoHaveStore {
    async fn load(&self, _: Id20) -> anyhow::Result<Option<BoxHaveBits>> {
        Ok(None)
    }
    async fn clear(&self, _: Id20) -> anyhow::Result<()> {
        Ok(())
    }
    async fn store_checked(&self, _: Id20, bits: BF) -> anyhow::Result<BoxHaveBits> {
        Ok(Box::new(bits))
    }
}

/// `<info hash>.bitv` files in the state folder.
pub struct HaveFolder {
    folder: PathBuf,
    blocking: Blocking,
    /// The writer of each torrent's file, for as long as it may still write.
    writers: Mutex<HashMap<Id20, WriterLink>>,
}

/// The longest a new start waits for the last one's writer; only a disk that hangs takes this.
const WRITER_ENDS: Duration = Duration::from_secs(10);

impl HaveFolder {
    pub fn new(folder: PathBuf, blocking: Blocking) -> Self {
        Self {
            folder,
            blocking,
            writers: Mutex::default(),
        }
    }

    /// Waits until the torrent's last pieces, handed over when it stopped, are written. One
    /// resumed right after an error would else start from what was saved long before.
    async fn writer_ended(&self, info_hash: Id20) {
        let Some(mut writer) = self.writers.lock().remove(&info_hash) else {
            return;
        };
        let ended = async { while writer.ended.changed().await.is_ok() {} };
        if tokio::time::timeout(WRITER_ENDS, ended).await.is_err() {
            warn!(?info_hash, "the finished pieces are still being written");
        }
    }

    /// Keeps the last writer off the files from now on: they are to be replaced or deleted,
    /// and the pieces it writes for may still be in use.
    async fn cancel_writer(&self, info_hash: Id20) {
        let writer = self.writers.lock().remove(&info_hash);
        if let Some(w) = writer {
            self.blocking.run(|| *w.cancelled.lock() = true).await;
        }
    }

    async fn open(&self, info_hash: Id20) -> anyhow::Result<BoxHaveBits> {
        let (have, writer) = HaveFile::open(self.path(&info_hash), self.blocking.clone()).await?;
        self.writers.lock().insert(info_hash, writer);
        Ok(Box::new(have))
    }

    fn path(&self, info_hash: &Id20) -> PathBuf {
        self.folder.join(format!("{info_hash:?}.bitv"))
    }
}

#[async_trait::async_trait]
impl HaveStore for HaveFolder {
    async fn load(&self, info_hash: Id20) -> anyhow::Result<Option<BoxHaveBits>> {
        self.writer_ended(info_hash).await;
        let path = self.path(&info_hash);
        if !tokio::fs::try_exists(&path).await.unwrap_or(false) {
            return Ok(None);
        }
        self.open(info_hash).await.map(Some)
    }

    async fn clear(&self, info_hash: Id20) -> anyhow::Result<()> {
        self.cancel_writer(info_hash).await;
        let path = self.path(&info_hash);
        for path in [path.with_extension("older"), path] {
            match tokio::fs::remove_file(&path).await {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(e).with_context(|| format!("error deleting {path:?}"));
                }
                _ => {}
            }
        }
        Ok(())
    }

    async fn store_checked(&self, info_hash: Id20, bits: BF) -> anyhow::Result<BoxHaveBits> {
        self.cancel_writer(info_hash).await;
        let path = self.path(&info_hash);
        let tmp = path.with_extension("bitv.tmp");
        tokio::fs::write(&tmp, bits.as_raw_slice())
            .await
            .with_context(|| format!("error writing {tmp:?}"))?;
        // Every piece was just read from the disk: nothing left to prove.
        let _ = tokio::fs::remove_file(path.with_extension("older")).await;
        tokio::fs::rename(&tmp, &path)
            .await
            .with_context(|| format!("error renaming {tmp:?} to {path:?}"))?;
        self.open(info_hash).await
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bitvec::{bitbox, order::Msb0};

    use super::*;

    #[tokio::test]
    async fn the_file_is_written_only_when_the_pieces_changed() {
        let td = tempfile::TempDir::with_prefix("membrane_have").unwrap();
        let store = HaveFolder::new(td.path().to_owned(), Blocking::new(2));
        let hash = Id20::new([7; 20]);
        let path = store.path(&hash);
        let old = SystemTime::now() - Duration::from_secs(3600);
        let mut have = store
            .store_checked(hash, bitbox![u8, Msb0; 0; 16])
            .await
            .unwrap();
        let modified = || std::fs::metadata(&path).unwrap().modified().unwrap();
        let make_old = || {
            let f = File::options().write(true).open(&path).unwrap();
            f.set_modified(old).unwrap();
        };
        let written = || async {
            for _ in 0..500 {
                if modified() > old + Duration::from_secs(60) {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            false
        };

        make_old();
        have.save().unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(modified() < old + Duration::from_secs(60), "nothing new");

        have.bits_mut().set(3, true);
        have.save().unwrap();
        assert!(written().await, "a new piece");

        make_old();
        have.confirm().unwrap();
        assert!(written().await, "confirmed");

        have.bits_mut().set(4, true);
        make_old();
        drop(have);
        assert!(written().await, "dropped with a piece not saved yet");
        assert_eq!(std::fs::read(&path).unwrap(), [0b0001_1000, 0]);
    }

    // Resuming right after an error loads them while the last copy is still on its way.
    #[tokio::test]
    async fn pieces_just_handed_over_are_loaded() {
        let td = tempfile::TempDir::with_prefix("membrane_have").unwrap();
        let store = HaveFolder::new(td.path().to_owned(), Blocking::new(2));
        let hash = Id20::new([7; 20]);
        let none = bitbox![u8, Msb0; 0; 64];
        let mut have = store.store_checked(hash, none).await.unwrap();
        for i in 0..20 {
            have.bits_mut().set(i, true);
            drop(have);
            have = store.load(hash).await.unwrap().unwrap();
            assert_eq!(have.bits().count_ones(), i + 1);
            assert!(have.unproven().is_empty(), "it stopped as it should");
        }

        // Forgotten while still in use (the torrent is being removed): nothing comes back.
        have.bits_mut().set(30, true);
        have.save().unwrap();
        store.clear(hash).await.unwrap();
        have.bits_mut().set(31, true);
        drop(have);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(std::fs::read_dir(td.path()).unwrap().count(), 0);
    }

    /// Opens the saved pieces of a store left behind by a crash.
    async fn after_a_crash(dir: &std::path::Path, hash: Id20) -> BoxHaveBits {
        let store = HaveFolder::new(dir.to_owned(), Blocking::new(2));
        store.load(hash).await.unwrap().unwrap()
    }

    #[tokio::test]
    async fn the_last_pieces_before_a_crash_are_looked_at_again() {
        let td = tempfile::TempDir::with_prefix("membrane_have").unwrap();
        let store = HaveFolder::new(td.path().to_owned(), Blocking::new(2));
        let hash = Id20::new([7; 20]);
        let older = store.path(&hash).with_extension("older");
        let first = bitbox![u8, Msb0; 1, 1, 0, 0, 0, 0, 0, 0];
        let mut have = store.store_checked(hash, first).await.unwrap();
        assert!(!older.exists(), "nothing downloaded yet");
        have.bits_mut().set(3, true);
        have.save().unwrap();
        let saved = || std::fs::read(store.path(&hash)).unwrap() == [0b1101_0000];
        for _ in 0..500 {
            if saved() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(saved() && older.exists());

        // The same files after a crash, in another folder.
        let crash = tempfile::TempDir::with_prefix("membrane_have").unwrap();
        for f in std::fs::read_dir(td.path()).unwrap().flatten() {
            std::fs::copy(f.path(), crash.path().join(f.file_name())).unwrap();
        }
        let gone = |p: PathBuf| async move {
            for _ in 0..500 {
                if !p.exists() {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            false
        };
        let copy = crash.path().join(older.file_name().unwrap());
        assert_eq!(after_a_crash(crash.path(), hash).await.unproven(), [3]);
        // Closed without having been looked at (a paused torrent): still known.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut looked_at = after_a_crash(crash.path(), hash).await;
        assert_eq!(looked_at.unproven(), [3]);
        looked_at.proved();
        drop(looked_at);
        assert!(gone(copy).await);
        assert!(
            after_a_crash(crash.path(), hash)
                .await
                .unproven()
                .is_empty()
        );

        // Closed as it should be: nothing to look at.
        drop(have);
        assert!(gone(older).await);
        assert!(after_a_crash(td.path(), hash).await.unproven().is_empty());
    }
}
