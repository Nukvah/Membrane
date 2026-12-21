//! Tracker announces against small HTTP and UDP trackers run by the test:
//! the peers they hand out, what each announce says (port, left, key, the tracker's own
//! query), the events ("started" once, "completed" once when the download finishes,
//! "stopped" when the torrent stops), forced re-announces and the Trackers tab report.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt;
use membrane_engine::meta::Id20;
use membrane_engine::tracker::SessionTrackersFactory;
use membrane_engine::tracker::{
    TorrentStatsProvider, TrackerContext, TrackerReport, TrackerStart, TrackerState, TrackerStats,
    TrackerStatsState, Trackers, TrackersFactory,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use url::Url;

const INFO_HASH: [u8; 20] = *b"starfall-moonforge!!";
const PEER_ID: [u8; 20] = *b"-ZZ1230-mirelle00001";
const PORT: u16 = 4321;
const PEER: ([u8; 4], u16) = ([10, 1, 2, 3], 6881);

/// Stats the test changes while the announces run.
#[derive(Clone)]
struct Stats(Arc<Mutex<TrackerStats>>);

impl Stats {
    fn new(downloaded: u64) -> Self {
        Self(Arc::new(Mutex::new(TrackerStats {
            uploaded_bytes: 5,
            downloaded_bytes: downloaded,
            total_bytes: 100,
            torrent_state: TrackerStatsState::Live,
        })))
    }
    fn set_downloaded(&self, d: u64) {
        self.0.lock().unwrap().downloaded_bytes = d;
    }
}

impl TorrentStatsProvider for Stats {
    fn get(&self) -> TrackerStats {
        *self.0.lock().unwrap()
    }
}

/// What one announce asked.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Announce {
    event: &'static str,
    left: u64,
    port: u16,
}

/// An HTTP tracker on localhost. Sends each announce's query string to `tx`; answers with
/// `status`, and on 200 with 7 seeders, 3 leechers and [`PEER`]. Its scrape (at "/scrape")
/// counts 7 seeders, 42 downloads and 3 leechers for [`INFO_HASH`].
async fn http_tracker(status: u16) -> (SocketAddr, mpsc::UnboundedReceiver<String>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = s.read(&mut chunk).await.unwrap();
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                let head = String::from_utf8_lossy(&buf).to_string();
                let path = head.split(' ').nth(1).unwrap().to_owned();
                let _ = tx.send(path.split_once('?').map(|q| q.1).unwrap_or("").to_owned());
                let body = if path.starts_with("/scrape") {
                    let mut b = b"d5:filesd20:".to_vec();
                    b.extend_from_slice(&INFO_HASH);
                    b.extend_from_slice(b"d8:completei7e10:downloadedi42e10:incompletei3eeee");
                    b
                } else {
                    let mut b = b"d8:completei7e10:incompletei3e8:intervali1800e5:peers6:".to_vec();
                    b.extend_from_slice(&PEER.0);
                    b.extend_from_slice(&PEER.1.to_be_bytes());
                    b.push(b'e');
                    b
                };
                let reason = if status == 200 { "OK" } else { "Oops" };
                let head = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(&body).await;
                let _ = s.shutdown().await;
            });
        }
    });
    (addr, rx)
}

fn query_value<'a>(q: &'a str, key: &str) -> Option<&'a str> {
    q.split('&').find_map(|kv| {
        kv.split_once('=')
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| v)
    })
}

fn http_announce(q: &str) -> Announce {
    Announce {
        event: match query_value(q, "event") {
            None => "none",
            Some("started") => "started",
            Some("completed") => "completed",
            Some("stopped") => "stopped",
            Some(other) => panic!("unknown event {other}"),
        },
        left: query_value(q, "left").unwrap().parse().unwrap(),
        port: query_value(q, "port").unwrap().parse().unwrap(),
    }
}

