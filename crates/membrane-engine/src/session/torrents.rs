//! Changing a running session's torrents: pause, resume, recheck, trackers, files.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use crate::storage::TorrentStorage;
use crate::store::SavedTorrent;
use crate::torrent::{TorrentHandle, TorrentState};
use crate::tracker::TrackerStart;
use anyhow::bail;
use futures::StreamExt;
use tracing::{debug_span, warn};

use super::Session;
use super::peers::PeerRxTorrentInfo;

impl Session {
    /// Save what changed about a torrent (its file priorities, say) so it
    /// survives a restart. A failure is logged; the torrent carries on.
    pub async fn membrane_save(&self, handle: &TorrentHandle) {
        if let Some(p) = self.persistence.as_ref()
            && let Err(e) = p.update(SavedTorrent::of(handle)).await
        {
            warn!(storage=?p, error=?e, "error saving the torrent")
        }
    }

    /// [`Session::membrane_save`] for the torrent with this id, if it is still listed.
    pub(crate) async fn membrane_save_id(&self, id: super::TorrentId) {
        let handle = self.db.read().torrents.get(&id).cloned();
        if let Some(h) = handle {
            self.membrane_save(&h).await;
        }
    }

    /// Change a torrent's files on disk in place (Move, Rename). `work` gets the
    /// folder and the renamed files (file index → path inside the folder) while no file of
    /// the torrent is open, changes the files, and says which folder the torrent uses from
    /// then on (the old one if it put everything back). The torrent keeps its place, its
    /// progress and everything set on it; one that was running carries on. It can't start
    /// meanwhile, and one still checking its files is refused.
    pub async fn membrane_change_files<F>(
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
        let flag = &handle.shared().membrane.changing_files;
        if flag.swap(true, AcqRel) {
            bail!("its files are being moved already");
        }
        let result = self.change_files_flagged(handle, work).await;
        flag.store(false, std::sync::atomic::Ordering::Release);
        let (was_running, result) = result?;
        self.membrane_save(handle).await;
        if was_running {
            self.unpause(handle).await?;
        }
        result
    }

    /// `membrane_change_files` with the torrent's `changing_files` set. Returns whether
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
        let renamed = handle.shared().membrane_renamed_files();
        let (folder, result, renamed) = tokio::task::spawn_blocking(move || {
            let mut renamed = renamed;
            let (folder, result) = work(from, &mut renamed);
            (folder, result, renamed)
        })
        .await?;
        *handle.shared().output_folder.write() = folder;
        *handle.shared().membrane.renamed.lock() = renamed;

        // A paused torrent keeps its storage: open it again where the files are now.
        // An errored one makes a new one when resumed.
        let metadata = handle.metadata.load_full();
        if let Some(metadata) = metadata
            && handle.with_state(|s| matches!(s, TorrentState::Paused(_)))
        {
            let files = self.spawner.block_in_place(|| {
                handle
                    .shared
                    .storage_factory
                    .create_and_init(handle.shared(), &metadata)
            });
            match files {
                Ok(files) => {
                    files.release_file_handles(None);
                    handle.with_state_mut(|s| {
                        if let TorrentState::Paused(p) = s {
                            p.files = files;
                        }
                    });
                }
                Err(e) => {
                    let msg = format!("{e:#}");
                    handle.set_state(TorrentState::Error(e));
                    return Ok((false, result.and(Err(anyhow::anyhow!(msg)))));
                }
            }
        }
        Ok((was_running, result))
    }

    /// Hash every piece on disk again, forgetting the saved progress. A torrent
    /// that was running carries on afterwards; a paused one stays paused.
    pub async fn membrane_recheck(self: &Arc<Self>, handle: &TorrentHandle) -> anyhow::Result<()> {
        let was_running = !handle.is_paused();
        if handle.live().is_some() {
            handle.pause()?;
        }
        handle.membrane_reset_to_checking()?;
        if was_running {
            let peer_rx = self.make_peer_rx_managed_torrent(handle, true);
            handle.start(peer_rx, false)?;
        } else {
            handle.start(None, true)?;
        }
        self.membrane_save(handle).await;
        Ok(())
    }

    pub async fn pause(&self, handle: &TorrentHandle) -> anyhow::Result<()> {
        handle.pause()?;
        self.membrane_save(handle).await;
        Ok(())
    }

    pub async fn unpause(self: &Arc<Self>, handle: &TorrentHandle) -> anyhow::Result<()> {
        let peer_rx = self.make_peer_rx_managed_torrent(handle, true);
        handle.start(peer_rx, false)?;
        self.membrane_save(handle).await;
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
        self.membrane_save(handle).await;

        let is_private = handle.with_metadata(|m| m.info.private()).unwrap_or(false);
        let Some(live) = handle.live() else {
            // Paused: it is used from the next start.
            return Ok(true);
        };
        if is_private || self.disable_trackers {
            return Ok(true);
        }
        let Some(mut rx) = self.membrane_trackers.start(TrackerStart {
            info_hash: handle.info_hash(),
            peer_id: self.peer_id,
            trackers: HashSet::from([url]),
            stats: Box::new(PeerRxTorrentInfo {
                info_hash: handle.info_hash(),
                session: self.clone(),
            }),
            force_interval: handle.shared().options.force_tracker_interval,
            announce_port: self.announce_port().unwrap_or(4240),
            report: handle.shared().membrane.tracker_report.clone(),
        }) else {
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
        handle.shared().membrane.tracker_report.remove(url.as_str());
        self.membrane_save(handle).await;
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
        self.membrane_save(handle).await;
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
        self.membrane_save(handle).await;
        true
    }

    pub async fn update_only_files(
        self: &Arc<Self>,
        handle: &TorrentHandle,
        only_files: &HashSet<usize>,
    ) -> anyhow::Result<()> {
        handle.update_only_files(only_files)?;
        self.membrane_save(handle).await;
        Ok(())
    }
}
