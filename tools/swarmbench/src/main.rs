//! A made-up swarm on localhost, to race torrent clients on the same terms.
//!
//!     swarmbench list
//!     swarmbench dump RECORDING      (a swarm recording from `membrane --record-swarm`, as text)
//!     swarmbench fit RECORDING...    (what the recorded swarms were like, as a profile; see fit.rs)
//!     swarmbench replay RECORDING    (the recorded peers, as `run replay:RECORDING` plays them)
//!     swarmbench probe [--lookups N] [--hashes FILE] [--out FILE]
//!                                    (the real DHT from this network, to fit dht.rs; see probe.rs)
//!     swarmbench run SCENARIO --dir DIR [--seed N] [--tracker-port P] [--peer-port P] [--listen]
//!                             [--client-dir DIR]
//!
//! `run` writes DIR/bench.torrent (made-up content from the seed), starts an HTTP tracker on
//! 127.0.0.1 and one peer per scenario peer on 127.0.1.x, prints `ready PATH MAGNET [up=BYTES_S]` and waits
//! for a client to download the torrent. The peers connect to the client, at the port it
//! announces (Transmission won't connect to loopback addresses itself); with `--listen` the
//! tracker hands them out and the client connects instead. Each peer serves the pieces it has,
//! a block one round trip after its request, at its own speed, and all of them together at
//! most the scenario's line speed (the same cap for every client). Peers join and leave on the
//! scenario's clock, which starts at the client's first handshake, so a client's own start-up
//! time doesn't count.
//!
//! Depending on the scenario, peers also: download from the client (and choke it unless it
//! uploads to them, tit for tat), trade pieces among themselves, hand out the metadata to a
//! client that has only a magnet link, stall, come and go, or send wrong data. When the client
//! is the seed (`--client-dir` gets the content), the peers start with nothing.
//!
//! What the swarm sees is the result, whatever the client: when each piece's last block was
//! sent and when the client said it had the piece (HAVE, sent to the watcher peer at least),
//! what the client uploaded, and when the peers had what they wanted.
//! In the `dht-*` scenarios the client gets a magnet link with no tracker and finds the peers on
//! a made-up DHT (dht.rs); `ready` then also prints `dht=NODES`, the nodes to start from.
//! In the `utp-*` scenarios the peers speak only uTP, behind a relay that models the line
//! (utp.rs).
//! In `seed12` nobody connects to the client (CGNAT): the tracker hands out the peers and the
//! client dials them; the run ends when it has its copy and has uploaded 1.2 times what it got.
//!
//! Writes DIR/result.json and prints `done`. Nothing leaves the machine (`probe` aside).

#![recursion_limit = "256"]

mod data;
mod dht;
mod fit;
mod probe;
mod recording;
mod scenario;
mod utp;

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use data::Rng;
use scenario::{Chokes, PeerSpec, Scenario};
use serde_json::json;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, mpsc};

const BLOCK: u32 = 16384;
/// The made-up DHT's nodes listen on this port, each on an address of its own.
const DHT_PORT: u16 = 6881;
/// A replayed recording's torrent is cut to this size (real speeds, real time).
const REPLAY_MIB: u64 = 256;
/// Receive buffer of a peer's connection when the client's upload is capped (the kernel
/// doubles it). With 20 or so peers that is about 0.2 s of a 1 MiB/s upload in flight, like
/// a home router's queue.
const UP_BUFFER: u32 = 8 * 1024;

/// A token bucket; a sender books its bytes and waits until they are paid for, so senders
/// are served in the order they asked.
struct Bucket {
    rate: f64,
    burst: f64,
    st: Mutex<(f64, Instant)>,
    /// Capacity left unused: when it happened and how many seconds of the rate it was.
    idle: Mutex<Vec<(Instant, f64)>>,
}

impl Bucket {
    fn new(rate: f64) -> Self {
        let burst = (rate * 0.05).max(f64::from(2 * BLOCK));
        Self {
            rate,
            burst,
            st: Mutex::new((burst, Instant::now())),
            idle: Mutex::new(Vec::new()),
        }
    }

    async fn take(&self, n: u32) {
        let wait = {
            let mut g = self.st.lock().unwrap();
            let now = Instant::now();
            let filled = g.0 + now.duration_since(g.1).as_secs_f64() * self.rate;
            if filled > self.burst + 1.0 {
                self.idle
                    .lock()
                    .unwrap()
                    .push((g.1, (filled - self.burst) / self.rate));
            }
            g.0 = filled.min(self.burst);
            g.1 = now;
            g.0 -= f64::from(n);
            if g.0 < 0.0 { -g.0 / self.rate } else { 0.0 }
        };
        if wait > 0.0 {
            tokio::time::sleep(Duration::from_secs_f64(wait)).await;
        }
    }

    /// What a trading peer sends this tick, without waiting: all of `want` while the bucket
    /// isn't in debt, booked like `take` (so the client's next blocks wait their share), and
    /// nothing while it is. The line ends up split between the client and the traders by how
    /// much each offers, as TCP flows share a line.
    fn grab(&self, want: f64) -> f64 {
        let mut g = self.st.lock().unwrap();
        let now = Instant::now();
        g.0 = (g.0 + now.duration_since(g.1).as_secs_f64() * self.rate).min(self.burst);
        g.1 = now;
        if g.0 <= 0.0 {
            return 0.0;
        }
        g.0 -= want;
        want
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
    /// Bytes the client uploaded to the peers, in all and per peer.
    client_up: u64,
    client_up_per_peer: Vec<u64>,
    /// Pieces some peer has; when they first made a whole copy, and the client's upload then.
    union: Vec<bool>,
    union_count: usize,
    copy_at: Option<f64>,
    client_up_at_copy: Option<u64>,
    /// When each peer that wants pieces had them all.
    peer_done: Vec<Option<f64>>,
    meta_sent: Vec<bool>,
    /// Hash requests answered and refused (BEP 52).
    hashes_sent: u64,
    hashes_rejected: u64,
    metadata_at: Option<f64>,
    /// Blocks sent wrong, and when the first wrong piece was whole at the client.
    bad_bytes: u64,
    bad_blocks: Vec<Vec<bool>>,
    first_bad_piece: Option<f64>,
    bad_bytes_after_first: u64,
    tft_checks: u64,
    tft_unchoked: u64,
    /// Bytes the peers that want pieces got, from the client and from each other.
    leech_got: u64,
    /// When the client had its whole copy and had uploaded as much as it got, and the
    /// scenario's ratio (`Scenario::ratio`).
    ratio_1_at: Option<f64>,
    ratio_at: Option<f64>,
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
    t0_unix: OnceLock<f64>,
    line: Option<Bucket>,
    /// The client's upload line (peers read from it no faster).
    up_line: Option<Bucket>,
    /// The uTP scenarios' network (its links take the place of `line` and `up_line`).
    net: Option<Arc<utp::Net>>,
    buckets: Vec<Option<Bucket>>,
    /// Each peer's download line (`PeerSpec::takes`).
    takes: Vec<Option<Bucket>>,
    peers: Vec<PeerState>,
    /// How many scenario peers have each piece now.
    counts: Mutex<Vec<u16>>,
    /// The info dictionary, for metadata requests.
    info: Vec<u8>,
    /// A v2 torrent's Merkle tree from the piece layer up, for hash requests (BEP 52).
    tree: Vec<Vec<[u8; 32]>>,
    stats: Mutex<Stats>,
}

impl Swarm {
    fn elapsed(&self) -> Option<f64> {
        self.t0.get().map(|t| t.elapsed().as_secs_f64())
    }

    fn present(&self, p: &PeerSpec) -> bool {
        let t = self.elapsed().unwrap_or(0.0);
        p.join <= t
            && p.leave.is_none_or(|l| t < l)
            && p.cycle
                .is_none_or(|(on, off)| (t - p.join) % (on + off) < on)
    }

    /// How long until the peer leaves, or goes away for a while.
    fn leave_in(&self, p: &PeerSpec) -> Option<Duration> {
        let t = self.elapsed().unwrap_or(0.0);
        let away = p.cycle.map(|(on, off)| on - (t - p.join) % (on + off));
        let gone = p.leave.map(|l| l - t);
        let d = match (away, gone) {
            (Some(a), Some(g)) => Some(a.min(g)),
            (a, g) => a.or(g),
        };
        d.map(|d| Duration::from_secs_f64(d.max(0.0)))
    }

