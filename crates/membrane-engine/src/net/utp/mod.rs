//! Membrane's own uTP (BEP 29): connections over one UDP socket, which the DHT shares.
//!
//! One task reads the socket. A uTP packet goes to its connection (`conn.rs` holds each
//! connection's state and congestion control); a DHT message (they start with `d`, which
//! no uTP packet does) goes to the DHT, if it took its channel with [`UtpSocket::dht`].
//! Sharing the port means one mapping in the router for both, and for hole punching the
//! DHT's traffic keeps it open.
//!
//! Acks for a burst of packets go out together once the socket has nothing more waiting.
//! A second task ticks every 20 ms for timeouts, SYN retries and keep-alives.

pub(crate) mod conn;
pub(crate) mod packet;

use std::collections::{HashMap, HashSet};
use std::future::poll_fn;
use std::io::{self, IoSliceMut};
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Weak};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::debug;

use self::conn::{Conn, DIAL_SYNS, ONE_SYN, PUNCH_SYNS, State};
use self::packet::Kind;
use super::socket::UdpSocket;
use crate::wire::io::AsyncReadVectored;

const TICK: Duration = Duration::from_millis(20);
/// Incoming connections not accepted yet; more SYNs are refused.
const BACKLOG: usize = 64;
/// DHT messages waiting for the DHT.
const DHT_QUEUE: usize = 1024;
/// Datagrams the kernel may hold for us: a fast sender's burst arrives faster than one
/// task reads, and the 200 KiB default drops packets on localhost and fast links alike.
/// The memory is only taken while datagrams wait.
const SOCKET_RECV_BUF: usize = 4 * 1024 * 1024;

pub type DhtPackets = mpsc::Receiver<(Vec<u8>, SocketAddr)>;
type DhtSender = mpsc::Sender<(Vec<u8>, SocketAddr)>;

type Key = (SocketAddr, u16);

struct Inner {
    udp: Arc<UdpSocket>,
    conns: Mutex<HashMap<Key, Arc<Shared>>>,
    accept_tx: mpsc::Sender<UtpStream>,
    accept_rx: tokio::sync::Mutex<mpsc::Receiver<UtpStream>>,
    dht: Mutex<Option<DhtSender>>,
    /// Hole punching dials in progress, by the address dialed.
    punching: Mutex<HashMap<SocketAddr, Punching>>,
    /// Peers whose connection a punch took, until when their other new SYNs go unanswered.
    settled: Mutex<HashMap<SocketAddr, Instant>>,
}

/// How long after a punch took the peer's connection its other SYNs go unanswered: as long
/// as the peer's dial sends them.
const SETTLED: Duration = Duration::from_secs(16);

/// A hole punching dial: how to have it send a SYN at once, and where the peer's crossing
/// connection goes if we are the side that keeps it (see [`UtpSocket::punch`]).
struct Punching {
    again: Arc<tokio::sync::Notify>,
    take: Option<tokio::sync::oneshot::Sender<UtpStream>>,
}

struct Shared {
    addr: SocketAddr,
    key: Key,
    udp: Arc<UdpSocket>,
    inner: Weak<Inner>,
    st: Mutex<ConnBox>,
}

struct ConnBox {
    conn: Conn,
    read_waker: Option<Waker>,
    write_waker: Option<Waker>,
    connect_waker: Option<Waker>,
    reader: bool,
    writer: bool,
}

impl ConnBox {
    fn wake(&mut self) {
        if self.conn.readable()
            && let Some(w) = self.read_waker.take()
        {
            w.wake();
        }
        if (self.conn.can_write() || self.conn.error.is_some())
            && let Some(w) = self.write_waker.take()
        {
            w.wake();
        }
        if self.conn.state != State::SynSent
            && let Some(w) = self.connect_waker.take()
        {
            w.wake();
        }
    }
}

impl Shared {
    fn send(&self, out: Vec<Vec<u8>>) {
        for p in out {
            if let Err(e) = self.udp.try_send_to(&p, self.addr) {
                debug!(addr = ?self.addr, "uTP send: {e}");
            }
        }
    }

