//! Dialling peers: TCP first, uTP when TCP is slow or fails. While no peer on the internet
//! has reached our TCP port (we are likely behind a router or a provider's shared address),
//! uTP goes first to peers on the internet: a peer that knows us by our uTP address can tell
//! others where to find us, and only uTP can be hole punched (BEP 55, [`Connector::punch`]).

use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use librqbit_utp::UtpSocketUdp;
use serde::Serialize;
use tokio::sync::Notify;
use tracing::debug;

use super::socket::{small_send_queue, tcp_connect};
use crate::wire::io::{BoxAsyncReadVectored, BoxAsyncWrite};
use crate::wire::{Error, PeerConnectionOptions, Result};

/// How a peer connection travels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ConnectionKind {
    #[serde(rename = "tcp")]
    Tcp,
    #[serde(rename = "utp")]
    Utp,
}

impl std::fmt::Display for ConnectionKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ConnectionKind::Tcp => "tcp",
            ConnectionKind::Utp => "uTP",
        })
    }
}

/// How the session dials peers.
pub struct ConnectionOptions {
    /// Off leaves uTP alone, which needs a uTP listener.
    pub enable_tcp: bool,
    pub peer_opts: Option<PeerConnectionOptions>,
}

impl Default for ConnectionOptions {
    fn default() -> Self {
        Self {
            enable_tcp: true,
            peer_opts: None,
        }
    }
}

/// How long the first transport has alone before the other is tried beside it. TCP gets the
/// first go: every client speaks it, and it costs no user-space congestion control. uTP gets
/// it instead while we look unreachable (see the module docs).
const HEAD_START: Duration = Duration::from_secs(1);

/// A hole punching dial sends a uTP SYN at these times (from the start), each a connection
/// attempt of its own; the first to be answered wins. The first SYN opens our router for
/// the peer's packets and is usually lost at the peer's router, which only opens once the
/// peer's own SYN went out: the later ones get through.
const PUNCH_SYNS: [Duration; 6] = [
    Duration::ZERO,
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
];

type Halves = (BoxAsyncReadVectored, BoxAsyncWrite);

/// Dials peers for every torrent of a session.
#[derive(Debug)]
pub(crate) struct Connector {
    tcp: bool,
    /// The listening uTP socket: uTP dials go out from the port peers know.
    utp: Option<Arc<UtpSocketUdp>>,
    ipv4_only: bool,
    /// A peer on the internet connected to our TCP port: we are reachable.
    reached: AtomicBool,
}

impl Connector {
    pub fn new(tcp: bool, utp: Option<Arc<UtpSocketUdp>>, ipv4_only: bool) -> anyhow::Result<Self> {
        anyhow::ensure!(
            tcp || utp.is_some(),
            "no way to connect to peers, enable TCP or uTP"
        );
        Ok(Self {
            tcp,
            utp,
            ipv4_only,
            reached: AtomicBool::new(false),
        })
    }

    /// Dials go out over TCP (else uTP only).
    pub fn tcp_enabled(&self) -> bool {
        self.tcp
    }

    /// A peer on the internet connected to our TCP port: TCP goes first again.
    pub fn mark_reached(&self) {
        self.reached.store(true, Ordering::Relaxed);
    }

    /// Whether uTP goes first to `addr` (see the module docs).
    fn utp_first(&self, addr: SocketAddr) -> bool {
        self.tcp
            && self.utp.is_some()
            && !self.reached.load(Ordering::Relaxed)
            && crate::torrent::info::is_public_ip(addr.ip())
    }

    fn check_addr(&self, addr: SocketAddr) -> Result<()> {
        if addr.port() == 0 {
            return Err(Error::Anyhow(anyhow::anyhow!(
                "invalid peer address (port 0): {addr}"
            )));
        }
        if self.ipv4_only && addr.is_ipv6() {
            return Err(Error::Anyhow(anyhow::anyhow!(
                "IPv6 is off, not dialling {addr}"
            )));
        }
        Ok(())
    }