    /// With the client's upload capped, a peer's receive buffer is how much of the client's
    /// upload can be on its way to it: loopback's default held the client's requests behind
    /// more than a second of its own data, far more than a real line's queue.
    fn small_buffers(&self, sock: &tokio::net::TcpSocket) {
        if self.sc.up_cap.is_some() {
            let _ = sock.set_recv_buffer_size(UP_BUFFER);
        }
    }

    fn record_upload(&self, peer: usize, len: u32) {
        let mut s = self.stats.lock().unwrap();
        s.client_up += u64::from(len);
        s.client_up_per_peer[peer] += u64::from(len);
    }

    fn piece_size(&self, piece: u32) -> u32 {
        let off = u64::from(piece) * u64::from(self.sc.piece_len);
        (self.sc.size - off).min(u64::from(self.sc.piece_len)) as u32
    }

    fn record_block(&self, peer: usize, piece: u32, begin: u32, len: u32, bad: bool) {
        let now = self.elapsed().unwrap_or(0.0);
        let mut s = self.stats.lock().unwrap();
        s.bytes_sent += u64::from(len);
        if bad {
            s.bad_bytes += u64::from(len);
            if s.first_bad_piece.is_some() {
                s.bad_bytes_after_first += u64::from(len);
            }
            let p = piece as usize;
            if let Some(x) = s.bad_blocks[p].get_mut((begin / BLOCK) as usize) {
                *x = true;
            }
            if s.first_bad_piece.is_none() && s.bad_blocks[p].iter().all(|x| *x) {
                s.first_bad_piece = Some(now);
            }
        }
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
                    && !p.rival
                    && !p.web
                    && sw.present(p)
                    && let SocketAddr::V4(a) = sw.addr(i)
                {
                    compact.extend(a.ip().octets());
                    compact.extend(a.port().to_be_bytes());
                }
            }
            let body = data::B::Dict(vec![
                ("interval", data::B::Int(sw.sc.announce_s)),
                ("min interval", data::B::Int(sw.sc.announce_s)),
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

// ------------------------------------------------------------------ web seed

/// A web seed (BEP 19): an HTTP/1.1 server with the one file at `path`, answering byte
/// ranges one round trip after each request, at its speed and the line's. What it sends
/// counts like a peer's blocks (it starts the clock too, if it comes first).
async fn web_seed(sw: Arc<Swarm>, idx: usize, l: TcpListener, path: String) {
    loop {
        let Ok((s, _)) = l.accept().await else {
            continue;
        };
        let (sw, path) = (sw.clone(), path.clone());
        tokio::spawn(async move {
            let _ = serve_http(&sw, idx, s, &path).await;
        });
    }
}

async fn serve_http(sw: &Swarm, idx: usize, mut s: TcpStream, path: &str) -> anyhow::Result<()> {
    s.set_nodelay(true)?;
    let spec = &sw.sc.peers[idx];
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        // One request (keep-alive: the next follows on the same connection).
        let end = loop {
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break i + 4;
            }
            if buf.len() > 16384 {
                bail!("request too long");
            }
            let n = s.read(&mut chunk).await?;
            if n == 0 {
                return Ok(());
            }
            buf.extend_from_slice(&chunk[..n]);
        };
        let head = String::from_utf8_lossy(&buf[..end]).into_owned();
        buf.drain(..end);
        sw.t0.get_or_init(Instant::now);
        let mut lines = head.lines();
        let target = lines.next().and_then(|l| l.split(' ').nth(1)).unwrap_or("");
        if target != path {
            s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                .await?;
            continue;
        }
        let size = sw.sc.size;
        let range = lines
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case("range"))
            .and_then(|(_, v)| v.trim().strip_prefix("bytes="))
            .and_then(|r| r.split_once('-'))
            .and_then(|(a, b)| Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?)));
        let (from, to, status) = match range {
            Some((a, b)) if a <= b && b < size => (a, b + 1, "206 Partial Content"),
            Some(_) => {
                s.write_all(b"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\n\r\n")
                    .await?;
                continue;
            }
            None => (0, size, "200 OK"),
        };
        let mut hdr = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n",
            to - from
        );
        if range.is_some() {
            hdr += &format!("Content-Range: bytes {from}-{}/{size}\r\n", to - 1);
        }
        hdr += "\r\n";
        tokio::time::sleep(spec.rtt).await;
        s.write_all(hdr.as_bytes()).await?;
        // Block by block, so the swarm counts what it sent like any peer's blocks.
        let plen = u64::from(sw.sc.piece_len);
        let mut off = from;
        let mut data = vec![0u8; BLOCK as usize];
        while off < to {
            let next = ((off / u64::from(BLOCK)) + 1) * u64::from(BLOCK);
            let len = (next.min(to) - off) as u32;
            if let Some(b) = &sw.buckets[idx] {
                b.take(len).await;
            }
            if let Some(b) = &sw.line {
                b.take(len).await;
            }
            let d = &mut data[..len as usize];
            data::fill(sw.seed, off, d);
            s.write_all(d).await?;
            let (piece, begin) = ((off / plen) as u32, (off % plen) as u32);
            sw.record_block(idx, piece, begin, len, false);
            off += u64::from(len);
        }
    }
}

// ------------------------------------------------------------------ peers

struct Req {
    piece: u32,
    begin: u32,
    len: u32,
    due: Instant,
}

/// One connection between a scenario peer and the client.
struct Conn {
    /// Messages to the client, written in order by the connection's writer.
    tx: mpsc::UnboundedSender<Vec<u8>>,
    /// Blocks the client asked for, waiting their turn.
    q: Mutex<VecDeque<Req>>,
    notify: Notify,
    /// We choke the client (tit for tat): its requests are dropped.
    choking: AtomicBool,
    /// The client chokes us.
    choked: AtomicBool,
    /// What the client says it has (bitfield and HAVEs on this connection).
    client_have: Mutex<Vec<bool>>,
    /// Blocks we asked the client for and still wait on.
    asked: Mutex<HashSet<(u32, u32)>>,
    /// The client's id for metadata messages (BEP 9), from its extension handshake.
    client_ut_metadata: Mutex<Option<u8>>,
    wake: Notify,
}

/// What a scenario peer knows across its connections.
struct PeerState {
    have: Mutex<Vec<bool>>,
    /// Blocks of pieces it is getting from the client.
    partial: Mutex<HashMap<u32, Vec<bool>>>,
    /// Pieces it is getting from another trading peer.
    incoming: Mutex<HashSet<u32>>,
    /// Bytes the client sent it, with when (the last 10 s or so).
    recv_log: Mutex<VecDeque<(Instant, u32)>>,
    conns: Mutex<Vec<Arc<Conn>>>,
    rng: Mutex<Rng>,
    next_stall: Mutex<Option<Instant>>,
}

fn msg(id: u8, payload: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(5 + payload.len());
    m.extend((payload.len() as u32 + 1).to_be_bytes());
    m.push(id);
    m.extend(payload);
    m
}

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_be_bytes()).collect()
}

/// Our id for metadata messages in our extension handshake.
const OUR_UT_METADATA: u8 = 3;
const META_PIECE: usize = 16384;

impl Swarm {
    /// A scenario peer got a whole piece (from the client or another peer).
    fn peer_got_piece(&self, idx: usize, piece: u32) {
        let p = piece as usize;
        let complete = {
            let mut h = self.peers[idx].have.lock().unwrap();
            if h[p] {
                return;
            }
            h[p] = true;
            h.iter().all(|x| *x)
        };
        self.peers[idx].partial.lock().unwrap().remove(&piece);
        self.counts.lock().unwrap()[p] += 1;
        let have = msg(4, &piece.to_be_bytes());
        for c in self.peers[idx].conns.lock().unwrap().iter() {
            let _ = c.tx.send(have.clone());
            c.wake.notify_one();
        }
        let now = self.elapsed().unwrap_or(0.0);
        let mut s = self.stats.lock().unwrap();
        if !s.union[p] {
            s.union[p] = true;
            s.union_count += 1;
            if s.union_count == s.union.len() {
                s.copy_at = Some(now);
                s.client_up_at_copy = Some(s.client_up);
            }
        }
        if complete {
            s.peer_done[idx] = Some(now);
        }
        if self.sc.peers[idx].wants {
            s.leech_got += u64::from(self.piece_size(piece));
        }
    }

    fn rarity(&self, p: usize) -> u16 {
        self.counts.lock().unwrap()[p]
    }

