//! Changing a running session's torrents: pause, resume, recheck, trackers, files.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use anyhow::bail;
use futures::StreamExt;
use tracing::{debug_span, warn};

use crate::storage::TorrentStorage;
use crate::store::SavedTorrent;
use crate::torrent::{TorrentHandle, TorrentState};

use super::Session;

impl Session {
    /// Save what changed about a torrent (its file priorities, say) so it
    /// survives a restart. A failure is logged; the torrent carries on.
    pub async fn save(&self, handle: &TorrentHandle) {
        if let Some(store) = &self.store
            && let Err(e) = store.update(SavedTorrent::of(handle)).await
        {
            warn!(id = handle.id(), "error saving the torrent: {e:#}")
        }
    }

    /// Saves the torrent with this id with a new .torrent file (a hybrid's, once its piece
    /// layers came from peers), so it has it when restored. Its metadata keeps the old one.
    pub(crate) async fn save_torrent_file(&self, id: super::TorrentId, torrent: bytes::Bytes) {
        if let Some(store) = &self.store
            && let Some(t) = self.get(id)
        {
            let saved = SavedTorrent {
                torrent_bytes: torrent,
                ..SavedTorrent::of(&t)
            };
            if let Err(e) = store.store(saved).await {
                warn!(id, "error saving the torrent file: {e:#}")
            }
        }
    }

    /// [`Session::save`] for the torrent with this id, if it is still listed.
    pub(crate) async fn save_id(&self, id: super::TorrentId) {
        if let Some(t) = self.get(id) {
            self.save(&t).await;
        }
    }

    /// Change a torrent's files on disk in place (Move, Rename). `work` gets the
    /// folder and the renamed files (file index → path inside the folder) while no file of
    /// the torrent is open, changes the files, and says which folder the torrent uses from
    /// then on (the old one if it put everything back). The torrent keeps its place, its
    /// progress and everything set on it; one that was running carries on. It can't start
    /// meanwhile, and one still checking its files is refused.
    pub async fn change_files<F>(
        self: &Arc<Self>,
        handle: &TorrentHandle,
        work: F,
    ) -> anyhow::Result<()>
    where
        F: FnOnce(PathBuf, &mut HashMap<usize, PathBuf>) -> (PathBuf, anyhow::Result<()>)
            + Send
            + 'static,
    {
        use std::sync::atomic::Ordering::AcqRel;
        let flag = &handle.shared().kept.changing_files;
        if flag.swap(true, AcqRel) {
            bail!("its files are being moved already");
        }
        let result = self.change_files_flagged(handle, work).await;
        flag.store(false, std::sync::atomic::Ordering::Release);
        let (was_running, result) = result?;
        self.save(handle).await;
        if was_running {
            self.resume(handle).await?;
        }
        result
    }

    /// `change_files` with the torrent's `changing_files` set. Returns whether
    /// it was running, and `work`'s outcome.
    pub(super) async fn change_files_flagged<F>(
        self: &Arc<Self>,
        handle: &TorrentHandle,
        work: F,
    ) -> anyhow::Result<(bool, anyhow::Result<()>)>
    where
        F: FnOnce(PathBuf, &mut HashMap<usize, PathBuf>) -> (PathBuf, anyhow::Result<()>)
            + Send
            + 'static,
    {
        let was_running = match handle.with_state(|s| match s {
            TorrentState::Live(_) => Ok(true),
            TorrentState::Paused(_) | TorrentState::Error(_) => Ok(false),
            TorrentState::Checking(_) => Err(anyhow::anyhow!("it is still checking its files")),
        }) {
            Ok(r) => r,
            Err(e) => return Err(e),
        };
        if was_running {
            handle.pause()?;
        }
        handle.with_state(|s| {
            if let TorrentState::Paused(p) = s {
                p.files.release_file_handles(None);
            }
        });

        let from = handle.output_folder();
        let renamed = handle.shared().renamed_files();
        let (folder, result, renamed) = tokio::task::spawn_blocking(move || {
            let mut renamed = renamed;
            let (folder, result) = work(from, &mut renamed);
            (folder, result, renamed)
        })
        .await?;
        *handle.shared().output_folder.write() = folder;
        *handle.shared().kept.renamed.lock() = renamed;

        // A paused torrent keeps its storage: open it again where the files are now, or only
        // the renamed ones (opening each file of a big torrent takes seconds on Windows).
        // After a failure every file is opened: they may have been moved and put back.
        // An errored one makes a new one when resumed.
        let done = result.is_ok();
        let opened = self.blocking.now(|| {
            let renamed = handle.with_state_mut(|s| match s {
                TorrentState::Paused(p) if done => p.files.files_renamed(handle.shared()).map(Some),
                TorrentState::Paused(_) => Ok(Some(false)),
                _ => Ok(None),
            })?;
            let metadata = handle.metadata.load_full();
            let (Some(false), Some(metadata)) = (renamed, metadata) else {
                return Ok(());
            };
            let files =
                (handle.shared.storage_factory).create_and_init(handle.shared(), &metadata)?;
            files.release_file_handles(None);
            handle.with_state_mut(|s| {
                if let TorrentState::Paused(p) = s {
                    p.files = files;
                }
            });
            anyhow::Ok(())
        });
        if let Err(e) = opened {
            let msg = format!("{e:#}");
            handle.set_state(TorrentState::Error(e));
            return Ok((false, result.and(Err(anyhow::anyhow!(msg)))));
        }
        Ok((was_running, result))
    }

