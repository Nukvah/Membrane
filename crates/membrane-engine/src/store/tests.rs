use std::collections::HashMap;

use super::*;
use crate::webseed::{WebSeed, WebSeedKind};

fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "membrane-torrent-store-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// A tiny valid .torrent file: one 1-byte file, "Starfall.bin".
fn torrent_bytes() -> bytes::Bytes {
    let mut b =
        b"d4:infod6:lengthi1e4:name12:Starfall.bin12:piece lengthi16384e6:pieces20:".to_vec();
    b.extend_from_slice(&[0u8; 20]);
    b.extend_from_slice(b"ee");
    b.into()
}

fn hash(n: u8) -> Id20 {
    Id20::new([n; 20])
}

fn saved(id: usize, n: u8) -> SavedTorrent {
    SavedTorrent {
        id,
        info_hash: hash(n),
        torrent_bytes: torrent_bytes(),
        trackers: vec!["udp://tracker.example.org:6969/announce".into()],
        web_seeds: Some(vec![
            WebSeed::parse("https://mirror.example/Moonforge/", WebSeedKind::Files).unwrap(),
            WebSeed::parse("http://seed.example/seed.php", WebSeedKind::Pieces).unwrap(),
        ]),
        output_folder: PathBuf::from("downloads").join("Moonforge"),
        only_files: Some(vec![0, 2]),
        paused: true,
        sequential: true,
        high_priority: vec![2, 0],
        max_priority: vec![1],
        renamed: HashMap::from([(2, PathBuf::from("extras").join("Mirelle.txt"))]),
        reused: HashMap::from([(1, "Starfall Atlas".to_owned())]),
    }
}

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn what_is_saved_comes_back_after_a_restart() {
    let dir = folder("round-trip");
    rt().block_on(async {
        let s = TorrentStore::open(&dir).unwrap();
        s.store(saved(0, 1)).await.unwrap();
        let mut second = saved(1, 2);
        second.paused = false;
        second.only_files = None;
        second.renamed.clear();
        // Every web seed removed is not the same as none saved.
        second.web_seeds = Some(vec![]);
        s.store(second.clone()).await.unwrap();
        // A change after it was added.
        second.sequential = false;
        second.high_priority.clear();
        s.update(second.clone()).await.unwrap();

        let back = TorrentStore::open(&dir).unwrap().load_all().await;
        assert_eq!(back, vec![saved(0, 1), second]);
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_change_to_a_removed_torrent_does_not_bring_it_back() {
    let dir = folder("removed");
    rt().block_on(async {
        let s = TorrentStore::open(&dir).unwrap();
        s.store(saved(0, 1)).await.unwrap();
        s.delete(hash(1)).await.unwrap();
        s.update(saved(0, 1)).await.unwrap();
        assert!(
            TorrentStore::open(&dir)
                .unwrap()
                .load_all()
                .await
                .is_empty()
        );
        assert!(
            !dir.join(format!("{:?}.torrent", hash(1))).exists(),
            "its .torrent file is gone"
        );
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn new_ids_follow_the_saved_ones() {
    let dir = folder("ids");
    rt().block_on(async {
        let s = TorrentStore::open(&dir).unwrap();
        s.store(saved(4, 1)).await.unwrap();
        let s = TorrentStore::open(&dir).unwrap();
        assert_eq!(s.next_id().await.unwrap(), 5);
        assert_eq!(s.next_id().await.unwrap(), 6, "never the same id twice");
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_damaged_list_is_put_aside() {
    let dir = folder("damaged");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(LIST_FILE), b"{\"version\":1,\"torr").unwrap();
    rt().block_on(async {
        let s = TorrentStore::open(&dir).unwrap();
        assert!(s.load_all().await.is_empty());
    });
    assert_eq!(
        std::fs::read(dir.join("torrents.json.damaged")).unwrap(),
        b"{\"version\":1,\"torr"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_damaged_list_loses_only_what_is_damaged() {
    let dir = folder("part-damaged");
    let file = dir.join(LIST_FILE);
    let ids = || {
        rt().block_on(async {
            let s = TorrentStore::open(&dir).unwrap();
            s.saved().await
        })
    };
    rt().block_on(async {
        let s = TorrentStore::open(&dir).unwrap();
        s.store(saved(0, 1)).await.unwrap();
        s.store(saved(1, 2)).await.unwrap();
    });
    assert_eq!(ids(), [hash(1), hash(2)]);

    // Cut off, or full of zeros after a power cut: the list of the last start is used.
    let whole = std::fs::read(&file).unwrap();
    for damaged in [whole[..whole.len() / 2].to_vec(), vec![0; whole.len()]] {
        std::fs::write(&file, &damaged).unwrap();
        assert_eq!(ids(), [hash(1), hash(2)]);
        assert_eq!(
            std::fs::read(dir.join("torrents.json.damaged")).unwrap(),
            damaged
        );
        assert_eq!(ids(), [hash(1), hash(2)], "saved again");
    }

    // One torrent that doesn't read costs only that one.
    let text = String::from_utf8(whole).unwrap();
    std::fs::write(&file, text.replacen("\"id\": 0", "\"id\": \"zero\"", 1)).unwrap();
    assert_eq!(ids(), [hash(2)]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_change_that_could_not_be_written_is_written_later() {
    let dir = folder("full-disk");
    rt().block_on(async {
        let s = TorrentStore::open(&dir).unwrap();
        s.store(saved(0, 1)).await.unwrap();
        // A folder where the temporary file goes: every write of the list fails.
        let tmp = dir.join(format!("{LIST_FILE}.tmp"));
        std::fs::create_dir(&tmp).unwrap();
        let mut changed = saved(0, 1);
        changed.paused = false;
        s.update(changed.clone()).await.unwrap_err();
        s.store(saved(1, 2)).await.unwrap_err();
        std::fs::remove_dir(&tmp).unwrap();
        s.finish().await.unwrap();
        // The change is there; the torrent whose adding failed isn't.
        let s = TorrentStore::open(&dir).unwrap();
        assert_eq!(s.saved().await, [hash(1)]);
        assert!(!s.load(hash(1)).await.unwrap().paused);
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_damaged_torrent_file_comes_back_from_its_info_hash() {
    let dir = folder("damaged-torrent");
    rt().block_on(async {
        let s = TorrentStore::open(&dir).unwrap();
        s.store(saved(0, 1)).await.unwrap();
        std::fs::write(dir.join(format!("{:?}.torrent", hash(1))), b"d4:info").unwrap();
        let back = TorrentStore::open(&dir).unwrap().load_all().await;
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].renamed, saved(0, 1).renamed, "the rest is kept");
        let from = back[0].clone().into_add().0;
        assert!(matches!(from, crate::session::AddFrom::Link(_)));
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_older_session_is_moved_over() {
    let dir = folder("migrate");
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (hash(0xab).as_string(), hash(0xcd).as_string());
    std::fs::write(
        dir.join("session.json"),
        format!(
            r#"{{"torrents":{{
                "3":{{"info_hash":"{a}","trackers":["http://tracker.example.org/announce"],
                      "output_folder":"downloads/Starfall","only_files":[1],"is_paused":true}},
                "7":{{"info_hash":"{b}","trackers":[],"output_folder":"downloads","only_files":null,
                      "is_paused":false}}
            }}}}"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("renames.txt"),
        format!("{a}\t1\tdisc 2/Moonforge.flac\n"),
    )
    .unwrap();
    std::fs::write(dir.join("priorities.txt"), format!("{a} 1,0\n")).unwrap();
    std::fs::write(dir.join("sequential.txt"), format!("{b}\n")).unwrap();
    std::fs::write(dir.join(format!("{}.torrent", a)), torrent_bytes()).unwrap();

    rt().block_on(async {
        let s = TorrentStore::open(&dir).unwrap();
        let all = s.load_all().await;
        assert_eq!(
            all,
            vec![
                SavedTorrent {
                    id: 3,
                    info_hash: hash(0xab),
                    torrent_bytes: torrent_bytes(),
                    trackers: vec!["http://tracker.example.org/announce".into()],
                    web_seeds: None,
                    output_folder: "downloads/Starfall".into(),
                    only_files: Some(vec![1]),
                    paused: true,
                    sequential: false,
                    high_priority: vec![1, 0],
                    max_priority: vec![],
                    renamed: HashMap::from([(1, PathBuf::from("disc 2").join("Moonforge.flac"))]),
                    reused: HashMap::new(),
                },
                SavedTorrent {
                    id: 7,
                    info_hash: hash(0xcd),
                    // Its .torrent file was never written: back from its info hash.
                    torrent_bytes: Default::default(),
                    trackers: vec![],
                    web_seeds: None,
                    output_folder: "downloads".into(),
                    only_files: None,
                    paused: false,
                    sequential: true,
                    high_priority: vec![],
                    max_priority: vec![],
                    renamed: HashMap::new(),
                    reused: HashMap::new(),
                },
            ]
        );
        assert_eq!(s.next_id().await.unwrap(), 8);
    });
    for old in [
        "session.json",
        "renames.txt",
        "priorities.txt",
        "sequential.txt",
    ] {
        assert!(!dir.join(old).exists(), "{old} is deleted once moved over");
    }
    assert!(dir.join(LIST_FILE).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_damaged_older_session_is_put_aside() {
    let dir = folder("migrate-damaged");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("session.json"), b"{\"torrents\":{\"0\":{\"info").unwrap();
    rt().block_on(async {
        assert!(
            TorrentStore::open(&dir)
                .unwrap()
                .load_all()
                .await
                .is_empty()
        );
    });
    assert!(dir.join("session.json.damaged").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_restored_torrent_is_not_written_again() {
    let dir = folder("restore-no-write");
    rt().block_on(async {
        let s = TorrentStore::open(&dir).unwrap();
        s.store(saved(0, 1)).await.unwrap();
        drop(s);
        let list = dir.join(LIST_FILE);
        let file = dir.join(format!("{:?}.torrent", hash(1)));
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        for f in [&list, &file] {
            std::fs::File::options()
                .write(true)
                .open(f)
                .unwrap()
                .set_modified(old)
                .unwrap();
        }

        let s = TorrentStore::open(&dir).unwrap();
        for t in s.load_all().await {
            s.store(t).await.unwrap();
        }
        for f in [&list, &file] {
            assert_eq!(
                std::fs::metadata(f).unwrap().modified().unwrap(),
                old,
                "{f:?} was written"
            );
        }

        // A real change is still saved.
        let mut changed = saved(0, 1);
        changed.paused = false;
        s.store(changed).await.unwrap();
        assert_ne!(std::fs::metadata(&list).unwrap().modified().unwrap(), old);
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// A big .torrent file comes back mapped from disk: removing the torrent still deletes the
/// file while the mapping lives, and adding it again writes a new one (on Windows a mapped
/// file can't be deleted unless it was opened for that).
#[test]
fn a_mapped_torrent_file_can_be_removed_and_added_again() {
    let dir = folder("mapped");
    // 4,000 pieces: 80 KB of hashes, over the size that gets mapped.
    let mut big =
        b"d4:infod6:lengthi65536000e4:name12:Starfall.bin12:piece lengthi16384e6:pieces80000:"
            .to_vec();
    big.extend((0..80_000u32).map(|i| i as u8));
    big.extend_from_slice(b"ee");
    let big = bytes::Bytes::from(big);
    rt().block_on(async {
        let s = TorrentStore::open(&dir).unwrap();
        s.store(SavedTorrent {
            torrent_bytes: big.clone(),
            ..saved(1, 1)
        })
        .await
        .unwrap();
        drop(s);
        let s = TorrentStore::open(&dir).unwrap();
        let back = s.load_all().await;
        assert_eq!(back[0].torrent_bytes, big);
        let mapped = back[0].torrent_bytes.clone();
        s.delete(hash(1)).await.unwrap();
        assert!(!s.torrent_file(&hash(1)).exists(), "deleted while mapped");
        s.store(SavedTorrent {
            torrent_bytes: big.clone(),
            ..saved(2, 1)
        })
        .await
        .unwrap();
        assert_eq!(std::fs::read(s.torrent_file(&hash(1))).unwrap(), big);
        // Written over while mapped (a new file renamed over it), with different bytes.
        let remapped = TorrentStore::open(&dir).unwrap().load_all().await[0]
            .torrent_bytes
            .clone();
        let mut other = big.to_vec();
        other[100] ^= 0xff;
        s.store(SavedTorrent {
            torrent_bytes: other.clone().into(),
            ..saved(2, 1)
        })
        .await
        .unwrap();
        assert_eq!(std::fs::read(s.torrent_file(&hash(1))).unwrap(), other);
        // The old mappings still read what they read.
        assert_eq!(mapped, big);
        assert_eq!(remapped, big);
    });
    let _ = std::fs::remove_dir_all(&dir);
}