    fn meta_sent(&self, piece: usize) {
        let now = self.elapsed().unwrap_or(0.0);
        let mut s = self.stats.lock().unwrap();
        if let Some(m) = s.meta_sent.get_mut(piece) {
            *m = true;
        }
        if s.metadata_at.is_none() && s.meta_sent.iter().all(|m| *m) {
            s.metadata_at = Some(now);
        }
    }
}

async fn peer_listener(sw: Arc<Swarm>, idx: usize, l: TcpListener) {
    loop {
        let Ok((s, _)) = l.accept().await else {
            continue;
        };
        let sw = sw.clone();
        tokio::spawn(async move {
            let _ = serve(sw, idx, s, false).await;
        });
    }
}

/// Connects the peer to the client whenever it is in the swarm and not connected.
async fn dialer(sw: Arc<Swarm>, idx: usize) {
    let spec = &sw.sc.peers[idx];
    loop {
        let wait = match (sw.client_port.get(), sw.elapsed()) {
            (Some(port), t) if sw.present(spec) => {
                let sock = tokio::net::TcpSocket::new_v4().unwrap();
                sw.small_buffers(&sock);
                let ok = async {
                    sock.bind(SocketAddr::new(sw.addr(idx).ip(), 0))?;
                    let s = sock
                        .connect(SocketAddr::from((Ipv4Addr::LOCALHOST, *port)))
                        .await?;
                    serve(sw.clone(), idx, s, true).await
                }
                .await;
                // Not yet taken (the client may still be adding the torrent), or a peer that
                // comes back after a while: try again soon.
                if (ok.is_err() && t.is_none()) || spec.cycle.is_some() {
                    0.5
                } else {
                    5.0
                }
            }
            (_, Some(t)) if spec.leave.is_some_and(|l| t >= l) => return,
            (_, Some(t)) if spec.join > t => (spec.join - t).min(1.0),
            _ => 0.2,
        };
        tokio::time::sleep(Duration::from_secs_f64(wait)).await;
    }
}

type Rd = Box<dyn AsyncRead + Unpin + Send>;
type Wr = Box<dyn AsyncWrite + Unpin + Send>;

async fn serve(sw: Arc<Swarm>, idx: usize, s: TcpStream, outgoing: bool) -> anyhow::Result<()> {
    s.set_nodelay(true)?;
    if sw.sc.peers[idx].drops > 0.0 {
        // Closing then resets the connection (RST) instead of ending it in order. A zero
        // linger doesn't block on drop, which is what the deprecation warns of.
        #[allow(deprecated)]
        s.set_linger(Some(Duration::ZERO))?;
    }
    let (rd, wr) = s.into_split();
    serve_halves(sw, idx, Box::new(rd), Box::new(wr), outgoing).await
}

/// Takes the client's uTP connections to peer `idx`.
async fn utp_listener(sw: Arc<Swarm>, idx: usize, sock: Arc<librqbit_utp::UtpSocketUdp>) {
    loop {
        let Ok(s) = sock.accept().await else {
            continue;
        };
        let sw = sw.clone();
        tokio::spawn(async move {
            let (rd, wr) = s.split();
            let _ = serve_halves(sw, idx, Box::new(rd), Box::new(wr), false).await;
        });
    }
}

async fn serve_halves(
    sw: Arc<Swarm>,
    idx: usize,
    mut rd: Rd,
    mut wr: Wr,
    outgoing: bool,
) -> anyhow::Result<()> {
    let mut ours = Vec::with_capacity(68);
    ours.push(19);
    ours.extend(b"BitTorrent protocol");
    let spec = &sw.sc.peers[idx];
    let mut reserved = [0u8; 8];
    if sw.sc.magnet || spec.reqq.is_some() {
        reserved[5] |= 0x10;
    }
    if spec.fast {
        reserved[7] |= 0x04;
    }
    if sw.sc.version != data::Version::V1 {
        // Speaks v2 (BEP 52): answers hash requests.
        reserved[7] |= 0x10;
    }
    ours.extend(reserved);
    ours.extend(sw.info_hash);
    ours.extend(b"-SB0001-");
    ours.extend(format!("{idx:012}").bytes());
    if outgoing {
        wr.write_all(&ours).await?;
    }
    let mut hs = [0u8; 68];
    tokio::time::timeout(Duration::from_secs(10), rd.read_exact(&mut hs)).await??;
    if hs[0] != 19 || &hs[1..20] != b"BitTorrent protocol" || hs[28..48] != sw.info_hash {
        bail!("not our torrent");
    }
    if !outgoing {
        wr.write_all(&ours).await?;
    }
    sw.t0.get_or_init(Instant::now);
    if !sw.present(spec) {
        return Ok(());
    }
    sw.stats.lock().unwrap().connections[idx] += 1;
    let leave_in = sw.leave_in(spec);
    let (tx, rx) = mpsc::unbounded_channel();
    let conn = Arc::new(Conn {
        tx,
        q: Mutex::new(VecDeque::new()),
        notify: Notify::new(),
        choking: AtomicBool::new(!matches!(spec.chokes, Chokes::Never)),
        choked: AtomicBool::new(true),
        client_have: Mutex::new(vec![false; sw.sc.pieces()]),
        asked: Mutex::new(HashSet::new()),
        client_ut_metadata: Mutex::new(None),
        wake: Notify::new(),
    });
    sw.peers[idx].conns.lock().unwrap().push(conn.clone());
    hello(&sw, idx, &conn);
    let leave = async {
        match leave_in {
            Some(d) => tokio::time::sleep(d).await,
            None => std::future::pending().await,
        }
    };
    let r = tokio::select! {
        r = reader(&sw, idx, rd, &conn) => r,
        r = writer(wr, rx) => r,
        r = blocks(&sw, idx, &conn) => r,
        r = requester(&sw, idx, &conn) => r,
        r = tit_for_tat(&sw, idx, &conn) => r,
        r = choker(&sw, idx, &conn) => r,
        _ = leave => Ok(()),
    };
    sw.peers[idx]
        .conns
        .lock()
        .unwrap()
        .retain(|c| !Arc::ptr_eq(c, &conn));
    // Pieces it was getting from the client on this connection can be asked for again.
    let asked: Vec<u32> = conn.asked.lock().unwrap().iter().map(|(p, _)| *p).collect();
    let mut partial = sw.peers[idx].partial.lock().unwrap();
    for p in asked {
        partial.remove(&p);
    }
    r
}

/// Bitfield, interest, unchoke, extension handshake: the first messages to the client.
fn hello(sw: &Swarm, idx: usize, conn: &Conn) {
    let spec = &sw.sc.peers[idx];
    // Always a bitfield, all zeroes for the watcher, though BEP 3 lets a peer with nothing
    // leave it out: some clients then never tell that peer what they get.
    let have = sw.peers[idx].have.lock().unwrap();
    let mut bf = vec![0u8; have.len().div_ceil(8)];
    for (i, _) in have.iter().enumerate().filter(|(_, h)| **h) {
        bf[i / 8] |= 0x80 >> (i % 8);
    }
    drop(have);
    let _ = conn.tx.send(msg(5, &bf));
    if sw.sc.magnet || spec.reqq.is_some() {
        let mut m = Vec::new();
        let mut d = Vec::new();
        if sw.sc.magnet {
            m.push(("ut_metadata", data::B::Int(OUR_UT_METADATA.into())));
            d.push(("metadata_size", data::B::Int(sw.info.len() as i64)));
        }
        d.insert(0, ("m", data::B::Dict(m)));
        if let Some(q) = spec.reqq {
            d.push(("reqq", data::B::Int(q.into())));
        }
        let mut p = vec![0u8];
        p.extend(data::B::Dict(d).to_vec());
        let _ = conn.tx.send(msg(20, &p));
    }
    if spec.watcher || spec.wants {
        // Wants pieces, so the client keeps it and tells it each new one.
        let _ = conn.tx.send(msg(2, &[]));
    }
    if !spec.watcher && matches!(spec.chokes, Chokes::Never) {
        // Unchoked from the start (tit-for-tat peers too, for their first 10 s).
        let _ = conn.tx.send(msg(1, &[]));
    }
}

