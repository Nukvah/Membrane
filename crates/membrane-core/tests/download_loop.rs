//! The download loop, seen from a plain TCP client that talks to
//! a downloading Membrane session byte by byte: once a piece is taken back from a peer
//! (it rejected a block, or choked us), Membrane stops asking that peer for the rest of
//! that piece.

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use membrane_engine::meta::CreateTorrentOptions;
use membrane_engine::net::{ListenerMode, ListenerOptions};
use membrane_engine::session::{AddFrom, AddOptions, Parts, Session, SessionOptions};

const SIZE: usize = 512 * 1024;
const FAST: u8 = 0x04;
/// The extension protocol (BEP 10) bit in the handshake.
const EXTENDED: u8 = 0x10;

const CHOKE: u8 = 0;
const UNCHOKE: u8 = 1;
const INTERESTED: u8 = 2;
const HAVE: u8 = 4;
const BITFIELD: u8 = 5;
const REQUEST: u8 = 6;
const HAVE_ALL: u8 = 0x0e;
const HAVE_NONE: u8 = 0x0f;
const REJECT: u8 = 0x10;
const EXTENDED_MSG: u8 = 20;

/// A Membrane session on `port` with one torrent, complete (`seed`) or with nothing
/// downloaded. Returns the info hash.
fn session(rt: &tokio::runtime::Runtime, base: &Path, port: u16, seed: bool) -> [u8; 20] {
    session_and_torrent(rt, base, port, seed).0
}

