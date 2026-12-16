//! Listening for peers: a TCP listener, a uTP socket, or both on the same port.

use std::{
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
};

use anyhow::Context;
use librqbit_utp::{UtpSocketUdp, UtpSocketUdpOpts};
use tokio::io::AsyncWrite;
use tokio_util::sync::CancellationToken;
use tracing::{error, info};

use super::connect::ConnectionKind;
use super::socket::{TcpListener, small_send_queue};
use crate::wire::io::AsyncReadVectored;

/// Which transports take incoming peers.
#[derive(Debug, Clone, Copy)]
pub enum ListenerMode {
    TcpOnly,
    UtpOnly,
    TcpAndUtp,
}

impl ListenerMode {
    pub fn tcp_enabled(&self) -> bool {
        !matches!(self, ListenerMode::UtpOnly)
    }

    pub fn utp_enabled(&self) -> bool {
        !matches!(self, ListenerMode::TcpOnly)
    }
}

/// How long a uTP connection may go without a packet from the peer: past the 2 minutes
/// between keep-alives that BEP 3 allows.
const UTP_INACTIVITY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(150);

/// Incoming connections still in their handshake, at most, before the listener waits.
pub const DEFAULT_MAX_PENDING_INCOMING_HANDSHAKE_CHECKS: usize = 256;

#[derive(Debug, Clone)]
pub struct ListenerOptions {
    pub mode: ListenerMode,
    /// `[::]` listens on IPv6 and IPv4 both; port 0 lets the system pick.
    pub listen_addr: SocketAddr,
    pub enable_upnp_port_forwarding: bool,
    pub utp_opts: Option<librqbit_utp::SocketOpts>,
    /// The port told to trackers and peers, when it isn't the one listened on (a port
    /// forwarded to another).
    pub announce_port: Option<u16>,
    pub ipv4_only: bool,
    pub max_pending_incoming_handshake_checks: usize,
}

impl Default for ListenerOptions {
    fn default() -> Self {
        Self {
            mode: ListenerMode::TcpOnly,
            listen_addr: (Ipv6Addr::UNSPECIFIED, 0).into(),
            enable_upnp_port_forwarding: false,
            utp_opts: None,
            announce_port: None,
            ipv4_only: false,
            max_pending_incoming_handshake_checks: DEFAULT_MAX_PENDING_INCOMING_HANDSHAKE_CHECKS,
        }
    }
}

/// What [`ListenerOptions::start`] opened.
pub(crate) struct ListenResult {
    pub tcp_socket: Option<TcpListener>,
    pub utp_socket: Option<Arc<UtpSocketUdp>>,
    pub enable_upnp_port_forwarding: bool,
    /// The address listened on, with the port the system picked.
    pub addr: SocketAddr,
    /// `None` on loopback: nobody outside could reach it.
    pub announce_port: Option<u16>,
    pub max_pending_incoming_handshake_checks: usize,
}

impl ListenerOptions {
    /// Opens TCP first, then uTP on the port TCP got. Without TCP, uTP failing fails the
    /// start; with it, uTP is only logged as missing.
    pub(crate) async fn start(
        self,
        parent_span: Option<tracing::Id>,
        cancel: CancellationToken,
    ) -> anyhow::Result<ListenResult> {
        let mut addr = self.listen_addr;
        if self.ipv4_only && addr.is_ipv6() && addr.ip().is_unspecified() {
            addr = (Ipv4Addr::UNSPECIFIED, addr.port()).into();
        }

        let mut tcp_socket = None;
        if self.mode.tcp_enabled() {
            let l = TcpListener::bind(addr, !self.ipv4_only)
                .with_context(|| format!("error starting TCP listener on {addr}"))?;
            addr = l.local_addr();
            info!("Listening on TCP {addr} for incoming peer connections");
            tcp_socket = Some(l);
        }

        let mut utp_socket = None;
        if self.mode.utp_enabled() {
            let mut opts = self.utp_opts.unwrap_or_default();
            opts.cancellation_token = cancel;
            opts.parent_span = parent_span;
            opts.dont_wait_for_lastack = true;
            // librqbit_utp drops a connection the peer sent nothing on for 10 s. A quiet
            // connection is normal (both sides choked or done), and peers send keep-alives
            // only every minute or two: such a uTP connection, a relay for hole punching
            // among them, was lost after 10 s. Stalls are the wire's read timeout's job.
            opts.remote_inactivity_timeout
                .get_or_insert(UTP_INACTIVITY_TIMEOUT);
            match UtpSocketUdp::new_udp_with_opts(
                addr,
                opts,
                UtpSocketUdpOpts { bind_device: None },
            )
            .await
            {
                Ok(sock) => {
                    addr = sock.bind_addr();
                    info!("Listening on UDP {addr} for incoming uTP peer connections");
                    utp_socket = Some(sock);
                }
                Err(e) if tcp_socket.is_some() => error!("error listening on UDP {addr}: {e:#}"),
                Err(e) => return Err(e).context("error starting uTP listener"),
            }
        }

        let announce_port = match self.announce_port {
            Some(p) => Some(p),
            None if addr.ip().is_loopback() => None,
            None => Some(addr.port()),
        };
        Ok(ListenResult {
            tcp_socket,
            utp_socket,
            enable_upnp_port_forwarding: self.enable_upnp_port_forwarding,
            addr,
            announce_port,
            max_pending_incoming_handshake_checks: self.max_pending_incoming_handshake_checks,
        })
    }
}

/// A listener the session takes incoming peers from (`session::incoming`).
pub(crate) trait Accept {
    const KIND: ConnectionKind;

    async fn accept(
        &self,
    ) -> anyhow::Result<(
        SocketAddr,
        (
            impl AsyncReadVectored + Send + 'static,
            impl AsyncWrite + Unpin + Send + 'static,
        ),
    )>;
}

impl Accept for TcpListener {
    const KIND: ConnectionKind = ConnectionKind::Tcp;

    async fn accept(
        &self,
    ) -> anyhow::Result<(
        SocketAddr,
        (
            impl AsyncReadVectored + Send + 'static,
            impl AsyncWrite + Unpin + Send + 'static,
        ),
    )> {
        let (stream, addr) = TcpListener::accept(self)
            .await
            .context("error accepting TCP")?;
        small_send_queue(&stream);
        Ok((addr, stream.into_split()))
    }
}

impl Accept for Arc<UtpSocketUdp> {
    const KIND: ConnectionKind = ConnectionKind::Utp;

    async fn accept(
        &self,
    ) -> anyhow::Result<(
        SocketAddr,
        (
            impl AsyncReadVectored + Send + 'static,
            impl AsyncWrite + Unpin + Send + 'static,
        ),
    )> {
        let stream = UtpSocketUdp::accept(self)
            .await
            .context("error accepting uTP")?;
        let addr = stream.remote_addr();
        Ok((addr, stream.split()))
    }
}