async fn reader(sw: &Swarm, idx: usize, mut rd: Rd, conn: &Conn) -> anyhow::Result<()> {
    let spec = &sw.sc.peers[idx];
    let st = &sw.peers[idx];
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
            0 => {
                conn.choked.store(true, Ordering::Relaxed);
                // Requests die with a choke (BEP 3).
                let asked: Vec<(u32, u32)> = conn.asked.lock().unwrap().drain().collect();
                let mut partial = st.partial.lock().unwrap();
                for (p, _) in asked {
                    partial.remove(&p);
                }
            }
            1 => {
                conn.choked.store(false, Ordering::Relaxed);
                conn.wake.notify_one();
            }
            4 if len >= 5 => {
                let p = be(1);
                sw.record_have(p);
                if let Some(h) = conn.client_have.lock().unwrap().get_mut(p as usize) {
                    *h = true;
                }
                conn.wake.notify_one();
            }
            5 => {
                let mut ch = conn.client_have.lock().unwrap();
                for (byte_i, byte) in body[1..].iter().enumerate() {
                    for bit in 0..8 {
                        let p = byte_i * 8 + bit;
                        if byte & (0x80 >> bit) != 0 {
                            sw.record_have(p as u32);
                            if let Some(h) = ch.get_mut(p) {
                                *h = true;
                            }
                        }
                    }
                }
                drop(ch);
                conn.wake.notify_one();
            }
            // HAVE ALL (fast extension, BEP 6)
            14 => {
                let mut ch = conn.client_have.lock().unwrap();
                for (p, h) in ch.iter_mut().enumerate() {
                    sw.record_have(p as u32);
                    *h = true;
                }
                drop(ch);
                conn.wake.notify_one();
            }
            6 if len >= 13 => {
                let (piece, begin, blen) = (be(1), be(5), be(9));
                let ok = !spec.watcher
                    && !conn.choking.load(Ordering::Relaxed)
                    && st.have.lock().unwrap().get(piece as usize) == Some(&true)
                    && blen > 0
                    && blen <= 128 * 1024
                    && u64::from(begin) + u64::from(blen) <= u64::from(sw.piece_size(piece));
                let mut g = conn.q.lock().unwrap();
                let room = g.len() < spec.reqq.map_or(4096, |q| q as usize);
                if !(ok && room) {
                    drop(g);
                    if spec.fast && !spec.watcher {
                        reject(conn, piece, begin, blen);
                    }
                } else {
                    let extra = if spec.jitter.is_zero() {
                        Duration::ZERO
                    } else {
                        spec.jitter.mul_f64(st.rng.lock().unwrap().f64())
                    };
                    g.push_back(Req {
                        piece,
                        begin,
                        len: blen,
                        // On uTP the network's relay holds the round trip.
                        due: Instant::now()
                            + if sw.net.is_some() {
                                Duration::ZERO
                            } else {
                                spec.rtt
                            }
                            + extra,
                    });
                    drop(g);
                    conn.notify.notify_one();
                }
            }
            // A block from the client.
            7 if len >= 9 => {
                let (piece, begin) = (be(1), be(5));
                let blen = (len - 9) as u32;
                if let Some(b) = &sw.up_line {
                    // Reading slower is what limits the client's upload.
                    b.take(blen).await;
                }
                if let Some(b) = &sw.takes[idx] {
                    // And the peer's own download line, shared with what it trades.
                    b.take(blen).await;
                }
                sw.record_upload(idx, blen);
                st.recv_log
                    .lock()
                    .unwrap()
                    .push_back((Instant::now(), blen));
                conn.asked.lock().unwrap().remove(&(piece, begin));
                let whole = {
                    let mut partial = st.partial.lock().unwrap();
                    let blocks = sw.piece_size(piece).div_ceil(BLOCK) as usize;
                    let e = partial.entry(piece).or_insert_with(|| vec![false; blocks]);
                    if let Some(x) = e.get_mut((begin / BLOCK) as usize) {
                        *x = true;
                    }
                    e.iter().all(|x| *x)
                };
                if whole {
                    sw.peer_got_piece(idx, piece);
                }
                conn.wake.notify_one();
            }
            8 if len >= 13 => {
                let (piece, begin, blen) = (be(1), be(5), be(9));
                let mut q = conn.q.lock().unwrap();
                let before = q.len();
                q.retain(|r| !(r.piece == piece && r.begin == begin && r.len == blen));
                let cancelled = q.len() < before;
                drop(q);
                // A fast peer answers a cancel with a reject (as libtorrent does).
                if cancelled && spec.fast {
                    reject(conn, piece, begin, blen);
                }
            }
            20 if len >= 2 => on_extended(sw, conn, &body[1..]),
            // HASH REQUEST (BEP 52): root, base layer, index, length, proof layers.
            21 if len >= 49 => {
                let m = hashes(sw, &body[1..49]);
                {
                    let mut s = sw.stats.lock().unwrap();
                    if m[4] == 22 {
                        s.hashes_sent += 1;
                    } else {
                        s.hashes_rejected += 1;
                    }
                }
                let _ = conn.tx.send(m);
            }
            _ => {}
        }
    }
}

/// The answer to a hash request: HASHES with the piece layer's range and its proof, as
/// libtorrent gives it (the uncles from the range's own subtree up to `proof_layers`), or
/// HASH REJECT. Only ranges of the piece layer, as Membrane asks.
fn hashes(sw: &Swarm, req: &[u8]) -> Vec<u8> {
    let be = |i: usize| u32::from_be_bytes(req[i..i + 4].try_into().unwrap());
    let (base, index, count, proof) = (be(32), be(36), be(40), be(44));
    let piece_levels = (sw.sc.piece_len / BLOCK).trailing_zeros();
    let tree = &sw.tree;
    let ok = !tree.is_empty()
        && req[..32] == tree.last().unwrap()[0]
        && base == piece_levels
        && count.is_power_of_two()
        && (2..=512).contains(&count)
        && (count as usize) <= tree[0].len()
        && index.is_multiple_of(count)
        && (index as usize) < tree[0].len()
        && (proof as usize) < tree.len() - 1;
    if !ok {
        return msg(23, req);
    }
    let mut out = req.to_vec();
    let from = index as usize;
    for h in &tree[0][from..from + count as usize] {
        out.extend(h);
    }
    for level in count.trailing_zeros()..=proof {
        out.extend(tree[level as usize][(from >> level) ^ 1]);
    }
    msg(22, &out)
}

/// Extension messages (BEP 10): the client's handshake, and metadata requests (BEP 9).
fn on_extended(sw: &Swarm, conn: &Conn, b: &[u8]) {
    let Some((v, used)) = data::decode(&b[1..]) else {
        return;
    };
    let _ = used;
    if b[0] == 0 {
        let id = v
            .get("m")
            .and_then(|m| m.get("ut_metadata"))
            .and_then(data::V::int);
        *conn.client_ut_metadata.lock().unwrap() = id.and_then(|i| u8::try_from(i).ok());
        return;
    }
    if b[0] != OUR_UT_METADATA || !sw.sc.magnet {
        return;
    }
    let Some(their) = *conn.client_ut_metadata.lock().unwrap() else {
        return;
    };
    let (Some(0), Some(piece)) = (
        v.get("msg_type").and_then(data::V::int),
        v.get("piece").and_then(data::V::int),
    ) else {
        return;
    };
    let piece = piece as usize;
    let start = piece * META_PIECE;
    if start >= sw.info.len() {
        return;
    }
    let end = (start + META_PIECE).min(sw.info.len());
    let mut p = vec![their];
    p.extend(
        data::B::Dict(vec![
            ("msg_type", data::B::Int(1)),
            ("piece", data::B::Int(piece as i64)),
            ("total_size", data::B::Int(sw.info.len() as i64)),
        ])
        .to_vec(),
    );
    p.extend(&sw.info[start..end]);
    let _ = conn.tx.send(msg(20, &p));
    sw.meta_sent(piece);
}

async fn writer(mut wr: Wr, mut rx: mpsc::UnboundedReceiver<Vec<u8>>) -> anyhow::Result<()> {
    loop {
        match tokio::time::timeout(Duration::from_secs(30), rx.recv()).await {
            // Empty: reset the connection now, after what was sent before (see `drops`).
            Ok(Some(m)) if m.is_empty() => return Ok(()),
            Ok(Some(m)) => wr.write_all(&m).await?,
            Ok(None) => return Ok(()),
            Err(_) => wr.write_all(&[0, 0, 0, 0]).await?,
        }
    }
}

