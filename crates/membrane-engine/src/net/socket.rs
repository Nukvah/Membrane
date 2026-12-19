//! Dual-stack sockets: one IPv6 socket that also takes IPv4, with addresses given back
//! as plain IPv4 where the peer is on IPv4.
//!
//! An IPv6 socket bound to `[::]` with `IPV6_V6ONLY` off gets IPv4 traffic too, under
//! v4-mapped addresses (`::ffff:a.b.c.d`). The rest of the engine only ever sees
//! `a.b.c.d`: a peer seen once by IPv4 and once by mapped IPv6 would be two peers.

use std::{
    io,
    net::{IpAddr, SocketAddr},
};

use socket2::{Domain, Protocol, SockAddr, Socket, Type};

/// Waiting connections the kernel keeps for a listener before refusing more.
const BACKLOG: i32 = 1024;

/// `addr` with a v4-mapped IPv6 address turned back into IPv4.
pub fn plain(addr: SocketAddr) -> SocketAddr {
    match addr {
        SocketAddr::V6(v6) => match v6.ip().to_ipv4_mapped() {
            Some(v4) => SocketAddr::new(IpAddr::V4(v4), v6.port()),
            None => addr,
        },
        v4 => v4,
    }
}

/// A socket for `addr`: dual-stack when `addr` is IPv6 and `dual` is set.
fn socket(addr: SocketAddr, ty: Type, protocol: Protocol, dual: bool) -> io::Result<Socket> {
    let sock = Socket::new(Domain::for_address(addr), ty, Some(protocol))?;
    if addr.is_ipv6() {
        sock.set_only_v6(!dual)?;
    }
    // A restart can bind the port again while the old connections sit in TIME_WAIT.
    // On Windows the flag would let a second program take a UDP port that is in use.
    if cfg!(not(windows)) || protocol == Protocol::TCP {
        sock.set_reuse_address(true)?;
    }
    sock.set_nonblocking(true)?;
    sock.bind(&SockAddr::from(addr))?;
    Ok(sock)
}

/// A TCP listener whose accepted addresses are [`plain`].
#[derive(Debug)]
pub struct TcpListener {
    inner: tokio::net::TcpListener,
    addr: SocketAddr,
}

impl TcpListener {
    /// Listens on `addr`; on IPv6, for IPv4 too when `dual` is set.
    pub fn bind(addr: SocketAddr, dual: bool) -> io::Result<Self> {
        let sock = socket(addr, Type::STREAM, Protocol::TCP, dual)?;
        sock.listen(BACKLOG)?;
        let inner = tokio::net::TcpListener::from_std(sock.into())?;
        let addr = inner.local_addr()?;
        Ok(Self { inner, addr })
    }

    /// The address bound, with the port the system picked when 0 was asked for.
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub async fn accept(&self) -> io::Result<(tokio::net::TcpStream, SocketAddr)> {
        let (stream, addr) = self.inner.accept().await?;
        Ok((stream, plain(addr)))
    }
}

/// Opens a TCP connection to `addr`, over IPv4 or IPv6 as `addr` is.
pub async fn tcp_connect(addr: SocketAddr) -> io::Result<tokio::net::TcpStream> {
    let sock = match addr {
        SocketAddr::V4(_) => tokio::net::TcpSocket::new_v4()?,
        SocketAddr::V6(_) => tokio::net::TcpSocket::new_v6()?,
    };
    sock.connect(addr).await
}

