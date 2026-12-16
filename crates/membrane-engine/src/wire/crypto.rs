//! Encrypted connections: the setting, and the streams that encrypt and decrypt once the
//! handshake (see [`super::mse`]) picked RC4. A connection that ends up unencrypted keeps its
//! plain streams.

use std::{
    io::{self, IoSliceMut},
    pin::Pin,
    task::{Context, Poll, ready},
};

use crate::wire::{AsyncReadVectored, BoxAsyncReadVectored, BoxAsyncWrite};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// The Encryption setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Encryption {
    /// Never encrypt; encrypted peers are turned away.
    Off,
    /// The encrypted handshake first, plaintext accepted; the data encrypted only when the
    /// peer insists.
    #[default]
    Allowed,
    /// Only encrypted connections, all data encrypted.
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

/// Decrypts what it reads, vectored reads included.
pub struct DecryptRead {
    inner: BoxAsyncReadVectored,
    cipher: Box<dyn StreamCipher>,
}

impl DecryptRead {
    pub fn new(inner: BoxAsyncReadVectored, cipher: Box<dyn StreamCipher>) -> Self {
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
        // The inner reader gets slices of its own: librqbit_utp moves the slices it is given
        // past the bytes it wrote, and the cipher must then run over those bytes, not the
        // space after them.
        let n = {
            let inner = Pin::new(&mut this.inner);
            match &mut *vec {
                [a] => inner.poll_read_vectored(cx, &mut [IoSliceMut::new(a)]),
                [a, b] => {
                    inner.poll_read_vectored(cx, &mut [IoSliceMut::new(a), IoSliceMut::new(b)])
                }
                more => {
                    let mut own: Vec<IoSliceMut<'_>> =
                        more.iter_mut().map(|s| IoSliceMut::new(s)).collect();
                    inner.poll_read_vectored(cx, &mut own)
                }
            }
        };
        let n = ready!(n)?;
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
pub struct EncryptWrite {
    inner: BoxAsyncWrite,
    cipher: Box<dyn StreamCipher>,
    pending: Vec<u8>,
    written: usize,
}

impl EncryptWrite {
    pub fn new(inner: BoxAsyncWrite, cipher: Box<dyn StreamCipher>) -> Self {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::io::AsyncReadVectoredExt;

    /// XORs every byte with its position in the stream: a cipher that shows where it ran.
    struct Xor(u8);

    impl StreamCipher for Xor {
        fn apply(&mut self, data: &mut [u8]) {
            for b in data {
                *b ^= self.0;
                self.0 = self.0.wrapping_add(1);
            }
        }
    }

    /// Hands out its bytes a few at a time and, like librqbit_utp, moves the caller's slices
    /// past what it wrote.
    struct Advancing {
        data: Vec<u8>,
        at: usize,
    }

    impl AsyncRead for Advancing {
        fn poll_read(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            let this = self.get_mut();
            let n = buf.remaining().min(this.data.len() - this.at).min(5);
            buf.put_slice(&this.data[this.at..this.at + n]);
            this.at += n;
            Poll::Ready(Ok(()))
        }
    }

    impl AsyncReadVectored for Advancing {
        fn poll_read_vectored(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            mut vec: &mut [IoSliceMut<'_>],
        ) -> Poll<io::Result<usize>> {
            let this = self.get_mut();
            let n = vec
                .iter()
                .map(|s| s.len())
                .sum::<usize>()
                .min(this.data.len() - this.at)
                .min(5);
            let mut left = n;
            while left > 0 {
                let k = vec[0].len().min(left);
                vec[0][..k].copy_from_slice(&this.data[this.at..this.at + k]);
                this.at += k;
                left -= k;
                IoSliceMut::advance_slices(&mut vec, k);
            }
            Poll::Ready(Ok(n))
        }
    }

    #[tokio::test]
    async fn vectored_reads_decrypt_what_was_read_even_if_the_slices_moved() {
        let plain: Vec<u8> = (0..32u8).map(|i| i.wrapping_mul(7)).collect();
        let mut sent = plain.clone();
        Xor(0).apply(&mut sent);
        let mut r = DecryptRead::new(Box::new(Advancing { data: sent, at: 0 }), Box::new(Xor(0)));
        let mut out = vec![0u8; 32];
        let mut got = 0;
        while got < out.len() {
            // Two halves, as the ring buffer reads: the split falls inside each read.
            let (a, b) = out[got..].split_at_mut(3.min(32 - got));
            let mut v = [IoSliceMut::new(a), IoSliceMut::new(b)];
            got += r.read_vectored(&mut v).await.unwrap();
        }
        assert_eq!(out, plain);
    }
}
