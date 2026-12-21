//! Membrane never stands in the way of other programs using a torrent's files: while
//! seeding they can open them, while paused nothing holds them at all, and a file
//! deleted behind the torrent's back stops it with an error instead of being protected.

use std::{
    path::{Path, PathBuf},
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

/// How 7-Zip and many other programs open a file: read-only, letting others only
/// read. Windows refuses it while anyone holds the file open for writing.
fn open_like_an_archiver(path: &Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(0x1); // FILE_SHARE_READ
    }
    o.open(path)
}

/// Open the file allowing nobody else in at all. Windows refuses it while any other
/// handle to the file is open.
fn open_exclusively(path: &Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(0);
    }
    o.open(path)
}

#[test]
fn files_stay_free_for_other_programs() {
    let base: PathBuf =
        std::env::temp_dir().join(format!("membrane-file-access-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let folder = base.join("Starfall");
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("Moonforge.7z");
    let data: Vec<u8> = (0..700_000u32)
        .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
        .collect();
    std::fs::write(&file, &data).unwrap();

    let mut opts = EngineOptions::new(base.join("downloads"));
    opts.enable_dht = false;
    opts.upnp = false;
    opts.enable_pex = false;
    opts.enable_lsd = false;
    let engine = Engine::start(opts).unwrap();

    let (tx, rx) = mpsc::channel();
    let _task = engine.create_torrent(
        CreateRequest {
            version: membrane_core::TorrentVersion::Hybrid,
            path: folder.clone(),
            trackers: vec![],
            web_seeds: Vec::new(),
            private: false,
            comment: None,
            piece_length: Some(64 * 1024),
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

    // Seeding: another program can open the file next to us.
    let row = wait_for(&engine, "seeding", 60, |r| r.status == Status::Seeding);
    drop(open_like_an_archiver(&file).expect("opening a seeding file like 7-Zip does"));

    // Paused: nothing of ours holds the file.
    engine.pause(&[row.id]);
    wait_for(&engine, "paused", 30, |r| {
        r.id == row.id && r.status == Status::Paused
    });
    drop(open_exclusively(&file).expect("opening a paused torrent's file exclusively"));

    // Deleted behind its back: resuming stops with an error, and the file isn't recreated.
    std::fs::remove_file(&file).unwrap();
    engine.resume(&[row.id]);
    let row = wait_for(&engine, "the missing-file error", 40, |r| {
        r.id == row.id && r.status == Status::Error
    });
    assert_eq!(row.error.as_deref(), Some("Files missing"), "{row:?}");
    assert!(!file.exists(), "the deleted file came back");

    drop(engine);
    let _ = std::fs::remove_dir_all(&base);
}
