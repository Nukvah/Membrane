//! Saving and restoring the session: Membrane's torrent store in the state folder
//! (`torrents.json`, plus a `.torrent` and a `.bitv` per torrent). Bugs found in step 3e of
//! M7.5 part 3 (then librqbit's `session.json`), kept against the store of part 4.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use membrane_engine::bt::{CreateTorrentOptions, api::TorrentIdOrHash, storage::StorageFactoryExt};
use membrane_engine::session::{AddTorrent, AddTorrentOptions, Session, SessionOptions};

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

fn base(name: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("membrane-store-{name}-{}", std::process::id()));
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

/// A paused torrent of one made-up file, saved in the session. Returns its info hash.
async fn add_one(session: &Arc<Session>, base: &Path) -> (String, usize) {
    add_with(session, base, vec![]).await
}

async fn add_with(session: &Arc<Session>, base: &Path, trackers: Vec<String>) -> (String, usize) {
    let data = base.join("downloads");
    std::fs::create_dir_all(&data).unwrap();
    let file = data.join("Starfall.bin");
    std::fs::write(&file, vec![7u8; 256 * 1024]).unwrap();
    let torrent = membrane_engine::bt::create_torrent(
        &file,
        CreateTorrentOptions {
            piece_length: Some(64 * 1024),
            trackers,
            ..Default::default()
        },
        &membrane_engine::bt::spawn_utils::BlockingSpawner::new(1),
    )
    .await
    .unwrap();
    let h = session
        .add_torrent(
            AddTorrent::from_bytes(torrent.as_bytes().unwrap().to_vec()),
            Some(AddTorrentOptions {
                paused: true,
                overwrite: true,
                output_folder: Some(data.to_str().unwrap().to_owned()),
                ..Default::default()
            }),
        )
        .await
        .unwrap()
        .into_handle()
        .unwrap();
    (torrent.info_hash().as_string(), h.id())
}

// The list is replaced by writing a new copy and renaming it over the old one, but the
// new copy was never synced to disk first. After a power cut it could be empty or half
// written, and then the session refused to load: the app wouldn't start at all.
#[test]
fn a_damaged_session_file_does_not_stop_the_app_from_starting() {
    let base = base("damaged-json");
    std::fs::create_dir_all(base.join("state")).unwrap();
    std::fs::write(
        base.join("state/torrents.json"),
        b"{\"version\":1,\"torrents\":[{\"info",
    )
    .unwrap();
    let rt = runtime();
    let s = rt.block_on(session(&base));
    assert!(s.is_ok(), "the session starts: {:?}", s.err());
    assert_eq!(
        std::fs::read(base.join("state/torrents.json.damaged")).unwrap(),
        b"{\"version\":1,\"torrents\":[{\"info",
        "the damaged file is kept aside, not thrown away"
    );

    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}

// Saving a torrent's details after it was removed (adding a tracker as it went, say) put
// it back in the saved list, and it came back on the next start.
#[test]
fn a_removed_torrent_stays_removed() {
    let base = base("removed");
    let rt = runtime();
    let info_hash = rt.block_on(async {
        let s = session(&base).await.unwrap();
        let (info_hash, id) = add_one(&s, &base).await;
        let handle = s.get(TorrentIdOrHash::Id(id)).unwrap();
        s.delete(TorrentIdOrHash::Id(id), false).await.unwrap();
        let _ = s
            .add_tracker(
                &handle,
                "http://tracker.example.com/announce".parse().unwrap(),
            )
            .await;
        s.stop().await;
        info_hash
    });
    let saved = std::fs::read_to_string(base.join("state/torrents.json")).unwrap();
    assert!(
        !saved.contains(&info_hash),
        "the removed torrent is back in torrents.json: {saved}"
    );

    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}

/// A tracker on `port` that answers every announce with no peers. Returns the requests seen.
fn fake_tracker(port: u16) -> Arc<std::sync::Mutex<Vec<String>>> {
    use std::io::{Read, Write};
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let listener = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    let s = seen.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            let mut buf = [0u8; 4096];
            let n = conn.read(&mut buf).unwrap_or(0);
            s.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buf[..n]).into_owned());
            let body = b"d8:intervali1800e5:peers0:e";
            let _ = write!(
                conn,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = conn.write_all(body);
        }
    });
    seen
}

/// Saves a torrent with a tracker on `port`, spoils its saved .torrent with `spoil`, then
/// starts again. The start must not wait for the torrent, and the torrent must go on
/// looking for itself (its details) through its tracker.
fn restart_after(name: &str, port: u16, spoil: impl FnOnce(&Path)) {
    let base = base(name);
    let tracker = format!("http://127.0.0.1:{port}/announce");
    let rt = runtime();
    let info_hash = rt.block_on(async {
        let s = session_with(&base, false).await.unwrap();
        let (info_hash, _) = add_with(&s, &base, vec![tracker]).await;
        s.stop().await;
        info_hash
    });
    let torrent_file = base.join(format!("state/{info_hash}.torrent"));
    assert!(torrent_file.exists());
    spoil(&torrent_file);

    let seen = fake_tracker(port);
    let started = rt.block_on(async {
        let s = tokio::time::timeout(
            std::time::Duration::from_secs(20),
            session_with(&base, true),
        )
        .await;
        if let Ok(Ok(s)) = &s {
            // Give its tracker a moment to hear from it.
            for _ in 0..100 {
                if !seen.lock().unwrap().is_empty() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            s.stop().await;
        }
        s.map(|s| s.is_ok())
    });
    assert_eq!(
        started,
        Ok(true),
        "the session starts without waiting for it"
    );
    let asked = seen.lock().unwrap().clone();
    assert!(
        asked
            .iter()
            .any(|r| announced_hash(r).as_deref() == Some(info_hash.as_str())),
        "the torrent asks its tracker for itself: {asked:?}"
    );
    let saved = std::fs::read_to_string(base.join("state/torrents.json")).unwrap();
    assert!(saved.contains(&info_hash), "and it is still saved: {saved}");

    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}

// A torrent whose .torrent file is gone comes back from its info hash and trackers, like
// a magnet link. But the start waited for every such torrent to get its details from
// peers, which can take forever: the app never opened.
#[test]
fn a_missing_torrent_file_does_not_hold_up_the_start() {
    restart_after("missing-torrent", 17551, |f| {
        std::fs::remove_file(f).unwrap()
    });
}

// The .torrent file was written in place, so a crash could leave it cut off. The torrent
// then failed to load and quietly vanished from the list. Now it comes back like a magnet
// link, the same as when the file is gone.
#[test]
fn a_damaged_torrent_file_does_not_lose_the_torrent() {
    restart_after("damaged-torrent", 17552, |f| {
        let bytes = std::fs::read(f).unwrap();
        std::fs::write(f, &bytes[..bytes.len() / 2]).unwrap();
    });
}

/// The info hash, in hex, of an announce request.
fn announced_hash(request: &str) -> Option<String> {
    let q = request.split_once("info_hash=")?.1;
    let q = q.split(['&', ' ']).next()?.as_bytes();
    let (mut out, mut i) = (String::new(), 0);
    while i < q.len() {
        let b = if q[i] == b'%' {
            i += 3;
            u8::from_str_radix(std::str::from_utf8(q.get(i - 2..i)?).ok()?, 16).ok()?
        } else {
            i += 1;
            q[i - 1]
        };
        out.push_str(&format!("{b:02x}"));
    }
    Some(out)
}
