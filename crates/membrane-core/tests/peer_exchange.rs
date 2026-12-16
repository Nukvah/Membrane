//! A magnet link and peer exchange together. Three sessions on
//! localhost: a seeder, a middle peer that downloads slowly from the seeder, and the engine,
//! which is given only the middle peer and a magnet link. The engine gets the metadata from
//! the middle peer and finishes long before the middle peer alone could have sent it
//! everything, so it met the seeder, and only peer exchange can explain that (no DHT,
//! trackers or local discovery): either the middle peer told the engine about the seeder, or
//! it told the seeder about the engine and the seeder connected. Which comes first depends on
//! timing; on Linux it is usually the first, on Windows the second.

use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use membrane_core::{Engine, EngineOptions, PeerSource, Status, Want};
use membrane_engine::meta::CreateTorrentOptions;
use membrane_engine::net::{ListenerMode, ListenerOptions};
use membrane_engine::session::{AddTorrent, AddTorrentOptions, Session, SessionOptions};
use membrane_engine::storage::StorageFactoryExt;
use membrane_engine::traffic::LimitsConfig;

const SIZE: usize = 4 * 1024 * 1024;
const SEED_PORT: u16 = 17521;
const MIDDLE_PORT: u16 = 17522;
/// The middle peer's download cap: the whole file would take it about a minute.
const MIDDLE_DOWN: u32 = 64 * 1024;

async fn session(folder: &Path, port: u16, down: Option<NonZeroU32>) -> Arc<Session> {
    Session::new_with_opts(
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
                upload_bps: None,
                download_bps: down,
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
    .unwrap()
}

#[test]
fn magnet_then_the_seeder_through_peer_exchange() {
    let base = std::env::temp_dir().join(format!("membrane-pex-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let seed_dir = base.join("seed");
    let middle_dir = base.join("middle");
    std::fs::create_dir_all(&seed_dir).unwrap();
    std::fs::create_dir_all(&middle_dir).unwrap();
    let file = seed_dir.join("Mirelle field notes.bin");
    let data: Vec<u8> = (0..SIZE as u32)
        .map(|i| (i.wrapping_mul(2654435761) >> 9) as u8)
        .collect();
    std::fs::write(&file, &data).unwrap();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let seeder: SocketAddr = ([127, 0, 0, 1], SEED_PORT).into();
    let info_hash = rt.block_on(async {
        let seed = session(&seed_dir, SEED_PORT, None).await;
        let (torrent, _) = seed
            .create_and_serve_torrent(
                &file,
                CreateTorrentOptions {
                    name: Some("Mirelle field notes.bin"),
                    piece_length: Some(64 * 1024),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let middle = session(&middle_dir, MIDDLE_PORT, NonZeroU32::new(MIDDLE_DOWN)).await;
        middle
            .add_torrent(
                AddTorrent::from_bytes(torrent.as_bytes().unwrap().to_vec()),
                Some(AddTorrentOptions {
                    output_folder: Some(middle_dir.to_str().unwrap().to_owned()),
                    initial_peers: Some(vec![seeder]),
                    ..Default::default()
                }),
            )
            .await
            .unwrap();
        std::mem::forget(seed);
        std::mem::forget(middle);
        torrent.info_hash().as_string()
    });

    let mut opts = EngineOptions::new(base.join("downloads"));
    opts.enable_dht = false;
    opts.upnp = false;
    opts.enable_lsd = false;
    opts.enable_pex = true;
    opts.initial_peers = vec![SocketAddr::from(([127, 0, 0, 1], MIDDLE_PORT))];
    let e = Engine::start(opts).unwrap();
    e.add(&format!("magnet:?xt=urn:btih:{info_hash}"));

    let start = Instant::now();
    // The seeder as the engine knows it: through peer exchange from the middle peer, or
    // connecting in after the middle peer told it about the engine.
    let mut met_seeder = false;
    loop {
        let rows = e.snapshot();
        if let Some(r) = rows.first()
            && let Some(d) = e.detail(
                r.id,
                Want {
                    peers: true,
                    ..Default::default()
                },
            )
        {
            met_seeder |= d.peers.iter().any(|p| {
                (p.addr == seeder && p.source == PeerSource::Pex)
                    || p.source == PeerSource::Incoming
            }) || d.sources.pex.is_some_and(|c| c.known > 0);
            if r.status == Status::Seeding {
                break;
            }
        }
        // The middle peer alone needs about a minute (4 MiB at 64 KiB/s).
        assert!(
            start.elapsed() < Duration::from_secs(45),
            "not done in time, so the seeder wasn't found; seen: {met_seeder}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let got = std::fs::read(base.join("downloads/Mirelle field notes.bin")).unwrap();
    assert!(got == data, "downloaded bytes differ from the original");

    drop(e);
    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}