/// Serves the client's requests, one round trip late, at the peer's speed and the line's.
async fn blocks(sw: &Swarm, idx: usize, conn: &Conn) -> anyhow::Result<()> {
    let spec = &sw.sc.peers[idx];
    let st = &sw.peers[idx];
    let bucket = &sw.buckets[idx];
    loop {
        let req = loop {
            if let Some(r) = conn.q.lock().unwrap().pop_front() {
                break r;
            }
            conn.notify.notified().await;
        };
        tokio::time::sleep_until(req.due.into()).await;
        if spec.stalls > 0.0 {
            let stall = {
                let mut next = st.next_stall.lock().unwrap();
                let mut rng = st.rng.lock().unwrap();
                let now = Instant::now();
                let mean = 60.0 / spec.stalls;
                let n = next.get_or_insert_with(|| {
                    now + Duration::from_secs_f64(-mean * (1.0 - rng.f64()).ln())
                });
                if now >= *n {
                    *n = now + Duration::from_secs_f64(-mean * (1.0 - rng.f64()).ln());
                    Some(Duration::from_secs_f64(rng.range(1.0, 4.0)))
                } else {
                    None
                }
            };
            if let Some(d) = stall {
                tokio::time::sleep(d).await;
            }
        }
        if conn.choking.load(Ordering::Relaxed) {
            if spec.fast {
                reject(conn, req.piece, req.begin, req.len);
            }
            continue;
        }
        if let Some(b) = bucket {
            b.take(req.len).await;
        }
        if let Some(b) = &sw.line {
            b.take(req.len).await;
        }
        let mut m = Vec::with_capacity(13 + req.len as usize);
        m.extend((9 + req.len).to_be_bytes());
        m.push(7);
        m.extend(req.piece.to_be_bytes());
        m.extend(req.begin.to_be_bytes());
        let at = m.len();
        m.resize(at + req.len as usize, 0);
        let off = u64::from(req.piece) * u64::from(sw.sc.piece_len) + u64::from(req.begin);
        data::fill(sw.seed, off, &mut m[at..]);
        let bad = spec.corrupt > 0.0 && {
            let h = data::splitmix(sw.seed ^ (idx as u64) << 32 ^ u64::from(req.piece));
            (h >> 11) as f64 / (1u64 << 53) as f64 <= spec.corrupt
        };
        if bad {
            m[at] ^= 0xFF;
        }
        if conn.tx.send(m).is_err() {
            return Ok(());
        }
        sw.record_block(idx, req.piece, req.begin, req.len, bad);
        if spec.drops > 0.0 && st.rng.lock().unwrap().chance(spec.drops) {
            let _ = conn.tx.send(Vec::new());
            return std::future::pending().await;
        }
    }
}

/// A peer that wants pieces asks the client for them, rarest in the swarm first.
async fn requester(sw: &Swarm, idx: usize, conn: &Conn) -> anyhow::Result<()> {
    let spec = &sw.sc.peers[idx];
    if !spec.wants {
        return std::future::pending().await;
    }
    let st = &sw.peers[idx];
    loop {
        let wake = conn.wake.notified();
        if !conn.choked.load(Ordering::Relaxed) {
            loop {
                if conn.asked.lock().unwrap().len() >= spec.asks {
                    break;
                }
                // The rarest piece the client has and we lack and aren't getting.
                let pick = {
                    let have = st.have.lock().unwrap();
                    let partial = st.partial.lock().unwrap();
                    let incoming = st.incoming.lock().unwrap();
                    let ch = conn.client_have.lock().unwrap();
                    let counts = sw.counts.lock().unwrap();
                    let mut rng = st.rng.lock().unwrap();
                    let mut best: Option<((u16, u64), usize)> = None;
                    for p in 0..have.len() {
                        if have[p]
                            || !ch[p]
                            || partial.contains_key(&(p as u32))
                            || incoming.contains(&(p as u32))
                        {
                            continue;
                        }
                        let key = (counts[p], rng.next_u64());
                        if best.is_none_or(|(k, _)| key < k) {
                            best = Some((key, p));
                        }
                    }
                    best.map(|(_, p)| p as u32)
                };
                let Some(piece) = pick else { break };
                let size = sw.piece_size(piece);
                let blocks = size.div_ceil(BLOCK);
                st.partial
                    .lock()
                    .unwrap()
                    .insert(piece, vec![false; blocks as usize]);
                let mut asked = conn.asked.lock().unwrap();
                for b in 0..blocks {
                    let begin = b * BLOCK;
                    let len = BLOCK.min(size - begin);
                    asked.insert((piece, begin));
                    let _ = conn.tx.send(msg(6, &u32s(&[piece, begin, len])));
                }
            }
        }
        let _ = tokio::time::timeout(Duration::from_millis(500), wake).await;
    }
}

/// Refuses a request (fast extension).
fn reject(conn: &Conn, piece: u32, begin: u32, len: u32) {
    let _ = conn.tx.send(msg(16, &u32s(&[piece, begin, len])));
}

/// Chokes the client: what it asked for is dropped, refused one by one by a fast peer.
fn choke(sw: &Swarm, idx: usize, conn: &Conn) {
    if conn.choking.swap(true, Ordering::Relaxed) {
        return;
    }
    let dropped: Vec<Req> = conn.q.lock().unwrap().drain(..).collect();
    let _ = conn.tx.send(msg(0, &[]));
    if sw.sc.peers[idx].fast {
        for r in dropped {
            reject(conn, r.piece, r.begin, r.len);
        }
    }
}

fn unchoke(conn: &Conn) {
    if conn.choking.swap(false, Ordering::Relaxed) {
        let _ = conn.tx.send(msg(1, &[]));
    }
}

/// The peer's own choking of the client, on its schedule (see [`Chokes`]).
async fn choker(sw: &Swarm, idx: usize, conn: &Conn) -> anyhow::Result<()> {
    let spec = &sw.sc.peers[idx];
    let start = tokio::time::Instant::now();
    let at = |s: f64| start + Duration::from_secs_f64(s.max(0.0));
    match &spec.chokes {
        Chokes::Never => std::future::pending().await,
        Chokes::After(first) => {
            tokio::time::sleep_until(at(*first)).await;
            unchoke(conn);
            std::future::pending().await
        }
        Chokes::At(list) => {
            for &(t, open) in list {
                tokio::time::sleep_until(at(t)).await;
                if open {
                    unchoke(conn);
                } else {
                    choke(sw, idx, conn);
                }
            }
            std::future::pending().await
        }
        Chokes::Flap { first, on, off } => {
            tokio::time::sleep_until(at(*first)).await;
            loop {
                unchoke(conn);
                let (a, b) = {
                    let mut rng = sw.peers[idx].rng.lock().unwrap();
                    (rng.range(on.0, on.1), rng.range(off.0, off.1))
                };
                tokio::time::sleep(Duration::from_secs_f64(a)).await;
                choke(sw, idx, conn);
                tokio::time::sleep(Duration::from_secs_f64(b)).await;
            }
        }
    }
}

/// Tit for tat: every 10 s, chokes the client unless it sent us enough over the last 10 s.
async fn tit_for_tat(sw: &Swarm, idx: usize, conn: &Conn) -> anyhow::Result<()> {
    let Some(min) = sw.sc.peers[idx].tft else {
        return std::future::pending().await;
    };
    let st = &sw.peers[idx];
    loop {
        tokio::time::sleep(Duration::from_secs(10)).await;
        let since = Instant::now() - Duration::from_secs(10);
        let got: u64 = {
            let mut log = st.recv_log.lock().unwrap();
            while log.front().is_some_and(|(t, _)| *t < since) {
                log.pop_front();
            }
            log.iter().map(|(_, n)| u64::from(*n)).sum()
        };
        let unchoke = got as f64 >= min * 10.0;
        {
            let mut s = sw.stats.lock().unwrap();
            s.tft_checks += 1;
            s.tft_unchoked += u64::from(unchoke);
        }
        let was_choking = conn.choking.swap(!unchoke, Ordering::Relaxed);
        if was_choking == unchoke {
            if !unchoke {
                conn.q.lock().unwrap().clear();
            }
            let _ = conn.tx.send(msg(if unchoke { 1 } else { 0 }, &[]));
        }
    }
}

