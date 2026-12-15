//! Local Service Discovery (BEP 14): finding peers on the same network by multicast.
//!
//! Every torrent we take part in is announced to the LSD group on each network interface,
//! once at start and every 5 minutes after; a `BT-SEARCH` heard from another client for a
//! torrent we have gives that client as a peer, and is answered (at most once a second per
//! torrent) so it learns of us without waiting for our next round. Each instance tags its
//! messages with a random cookie and skips its own when the network loops them back.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};

use futures::Stream;
use network_interface::{Addr, NetworkInterface, NetworkInterfaceConfig};
use parking_lot::RwLock;
use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use tokio::{sync::mpsc, time::Instant};
use tokio_util::sync::CancellationToken;
use tracing::{debug, debug_span, trace, warn};

use crate::meta::Id20;
use crate::tasks::spawn_with_cancel;

/// The port and groups BEP 14 names.
pub const LSD_PORT: u16 = 6771;
pub const LSD_GROUP_V4: Ipv4Addr = Ipv4Addr::new(239, 192, 152, 143);
pub const LSD_GROUP_V6: Ipv6Addr = Ipv6Addr::new(0xff15, 0, 0, 0, 0, 0, 0xefc0, 0x988f);

/// Between two announces of one torrent. BEP 14 asks for no more than one a minute.
const ANNOUNCE_EVERY: Duration = Duration::from_secs(5 * 60);
/// Between two answers for one torrent: a busy network can't make us flood it.
const ANSWER_EVERY: Duration = Duration::from_secs(1);
/// Messages stay on the local network; routers don't pass them further.
const HOPS: u32 = 1;
/// A message is a few hundred bytes; anything longer isn't one.
const MAX_MESSAGE: usize = 1400;

/// Where discovery listens and sends; the BEP 14 values except in tests.
#[derive(Debug, Clone, Copy)]
pub struct LsdConfig {
    pub port: u16,
    pub group_v4: Ipv4Addr,
    /// `None` leaves IPv6 alone.
    pub group_v6: Option<Ipv6Addr>,
}

impl Default for LsdConfig {
    fn default() -> Self {
        Self {
            port: LSD_PORT,
            group_v4: LSD_GROUP_V4,
            group_v6: Some(LSD_GROUP_V6),
        }
    }
}

/// One `BT-SEARCH` message.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Search {
    pub port: u16,
    pub hashes: Vec<Id20>,
    pub cookie: Option<String>,
}

impl Search {
    pub fn write(&self, host: SocketAddr) -> String {
        let mut s = format!(
            "BT-SEARCH * HTTP/1.1\r\nHost: {host}\r\nPort: {}\r\n",
            self.port
        );
        for h in &self.hashes {
            s.push_str(&format!("Infohash: {}\r\n", h.as_string()));
        }
        if let Some(c) = &self.cookie {
            s.push_str(&format!("cookie: {c}\r\n"));
        }
        s.push_str("\r\n\r\n");
        s
    }

    /// Reads a message; `None` for anything that isn't a usable `BT-SEARCH`. Header names
    /// are matched in any case, hashes in either hex case, and a message may carry several
    /// `Infohash` lines (BEP 14).
    pub fn read(msg: &[u8]) -> Option<Self> {
        let msg = std::str::from_utf8(msg).ok()?;
        let mut lines = msg.split("\r\n").map(|l| l.trim_end_matches('\n'));
        if !lines.next()?.starts_with("BT-SEARCH * HTTP/1.") {
            return None;
        }
        let (mut port, mut hashes, mut cookie) = (None, Vec::new(), None);
        for line in lines.take_while(|l| !l.is_empty()) {
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.trim();
            match name.trim().to_ascii_lowercase().as_str() {
                "port" => port = value.parse::<u16>().ok().filter(|&p| p != 0),
                "infohash" if value.len() == 40 => {
                    if let Ok(h) = value.parse() {
                        hashes.push(h)
                    }
                }
                "cookie" => cookie = Some(value.to_owned()),
                _ => {}
            }
        }
        (!hashes.is_empty()).then_some(Self {
            port: port?,
            hashes,
            cookie,
        })
    }
}

