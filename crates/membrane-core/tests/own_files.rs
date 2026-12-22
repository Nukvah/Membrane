//! A torrent only touches its own files: removing one leaves files another torrent uses and
//! folders the user picked, and downloading never writes over a file that was there before.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicU64, mpsc},
    time::{Duration, Instant},
};

use membrane_core::{AddRequest, CreateRequest, Engine, EngineOptions, Source, Status, TorrentRow};

struct Base(PathBuf);

impl Base {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("membrane-own-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }

    fn engine(&self) -> Engine {
        let mut opts = EngineOptions::new(self.0.join("downloads"));
        opts.enable_dht = false;
        opts.upnp = false;
        opts.enable_pex = false;
        opts.enable_lsd = false;
        opts.state_dir = Some(self.0.join("state"));
        Engine::start(opts).unwrap()
    }
}

impl Drop for Base {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Makes a torrent of `path`; another piece length makes it another torrent.
fn make(e: &Engine, path: &Path, save_to: &Path, piece: u32, seed: bool) {
    let (tx, rx) = mpsc::channel();
    let _task = e.create_torrent(
        CreateRequest {
            version: membrane_core::TorrentVersion::Hybrid,
            path: path.to_owned(),
            trackers: vec![],
            web_seeds: Vec::new(),
            private: false,
            comment: None,
            piece_length: Some(piece),
            name: None,
            save_to: save_to.to_owned(),
            seed,
        },
        Arc::new(AtomicU64::new(0)),
        move |r| {
            let _ = tx.send(r.map_err(|e| format!("{e:#}")));
        },
    );
    rx.recv_timeout(Duration::from_secs(60)).unwrap().unwrap();
}

fn wait(e: &Engine, what: &str, ok: impl Fn(&[TorrentRow]) -> bool) -> Vec<TorrentRow> {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let rows: Vec<_> = e.snapshot().into_iter().filter(|r| !r.pending).collect();
        if ok(&rows) {
            return rows;
        }
        assert!(Instant::now() < end, "never {what}: {rows:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// What the engine says about a removal; it is said once the files are gone.
fn notice(e: &Engine) -> String {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(n) = e.take_notices().pop() {
            return n;
        }
        assert!(Instant::now() < end, "nothing said");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn gone(path: &Path) {
    let end = Instant::now() + Duration::from_secs(10);
    while path.exists() {
        assert!(Instant::now() < end, "still there: {path:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn add_file(e: &Engine, torrent: &Path, dir: &Path) {
    let mut req = AddRequest::new(Source::Bytes(std::fs::read(torrent).unwrap().into()));
    req.save_dir = Some(dir.to_owned());
    e.add_with(req);
}

#[test]
fn files_another_torrent_uses_are_kept() {
    let base = Base::new("shared");
    let folder = base.0.join("shared").join("Starfall");
    std::fs::create_dir_all(folder.join("maps")).unwrap();
    std::fs::write(folder.join("Starfall.mkv"), vec![5u8; 300_000]).unwrap();
    std::fs::write(folder.join("maps").join("a.txt"), vec![6u8; 3_000]).unwrap();
    let e = base.engine();
    make(&e, &folder, &base.0.join("one.torrent"), 16 * 1024, true);
    make(&e, &folder, &base.0.join("two.torrent"), 32 * 1024, true);
    let seeding = |r: &TorrentRow| r.status == Status::Seeding;
    let rows = wait(&e, "both seeding", |r| {
        r.len() == 2 && r.iter().all(seeding)
    });

    e.remove(&[rows[0].id], true);
    let said = notice(&e);
    assert!(said.contains("kept 2 files another torrent uses"), "{said}");
    assert!(folder.join("Starfall.mkv").exists());
    assert!(folder.join("maps").join("a.txt").exists());
    // The other one is whole.
    e.recheck(&[rows[1].id]);
    wait(&e, "one seeding", |r| r.len() == 1 && seeding(&r[0]));

    // The last one takes the files and its folder along, and not the folder around it.
    e.remove(&[rows[1].id], true);
    gone(&folder);
    assert!(base.0.join("shared").exists());
}

#[test]
fn nothing_comes_back_when_removed_during_a_check() {
    let base = Base::new("checking");
    let folder = base.0.join("shared").join("Starfall");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("Starfall.mkv"), vec![5u8; 30_000_000]).unwrap();
    std::fs::write(folder.join("a.txt"), vec![6u8; 3_000]).unwrap();
    let e = base.engine();
    make(&e, &folder, &base.0.join("one.torrent"), 16 * 1024, true);
    let rows = wait(&e, "seeding", |r| {
        r.iter().any(|r| r.status == Status::Seeding)
    });
    e.recheck(&[rows[0].id]);
    wait(&e, "checking", |r| r[0].status == Status::Checking);
    e.remove(&[rows[0].id], true);
    gone(&folder);
    std::thread::sleep(Duration::from_millis(500));
    assert!(!folder.exists(), "the check made the files again");
}

#[test]
fn a_folder_the_user_picked_stays() {
    let base = Base::new("picked");
    let dir = base.0.join("my iso files");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Moonforge.iso");
    std::fs::write(&file, vec![5u8; 300_000]).unwrap();
    let e = base.engine();
    make(&e, &file, &base.0.join("one.torrent"), 16 * 1024, true);
    let rows = wait(&e, "seeding", |r| {
        r.iter().any(|r| r.status == Status::Seeding)
    });
    e.remove(&[rows[0].id], true);
    gone(&file);
    std::thread::sleep(Duration::from_millis(300));
    assert!(dir.exists(), "the user's folder went too");
}

/// Adds a single-file torrent to a folder that has a file by that name holding `mine`.
fn different_file(name: &str, mine: Vec<u8>, rename: bool) {
    let base = Base::new(name);
    let made = base.0.join("Moonforge.iso");
    std::fs::write(&made, vec![5u8; 300_000]).unwrap();
    let torrent = base.0.join("one.torrent");
    let dir = base.0.join("library");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Moonforge.iso");
    std::fs::write(&file, &mine).unwrap();
    let untouched = || assert!(std::fs::read(&file).unwrap() == mine, "written over");

    let e = base.engine();
    make(&e, &made, &torrent, 16 * 1024, false);
    add_file(&e, &torrent, &dir);
    let stopped = |r: &[TorrentRow]| {
        r.iter()
            .any(|r| r.error.as_deref() == Some("A different file with its name is already there"))
    };
    let rows = wait(&e, "stopped", stopped);
    untouched();
    // Neither Resume, Check again nor the next start changes that.
    e.resume(&[rows[0].id]);
    std::thread::sleep(Duration::from_millis(500));
    wait(&e, "stopped again", stopped);
    e.recheck(&[rows[0].id]);
    std::thread::sleep(Duration::from_millis(500));
    wait(&e, "stopped after a check", stopped);
    untouched();
    drop(e);
    let e = base.engine();
    let rows = wait(&e, "stopped after a start", stopped);
    untouched();
    if rename {
        // Under another name the torrent has its own file, and the first one stays.
        let (tx, rx) = mpsc::channel();
        e.rename_file(rows[0].id, 0, "Mirelle.iso", move |r| tx.send(r).unwrap());
        rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        e.resume(&[rows[0].id]);
        wait(&e, "waiting for peers", |r| r[0].status == Status::Stalled);
        assert!(dir.join("Mirelle.iso").exists());
        e.remove(&[rows[0].id], true);
        gone(&dir.join("Mirelle.iso"));
    } else {
        e.remove(&[rows[0].id], true);
        let said = notice(&e);
        assert!(said.contains("didn't come from the torrent"), "{said}");
    }
    untouched();
}

#[test]
fn a_different_file_is_not_written_over() {
    std::thread::scope(|s| {
        s.spawn(|| different_file("smaller", vec![7u8; 200_000], false));
        s.spawn(|| different_file("same-size", vec![7u8; 300_000], true));
        s.spawn(|| different_file("bigger", vec![7u8; 400_000], false));
    });
}

#[test]
fn a_file_with_only_its_size_set_is_used() {
    let base = Base::new("empty");
    let made = base.0.join("Moonforge.iso");
    std::fs::write(&made, vec![5u8; 300_000]).unwrap();
    let dir = base.0.join("library");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Moonforge.iso"), vec![0u8; 300_000]).unwrap();
    let e = base.engine();
    let torrent = base.0.join("one.torrent");
    make(&e, &made, &torrent, 16 * 1024, false);
    add_file(&e, &torrent, &dir);
    wait(&e, "waiting for peers", |r| {
        r.iter().any(|r| r.status == Status::Stalled)
    });
}