/// Trading peers hand each other pieces, each at its own speed, rarest first.
async fn trader(sw: Arc<Swarm>) {
    const TICK: f64 = 0.1;
    let traders: Vec<usize> = (0..sw.sc.peers.len())
        .filter(|&i| sw.sc.peers[i].trades)
        .collect();
    if traders.is_empty() {
        return;
    }
    // Per giver: (receiver, piece, bytes so far).
    let mut jobs: HashMap<usize, (usize, u32, f64)> = HashMap::new();
    let mut rng = Rng::new(sw.seed ^ 0x7EAD);
    let mut tick = tokio::time::interval(Duration::from_secs_f64(TICK));
    loop {
        tick.tick().await;
        if sw.elapsed().is_none() {
            continue;
        }
        for &g in &traders {
            let spec = &sw.sc.peers[g];
            if !sw.present(spec) {
                jobs.remove(&g);
                continue;
            }
            if let Some(&(r, p, _)) = jobs.get(&g)
                && sw.peers[r].have.lock().unwrap()[p as usize]
            {
                sw.peers[r].incoming.lock().unwrap().remove(&p);
                jobs.remove(&g);
            }
            if let std::collections::hash_map::Entry::Vacant(slot) = jobs.entry(g) {
                // A receiver that lacks something the giver has; the rarest such piece.
                let gh = sw.peers[g].have.lock().unwrap().clone();
                let mut options: Vec<(usize, u32)> = Vec::new();
                for &r in &traders {
                    if r == g || !sw.present(&sw.sc.peers[r]) {
                        continue;
                    }
                    let rh = sw.peers[r].have.lock().unwrap();
                    let inc = sw.peers[r].incoming.lock().unwrap();
                    // Pieces it is getting from the client count too: the client may never
                    // send them.
                    let mut best: Option<((u16, u64), u32)> = None;
                    for p in 0..gh.len() {
                        if !gh[p] || rh[p] || inc.contains(&(p as u32)) {
                            continue;
                        }
                        let key = (sw.rarity(p), rng.next_u64());
                        if best.is_none_or(|(k, _)| key < k) {
                            best = Some((key, p as u32));
                        }
                    }
                    if let Some((_, p)) = best {
                        options.push((r, p));
                    }
                }
                if options.is_empty() {
                    continue;
                }
                let (r, p) = options[rng.below(options.len())];
                sw.peers[r].incoming.lock().unwrap().insert(p);
                slot.insert((r, p, 0.0));
            }
            let Some(job) = jobs.get_mut(&g) else {
                continue;
            };
            let offer = spec.rate.unwrap_or(f64::MAX) * TICK;
            job.2 += match &sw.takes[job.0] {
                Some(b) => b.grab(offer),
                None => offer,
            };
            if job.2 >= f64::from(sw.piece_size(job.1)) {
                let (r, p, _) = *job;
                jobs.remove(&g);
                sw.peers[r].incoming.lock().unwrap().remove(&p);
                sw.peer_got_piece(r, p);
            }
        }
    }
}

// ------------------------------------------------------------------ run

/// The best possible speed: the client's upload cap when it seeds; when peers choke, come and
/// go, stall or send many pieces wrong, what they offer over time (`best_over_time`);
/// otherwise the line, or all peers there from the start together if that is less.
fn best_speed(sc: &Scenario) -> Option<f64> {
    let peers = || sc.peers.iter().filter(|p| !p.watcher && !p.rival);
    if sc.client_seeds {
        return sc.up_cap;
    }
    if peers().any(|p| {
        !matches!(p.chokes, Chokes::Never)
            || p.cycle.is_some()
            || p.stalls > 0.0
            || p.corrupt >= BANNED_CORRUPT
    }) {
        return best_over_time(sc);
    }
    let peers_rate: Option<f64> = peers().filter(|p| p.join == 0.0).map(|p| p.rate).sum();
    match (sc.line_cap, peers_rate) {
        (Some(c), Some(p)) => Some(c.min(p)),
        (c, p) => c.or(p),
    }
}

/// A peer that sends at least this share of its pieces wrong is banned by every client at its
/// first bad piece, so the best possible leaves it out.
const BANNED_CORRUPT: f64 = 0.1;

