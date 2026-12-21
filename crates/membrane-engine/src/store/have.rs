//! Each torrent's finished pieces between runs: `<info hash>.bitv` in the state folder,
//! the bitfield as peers see it. A piece is marked in memory at once; a writer task puts
//! the newest copy on disk, so a slow disk never holds up the download loop.

use std::fs::File;
use std::path::PathBuf;
use std::time::SystemTime;

use anyhow::Context;
use tokio::sync::mpsc;
use tracing::{debug_span, error};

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
}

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
    writer: mpsc::UnboundedSender<BF>,
}

impl HaveFile {
    async fn open(path: PathBuf, blocking: Blocking) -> anyhow::Result<Self> {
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
        let (writer, copies) = mpsc::unbounded_channel();
        crate::tasks::spawn(
            debug_span!("have_writer", ?path),
            format!("writing {path:?}"),
            write_copies(path, file, copies, blocking),
        );
        Ok(Self {
            bits: BF::from_boxed_slice(bytes.into_boxed_slice()),
            changed: false,
            saved_at,
            writer,
        })
    }
}

/// Writes each copy that comes in (only the newest if several wait) and syncs it. A failed
/// write deletes the file, so the next start checks the files instead of trusting it.
async fn write_copies(
    path: PathBuf,
    file: File,
    mut copies: mpsc::UnboundedReceiver<BF>,
    blocking: Blocking,
) -> anyhow::Result<()> {
    while let Some(mut bits) = copies.recv().await {
        while let Ok(newer) = copies.try_recv() {
            bits = newer;
        }
        let written = blocking
            .run(|| {
                write_at_start(&file, bits.as_raw_slice())?;
                file.sync_all()
            })
            .await;
        if let Err(e) = written {
            error!(?path, "error saving finished pieces: {e:#}");
            if let Err(e) = tokio::fs::remove_file(&path).await {
                error!(?path, "error deleting the finished-pieces file: {e:#}");
            }
            break;
        }
    }
    Ok(())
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
}

impl HaveFolder {
    pub fn new(folder: PathBuf, blocking: Blocking) -> Self {
        Self { folder, blocking }
    }

    fn path(&self, info_hash: &Id20) -> PathBuf {
        self.folder.join(format!("{info_hash:?}.bitv"))
    }
}

#[async_trait::async_trait]
impl HaveStore for HaveFolder {
    async fn load(&self, info_hash: Id20) -> anyhow::Result<Option<BoxHaveBits>> {
        let path = self.path(&info_hash);
        if !tokio::fs::try_exists(&path).await.unwrap_or(false) {
            return Ok(None);
        }
        Ok(Some(Box::new(
            HaveFile::open(path, self.blocking.clone()).await?,
        )))
    }

    async fn clear(&self, info_hash: Id20) -> anyhow::Result<()> {
        let path = self.path(&info_hash);
        match tokio::fs::remove_file(&path).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(e).with_context(|| format!("error deleting {path:?}"))
            }
            _ => Ok(()),
        }
    }

    async fn store_checked(&self, info_hash: Id20, bits: BF) -> anyhow::Result<BoxHaveBits> {
        let path = self.path(&info_hash);
        let tmp = path.with_extension("bitv.tmp");
        tokio::fs::write(&tmp, bits.as_raw_slice())
            .await
            .with_context(|| format!("error writing {tmp:?}"))?;
        tokio::fs::rename(&tmp, &path)
            .await
            .with_context(|| format!("error renaming {tmp:?} to {path:?}"))?;
        Ok(Box::new(HaveFile::open(path, self.blocking.clone()).await?))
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
}
