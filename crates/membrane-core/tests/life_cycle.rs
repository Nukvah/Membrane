//! A torrent's life cycle: starting, pausing and resuming around
//! the file check, stopping with an error when the disk fails, and resuming after it.

use std::{
    io::IoSlice,
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use membrane_engine::bt::{
    ListenerMode, ListenerOptions,
    storage::{BoxStorageFactory, StorageFactory, StorageFactoryExt, TorrentStorage},
};
use membrane_engine::meta::CreateTorrentOptions;
use membrane_engine::session::{AddTorrent, AddTorrentOptions, Session, SessionOptions};
use membrane_engine::torrent::Torrent;
use membrane_engine::torrent::TorrentMetadata;
use membrane_engine::torrent::TorrentShared;
use membrane_engine::torrent::TorrentState;
use membrane_engine::traffic::LimitsConfig;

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
    Session::new_with_opts(folder.to_owned(), options(storage, port))
        .await
        .unwrap()
}

fn options(storage: BoxStorageFactory, port: Option<u16>) -> SessionOptions {
    SessionOptions {
        dht: None,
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
    }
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

fn state_name(t: &Torrent) -> &'static str {
    t.with_state(|s| s.name())
}

// A torrent added paused (or rechecked while paused) checks its files first. Resuming it
// during that check must end with it running.
#[test]
fn resuming_during_the_check_of_a_paused_torrent_starts_it() {
    let base = base("resume-check");
    let file = base.join("Starfall.bin");
    write_data(&file, 64 << 20);
    let rt = runtime();
    let torrent = rt.block_on(async {
        membrane_engine::meta::create_torrent(
            &file,
            CreateTorrentOptions {
                piece_length: Some(256 * 1024),
                ..Default::default()
            },
            &membrane_engine::tasks::BlockingSpawner::new(1),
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
    /// Bytes read so far.
    read: Arc<AtomicU64>,
}

impl TorrentStorage for Flaky {
    fn init(&mut self, shared: &TorrentShared, metadata: &TorrentMetadata) -> anyhow::Result<()> {
        self.inner.init(shared, metadata)
    }
    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        if self.fail.load(Ordering::Relaxed) {
            anyhow::bail!("simulated read error");
        }
        self.read.fetch_add(buf.len() as u64, Ordering::Relaxed);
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
            read: self.read.clone(),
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

#[derive(Clone, Default)]
struct FlakyFactory(Arc<AtomicBool>, Arc<AtomicU64>);

impl StorageFactory for FlakyFactory {
    type Storage = Box<dyn TorrentStorage>;
    fn create(
        &self,
        shared: &TorrentShared,
        metadata: &TorrentMetadata,
    ) -> anyhow::Result<Self::Storage> {
        Ok(Box::new(Flaky {
            inner: files().create(shared, metadata)?,
            fail: self.0.clone(),
            read: self.1.clone(),
        }))
    }
    fn clone_box(&self) -> BoxStorageFactory {
        self.clone().boxed()
    }
}

// Checking a finished piece reads it back from disk. A failed read stops the torrent with
// an error, as a failed write does, instead of leaving the piece lost and the torrent
// never finishing.
#[test]
fn a_disk_that_fails_to_read_stops_the_torrent_with_an_error() {
    let base = base("read-error");
    let seed_dir = base.join("seed");
    std::fs::create_dir_all(&seed_dir).unwrap();
    let file = seed_dir.join("Moonforge.bin");
    write_data(&file, 4 << 20);
    let rt = runtime();
    let flaky = FlakyFactory::default();
    let fail = flaky.0.clone();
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
        let leecher = session(&down, flaky.boxed(), None).await;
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
        handle.with_state(|s| matches!(s, TorrentState::Error(_)))
    });

    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}

// A torrent stopped by a passing disk error (a full disk, a drive that came back) used to
// throw its saved progress away and check every file from scratch when resumed, slow for a
// big torrent. Now the saved pieces only get the spot check a normal start does.
#[test]
fn resuming_after_a_disk_error_keeps_the_saved_pieces() {
    let base = base("resume-after-error");
    let seed_dir = base.join("seed");
    std::fs::create_dir_all(&seed_dir).unwrap();
    let file = seed_dir.join("Starfall.bin");
    write_data(&file, 4 << 20);
    let rt = runtime();
    let flaky = FlakyFactory::default();
    let (fail, read) = (flaky.0.clone(), flaky.1.clone());
    let (leecher, handle) = rt.block_on(async {
        let seeder = session(&seed_dir, files(), Some(17542)).await;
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
        // Saves its finished pieces, as the app does.
        let mut opts = options(flaky.boxed(), None);
        std::fs::create_dir_all(base.join("fastresume")).unwrap();
        opts.fastresume_folder = Some(base.join("fastresume"));
        let leecher = Session::new_with_opts(down.clone(), opts).await.unwrap();
        let h = leecher
            .add_torrent(
                AddTorrent::from_bytes(torrent.as_bytes().unwrap().to_vec()),
                Some(AddTorrentOptions {
                    output_folder: Some(down.to_str().unwrap().to_owned()),
                    initial_peers: Some(vec![([127, 0, 0, 1], 17542).into()]),
                    // As the app adds torrents: files already there are used.
                    overwrite: true,
                    ratelimits: LimitsConfig {
                        download_bps: NonZeroU32::new(512 * 1024),
                        upload_bps: None,
                    },
                    ..Default::default()
                }),
            )
            .await
            .unwrap()
            .into_handle()
            .unwrap();
        (leecher, h)
    });
    let have = || handle.live().map_or(0, |l| l.get_approx_have_bytes());
    wait_for("1 MiB downloaded", 30, || have() >= 1 << 20);
    fail.store(true, Ordering::Relaxed);
    wait_for("an error", 20, || {
        handle.with_state(|s| matches!(s, TorrentState::Error(_)))
    });

    // The disk is fine again. Resume: only a spot check reads the saved pieces back.
    fail.store(false, Ordering::Relaxed);
    read.store(0, Ordering::Relaxed);
    rt.block_on(leecher.unpause(&handle)).unwrap();
    wait_for("running again", 30, || state_name(&handle) == "live");
    let read_back = read.load(Ordering::Relaxed);
    assert!(
        have() >= 1 << 20,
        "the saved pieces should still count, have {} bytes",
        have()
    );
    assert!(
        read_back < 768 * 1024,
        "a full check would read back at least 1 MiB, read {read_back} bytes"
    );

    std::mem::forget(leecher);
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
        membrane_engine::meta::create_torrent(
            &file,
            CreateTorrentOptions {
                piece_length: Some(1 << 20),
                ..Default::default()
            },
            &membrane_engine::tasks::BlockingSpawner::new(1),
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