    /// Runs `f` on the connection, then sends what it queued and wakes who can go on.
    fn with<R>(&self, f: impl FnOnce(&mut ConnBox, Instant, &mut Vec<Vec<u8>>) -> R) -> R {
        let mut out = Vec::new();
        let r = {
            let mut st = self.st.lock();
            let r = f(&mut st, Instant::now(), &mut out);
            st.wake();
            r
        };
        self.send(out);
        r
    }

    fn forget(&self) {
        if let Some(inner) = self.inner.upgrade() {
            inner.conns.lock().remove(&self.key);
        }
    }
}

/// A UDP socket that carries uTP connections (and the DHT's messages).
#[derive(Clone)]
pub struct UtpSocket {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for UtpSocket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "UtpSocket({})", self.inner.udp.local_addr())
    }
}

impl UtpSocket {
    /// Binds `addr` (on IPv6, IPv4 too when `dual` is set) until `cancel`.
    pub fn bind(addr: SocketAddr, dual: bool, cancel: CancellationToken) -> io::Result<Self> {
        let udp = Arc::new(UdpSocket::bind(addr, dual)?);
        match udp.set_recv_buffer(SOCKET_RECV_BUF) {
            // Linux reports twice what was set, so a full grant reads as more than asked.
            Ok(got) if got < SOCKET_RECV_BUF => {
                debug!(
                    got,
                    "uTP socket buffer smaller than asked; bursts may drop packets"
                )
            }
            Ok(_) => {}
            Err(e) => debug!("uTP socket buffer: {e}"),
        }
        let (accept_tx, accept_rx) = mpsc::channel(BACKLOG);
        let inner = Arc::new(Inner {
            udp,
            conns: Mutex::default(),
            accept_tx,
            accept_rx: tokio::sync::Mutex::new(accept_rx),
            dht: Mutex::default(),
            punching: Mutex::default(),
            settled: Mutex::default(),
        });
        tokio::spawn(recv_loop(Arc::downgrade(&inner), cancel.clone()));
        tokio::spawn(tick_loop(Arc::downgrade(&inner), cancel));
        Ok(Self { inner })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.inner.udp.local_addr()
    }

    /// The socket and the DHT messages that arrive on it, for the DHT to share the port.
    pub fn dht(&self) -> (Arc<UdpSocket>, DhtPackets) {
        let (tx, rx) = mpsc::channel(DHT_QUEUE);
        *self.inner.dht.lock() = Some(tx);
        (self.inner.udp.clone(), rx)
    }

    pub async fn accept(&self) -> io::Result<UtpStream> {
        self.inner
            .accept_rx
            .lock()
            .await
            .recv()
            .await
            .ok_or_else(|| io::Error::other("uTP socket closed"))
    }

    /// Dials `addr`: sends a SYN (again at 1 and 3 s) and waits for the answer.
    pub async fn connect(&self, addr: SocketAddr) -> io::Result<UtpStream> {
        let (sh, mut guard) = self.dial(addr, DIAL_SYNS);
        connected(&sh).await?;
        guard.0 = None;
        Ok(UtpStream::new(sh))
    }