/// A UDP tracker on localhost (BEP 15), at "/announce". Sends each announce to `tx` and answers with 7
/// seeders, 3 leechers and [`PEER`]. A scrape counts 7 seeders, 42 downloads and 3
/// leechers for each torrent asked.
async fn udp_tracker() -> (SocketAddr, mpsc::UnboundedReceiver<Announce>) {
    let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let addr = sock.local_addr().unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    const CONN_ID: u64 = 0x5354_4152_4641_4c4c;
    tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        loop {
            let (n, from) = sock.recv_from(&mut buf).await.unwrap();
            let b = &buf[..n];
            let u32_at = |i: usize| u32::from_be_bytes(b[i..i + 4].try_into().unwrap());
            let u64_at = |i: usize| u64::from_be_bytes(b[i..i + 8].try_into().unwrap());
            let tid = u32_at(12);
            let mut out = Vec::new();
            if n == 16 && u64_at(0) == 0x41727101980 && u32_at(8) == 0 {
                out.extend_from_slice(&0u32.to_be_bytes());
                out.extend_from_slice(&tid.to_be_bytes());
                out.extend_from_slice(&CONN_ID.to_be_bytes());
            } else if n >= 98 && u64_at(0) == CONN_ID && u32_at(8) == 1 {
                // The URL's path as URL data (BEP 41).
                assert_eq!(&b[98..], b"\x02\x09/announce\x00");
                assert_eq!(&b[16..36], &INFO_HASH);
                assert_eq!(&b[36..56], &PEER_ID);
                let _ = tx.send(Announce {
                    event: match u32_at(80) {
                        0 => "none",
                        1 => "completed",
                        2 => "started",
                        3 => "stopped",
                        e => panic!("unknown event {e}"),
                    },
                    left: u64_at(64),
                    port: u16::from_be_bytes([b[96], b[97]]),
                });
                out.extend_from_slice(&1u32.to_be_bytes());
                out.extend_from_slice(&tid.to_be_bytes());
                out.extend_from_slice(&1800u32.to_be_bytes()); // interval
                out.extend_from_slice(&3u32.to_be_bytes()); // leechers
                out.extend_from_slice(&7u32.to_be_bytes()); // seeders
                out.extend_from_slice(&PEER.0);
                out.extend_from_slice(&PEER.1.to_be_bytes());
            } else if n >= 36 && (n - 16) % 20 == 0 && u64_at(0) == CONN_ID && u32_at(8) == 2 {
                out.extend_from_slice(&2u32.to_be_bytes());
                out.extend_from_slice(&tid.to_be_bytes());
                for _ in 0..(n - 16) / 20 {
                    for v in [7u32, 42, 3] {
                        out.extend_from_slice(&v.to_be_bytes());
                    }
                }
            } else {
                panic!("unexpected UDP request of {n} bytes");
            }
            sock.send_to(&out, from).await.unwrap();
        }
    });
    (addr, rx)
}

async fn trackers() -> Arc<dyn Trackers> {
    SessionTrackersFactory
        .create(TrackerContext {
            http: reqwest::Client::new(),
            cancel: Default::default(),
            public_ips: Default::default(),
        })
        .await
        .unwrap()
}

/// Runs the announce stream in the background until `stop` is sent, then drops it.
fn run(
    trackers: &dyn Trackers,
    urls: &[&str],
    stats: Stats,
    report: Arc<TrackerReport>,
) -> (
    mpsc::UnboundedReceiver<SocketAddr>,
    tokio::sync::oneshot::Sender<()>,
) {
    let mut stream = trackers
        .start(TrackerStart {
            info_hash: Id20::new(INFO_HASH),
            info_hash_v2: None,
            peer_id: Id20::new(PEER_ID),
            trackers: urls.iter().map(|u| Url::parse(u).unwrap()).collect(),
            stats: Box::new(stats),
            force_interval: None,
            announce_port: PORT,
            report,
        })
        .expect("a usable tracker");
    let (tx, rx) = mpsc::unbounded_channel();
    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                p = stream.next() => match p {
                    Some(p) => { let _ = tx.send(p); }
                    None => break,
                },
                _ = &mut stop_rx => break,
            }
        }
    });
    (rx, stop_tx)
}

async fn recv<T>(rx: &mut mpsc::UnboundedReceiver<T>) -> T {
    tokio::time::timeout(Duration::from_secs(10), rx.recv())
        .await
        .expect("timed out")
        .unwrap()
}

/// Forces re-announces until the tracker sees the next one.
async fn reannounce<T>(report: &TrackerReport, rx: &mut mpsc::UnboundedReceiver<T>) -> T {
    for _ in 0..100 {
        report.reannounce();
        if let Ok(Some(v)) = tokio::time::timeout(Duration::from_millis(100), rx.recv()).await {
            return v;
        }
    }
    panic!("no re-announce");
}

