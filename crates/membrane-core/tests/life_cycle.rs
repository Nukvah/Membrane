//! A torrent's life cycle (M7.5 part 3, step 3d): starting, pausing and resuming around
//! the file check, and stopping with an error when the disk fails.

use std::{
    io::IoSlice,
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use membrane_engine::bt::{
    AddTorrent, AddTorrentOptions, CreateTorrentOptions, ListenerMode, ListenerOptions,
    ManagedTorrent, ManagedTorrentShared, ManagedTorrentState, Session, SessionOptions,
    TorrentMetadata,
    limits::LimitsConfig,
    storage::{BoxStorageFactory, StorageFactory, StorageFactoryExt, TorrentStorage},
};

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

fn base(name: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("membrane-life-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    base
}

fn write_data(path: &Path, len: usize) {
    let data: Vec<u8> = (0..len as u32)
        .map(|i| i.wrapping_mul(2654435761).to_be_bytes()[1])
        .collect();
    std::fs::write(path, data).unwrap();
}

async fn session(folder: &Path, storage: BoxStorageFactory, port: Option<u16>) -> Arc<Session> {
    Session::new_with_opts(
        folder.to_owned(),
        SessionOptions {
            dht: None,
            persistence: None,
            default_storage_factory: Some(storage),
            membrane_checker: Some(Arc::new(membrane_engine::storage::check::Checker)),
            membrane_traffic: Some(Arc::new(membrane_engine::traffic::MeterFactory)),
            membrane_picker: Some(Arc::new(membrane_engine::picker::PickerFactory)),
            membrane_choker: Some(Arc::new(membrane_engine::choke::TitForTatFactory)),
            membrane_wire: Some(Arc::new(membrane_engine::wire::Wire(
                membrane_core::Encryption::Allowed,
            ))),
            membrane_trackers: Some(Arc::new(membrane_engine::tracker::SessionTrackersFactory)),
            membrane_metadata: Some(Arc::new(membrane_engine::exchange::Metadata)),
            membrane_pex: Some(Arc::new(membrane_engine::exchange::Pex)),
            disable_local_service_discovery: true,
            ipv4_only: true,
            listen: port.map(|port| ListenerOptions {
                mode: ListenerMode::TcpOnly,
                listen_addr: ([127, 0, 0, 1], port).into(),
                ipv4_only: true,
                ..Default::default()
            }),
            ..Default::default()
        },
    )
    .await
    .unwrap()
}

fn files() -> BoxStorageFactory {
    membrane_engine::storage::FileStorageFactory::default().boxed()
}

fn wait_for(what: &str, secs: u64, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(secs),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn state_name(t: &ManagedTorrent) -> &'static str {
    t.with_state(|s| s.name())
}

// A torrent added paused (or rechecked while paused) checks its files first. Resuming it
// during that check was dropped: the check ended in "paused" while the torrent said it
// was running, and the app offered no way to resume it again.
#[test]
fn resuming_during_the_check_of_a_paused_torrent_starts_it() {
    let base = base("resume-check");
    let file = base.join("Starfall.bin");
    write_data(&file, 64 << 20);
    let rt = runtime();
    let torrent = rt.block_on(async {
        membrane_engine::bt::create_torrent(
            &file,
            CreateTorrentOptions {
                piece_length: Some(256 * 1024),
                ..Default::default()
            },
            &membrane_engine::bt::spawn_utils::BlockingSpawner::new(1),
        )
        .await
        .unwrap()
        .as_bytes()
        .unwrap()
    });
    let session = rt.block_on(session(&base, files(), None));
    let handle = rt.block_on(async {
        let h = session
            .add_torrent(
                AddTorrent::from_bytes(torrent.to_vec()),
                Some(AddTorrentOptions {
                    paused: true,
                    overwrite: true,
                    output_folder: Some(base.to_str().unwrap().to_owned()),
                    ..Default::default()
                }),
            )
            .await
            .unwrap()
            .into_handle()
            .unwrap();
        // The check of 64 MiB is still running.
        assert_eq!(state_name(&h), "initializing");
        session.unpause(&h).await.unwrap();
        h
    });
    wait_for("the check to end", 30, || {
        state_name(&handle) != "initializing"
    });
    assert!(!handle.is_paused());
    assert_eq!(
        state_name(&handle),
        "live",
        "resumed, so it runs after the check"
    );

    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}

/// A storage whose reads fail once `fail` is set, as a dying disk's would.
struct Flaky {
    inner: Box<dyn TorrentStorage>,
    fail: Arc<AtomicBool>,
}

impl TorrentStorage for Flaky {
    fn init(
        &mut self,
        shared: &ManagedTorrentShared,
        metadata: &TorrentMetadata,
    ) -> anyhow::Result<()> {
        self.inner.init(shared, metadata)
    }
    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        if self.fail.load(Ordering::Relaxed) {
            anyhow::bail!("simulated read error");
        }
        self.inner.pread_exact(file_id, offset, buf)
    }
    fn pwrite_all(&self, file_id: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        self.inner.pwrite_all(file_id, offset, buf)
    }
    fn pwrite_all_vectored(
        &self,
        file_id: usize,
        offset: u64,
        bufs: [IoSlice<'_>; 2],
    ) -> anyhow::Result<usize> {
        self.inner.pwrite_all_vectored(file_id, offset, bufs)
    }
    fn remove_file(&self, file_id: usize, filename: &Path) -> anyhow::Result<()> {
        self.inner.remove_file(file_id, filename)
    }
    fn remove_directory_if_empty(&self, path: &Path) -> anyhow::Result<()> {
        self.inner.remove_directory_if_empty(path)
    }
    fn ensure_file_length(&self, file_id: usize, length: u64) -> anyhow::Result<()> {
        self.inner.ensure_file_length(file_id, length)
    }
    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        Ok(Box::new(Flaky {
            inner: self.inner.take()?,
            fail: self.fail.clone(),
        }))
    }
    fn release_file_handles(&self, file_id: Option<usize>) {
        self.inner.release_file_handles(file_id)
    }
    fn release_idle_file_handles(&self, idle: Duration) {
        self.inner.release_idle_file_handles(idle)
    }
    fn check_files_unchanged(&self) -> anyhow::Result<()> {
        self.inner.check_files_unchanged()
    }
}

#[derive(Clone)]
struct FlakyFactory(Arc<AtomicBool>);

impl StorageFactory for FlakyFactory {
    type Storage = Box<dyn TorrentStorage>;
    fn create(
        &self,
        shared: &ManagedTorrentShared,
        metadata: &TorrentMetadata,
    ) -> anyhow::Result<Self::Storage> {
        Ok(Box::new(Flaky {
            inner: files().create(shared, metadata)?,
            fail: self.0.clone(),
        }))
    }
    fn clone_box(&self) -> BoxStorageFactory {
        self.clone().boxed()
    }
}

// Checking a finished piece reads it back from disk. When that read failed, the piece was
// neither queued nor in flight any more and the error went nowhere: the torrent kept
// running and never finished. A failed write stops it with an error; so does this now.
#[test]
fn a_disk_that_fails_to_read_stops_the_torrent_with_an_error() {
    let base = base("read-error");
    let seed_dir = base.join("seed");
    std::fs::create_dir_all(&seed_dir).unwrap();
    let file = seed_dir.join("Moonforge.bin");
    write_data(&file, 4 << 20);
    let rt = runtime();
    let fail = Arc::new(AtomicBool::new(false));
    let handle = rt.block_on(async {
        let seeder = session(&seed_dir, files(), Some(17541)).await;
        let (torrent, _) = seeder
            .create_and_serve_torrent(
                &file,
                CreateTorrentOptions {
                    piece_length: Some(64 * 1024),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        std::mem::forget(seeder);
        let down = base.join("down");
        let leecher = session(&down, FlakyFactory(fail.clone()).boxed(), None).await;
        let h = leecher
            .add_torrent(
                AddTorrent::from_bytes(torrent.as_bytes().unwrap().to_vec()),
                Some(AddTorrentOptions {
                    output_folder: Some(down.to_str().unwrap().to_owned()),
                    initial_peers: Some(vec![([127, 0, 0, 1], 17541).into()]),
                    // Slow, so the reads start failing long before it finishes.
                    ratelimits: LimitsConfig {
                        download_bps: NonZeroU32::new(256 * 1024),
                        upload_bps: None,
                    },
                    ..Default::default()
                }),
            )
            .await
            .unwrap()
            .into_handle()
            .unwrap();
        std::mem::forget(leecher);
        h
    });
    wait_for("the download to start", 20, || {
        state_name(&handle) == "live"
    });
    fail.store(true, Ordering::Relaxed);
    wait_for("an error", 20, || {
        handle.with_state(|s| matches!(s, ManagedTorrentState::Error(_)))
    });

    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}

// Pausing a torrent while it checks its files ended the check but left the torrent
// showing "Checking", and Resume only looked at paused or failed torrents, so it stayed
// that way until the app restarted.
#[test]
fn a_torrent_paused_while_checking_shows_paused_and_resumes() {
    use membrane_core::{AddRequest, Engine, EngineOptions, Source, Status};

    let base = base("pause-check");
    let data = base.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let file = data.join("Mirelle.bin");
    write_data(&file, 256 << 20);
    let rt = runtime();
    let torrent = rt.block_on(async {
        membrane_engine::bt::create_torrent(
            &file,
            CreateTorrentOptions {
                piece_length: Some(1 << 20),
                ..Default::default()
            },
            &membrane_engine::bt::spawn_utils::BlockingSpawner::new(1),
        )
        .await
        .unwrap()
        .as_bytes()
        .unwrap()
    });
    let torrent_file = base.join("Mirelle.torrent");
    std::fs::write(&torrent_file, &torrent).unwrap();

    let mut opts = EngineOptions::new(base.join("state"));
    opts.enable_dht = false;
    opts.upnp = false;
    opts.enable_pex = false;
    opts.enable_lsd = false;
    let engine = Engine::start(opts).unwrap();
    engine.add_with(AddRequest {
        save_dir: Some(data.clone()),
        ..AddRequest::new(Source::parse(torrent_file.to_str().unwrap()).unwrap())
    });
    let status = |engine: &Engine| {
        engine
            .snapshot()
            .into_iter()
            .find(|r| !r.pending)
            .map(|r| (r.id, r.status))
    };
    let mut id = 0;
    wait_for("the check to start", 20, || match status(&engine) {
        Some((i, Status::Checking)) => {
            id = i;
            true
        }
        _ => false,
    });
    engine.pause(&[id]);
    wait_for("the check to stop", 20, || {
        status(&engine).is_some_and(|(_, s)| s != Status::Checking)
    });
    assert_eq!(status(&engine).unwrap().1, Status::Paused);

    engine.resume(&[id]);
    wait_for("the torrent to check again and seed", 60, || {
        status(&engine).is_some_and(|(_, s)| s == Status::Seeding)
    });

    drop(engine);
    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}
