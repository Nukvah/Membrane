//! Seeds made-up test torrents on localhost so the app can be measured without
//! internet peers.
//!
//! `cargo run --release -p membrane-core --example local_swarm -- OUT_DIR COUNT SIZE_MB PORT`
//!
//! Writes COUNT files of SIZE_MB pseudo-random bytes into OUT_DIR/data, a .torrent
//! for each into OUT_DIR, and seeds them on 127.0.0.1:PORT until killed.

use std::{io::Write, path::PathBuf};

use librqbit::{CreateTorrentOptions, ListenerMode, ListenerOptions, Session, SessionOptions};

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
            fastresume: false,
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
    .await?;

    for (i, name) in NAMES.iter().cycle().take(count).enumerate() {
        let name = if i < NAMES.len() {
            name.to_string()
        } else {
            format!("{name} ({i})")
        };
        let path = data.join(&name);
        if !path.exists() {
            write_noise(&path, size_mb * 1024 * 1024, i as u64 + 1)?;
        }
        let (torrent, _handle) = session
            .create_and_serve_torrent(
                &path,
                CreateTorrentOptions {
                    name: Some(&name),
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
