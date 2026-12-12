//! A made-up swarm on localhost, to race torrent clients on the same terms.
//!
//!     swarmbench list
//!     swarmbench run SCENARIO --dir DIR [--seed N] [--tracker-port P] [--peer-port P] [--listen]
//!
//! `run` writes DIR/bench.torrent (made-up content from the seed), starts an HTTP tracker on
//! 127.0.0.1 and one peer per scenario peer on 127.0.1.x, prints `ready PATH` and waits for a
//! client to download the torrent. The peers connect to the client, at the port it announces
//! (Transmission won't connect to loopback addresses itself); with `--listen` the tracker hands
//! them out and the client connects instead. The peers only upload: each one serves the
//! pieces it has, a block one round trip after its request, at its own speed, and all of them
//! together at most the scenario's line speed (the same cap for every client). Peers join and
//! leave on the scenario's clock, which starts at the client's first handshake, so a client's
//! own start-up time doesn't count.
//!
//! What the swarm sees is the result, whatever the client: when each piece's last block was
//! sent and when the client said it had the piece (HAVE, sent to the watcher peer at least).
//! Writes DIR/result.json and prints `done`. Nothing leaves the machine.

mod data;
mod scenario;

use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use scenario::{PeerSpec, Scenario};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

const BLOCK: u32 = 16384;

/// A token bucket; a sender books its bytes and waits until they are paid for, so senders
/// are served in the order they asked.
struct Bucket {
    rate: f64,
    burst: f64,
    st: Mutex<(f64, Instant)>,
}

impl Bucket {
    fn new(rate: f64) -> Self {
        let burst = (rate * 0.05).max(f64::from(2 * BLOCK));
        Self {
            rate,
            burst,
            st: Mutex::new((burst, Instant::now())),
        }
    }

    async fn take(&self, n: u32) {
        let wait = {
            let mut g = self.st.lock().unwrap();
            let now = Instant::now();
            g.0 = (g.0 + now.duration_since(g.1).as_secs_f64() * self.rate).min(self.burst);
            g.1 = now;
            g.0 -= f64::from(n);
            if g.0 < 0.0 { -g.0 / self.rate } else { 0.0 }
        };
        if wait > 0.0 {
            tokio::time::sleep(Duration::from_secs_f64(wait)).await;
        }
    }
}

#[derive(Default)]
struct Stats {
    /// Per piece: which blocks were sent at least once.
    sent_blocks: Vec<Vec<bool>>,
    missing: Vec<u32>,
    complete_at: Vec<Option<f64>>,
    /// The peer that sent each piece's last missing block.
    last_peer: Vec<Option<usize>>,
    /// Per piece: each peer that sent a block of it, with the time of its first one.
    senders: Vec<Vec<(usize, f64)>>,
    have_at: Vec<Option<f64>>,
    completed: usize,
    haves: usize,
    last_complete: Option<Instant>,
    bytes_sent: u64,
    per_peer: Vec<u64>,
    first_block: Option<f64>,
    connections: Vec<u32>,
}

struct Swarm {
    sc: Scenario,
    seed: u64,
    info_hash: [u8; 20],
    peer_port: u16,
    /// Peers connect to the client (its port from its announce) instead of the other way.
    dial: bool,
    client_port: OnceLock<u16>,
    t0: OnceLock<Instant>,
    line: Option<Bucket>,
    stats: Mutex<Stats>,
}

impl Swarm {
    fn elapsed(&self) -> Option<f64> {
        self.t0.get().map(|t| t.elapsed().as_secs_f64())
    }

    fn present(&self, p: &PeerSpec) -> bool {
        let t = self.elapsed().unwrap_or(0.0);
        p.join <= t && p.leave.is_none_or(|l| t < l)
    }

    fn piece_size(&self, piece: u32) -> u32 {
        let off = u64::from(piece) * u64::from(self.sc.piece_len);
        (self.sc.size - off).min(u64::from(self.sc.piece_len)) as u32
    }

    fn record_block(&self, peer: usize, piece: u32, begin: u32, len: u32) {
        let now = self.elapsed().unwrap_or(0.0);
        let mut s = self.stats.lock().unwrap();
        s.bytes_sent += u64::from(len);
        s.per_peer[peer] += u64::from(len);
        s.first_block.get_or_insert(now);
        let p = piece as usize;
        if let Some(v) = s.senders.get_mut(p)
            && !v.iter().any(|(q, _)| *q == peer)
        {
            v.push((peer, now));
        }
        let mut newly = 0;
        for b in begin / BLOCK..(begin + len).div_ceil(BLOCK) {
            if let Some(x) = s.sent_blocks[p].get_mut(b as usize)
                && !*x
            {
                *x = true;
                newly += 1;
            }
        }
        if newly > 0 {
            s.missing[p] -= newly;
            if s.missing[p] == 0 {
                s.complete_at[p] = Some(now);
                s.last_peer[p] = Some(peer);
                s.completed += 1;
                s.last_complete = Some(Instant::now());
            }
        }
    }