/// The best possible speed of a swarm whose peers choke the client or come and go: what they
/// offer, each at its speed while present and unchoking (a flapping peer counts its share of
/// time unchoked, a stalling one its time not stalled), capped by the line, added up until it covers the torrent. Returned as
/// size / that time, so `best_line_s` stays size / speed. A peer that sends many pieces wrong
/// offers nothing: its good pieces can't be told from its bad ones before they arrive, and
/// every client bans it.
fn best_over_time(sc: &Scenario) -> Option<f64> {
    const STEP: f64 = 0.05;
    let size = sc.size as f64;
    let peers: Vec<&PeerSpec> = sc
        .peers
        .iter()
        .filter(|p| !p.watcher && p.corrupt < BANNED_CORRUPT)
        .collect();
    let open = |p: &PeerSpec, t: f64| -> f64 {
        if t < p.join || p.leave.is_some_and(|l| t >= l) {
            return 0.0;
        }
        if p.cycle
            .is_some_and(|(on, off)| (t - p.join) % (on + off) >= on)
        {
            return 0.0;
        }
        let rel = t - p.join;
        match &p.chokes {
            Chokes::Never => 1.0,
            Chokes::After(first) => f64::from(u8::from(rel >= *first)),
            Chokes::At(list) => list
                .iter()
                .take_while(|(at, _)| *at <= rel)
                .last()
                .map_or(0.0, |(_, o)| f64::from(u8::from(*o))),
            Chokes::Flap { first, on, off } => {
                if rel < *first {
                    0.0
                } else {
                    let (a, b) = ((on.0 + on.1) / 2.0, (off.0 + off.1) / 2.0);
                    a / (a + b)
                }
            }
        }
    };
    let mut got = 0.0;
    let mut t = 0.0;
    while t < sc.timeout {
        let offer: f64 = peers
            .iter()
            .map(|p| match open(p, t) {
                // Stalls (1 to 4 s, 2.5 on average) take their share of its time.
                o if o > 0.0 => {
                    p.rate.unwrap_or(f64::INFINITY) * o * (1.0 - p.stalls * 2.5 / 60.0).max(0.0)
                }
                _ => 0.0,
            })
            .sum();
        let rate = sc.line_cap.map_or(offer, |c| c.min(offer));
        if got + rate * STEP >= size {
            let done = t + (size - got) / rate;
            return Some(size / done);
        }
        got += rate * STEP;
        t += STEP;
    }
    None
}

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
    client_dir: Option<PathBuf>,
) -> anyhow::Result<()> {
    let sc = match name.strip_prefix("replay:") {
        Some(file) => fit::replay(file, REPLAY_MIB)?,
        None => scenario::build(name, seed)
            .with_context(|| format!("no scenario {name:?}, see `list`"))?,
    };
    let name = sc.name;
    // On the DHT the client has to find the peers and dial them: none of them knows it.
    let dial = dial && sc.dht.is_none() && sc.utp.is_none() && !sc.client_dials;
    std::fs::create_dir_all(&dir)?;
    let tl = TcpListener::bind(("127.0.0.1", tracker_port))
        .await
        .context("tracker port")?;
    let announce = format!("http://127.0.0.1:{}/announce", tl.local_addr()?.port());
    let file_name = format!("Moonforge-{name}-{seed}.bin");
    // A web seed listens on a port of its own, named in the torrent.
    let web = match sc.peers.iter().position(|p| p.web) {
        Some(i) => Some((i, TcpListener::bind(("127.0.0.1", 0)).await?)),
        None => None,
    };
    let url_list = match &web {
        Some((_, l)) => Some(format!("http://127.0.0.1:{}/", l.local_addr()?.port())),
        None => None,
    };
    let data::Torrent {
        file: torrent,
        info,
        info_hash,
        info_hash_v2,
        tree,
    } = data::torrent(
        seed,
        &file_name,
        sc.size,
        sc.piece_len,
        &announce,
        url_list.as_deref(),
        sc.version,
    );
    let torrent_path = dir.join("bench.torrent");
    std::fs::write(&torrent_path, torrent)?;
    if sc.client_seeds {
        let cd = client_dir.context("this scenario needs --client-dir (the client seeds)")?;
        std::fs::create_dir_all(&cd)?;
        write_content(seed, sc.size, &cd.join(&file_name))?;
    }

    let n = sc.pieces();
    let np = sc.peers.len();
    let mut stats = Stats {
        missing: Vec::with_capacity(n),
        complete_at: vec![None; n],
        last_peer: vec![None; n],
        senders: vec![Vec::new(); n],
        have_at: vec![None; n],
        per_peer: vec![0; np],
        connections: vec![0; np],
        client_up_per_peer: vec![0; np],
        union: vec![false; n],
        peer_done: vec![None; np],
        meta_sent: vec![false; info.len().div_ceil(META_PIECE)],
        ..Default::default()
    };
    for p in 0..n {
        let len =
            (sc.size - p as u64 * u64::from(sc.piece_len)).min(u64::from(sc.piece_len)) as u32;
        let blocks = len.div_ceil(BLOCK);
        stats.sent_blocks.push(vec![false; blocks as usize]);
        stats.bad_blocks.push(vec![false; blocks as usize]);
        stats.missing.push(blocks);
    }
    let mut counts = vec![0u16; n];
    for p in sc.peers.iter().filter(|p| !p.watcher) {
        for (i, h) in p.have.iter().enumerate() {
            if *h {
                counts[i] += 1;
                if !stats.union[i] {
                    stats.union[i] = true;
                    stats.union_count += 1;
                }
            }
        }
    }
    let peers = sc
        .peers
        .iter()
        .enumerate()
        .map(|(i, p)| PeerState {
            have: Mutex::new(p.have.clone()),
            partial: Mutex::new(HashMap::new()),
            incoming: Mutex::new(HashSet::new()),
            recv_log: Mutex::new(VecDeque::new()),
            conns: Mutex::new(Vec::new()),
            rng: Mutex::new(Rng::new(seed ^ ((i as u64 + 1) * 0x1000_0001))),
            next_stall: Mutex::new(None),
        })
        .collect();
    let net = sc
        .utp
        .as_ref()
        .map(|u| Arc::new(utp::Net::new(u, sc.line_cap, sc.up_cap)));
    let sw = Arc::new(Swarm {
        line: sc.line_cap.filter(|_| net.is_none()).map(Bucket::new),
        up_line: sc.up_cap.filter(|_| net.is_none()).map(Bucket::new),
        net,
        buckets: sc.peers.iter().map(|p| p.rate.map(Bucket::new)).collect(),
        takes: sc.peers.iter().map(|p| p.takes.map(Bucket::new)).collect(),
        peers,
        counts: Mutex::new(counts),
        info,
        tree,
        sc,
        seed,
        info_hash,
        peer_port,
        dial,
        client_port: OnceLock::new(),
        t0: OnceLock::new(),
        t0_unix: OnceLock::new(),
        stats: Mutex::new(stats),
    });
    for i in 0..sw.sc.peers.len() {
        if let Some(net) = &sw.net {
            // uTP only, behind the relay; nothing listens on TCP, so the client's TCP dial
            // is refused at once.
            let inner = utp::inner_addr(i, sw.peer_port);
            let sock = librqbit_utp::UtpSocketUdp::new_udp(inner)
                .await
                .with_context(|| format!("uTP peer {inner}"))?;
            tokio::spawn(utp_listener(sw.clone(), i, sock));
            utp::relay(net.clone(), i, sw.addr(i), inner, sw.sc.peers[i].rtt, seed).await?;
            continue;
        }
        let l = {
            let sock = tokio::net::TcpSocket::new_v4()?;
            sock.set_reuseaddr(true)?;
            sw.small_buffers(&sock);
            sock.bind(sw.addr(i))
                .with_context(|| format!("peer {}", sw.addr(i)))?;
            sock.listen(128)?
        };
        tokio::spawn(peer_listener(sw.clone(), i, l));
        if dial {
            tokio::spawn(dialer(sw.clone(), i));
        }
    }
    tokio::spawn(tracker(sw.clone(), tl));
    if let Some((i, l)) = web {
        tokio::spawn(web_seed(sw.clone(), i, l, format!("/{file_name}")));
    }
    tokio::spawn(trader(sw.clone()));
    let dht = match sw.sc.dht.clone() {
        Some(spec) => {
            let d = Arc::new(dht::Dht::build(&spec, seed, info_hash, DHT_PORT));
            let sw2 = sw.clone();
            let peers: dht::Peers = Arc::new(move || {
                (0..sw2.sc.peers.len())
                    .filter(|&i| sw2.present(&sw2.sc.peers[i]))
                    .filter_map(|i| dht::compact(sw2.addr(i)))
                    .collect()
            });
            d.start(seed, spec.loss, peers).await?;
            Some(d)
        }
        None => None,
    };
    let hex = |h: &[u8]| -> String { h.iter().map(|b| format!("{b:02x}")).collect() };
    // A v2-only torrent is known by its whole v2 hash (BEP 52), a hybrid by both.
    let xt = match (sw.sc.version, info_hash_v2) {
        (data::Version::V2, Some(v2)) => format!("urn:btmh:1220{}", hex(&v2)),
        (data::Version::Hybrid, Some(v2)) => {
            format!("urn:btih:{}&xt=urn:btmh:1220{}", hex(&info_hash), hex(&v2))
        }
        _ => format!("urn:btih:{}", hex(&info_hash)),
    };
    let magnet = match dht {
        // No tracker: the DHT is the only way to the peers.
        Some(_) => format!("magnet:?xt={xt}&dn={file_name}"),
        None => format!(
            "magnet:?xt={xt}&dn={file_name}&tr={}",
            announce.replace(':', "%3A").replace('/', "%2F")
        ),
    };
    // The client's own upload cap, if the scenario sets one, for the runner to hand over.
    let up_limit = sw
        .sc
        .client_up_limit
        .map_or(String::new(), |l| format!(" up={}", l as u64));
    // The DHT nodes the client starts from, for the runner to hand over.
    let dht_nodes = dht
        .as_ref()
        .map_or(String::new(), |d| format!(" dht={}", d.bootstrap_list()));
    println!(
        "ready {} {magnet}{up_limit}{dht_nodes}",
        torrent_path.display()
    );

    let started = Instant::now();
    let mut last_print = Instant::now();
    let wanting: Vec<usize> = (0..np).filter(|&i| sw.sc.peers[i].wants).collect();
    let reason = loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let Some(t) = sw.elapsed() else {
            if started.elapsed() > Duration::from_secs(180) {
                break "no-client";
            }
            continue;
        };
        sw.t0_unix.get_or_init(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs_f64() - t)
                .unwrap_or(0.0)
        });
        let mut s = sw.stats.lock().unwrap();
        if last_print.elapsed() >= Duration::from_secs(5) {
            last_print = Instant::now();
            eprintln!(
                "{t:6.1}s  sent {:5} MiB  pieces {:4}/{n}  haves {:4}  client up {:5} MiB  peers done {}/{}",
                s.bytes_sent >> 20,
                s.completed,
                s.haves,
                s.client_up >> 20,
                s.peer_done.iter().flatten().count(),
                wanting.len(),
            );
        }
        if let Some(target) = sw.sc.ratio {
            // Ratio counts once the whole copy is in: every block sent at least once.
            if s.completed == n {
                let ratio = s.client_up as f64 / s.bytes_sent.max(1) as f64;
                if ratio >= 1.0 && s.ratio_1_at.is_none() {
                    s.ratio_1_at = Some(t);
                }
                if ratio >= target {
                    s.ratio_at = Some(t);
                    break "ratio";
                }
            }
        } else if sw.sc.client_seeds {
            if wanting.iter().all(|&i| s.peer_done[i].is_some()) {
                break "seeded";
            }
        } else {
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
    let best = best_speed(sc);
    // What no client can avoid on top: one round trip to the quickest peer there at the start
    // before the first block arrives (the request out, the block back). Hashing the last piece
    // is under a millisecond at these piece sizes and left out.
    let first_rtt = sc
        .peers
        .iter()
        .filter(|p| !p.watcher && !p.rival && p.join == 0.0)
        .map(|p| p.rtt.as_secs_f64())
        .reduce(f64::min)
        .unwrap_or(0.0);
    let t0 = sw.t0.get().copied();
    let line_idle: Vec<(f64, f64)> = match (&sw.line, t0) {
        (Some(b), Some(t0)) => b
            .idle
            .lock()
            .unwrap()
            .iter()
            .filter(|(at, _)| *at >= t0)
            .map(|(at, s)| {
                (
                    r2(at.duration_since(t0).as_secs_f64()),
                    (s * 1000.0).round() / 1000.0,
                )
            })
            .filter(|(_, s)| *s >= 0.005)
            .collect(),
        _ => Vec::new(),
    };
    let peers_done: Vec<f64> = wanting.iter().filter_map(|&i| s.peer_done[i]).collect();
    let mib = |b: u64| r2(b as f64 / 1048576.0);
    let mut result = json!({
        "scenario": sc.name,
        "about": sc.about,
        "seed": seed,
        "size_bytes": sc.size,
        "piece_bytes": sc.piece_len,
        "pieces": n,
        "line_cap_bytes_s": sc.line_cap,
        // When the client left the line idle (seconds from the start, seconds lost), up to
        // its finish: what keeps it from the best.
        "line_idle": line_idle,
        "up_cap_bytes_s": sc.up_cap,
        "end": reason,
        "t0_unix": sw.t0_unix.get(),
        "finish_s": if all && !sc.client_seeds { got.iter().copied().reduce(f64::max).map(r2) } else { None },
        "first_block_s": s.first_block.map(r2),
        "first_piece_s": if sc.client_seeds { None } else { got.iter().copied().reduce(f64::min).map(r2) },
        "metadata_s": s.metadata_at.map(r2),
        "hash_requests": s.hashes_sent,
        "hash_rejects": s.hashes_rejected,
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
        "client_up_mib": mib(s.client_up),
        "copy_s": s.copy_at.map(r2),
        "client_up_at_copy_mib": s.client_up_at_copy.map(mib),
        "peers_done": peers_done.len(),
        "peers_wanting": wanting.len(),
        "peers_all_done_s": if peers_done.len() == wanting.len() && !wanting.is_empty() { peers_done.iter().copied().reduce(f64::max).map(r2) } else { None },
        "peers_median_done_s": quantile(peers_done.clone(), 0.5).map(r2),
        "tft_unchoked_share": if s.tft_checks > 0 { Some(r2(s.tft_unchoked as f64 / s.tft_checks as f64)) } else { None },
        "bad_mib": mib(s.bad_bytes),
        "bad_mib_after_first": mib(s.bad_bytes_after_first),
        // Line speed, or all peers there from the start together if that is less...
        "best_line_s": best.map(|b| r2(size / b)),
        // ...plus the first round trip.
        "best_possible_s": best.map(|b| r2(size / b + first_rtt)),
        "first_rtt_s": r2(first_rtt),
        // Client seeding: every wanting peer gets the whole torrent, from the client's upload
        // and all the peers' trading together, and not before the first copy is out.
        "best_peers_done_s": if sc.client_seeds {
            sc.up_cap.map(|up| {
                let trade: f64 = sc.peers.iter().filter(|p| p.trades).filter_map(|p| p.rate).sum();
                r2((wanting.len() as f64 * size / (up + trade)).max(size / up))
            })
        } else {
            None
        },
        "ratio_target": sc.ratio,
        "ratio_s": s.ratio_at.map(r2),
        "ratio_1_s": s.ratio_1_at.map(r2),
        // Uploading the ratio at the full upload line, after the first piece is in (nothing
        // can go out before it): what no client can beat.
        "best_ratio_s": match (sc.ratio, sc.up_cap) {
            (Some(target), Some(up)) => Some(r2(
                target * size / up + first_rtt + f64::from(sc.piece_len) / sc.line_cap.unwrap_or(f64::INFINITY),
            )),
            _ => None,
        },
        // The client's share of everything the leechers got.
        "client_share_pct": if s.leech_got > 0 { Some(r2(s.client_up as f64 / s.leech_got as f64 * 100.0)) } else { None },
        "per_peer": sc.peers.iter().enumerate().map(|(i, p)| json!({
            "label": p.label, "rate": p.rate, "rtt_ms": p.rtt.as_millis() as u64,
            "join": p.join, "leave": p.leave, "pieces": p.have.iter().filter(|h| **h).count(),
            "sent": s.per_peer[i], "connections": s.connections[i],
            "got_from_client": s.client_up_per_peer[i], "done_s": s.peer_done[i].map(r2),
        })).collect::<Vec<_>>(),
        "piece_done_s": done.iter().map(|d| d.map(r2)).collect::<Vec<_>>(),
        "piece_last_peer": s.last_peer,
        "piece_senders": s.senders,
    });
    if let (Some(net), Some(r)) = (&sw.net, result.as_object_mut()) {
        r.extend(net.result());
    }
    if let (Some(d), Some(r)) = (&dht, result.as_object_mut())
        && let serde_json::Value::Object(more) = d.result()
    {
        r.extend(more);
    }
    std::fs::write(dir.join("result.json"), serde_json::to_vec_pretty(&result)?)?;
    println!("done {reason}");
    Ok(())
}

