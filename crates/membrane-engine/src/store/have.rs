//! Each torrent's finished pieces between runs: `<info hash>.bitv` in the state folder,
//! the bitfield as peers see it. A piece is marked in memory at once; a writer task puts
//! the newest copy on disk, so a slow disk never holds up the download loop.

use std::fs::File;
use std::path::PathBuf;

use anyhow::Context;
use tokio::sync::mpsc;
use tracing::{debug_span, error};

use crate::meta::Id20;
use crate::pieces::{BF, BS};
use crate::tasks::BlockingSpawner;

/// A torrent's finished pieces.
pub trait HaveBits: Send + Sync {
    fn bits(&self) -> &BS;
    fn bits_mut(&mut self) -> &mut BS;
    fn bytes(&self) -> &[u8];
    /// Write the bits as they are now, soon.
    fn save(&mut self) -> anyhow::Result<()>;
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
struct HaveFile {
    bits: BF,
    writer: mpsc::UnboundedSender<BF>,
}

impl HaveFile {
    async fn open(path: PathBuf, spawner: BlockingSpawner) -> anyhow::Result<Self> {
        let bytes = tokio::fs::read(&path)
            .await
            .with_context(|| format!("error reading {path:?}"))?;
        let file = spawner
            .block_in_place_with_semaphore(|| std::fs::OpenOptions::new().write(true).open(&path))
            .await
            .with_context(|| format!("error opening {path:?}"))?;
        let (writer, copies) = mpsc::unbounded_channel();
        crate::tasks::spawn(
            debug_span!("have_writer", ?path),
            format!("writing {path:?}"),
            write_copies(path, file, copies, spawner),
        );
        Ok(Self {
            bits: BF::from_boxed_slice(bytes.into_boxed_slice()),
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
    spawner: BlockingSpawner,
) -> anyhow::Result<()> {
    while let Some(mut bits) = copies.recv().await {
        while let Ok(newer) = copies.try_recv() {
            bits = newer;
        }
        let written = spawner
            .block_in_place_with_semaphore(|| {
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
        &mut self.bits
    }
    fn bytes(&self) -> &[u8] {
        self.bits.as_raw_slice()
    }
    fn save(&mut self) -> anyhow::Result<()> {
        self.writer
            .send(self.bits.clone())
            .context("the writer stopped")
    }
}

impl Drop for HaveFile {
    fn drop(&mut self) {
        let _ = self.writer.send(self.bits.clone());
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
    spawner: BlockingSpawner,
}

impl HaveFolder {
    pub fn new(folder: PathBuf, spawner: BlockingSpawner) -> Self {
        Self { folder, spawner }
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
            HaveFile::open(path, self.spawner.clone()).await?,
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
        Ok(Box::new(HaveFile::open(path, self.spawner.clone()).await?))
    }
}
