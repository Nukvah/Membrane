//! The fast extension (BEP 6), seen from a plain TCP client that
//! talks to a Membrane session byte by byte: "have all" or "have none" instead of the
//! bitfield, and a reject for a request while choked. Without the extension in the
//! client's handshake, the old messages and silence instead.

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use membrane_engine::net::{ListenerMode, ListenerOptions};
use membrane_engine::meta::CreateTorrentOptions;
use membrane_engine::session::{AddTorrent, AddTorrentOptions, Session, SessionOptions};
use membrane_engine::storage::StorageFactoryExt;

const SIZE: usize = 512 * 1024;
const FAST: u8 = 0x04;

const UNCHOKE: u8 = 1;
const INTERESTED: u8 = 2;
const HAVE: u8 = 4;
const BITFIELD: u8 = 5;
const REQUEST: u8 = 6;
const PIECE: u8 = 7;
const HAVE_ALL: u8 = 0x0e;
const HAVE_NONE: u8 = 0x0f;
const REJECT: u8 = 0x10;

/// A Membrane session on `port` with one torrent, complete (`seed`) or with nothing
/// downloaded. Returns the info hash.
/// A session with the torrent; a seeding one doesn't super-seed (those tests check the plain
/// seeding messages), except the one for super-seeding.
fn session(rt: &tokio::runtime::Runtime, base: &Path, port: u16, seed: bool) -> [u8; 20] {
    session_and_torrent(rt, base, port, seed, false).0
}

