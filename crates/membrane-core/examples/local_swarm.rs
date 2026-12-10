//! Seeds made-up test torrents on localhost so the app can be measured without
//! internet peers.
//!
//! `cargo run --release -p membrane-core --example local_swarm -- OUT_DIR COUNT SIZE_MB PORT`
//!
//! Writes COUNT files of SIZE_MB pseudo-random bytes into OUT_DIR/data, a .torrent
//! for each into OUT_DIR, and seeds them on 127.0.0.1:PORT until killed.
//!
//! `LOCAL_SWARM_MANY=N` makes the first torrent a folder of N small files in nested folders
//! (to try the Files tab and the add dialog on huge file lists).
//!
//! `LOCAL_SWARM_FOLDER=1` makes the first torrent a folder of several files (for the
//! Files tab); `LOCAL_SWARM_TRACKERS=url,url` puts those trackers in every torrent.
//! `LOCAL_SWARM_NAMES=a.flac,b.mkv` replaces the names (to see the list's file-type icons).

use std::{io::Write, path::PathBuf};

use membrane_engine::bt::{
    CreateTorrentOptions, ListenerMode, ListenerOptions, Session, SessionOptions,
    storage::StorageFactoryExt,
};

const NAMES: [&str; 6] = [
    "Moonforge OS 25.04 desktop amd64.iso",
    "Starfall Field Recordings (FLAC)",
    "Mirelle Open Dataset v3",
    "Kestrel Engine sample assets",
    "Lumen Archive 2019-2024",
    "Harbor Night timelapse 8K",
];

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let out: PathBuf = args.next().expect("OUT_DIR").into();
    let count: usize = args.next().map_or(3, |s| s.parse().unwrap());
    let size_mb: u64 = args.next().map_or(512, |s| s.parse().unwrap());
    let port: u16 = args.next().map_or(51413, |s| s.parse().unwrap());

    let data = out.join("data");
    std::fs::create_dir_all(&data)?;

    let session = Session::new_with_opts(
        data.clone(),
        SessionOptions {
            dht: None,
            persistence: None,
            default_storage_factory: Some(
                membrane_engine::storage::FileStorageFactory::default().boxed(),
            ),
            membrane_checker: Some(std::sync::Arc::new(
                membrane_engine::storage::check::Checker,
            )),
            membrane_traffic: Some(std::sync::Arc::new(
                membrane_engine::traffic::MeterFactory,
            )),
            membrane_picker: Some(std::sync::Arc::new(membrane_engine::picker::PickerFactory)),
            // Unchokes everyone, so the test swarm moves data at once (see `UnchokeAll`).
            membrane_choker: Some(std::sync::Arc::new(membrane_engine::choke::UnchokeAll)),
            membrane_wire: Some(std::sync::Arc::new(membrane_engine::wire::Wire(membrane_core::encryption_from_env().unwrap_or_default()))),
            membrane_trackers: Some(std::sync::Arc::new(membrane_engine::tracker::SessionTrackersFactory)),
            membrane_metadata: Some(std::sync::Arc::new(membrane_engine::exchange::Metadata)),
            membrane_pex: Some(std::sync::Arc::new(membrane_engine::exchange::Pex)),
            fastresume: false,
            disable_local_service_discovery: true,
            ipv4_only: true,
            // Room for a `crowd` and the app at once (librqbit's default is 128 per torrent).
            peer_limit: Some(1000),
            listen: Some(ListenerOptions {
                mode: ListenerMode::TcpOnly,
                listen_addr: ([127, 0, 0, 1], port).into(),
                ipv4_only: true,
                ..Default::default()
            }),
            ..Default::default()
        },
    )
    .await?;

    let own: Vec<String> = std::env::var("LOCAL_SWARM_NAMES")
        .map(|n| n.split(',').map(str::to_owned).collect())
        .unwrap_or_default();
    let names: Vec<&str> = if own.is_empty() {
        NAMES.to_vec()
    } else {
        own.iter().map(String::as_str).collect()
    };
    for (i, name) in names.iter().cycle().take(count).enumerate() {
        let name = if i < names.len() {
            name.to_string()
        } else {
            format!("{name} ({i})")
        };
        let path = data.join(&name);
        let folder = i == 0 && std::env::var_os("LOCAL_SWARM_FOLDER").is_some();
        let many: usize = std::env::var("LOCAL_SWARM_MANY")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|_| i == 0)
            .unwrap_or(0);
        if many > 0 && !path.exists() {
            for k in 0..many {
                let dir = path
                    .join(format!("Volume {:02}", k % 40))
                    .join(format!("Chapter {:03}", k % 700));
                std::fs::create_dir_all(&dir)?;
                write_noise(
                    &dir.join(format!("Mirelle page {k:05}.png")),
                    1024,
                    k as u64 + 7,
                )?;
            }
        } else if folder && !path.exists() {
            let bytes = size_mb * 1024 * 1024;
            std::fs::create_dir_all(path.join("checksums"))?;
            write_noise(&path.join("moonforge-25.04-desktop-amd64.iso"), bytes, 1)?;
            write_noise(&path.join("checksums/SHA256SUMS"), 2048, 2)?;
            write_noise(&path.join("checksums/SHA256SUMS.sig"), 1024, 3)?;
            write_noise(&path.join("release-notes.txt"), 18 * 1024, 4)?;
        } else if !path.exists() {
            write_noise(&path, size_mb * 1024 * 1024, i as u64 + 1)?;
        }
        let trackers: Vec<String> = std::env::var("LOCAL_SWARM_TRACKERS")
            .map(|t| t.split(',').map(str::to_owned).collect())
            .unwrap_or_default();
        let (torrent, _handle) = session
            .create_and_serve_torrent(
                &path,
                CreateTorrentOptions {
                    name: Some(&name),
                    trackers,
                    ..Default::default()
                },
            )
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        std::fs::write(out.join(format!("{i}.torrent")), torrent.as_bytes()?)?;
        println!("seeding {name}");
    }
    println!("ready on 127.0.0.1:{port}");
    std::io::stdout().flush()?;
    tokio::signal::ctrl_c().await?;
    Ok(())
}

/// xorshift noise, so pieces differ and nothing compresses.
fn write_noise(path: &std::path::Path, len: u64, seed: u64) -> std::io::Result<()> {
    let mut f = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(path)?);
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut buf = vec![0u8; 1 << 20];
    let mut left = len;
    while left > 0 {
        for chunk in buf.chunks_exact_mut(8) {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            chunk.copy_from_slice(&x.to_le_bytes());
        }
        let n = left.min(buf.len() as u64) as usize;
        f.write_all(&buf[..n])?;
        left -= n as u64;
    }
    f.flush()
}