    /// Hash every piece on disk again, forgetting the saved progress. A torrent
    /// that was running carries on afterwards; a paused one stays paused.
    pub async fn recheck(self: &Arc<Self>, handle: &TorrentHandle) -> anyhow::Result<()> {
        let was_running = !handle.is_paused();
        if handle.live().is_some() {
            handle.pause()?;
        }
        handle.reset_to_checking()?;
        if was_running {
            handle.start(self.peers_for(handle, true), false)?;
        } else {
            handle.start(None, true)?;
        }
        self.save(handle).await;
        Ok(())
    }

    pub async fn pause(&self, handle: &TorrentHandle) -> anyhow::Result<()> {
        handle.pause()?;
        self.save(handle).await;
        Ok(())
    }

    pub async fn resume(self: &Arc<Self>, handle: &TorrentHandle) -> anyhow::Result<()> {
        handle.start(self.peers_for(handle, true), false)?;
        self.save(handle).await;
        Ok(())
    }

    /// Add a tracker to a torrent. It is saved with the torrent and, if the
    /// torrent is running, asked for peers right away. Returns false if it was already there.
    pub async fn add_tracker(
        self: &Arc<Self>,
        handle: &TorrentHandle,
        url: url::Url,
    ) -> anyhow::Result<bool> {
        if !matches!(url.scheme(), "http" | "https" | "udp") {
            anyhow::bail!("only http, https and udp trackers are supported");
        }
        if !handle.shared().trackers.write().insert(url.clone()) {
            return Ok(false);
        }
        self.save(handle).await;

        let private = handle.with_metadata(|m| m.info.private()).unwrap_or(false);
        let Some(live) = handle.live() else {
            // Paused: it is used from the next start.
            return Ok(true);
        };
        if private {
            return Ok(true);
        }
        let Some(mut rx) = self.announce_to(
            handle.info_hash(),
            handle.shared().info_hash_v2,
            HashSet::from([url]),
            &handle.shared().kept,
        ) else {
            return Ok(true);
        };
        // Feed it into the running torrent until it stops; the next start includes it.
        let live = Arc::downgrade(&live);
        crate::tasks::spawn(
            debug_span!(parent: handle.shared().span.clone(), "added_tracker"),
            "added_tracker",
            async move {
                loop {
                    match tokio::time::timeout(Duration::from_secs(5), rx.next()).await {
                        Ok(Some(addr)) => {
                            let Some(live) = live.upgrade() else {
                                return Ok::<(), anyhow::Error>(());
                            };
                            let _ = live.add_peer_if_not_seen(
                                addr,
                                crate::torrent::info::PeerSource::Tracker,
                            );
                        }
                        Ok(None) => return Ok(()),
                        Err(_) if live.strong_count() == 0 => return Ok(()),
                        Err(_) => continue,
                    }
                }
            },
        );
        Ok(true)
    }

    /// Remove a tracker from a torrent: saved, and no longer asked. Returns false if it
    /// wasn't there.
    pub async fn remove_tracker(&self, handle: &TorrentHandle, url: &url::Url) -> bool {
        if !handle.shared().trackers.write().remove(url) {
            return false;
        }
        handle.shared().kept.tracker_report.remove(url.as_str());
        self.save(handle).await;
        true
    }

    /// Add a web seed (an http or https address) to a torrent. `Ok(false)` when it has it
    /// already. A running torrent that still needs pieces dials it at once.
    pub async fn add_web_seed(
        &self,
        handle: &TorrentHandle,
        url: url::Url,
    ) -> anyhow::Result<bool> {
        use crate::webseed::{WebSeed, WebSeedEntry, WebSeedKind};
        let Some(seed) = WebSeed::parse(url.as_str(), WebSeedKind::Files) else {
            anyhow::bail!("a web seed's address starts with http:// or https://");
        };
        let index = {
            let mut list = handle.shared().web_seeds.write();
            match list.iter().position(|w| w.seed.url == seed.url) {
                Some(i) if !list[i].removed() => return Ok(false),
                // Removed earlier this session: it keeps its place, and so its address.
                Some(i) => {
                    list[i].set_removed(false);
                    i
                }
                None => {
                    list.push(WebSeedEntry::new(seed));
                    list.len() - 1
                }
            }
        };
        self.save(handle).await;
        if let Some(live) = handle.live()
            && index < u16::MAX as usize
        {
            live.add_web_seed(index);
        }
        Ok(true)
    }

    /// Remove a web seed from a torrent; its connection ends within a second.
    pub async fn remove_web_seed(&self, handle: &TorrentHandle, url: &url::Url) -> bool {
        let found = handle
            .shared()
            .web_seeds
            .read()
            .iter()
            .find(|w| w.seed.url == *url && !w.removed())
            .cloned();
        let Some(entry) = found else {
            return false;
        };
        entry.set_removed(true);
        self.save(handle).await;
        true
    }

    /// Download only these files (indexes).
    pub async fn set_only_files(
        self: &Arc<Self>,
        handle: &TorrentHandle,
        only_files: &HashSet<usize>,
    ) -> anyhow::Result<()> {
        handle.update_only_files(only_files)?;
        self.save(handle).await;
        Ok(())
    }
}