/// Writes the torrent's content, for a client that seeds it.
fn write_content(seed: u64, size: u64, path: &std::path::Path) -> anyhow::Result<()> {
    use std::io::Write;
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut buf = vec![0u8; 1 << 20];
    let mut off = 0;
    while off < size {
        let n = (size - off).min(buf.len() as u64) as usize;
        data::fill(seed, off, &mut buf[..n]);
        f.write_all(&buf[..n])?;
        off += n as u64;
    }
    f.flush()?;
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
        Some("dump") => {
            let file = args.next().context("FILE")?;
            recording::dump(std::path::Path::new(&file))
        }
        Some("peers") => {
            // The peers a scenario draws for a seed, one a line.
            let name = args.next().context("SCENARIO")?;
            let seed: u64 = args.next().map_or(Ok(1), |s| s.parse())?;
            let sc = match name.strip_prefix("replay:") {
                Some(file) => fit::replay(file, REPLAY_MIB)?,
                None => scenario::build(&name, seed).context("no such scenario")?,
            };
            let mut out = String::new();
            if let Some(b) = best_speed(&sc) {
                out += &format!("# best possible: {:.2} s\n", sc.size as f64 / b);
            }
            for (i, p) in sc.peers.iter().enumerate().filter(|(_, p)| !p.watcher) {
                let have = p.have.iter().filter(|h| **h).count() * 100 / p.have.len().max(1);
                let chokes = match &p.chokes {
                    Chokes::Never => "unchoked".to_string(),
                    Chokes::After(f) => format!("unchokes at {f:.1} s"),
                    Chokes::At(l) if l.is_empty() => "never unchokes".to_string(),
                    Chokes::At(l) => format!("{} choke changes", l.len()),
                    Chokes::Flap { first, on, off } => format!(
                        "flaps from {first:.1} s: on {:.1}-{:.1} s, off {:.1}-{:.1} s",
                        on.0, on.1, off.0, off.1
                    ),
                };
                out += &format!(
                    "{i:>3} {:8} {have:>3} % {:>8.0} KiB/s rtt {:>5.0} ms join {:>6.1} leave {:>7} stalls/min {:>4.1} {}{}{}\n",
                    p.label,
                    p.rate.unwrap_or(f64::INFINITY) / 1024.0,
                    p.rtt.as_secs_f64() * 1000.0,
                    p.join,
                    p.leave.map_or("-".into(), |l| format!("{l:.1}")),
                    p.stalls,
                    chokes,
                    p.reqq.map_or(String::new(), |q| format!(" reqq {q}")),
                    if p.corrupt > 0.0 { " corrupt" } else { "" },
                );
            }
            recording::print(&out)
        }
        Some("fit") => {
            let files: Vec<String> = args.collect();
            anyhow::ensure!(!files.is_empty(), "fit RECORDING...");
            println!("{}", serde_json::to_string_pretty(&fit::fit(&files)?)?);
            Ok(())
        }
        Some("replay") => {
            let file = args.next().context("RECORDING")?;
            fit::describe(&file)
        }
        Some("probe") => {
            let (mut lookups, mut hashes, mut out, mut start) =
                (8usize, None, "probe.json".to_string(), None);
            while let Some(a) = args.next() {
                let v = args.next().with_context(|| format!("{a} needs a value"))?;
                match a.as_str() {
                    "--lookups" => lookups = v.parse()?,
                    "--hashes" => hashes = Some(v),
                    "--out" => out = v,
                    "--start" => start = Some(v),
                    _ => bail!("unknown option {a}"),
                }
            }
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(probe::run(lookups, hashes, out, start))
        }
        Some("run") => {
            let name = args.next().context("SCENARIO")?;
            let (mut dir, mut seed, mut tport, mut pport, mut dial, mut cdir) =
                (None, 1u64, 0u16, 26881u16, true, None);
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
                    "--client-dir" => cdir = Some(PathBuf::from(v)),
                    _ => bail!("unknown option {a}"),
                }
            }
            let dir = dir.context("--dir DIR")?;
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?
                .block_on(run(&name, dir, seed, tport, pport, dial, cdir))
        }
        _ => {
            eprintln!(
                "usage: swarmbench list | swarmbench dump RECORDING | swarmbench fit RECORDING... | swarmbench replay RECORDING | swarmbench probe [--lookups N] [--hashes FILE] [--out FILE] [--start NODES] | swarmbench run SCENARIO|replay:RECORDING --dir DIR [--seed N] [--tracker-port P] [--peer-port P] [--listen] [--client-dir DIR]"
            );
            std::process::exit(2);
        }
    }
}
