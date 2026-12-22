//! A BitTorrent v2-only torrent (BEP 52) between two Membranes: the seed checks what is on
//! disk by Merkle tree, the other downloads it, checking each piece against its file's piece
//! layer. A copy of the torrent without its piece layers gets them from the seed first.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use membrane_engine::bencode::{Value, encode};
use membrane_engine::meta::{merkle, sha256::sha256};
use membrane_engine::net::{ListenerMode, ListenerOptions};
use membrane_engine::session::{AddFrom, AddOptions, Parts, Session, SessionOptions};
use membrane_engine::torrent::TorrentHandle;

const PIECE: u32 = 32 * 1024;
const BLOCK: usize = 16 * 1024;

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

fn base(name: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("membrane-v2-{name}-{}", std::process::id()));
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

/// A file's piece layer (empty if it fits in one piece) and Merkle root.
fn tree(data: &[u8]) -> (Vec<u8>, [u8; 32]) {
    let leaves: Vec<u8> = data.chunks(BLOCK).flat_map(sha256).collect();
    if data.len() <= PIECE as usize {
        return (Vec::new(), merkle::root_of_layer(&leaves, [0; 32]));
    }
    let per_piece = PIECE as usize / BLOCK * 32;
    let layer: Vec<u8> = leaves
        .chunks(per_piece)
        .flat_map(|p| {
            let mut p = p.to_vec();
            p.resize(per_piece, 0);
            merkle::root_of_layer(&p, [0; 32])
        })
        .collect();
    let root = merkle::root_of_piece_layer(&layer, PIECE);
    (layer, root)
}

/// A v2-only .torrent of a folder `name` holding `files` (top-level names, in sorted order).
fn v2_torrent(name: &str, files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    v2_torrent_with(name, files, true)
}

fn v2_torrent_with(name: &str, files: &[(&str, Vec<u8>)], with_layers: bool) -> Vec<u8> {
    let trees: Vec<_> = files.iter().map(|(_, d)| tree(d)).collect();
    let file_tree = Value::Dict(
        files
            .iter()
            .zip(&trees)
            .map(|((n, d), (_, root))| {
                let leaf = Value::Dict(vec![
                    (&b"length"[..], Value::Int(d.len() as i64)),
                    (b"pieces root", Value::Bytes(root)),
                ]);
                (n.as_bytes(), Value::Dict(vec![(&b""[..], leaf)]))
            })
            .collect(),
    );
    let layers = Value::Dict(
        trees
            .iter()
            .filter(|(l, _)| !l.is_empty())
            .map(|(l, r)| (&r[..], Value::Bytes(l)))
            .collect(),
    );
    let info = Value::Dict(vec![
        (b"name", Value::Bytes(name.as_bytes())),
        (b"piece length", Value::Int(PIECE as i64)),
        (b"meta version", Value::Int(2)),
        (b"file tree", file_tree),
    ]);
    let mut top = vec![(&b"info"[..], info)];
    if with_layers {
        top.push((b"piece layers", layers));
    }
    encode(&Value::Dict(top))
}