    fn record_have(&self, piece: u32) {
        let now = self.elapsed().unwrap_or(0.0);
        let mut s = self.stats.lock().unwrap();
        if let Some(h) = s.have_at.get_mut(piece as usize)
            && h.is_none()
        {
            *h = Some(now);
            s.haves += 1;
        }
    }

    fn addr(&self, i: usize) -> SocketAddr {
        SocketAddr::from((
            Ipv4Addr::new(127, 0, 1 + (i / 250) as u8, 1 + (i % 250) as u8),
            self.peer_port,
        ))
    }
}

// ------------------------------------------------------------------ tracker

async fn tracker(sw: Arc<Swarm>, l: TcpListener) {
    loop {
        let Ok((mut s, _)) = l.accept().await else {
            continue;
        };
        let sw = sw.clone();
        tokio::spawn(async move {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 2048];
            while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 16384 {
                match s.read(&mut chunk).await {
                    Ok(0) | Err(_) => return,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                }
            }
            let head = String::from_utf8_lossy(&buf);
            let port = head
                .split(['?', '&', ' '])
                .find_map(|kv| kv.strip_prefix("port="))
                .and_then(|v| v.parse::<u16>().ok());
            if let Some(port) = port.filter(|p| *p != 0) {
                sw.client_port.get_or_init(|| port);
            }
            let mut compact = Vec::new();
            for (i, p) in sw.sc.peers.iter().enumerate() {
                if !sw.dial
                    && sw.present(p)
                    && let SocketAddr::V4(a) = sw.addr(i)
                {
                    compact.extend(a.ip().octets());
                    compact.extend(a.port().to_be_bytes());
                }
            }
            let body = data::B::Dict(vec![
                ("interval", data::B::Int(10)),
                ("min interval", data::B::Int(10)),
                ("complete", data::B::Int(1)),
                ("incomplete", data::B::Int(1)),
                ("peers", data::B::Bytes(compact)),
            ])
            .to_vec();
            let mut resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .into_bytes();
            resp.extend(body);
            let _ = s.write_all(&resp).await;
            let _ = s.shutdown().await;
        });
    }
}

// ------------------------------------------------------------------ peers

struct Req {
    piece: u32,
    begin: u32,
    len: u32,
    due: Instant,
}

#[derive(Default)]
struct Queue {
    q: Mutex<VecDeque<Req>>,
    notify: Notify,
}

async fn peer_listener(sw: Arc<Swarm>, idx: usize, l: TcpListener) {
    let bucket = sw.sc.peers[idx].rate.map(|r| Arc::new(Bucket::new(r)));
    loop {
        let Ok((s, _)) = l.accept().await else {
            continue;
        };
        let sw = sw.clone();
        let bucket = bucket.clone();
        tokio::spawn(async move {
            let _ = serve(sw, idx, s, bucket, false).await;
        });
    }
}

/// Connects the peer to the client whenever it is in the swarm and not connected.
async fn dialer(sw: Arc<Swarm>, idx: usize) {
    let bucket = sw.sc.peers[idx].rate.map(|r| Arc::new(Bucket::new(r)));
    let spec = &sw.sc.peers[idx];
    loop {
        let wait = match (sw.client_port.get(), sw.elapsed()) {
            (Some(port), t) if sw.present(spec) => {
                let sock = tokio::net::TcpSocket::new_v4().unwrap();
                let ok = async {
                    sock.bind(SocketAddr::new(sw.addr(idx).ip(), 0))?;
                    let s = sock
                        .connect(SocketAddr::from((Ipv4Addr::LOCALHOST, *port)))
                        .await?;
                    serve(sw.clone(), idx, s, bucket.clone(), true).await
                }
                .await;
                // Not yet taken (the client may still be adding the torrent): try again soon.
                if ok.is_err() && t.is_none() { 0.5 } else { 5.0 }
            }
            (_, Some(t)) if spec.leave.is_some_and(|l| t >= l) => return,
            (_, Some(t)) if spec.join > t => (spec.join - t).min(1.0),
            _ => 0.2,
        };
        tokio::time::sleep(Duration::from_secs_f64(wait)).await;
    }
}

