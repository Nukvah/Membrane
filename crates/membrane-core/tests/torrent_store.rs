//! Membrane's torrent store through the engine: everything set on a torrent
//! comes back after a restart from the one `torrents.json`, removing a torrent forgets it
//! all, and an older state folder is moved over.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicU64, mpsc},
    time::{Duration, Instant},
};

use membrane_core::{
    AddRequest, CreateRequest, Engine, EngineOptions, Priority, Source, Status, Want,
};

fn base(name: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!(
        "membrane-torrent-store-{name}-{}",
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

/// A folder of three made-up files, made into a torrent and seeded from where it is.
fn seed_album(e: &Engine, base: &Path) -> PathBuf {
    let album = base.join("Moonforge");
    std::fs::create_dir_all(album.join("disc 2")).unwrap();
    std::fs::write(album.join("01 Starfall.flac"), vec![1u8; 100_000]).unwrap();
    std::fs::write(album.join("cover.png"), vec![2u8; 20_000]).unwrap();
    std::fs::write(
        album.join("disc 2").join("02 Mirelle.flac"),
        vec![3u8; 80_000],
    )
    .unwrap();
    let torrent = base.join("Moonforge.torrent");
    let (tx, rx) = mpsc::channel();
    let _task = e.create_torrent(
        CreateRequest {
            version: membrane_core::TorrentVersion::V1,
            path: album.clone(),
            trackers: vec![],
            web_seeds: Vec::new(),
            private: false,
            comment: None,
            piece_length: Some(16 * 1024),
            name: None,
            save_to: torrent.clone(),
            seed: true,
        },
        Arc::new(AtomicU64::new(0)),
        move |r| {
            let _ = tx.send(r.map_err(|e| format!("{e:#}")));
        },
    );
    rx.recv_timeout(Duration::from_secs(60)).unwrap().unwrap();
    torrent
}

/// The one torrent in the list, once it's past its check.
fn the_torrent(e: &Engine) -> usize {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(Instant::now() < end, "no torrent: {:?}", e.snapshot());
        if let Some(r) = e
            .snapshot()
            .into_iter()
            .find(|r| !r.pending && r.status != Status::Checking)
        {
            return r.id;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// (path, priority) of each file, by index.
fn files(e: &Engine, id: usize) -> Vec<(String, Priority)> {
    let d = e
        .detail(
            id,
            Want {
                files: true,
                file_paths: true,
                ..Default::default()
            },
        )
        .unwrap();
    let mut f: Vec<_> = d
        .files
        .iter()
        .enumerate()
        .map(|(k, f)| {
            let path: Vec<_> = d.paths.get(k).collect();
            (f.index, path.join("/"), f.priority)
        })
        .collect();
    f.sort_by_key(|(i, ..)| *i);
    f.into_iter().map(|(_, p, pr)| (p, pr)).collect()
}

#[test]
fn what_is_set_on_a_torrent_survives_a_restart() {
    let base = base("restart");
    let e = engine(&base);
    seed_album(&e, &base);
    let id = the_torrent(&e);
    let before = files(&e, id);
    let names: Vec<&str> = before.iter().map(|(p, _)| p.as_str()).collect();
    let starfall = names
        .iter()
        .position(|p| p.ends_with("01 Starfall.flac"))
        .unwrap();
    let cover = names.iter().position(|p| p.ends_with("cover.png")).unwrap();
    let mirelle = names
        .iter()
        .position(|p| p.ends_with("02 Mirelle.flac"))
        .unwrap();

    e.set_priority(id, &[mirelle], Priority::High);
    e.set_priority(id, &[cover], Priority::Skip);
    e.set_priority(id, &[starfall], Priority::Max);
    e.set_sequential(id, true);
    // Right away: a skip made just before a rename must survive it.
    let (tx, rx) = mpsc::channel();
    e.rename_file(id, starfall, "01 Starfall (live).flac", move |r| {
        let _ = tx.send(r.map_err(|e| format!("{e:#}")));
    });
    rx.recv_timeout(Duration::from_secs(30)).unwrap().unwrap();
    assert_eq!(the_torrent(&e), id, "same place in the list");
    let set = files(&e, id);
    assert!(
        set[starfall].0.ends_with("01 Starfall (live).flac"),
        "{set:?}"
    );
    assert_eq!(set[mirelle].1, Priority::High, "{set:?}");
    assert_eq!(set[cover].1, Priority::Skip);
    assert_eq!(set[starfall].1, Priority::Max);
    let magnet = e
        .magnet_link(id, membrane_core::TorrentVersion::Hybrid)
        .unwrap();
    assert!(magnet.starts_with("magnet:?xt=urn:btih:"), "{magnet}");
    // A tracker and a web seed added by hand: the .torrent file names neither, so they come
    // back from the saved list, not from the file.
    e.add_tracker(id, "http://127.0.0.1:9/announce", true);
    e.add_web_seed(id, "https://mirror.example/Moonforge/", true);
    e.add_web_seed(id, "https://old.example/Moonforge/", true);
    std::thread::sleep(Duration::from_millis(300));
    e.remove_web_seed(id, "https://old.example/Moonforge/");
    // The saves run on the engine's threads.
    std::thread::sleep(Duration::from_millis(500));
    drop(e);

    let e = engine(&base);
    let id = the_torrent(&e);
    assert_eq!(
        files(&e, id),
        set,
        "priorities and the renamed file come back"
    );
    assert!(e.sequential(id), "download in order comes back");
    let d = e
        .detail(
            id,
            Want {
                trackers: true,
                ..Default::default()
            },
        )
        .unwrap();
    let urls: Vec<&str> = d.trackers.iter().map(|t| t.url.as_str()).collect();
    assert_eq!(
        urls,
        ["http://127.0.0.1:9/announce"],
        "the added tracker comes back"
    );
    let seeds: Vec<&str> = d.web_seeds.iter().map(|w| w.url.as_str()).collect();
    assert_eq!(
        seeds,
        ["https://mirror.example/Moonforge/"],
        "the added web seed comes back, the removed one doesn't"
    );
    for old in [
        "session.json",
        "renames.txt",
        "priorities.txt",
        "sequential.txt",
    ] {
        assert!(
            !base.join("state").join(old).exists(),
            "{old} is written again"
        );
    }

    // Removed, it is forgotten: nothing of it in the list.
    e.remove(&[id], false);
    std::thread::sleep(Duration::from_millis(500));
    drop(e);
    let e = engine(&base);
    std::thread::sleep(Duration::from_millis(300));
    assert!(e.snapshot().is_empty(), "{:?}", e.snapshot());
    let list = std::fs::read_to_string(base.join("state/torrents.json")).unwrap();
    assert!(!list.contains("Moonforge"), "{list}");
    drop(e);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn an_older_state_folder_is_moved_over() {
    let base = base("older");
    // Make the torrent and its .torrent file with a throwaway engine and no state folder.
    let torrent = {
        let mut opts = EngineOptions::new(base.join("scratch"));
        opts.enable_dht = false;
        opts.upnp = false;
        opts.enable_pex = false;
        opts.enable_lsd = false;
        let e = Engine::start(opts).unwrap();
        let t = seed_album(&e, &base);
        let id = the_torrent(&e);
        let hash = e
            .snapshot()
            .into_iter()
            .find(|r| r.id == id)
            .unwrap()
            .info_hash;
        drop(e);
        (t, hash)
    };
    let (torrent, hash) = torrent;
    let state = base.join("state");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::copy(&torrent, state.join(format!("{hash}.torrent"))).unwrap();
    // What an older Membrane left: librqbit's session.json and Membrane's three files.
    let folder = base.to_str().unwrap().replace('\\', "\\\\");
    std::fs::write(
        state.join("session.json"),
        format!(
            r#"{{"torrents":{{"5":{{"info_hash":"{hash}","trackers":[],"output_folder":"{folder}","only_files":null,"is_paused":true}}}}}}"#
        ),
    )
    .unwrap();
    std::fs::write(state.join("priorities.txt"), format!("{hash} 2\n")).unwrap();
    std::fs::write(state.join("sequential.txt"), format!("{hash}\n")).unwrap();

    let e = engine(&base);
    let id = the_torrent(&e);
    assert_eq!(id, 5, "same place in the list");
    let f = files(&e, id);
    assert_eq!(f[2].1, Priority::High, "{f:?}");
    assert!(e.sequential(id));
    assert!(state.join("torrents.json").exists());
    assert!(!state.join("session.json").exists());
    drop(e);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn priorities_picked_when_adding_are_kept() {
    let base = base("add-priorities");
    // Make the .torrent file with a throwaway engine and no state folder.
    let torrent = {
        let mut opts = EngineOptions::new(base.join("scratch"));
        opts.enable_dht = false;
        opts.upnp = false;
        opts.enable_pex = false;
        opts.enable_lsd = false;
        let e = Engine::start(opts).unwrap();
        let t = seed_album(&e, &base);
        drop(e);
        t
    };

    let e = engine(&base);
    e.add_with(AddRequest {
        only_files: Some(vec![0, 1]),
        high_files: vec![0],
        max_files: vec![1],
        paused: true,
        ..AddRequest::new(Source::parse(torrent.to_str().unwrap()).unwrap())
    });
    let id = the_torrent(&e);
    let picked: Vec<Priority> = files(&e, id).into_iter().map(|(_, p)| p).collect();
    assert_eq!(picked, [Priority::High, Priority::Max, Priority::Skip]);
    std::thread::sleep(Duration::from_millis(500));
    drop(e);

    let e = engine(&base);
    let id = the_torrent(&e);
    let after: Vec<Priority> = files(&e, id).into_iter().map(|(_, p)| p).collect();
    assert_eq!(after, picked, "the priorities come back after a restart");
    drop(e);
    let _ = std::fs::remove_dir_all(&base);
}