    /// The first transport to connect wins; the other attempt is dropped.
    pub async fn connect(
        &self,
        addr: SocketAddr,
    ) -> Result<(ConnectionKind, BoxAsyncReadVectored, BoxAsyncWrite)> {
        self.check_addr(addr)?;
        let utp_first = self.utp_first(addr);

        // The first transport failed: the second needn't wait out its head start.
        let first_gave_up = Notify::new();
        let tcp = async {
            if !self.tcp {
                return Ok(None);
            }
            if utp_first {
                tokio::select! {
                    _ = first_gave_up.notified() => {}
                    _ = tokio::time::sleep(HEAD_START) => {}
                }
            }
            let stream = tcp_connect(addr).await?;
            debug!(?addr, "connected over TCP");
            small_send_queue(&stream);
            let (r, w) = stream.into_split();
            Ok::<Option<Halves>, std::io::Error>(Some((Box::new(r), Box::new(w))))
        };
        let utp = async {
            let Some(sock) = &self.utp else {
                return Ok(None);
            };
            if self.tcp && !utp_first {
                tokio::select! {
                    _ = first_gave_up.notified() => {}
                    _ = tokio::time::sleep(HEAD_START) => {}
                }
            }
            let stream = sock.connect(addr).await?;
            debug!(?addr, "connected over uTP");
            let (r, w) = stream.split();
            Ok::<Option<Halves>, librqbit_utp::Error>(Some((Box::new(r), Box::new(w))))
        };
        tokio::pin!(tcp, utp);

        // `Some(None)`: that transport is off; `Some(Some(e))`: it failed.
        let mut tcp_end: Option<Option<std::io::Error>> = None;
        let mut utp_end: Option<Option<librqbit_utp::Error>> = None;
        loop {
            tokio::select! {
                r = &mut tcp, if tcp_end.is_none() => match r {
                    Ok(Some((r, w))) => return Ok((ConnectionKind::Tcp, r, w)),
                    other => {
                        tcp_end = Some(other.err());
                        if !utp_first {
                            // A stored permit: uTP may not be waiting yet.
                            first_gave_up.notify_one();
                        }
                    }
                },
                r = &mut utp, if utp_end.is_none() => match r {
                    Ok(Some((r, w))) => return Ok((ConnectionKind::Utp, r, w)),
                    other => {
                        utp_end = Some(other.err());
                        if utp_first {
                            first_gave_up.notify_one();
                        }
                    }
                },
            }
            if let (Some(tcp), Some(utp)) = (&mut tcp_end, &mut utp_end) {
                return Err(match (tcp.take(), utp.take()) {
                    (Some(tcp), Some(utp)) => Error::Connect { tcp, utp },
                    (Some(tcp), None) => Error::TcpConnect(tcp),
                    (None, Some(utp)) => Error::UtpConnect(utp),
                    (None, None) => Error::ConnectDisabled,
                });
            }
        }
    }
    /// Dials `addr` over uTP only, for hole punching (BEP 55): the peer dials us at the same
    /// moment. Sends a SYN at each of [`PUNCH_SYNS`], keeping every attempt open; the first
    /// answered wins. The caller's connect timeout ends it. The peer's own SYN may get
    /// through first instead: it arrives as an incoming connection.
    pub async fn punch(
        &self,
        addr: SocketAddr,
    ) -> Result<(ConnectionKind, BoxAsyncReadVectored, BoxAsyncWrite)> {
        self.check_addr(addr)?;
        let Some(sock) = &self.utp else {
            return Err(Error::Anyhow(anyhow::anyhow!(
                "uTP is off, can't hole punch to {addr}"
            )));
        };
        let mut attempts: futures::stream::FuturesUnordered<_> = PUNCH_SYNS
            .iter()
            .map(|&after| async move {
                tokio::time::sleep(after).await;
                sock.connect(addr).await
            })
            .collect();
        let mut last = None;
        while let Some(r) = futures::StreamExt::next(&mut attempts).await {
            match r {
                Ok(stream) => {
                    debug!(?addr, "hole punched, connected over uTP");
                    let (r, w) = stream.split();
                    return Ok((ConnectionKind::Utp, Box::new(r), Box::new(w)));
                }
                Err(e) => last = Some(e),
            }
        }
        Err(match last {
            Some(e) => Error::UtpConnect(e),
            None => Error::ConnectDisabled,
        })
    }
}