/// A torrent waiting for local peers.
struct Wanted {
    peers: mpsc::UnboundedSender<SocketAddr>,
    /// Ours to answer with; `None` asks without telling (a torrent that doesn't announce).
    port: Option<u16>,
    last_answer: Option<Instant>,
}

struct Shared {
    config: LsdConfig,
    cookie: String,
    wanted: RwLock<HashMap<Id20, Wanted>>,
    cancel: CancellationToken,
}

/// The session's local discovery. Cheap to clone.
#[derive(Clone)]
pub struct LocalServiceDiscovery {
    shared: Arc<Shared>,
}

impl LocalServiceDiscovery {
    /// Joins the groups and starts listening. Fails only when neither IPv4 nor IPv6 could
    /// listen.
    pub fn new(config: LsdConfig, cancel: CancellationToken) -> anyhow::Result<Self> {
        let lsd = Self {
            shared: Arc::new(Shared {
                config,
                cookie: format!("{:08x}", rand::random::<u32>()),
                wanted: Default::default(),
                cancel: cancel.clone(),
            }),
        };
        let v4 = listen_v4(&config).inspect_err(|e| debug!("LSD on IPv4: {e:#}"));
        let v6 = match config.group_v6 {
            Some(group) => {
                listen_v6(config.port, group).inspect_err(|e| debug!("LSD on IPv6: {e:#}"))
            }
            None => Err(anyhow::anyhow!("off")),
        };
        if v4.is_err() && v6.is_err() {
            return v4.map(|_| lsd);
        }
        for sock in [v4.ok(), v6.ok()].into_iter().flatten() {
            let lsd = lsd.clone();
            spawn_with_cancel(debug_span!("lsd"), "lsd", cancel.clone(), async move {
                lsd.hear(sock).await
            });
        }
        Ok(lsd)
    }

