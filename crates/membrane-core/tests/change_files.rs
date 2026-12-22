//! Move and Rename change a torrent in place: it keeps its place in the list
//! and its progress, never shows 0 % or "Checking", and a running one carries on.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicU64, mpsc},
    time::{Duration, Instant},
};

use membrane_core::{CreateRequest, Engine, EngineOptions, Status, TorrentRow};

fn base(name: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!(
        "membrane-change-files-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    base
}

fn engine(base: &Path) -> Engine {
    let mut opts = EngineOptions::new(base.join("downloads"));
    opts.enable_dht = false;
    opts.upnp = false;
    opts.enable_pex = false;
    opts.enable_lsd = false;
    opts.state_dir = Some(base.join("state"));
    Engine::start(opts).unwrap()
}

/// Seeds a made-up folder ("Starfall", two files) from `base/shared`.
fn seed(e: &Engine, base: &Path) {
    let folder = base.join("shared").join("Starfall");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("Starfall.mkv"), vec![5u8; 300_000]).unwrap();
    std::fs::write(folder.join("notes.txt"), vec![6u8; 3_000]).unwrap();
    let (tx, rx) = mpsc::channel();
    let _task = e.create_torrent(
        CreateRequest {
            version: membrane_core::TorrentVersion::Hybrid,
            path: folder,
            trackers: vec![],
            web_seeds: Vec::new(),
            private: false,
            comment: None,
            piece_length: Some(16 * 1024),
            name: None,
            save_to: base.join("Starfall.torrent"),
            seed: true,
        },
        Arc::new(AtomicU64::new(0)),
        move |r| {
            let _ = tx.send(r.map_err(|e| format!("{e:#}")));
        },
    );
    rx.recv_timeout(Duration::from_secs(60)).unwrap().unwrap();
}

fn row(e: &Engine) -> TorrentRow {
    e.snapshot()
        .into_iter()
        .find(|r| !r.pending)
        .expect("a torrent")
}

/// Waits until the torrent is in the list and `ok`. Saved torrents are restored in the
/// background, so right after a start the list can still be empty.
fn wait_for(e: &Engine, what: &str, ok: impl Fn(&TorrentRow) -> bool) -> TorrentRow {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let r = e.snapshot().into_iter().find(|r| !r.pending);
        if let Some(r) = r.as_ref().filter(|r| ok(r)) {
            return r.clone();
        }
        assert!(Instant::now() < end, "never {what}: {r:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Runs `start` (a move or rename that calls `done`), watching the list until it's done.
/// Returns every row seen meanwhile.
fn watch(e: &Engine, start: impl FnOnce(mpsc::Sender<Result<(), String>>)) -> Vec<TorrentRow> {
    let (tx, rx) = mpsc::channel();
    start(tx);
    let mut seen = Vec::new();
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        seen.extend(e.snapshot());
        match rx.try_recv() {
            Ok(r) => {
                r.unwrap();
                break;
            }
            Err(_) => assert!(Instant::now() < end, "never done"),
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    seen
}

#[test]
fn a_moved_torrent_stays_in_place_and_carries_on() {
    let base = base("move");
    let e = engine(&base);
    seed(&e, &base);
    let before = wait_for(&e, "seeding", |r| r.status == Status::Seeding);
    let to = base.join("library");

    let seen = watch(&e, |tx| {
        e.relocate(before.id, to.clone(), move |r| {
            let _ = tx.send(r.map(|_| ()).map_err(|e| format!("{e:#}")));
        })
    });
    for r in &seen {
        assert_eq!(r.id, before.id, "taken out of the list: {seen:?}");
        assert_eq!(
            r.done_bytes, before.done_bytes,
            "progress lost meanwhile: {r:?}"
        );
        assert_ne!(r.status, Status::Checking, "checked again: {r:?}");
    }
    let after = wait_for(&e, "seeding again", |r| r.status == Status::Seeding);
    assert_eq!(after.id, before.id);
    assert_eq!(e.output_folder(after.id).unwrap(), to);
    assert!(to.join("Starfall.mkv").exists());
    assert!(
        !base.join("shared").join("Starfall").exists(),
        "the old folder is left behind"
    );
    std::thread::sleep(Duration::from_millis(300));
    drop(e);

    // Saved: the next start finds it in the new folder.
    let e = engine(&base);
    let r = wait_for(&e, "seeding after a restart", |r| {
        r.status == Status::Seeding
    });
    assert_eq!(e.output_folder(r.id).unwrap(), to);
    drop(e);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_paused_torrent_stays_paused_after_a_rename() {
    let base = base("rename-paused");
    let e = engine(&base);
    seed(&e, &base);
    let r = wait_for(&e, "seeding", |r| r.status == Status::Seeding);
    e.pause(&[r.id]);
    wait_for(&e, "paused", |r| r.status == Status::Paused);
    let d = e
        .detail(
            r.id,
            membrane_core::Want {
                files: true,
                file_paths: true,
                ..Default::default()
            },
        )
        .unwrap();
    let k = (0..d.files.len())
        .find(|&k| d.paths.get(k).next_back() == Some("notes.txt"))
        .unwrap();
    let file = d.files[k].index;
    watch(&e, |tx| {
        e.rename_file(r.id, file, "Mirelle notes.txt", move |r| {
            let _ = tx.send(r.map_err(|e| format!("{e:#}")));
        })
    });
    let folder = e.output_folder(r.id).unwrap();
    assert!(folder.join("Mirelle notes.txt").exists());
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(row(&e).status, Status::Paused);

    // Resumed, it seeds from the renamed file without checking everything again.
    e.resume(&[r.id]);
    let after = wait_for(&e, "seeding", |r| r.status == Status::Seeding);
    assert_eq!(after.done_bytes, r.done_bytes);
    drop(e);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_rename_leaves_the_other_files_alone() {
    let base = base("rename-one");
    let e = engine(&base);
    seed(&e, &base);
    let r = wait_for(&e, "seeding", |r| r.status == Status::Seeding);
    e.pause(&[r.id]);
    wait_for(&e, "paused", |r| r.status == Status::Paused);
    let want = membrane_core::Want {
        files: true,
        file_paths: true,
        ..Default::default()
    };
    let d = e.detail(r.id, want).unwrap();
    let k = (0..d.files.len())
        .find(|&k| d.paths.get(k).next_back() == Some("notes.txt"))
        .unwrap();
    // Opening every file again would make this one anew, empty.
    let folder = e.output_folder(r.id).unwrap();
    std::fs::remove_file(folder.join("Starfall.mkv")).unwrap();
    watch(&e, |tx| {
        e.rename_file(r.id, d.files[k].index, "Mirelle notes.txt", move |r| {
            let _ = tx.send(r.map_err(|e| format!("{e:#}")));
        })
    });
    assert!(folder.join("Mirelle notes.txt").exists());
    assert!(!folder.join("Starfall.mkv").exists(), "made again");
    assert_eq!(row(&e).status, Status::Paused);
    drop(e);
    let _ = std::fs::remove_dir_all(&base);
}