fn session_and_torrent(
    rt: &tokio::runtime::Runtime,
    base: &Path,
    port: u16,
    seed: bool,
    super_seed: bool,
) -> ([u8; 20], Arc<membrane_engine::torrent::Torrent>) {
    let seed_dir = base.join("seed");
    std::fs::create_dir_all(&seed_dir).unwrap();
    let file = seed_dir.join("Moonforge charts.bin");
    let data: Vec<u8> = (0..SIZE as u32)
        .map(|i| (i.wrapping_mul(2654435761) >> 9) as u8)
        .collect();
    std::fs::write(&file, &data).unwrap();
    rt.block_on(async {
        let folder = if seed {
            seed_dir.clone()
        } else {
            base.join("empty")
        };
        let session = Session::new_with_opts(
            folder.clone(),
            SessionOptions {
                dht: None,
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
                ipv4_only: true,
                no_super_seed: !super_seed,
                listen: Some(ListenerOptions {
                    mode: ListenerMode::TcpOnly,
                    listen_addr: ([127, 0, 0, 1], port).into(),
                    ipv4_only: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let (torrent, handle) = session
            .create_and_serve_torrent(
                &file,
                CreateTorrentOptions {
                    name: Some("Moonforge charts.bin"),
                    piece_length: Some(64 * 1024),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let info_hash = handle.info_hash().0;
        let mut handle = handle;
        if !seed {
            // The same torrent in a session that has none of it.
            session.delete(handle.id().into(), false).await.unwrap();
            handle = session
                .add_torrent(
                    AddTorrent::from_bytes(torrent.as_bytes().unwrap().to_vec()),
                    Some(AddTorrentOptions {
                        output_folder: Some(folder.to_str().unwrap().to_owned()),
                        overwrite: true,
                        ..Default::default()
                    }),
                )
                .await
                .unwrap()
                .into_handle()
                .unwrap();
        }
        std::mem::forget(session);
        (info_hash, handle)
    })
}

/// Connects and swaps handshakes. Returns the stream and whether the session offered the
/// fast extension.
fn connect(port: u16, info_hash: [u8; 20], fast: bool) -> (TcpStream, bool) {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let start = Instant::now();
    let mut s = loop {
        match TcpStream::connect_timeout(&addr, Duration::from_secs(2)) {
            Ok(s) => break s,
            Err(e) if start.elapsed() < Duration::from_secs(10) => {
                let _ = e;
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => panic!("can't connect: {e}"),
        }
    };
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut hs = Vec::with_capacity(68);
    hs.push(19);
    hs.extend_from_slice(b"BitTorrent protocol");
    hs.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, if fast { FAST } else { 0 }]);
    hs.extend_from_slice(&info_hash);
    hs.extend_from_slice(b"-ZZ1230-starfall0001");
    s.write_all(&hs).unwrap();
    let mut back = [0u8; 68];
    s.read_exact(&mut back).unwrap();
    assert_eq!(&back[28..48], &info_hash);
    (s, back[27] & FAST != 0)
}

/// The next message other than a keep-alive: (id, payload).
fn next(s: &mut TcpStream) -> std::io::Result<(u8, Vec<u8>)> {
    loop {
        let mut len = [0u8; 4];
        s.read_exact(&mut len)?;
        let len = u32::from_be_bytes(len) as usize;
        if len == 0 {
            continue;
        }
        let mut msg = vec![0u8; len];
        s.read_exact(&mut msg)?;
        return Ok((msg[0], msg[1..].to_vec()));
    }
}

fn send(s: &mut TcpStream, id: u8, payload: &[u8]) {
    let mut m = ((payload.len() + 1) as u32).to_be_bytes().to_vec();
    m.push(id);
    m.extend_from_slice(payload);
    s.write_all(&m).unwrap();
}

fn request(index: u32, begin: u32, len: u32) -> Vec<u8> {
    [index, begin, len]
        .iter()
        .flat_map(|v| v.to_be_bytes())
        .collect()
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

fn base(name: &str) -> std::path::PathBuf {
    let base = std::env::temp_dir().join(format!("membrane-fast-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    base
}

#[test]
fn a_seeder_says_have_all_and_rejects_requests_while_choked() {
    let base = base("seed");
    let rt = runtime();
    let info_hash = session(&rt, &base, 17501, true);

    let (mut s, offered) = connect(17501, info_hash, true);
    assert!(offered, "Membrane's handshake offers the fast extension");
    assert_eq!(next(&mut s).unwrap().0, HAVE_ALL, "first message");

    // Not interested, so still choked: the request gets a reject, not silence.
    let req = request(1, 16384, 16384);
    send(&mut s, REQUEST, &req);
    let (id, payload) = next(&mut s).unwrap();
    assert_eq!((id, payload), (REJECT, req));

    // Once unchoked, the block comes.
    send(&mut s, INTERESTED, &[]);
    loop {
        let (id, _) = next(&mut s).unwrap();
        if id == UNCHOKE {
            break;
        }
    }
    send(&mut s, REQUEST, &request(1, 16384, 16384));
    let (id, payload) = next(&mut s).unwrap();
    assert_eq!(id, PIECE);
    assert_eq!(payload.len(), 8 + 16384);

    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}

/// The only seed of a new torrent hides its pieces and offers one with a HAVE, which then
/// comes when asked for (super-seeding).
#[test]
fn a_new_torrents_only_seed_offers_one_piece_at_a_time() {
    let base = base("super");
    let rt = runtime();
    let info_hash = session_and_torrent(&rt, &base, 17505, true, true).0;

    let (mut s, offered) = connect(17505, info_hash, true);
    assert!(offered);
    assert_eq!(next(&mut s).unwrap().0, HAVE_NONE, "first message");
    send(&mut s, HAVE_NONE, &[]);
    let piece = loop {
        let (id, payload) = next(&mut s).unwrap();
        if id == HAVE {
            break u32::from_be_bytes(payload[..4].try_into().unwrap());
        }
    };
    send(&mut s, INTERESTED, &[]);
    loop {
        let (id, _) = next(&mut s).unwrap();
        if id == UNCHOKE {
            break;
        }
    }
    send(&mut s, REQUEST, &request(piece, 0, 16384));
    let (id, payload) = next(&mut s).unwrap();
    assert_eq!(id, PIECE);
    assert_eq!(payload.len(), 8 + 16384);

    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn without_the_extension_the_old_messages() {
    let base = base("plain");
    let rt = runtime();
    let info_hash = session(&rt, &base, 17502, true);

    let (mut s, _) = connect(17502, info_hash, false);
    assert_eq!(next(&mut s).unwrap().0, BITFIELD, "first message");
    // Choked: the request is dropped without an answer (BEP 3).
    send(&mut s, REQUEST, &request(0, 0, 16384));
    s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    match next(&mut s) {
        Err(e) => assert!(matches!(
            e.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        )),
        Ok((id, _)) => panic!("expected no answer, got message {id}"),
    }

    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_new_download_says_have_none() {
    let base = base("empty");
    let rt = runtime();
    let info_hash = session(&rt, &base, 17503, false);

    let (mut s, offered) = connect(17503, info_hash, true);
    assert!(offered);
    assert_eq!(next(&mut s).unwrap().0, HAVE_NONE, "first message");

    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}

/// The Peers tab's data comes from the connection: the client from the peer id when the
/// peer sends no name, and how the connection is encrypted.
#[test]
fn the_peers_tab_knows_the_client_and_encryption() {
    let base = base("peers");
    let rt = runtime();
    let (info_hash, torrent) = session_and_torrent(&rt, &base, 17504, true, false);

    // Peer id "-ZZ1230-starfall0001", no extension handshake.
    let (mut s, _) = connect(17504, info_hash, true);
    assert_eq!(next(&mut s).unwrap().0, HAVE_ALL);
    let start = Instant::now();
    let peer = loop {
        let peers = torrent
            .membrane_detail(1, true)
            .map(|d| d.peers)
            .unwrap_or_default();
        if let Some(p) = peers.into_iter().find(|p| p.client.is_some()) {
            break p;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "peer never showed up"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(peer.client.as_deref(), Some("ZZ 1.2.3"));
    assert_eq!(peer.crypto, membrane_engine::wire::WireCrypto::Plain);
    assert!(!peer.utp);
    drop(s);

    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}
