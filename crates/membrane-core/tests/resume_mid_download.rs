//! Quitting in the middle of a download and starting again carries on from where it was:
//! the progress saved on quit is trusted (spot check), nothing finished is fetched again.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use membrane_core::{Engine, EngineOptions, Status, TorrentRow};
use membrane_engine::net::{ListenerMode, ListenerOptions};
use membrane_engine::meta::CreateTorrentOptions;
use membrane_engine::session::{Session, SessionOptions};
use membrane_engine::storage::StorageFactoryExt;
use membrane_engine::traffic::LimitsConfig;

const SIZE: usize = 12 * 1024 * 1024;
const SEED_PORT: u16 = 17251;

fn wait_for(engine: &Engine, what: &str, secs: u64, f: impl Fn(&TorrentRow) -> bool) -> TorrentRow {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        let rows = engine.snapshot();
        if let Some(r) = rows.iter().find(|r| f(r)) {
            return r.clone();
        }
        assert!(
            Instant::now() < end,
            "timed out waiting for {what}: {rows:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A seeder on localhost that sends at most 2 MB/s, so the download takes a few seconds.
fn seeder(rt: &tokio::runtime::Runtime, folder: &Path, file: &Path) -> (Arc<Session>, Vec<u8>) {
    rt.block_on(async {
        let session = Session::new_with_opts(
            folder.to_owned(),
            SessionOptions {
                dht: None,
                default_storage_factory: Some(
                    membrane_engine::storage::FileStorageFactory::default().boxed(),
                ),
                membrane_checker: Some(Arc::new(membrane_engine::storage::check::Checker)),
                membrane_traffic: Some(Arc::new(membrane_engine::traffic::MeterFactory)),
                membrane_picker: Some(Arc::new(membrane_engine::picker::PickerFactory)),
                membrane_choker: Some(Arc::new(membrane_engine::choke::TitForTatFactory)),
                membrane_wire: Some(Arc::new(membrane_engine::wire::Wire(Default::default()))),
                membrane_trackers: Some(Arc::new(membrane_engine::tracker::SessionTrackersFactory)),
                membrane_metadata: Some(Arc::new(membrane_engine::exchange::Metadata)),
                membrane_pex: Some(Arc::new(membrane_engine::exchange::Pex)),
                disable_local_service_discovery: true,
                ipv4_only: true,
                ratelimits: LimitsConfig {
                    upload_bps: std::num::NonZeroU32::new(2 * 1024 * 1024),
                    download_bps: None,
                },
                listen: Some(ListenerOptions {
                    mode: ListenerMode::TcpOnly,
                    listen_addr: ([127, 0, 0, 1], SEED_PORT).into(),
                    ipv4_only: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let (torrent, _) = session
            .create_and_serve_torrent(
                file,
                CreateTorrentOptions {
                    name: Some("Kestrel field notes.bin"),
                    piece_length: Some(64 * 1024),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        (session, torrent.as_bytes().unwrap().to_vec())
    })
}

fn engine(base: &Path) -> Engine {
    let mut opts = EngineOptions::new(base.join("downloads"));
    opts.enable_dht = false;
    opts.upnp = false;
    opts.enable_pex = false;
    opts.enable_lsd = false;
    opts.state_dir = Some(base.join("state"));
    opts.initial_peers = vec![SocketAddr::from(([127, 0, 0, 1], SEED_PORT))];
    Engine::start(opts).unwrap()
}

#[test]
fn quitting_mid_download_keeps_the_progress() {
    let base: PathBuf =
        std::env::temp_dir().join(format!("membrane-resume-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let seed_dir = base.join("seed");
    std::fs::create_dir_all(&seed_dir).unwrap();
    let file = seed_dir.join("Kestrel field notes.bin");
    let data: Vec<u8> = (0..SIZE as u32)
        .map(|i| (i.wrapping_mul(2654435761) >> 11) as u8)
        .collect();
    std::fs::write(&file, &data).unwrap();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (seed, torrent) = seeder(&rt, &seed_dir, &file);
    let torrent_path = base.join("Kestrel.torrent");
    std::fs::write(&torrent_path, &torrent).unwrap();

    // Download until about a third is there, then quit.
    let e = engine(&base);
    e.add(torrent_path.to_str().unwrap());
    let row = wait_for(&e, "a third downloaded", 60, |r| {
        r.status == Status::Downloading && r.done_bytes >= SIZE as u64 / 3
    });
    assert!(
        row.done_bytes < SIZE as u64,
        "finished before the quit: {row:?}"
    );
    drop(e);
    // What the engine had when it quit, as far as its saved progress goes.
    let before = row.done_bytes;

    // Start again without any peer: whatever it has now came from disk.
    rt.block_on(seed.stop());
    let e = engine(&base);
    let row = wait_for(&e, "the torrent back after its check", 60, |r| {
        r.total_bytes > 0 && !matches!(r.status, Status::Checking | Status::Queued)
    });
    assert!(
        row.done_bytes >= before,
        "lost progress over a restart: had {before}, now {row:?}"
    );
    assert!(row.done_bytes < SIZE as u64, "{row:?}");
    drop(e);

    // And with the seeder back it finishes with the right bytes.
    let (_seed, _) = seeder(&rt, &seed_dir, &file);
    let e = engine(&base);
    wait_for(&e, "finished", 60, |r| r.status == Status::Seeding);
    drop(e);
    let got = std::fs::read(base.join("downloads/Kestrel field notes.bin")).unwrap();
    assert!(got == data, "downloaded bytes differ from the original");

    drop(rt);
    let _ = std::fs::remove_dir_all(&base);
}
