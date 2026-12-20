//! Simulates a crowd of slow peers on localhost, so memory per peer can be measured
//! without internet traffic.
//!
//! `cargo run --release -p membrane-core --example crowd -- OUT_DIR FIRST_PORT COUNT SEED_ADDR FILE.torrent...`
//!
//! Starts COUNT sessions listening on 127.0.0.1:FIRST_PORT.. (TCP and uTP). Each one adds every
//! given torrent, learns about the seeder at SEED_ADDR (for example a `local_swarm`), and trades
//! pieces at a few KB/s, like the many slow peers of a real swarm. Prints the peer list to hand
//! to the app in `MEMBRANE_PEERS`, then runs until killed.

use std::{net::SocketAddr, num::NonZeroU32, path::PathBuf};

use membrane_engine::net::{ListenerMode, ListenerOptions};
use membrane_engine::session::{AddFrom, AddOptions, Parts, Session, SessionOptions};
use membrane_engine::traffic::LimitsConfig;

/// Per peer and direction. 200 peers at this rate move about 3 MB/s in total.
const PEER_BPS: u32 = 16 * 1024;

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let out: PathBuf = args.next().expect("OUT_DIR").into();
    let first_port: u16 = args.next().expect("FIRST_PORT").parse()?;
    let count: u16 = args.next().expect("COUNT").parse()?;
    let seed: SocketAddr = args.next().expect("SEED_ADDR").parse()?;
    let torrents: Vec<Vec<u8>> = args.map(std::fs::read).collect::<Result<_, _>>()?;
    anyhow::ensure!(!torrents.is_empty(), "give at least one .torrent");

    let limit = NonZeroU32::new(PEER_BPS);
    let mut sessions = Vec::new();
    let mut addrs = Vec::new();
    for i in 0..count {
        let port = first_port + i;
        let dir = out.join(format!("peer{i}"));
        std::fs::create_dir_all(&dir)?;
        let session = Session::start(SessionOptions {
            dht: None,
            lsd: false,
            trackers: false,
            ipv4_only: true,
            peer_limit: Some(32),
            listen: Some(ListenerOptions {
                mode: ListenerMode::TcpAndUtp,
                listen_addr: ([127, 0, 0, 1], port).into(),
                ipv4_only: true,
                ..Default::default()
            }),
            ..SessionOptions::new(
                dir,
                Parts {
                    // Unchokes everyone, so the test swarm moves data at once (see `UnchokeAll`).
                    choker: std::sync::Arc::new(membrane_engine::choke::UnchokeAll),
                    ..Parts::standard(membrane_core::encryption_from_env().unwrap_or_default())
                },
            )
        })
        .await?;
        for t in &torrents {
            session
                .add(
                    AddFrom::File(t.clone().into()),
                    AddOptions {
                        overwrite: true,
                        peers: vec![seed],
                        limits: LimitsConfig {
                            download_bps: limit,
                            upload_bps: limit,
                        },
                        ..Default::default()
                    },
                )
                .await?;
        }
        addrs.push(format!("127.0.0.1:{port}"));
        sessions.push(session);
    }
    println!("{}", addrs.join(","));
    eprintln!("{count} peers ready");
    tokio::signal::ctrl_c().await?;
    Ok(())
}