async fn serve(
    sw: Arc<Swarm>,
    idx: usize,
    mut s: TcpStream,
    bucket: Option<Arc<Bucket>>,
    outgoing: bool,
) -> anyhow::Result<()> {
    s.set_nodelay(true)?;
    let mut ours = Vec::with_capacity(68);
    ours.push(19);
    ours.extend(b"BitTorrent protocol");
    ours.extend([0u8; 8]);
    ours.extend(sw.info_hash);
    ours.extend(b"-SB0001-");
    ours.extend(format!("{idx:012}").bytes());
    if outgoing {
        s.write_all(&ours).await?;
    }
    let mut hs = [0u8; 68];
    tokio::time::timeout(Duration::from_secs(10), s.read_exact(&mut hs)).await??;
    if hs[0] != 19 || &hs[1..20] != b"BitTorrent protocol" || hs[28..48] != sw.info_hash {
        bail!("not our torrent");
    }
    if !outgoing {
        s.write_all(&ours).await?;
    }
    sw.t0.get_or_init(Instant::now);
    let spec = &sw.sc.peers[idx];
    if !sw.present(spec) {
        return Ok(());
    }
    sw.stats.lock().unwrap().connections[idx] += 1;
    let leave_in = spec
        .leave
        .map(|l| Duration::from_secs_f64((l - sw.elapsed().unwrap_or(0.0)).max(0.0)));
    let (rd, wr) = s.into_split();
    let q = Arc::new(Queue::default());
    let leave = async {
        match leave_in {
            Some(d) => tokio::time::sleep(d).await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        r = reader(&sw, idx, rd, &q) => r,
        r = writer(&sw, idx, wr, &q, bucket.as_deref()) => r,
        _ = leave => Ok(()),
    }
}

async fn reader(sw: &Swarm, idx: usize, mut rd: OwnedReadHalf, q: &Queue) -> anyhow::Result<()> {
    let spec = &sw.sc.peers[idx];
    let mut body = Vec::new();
    loop {
        let len = rd.read_u32().await? as usize;
        if len == 0 {
            continue;
        }
        if len > (1 << 20) + 64 {
            bail!("message too long");
        }
        body.resize(len, 0);
        rd.read_exact(&mut body).await?;
        let be = |i: usize| u32::from_be_bytes(body[i..i + 4].try_into().unwrap());
        match body[0] {
            4 if len >= 5 => sw.record_have(be(1)),
            5 => {
                for (byte_i, byte) in body[1..].iter().enumerate() {
                    for bit in 0..8 {
                        if byte & (0x80 >> bit) != 0 {
                            sw.record_have((byte_i * 8 + bit) as u32);
                        }
                    }
                }
            }
            6 if len >= 13 => {
                let (piece, begin, blen) = (be(1), be(5), be(9));
                let ok = !spec.watcher
                    && spec.have.get(piece as usize) == Some(&true)
                    && blen > 0
                    && blen <= 128 * 1024
                    && u64::from(begin) + u64::from(blen) <= u64::from(sw.piece_size(piece));
                let mut g = q.q.lock().unwrap();
                if ok && g.len() < 4096 {
                    g.push_back(Req {
                        piece,
                        begin,
                        len: blen,
                        due: Instant::now() + spec.rtt,
                    });
                    drop(g);
                    q.notify.notify_one();
                }
            }
            8 if len >= 13 => {
                let (piece, begin, blen) = (be(1), be(5), be(9));
                q.q.lock()
                    .unwrap()
                    .retain(|r| !(r.piece == piece && r.begin == begin && r.len == blen));
            }
            _ => {}
        }
    }
}

async fn writer(
    sw: &Swarm,
    idx: usize,
    mut wr: OwnedWriteHalf,
    q: &Queue,
    bucket: Option<&Bucket>,
) -> anyhow::Result<()> {
    let spec = &sw.sc.peers[idx];
    let mut hello = Vec::with_capacity(128);
    // Always a bitfield, all zeroes for the watcher, though BEP 3 lets a peer with nothing
    // leave it out: some clients then never tell that peer what they get.
    let mut bf = vec![0u8; spec.have.len().div_ceil(8)];
    for (i, _) in spec.have.iter().enumerate().filter(|(_, h)| **h) {
        bf[i / 8] |= 0x80 >> (i % 8);
    }
    hello.extend((bf.len() as u32 + 1).to_be_bytes());
    hello.push(5);
    hello.extend(bf);
    if spec.watcher {
        // Wants pieces, so the client keeps it and tells it each new one.
        hello.extend([0, 0, 0, 1, 2]);
    } else {
        // Unchoked from the start: these peers only give.
        hello.extend([0, 0, 0, 1, 1]);
    }
    wr.write_all(&hello).await?;

    let mut msg = Vec::new();
    loop {
        let req = loop {
            if let Some(r) = q.q.lock().unwrap().pop_front() {
                break r;
            }
            tokio::select! {
                _ = q.notify.notified() => {}
                _ = tokio::time::sleep(Duration::from_secs(30)) => wr.write_all(&[0, 0, 0, 0]).await?,
            }
        };
        tokio::time::sleep_until(req.due.into()).await;
        if let Some(b) = bucket {
            b.take(req.len).await;
        }
        if let Some(b) = &sw.line {
            b.take(req.len).await;
        }
        msg.clear();
        msg.extend((9 + req.len).to_be_bytes());
        msg.push(7);
        msg.extend(req.piece.to_be_bytes());
        msg.extend(req.begin.to_be_bytes());
        let at = msg.len();
        msg.resize(at + req.len as usize, 0);
        let off = u64::from(req.piece) * u64::from(sw.sc.piece_len) + u64::from(req.begin);
        data::fill(sw.seed, off, &mut msg[at..]);
        wr.write_all(&msg).await?;
        sw.record_block(idx, req.piece, req.begin, req.len);
    }
}

// ------------------------------------------------------------------ run

fn quantile(mut v: Vec<f64>, q: f64) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    Some(v[((v.len() - 1) as f64 * q).round() as usize])
}

