// Derived from librqbit 9.1.0 (Apache-2.0, see bt/LICENSE); changed by Membrane.
//! Where a torrent's finished pieces are kept between runs ("fast resume"): a bitfield
//! per torrent, by info hash.

use std::path::PathBuf;

use anyhow::Context;
use librqbit_core::Id20;
use tracing::trace;

use crate::bt::{
    bitv::{BitV, DiskBackedBitV},
    spawn_utils::BlockingSpawner,
    type_aliases::BF,
};

#[async_trait::async_trait]
pub trait BitVFactory: Send + Sync {
    async fn load(&self, info_hash: Id20) -> anyhow::Result<Option<Box<dyn BitV>>>;
    async fn clear(&self, info_hash: Id20) -> anyhow::Result<()>;
    async fn store_initial_check(&self, info_hash: Id20, b: BF) -> anyhow::Result<Box<dyn BitV>>;
}

/// Without a state folder: nothing is kept, every start checks the files.
pub struct NonPersistentBitVFactory {}

#[async_trait::async_trait]
impl BitVFactory for NonPersistentBitVFactory {
    async fn load(&self, _: Id20) -> anyhow::Result<Option<Box<dyn BitV>>> {
        Ok(None)
    }

    async fn clear(&self, _: Id20) -> anyhow::Result<()> {
        Ok(())
    }

    async fn store_initial_check(&self, _: Id20, b: BF) -> anyhow::Result<Box<dyn BitV>> {
        Ok(Box::new(b))
    }
}

/// `<info hash>.bitv` files in the state folder, next to the torrent store's
/// `torrents.json`.
pub struct FastResumeFolder {
    folder: PathBuf,
    spawner: BlockingSpawner,
}

impl FastResumeFolder {
    pub fn new(folder: PathBuf, spawner: BlockingSpawner) -> Self {
        Self { folder, spawner }
    }

    pub fn file(&self, info_hash: &Id20) -> PathBuf {
        self.folder.join(format!("{info_hash:?}.bitv"))
    }
}

#[async_trait::async_trait]
impl BitVFactory for FastResumeFolder {
    async fn load(&self, info_hash: Id20) -> anyhow::Result<Option<Box<dyn BitV>>> {
        match DiskBackedBitV::new(self.file(&info_hash), self.spawner.clone()).await {
            Ok(bitv) => Ok(Some(bitv.into_dyn())),
            Err(e) => match e.downcast_ref::<std::io::Error>() {
                Some(io) if io.kind() == std::io::ErrorKind::NotFound => Ok(None),
                _ => Err(e),
            },
        }
    }

    async fn clear(&self, info_hash: Id20) -> anyhow::Result<()> {
        let filename = self.file(&info_hash);
        match tokio::fs::remove_file(&filename).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).with_context(|| format!("error removing {filename:?}")),
        }
    }

    async fn store_initial_check(&self, info_hash: Id20, b: BF) -> anyhow::Result<Box<dyn BitV>> {
        let filename = self.file(&info_hash);
        let tmp_filename = filename.with_extension("bitv.tmp");
        let mut dst = tokio::fs::File::create(&tmp_filename)
            .await
            .with_context(|| format!("error opening {tmp_filename:?}"))?;
        tokio::io::copy(&mut b.as_raw_slice(), &mut dst)
            .await
            .with_context(|| format!("error writing {tmp_filename:?}"))?;
        drop(dst);
        tokio::fs::rename(&tmp_filename, &filename)
            .await
            .with_context(|| format!("error renaming {tmp_filename:?} to {filename:?}"))?;
        trace!(?filename, "stored initial check bitfield");
        Ok(DiskBackedBitV::new(filename.clone(), self.spawner.clone())
            .await
            .with_context(|| format!("error opening {filename:?}"))?
            .into_dyn())
    }
}
