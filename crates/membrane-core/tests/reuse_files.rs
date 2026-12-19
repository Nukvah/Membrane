//! Files a new torrent shares with one already in the list (BEP 38): found by size and
//! piece hashes, linked into the new torrent's folder before its first check, and counted
//! as done only once that check hashed them.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use membrane_engine::meta::CreateTorrentOptions;
use membrane_engine::session::{AddTorrent, AddTorrentOptions, Session, SessionOptions};
use membrane_engine::storage::StorageFactoryExt;
use membrane_engine::torrent::TorrentHandle;

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

fn base(name: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("membrane-reuse-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    base
}

async fn session(base: &Path) -> anyhow::Result<Arc<Session>> {
    session_with(base, false).await
}

async fn session_with(base: &Path, trackers: bool) -> anyhow::Result<Arc<Session>> {
    Session::new_with_opts(
        base.join("downloads"),
        SessionOptions {
            dht: None,
            membrane_store: Some(Arc::new(
                membrane_engine::store::TorrentStore::open(base.join("state")).unwrap(),
            )),
            fastresume_folder: Some(base.join("state")),
            default_storage_factory: Some(
                membrane_engine::storage::FileStorageFactory::default().boxed(),
            ),
            membrane_checker: Some(Arc::new(membrane_engine::storage::check::Checker)),
            membrane_traffic: Some(Arc::new(membrane_engine::traffic::MeterFactory)),
            membrane_picker: Some(Arc::new(membrane_engine::picker::PickerFactory)),
            membrane_choker: Some(Arc::new(membrane_engine::choke::TitForTatFactory)),
            membrane_wire: Some(Arc::new(membrane_engine::wire::Wire(
                membrane_core::Encryption::Allowed,
            ))),
            membrane_trackers: Some(Arc::new(membrane_engine::tracker::SessionTrackersFactory)),
            membrane_metadata: Some(Arc::new(membrane_engine::exchange::Metadata)),
            membrane_pex: Some(Arc::new(membrane_engine::exchange::Pex)),
            disable_local_service_discovery: true,
            disable_trackers: !trackers,
            ipv4_only: true,
            listen: None,
            ..Default::default()
        },
    )
    .await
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

async fn make(folder: &Path) -> membrane_engine::meta::CreateTorrentResult {
    membrane_engine::meta::create_torrent(
        folder,
        CreateTorrentOptions {
            piece_length: Some(64 * 1024),
            ..Default::default()
        },
        &membrane_engine::tasks::BlockingSpawner::new(1),
    )
    .await
    .unwrap()
}

async fn add(
    s: &Arc<Session>,
    bytes: Vec<u8>,
    folder: &Path,
    opts: AddTorrentOptions,
) -> TorrentHandle {
    s.add_torrent(
        AddTorrent::from_bytes(bytes),
        Some(AddTorrentOptions {
            paused: true,
            overwrite: true,
            output_folder: Some(folder.to_str().unwrap().to_owned()),
            ..opts
        }),
    )
    .await
    .unwrap()
    .into_handle()
    .unwrap()
}

async fn checked(t: &TorrentHandle) -> Vec<u64> {
    let start = Instant::now();
    loop {
        let st = t.stats();
        if !st.file_progress.is_empty() {
            return st.file_progress;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "check never ended: {:?}",
            st.error
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[test]
fn a_shared_file_is_linked_checked_and_remembered() {
    let base = base("linked");
    let rt = runtime();
    rt.block_on(async {
        let s = session(&base).await.unwrap();
        // The torrent already in the list, finished.
        let old = base.join("Starfall Atlas");
        std::fs::create_dir_all(&old).unwrap();
        let north = noise(256 * 1024, 1);
        std::fs::write(old.join("North.bin"), &north).unwrap();
        std::fs::write(old.join("South.bin"), noise(100 * 1024, 2)).unwrap();
        let a = make(&old).await;
        let ta = add(&s, a.as_bytes().unwrap().to_vec(), &old, Default::default()).await;
        let pa = checked(&ta).await;
        assert_eq!(pa, vec![256 * 1024, 100 * 1024]);

        // A new torrent made elsewhere: another file first (one piece long), then North.
        let made = base.join("made");
        std::fs::create_dir_all(&made).unwrap();
        std::fs::write(made.join("Harbor.bin"), noise(64 * 1024, 3)).unwrap();
        std::fs::write(made.join("North.bin"), &north).unwrap();
        std::fs::write(made.join("Note.txt"), b"Moonforge").unwrap();
        let b = make(&made).await;
        let info = &b.torrent.info;

        let found = s.membrane_find_reusable(info, &b.torrent.collections);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].file, 1);
        assert!(found[0].exact);
        assert_eq!(found[0].source, old.join("North.bin"));

        let new = base.join("new");
        let tb = add(
            &s,
            b.as_bytes().unwrap().to_vec(),
            &new,
            AddTorrentOptions {
                membrane_reuse: found,
                ..Default::default()
            },
        )
        .await;
        let pb = checked(&tb).await;
        assert_eq!(
            pb,
            vec![0, 256 * 1024, 0],
            "North counts as done after the check"
        );
        assert_eq!(std::fs::read(new.join("North.bin")).unwrap(), north);
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let ino = |p: PathBuf| std::fs::metadata(p).unwrap().ino();
            assert_eq!(
                ino(new.join("North.bin")),
                ino(old.join("North.bin")),
                "linked"
            );
        }
        assert_eq!(
            tb.shared()
                .membrane
                .reused_files()
                .get(&1)
                .map(String::as_str),
            Some("Starfall Atlas")
        );

        // Making a torrent from the old folder names the old torrent as similar.
        assert_eq!(s.membrane_similar_for(&old), vec![ta.info_hash()]);
    });
}

#[test]
fn a_guess_that_fails_the_check_is_not_counted() {
    let base = base("guess");
    let rt = runtime();
    rt.block_on(async {
        let s = session(&base).await.unwrap();
        let old = base.join("old");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("Harbor.tif"), noise(2 * 1024 * 1024, 4)).unwrap();
        let a = make(&old).await;
        let ta = add(&s, a.as_bytes().unwrap().to_vec(), &old, Default::default()).await;
        checked(&ta).await;

        // Same name and size, other bytes: offered as a guess, copied, fails the check.
        let made = base.join("made");
        std::fs::create_dir_all(&made).unwrap();
        std::fs::write(made.join("Note.txt"), b"Mirelle").unwrap();
        std::fs::write(made.join("Harbor.tif"), noise(2 * 1024 * 1024, 5)).unwrap();
        let b = make(&made).await;
        let found = s.membrane_find_reusable(&b.torrent.info, &[]);
        assert_eq!(found.len(), 1);
        assert!(!found[0].exact);
        let new = base.join("new");
        let tb = add(
            &s,
            b.as_bytes().unwrap().to_vec(),
            &new,
            AddTorrentOptions {
                membrane_reuse: found,
                ..Default::default()
            },
        )
        .await;
        let pb = checked(&tb).await;
        assert_eq!(pb[0], 0, "no piece of the wrong file counts");
        assert!(tb.shared().membrane.reused_files().is_empty());
        assert_eq!(
            std::fs::read(old.join("Harbor.tif")).unwrap(),
            noise(2 * 1024 * 1024, 4),
            "the old torrent's file is untouched"
        );
    });
}