/// A port the system has free right now. A port worked out from the process id can land in
/// a range Windows reserves (Hyper-V), where binding fails with "access forbidden".
/// A port to listen on that nothing else takes meanwhile: from below the range the system
/// gives outgoing connections (32768 and up on Linux, 49152 on Windows), where another
/// test's connection could get it first, and never the same one twice.
fn free_port() -> u16 {
    use std::sync::atomic::{AtomicU16, Ordering};
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let first = 20_000 + (std::process::id() % 10_000) as u16;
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

async fn add(
    s: &Arc<Session>,
    bytes: &[u8],
    folder: &Path,
    peers: Vec<SocketAddr>,
) -> TorrentHandle {
    s.add(
        AddFrom::File(bytes.to_vec().into()),
        AddOptions {
            overwrite: true,
            folder: Some(folder.to_path_buf()),
            peers,
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .torrent()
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
fn a_v2_only_torrent_downloads_between_two_membranes() {
    let base = base("swarm");
    // A file of several pieces with a short last one, a file of exactly one piece, a file
    // shorter than a block, and one a bit over a piece.
    let files = [
        ("Mirelle.png", noise(PIECE as usize, 2)),
        ("Moonforge.txt", noise(700, 3)),
        ("Starfall.mkv", noise(5 * PIECE as usize + 5000, 1)),
        ("Tidewater.bin", noise(PIECE as usize + 1, 4)),
    ];
    let torrent = v2_torrent("Starfall", &files);
    let seed_dir = base.join("seed");
    std::fs::create_dir_all(&seed_dir).unwrap();
    for (n, d) in &files {
        std::fs::write(seed_dir.join(n), d).unwrap();
    }
    let port = free_port();
    let rt = runtime();
    rt.block_on(async {
        let seeder = session(&base.join("a"), Some(port)).await;
        let seeding = add(&seeder, &torrent, &seed_dir, Vec::new()).await;
        // The check over what is on disk passes by Merkle tree alone: there are no SHA-1s.
        until_finished(&seeding, "the seed's check", 20).await;

        let leecher = session(&base.join("b"), None).await;
        let down = base.join("down");
        let getting = add(
            &leecher,
            &torrent,
            &down,
            vec![SocketAddr::from(([127, 0, 0, 1], port))],
        )
        .await;
        until_finished(&getting, "the download", 60).await;
        for (n, d) in &files {
            let got = std::fs::read(down.join(n)).unwrap();
            assert!(got == *d, "{n} differs");
        }
        assert_eq!(seeding.info_hash(), getting.info_hash());
    });
}

#[test]
fn a_changed_byte_fails_the_check_and_is_downloaded_again() {
    let base = base("changed");
    let files = [
        ("Atlas.bin", noise(3 * PIECE as usize + 100, 7)),
        ("Note.txt", noise(300, 8)),
    ];
    let torrent = v2_torrent("Atlas", &files);
    let seed_dir = base.join("seed");
    std::fs::create_dir_all(&seed_dir).unwrap();
    for (n, d) in &files {
        std::fs::write(seed_dir.join(n), d).unwrap();
    }
    // The other side has it all but one changed byte in the second piece.
    let down = base.join("down");
    std::fs::create_dir_all(&down).unwrap();
    let mut bad = files[0].1.clone();
    bad[PIECE as usize + 10] ^= 0xff;
    std::fs::write(down.join("Atlas.bin"), &bad).unwrap();
    std::fs::write(down.join("Note.txt"), &files[1].1).unwrap();

    let port = free_port();
    let rt = runtime();
    rt.block_on(async {
        let seeder = session(&base.join("a"), Some(port)).await;
        let seeding = add(&seeder, &torrent, &seed_dir, Vec::new()).await;
        until_finished(&seeding, "the seed's check", 20).await;

        let leecher = session(&base.join("b"), None).await;
        let getting = add(
            &leecher,
            &torrent,
            &down,
            vec![SocketAddr::from(([127, 0, 0, 1], port))],
        )
        .await;
        until_finished(&getting, "the repair", 60).await;
        let got = std::fs::read(down.join("Atlas.bin")).unwrap();
        assert!(got == files[0].1, "the changed piece wasn't fetched again");
        // Only the bad piece came over the wire.
        assert!(seeding.stats().uploaded_bytes <= PIECE as u64 * 2);
    });
}

#[test]
fn piece_layers_come_from_the_seed_when_the_torrent_has_none() {
    let base = base("layers");
    // 600 pieces: the layer comes in two ranges of 512 hashes, each with its proof.
    let files = [
        ("Atlas.bin", noise(600 * PIECE as usize - 77, 11)),
        ("Mirelle.png", noise(2 * PIECE as usize + 9, 12)),
        ("Note.txt", noise(300, 13)),
    ];
    let torrent = v2_torrent("Atlas", &files);
    let bare = v2_torrent_with("Atlas", &files, false);
    let seed_dir = base.join("seed");
    std::fs::create_dir_all(&seed_dir).unwrap();
    for (n, d) in &files {
        std::fs::write(seed_dir.join(n), d).unwrap();
    }
    let port = free_port();
    let rt = runtime();
    rt.block_on(async {
        let seeder = session(&base.join("a"), Some(port)).await;
        let seeding = add(&seeder, &torrent, &seed_dir, Vec::new()).await;
        until_finished(&seeding, "the seed's check", 30).await;

        let leecher = session(&base.join("b"), None).await;
        let down = base.join("down");
        let getting = add(
            &leecher,
            &bare,
            &down,
            vec![SocketAddr::from(([127, 0, 0, 1], port))],
        )
        .await;
        until_finished(&getting, "the download", 120).await;
        for (n, d) in &files {
            let got = std::fs::read(down.join(n)).unwrap();
            assert!(got == *d, "{n} differs");
        }
        // The torrent kept is the whole one, layers and all.
        let kept = getting.with_metadata(|m| m.torrent_bytes.clone()).unwrap();
        assert_eq!(&kept[..], &torrent[..]);
    });
}

#[test]
fn a_v2_magnet_link_gets_the_metadata_then_the_piece_layers() {
    let base = base("magnet");
    let files = [
        ("Atlas.bin", noise(40 * PIECE as usize + 123, 21)),
        ("Note.txt", noise(300, 22)),
    ];
    let torrent = v2_torrent("Atlas", &files);
    let v2 = membrane_engine::meta::torrent_from_bytes(&torrent.clone().into())
        .unwrap()
        .info
        .info_hash_v2()
        .unwrap();
    let seed_dir = base.join("seed");
    std::fs::create_dir_all(&seed_dir).unwrap();
    for (n, d) in &files {
        std::fs::write(seed_dir.join(n), d).unwrap();
    }
    let port = free_port();
    let rt = runtime();
    rt.block_on(async {
        let seeder = session(&base.join("a"), Some(port)).await;
        let seeding = add(&seeder, &torrent, &seed_dir, Vec::new()).await;
        until_finished(&seeding, "the seed's check", 30).await;

        let leecher = session(&base.join("b"), None).await;
        let down = base.join("down");
        let getting = leecher
            .add(
                AddFrom::Link(format!(
                    "magnet:?xt=urn:btmh:1220{}&dn=Atlas",
                    v2.as_string()
                )),
                AddOptions {
                    folder: Some(down.clone()),
                    peers: vec![SocketAddr::from(([127, 0, 0, 1], port))],
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .torrent();
        until_finished(&getting, "the download", 60).await;
        for (n, d) in &files {
            let got = std::fs::read(down.join(n)).unwrap();
            assert!(got == *d, "{n} differs");
        }
        assert_eq!(getting.info_hash(), seeding.info_hash());
        // What is kept to restore it has the info dictionary and the piece layers.
        let kept = getting.with_metadata(|m| m.torrent_bytes.clone()).unwrap();
        let back = membrane_engine::meta::torrent_from_bytes(&kept).unwrap();
        assert_eq!(back.info.info_hash_v2(), Some(v2));
        assert_eq!(back.piece_layers.len(), 1);
    });
}

#[test]
fn a_hybrid_takes_peers_that_know_it_by_either_info_hash() {
    use membrane_engine::meta::{CreateTorrentOptions, TorrentVersion};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let base = base("hybrid-hashes");
    let folder = base.join("Atlas");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("Atlas.bin"), noise(3 * PIECE as usize + 5, 31)).unwrap();
    std::fs::write(folder.join("Note.txt"), noise(200, 32)).unwrap();
    let port = free_port();
    let rt = runtime();
    rt.block_on(async {
        let seeder = session(&base.join("a"), Some(port)).await;
        let (made, seeding) = seeder
            .create_and_seed(
                &folder,
                CreateTorrentOptions {
                    piece_length: Some(PIECE),
                    version: TorrentVersion::Hybrid,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        until_finished(&seeding, "the seed's check", 30).await;
        let info = &made.torrent.info;
        let v1 = info.info_hash();
        let v2 = info.info_hash_v2().unwrap().truncate();
        assert_eq!(seeding.info_hash(), v1);
        for asked in [v1, v2] {
            let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            let mut hs = vec![19u8];
            hs.extend_from_slice(b"BitTorrent protocol");
            hs.extend_from_slice(&[0, 0, 0, 0, 0, 0x10, 0, 0x14]);
            hs.extend_from_slice(&asked.0);
            hs.extend_from_slice(b"-ZZ0000-starfall0001");
            s.write_all(&hs).await.unwrap();
            let mut back = [0u8; 68];
            tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut back))
                .await
                .expect("no handshake back")
                .unwrap();
            assert_eq!(&back[28..48], &asked.0[..], "answered under another hash");
            assert_eq!(back[27] & 0x10, 0x10, "no v2 bit");
        }
    });
}

#[test]
fn a_hybrid_from_a_magnet_link_gets_its_piece_layers_while_it_runs() {
    use membrane_engine::meta::{CreateTorrentOptions, TorrentVersion};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let base = base("hybrid-magnet");
    let folder = base.join("Moonforge");
    std::fs::create_dir_all(&folder).unwrap();
    let data = noise(40 * PIECE as usize + 77, 41);
    std::fs::write(folder.join("Moonforge.bin"), &data).unwrap();
    std::fs::write(folder.join("Note.txt"), noise(300, 42)).unwrap();
    let (seed_port, leech_port) = (free_port(), free_port());
    let rt = runtime();
    rt.block_on(async {
        let seeder = session(&base.join("a"), Some(seed_port)).await;
        let (made, seeding) = seeder
            .create_and_seed(
                &folder,
                CreateTorrentOptions {
                    piece_length: Some(PIECE),
                    version: TorrentVersion::Hybrid,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        until_finished(&seeding, "the seed's check", 30).await;
        let info = &made.torrent.info;
        let v1 = info.info_hash();
        let root = *info
            .iter_file_details()
            .find_map(|f| f.pieces_root().filter(|_| f.len > PIECE as u64))
            .unwrap();

        // By its v1 hash alone: the metadata has no piece layers.
        let store = Arc::new(
            membrane_engine::store::TorrentStore::open(base.join("b").join("state")).unwrap(),
        );
        let leecher = Session::start(SessionOptions {
            dht: None,
            lsd: false,
            ipv4_only: true,
            store: Some(store.clone()),
            listen: Some(ListenerOptions {
                mode: ListenerMode::TcpOnly,
                listen_addr: ([127, 0, 0, 1], leech_port).into(),
                ipv4_only: true,
                ..Default::default()
            }),
            ..SessionOptions::new(
                base.join("b").join("downloads"),
                Parts::standard(membrane_core::Encryption::Allowed),
            )
        })
        .await
        .unwrap();
        let down = base.join("down");
        let getting = leecher
            .add(
                AddFrom::Link(format!(
                    "magnet:?xt=urn:btih:{}&dn=Moonforge",
                    v1.as_string()
                )),
                AddOptions {
                    folder: Some(down.clone()),
                    peers: vec![SocketAddr::from(([127, 0, 0, 1], seed_port))],
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .torrent();
        until_finished(&getting, "the download", 60).await;
        assert!(std::fs::read(down.join("Moonforge.bin")).unwrap() == data);
        let start = Instant::now();
        while !getting
            .with_metadata(|m| m.info.has_v2_piece_layers())
            .unwrap()
        {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "the piece layers never came"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // And keeps them, to have them when restored.
        let start = Instant::now();
        loop {
            use membrane_engine::store::SessionStore;
            let saved = store.load_all().await;
            let bytes = &saved[0].torrent_bytes;
            let back = membrane_engine::meta::torrent_from_bytes(bytes).unwrap();
            if back.piece_layers.len() == 1 {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "the saved .torrent file has no piece layers"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Now it answers a v2 peer's hash request for them.
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", leech_port))
            .await
            .unwrap();
        let mut hs = vec![19u8];
        hs.extend_from_slice(b"BitTorrent protocol");
        hs.extend_from_slice(&[0, 0, 0, 0, 0, 0x10, 0, 0x14]);
        hs.extend_from_slice(&v1.0);
        hs.extend_from_slice(b"-ZZ0000-mirelle00001");
        s.write_all(&hs).await.unwrap();
        let mut back = [0u8; 68];
        tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut back))
            .await
            .expect("no handshake back")
            .unwrap();
        // Hash request (21): the whole piece layer of 40 pieces (64 wide), base 1 (two
        // blocks a piece), uncles up to below the root.
        let mut q = vec![0, 0, 0, 49, 21];
        q.extend_from_slice(&root);
        for n in [1u32, 0, 64, 5] {
            q.extend_from_slice(&n.to_be_bytes());
        }
        s.write_all(&q).await.unwrap();
        let answer = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let mut len = [0u8; 4];
                s.read_exact(&mut len).await.unwrap();
                let mut msg = vec![0u8; u32::from_be_bytes(len) as usize];
                s.read_exact(&mut msg).await.unwrap();
                if matches!(msg.first(), Some(22 | 23)) {
                    return msg;
                }
            }
        })
        .await
        .expect("no answer to the hash request");
        assert_eq!(answer[0], 22, "the hash request was refused");
        // The request back, then 64 hashes (no uncles: the layer is the whole tree).
        assert_eq!(answer.len(), 1 + 48 + 64 * 32);
    });
}
