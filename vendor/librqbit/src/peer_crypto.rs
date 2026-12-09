//! Membrane: encrypted peer connections (M7.4 part 3), the handshake done outside the crate.
//!
//! librqbit had no encryption. A [`PeerCrypto`] runs the encrypted handshake on a fresh
//! connection and returns the ciphers for the rest of it, if the data is to be encrypted,
//! and the bytes it read past the handshake; the connection code then wraps the streams
//! in [`DecryptRead`] and [`EncryptWrite`] and speaks BitTorrent as usual. A connection
//! that ends up unencrypted keeps its plain streams. Membrane's is
//! `membrane_engine::mse::Mse`.

use std::{
    fmt::Debug,
    future::Future,
    io::{self, IoSliceMut},
    pin::Pin,
    task::{Context, Poll, ready},
};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::{
    type_aliases::{BoxAsyncReadVectored, BoxAsyncWrite},
    vectored_traits::AsyncReadVectored,
};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type CryptoRead<'a> = &'a mut (dyn AsyncRead + Unpin + Send);
pub type CryptoWrite<'a> = &'a mut (dyn AsyncWrite + Unpin + Send);

/// The Encryption setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Encryption {
    /// Never encrypt; encrypted peers are turned away.
    Off,
    /// The encrypted handshake first, plaintext accepted.
    #[default]
    Allowed,
    /// Only encrypted connections.
    Required,
}

/// Encrypts or decrypts a stream in place, byte after byte.
pub trait StreamCipher: Send {
    fn apply(&mut self, data: &mut [u8]);
}

pub struct Cipher {
    pub decrypt: Box<dyn StreamCipher>,
    pub encrypt: Box<dyn StreamCipher>,
}

/// A connection after the encrypted handshake.
pub struct Encrypted {
    /// None: the data goes unencrypted (only the handshake was).
    pub cipher: Option<Cipher>,
    /// What the handshake read past its end, decrypted: the start of the peer's data.
    pub leftover: Vec<u8>,
    /// The torrent the connection is for.
    pub info_hash: [u8; 20],
}

pub trait PeerCrypto: Send + Sync + Debug {
    fn policy(&self) -> Encryption;

    /// The connecting side: `ia` (our BitTorrent handshake) is sent within the encrypted
    /// handshake, so it must not be sent again.
    fn initiate<'a>(
        &'a self,
        read: CryptoRead<'a>,
        write: CryptoWrite<'a>,
        info_hash: [u8; 20],
        ia: Vec<u8>,
    ) -> BoxFuture<'a, anyhow::Result<Encrypted>>;

    /// The answering side, for a connection that didn't start with a plain BitTorrent
    /// handshake. `first` are the bytes already read; `info_hashes` our torrents.
    fn respond<'a>(
        &'a self,
        read: CryptoRead<'a>,
        write: CryptoWrite<'a>,
        first: Vec<u8>,
        info_hashes: Vec<[u8; 20]>,
    ) -> BoxFuture<'a, anyhow::Result<Encrypted>>;
}

/// Decrypts what it reads, vectored reads included.
pub(crate) struct DecryptRead {
    inner: BoxAsyncReadVectored,
    cipher: Box<dyn StreamCipher>,
}

impl DecryptRead {
    pub(crate) fn new(inner: BoxAsyncReadVectored, cipher: Box<dyn StreamCipher>) -> Self {
        Self { inner, cipher }
    }
}

impl AsyncRead for DecryptRead {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        ready!(Pin::new(&mut this.inner).poll_read(cx, buf))?;
        this.cipher.apply(&mut buf.filled_mut()[before..]);
        Poll::Ready(Ok(()))
    }
}

impl AsyncReadVectored for DecryptRead {
    fn poll_read_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        vec: &mut [IoSliceMut<'_>],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let n = ready!(Pin::new(&mut this.inner).poll_read_vectored(cx, vec))?;
        let mut left = n;
        for s in vec.iter_mut() {
            if left == 0 {
                break;
            }
            let k = s.len().min(left);
            this.cipher.apply(&mut s[..k]);
            left -= k;
        }
        Poll::Ready(Ok(n))
    }
}

/// Most bytes encrypted per write: a block message and a bit.
const WRITE_CHUNK: usize = 17 * 1024;

/// Encrypts what it writes. A write counts as done only once its encrypted copy has gone
/// out, so nothing waits in here for a flush that may never come; the copy is freed after
/// each write.
pub(crate) struct EncryptWrite {
    inner: BoxAsyncWrite,
    cipher: Box<dyn StreamCipher>,
    pending: Vec<u8>,
    written: usize,
}

impl EncryptWrite {
    pub(crate) fn new(inner: BoxAsyncWrite, cipher: Box<dyn StreamCipher>) -> Self {
        Self {
            inner,
            cipher,
            pending: Vec::new(),
            written: 0,
        }
    }

    fn poll_pending(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.written < self.pending.len() {
            let n =
                ready!(Pin::new(&mut self.inner).poll_write(cx, &self.pending[self.written..]))?;
            if n == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            self.written += n;
        }
        self.pending = Vec::new();
        self.written = 0;
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for EncryptWrite {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        // A write that went Pending is called again with the same bytes: finish it.
        let n = if this.pending.is_empty() {
            let n = buf.len().min(WRITE_CHUNK);
            this.pending.extend_from_slice(&buf[..n]);
            this.cipher.apply(&mut this.pending);
            n
        } else {
            this.pending.len()
        };
        ready!(this.poll_pending(cx))?;
        Poll::Ready(Ok(n))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_pending(cx))?;
        Pin::new(&mut this.inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_pending(cx))?;
        Pin::new(&mut this.inner).poll_shutdown(cx)
    }
}