async fn working(report: &TrackerReport, url: &str) {
    for _ in 0..100 {
        let s = report.snapshot();
        let t = s.iter().find(|t| t.url == url).unwrap();
        if t.state == TrackerState::Working {
            assert_eq!((t.seeders, t.leechers, t.peers), (Some(7), Some(3), 1));
            assert!(t.next_announce.is_some());
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{url} never worked: {:?}", report.snapshot());
}

async fn stopped(report: &TrackerReport, url: &str) {
    for _ in 0..100 {
        if report
            .snapshot()
            .iter()
            .any(|t| t.url == url && t.state == TrackerState::Stopped)
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{url} never stopped: {:?}", report.snapshot());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_tracker_announces() {
    let (addr, mut announces) = http_tracker(200).await;
    let url = format!("http://{addr}/announce?passkey=moonforge");
    let stats = Stats::new(30);
    let report = Arc::new(TrackerReport::default());
    let t = trackers().await;
    let (mut peers, stop) = run(t.as_ref(), &[&url], stats.clone(), report.clone());

    let q = recv(&mut announces).await;
    assert_eq!(
        http_announce(&q),
        Announce {
            event: "started",
            left: 70,
            port: PORT
        }
    );
    assert_eq!(query_value(&q, "passkey"), Some("moonforge"));
    assert_eq!(query_value(&q, "uploaded"), Some("5"));
    assert_eq!(query_value(&q, "compact"), Some("1"));
    assert_eq!(
        query_value(&q, "info_hash").unwrap(),
        urlencoding::encode_binary(&INFO_HASH)
    );
    let key = query_value(&q, "key").unwrap().to_owned();
    assert_eq!(recv(&mut peers).await, SocketAddr::from(PEER));
    working(&report, &url).await;

    // Finishing sends "completed" once, then nothing.
    stats.set_downloaded(100);
    let q = reannounce(&report, &mut announces).await;
    assert_eq!(http_announce(&q).event, "completed");
    assert_eq!(http_announce(&q).left, 0);
    assert_eq!(query_value(&q, "key"), Some(key.as_str()));
    let q = reannounce(&report, &mut announces).await;
    assert_eq!(http_announce(&q).event, "none");

    // Stopping (pause or remove) sends "stopped".
    stop.send(()).unwrap();
    let q = recv(&mut announces).await;
    assert_eq!(http_announce(&q).event, "stopped");
    stopped(&report, &url).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn udp_tracker_announces() {
    let (addr, mut announces) = udp_tracker().await;
    let url = format!("udp://{addr}/announce");
    let stats = Stats::new(30);
    let report = Arc::new(TrackerReport::default());
    let t = trackers().await;
    let (mut peers, stop) = run(t.as_ref(), &[&url], stats.clone(), report.clone());

    assert_eq!(
        recv(&mut announces).await,
        Announce {
            event: "started",
            left: 70,
            port: PORT
        }
    );
    assert_eq!(recv(&mut peers).await, SocketAddr::from(PEER));
    working(&report, &url).await;

    // "started" goes only with the first announce.
    let a = reannounce(&report, &mut announces).await;
    assert_eq!(a.event, "none");

    stats.set_downloaded(100);
    let a = reannounce(&report, &mut announces).await;
    assert_eq!((a.event, a.left), ("completed", 0));
    let a = reannounce(&report, &mut announces).await;
    assert_eq!(a.event, "none");

    stop.send(()).unwrap();
    assert_eq!(recv(&mut announces).await.event, "stopped");
    stopped(&report, &url).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn seeding_from_the_start_never_sends_completed() {
    let (addr, mut announces) = udp_tracker().await;
    let url = format!("udp://{addr}/announce");
    let report = Arc::new(TrackerReport::default());
    let t = trackers().await;
    let (_peers, _stop) = run(t.as_ref(), &[&url], Stats::new(100), report.clone());
    let a = recv(&mut announces).await;
    assert_eq!((a.event, a.left), ("started", 0));
    let a = reannounce(&report, &mut announces).await;
    assert_eq!(a.event, "none");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn errors_show_in_the_report() {
    let (addr, mut announces) = http_tracker(500).await;
    let broken = format!("http://{addr}/announce");
    let unsupported = "wss://tracker.starfall.invalid/announce";
    let report = Arc::new(TrackerReport::default());
    let t = trackers().await;
    let (_peers, stop) = run(
        t.as_ref(),
        &[&broken, unsupported],
        Stats::new(0),
        report.clone(),
    );
    recv(&mut announces).await;
    let mut seen = false;
    for _ in 0..100 {
        let s = report.snapshot();
        let b = s.iter().find(|t| t.url == broken).unwrap();
        if let TrackerState::Error(e) = &b.state {
            assert!(e.contains("500"), "{e}");
            // It is asked again later.
            assert!(b.next_announce.is_some());
            seen = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(seen, "{:?}", report.snapshot());
    let s = report.snapshot();
    let u = s.iter().find(|t| t.url == unsupported).unwrap();
    assert_eq!(
        u.state,
        TrackerState::Error("wss trackers are not supported".into())
    );

    // Never answered: no "stopped" goes to it.
    stop.send(()).unwrap();
    stopped(&report, &broken).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(500), announces.recv())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn nothing_to_announce_to() {
    let t = trackers().await;
    let report = Arc::new(TrackerReport::default());
    let none = t.start(TrackerStart {
        info_hash: Id20::new(INFO_HASH),
        info_hash_v2: None,
        peer_id: Id20::new(PEER_ID),
        trackers: HashSet::from([Url::parse("wss://tracker.starfall.invalid/announce").unwrap()]),
        stats: Box::new(()),
        force_interval: None,
        announce_port: PORT,
        report: report.clone(),
    });
    assert!(none.is_none());
    assert_eq!(report.snapshot().len(), 1);
}

#[tokio::test]
async fn scrape_over_http_and_udp() {
    use membrane_engine::tracker::ScrapeCounts;
    let want = ScrapeCounts {
        seeders: 7,
        completed: 42,
        leechers: 3,
    };
    let t = trackers().await;
    let (http_addr, mut queries) = http_tracker(200).await;
    let url = Url::parse(&format!("http://{http_addr}/announce?k=1")).unwrap();
    let got = t.scrape(url, vec![Id20::new(INFO_HASH)]).await.unwrap();
    assert_eq!(got, [(Id20::new(INFO_HASH), want)]);
    let q = queries.recv().await.unwrap();
    assert!(q.starts_with("info_hash=starfall-moonforge%21%21"), "{q}");
    assert!(q.ends_with("&k=1"), "{q}");

    let (udp_addr, _announces) = udp_tracker().await;
    let url = Url::parse(&format!("udp://{udp_addr}/announce")).unwrap();
    let other = Id20::new([9; 20]);
    let got = t
        .scrape(url, vec![Id20::new(INFO_HASH), other])
        .await
        .unwrap();
    assert_eq!(got, [(Id20::new(INFO_HASH), want), (other, want)]);
}

#[test]
fn scraped_counts_go_into_the_report_until_an_announce() {
    use membrane_engine::tracker::ScrapeCounts;
    let report = TrackerReport::default();
    let url = "udp://t.test:1/announce";
    report.scraped(
        url,
        ScrapeCounts {
            seeders: 4,
            completed: 0,
            leechers: 9,
        },
    );
    let t = &report.snapshot()[0];
    assert_eq!(
        (t.state.clone(), t.seeders, t.leechers),
        (TrackerState::Stopped, Some(4), Some(9))
    );
    assert!(report.scraped_at(url).is_some());
    report.ok(url, 5, 6, 0, Duration::from_secs(60));
    assert!(report.scraped_at(url).is_none());
    // A removed tracker isn't brought back by a scrape.
    report.remove(url);
    report.scraped(url, ScrapeCounts::default());
    assert!(report.snapshot().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hybrid_announces_under_both_info_hashes() {
    const V2: [u8; 20] = *b"atlas-v2-cut-to-20b!";
    let (addr, mut announces) = http_tracker(200).await;
    let url = format!("http://{addr}/announce");
    let report = Arc::new(TrackerReport::default());
    let t = trackers().await;
    let mut stream = t
        .start(TrackerStart {
            info_hash: Id20::new(INFO_HASH),
            info_hash_v2: Some(Id20::new(V2)),
            peer_id: Id20::new(PEER_ID),
            trackers: HashSet::from([Url::parse(&url).unwrap()]),
            stats: Box::new(Stats::new(30)),
            force_interval: None,
            announce_port: PORT,
            report: report.clone(),
        })
        .unwrap();
    // The stream runs the announces while it is read.
    let (peers_tx, mut peers) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(p) = stream.next().await {
            let _ = peers_tx.send(p);
        }
    });
    let hash_of = |q: &str| query_value(q, "info_hash").unwrap().to_owned();
    let first = recv(&mut announces).await;
    let second = recv(&mut announces).await;
    assert_ne!(hash_of(&first), hash_of(&second));
    assert_eq!(http_announce(&first).event, "started");
    assert_eq!(http_announce(&second).event, "started");
    // Both answers hand out the same peer: it comes once.
    assert_eq!(recv(&mut peers).await, SocketAddr::from(PEER));
    assert!(
        tokio::time::timeout(Duration::from_millis(300), peers.recv())
            .await
            .is_err()
    );
    working(&report, &url).await;
}

/// A tracker that answers every request with `body`, and with `then` over and over after it.
async fn hostile_tracker(body: Vec<u8>, then: Option<Vec<u8>>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let (body, then) = (body.clone(), then.clone());
            tokio::spawn(async move {
                let mut asked = [0u8; 4096];
                let _ = s.read(&mut asked).await;
                let _ = s
                    .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")
                    .await;
                let _ = s.write_all(&body).await;
                while let Some(more) = &then {
                    if s.write_all(more).await.is_err() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            });
        }
    });
    format!("http://{addr}/announce")
}

/// Announces to `url` and returns its status once it has answered or failed.
async fn first_result(url: &str) -> membrane_engine::tracker::TrackerStatus {
    let t = trackers().await;
    let report = Arc::new(TrackerReport::default());
    let (_peers, _stop) = run(&*t, &[url], Stats::new(10), report.clone());
    for _ in 0..500 {
        tokio::time::sleep(Duration::from_millis(20)).await;
        // Reading the list panics if the announce task panicked while it held it.
        let s = report.snapshot().remove(0);
        if s.state != TrackerState::Updating {
            return s;
        }
    }
    panic!("no result from {url}");
}

#[tokio::test]
async fn an_interval_past_the_end_of_time_is_cut() {
    let body = format!("d8:intervali{}e5:peers0:e", i64::MAX);
    let s = first_result(&hostile_tracker(body.into(), None).await).await;
    assert_eq!(s.state, TrackerState::Working);
    assert!(s.next_announce.is_some());
    assert!(s.interval <= Duration::from_secs(7 * 24 * 3600));
}

#[tokio::test]
async fn a_retry_in_past_the_end_of_time_is_cut() {
    let body = format!("d14:failure reason4:busy8:retry ini{}ee", i64::MAX);
    let s = first_result(&hostile_tracker(body.into(), None).await).await;
    assert!(matches!(s.state, TrackerState::Error(_)));
    assert!(s.next_announce.is_some());
}

#[tokio::test]
async fn an_answer_without_end_is_given_up() {
    let url = hostile_tracker(b"d5:peers".to_vec(), Some(vec![b'1'; 64 * 1024])).await;
    let s = first_result(&url).await;
    assert!(
        matches!(&s.state, TrackerState::Error(e) if e.contains("too long")),
        "{s:?}"
    );
}

#[tokio::test]
async fn only_so_many_peers_of_one_answer_are_taken() {
    let peers: Vec<u8> = (0..100_000u32)
        .flat_map(|i| [10, (i >> 16) as u8, (i >> 8) as u8, i as u8, 0x1a, 0xe1])
        .collect();
    let mut body = format!("d8:intervali1800e5:peers{}:", peers.len()).into_bytes();
    body.extend_from_slice(&peers);
    body.push(b'e');
    let s = first_result(&hostile_tracker(body, None).await).await;
    assert_eq!(s.state, TrackerState::Working);
    assert!(s.peers <= 2000, "{}", s.peers);
}

#[tokio::test]
async fn a_long_failure_reason_is_cut() {
    let reason = "é".repeat(50_000);
    let body = format!("d14:failure reason{}:{reason}e", reason.len());
    let s = first_result(&hostile_tracker(body.into(), None).await).await;
    let TrackerState::Error(e) = s.state else {
        panic!("{s:?}");
    };
    assert!(e.chars().count() < 400, "{}", e.len());
}