fn session_and_torrent(
    rt: &tokio::runtime::Runtime,
    base: &Path,
    port: u16,
    seed: bool,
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
        let session = Session::start(SessionOptions {
            dht: None,
            lsd: false,
            ipv4_only: true,
            listen: Some(ListenerOptions {
                mode: ListenerMode::TcpOnly,
                listen_addr: ([127, 0, 0, 1], port).into(),
                ipv4_only: true,
                ..Default::default()
            }),
            ..SessionOptions::new(
                folder.clone(),
                Parts::standard(membrane_core::Encryption::Allowed),
            )
        })
        .await
        .unwrap();
        let (torrent, handle) = session
            .create_and_seed(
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
            session.remove(handle.id(), false).await.unwrap();
            handle = session
                .add(
                    AddFrom::File(torrent.as_bytes().unwrap().to_vec().into()),
                    AddOptions {
                        folder: Some(folder.to_path_buf()),
                        overwrite: true,
                        ..Default::default()
                    },
                )
                .await
                .unwrap()
                .torrent();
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
    hs.extend_from_slice(&[0, 0, 0, 0, 0, EXTENDED, 0, if fast { FAST } else { 0 }]);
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
    let base = std::env::temp_dir().join(format!("membrane-loop-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    base
}

/// Connects as a seeder that keeps one request at a time (reqq 1) and has every piece,
/// unchokes, and returns the first request: (piece, begin, length).
fn seeder_with_one_slot(port: u16, info_hash: [u8; 20], fast: bool) -> (TcpStream, [u32; 3]) {
    let (mut s, _) = connect(port, info_hash, fast);
    let mut ext = vec![0u8];
    ext.extend_from_slice(b"d1:mde4:reqqi1ee");
    send(&mut s, EXTENDED_MSG, &ext);
    if fast {
        send(&mut s, HAVE_ALL, &[]);
    } else {
        send(&mut s, BITFIELD, &[0xff]);
    }
    wait_for(&mut s, INTERESTED);
    send(&mut s, UNCHOKE, &[]);
    let first = next_request(&mut s);
    (s, first)
}

fn wait_for(s: &mut TcpStream, id: u8) -> Vec<u8> {
    loop {
        let (got, payload) = next(s).unwrap();
        if got == id {
            return payload;
        }
    }
}

fn next_request(s: &mut TcpStream) -> [u32; 3] {
    let p = wait_for(s, REQUEST);
    let n = |i: usize| u32::from_be_bytes(p[i..i + 4].try_into().unwrap());
    [n(0), n(4), n(8)]
}

/// After a piece went back to the queue, the next request is a fresh start (the same
/// piece from its first block, or another piece), never the piece's next block.
fn assert_fresh_start(first: [u32; 3], then: [u32; 3]) {
    assert!(
        then[0] != first[0] || then[1] == first[1],
        "asked for the rest of a piece it gave back: first {first:?}, then {then:?}"
    );
}

#[test]
fn after_a_reject_the_rest_of_the_piece_is_not_requested() {
    let base = base("reject");
    let rt = runtime();
    let info_hash = session(&rt, &base, 17531, false);

    let (mut s, first) = seeder_with_one_slot(17531, info_hash, true);
    assert_eq!(first[1], 0, "a piece starts with its first block");
    send(&mut s, REJECT, &request(first[0], first[1], first[2]));
    assert_fresh_start(first, next_request(&mut s));

    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn after_a_choke_the_rest_of_the_piece_is_not_requested() {
    let base = base("choke");
    let rt = runtime();
    let info_hash = session(&rt, &base, 17532, false);

    // Without the fast extension a choke drops every request (BEP 3).
    let (mut s, first) = seeder_with_one_slot(17532, info_hash, false);
    assert_eq!(first[1], 0, "a piece starts with its first block");
    send(&mut s, CHOKE, &[]);
    std::thread::sleep(Duration::from_millis(200));
    send(&mut s, UNCHOKE, &[]);
    assert_fresh_start(first, next_request(&mut s));

    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}

// Interest (BEP 3) says the peer has something we want. Membrane said it to every peer,
// one with nothing to give too, which may then spend an upload slot on us.
#[test]
fn interested_only_once_the_peer_has_something_we_need() {
    let base = base("interest");
    let rt = runtime();
    let info_hash = session(&rt, &base, 17533, false);

    let (mut s, _) = connect(17533, info_hash, true);
    send(&mut s, HAVE_NONE, &[]);
    s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    loop {
        match next(&mut s) {
            Ok((INTERESTED, _)) => panic!("interested in a peer that has nothing"),
            Ok(_) => continue,
            Err(e) => {
                assert!(matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ));
                break;
            }
        }
    }
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    send(&mut s, HAVE, &3u32.to_be_bytes());
    wait_for(&mut s, INTERESTED);

    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}

/// Sends `msg` over and over without reading what comes back. Whether the session hung up
/// within `limit`: a write to a closed connection fails.
fn hangs_up_on(s: &mut TcpStream, id: u8, payload: &[u8], limit: Duration) -> bool {
    let mut many = Vec::new();
    for _ in 0..256 {
        many.extend_from_slice(&((payload.len() + 1) as u32).to_be_bytes());
        many.push(id);
        many.extend_from_slice(payload);
    }
    s.set_write_timeout(Some(limit)).unwrap();
    let start = Instant::now();
    while start.elapsed() < limit {
        if let Err(e) = s.write_all(&many) {
            use std::io::ErrorKind::{TimedOut, WouldBlock};
            return !matches!(e.kind(), TimedOut | WouldBlock);
        }
    }
    false
}

// Each of these cost Membrane memory or work for as long as the peer went on.
#[test]
fn a_peer_that_floods_us_is_let_go() {
    let base = base("flood");
    let rt = runtime();
    let info_hash = session(&rt, &base, 17536, true);
    let extended: &[u8] = b"\0d1:md11:ut_metadatai2e6:ut_pexi1eee";
    let floods: [(&str, u8, Vec<u8>); 5] = [
        // Answered with a reject each, which the peer never reads.
        ("requests", REQUEST, request(0, 0, 16384)),
        ("have all", HAVE_ALL, vec![]),
        ("bitfields", BITFIELD, vec![0xff]),
        ("extension handshakes", EXTENDED_MSG, extended.to_vec()),
        ("a piece out of range", HAVE, 8u32.to_be_bytes().to_vec()),
    ];
    for (what, id, payload) in floods {
        let (mut s, _) = connect(17536, info_hash, true);
        // Under the 10 s after which a peer that takes nothing is let go anyway.
        assert!(
            hangs_up_on(&mut s, id, &payload, Duration::from_secs(8)),
            "still listening to a flood of {what}"
        );
    }

    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}

// The limits must leave a busy but honest peer alone.
#[test]
fn a_peer_with_many_requests_open_gets_an_answer_to_each() {
    let base = base("many-open");
    let rt = runtime();
    let info_hash = session(&rt, &base, 17537, true);
    let (mut s, _) = connect(17537, info_hash, true);
    send(&mut s, HAVE_NONE, &[]);
    // Choked, so each is rejected.
    for _ in 0..10 {
        let mut out = s.try_clone().unwrap();
        let asking = std::thread::spawn(move || {
            for _ in 0..2000 {
                send(&mut out, REQUEST, &request(0, 0, 16384));
            }
        });
        for _ in 0..2000 {
            wait_for(&mut s, REJECT);
        }
        asking.join().unwrap();
    }

    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}