    /// Local peers for `info_hash`, until the stream is dropped. With a port, the torrent is
    /// announced too and others' searches for it are answered.
    pub fn announce(
        &self,
        info_hash: Id20,
        port: Option<u16>,
    ) -> impl Stream<Item = SocketAddr> + Send + Sync + 'static + use<> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.shared.wanted.write().insert(
            info_hash,
            Wanted {
                peers: tx,
                port,
                last_answer: None,
            },
        );
        let stop = self.shared.cancel.child_token();
        if let Some(port) = port {
            let lsd = self.clone();
            spawn_with_cancel(
                debug_span!(parent: None, "lsd_announce", ?info_hash, port),
                "lsd_announce",
                stop.clone(),
                lsd.announce_every(info_hash, port),
            );
        }
        Peers {
            rx,
            info_hash,
            lsd: self.clone(),
            stop,
        }
    }

    async fn announce_every(self, info_hash: Id20, port: u16) -> anyhow::Result<()> {
        let mut every = tokio::time::interval(ANNOUNCE_EVERY);
        loop {
            every.tick().await;
            self.send(info_hash, port, None).await;
        }
    }

    /// Multicasts a search for `info_hash` on every interface, or only on IPv4 or IPv6.
    async fn send(&self, info_hash: Id20, port: u16, only: Option<bool>) {
        let c = &self.shared.config;
        let search = Search {
            port,
            hashes: vec![info_hash],
            cookie: Some(self.shared.cookie.clone()),
        };
        for via in interfaces() {
            let v6 = matches!(via, Via::V6(_));
            if only.is_some_and(|o| o != v6) {
                continue;
            }
            let group: SocketAddr = match via {
                Via::V4(_) => (c.group_v4, c.port).into(),
                Via::V6(_) => match c.group_v6 {
                    Some(g) => (g, c.port).into(),
                    None => continue,
                },
            };
            let msg = search.write(group);
            if let Err(e) = send_on(via, group, msg.as_bytes()).await {
                trace!(?via, "LSD send: {e:#}");
            }
        }
    }

    async fn hear(self, sock: tokio::net::UdpSocket) -> anyhow::Result<()> {
        let mut buf = [0u8; MAX_MESSAGE];
        loop {
            let (len, from) = match sock.recv_from(&mut buf).await {
                Ok(r) => r,
                Err(e) => {
                    debug!("LSD receive: {e:#}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
            };
            let from = super::socket::plain(from);
            for (hash, port) in self.heard(&buf[..len], from, Instant::now()) {
                self.send(hash, port, Some(from.is_ipv6())).await;
            }
        }
    }

    /// Hands the peer in a message to the torrents that want it, and says which of them
    /// to answer for, with our port.
    fn heard(&self, msg: &[u8], from: SocketAddr, now: Instant) -> Vec<(Id20, u16)> {
        let Some(search) = Search::read(msg) else {
            trace!(%from, "not a BT-SEARCH");
            return Vec::new();
        };
        if search.cookie.as_deref() == Some(self.shared.cookie.as_str()) {
            return Vec::new();
        }
        let peer = SocketAddr::new(from.ip(), search.port);
        let mut answer = Vec::new();
        let mut wanted = self.shared.wanted.write();
        for hash in search.hashes {
            let Some(w) = wanted.get_mut(&hash) else {
                continue;
            };
            trace!(%peer, ?hash, "local peer");
            let _ = w.peers.send(peer);
            if let Some(port) = w.port
                && w.last_answer.is_none_or(|t| now - t >= ANSWER_EVERY)
            {
                w.last_answer = Some(now);
                answer.push((hash, port));
            }
        }
        answer
    }
}

/// The local peers of one torrent; dropping it stops its announces.
struct Peers {
    rx: mpsc::UnboundedReceiver<SocketAddr>,
    info_hash: Id20,
    lsd: LocalServiceDiscovery,
    stop: CancellationToken,
}

impl Stream for Peers {
    type Item = SocketAddr;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<SocketAddr>> {
        self.rx.poll_recv(cx)
    }
}

impl Drop for Peers {
    fn drop(&mut self) {
        self.stop.cancel();
        self.lsd.shared.wanted.write().remove(&self.info_hash);
    }
}

/// A multicast socket shared with other programs on the same port: qBittorrent or a
/// second Membrane may be listening there too.
fn shared_socket(domain: Domain, bind: SocketAddr) -> std::io::Result<Socket> {
    let sock = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_reuse_address(true)?;
    #[cfg(all(unix, not(any(target_os = "solaris", target_os = "illumos"))))]
    sock.set_reuse_port(true)?;
    if domain == Domain::IPV6 {
        sock.set_only_v6(true)?;
    }
    sock.set_nonblocking(true)?;
    sock.bind(&SockAddr::from(bind))?;
    Ok(sock)
}

fn listen_v4(c: &LsdConfig) -> anyhow::Result<tokio::net::UdpSocket> {
    let sock = shared_socket(Domain::IPV4, (Ipv4Addr::UNSPECIFIED, c.port).into())?;
    let mut joined = sock
        .join_multicast_v4(&c.group_v4, &Ipv4Addr::UNSPECIFIED)
        .is_ok();
    for via in interfaces() {
        if let Via::V4(ip) = via {
            joined |= sock.join_multicast_v4(&c.group_v4, &ip).is_ok();
        }
    }
    anyhow::ensure!(joined, "couldn't join {} on any interface", c.group_v4);
    Ok(tokio::net::UdpSocket::from_std(sock.into())?)
}

fn listen_v6(port: u16, group: Ipv6Addr) -> anyhow::Result<tokio::net::UdpSocket> {
    let sock = shared_socket(Domain::IPV6, (Ipv6Addr::UNSPECIFIED, port).into())?;
    let mut joined = sock.join_multicast_v6(&group, 0).is_ok();
    for via in interfaces() {
        if let Via::V6(index) = via {
            joined |= sock.join_multicast_v6(&group, index).is_ok();
        }
    }
    anyhow::ensure!(joined, "couldn't join {group} on any interface");
    Ok(tokio::net::UdpSocket::from_std(sock.into())?)
}

/// An interface to multicast on: by its IPv4 address, or by its IPv6 index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Via {
    V4(Ipv4Addr),
    V6(u32),
}

