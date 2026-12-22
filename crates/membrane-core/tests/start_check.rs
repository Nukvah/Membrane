//! What a torrent finds when it starts again: saved progress it can trust, a file that
//! was changed (its pieces are fetched again) and a file that is gone (it stops; resumed,
//! it is checked from scratch). A paused torrent is only checked once it is resumed.

use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicU64, mpsc},
    time::{Duration, Instant},
};

use membrane_core::{CreateRequest, Engine, EngineOptions, Status, TorrentRow};

fn wait_for(engine: &Engine, what: &str, secs: u64, f: impl Fn(&TorrentRow) -> bool) -> TorrentRow {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        let rows = engine.snapshot();
        if let Some(r) = rows.iter().find(|r| f(r)) {
            return r.clone();
        }
        assert!(
            Instant::now() < end,
            "timed out waiting for {what}: {rows:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn start(base: &std::path::Path) -> Engine {
    let mut opts = EngineOptions::new(base.join("downloads"));
    opts.enable_dht = false;
    opts.upnp = false;
    opts.enable_pex = false;
    opts.enable_lsd = false;
    opts.state_dir = Some(base.join("state"));
    Engine::start(opts).unwrap()
}

fn noise(len: u32, seed: u32) -> Vec<u8> {
    (0..len)
        .map(|i| (i.wrapping_add(seed).wrapping_mul(2654435761) >> 13) as u8)
        .collect()
}

const PIECE: u32 = 64 * 1024;

#[test]
fn saved_progress_changed_files_and_missing_files() {
    let base: PathBuf =
        std::env::temp_dir().join(format!("membrane-start-check-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let folder = base.join("Mirelle sample set");
    std::fs::create_dir_all(&folder).unwrap();
    // Sizes that don't line up with pieces. Create torrent makes a hybrid, so the second
    // file still starts a piece of its own (padding fills the first file's last piece).
    let first = folder.join("a.bin");
    let second = folder.join("b.bin");
    std::fs::write(&first, noise(700_001, 1)).unwrap();
    std::fs::write(&second, noise(300_123, 2)).unwrap();
    let total = 700_001 + 300_123;

    // A new torrent from files on disk: the full check finds every piece.
    let engine = start(&base);
    let (tx, rx) = mpsc::channel();
    let _task = engine.create_torrent(
        CreateRequest {
            version: membrane_core::TorrentVersion::Hybrid,
            path: folder.clone(),
            trackers: vec![],
            web_seeds: Vec::new(),
            private: false,
            comment: None,
            piece_length: Some(PIECE),
            name: None,
            save_to: base.join("Mirelle.torrent"),
            seed: true,
        },
        Arc::new(AtomicU64::new(0)),
        move |r| {
            let _ = tx.send(r.map_err(|e| format!("{e:#}")));
        },
    );
    rx.recv_timeout(Duration::from_secs(60)).unwrap().unwrap();
    let row = wait_for(&engine, "seeding after the full check", 60, |r| {
        r.status == Status::Seeding
    });
    assert_eq!(row.done_bytes, total);
    drop(engine);

    // Started again: the saved progress passes its spot check.
    let engine = start(&base);
    let row = wait_for(&engine, "seeding from saved progress", 60, |r| {
        r.status == Status::Seeding
    });
    assert_eq!(row.done_bytes, total);
    drop(engine);

    // The start of the second file changed while Membrane was closed. Its first piece is
    // always in the spot check, so the saved progress is thrown away and the full check
    // finds just the piece holding those bytes wrong.
    let mut b = std::fs::read(&second).unwrap();
    b[..10].fill(0x55);
    std::fs::write(&second, b).unwrap();
    let engine = start(&base);
    let row = wait_for(&engine, "the full check after a changed file", 60, |r| {
        r.status != Status::Checking && r.status != Status::Queued && r.total_bytes > 0
    });
    let piece_start = 700_001u64.div_ceil(u64::from(PIECE)) * u64::from(PIECE);
    assert_eq!(
        row.done_bytes,
        total - u64::from(PIECE),
        "only the piece at {piece_start} should be missing: {row:?}"
    );
    drop(engine);

    // A file the saved progress has pieces of is gone: stop, don't fetch it again.
    std::fs::remove_file(&first).unwrap();
    let engine = start(&base);
    let row = wait_for(&engine, "the missing-file error", 60, |r| {
        r.status == Status::Error
    });
    assert_eq!(row.error.as_deref(), Some("Files missing"), "{row:?}");
    // (Opening the storage leaves an empty file in its place.)
    assert_eq!(std::fs::metadata(&first).map_or(0, |m| m.len()), 0);

    // Resumed anyway: the user wants it fetched again, so the full check runs and finds
    // the second file but its changed first piece: no piece of it holds bytes of the first
    // file (no peers here to fetch the rest).
    engine.resume(&[row.id]);
    let row = wait_for(&engine, "the full check after resuming", 60, |r| {
        !matches!(r.status, Status::Checking | Status::Queued | Status::Error)
    });
    assert_eq!(row.done_bytes, 300_123 - u64::from(PIECE), "{row:?}");
    drop(engine);

    let _ = std::fs::remove_dir_all(&base);
}

/// Seeds a new torrent of `folder` and waits until it is checked.
fn seed_folder(engine: &Engine, folder: &std::path::Path, save_to: PathBuf) -> TorrentRow {
    let (tx, rx) = mpsc::channel();
    let _task = engine.create_torrent(
        CreateRequest {
            version: membrane_core::TorrentVersion::V1,
            path: folder.to_owned(),
            trackers: vec![],
            web_seeds: Vec::new(),
            private: false,
            comment: None,
            piece_length: Some(PIECE),
            name: None,
            save_to,
            seed: true,
        },
        Arc::new(AtomicU64::new(0)),
        move |r| {
            let _ = tx.send(r.map_err(|e| format!("{e:#}")));
        },
    );
    rx.recv_timeout(Duration::from_secs(60)).unwrap().unwrap();
    wait_for(engine, "seeding after the full check", 60, |r| {
        r.status == Status::Seeding
    })
}

const FILES: u32 = 300;

/// A folder of [`FILES`] files of one piece each: far more than a start samples.
fn many_files(folder: &std::path::Path) {
    std::fs::create_dir_all(folder).unwrap();
    for i in 0..FILES {
        std::fs::write(folder.join(format!("page {i:03}.bin")), noise(PIECE, i)).unwrap();
    }
}

fn damage(file: &std::path::Path) {
    let mut b = std::fs::read(file).unwrap();
    b[..10].fill(0x55);
    std::fs::write(file, b).unwrap();
}

#[test]
fn a_changed_file_among_many_is_found() {
    let base: PathBuf =
        std::env::temp_dir().join(format!("membrane-start-many-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let folder = base.join("Moonforge pages");
    many_files(&folder);
    let total = u64::from(FILES * PIECE);

    let engine = start(&base);
    seed_folder(&engine, &folder, base.join("Moonforge.torrent"));
    drop(engine);

    // Starting again doesn't touch the files: else they would all look changed next time.
    let file = folder.join("page 217.bin");
    let before = std::fs::metadata(&file).unwrap().modified().unwrap();
    let engine = start(&base);
    wait_for(&engine, "seeding again", 60, |r| {
        r.status == Status::Seeding
    });
    drop(engine);
    let after = std::fs::metadata(&file).unwrap().modified().unwrap();
    assert_eq!(before, after);

    damage(&file);
    let engine = start(&base);
    let row = wait_for(&engine, "the full check after a changed file", 60, |r| {
        r.status != Status::Checking && r.status != Status::Queued && r.total_bytes > 0
    });
    assert_eq!(row.done_bytes, total - u64::from(PIECE), "{row:?}");
    drop(engine);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_paused_torrent_is_checked_when_resumed() {
    let base: PathBuf =
        std::env::temp_dir().join(format!("membrane-start-paused-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let folder = base.join("Moonforge pages");
    many_files(&folder);
    let total = u64::from(FILES * PIECE);

    let engine = start(&base);
    let id = seed_folder(&engine, &folder, base.join("Moonforge.torrent")).id;
    engine.pause(&[id]);
    wait_for(&engine, "paused", 60, |r| r.status == Status::Paused);
    // Paused is saved a moment after it shows.
    std::thread::sleep(Duration::from_millis(500));
    drop(engine);

    // Back paused, with its progress, not checked: the damage isn't noticed yet.
    damage(&folder.join("page 100.bin"));
    let engine = start(&base);
    let row = wait_for(&engine, "paused again", 60, |r| {
        r.status == Status::Paused && r.done_bytes > 0
    });
    assert_eq!(row.done_bytes, total, "{row:?}");
    std::thread::sleep(Duration::from_millis(500));
    let row = wait_for(&engine, "still paused", 5, |r| r.status == Status::Paused);
    assert_eq!(row.done_bytes, total, "{row:?}");

    // Resumed: checked first, and the damaged piece is found.
    engine.resume(&[row.id]);
    let row = wait_for(&engine, "the check after resuming", 60, |r| {
        !matches!(r.status, Status::Checking | Status::Queued | Status::Paused)
    });
    assert_eq!(row.done_bytes, total - u64::from(PIECE), "{row:?}");
    engine.pause(&[row.id]);
    wait_for(&engine, "paused after the check", 60, |r| {
        r.status == Status::Paused
    });
    std::thread::sleep(Duration::from_millis(500));
    drop(engine);

    // A file gone while it is paused: starting neither notices nor makes an empty one, and
    // resuming stops with an error.
    let gone = folder.join("page 200.bin");
    std::fs::remove_file(&gone).unwrap();
    let engine = start(&base);
    let row = wait_for(&engine, "paused once more", 60, |r| {
        r.status == Status::Paused && r.done_bytes > 0
    });
    assert!(!gone.exists());
    engine.resume(&[row.id]);
    let row = wait_for(&engine, "the missing-file error", 60, |r| {
        r.status == Status::Error
    });
    assert_eq!(row.error.as_deref(), Some("Files missing"), "{row:?}");
    drop(engine);
    let _ = std::fs::remove_dir_all(&base);
}

/// A power cut while downloading: the saved progress names the last pieces, but they never
/// reached the disk. Only those are looked at and fetched again.
#[test]
fn pieces_lost_in_a_power_cut_are_found() {
    let base: PathBuf =
        std::env::temp_dir().join(format!("membrane-start-power-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let folder = base.join("Moonforge pages");
    many_files(&folder);
    let total = u64::from(FILES * PIECE);
    let engine = start(&base);
    let row = seed_folder(&engine, &folder, base.join("Moonforge.torrent"));
    drop(engine);

    // Three of the last ten pieces hold zeros, in files that look as they were saved.
    for i in [291, 294, 297] {
        let file = folder.join(format!("page {i:03}.bin"));
        let at = std::fs::metadata(&file).unwrap().modified().unwrap();
        std::fs::write(&file, vec![0; PIECE as usize]).unwrap();
        let f = std::fs::File::options().write(true).open(&file).unwrap();
        f.set_modified(at).unwrap();
    }
    let saved = std::fs::read_dir(base.join("state"))
        .unwrap()
        .flatten()
        .chain(
            std::fs::read_dir(base.join("state/session"))
                .into_iter()
                .flatten()
                .flatten(),
        )
        .map(|e| e.path())
        .find(|p| p.ends_with(format!("{}.bitv", row.info_hash)))
        .expect("saved pieces");
    let mut older = std::fs::read(&saved).unwrap();
    for i in 290..300 {
        older[i / 8] &= !(0x80 >> (i % 8));
    }
    std::fs::write(saved.with_extension("older"), older).unwrap();

    let engine = start(&base);
    let row = wait_for(&engine, "checked", 60, |r| {
        r.status != Status::Checking && r.status != Status::Queued && r.total_bytes > 0
    });
    assert_eq!(row.done_bytes, total - 3 * u64::from(PIECE), "{row:?}");
    drop(engine);
    let _ = std::fs::remove_dir_all(&base);
}
