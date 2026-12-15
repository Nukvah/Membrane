//! The piece picker on a local swarm: pausing and resuming wastes little,
//! and a slow peer doesn't hold up the end of a download.

use std::{
    net::SocketAddr,
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use membrane_core::{Engine, EngineOptions, Status};
use membrane_engine::net::{ListenerMode, ListenerOptions};
use membrane_engine::meta::CreateTorrentOptions;
use membrane_engine::session::{Session, SessionOptions};
use membrane_engine::storage::StorageFactoryExt;
use membrane_engine::traffic::LimitsConfig;

const NAME: &str = "Mirelle harbour charts.bin";

fn data(size: usize) -> Vec<u8> {
    (0..size as u32)
        .map(|i| (i.wrapping_mul(2654435761) >> 7) as u8)
        .collect()
}

/// A seeder session on `port` serving `file`, sending at most `up` bytes a second.
fn seeder(
    rt: &tokio::runtime::Runtime,
    folder: &Path,
    file: &Path,
    port: u16,
    up: Option<u32>,
    piece_length: u32,
) -> (Arc<Session>, Vec<u8>) {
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
                    upload_bps: up.and_then(NonZeroU32::new),
                    download_bps: None,
                },
                listen: Some(ListenerOptions {
                    mode: ListenerMode::TcpOnly,
                    listen_addr: ([127, 0, 0, 1], port).into(),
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
                    name: Some(NAME),
                    piece_length: Some(piece_length),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        (session, torrent.as_bytes().unwrap().to_vec())
    })
}

fn leecher(base: &Path, ports: &[u16], down: Option<u32>) -> Engine {
    let mut opts = EngineOptions::new(base.join("downloads"));
    opts.enable_dht = false;
    opts.upnp = false;
    opts.enable_pex = false;
    opts.enable_lsd = false;
    opts.state_dir = Some(base.join("state"));
    opts.initial_peers = ports
        .iter()
        .map(|&p| SocketAddr::from(([127, 0, 0, 1], p)))
        .collect();
    opts.download_limit = down.and_then(NonZeroU32::new);
    Engine::start(opts).unwrap()
}

struct Swarm {
    base: PathBuf,
    rt: tokio::runtime::Runtime,
    seeders: Vec<Arc<Session>>,
    torrent: PathBuf,
    data: Vec<u8>,
}

/// One file of `size` bytes, served by one seeder per (port, upload cap).
fn swarm(name: &str, size: usize, piece_length: u32, seeders: &[(u16, Option<u32>)]) -> Swarm {
    let base = std::env::temp_dir().join(format!("membrane-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let data = data(size);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let mut sessions = vec![];
    let mut torrent = vec![];
    for (i, &(port, up)) in seeders.iter().enumerate() {
        let dir = base.join(format!("seed{i}"));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(NAME);
        std::fs::write(&file, &data).unwrap();
        let (s, t) = seeder(&rt, &dir, &file, port, up, piece_length);
        sessions.push(s);
        torrent = t;
    }
    let path = base.join("Mirelle.torrent");
    std::fs::write(&path, &torrent).unwrap();
    Swarm {
        base,
        rt,
        seeders: sessions,
        torrent: path,
        data,
    }
}

impl Swarm {
    fn check_and_clean(self, e: Engine) {
        drop(e);
        let got = std::fs::read(self.base.join("downloads").join(NAME)).unwrap();
        assert!(
            got == self.data,
            "downloaded bytes differ from the original"
        );
        let _ = std::fs::remove_dir_all(&self.base);
        drop(self.seeders);
        std::mem::forget(self.rt); // its tasks may still be winding down; the process ends soon
    }
}

fn seeding(e: &Engine) -> bool {
    e.snapshot().iter().any(|r| r.status == Status::Seeding)
}

/// Roadmap exit criterion: counted bytes not in verified pieces stay under 5 % on the local
/// swarm paused every 3 s.
#[test]
fn pausing_every_3_seconds_wastes_little() {
    const SIZE: usize = 24 * 1024 * 1024;
    let s = swarm(
        "pause-waste",
        SIZE,
        256 * 1024,
        &[(17471, None), (17472, None)],
    );
    let e = leecher(&s.base, &[17471, 17472], Some(2 * 1024 * 1024));
    e.add(s.torrent.to_str().unwrap());
    let start = Instant::now();
    let mut pauses = 0;
    let mut next = start + Duration::from_secs(3);
    while !seeding(&e) {
        assert!(start.elapsed() < Duration::from_secs(120), "did not finish");
        if Instant::now() >= next {
            let ids: Vec<usize> = e.snapshot().iter().map(|r| r.id).collect();
            e.pause(&ids);
            std::thread::sleep(Duration::from_millis(300));
            e.resume(&ids);
            pauses += 1;
            next = Instant::now() + Duration::from_secs(3);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let received = e.transferred().0;
    let waste = received.saturating_sub(SIZE as u64) as f64 / SIZE as f64;
    eprintln!(
        "paused {pauses} times, received {received} for {SIZE}: {:.1} % not in verified pieces, {:.1} s",
        waste * 100.0,
        start.elapsed().as_secs_f64()
    );
    assert!(pauses >= 3, "finished before pausing enough ({pauses})");
    assert!(
        waste < 0.05,
        "{:.1} % of the counted bytes were wasted",
        waste * 100.0
    );
    s.check_and_clean(e);
}

/// Endgame: the pieces a slow peer holds at the end are taken over by a fast one, so the
/// download doesn't wait on it.
#[test]
fn slow_peer_does_not_hold_up_the_end() {
    const SIZE: usize = 12 * 1024 * 1024;
    // 1 MiB pieces: one takes the slow seeder 32 s.
    let s = swarm(
        "endgame",
        SIZE,
        1024 * 1024,
        &[(17473, None), (17474, Some(32 * 1024))],
    );
    let e = leecher(&s.base, &[17474, 17473], None);
    e.add(s.torrent.to_str().unwrap());
    let start = Instant::now();
    while !seeding(&e) {
        assert!(start.elapsed() < Duration::from_secs(60), "did not finish");
        std::thread::sleep(Duration::from_millis(50));
    }
    let took = start.elapsed();
    let received = e.transferred().0;
    eprintln!(
        "finished in {:.1} s, received {received} for {SIZE}",
        took.as_secs_f64()
    );
    assert!(
        took < Duration::from_secs(15),
        "waited on the slow peer: {took:?}"
    );
    assert!(
        received < SIZE as u64 * 105 / 100,
        "received {received} for {SIZE}"
    );
    s.check_and_clean(e);
}
