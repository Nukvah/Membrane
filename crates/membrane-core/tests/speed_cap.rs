//! Speed caps hold, and the bytes counted (what the data cap and Statistics read) match the
//! bytes moved: a 600 KB/s cap stays under 630 KB/s as a 5-second average,
//! and counts are within 1%.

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

const SIZE: usize = 9 * 1024 * 1024;
const CAP: u32 = 600 * 1024;
const MOST: f64 = 630.0 * 1024.0;

fn seeder(
    rt: &tokio::runtime::Runtime,
    folder: &Path,
    file: &Path,
    port: u16,
    up: Option<NonZeroU32>,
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
                    upload_bps: up,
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
                    name: Some("Moonforge survey.bin"),
                    piece_length: Some(64 * 1024),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        (session, torrent.as_bytes().unwrap().to_vec())
    })
}

fn engine(base: &Path, port: u16) -> Engine {
    let mut opts = EngineOptions::new(base.join("downloads"));
    opts.enable_dht = false;
    opts.upnp = false;
    opts.enable_pex = false;
    opts.enable_lsd = false;
    opts.state_dir = Some(base.join("state"));
    opts.initial_peers = vec![SocketAddr::from(([127, 0, 0, 1], port))];
    Engine::start(opts).unwrap()
}

/// Downloads the test file from a seeder on `port`, sampling `count` (bytes so far) every
/// quarter second. Returns the samples and the seeder.
fn run(
    name: &str,
    port: u16,
    up: Option<NonZeroU32>,
    down: Option<NonZeroU32>,
    count: impl Fn(&Engine, &Session) -> u64,
) -> (Vec<(Duration, u64)>, Arc<Session>, Engine, PathBuf) {
    let base = std::env::temp_dir().join(format!("membrane-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let seed_dir = base.join("seed");
    std::fs::create_dir_all(&seed_dir).unwrap();
    let file = seed_dir.join("Moonforge survey.bin");
    let data: Vec<u8> = (0..SIZE as u32)
        .map(|i| (i.wrapping_mul(2246822519) >> 9) as u8)
        .collect();
    std::fs::write(&file, &data).unwrap();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (seed, torrent) = seeder(&rt, &seed_dir, &file, port, up);
    let torrent_path = base.join("Moonforge.torrent");
    std::fs::write(&torrent_path, &torrent).unwrap();

    let e = engine(&base, port);
    e.set_limits(down, None);
    e.add(torrent_path.to_str().unwrap());
    let start = Instant::now();
    let mut samples = vec![];
    loop {
        samples.push((start.elapsed(), count(&e, &seed)));
        if e.snapshot().iter().any(|r| r.status == Status::Seeding) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "download did not finish"
        );
        std::thread::sleep(Duration::from_millis(250));
    }
    std::mem::forget(rt); // the seeder's tasks run on it; the process ends soon anyway
    let got = std::fs::read(base.join("downloads/Moonforge survey.bin")).unwrap();
    assert!(got == data, "downloaded bytes differ from the original");
    (samples, seed, e, base)
}

/// Highest average over any 5-second stretch, in bytes per second.
fn worst_5s(samples: &[(Duration, u64)]) -> f64 {
    let mut worst = 0.0f64;
    for (i, &(t0, b0)) in samples.iter().enumerate() {
        if let Some(&(t1, b1)) = samples[i..]
            .iter()
            .find(|(t, _)| *t >= t0 + Duration::from_secs(5))
        {
            worst = worst.max((b1 - b0) as f64 / (t1 - t0).as_secs_f64());
        }
    }
    worst
}

fn within_1pct(what: &str, counted: u64) {
    let size = SIZE as u64;
    assert!(
        counted >= size && counted <= size + size / 100,
        "{what}: counted {counted} bytes for a {size} byte file"
    );
}

#[test]
fn download_cap_holds_and_counts_match() {
    let (samples, seed, e, base) = run("down-cap", 17461, None, NonZeroU32::new(CAP), |e, _| {
        e.transferred().0
    });
    let worst = worst_5s(&samples);
    let secs = samples.last().unwrap().0.as_secs_f64();
    eprintln!(
        "download cap: worst 5 s {:.0} KiB/s, {secs:.1} s in all",
        worst / 1024.0
    );
    assert!(
        worst <= MOST,
        "5-second average {:.0} KiB/s over the cap",
        worst / 1024.0
    );
    // The cap shouldn't starve it either: 9 MiB at 600 KiB/s is 15.4 s.
    assert!(secs < 20.0, "took {secs:.1} s");
    within_1pct("received", e.transferred().0);
    within_1pct("seeder sent", seed.traffic.transferred().1);
    drop(e);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn upload_cap_holds_and_counts_match() {
    let (samples, seed, e, base) = run("up-cap", 17462, NonZeroU32::new(CAP), None, |_, s| {
        s.traffic.transferred().1
    });
    let worst = worst_5s(&samples);
    let secs = samples.last().unwrap().0.as_secs_f64();
    eprintln!(
        "upload cap: worst 5 s {:.0} KiB/s, {secs:.1} s in all",
        worst / 1024.0
    );
    assert!(
        worst <= MOST,
        "5-second average {:.0} KiB/s over the cap",
        worst / 1024.0
    );
    assert!(secs < 20.0, "took {secs:.1} s");
    within_1pct("seeder sent", seed.traffic.transferred().1);
    within_1pct("received", e.transferred().0);
    drop(e);
    let _ = std::fs::remove_dir_all(&base);
}