/// Keeps at most one block of not-yet-sent data in the kernel. By default it takes as much as
/// the send buffer grows to, and on a busy upload every later message on that connection, our
/// own requests too, waits seconds behind it; the rest waits in the writer instead, which
/// sends small messages first (`wire::conn`). In `tft` (swarmbench) 16 KiB finishes in 21.6 s,
/// 128 KiB in 33.5, 256 KiB in 50, none in 76. Linux only; elsewhere the default stays.
pub fn small_send_queue(stream: &tokio::net::TcpStream) {
    #[cfg(target_os = "linux")]
    {
        if let Err(e) = socket2::SockRef::from(stream).set_tcp_notsent_lowat(NOT_SENT_MAX) {
            tracing::debug!("TCP_NOTSENT_LOWAT: {e}");
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = stream;
}

/// See [`small_send_queue`].
#[cfg(target_os = "linux")]
const NOT_SENT_MAX: u32 = 16 * 1024;

/// A UDP socket whose senders are [`plain`], and which sends to IPv4 addresses from a
/// dual-stack IPv6 socket.
#[derive(Debug)]
pub struct UdpSocket {
    inner: tokio::net::UdpSocket,
    addr: SocketAddr,
}

impl UdpSocket {
    /// Binds `addr`; on IPv6, for IPv4 too when `dual` is set.
    pub fn bind(addr: SocketAddr, dual: bool) -> io::Result<Self> {
        let sock = socket(addr, Type::DGRAM, Protocol::UDP, dual)?;
        let inner = tokio::net::UdpSocket::from_std(sock.into())?;
        let addr = inner.local_addr()?;
        Ok(Self { inner, addr })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Asks the kernel to hold up to `bytes` of datagrams we haven't read yet; it may give
    /// less (Linux caps it at `net.core.rmem_max`). Returns what it gave.
    pub fn set_recv_buffer(&self, bytes: usize) -> io::Result<usize> {
        let sock = socket2::SockRef::from(&self.inner);
        sock.set_recv_buffer_size(bytes)?;
        sock.recv_buffer_size()
    }

    pub async fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        let (len, addr) = self.inner.recv_from(buf).await?;
        Ok((len, plain(addr)))
    }

    pub async fn send_to(&self, buf: &[u8], addr: SocketAddr) -> io::Result<usize> {
        self.inner.send_to(buf, self.target(addr)).await
    }

    /// A datagram if one is waiting, else `WouldBlock`.
    pub fn try_recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        let (len, addr) = self.inner.try_recv_from(buf)?;
        Ok((len, plain(addr)))
    }

    /// Sends now or not at all: a full send buffer drops the datagram, as the network might.
    pub fn try_send_to(&self, buf: &[u8], addr: SocketAddr) -> io::Result<usize> {
        self.inner.try_send_to(buf, self.target(addr))
    }

    /// An IPv6 socket reaches an IPv4 address only by its v4-mapped form.
    fn target(&self, addr: SocketAddr) -> SocketAddr {
        match (self.addr, addr) {
            (SocketAddr::V6(_), SocketAddr::V4(v4)) => {
                SocketAddr::new(IpAddr::V6(v4.ip().to_ipv6_mapped()), v4.port())
            }
            _ => addr,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const ANY6: SocketAddr = SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0);

    fn v6_works() -> bool {
        std::net::UdpSocket::bind("[::1]:0").is_ok()
    }

    #[test]
    fn plain_unmaps_only_mapped_addresses() {
        let mapped: SocketAddr = "[::ffff:10.1.2.3]:6881".parse().unwrap();
        assert_eq!(plain(mapped), "10.1.2.3:6881".parse().unwrap());
        let v6: SocketAddr = "[2001:db8::1]:6881".parse().unwrap();
        assert_eq!(plain(v6), v6);
        let v4: SocketAddr = "10.1.2.3:1".parse().unwrap();
        assert_eq!(plain(v4), v4);
    }

    #[tokio::test]
    async fn dual_stack_tcp_takes_ipv4_and_reports_it_plain() {
        if !v6_works() {
            return;
        }
        let l = TcpListener::bind(ANY6, true).unwrap();
        let port = l.local_addr().port();
        assert_ne!(port, 0);
        let dial = tokio::spawn(async move {
            let mut s = tcp_connect((Ipv4Addr::LOCALHOST, port).into())
                .await
                .unwrap();
            s.write_all(b"hi").await.unwrap();
        });
        let (mut s, from) = l.accept().await.unwrap();
        assert_eq!(from.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
        let mut buf = [0; 2];
        s.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"hi");
        dial.await.unwrap();
    }

    #[tokio::test]
    async fn ipv6_only_tcp_refuses_ipv4() {
        if !v6_works() {
            return;
        }
        let l = TcpListener::bind(ANY6, false).unwrap();
        let port = l.local_addr().port();
        assert!(
            tcp_connect((Ipv4Addr::LOCALHOST, port).into())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn dual_stack_udp_sends_to_and_hears_from_ipv4() {
        if !v6_works() {
            return;
        }
        let dual = UdpSocket::bind(ANY6, true).unwrap();
        let v4 = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0).into(), false).unwrap();
        dual.send_to(b"ping", v4.local_addr()).await.unwrap();
        let mut buf = [0; 8];
        let (n, from) = v4.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], b"ping");
        assert_eq!(from.port(), dual.local_addr().port());
        v4.send_to(b"pong", (Ipv4Addr::LOCALHOST, from.port()).into())
            .await
            .unwrap();
        let (n, from) = dual.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], b"pong");
        assert_eq!(from, v4.local_addr());
    }

    #[tokio::test]
    async fn ipv4_udp_works_alone() {
        let a = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0).into(), true).unwrap();
        let b = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0).into(), true).unwrap();
        a.send_to(b"x", b.local_addr()).await.unwrap();
        let mut buf = [0; 1];
        assert_eq!(b.recv_from(&mut buf).await.unwrap(), (1, a.local_addr()));
    }
}