    /// Dials `addr` to punch a hole (BEP 55): the peer dials us at the same moment. A SYN
    /// goes out at each step of [`PUNCH_SYNS`], each under a connection id of its own; the
    /// first answered wins and the others are closed. Never the same SYN twice: libtorrent
    /// files a connection under an id one off from the SYN's, so a repeated SYN reaches no
    /// connection and opens a second one, answered with another sequence number (a
    /// qBittorrent seed then sat on our handshake for 7.5 s).
    ///
    /// Both sides' SYNs usually cross, so each could end up with two connections, and both
    /// must keep the same one: as libtorrent decides, the side with the lower port keeps
    /// the connection it dialed, the other the one it was dialed on. So when the peer's SYN
    /// comes in during the dial: with our port the higher, that connection is the dial's
    /// result; with it the lower, it goes unanswered (our answer would finish the peer's
    /// dial on the other connection) and one more SYN of ours goes at once, since the
    /// peer's router lets it through now. Equal ports: no rule both sides share, so it goes
    /// to [`Self::accept`] and the first connection to finish wins, as before.
    ///
    /// Also returns whether the connection is the one the peer dialed: then the peer
    /// starts the BitTorrent handshake (and the encrypted one), and we answer.
    pub async fn punch(&self, addr: SocketAddr) -> io::Result<(UtpStream, bool)> {
        /// SYNs sent at once because the peer's came in, at most.
        const AGAIN: usize = 2;
        let again = Arc::new(tokio::sync::Notify::new());
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        // Before the first SYN: the peer's may cross it at once.
        self.inner.punching.lock().insert(
            addr,
            Punching {
                again: again.clone(),
                take: Some(tx),
            },
        );
        struct Done<'a>(&'a Inner, SocketAddr);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.punching.lock().remove(&self.1);
            }
        }
        let _done = Done(&self.inner, addr);
        let start = tokio::time::Instant::now();
        let mut at = start;
        let mut steps = PUNCH_SYNS.iter();
        let mut extra = 0;
        let mut theirs_open = true;
        let mut attempts = futures::stream::FuturesUnordered::new();
        let attempt = |(sh, guard): (Arc<Shared>, Abandon)| async move {
            let r = connected(&sh).await;
            (sh, guard, r)
        };
        attempts.push(attempt(self.dial(addr, ONE_SYN)));
        let mut next = steps.next().map(|d| {
            at += *d;
            at
        });
        loop {
            tokio::select! {
                Some((sh, mut guard, r)) = futures::StreamExt::next(&mut attempts) => match r {
                    Ok(()) => {
                        guard.0.take();
                        // The other attempts drop here: closed, or told to go if answered.
                        return Ok((UtpStream::new(sh), false));
                    }
                    Err(e) if attempts.is_empty() && next.is_none() => return Err(e),
                    Err(_) => {}
                },
                _ = async { tokio::time::sleep_until(next.unwrap()).await }, if next.is_some() => {
                    attempts.push(attempt(self.dial(addr, ONE_SYN)));
                    next = steps.next().map(|d| {
                        at += *d;
                        at
                    });
                }
                _ = again.notified(), if extra < AGAIN => {
                    extra += 1;
                    attempts.push(attempt(self.dial(addr, ONE_SYN)));
                }
                r = &mut rx, if theirs_open => match r {
                    Ok(theirs) => return Ok((theirs, true)),
                    Err(_) => theirs_open = false,
                },
            }
        }
    }

    /// A new outgoing connection to `addr`, its first SYN sent, and a guard that forgets it
    /// unless disarmed.
    fn dial(&self, addr: SocketAddr, syns: &'static [Duration]) -> (Arc<Shared>, Abandon) {
        let sh = {
            let mut conns = self.inner.conns.lock();
            let mut id: u16 = rand::random();
            while conns.contains_key(&(addr, id)) {
                id = id.wrapping_add(2);
            }
            let mut out = Vec::new();
            let conn = Conn::outgoing(id, syns, Instant::now(), &mut out);
            let sh = Arc::new(Shared {
                addr,
                key: (addr, id),
                udp: self.inner.udp.clone(),
                inner: Arc::downgrade(&self.inner),
                st: Mutex::new(ConnBox {
                    conn,
                    read_waker: None,
                    write_waker: None,
                    connect_waker: None,
                    reader: true,
                    writer: true,
                }),
            });
            conns.insert((addr, id), sh.clone());
            sh.send(out);
            sh
        };
        (sh.clone(), Abandon(Some(sh)))
    }
}

/// Dropped before it connects (the TCP dial won, or a timeout): forget it.
struct Abandon(Option<Arc<Shared>>);

