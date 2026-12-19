//! Peers found through a tracker only: no DHT, no local discovery, no
//! peer exchange and no peer given by hand. A small UDP tracker run by the test keeps who
//! announced each torrent; the seeder announces, the engine announces and gets the seeder
//! back, downloads, and the Trackers tab shows the tracker working.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use membrane_core::{Engine, EngineOptions, Status, TrackerStatus, Want};
use membrane_engine::meta::CreateTorrentOptions;
use membrane_engine::net::{ListenerMode, ListenerOptions};
use membrane_engine::session::{Session, SessionOptions};
use membrane_engine::storage::StorageFactoryExt;

const SIZE: usize = 2 * 1024 * 1024;
const SEED_PORT: u16 = 17511;
const OUR_PORT: u16 = 17512;

/// A UDP tracker (BEP 15) that hands each announcer everyone else who announced the same
/// torrent. Returns its address and the events it saw.
async fn tracker() -> (SocketAddr, Arc<Mutex<Vec<u32>>>) {
    let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let addr = sock.local_addr().unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let seen = events.clone();
    tokio::spawn(async move {
        let mut swarms: HashMap<[u8; 20], HashSet<SocketAddr>> = HashMap::new();
        let mut buf = [0u8; 2048];
        loop {
            let (n, from) = sock.recv_from(&mut buf).await.unwrap();
            let b = &buf[..n];
            if n < 16 {
                continue;
            }
            let action = u32::from_be_bytes(b[8..12].try_into().unwrap());
            let tid = &b[12..16];
            let mut out = Vec::new();
            match (action, n) {
                (0, 16) => {
                    out.extend_from_slice(&0u32.to_be_bytes());
                    out.extend_from_slice(tid);
                    out.extend_from_slice(&7u64.to_be_bytes());
                }
                // Anything past 98 bytes is BEP 41 URL data.
                (1, n) if n >= 98 => {
                    let hash: [u8; 20] = b[16..36].try_into().unwrap();
                    let event = u32::from_be_bytes(b[80..84].try_into().unwrap());
                    seen.lock().unwrap().push(event);
                    let port = u16::from_be_bytes([b[96], b[97]]);
                    let me = SocketAddr::new(from.ip(), port);
                    let swarm = swarms.entry(hash).or_default();
                    if event == 3 {
                        swarm.remove(&me);
                    } else {
                        swarm.insert(me);
                    }
                    out.extend_from_slice(&1u32.to_be_bytes());
                    out.extend_from_slice(tid);
                    out.extend_from_slice(&60u32.to_be_bytes());
                    out.extend_from_slice(&0u32.to_be_bytes());
                    out.extend_from_slice(&(swarm.len() as u32).to_be_bytes());
                    for p in swarm.iter().filter(|p| **p != me) {
                        if let SocketAddr::V4(v4) = p {
                            out.extend_from_slice(&v4.ip().octets());
                            out.extend_from_slice(&v4.port().to_be_bytes());
                        }
                    }
                }
                _ => continue,
            }
            sock.send_to(&out, from).await.unwrap();
        }
    });
    (addr, events)
}

#[test]
fn peers_come_from_the_tracker() {
    let base = std::env::temp_dir().join(format!("membrane-trk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let seed_dir = base.join("seed");
    std::fs::create_dir_all(&seed_dir).unwrap();
    let file = seed_dir.join("Moonforge charts.bin");
    let data: Vec<u8> = (0..SIZE as u32)
        .map(|i| (i.wrapping_mul(2246822519) >> 13) as u8)
        .collect();
    std::fs::write(&file, &data).unwrap();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (tracker_addr, events) = rt.block_on(tracker());
    let tracker_url = format!("udp://{tracker_addr}/announce");

    // The seeder: announces to the tracker, nothing else.
    let torrent = rt.block_on(async {
        let session = Session::new_with_opts(
            seed_dir.clone(),
            SessionOptions {
                dht: None,
                default_storage_factory: Some(
                    membrane_engine::storage::FileStorageFactory::default().boxed(),
                ),
                membrane_checker: Some(Arc::new(membrane_engine::storage::check::Checker)),
                membrane_traffic: Some(Arc::new(membrane_engine::traffic::MeterFactory)),
                membrane_picker: Some(Arc::new(membrane_engine::picker::PickerFactory)),
                membrane_choker: Some(Arc::new(membrane_engine::choke::TitForTatFactory)),
                membrane_wire: Some(Arc::new(membrane_engine::wire::Wire(Default::default()))),
                membrane_trackers: Some(Arc::new(membrane_engine::tracker::SessionTrackersFactory)),
                membrane_metadata: Some(Arc::new(membrane_engine::exchange::Metadata)),
                membrane_pex: Some(Arc::new(membrane_engine::exchange::Pex)),
                disable_local_service_discovery: true,
                ipv4_only: true,
                listen: Some(ListenerOptions {
                    mode: ListenerMode::TcpOnly,
                    listen_addr: ([127, 0, 0, 1], SEED_PORT).into(),
                    // Loopback addresses aren't announced unless asked.
                    announce_port: Some(SEED_PORT),
                    ipv4_only: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let (torrent, _) = session
            .create_and_serve_torrent(
                &file,
                CreateTorrentOptions {
                    name: Some("Moonforge charts.bin"),
                    trackers: vec![tracker_url.clone()],
                    piece_length: Some(64 * 1024),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        std::mem::forget(session);
        torrent.as_bytes().unwrap().to_vec()
    });
    let torrent_path = base.join("Moonforge.torrent");
    std::fs::write(&torrent_path, &torrent).unwrap();

    // Wait for the seeder's announce, so the tracker knows it.
    let start = Instant::now();
    while events.lock().unwrap().is_empty() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "seeder never announced"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    let mut opts = EngineOptions::new(base.join("downloads"));
    opts.enable_dht = false;
    opts.upnp = false;
    opts.enable_pex = false;
    opts.enable_lsd = false;
    opts.listen_port = Some(OUR_PORT);
    let e = Engine::start(opts).unwrap();
    e.add(torrent_path.to_str().unwrap());

    let start = Instant::now();
    let row = loop {
        let rows = e.snapshot();
        if let Some(r) = rows.into_iter().find(|r| r.status == Status::Seeding) {
            break r;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "no download through the tracker"
        );
        std::thread::sleep(Duration::from_millis(200));
    };
    let got = std::fs::read(base.join("downloads/Moonforge charts.bin")).unwrap();
    assert!(got == data, "downloaded bytes differ from the original");

    let d = e
        .detail(
            row.id,
            Want {
                trackers: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(d.trackers.len(), 1, "{:?}", d.trackers);
    let t = &d.trackers[0];
    assert_eq!(t.url, tracker_url);
    assert_eq!(t.status, TrackerStatus::Working, "{t:?}");
    // The seeder and us.
    assert_eq!(t.seeds, Some(2), "{t:?}");

    // Removing the torrent tells the tracker we left.
    e.remove(&[row.id], false);
    let start = Instant::now();
    while !events.lock().unwrap().contains(&3) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "no stopped announce: {:?}",
            events.lock().unwrap()
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    drop(e);
    std::mem::forget(rt);
    let _ = std::fs::remove_dir_all(&base);
}
