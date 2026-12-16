//! Encrypted connections between a seeder session and the engine,
//! for each pair of Encryption settings: they connect unless one side is off and the other
//! requires encryption. The seeder answers (incoming), the engine connects (outgoing).

use std::{net::SocketAddr, path::Path, sync::Arc, time::Duration, time::Instant};

use membrane_core::{Encryption, Engine, EngineOptions, Status};
use membrane_engine::meta::CreateTorrentOptions;
use membrane_engine::net::{ListenerMode, ListenerOptions};
use membrane_engine::session::{Session, SessionOptions};
use membrane_engine::storage::StorageFactoryExt;

const SIZE: usize = 3 * 1024 * 1024;

fn seeder(
    rt: &tokio::runtime::Runtime,
    folder: &Path,
    file: &Path,
    port: u16,
    enc: Encryption,
) -> (Vec<u8>, String) {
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
                membrane_wire: Some(Arc::new(membrane_engine::wire::Wire(enc))),
                membrane_trackers: Some(Arc::new(membrane_engine::tracker::SessionTrackersFactory)),
                membrane_metadata: Some(Arc::new(membrane_engine::exchange::Metadata)),
                membrane_pex: Some(Arc::new(membrane_engine::exchange::Pex)),
                disable_local_service_discovery: true,
                ipv4_only: true,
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
                    name: Some("Starfall atlas.bin"),
                    piece_length: Some(64 * 1024),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        // Keep the session running for the rest of the test.
        std::mem::forget(session);
        (
            torrent.as_bytes().unwrap().to_vec(),
            torrent.info_hash().as_string(),
        )
    })
}

/// Whether the engine (`ours`) downloads the file from a seeder (`theirs`) within `wait`,
/// from the .torrent or, with `magnet`, from a magnet link (the metadata from the seeder).
fn downloads(
    name: &str,
    port: u16,
    theirs: Encryption,
    ours: Encryption,
    wait: Duration,
    magnet: bool,
) -> bool {
    let base = std::env::temp_dir().join(format!("membrane-enc-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let seed_dir = base.join("seed");
    std::fs::create_dir_all(&seed_dir).unwrap();
    let file = seed_dir.join("Starfall atlas.bin");
    let data: Vec<u8> = (0..SIZE as u32)
        .map(|i| (i.wrapping_mul(2654435761) >> 11) as u8)
        .collect();
    std::fs::write(&file, &data).unwrap();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (torrent, info_hash) = seeder(&rt, &seed_dir, &file, port, theirs);
    let torrent_path = base.join("Starfall.torrent");
    std::fs::write(&torrent_path, &torrent).unwrap();

    let mut opts = EngineOptions::new(base.join("downloads"));
    opts.enable_dht = false;
    opts.upnp = false;
    opts.enable_pex = false;
    opts.enable_lsd = false;
    opts.encryption = ours;
    opts.initial_peers = vec![SocketAddr::from(([127, 0, 0, 1], port))];
    let e = Engine::start(opts).unwrap();
    if magnet {
        e.add(&format!("magnet:?xt=urn:btih:{info_hash}"));
    } else {
        e.add(torrent_path.to_str().unwrap());
    }
    let start = Instant::now();
    let done = loop {
        if e.snapshot().iter().any(|r| r.status == Status::Seeding) {
            break true;
        }
        if start.elapsed() > wait {
            break false;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    if done {
        let got = std::fs::read(base.join("downloads/Starfall atlas.bin")).unwrap();
        assert!(
            got == data,
            "{name}: downloaded bytes differ from the original"
        );
    }
    drop(e);
    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
    done
}

#[test]
fn settings_that_fit_connect() {
    use Encryption::*;
    let pairs = [
        (Allowed, Allowed),
        (Allowed, Required),
        (Required, Allowed),
        (Required, Required),
        (Off, Off),
        // We try encrypted, the seeder turns it away, we try again in plaintext.
        (Off, Allowed),
        (Allowed, Off),
    ];
    for (i, (theirs, ours)) in pairs.into_iter().enumerate() {
        let name = format!("{theirs:?}-{ours:?}");
        assert!(
            downloads(
                &name,
                17481 + i as u16,
                theirs,
                ours,
                Duration::from_secs(30),
                false,
            ),
            "seeder {theirs:?}, engine {ours:?}: no download"
        );
    }
}

#[test]
fn off_and_required_never_meet() {
    use Encryption::*;
    for (i, (theirs, ours)) in [(Off, Required), (Required, Off)].into_iter().enumerate() {
        let name = format!("{theirs:?}-{ours:?}");
        assert!(
            !downloads(
                &name,
                17491 + i as u16,
                theirs,
                ours,
                Duration::from_secs(8),
                false,
            ),
            "seeder {theirs:?}, engine {ours:?}: downloaded anyway"
        );
    }
}

#[test]
fn a_magnet_link_gets_its_metadata() {
    use Encryption::*;
    for (i, (theirs, ours)) in [(Required, Required), (Off, Allowed)]
        .into_iter()
        .enumerate()
    {
        let name = format!("magnet-{theirs:?}-{ours:?}");
        assert!(
            downloads(
                &name,
                17495 + i as u16,
                theirs,
                ours,
                Duration::from_secs(30),
                true
            ),
            "seeder {theirs:?}, engine {ours:?}: magnet link did not download"
        );
    }
}