/// Dials through [`Connector::punch`].
pub(crate) struct Punch<'a>(pub &'a Connector);

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn needs_a_transport() {
        assert!(Connector::new(false, None, false).is_err());
    }

    #[tokio::test]
    async fn refuses_port_zero_and_ipv6_when_off() {
        let c = Connector::new(true, None, true).unwrap();
        assert!(c.connect((Ipv4Addr::LOCALHOST, 0).into()).await.is_err());
        assert!(c.connect("[::1]:6881".parse().unwrap()).await.is_err());
    }

    #[tokio::test]
    async fn tcp_refused_is_a_tcp_error() {
        // A port that was just free: nothing listens there.
        let port = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let c = Connector::new(true, None, false).unwrap();
        match c.connect((Ipv4Addr::LOCALHOST, port).into()).await {
            Err(Error::TcpConnect(e)) => {
                assert_eq!(e.kind(), std::io::ErrorKind::ConnectionRefused)
            }
            other => panic!("{:?}", other.map(|(k, ..)| k)),
        }
    }

    #[tokio::test]
    async fn tcp_connects() {
        let l = super::super::socket::TcpListener::bind((Ipv4Addr::LOCALHOST, 0).into(), false)
            .unwrap();
        let c = Connector::new(true, None, false).unwrap();
        let (kind, ..) = c.connect(l.local_addr()).await.unwrap();
        assert_eq!(kind, ConnectionKind::Tcp);
    }

    async fn utp_socket() -> Arc<UtpSocketUdp> {
        let s = UtpSocketUdp::new_udp((Ipv4Addr::LOCALHOST, 0).into())
            .await
            .unwrap();
        // Whatever reaches it is taken, as the session's uTP listener does.
        let accepting = s.clone();
        tokio::spawn(async move { while accepting.accept().await.is_ok() {} });
        s
    }

    #[tokio::test]
    async fn punching_needs_utp() {
        let c = Connector::new(true, None, false).unwrap();
        assert!(c.punch((Ipv4Addr::LOCALHOST, 6881).into()).await.is_err());
    }

    #[tokio::test]
    async fn both_sides_punch_at_once() {
        let (a, b) = (utp_socket().await, utp_socket().await);
        let (a_addr, b_addr) = (a.bind_addr(), b.bind_addr());
        let ca = Connector::new(false, Some(a), false).unwrap();
        let cb = Connector::new(false, Some(b), false).unwrap();
        let limit = Duration::from_secs(10);
        let (ra, rb) = tokio::join!(
            tokio::time::timeout(limit, ca.punch(b_addr)),
            tokio::time::timeout(limit, cb.punch(a_addr)),
        );
        assert_eq!(ra.unwrap().unwrap().0, ConnectionKind::Utp);
        assert_eq!(rb.unwrap().unwrap().0, ConnectionKind::Utp);
    }

    #[tokio::test]
    async fn utp_goes_first_only_to_the_internet_while_unreached() {
        let sock = UtpSocketUdp::new_udp((Ipv4Addr::LOCALHOST, 0).into())
            .await
            .unwrap();
        let c = Connector::new(true, Some(sock), false).unwrap();
        let internet: SocketAddr = "198.51.100.7:6881".parse().unwrap();
        assert!(c.utp_first(internet));
        assert!(!c.utp_first("192.168.1.9:6881".parse().unwrap()));
        assert!(!c.utp_first("127.0.0.1:6881".parse().unwrap()));
        c.mark_reached();
        assert!(!c.utp_first(internet));
        // Without TCP there is nothing to put second.
        let utp_only = Connector::new(false, c.utp.clone(), false).unwrap();
        assert!(!utp_only.utp_first(internet));
    }
}