impl Drop for Abandon {
    fn drop(&mut self) {
        if let Some(sh) = self.0.take() {
            sh.with(|st, _, out| {
                if st.conn.state == State::Connected {
                    // Tell the peer, which already counts us connected.
                    st.conn.finish(Instant::now(), out);
                }
                st.conn.state = State::Closed;
            });
            sh.forget();
        }
    }
}

/// Waits until a dial is answered or fails.
async fn connected(sh: &Shared) -> io::Result<()> {
    poll_fn(|cx| {
        let mut st = sh.st.lock();
        match st.conn.state {
            State::Connected => Poll::Ready(Ok(())),
            State::Closed => Poll::Ready(Err(io::Error::from(
                st.conn.error.unwrap_or(io::ErrorKind::ConnectionAborted),
            ))),
            State::SynSent => {
                st.connect_waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    })
    .await
}

fn handle(inner: &Arc<Inner>, pkt: &[u8], from: SocketAddr, acks: &mut HashSet<Key>) {
    let Some(p) = packet::parse(pkt) else {
        if pkt.first() == Some(&b'd')
            && let Some(tx) = &*inner.dht.lock()
        {
            let _ = tx.try_send((pkt.to_vec(), from));
        }
        return;
    };
    let now = Instant::now();
    let key = if p.kind == Kind::Syn {
        (from, p.h.conn_id.wrapping_add(1))
    } else {
        (from, p.h.conn_id)
    };
    let mut found = inner.conns.lock().get(&key).cloned();
    if found.is_none() && p.kind == Kind::Reset {
        // libutp answers a packet it doesn't know with a reset carrying that packet's
        // connection id, which is our send id: one off from the id we file it under.
        let id = p.h.conn_id;
        let conns = inner.conns.lock();
        found = [id.wrapping_add(1), id.wrapping_sub(1)]
            .into_iter()
            .filter_map(|r| conns.get(&(from, r)))
            .find(|sh| sh.st.lock().conn.send_id == id)
            .cloned();
    }
    let sh = match found {
        Some(sh) => sh,
        None if p.kind == Kind::Syn => {
            // We took one of this peer's punch SYNs: an answer to another could finish its
            // dial on that one instead.
            {
                let mut settled = inner.settled.lock();
                settled.retain(|_, until| *until > now);
                if settled.contains_key(&from) {
                    return;
                }
            }
            // The SYN of a peer we are punching to: the holes are open both ways.
            let punch = {
                let mut punching = inner.punching.lock();
                punching.get_mut(&from).map(|d| {
                    let (ours, theirs) = (inner.udp.local_addr().port(), from.port());
                    let order = ours.cmp(&theirs);
                    let take = if order.is_gt() { d.take.take() } else { None };
                    (d.again.clone(), order, take)
                })
            };
            let take = match punch {
                // Ours is the connection both keep: theirs goes unanswered, or our answer
                // would finish their dial on the other one. Ours goes again at once.
                Some((again, std::cmp::Ordering::Less, _)) => {
                    again.notify_one();
                    return;
                }
                Some((_, std::cmp::Ordering::Greater, take)) => take,
                _ => None,
            };
            if take.is_none() && inner.accept_tx.capacity() == 0 {
                return;
            }
            let mut out = Vec::new();
            let conn = Conn::incoming(&p, now, &mut out);
            let sh = Arc::new(Shared {
                addr: from,
                key,
                udp: inner.udp.clone(),
                inner: Arc::downgrade(inner),
                st: Mutex::new(ConnBox {
                    conn,
                    read_waker: None,
                    write_waker: None,
                    connect_waker: None,
                    reader: true,
                    writer: true,
                }),
            });
            inner.conns.lock().insert(key, sh.clone());
            sh.send(out);
            let mut stream = UtpStream::new(sh.clone());
            if let Some(tx) = take {
                match tx.send(stream) {
                    Ok(()) => {
                        inner.settled.lock().insert(from, now + SETTLED);
                        return;
                    }
                    Err(s) => stream = s,
                }
            }
            if inner.accept_tx.try_send(stream).is_err() {
                sh.forget();
            }
            return;
        }
        None => return,
    };
    let mut out = Vec::new();
    {
        let mut st = sh.st.lock();
        st.conn.on_packet(&p, now, &mut out);
        if st.conn.need_ack {
            acks.insert(key);
        }
        st.wake();
    }
    sh.send(out);
}

async fn recv_loop(inner: Weak<Inner>, cancel: CancellationToken) {
    let mut buf = vec![0u8; 65536];
    let mut acks = HashSet::new();
    loop {
        let Some(i) = inner.upgrade() else { return };
        let udp = i.udp.clone();
        drop(i);
        let r = tokio::select! {
            _ = cancel.cancelled() => return,
            r = udp.recv_from(&mut buf) => r,
        };
        let Some(inner) = inner.upgrade() else { return };
        match r {
            Ok((n, from)) => handle(&inner, &buf[..n], from, &mut acks),
            // Windows reports an ICMP "port unreachable" from an earlier send here.
            Err(e) => debug!("uTP recv: {e}"),
        }
        // Whatever else already arrived, then one ack per connection for all of it.
        for _ in 0..32 {
            match udp.try_recv_from(&mut buf) {
                Ok((n, from)) => handle(&inner, &buf[..n], from, &mut acks),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => debug!("uTP recv: {e}"),
            }
        }
        for key in acks.drain() {
            let sh = inner.conns.lock().get(&key).cloned();
            if let Some(sh) = sh {
                sh.with(|st, now, out| st.conn.send_ack(now, out));
            }
        }
    }
}

async fn tick_loop(inner: Weak<Inner>, cancel: CancellationToken) {
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = tick.tick() => {}
        }
        let Some(inner) = inner.upgrade() else { return };
        let all: Vec<Arc<Shared>> = inner.conns.lock().values().cloned().collect();
        for sh in all {
            let closed = sh.with(|st, now, out| {
                st.conn.tick(now, out);
                st.conn.state == State::Closed
            });
            if closed {
                sh.forget();
            }
        }
    }
}

