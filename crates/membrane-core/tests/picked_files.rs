//! Only the files picked are on disk: the others aren't made, not even empty, until they are
//! picked too.

use std::{
    collections::HashSet,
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
    let base = std::env::temp_dir().join(format!("membrane-picked-{name}-{}", std::process::id()));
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
fn files_not_picked_are_not_made() {
    let base = base("swarm");
    let folder = base.join("Starfall");
    std::fs::create_dir_all(folder.join("extra")).unwrap();
    // The second file ends in the middle of a piece, which the third one starts with.
    let files = [
        ("1.bin", noise(3 * PIECE, 1)),
        ("2.bin", noise(2 * PIECE + PIECE / 2, 2)),
        ("3.bin", noise(3 * PIECE, 3)),
        ("4.txt", Vec::new()),
        ("extra/5.bin", noise(2 * PIECE, 5)),
    ];
    for (name, data) in &files {
        std::fs::write(folder.join(name), data).unwrap();
    }
    let (port, helper_port) = (free_port(), free_port());
    runtime().block_on(async {
        let seeder = session(&base.join("a"), Some(port)).await;
        let options = CreateTorrentOptions {
            piece_length: Some(PIECE as u32),
            version: TorrentVersion::V1,
            ..Default::default()
        };
        let (made, seeding) = seeder.create_and_seed(&folder, options).await.unwrap();
        until_finished(&seeding, "the seed's check", 30).await;
        let names = seeding
            .with_metadata(|m| {
                (m.file_infos.iter())
                    .map(|f| f.relative_filename.to_string_lossy().replace('\\', "/"))
                    .collect::<Vec<_>>()
            })
            .unwrap();
        assert_eq!(names, files.each_ref().map(|(n, _)| *n));

        // The seed made the torrent, so it offers its pieces one at a time (super-seeding);
        // a peer that has downloaded it all is an ordinary one.
        let helper = session(&base.join("c"), Some(helper_port)).await;
        let whole = helper
            .add(
                AddFrom::File(made.bytes.clone()),
                AddOptions {
                    folder: Some(base.join("whole")),
                    peers: vec![([127, 0, 0, 1], port).into()],
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .torrent();
        until_finished(&whole, "the whole torrent", 60).await;

        let leecher = session(&base.join("b"), None).await;
        let down = base.join("down");
        let t = leecher
            .add(
                AddFrom::File(made.bytes.clone()),
                AddOptions {
                    overwrite: true,
                    folder: Some(down.clone()),
                    only_files: Some(vec![1]),
                    peers: vec![([127, 0, 0, 1], helper_port).into()],
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .torrent();
        until_finished(&t, "the picked file", 60).await;
        let there = |name: &str| down.join(name).exists();
        assert!(std::fs::read(down.join("2.bin")).unwrap() == files[1].1);
        for name in ["1.bin", "4.txt", "extra"] {
            assert!(!there(name), "{name} was made");
        }
        // It holds the end of the piece it shares, and nothing after it.
        assert_eq!(
            std::fs::metadata(down.join("3.bin")).unwrap().len(),
            PIECE as u64 / 2
        );

        // Checking everything again makes none either.
        leecher.recheck(&t).await.unwrap();
        until_finished(&t, "the check", 30).await;
        for name in ["1.bin", "4.txt", "extra"] {
            assert!(!there(name), "{name} was made by the check");
        }

        // Picked later, they come.
        leecher
            .set_only_files(&t, &HashSet::from([0, 1, 2, 3, 4]))
            .await
            .unwrap();
        until_finished(&t, "the rest", 60).await;
        for (name, data) in &files {
            assert!(
                std::fs::read(down.join(name)).unwrap() == *data,
                "{name} is wrong"
            );
        }
    });
    let _ = std::fs::remove_dir_all(&base);
}