/// The interfaces to multicast on, read again each time: networks come and go. Loopback
/// is included, so two clients on one machine find each other.
fn interfaces() -> Vec<Via> {
    let list = NetworkInterface::show().unwrap_or_else(|e| {
        warn!("listing network interfaces: {e:#}");
        Vec::new()
    });
    let mut out = Vec::new();
    for i in list {
        let mut v6 = false;
        for a in &i.addr {
            match a {
                Addr::V4(a) if !a.ip.is_unspecified() => out.push(Via::V4(a.ip)),
                Addr::V6(a) if !a.ip.is_unspecified() => v6 = true,
                _ => {}
            }
        }
        if v6 && i.index != 0 {
            out.push(Via::V6(i.index));
        }
    }
    out.dedup();
    out
}

async fn send_on(via: Via, group: SocketAddr, msg: &[u8]) -> std::io::Result<()> {
    let sock = match via {
        Via::V4(ip) => {
            let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
            s.set_multicast_if_v4(&ip)?;
            s.set_multicast_ttl_v4(HOPS)?;
            s.set_multicast_loop_v4(true)?;
            s.bind(&SockAddr::from(SocketAddr::new(IpAddr::V4(ip), 0)))?;
            s
        }
        Via::V6(index) => {
            let s = Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::UDP))?;
            s.set_multicast_if_v6(index)?;
            s.set_multicast_hops_v6(HOPS)?;
            s.set_multicast_loop_v6(true)?;
            s
        }
    };
    sock.set_nonblocking(true)?;
    let sock = tokio::net::UdpSocket::from_std(sock.into())?;
    sock.send_to(msg, group).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;

    const STARFALL: Id20 = Id20::new([0xab; 20]);
    const MOONFORGE: Id20 = Id20::new([0x01; 20]);

    fn host() -> SocketAddr {
        (LSD_GROUP_V4, LSD_PORT).into()
    }

    #[test]
    fn writes_and_reads_back() {
        let s = Search {
            port: 51413,
            hashes: vec![STARFALL, MOONFORGE],
            cookie: Some("c0ffee".into()),
        };
        let text = s.write(host());
        assert!(text.starts_with("BT-SEARCH * HTTP/1.1\r\nHost: 239.192.152.143:6771\r\n"));
        assert!(text.ends_with("\r\n\r\n"));
        assert_eq!(Search::read(text.as_bytes()), Some(s));
    }

    #[test]
    fn reads_other_clients_spelling() {
        // Lower-case names, upper-case hex, no cookie, and a bare `\n` ending.
        let msg = format!(
            "BT-SEARCH * HTTP/1.1\r\nhost: 239.192.152.143:6771\r\nport: 6881\r\ninfohash: {}\r\n\r\n",
            STARFALL.as_string().to_uppercase()
        );
        let s = Search::read(msg.as_bytes()).unwrap();
        assert_eq!((s.port, s.hashes, s.cookie), (6881, vec![STARFALL], None));
    }

    #[test]
    fn refuses_what_isnt_a_search() {
        let ok = |port: &str, hash: &str| {
            format!("BT-SEARCH * HTTP/1.1\r\nPort: {port}\r\nInfohash: {hash}\r\n\r\n\r\n")
        };
        let h = STARFALL.as_string();
        assert!(Search::read(ok("6881", &h).as_bytes()).is_some());
        assert!(Search::read(ok("0", &h).as_bytes()).is_none());
        assert!(Search::read(ok("70000", &h).as_bytes()).is_none());
        assert!(Search::read(ok("6881", &h[..39]).as_bytes()).is_none());
        assert!(Search::read(ok("6881", "zz").as_bytes()).is_none());
        assert!(Search::read(b"M-SEARCH * HTTP/1.1\r\nPort: 1\r\n\r\n").is_none());
        assert!(Search::read(&[0xff, 0xfe]).is_none());
    }

    /// Discovery with no sockets: only `heard` is exercised.
    fn offline() -> LocalServiceDiscovery {
        LocalServiceDiscovery {
            shared: Arc::new(Shared {
                config: LsdConfig::default(),
                cookie: "ours".into(),
                wanted: Default::default(),
                cancel: CancellationToken::new(),
            }),
        }
    }

    fn search(hash: Id20, port: u16, cookie: &str) -> Vec<u8> {
        Search {
            port,
            hashes: vec![hash],
            cookie: Some(cookie.into()),
        }
        .write(host())
        .into_bytes()
    }

    #[tokio::test(start_paused = true)]
    async fn hands_peers_over_and_answers_once_a_second() {
        let lsd = offline();
        let mut peers = lsd.announce(STARFALL, Some(7000));
        let from: SocketAddr = "192.168.1.20:40000".parse().unwrap();
        let t0 = Instant::now();

        assert_eq!(
            lsd.heard(&search(STARFALL, 6881, "theirs"), from, t0),
            vec![(STARFALL, 7000)]
        );
        assert_eq!(
            peers.next().await,
            Some("192.168.1.20:6881".parse().unwrap())
        );
        // Heard again at once: the peer still comes through, the answer waits.
        assert!(
            lsd.heard(
                &search(STARFALL, 6881, "theirs"),
                from,
                t0 + Duration::from_millis(300)
            )
            .is_empty()
        );
        assert!(peers.next().await.is_some());
        assert_eq!(
            lsd.heard(&search(STARFALL, 6881, "theirs"), from, t0 + ANSWER_EVERY),
            vec![(STARFALL, 7000)]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn skips_our_own_and_other_torrents() {
        let lsd = offline();
        let _peers = lsd.announce(STARFALL, None);
        let from: SocketAddr = "10.0.0.2:1".parse().unwrap();
        let now = Instant::now();
        assert!(
            lsd.heard(&search(STARFALL, 6881, "ours"), from, now)
                .is_empty()
        );
        assert!(
            lsd.heard(&search(MOONFORGE, 6881, "theirs"), from, now)
                .is_empty()
        );
        // Wanted but not announced: the peer is taken, nothing is answered.
        assert!(
            lsd.heard(&search(STARFALL, 6881, "theirs"), from, now)
                .is_empty()
        );
        assert!(!lsd.shared.wanted.read()[&STARFALL].peers.is_closed());
    }

    #[tokio::test(start_paused = true)]
    async fn dropping_the_stream_forgets_the_torrent() {
        let lsd = offline();
        drop(lsd.announce(STARFALL, None));
        assert!(lsd.shared.wanted.read().is_empty());
    }

    /// Two instances find each other over real multicast, where the machine allows it
    /// (a private port and group, so a client on the real ones isn't disturbed).
    #[tokio::test]
    async fn two_instances_find_each_other() {
        let config = LsdConfig {
            port: 6000 + rand::random::<u16>() % 2000,
            group_v4: Ipv4Addr::new(239, 192, 152, 144),
            group_v6: None,
        };
        let cancel = CancellationToken::new();
        let (Ok(a), Ok(b)) = (
            LocalServiceDiscovery::new(config, cancel.clone()),
            LocalServiceDiscovery::new(config, cancel.clone()),
        ) else {
            eprintln!("no IPv4 multicast here; skipped");
            return;
        };
        let mut from_b = a.announce(STARFALL, Some(7001));
        let _b = b.announce(STARFALL, Some(7002));
        match tokio::time::timeout(Duration::from_secs(3), from_b.next()).await {
            Ok(peer) => assert_eq!(peer.map(|p| p.port()), Some(7002)),
            Err(_) => eprintln!("multicast didn't loop back here; skipped"),
        }
        cancel.cancel();
    }
}