/// A uTP connection.
pub struct UtpStream {
    /// `None` once split.
    sh: Option<Arc<Shared>>,
}

impl UtpStream {
    fn new(sh: Arc<Shared>) -> Self {
        Self { sh: Some(sh) }
    }

    pub fn remote_addr(&self) -> SocketAddr {
        self.sh.as_ref().expect("not split").addr
    }

    pub fn split(mut self) -> (UtpReadHalf, UtpWriteHalf) {
        let sh = self.sh.take().expect("not split");
        (UtpReadHalf { sh: sh.clone() }, UtpWriteHalf { sh })
    }
}

impl Drop for UtpStream {
    fn drop(&mut self) {
        if let Some(sh) = self.sh.take() {
            close_reader(&sh);
            close_writer(&sh);
        }
    }
}

fn close_reader(sh: &Shared) {
    sh.with(|st, _, _| {
        st.reader = false;
        st.conn.stop_reading();
    });
}

fn close_writer(sh: &Shared) {
    // The FIN goes out once the data is; the tick forgets the connection when it's acked.
    let gone = sh.with(|st, now, out| {
        st.writer = false;
        st.conn.finish(now, out);
        st.conn.state == State::Closed
    });
    if gone {
        sh.forget();
    }
}

pub struct UtpReadHalf {
    sh: Arc<Shared>,
}

pub struct UtpWriteHalf {
    sh: Arc<Shared>,
}

impl Drop for UtpReadHalf {
    fn drop(&mut self) {
        close_reader(&self.sh);
    }
}

impl Drop for UtpWriteHalf {
    fn drop(&mut self) {
        close_writer(&self.sh);
    }
}

