//! Super-seeding to a peer that downloads only some of the files.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use membrane_engine::meta::{CreateTorrentOptions, TorrentVersion};
use membrane_engine::net::{ListenerMode, ListenerOptions};
use membrane_engine::session::{AddFrom, AddOptions, Parts, Session, SessionOptions};
use membrane_engine::torrent::TorrentHandle;

const PIECE: usize = 32 * 1024;

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

fn base(name: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("membrane-super-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    base
}

fn noise(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2654435761).max(1);
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

/// A port to listen on that nothing else takes before we do: from below the range the
/// system gives outgoing connections (32768 and up on Linux, 49152 on Windows), where
/// another test's connection could get it first. Each process has 16 of its own, each
/// given once; one that can't be listened on (Windows reserves some for Hyper-V) is skipped.
fn free_port() -> u16 {
    use std::sync::atomic::{AtomicU16, Ordering};
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let first = 20_000 + (std::process::id() % 750) as u16 * 16;
    loop {
        let port = first + NEXT.fetch_add(1, Ordering::Relaxed);
        assert!(port < 32_768, "no free port");
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

async fn session(base: &Path, listen: Option<u16>) -> Arc<Session> {
    Session::start(SessionOptions {
        dht: None,
        lsd: false,
        ipv4_only: true,
        listen: listen.map(|port| ListenerOptions {
            mode: ListenerMode::TcpOnly,
            listen_addr: ([127, 0, 0, 1], port).into(),
            ipv4_only: true,
            ..Default::default()
        }),
        ..SessionOptions::new(
            base.join("downloads"),
            Parts::standard(membrane_core::Encryption::Allowed),
        )
    })
    .await
    .unwrap()
}

async fn until_finished(t: &TorrentHandle, what: &str, secs: u64) {
    let start = Instant::now();
    loop {
        let st = t.stats();
        if st.finished {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(secs),
            "{what} never finished: {} of {} bytes, error {:?}",
            st.progress_bytes,
            st.total_bytes,
            st.error
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[test]
fn a_peer_that_wants_one_file_gets_it_from_a_super_seed() {
    let base = base("one-file");
    let folder = base.join("Starfall");
    std::fs::create_dir_all(&folder).unwrap();
    let wanted = noise(2 * PIECE, 2);
    std::fs::write(folder.join("1.bin"), noise(8 * PIECE, 1)).unwrap();
    std::fs::write(folder.join("2.bin"), &wanted).unwrap();
    let port = free_port();
    runtime().block_on(async {
        let seeder = session(&base.join("a"), Some(port)).await;
        let options = CreateTorrentOptions {
            piece_length: Some(PIECE as u32),
            version: TorrentVersion::V1,
            ..Default::default()
        };
        let (made, seeding) = seeder.create_and_seed(&folder, options).await.unwrap();
        until_finished(&seeding, "the seed's check", 30).await;

        // The seed offers it the first file's pieces first; it wants none of them.
        let leecher = session(&base.join("b"), None).await;
        let down = base.join("down");
        let t = leecher
            .add(
                AddFrom::File(made.bytes.clone()),
                AddOptions {
                    folder: Some(down.clone()),
                    only_files: Some(vec![1]),
                    peers: vec![([127, 0, 0, 1], port).into()],
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .torrent();
        until_finished(&t, "the picked file", 30).await;
        assert!(std::fs::read(down.join("2.bin")).unwrap() == wanted);
    });
    let _ = std::fs::remove_dir_all(&base);
}