fn r2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

async fn run(
    name: &str,
    dir: PathBuf,
    seed: u64,
    tracker_port: u16,
    peer_port: u16,
    dial: bool,
) -> anyhow::Result<()> {
    let sc =
        scenario::build(name, seed).with_context(|| format!("no scenario {name:?}, see `list`"))?;
    std::fs::create_dir_all(&dir)?;
    let tl = TcpListener::bind(("127.0.0.1", tracker_port))
        .await
        .context("tracker port")?;
    let announce = format!("http://127.0.0.1:{}/announce", tl.local_addr()?.port());
    let file_name = format!("Moonforge-{name}-{seed}.bin");
    let (torrent, info_hash) = data::torrent(seed, &file_name, sc.size, sc.piece_len, &announce);
    let torrent_path = dir.join("bench.torrent");
    std::fs::write(&torrent_path, torrent)?;

    let n = sc.pieces();
    let mut stats = Stats {
        missing: Vec::with_capacity(n),
        complete_at: vec![None; n],
        last_peer: vec![None; n],
        senders: vec![Vec::new(); n],
        have_at: vec![None; n],
        per_peer: vec![0; sc.peers.len()],
        connections: vec![0; sc.peers.len()],
        ..Default::default()
    };
    for p in 0..n {
        let len =
            (sc.size - p as u64 * u64::from(sc.piece_len)).min(u64::from(sc.piece_len)) as u32;
        let blocks = len.div_ceil(BLOCK);
        stats.sent_blocks.push(vec![false; blocks as usize]);
        stats.missing.push(blocks);
    }
    let sw = Arc::new(Swarm {
        line: sc.line_cap.map(Bucket::new),
        sc,
        seed,
        info_hash,
        peer_port,
        dial,
        client_port: OnceLock::new(),
        t0: OnceLock::new(),
        stats: Mutex::new(stats),
    });
    for i in 0..sw.sc.peers.len() {
        let l = TcpListener::bind(sw.addr(i))
            .await
            .with_context(|| format!("peer {}", sw.addr(i)))?;
        tokio::spawn(peer_listener(sw.clone(), i, l));
        if dial {
            tokio::spawn(dialer(sw.clone(), i));
        }
    }
    tokio::spawn(tracker(sw.clone(), tl));
    println!("ready {}", torrent_path.display());

    let started = Instant::now();
    let mut last_print = Instant::now();
    let reason = loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let Some(t) = sw.elapsed() else {
            if started.elapsed() > Duration::from_secs(180) {
                break "no-client";
            }
            continue;
        };
        let s = sw.stats.lock().unwrap();
        if last_print.elapsed() >= Duration::from_secs(5) {
            last_print = Instant::now();
            eprintln!(
                "{t:6.1}s  sent {:5} MiB  pieces {:4}/{n}  haves {:4}",
                s.bytes_sent >> 20,
                s.completed,
                s.haves
            );
        }
        if s.haves == n {
            break "have";
        }
        // A client that tells no one what it has: the last block sent, plus some time.
        if s.completed == n
            && s.last_complete
                .is_some_and(|l| l.elapsed() > Duration::from_secs(15))
        {
            break "sent";
        }
        if t > sw.sc.timeout {
            break "timeout";
        }
    };

    let s = sw.stats.lock().unwrap();
    let sc = &sw.sc;
    // A piece is done when the client says so; if it never does, when its last block was sent.
    let done: Vec<Option<f64>> = (0..n).map(|p| s.have_at[p].or(s.complete_at[p])).collect();
    let got: Vec<f64> = done.iter().flatten().copied().collect();
    let all = got.len() == n;
    let rare = sc.rare();
    let rare_done: Vec<f64> = rare.iter().filter_map(|&p| done[p]).collect();
    let gone = sc.rare_gone_at();
    let size = sc.size as f64;
    // Line speed, or all peers there from the start together if that is less.
    let peers_rate: Option<f64> = sc
        .peers
        .iter()
        .filter(|p| !p.watcher && p.join == 0.0)
        .map(|p| p.rate)
        .sum();
    let best = match (sc.line_cap, peers_rate) {
        (Some(c), Some(p)) => Some(c.min(p)),
        (c, p) => c.or(p),
    };
    let result = json!({
        "scenario": sc.name,
        "about": sc.about,
        "seed": seed,
        "size_bytes": sc.size,
        "piece_bytes": sc.piece_len,
        "pieces": n,
        "line_cap_bytes_s": sc.line_cap,
        "end": reason,
        "finish_s": if all { got.iter().copied().reduce(f64::max).map(r2) } else { None },
        "first_block_s": s.first_block.map(r2),
        "t50_s": quantile(got.clone(), 0.5).filter(|_| got.len() * 2 >= n).map(r2),
        "t90_s": quantile(got.clone(), 0.9).filter(|_| got.len() * 10 >= n * 9).map(r2),
        "pieces_done": got.len(),
        "haves_seen": s.haves,
        "rare_pieces": rare.len(),
        "rare_done_s": if rare_done.len() == rare.len() && !rare.is_empty() { rare_done.iter().copied().reduce(f64::max).map(r2) } else { None },
        "rare_gone_at_s": gone,
        "rare_before_gone": gone.map(|g| rare_done.iter().filter(|&&t| t <= g).count()),
        "bytes_sent": s.bytes_sent,
        "waste_pct": r2((s.bytes_sent as f64 - size).max(0.0) / size * 100.0),
        // Line speed, or all peers there from the start together if that is less.
        "best_possible_s": best.map(|b| r2(size / b)),
        "per_peer": sc.peers.iter().enumerate().map(|(i, p)| json!({
            "label": p.label, "rate": p.rate, "rtt_ms": p.rtt.as_millis() as u64,
            "join": p.join, "leave": p.leave, "pieces": p.have.iter().filter(|h| **h).count(),
            "sent": s.per_peer[i], "connections": s.connections[i],
        })).collect::<Vec<_>>(),
        "piece_done_s": done.iter().map(|d| d.map(r2)).collect::<Vec<_>>(),
        "piece_last_peer": s.last_peer,
        "piece_senders": s.senders,
    });
    std::fs::write(dir.join("result.json"), serde_json::to_vec_pretty(&result)?)?;
    println!("done {reason}");
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("list") => {
            for (n, about) in scenario::NAMES {
                println!("{n:10} {about}");
            }
            Ok(())
        }
        Some("run") => {
            let name = args.next().context("SCENARIO")?;
            let (mut dir, mut seed, mut tport, mut pport, mut dial) =
                (None, 1u64, 0u16, 26881u16, true);
            while let Some(a) = args.next() {
                if a == "--listen" {
                    dial = false;
                    continue;
                }
                let v = args.next().with_context(|| format!("{a} needs a value"))?;
                match a.as_str() {
                    "--dir" => dir = Some(PathBuf::from(v)),
                    "--seed" => seed = v.parse()?,
                    "--tracker-port" => tport = v.parse()?,
                    "--peer-port" => pport = v.parse()?,
                    _ => bail!("unknown option {a}"),
                }
            }
            let dir = dir.context("--dir DIR")?;
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?
                .block_on(run(&name, dir, seed, tport, pport, dial))
        }
        _ => {
            eprintln!(
                "usage: swarmbench list | swarmbench run SCENARIO --dir DIR [--seed N] [--tracker-port P] [--peer-port P] [--listen]"
            );
            std::process::exit(2);
        }
    }
}
