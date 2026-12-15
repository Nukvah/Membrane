//! Dialling peers: TCP first, uTP when TCP is slow or fails.

use std::{net::SocketAddr, sync::Arc, time::Duration};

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

/// How long TCP has alone before uTP is tried beside it. TCP gets the first go: every
/// client speaks it, and it costs no user-space congestion control.
const TCP_HEAD_START: Duration = Duration::from_secs(1);

type Halves = (BoxAsyncReadVectored, BoxAsyncWrite);

/// Dials peers for every torrent of a session.
#[derive(Debug)]
pub(crate) struct Connector {
    tcp: bool,
    /// The listening uTP socket: uTP dials go out from the port peers know.
    utp: Option<Arc<UtpSocketUdp>>,
    ipv4_only: bool,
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
        })
    }

    /// The first transport to connect wins; the other attempt is dropped.
    pub async fn connect(
        &self,
        addr: SocketAddr,
    ) -> Result<(ConnectionKind, BoxAsyncReadVectored, BoxAsyncWrite)> {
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

        let tcp_gave_up = Notify::new();
        let tcp = async {
            if !self.tcp {
                return Ok(None);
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
            if self.tcp {
                tokio::select! {
                    _ = tcp_gave_up.notified() => {}
                    _ = tokio::time::sleep(TCP_HEAD_START) => {}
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
                        // A stored permit: uTP may not be waiting yet.
                        tcp_gave_up.notify_one();
                    }
                },
                r = &mut utp, if utp_end.is_none() => match r {
                    Ok(Some((r, w))) => return Ok((ConnectionKind::Utp, r, w)),
                    other => utp_end = Some(other.err()),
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
}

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
}