impl AsyncReadVectored for UtpReadHalf {
    fn poll_read_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &mut [IoSliceMut<'_>],
    ) -> Poll<io::Result<usize>> {
        self.sh.with(|st, now, out| {
            let n = st.conn.read(bufs);
            if st.conn.need_ack {
                st.conn.send_ack(now, out);
            }
            if n > 0 || st.conn.eof || bufs.iter().all(|b| b.is_empty()) {
                return Poll::Ready(Ok(n));
            }
            if let Some(e) = st.conn.error {
                return Poll::Ready(Err(e.into()));
            }
            st.read_waker = Some(cx.waker().clone());
            Poll::Pending
        })
    }
}

impl AsyncRead for UtpReadHalf {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let dst = buf.initialize_unfilled();
        let mut bufs = [IoSliceMut::new(dst)];
        match self.poll_read_vectored(cx, &mut bufs) {
            Poll::Ready(Ok(n)) => {
                buf.advance(n);
                Poll::Ready(Ok(()))
            }
            Poll::Ready(Err(e)) => Poll::Ready(Err(e)),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl AsyncWrite for UtpWriteHalf {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.sh.with(|st, now, out| {
            if let Some(e) = st.conn.error {
                return Poll::Ready(Err(e.into()));
            }
            if st.conn.state == State::Closed {
                return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
            }
            let n = st.conn.write(data, now, out);
            if n > 0 || data.is_empty() {
                return Poll::Ready(Ok(n));
            }
            st.write_waker = Some(cx.waker().clone());
            Poll::Pending
        })
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.sh.with(|st, now, out| st.conn.finish(now, out));
        Poll::Ready(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn sock() -> UtpSocket {
        UtpSocket::bind(
            (Ipv4Addr::LOCALHOST, 0).into(),
            false,
            CancellationToken::new(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn a_connection_carries_data_both_ways_and_ends() {
        let (a, b) = (sock(), sock());
        let to = b.local_addr();
        let server = tokio::spawn(async move {
            let s = b.accept().await.unwrap();
            let (mut r, mut w) = s.split();
            let mut got = Vec::new();
            r.read_to_end(&mut got).await.unwrap();
            w.write_all(&got[..1000]).await.unwrap();
            w.shutdown().await.unwrap();
            got
        });
        let s = a.connect(to).await.unwrap();
        let (mut r, mut w) = s.split();
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i % 253) as u8).collect();
        w.write_all(&data).await.unwrap();
        w.shutdown().await.unwrap();
        let mut back = Vec::new();
        r.read_to_end(&mut back).await.unwrap();
        assert_eq!(back, data[..1000]);
        assert!(server.await.unwrap() == data);
    }

    /// Two home routers between `a` and `b`, as Linux does them: a router keeps the port,
    /// and lets a packet in only once its own side has sent one to that address. Returns
    /// the routers' public addresses (where `b` and `a` dial). Each router is a socket on
    /// another loopback address with its side's port.
    /// `delay`: each way, on the made-up internet between them.
    fn routers(a: SocketAddr, b: SocketAddr, delay: Duration) -> (SocketAddr, SocketAddr) {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        let pub_a = SocketAddr::from(([127, 0, 0, 3], a.port()));
        let pub_b = SocketAddr::from(([127, 0, 0, 4], b.port()));
        let ra = Arc::new(std::net::UdpSocket::bind(pub_a).unwrap());
        let rb = Arc::new(std::net::UdpSocket::bind(pub_b).unwrap());
        // Whether a's side sent to b's router (so a's router lets b in), and the other way.
        let (a_out, b_out) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        // A packet `inside` sent to `far` router's address: out through `near` router, in
        // through `far` if `far`'s side opened it; delivered from `near`'s address.
        let run = move |far: Arc<std::net::UdpSocket>,
                        near: Arc<std::net::UdpSocket>,
                        inside: SocketAddr,
                        to: SocketAddr,
                        mine: Arc<AtomicBool>,
                        theirs: Arc<AtomicBool>| {
            std::thread::spawn(move || {
                let mut buf = [0u8; 2048];
                while let Ok((n, from)) = far.recv_from(&mut buf) {
                    if from != inside {
                        continue;
                    }
                    mine.store(true, Relaxed);
                    if theirs.load(Relaxed) {
                        if delay.is_zero() {
                            let _ = near.send_to(&buf[..n], to);
                        } else {
                            let (near, pkt) = (near.clone(), buf[..n].to_vec());
                            std::thread::spawn(move || {
                                std::thread::sleep(delay);
                                let _ = near.send_to(&pkt, to);
                            });
                        }
                    }
                }
            });
        };
        // a sends to pub_b: arrives at b from pub_a.
        run(rb.clone(), ra.clone(), a, b, a_out.clone(), b_out.clone());
        run(ra, rb, b, a, b_out, a_out);
        (pub_a, pub_b)
    }

    fn sock_at(ip: [u8; 4]) -> UtpSocket {
        UtpSocket::bind((ip, 0).into(), false, CancellationToken::new()).unwrap()
    }

    #[tokio::test]
    async fn both_sides_punching_keep_the_same_connection() {
        // A round trip of 400 ms is longer than the first steps of the SYN schedule: SYNs
        // still under way when the first is answered.
        for (b_late, delay) in [(0, 0), (300, 0), (300, 200)] {
            let delay = Duration::from_millis(delay);
            let (a, b) = (sock_at([127, 0, 0, 1]), sock_at([127, 0, 0, 2]));
            let (pub_a, pub_b) = routers(a.local_addr(), b.local_addr(), delay);
            let started = Instant::now();
            let (ra, rb) = tokio::join!(
                tokio::time::timeout(Duration::from_secs(5), a.punch(pub_b)),
                async {
                    tokio::time::sleep(Duration::from_millis(b_late)).await;
                    tokio::time::timeout(Duration::from_secs(5), b.punch(pub_a)).await
                },
            );
            let ((sa, a_answers), (sb, b_answers)) = (ra.unwrap().unwrap(), rb.unwrap().unwrap());
            // One side dialed the connection both keep, the other answers on it.
            eprintln!(
                "case {b_late} {delay:?}: a port {} answers {a_answers}, b port {} answers {b_answers}",
                a.local_addr().port(),
                b.local_addr().port()
            );
            assert_ne!(a_answers, b_answers);
            // Soon after the later side starts: its first SYN opens its router, and the
            // other side's next SYN (or its answer) comes straight through.
            let took = started.elapsed();
            let limit = Duration::from_millis(b_late + 700) + delay * 4;
            assert!(took < limit, "{b_late} {delay:?}: {took:?}");
            // The same connection at both ends: what one writes, the other reads.
            let (mut ar, mut aw) = sa.split();
            let (mut br, mut bw) = sb.split();
            aw.write_all(b"from a").await.unwrap();
            bw.write_all(b"from b").await.unwrap();
            let mut got = [0u8; 6];
            tokio::time::timeout(Duration::from_secs(2), br.read_exact(&mut got))
                .await
                .expect("b holds another connection than a")
                .unwrap();
            assert_eq!(&got, b"from a");
            tokio::time::timeout(Duration::from_secs(2), ar.read_exact(&mut got))
                .await
                .expect("a holds another connection than b")
                .unwrap();
            assert_eq!(&got, b"from b");
        }
    }

    #[tokio::test]
    async fn a_dial_to_nobody_fails() {
        let a = sock();
        // A port with nothing behind it.
        let dead = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let to = dead.local_addr().unwrap();
        drop(dead);
        let r = tokio::time::timeout(Duration::from_secs(10), a.connect(to)).await;
        assert!(matches!(r, Ok(Err(_))));
    }

    #[tokio::test]
    async fn dht_messages_go_to_the_dht() {
        let a = sock();
        let (_udp, mut rx) = a.dht();
        let other = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        other.send_to(b"d1:y1:qe", a.local_addr()).unwrap();
        let (pkt, from) = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(pkt, b"d1:y1:qe");
        assert_eq!(from, other.local_addr().unwrap());
    }
}
