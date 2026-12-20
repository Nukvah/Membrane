//! Reading a peer's messages.
//!
//! Bytes go into one buffer from the shared pool, and only while a message is incomplete:
//! an idle peer's next bytes are first read into a small array on the stack, and most of
//! its messages (have, request, keep-alive) fit there whole.
//!
//! Every message is read whole, from its length prefix, before it is decoded, so a decoded
//! message is always one slice of the buffer. When the free room at the buffer's end can't
//! hold the rest of a message, the part already read moves to the front first (at most one
//! message, about 16 KiB).

use std::time::Duration;

use tokio::io::AsyncReadExt;

use super::bufpool::{BUFLEN, PooledBuf};
use super::msg::{DecodeError, HANDSHAKE_LEN, Handshake, Message};
use super::{BoxAsyncReadVectored, Error, Result, with_timeout};
use futures::FutureExt;

/// How long a peer we don't wait on may stay quiet. Peers send keep-alives every 2
/// minutes, so this leaves a margin over that.
const IDLE_TIMEOUT: Duration = Duration::from_secs(150);

/// An idle peer's next bytes are read into this much stack first.
const FIRST_READ: usize = 64;

/// The length prefix of a message.
const LEN_PREFIX: usize = 4;

pub struct MsgReader {
    /// Holds bytes `start..end`; `None` while nothing is buffered.
    buf: Option<PooledBuf>,
    start: usize,
    end: usize,
}

impl MsgReader {
    pub fn new() -> Self {
        Self {
            buf: None,
            start: 0,
            end: 0,
        }
    }

    /// Starts with `bytes`, read past the handshake by whoever read it.
    pub fn with_leftover(bytes: &[u8]) -> Result<Self> {
        let mut r = Self::new();
        r.put(bytes)?;
        Ok(r)
    }

    /// What is buffered and not read yet.
    pub fn into_leftover(self) -> Vec<u8> {
        match &self.buf {
            Some(b) => b[self.start..self.end].to_vec(),
            None => Vec::new(),
        }
    }

    fn buffered(&self) -> usize {
        self.end - self.start
    }

    /// Appends `bytes` behind what is buffered.
    fn put(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.make_room(self.buffered() + bytes.len())?;
        let buf = self.buf.as_mut().unwrap();
        buf[self.end..self.end + bytes.len()].copy_from_slice(bytes);
        self.end += bytes.len();
        Ok(())
    }

    /// Makes sure the buffer holds `total` bytes from `start`: takes one from the pool, or
    /// moves what is buffered to the front.
    fn make_room(&mut self, total: usize) -> Result<()> {
        if total > BUFLEN {
            return Err(Error::MessageTooLong(total));
        }
        let buf = self.buf.get_or_insert_with(PooledBuf::take);
        if self.start + total > BUFLEN {
            buf.copy_within(self.start..self.end, 0);
            self.end -= self.start;
            self.start = 0;
        }
        Ok(())
    }

    /// Reads once into the free room behind what is buffered.
    async fn fill(&mut self, conn: &mut BoxAsyncReadVectored, timeout: Duration) -> Result<()> {
        let buf = self.buf.as_mut().unwrap();
        let n = with_timeout(
            "reading",
            timeout,
            conn.read(&mut buf[self.end..])
                .map(|r| r.map_err(Error::Read)),
        )
        .await?;
        if n == 0 {
            return Err(Error::PeerDisconnected);
        }
        self.end += n;
        Ok(())
    }

    /// Reads the BitTorrent handshake, before any message. `first` are its first bytes,
    /// already read (to tell a plain handshake from an encrypted one). It may come in
    /// several reads; `timeout` covers all of them.
    pub async fn read_handshake(
        &mut self,
        conn: &mut BoxAsyncReadVectored,
        first: &[u8],
        timeout: Duration,
    ) -> Result<Handshake> {
        self.put(first)?;
        self.make_room(HANDSHAKE_LEN)?;
        with_timeout("reading", timeout, async {
            loop {
                let have = &self.buf.as_ref().unwrap()[self.start..self.end];
                match Handshake::deserialize(have) {
                    Ok((h, len)) => {
                        self.start += len;
                        return Ok(h);
                    }
                    Err(DecodeError::NotEnoughData(_)) => {}
                    Err(e) => return Err(Error::DeserializeHandshake(e)),
                }
                let buf = self.buf.as_mut().unwrap();
                let n = conn
                    .read(&mut buf[self.end..])
                    .await
                    .map_err(Error::ReadHandshake)?;
                if n == 0 {
                    return Err(Error::PeerDisconnectedReadingHandshake);
                }
                self.end += n;
            }
        })
        .await
    }

    /// With nothing buffered, waits for the peer's next bytes. A peer we don't wait on
    /// (`quiet_ok`: both sides choked or not interested) only owes us keep-alives, so it may
    /// stay quiet up to [`IDLE_TIMEOUT`]; that is asked again after every `timeout`, as we
    /// may have asked it for blocks meanwhile.
    async fn wait_for_bytes(
        &mut self,
        conn: &mut BoxAsyncReadVectored,
        timeout: Duration,
        quiet_ok: &impl Fn() -> bool,
    ) -> Result<()> {
        self.start = 0;
        self.end = 0;
        // A busy peer has its next bytes ready: read them into the buffer we hold. A read
        // that isn't ready has read nothing, so dropping it is safe.
        if let Some(buf) = self.buf.as_mut() {
            match conn.read(&mut buf[..]).now_or_never() {
                Some(Ok(0)) => return Err(Error::PeerDisconnected),
                Some(Ok(n)) => {
                    self.end = n;
                    return Ok(());
                }
                Some(Err(e)) => return Err(Error::Read(e)),
                None => self.buf = None,
            }
        }
        let mut first = [0u8; FIRST_READ];
        let mut quiet = Duration::ZERO;
        let n = loop {
            let read = conn.read(&mut first).map(|r| r.map_err(Error::Read));
            match with_timeout("reading", timeout, read).await {
                Err(Error::Timeout(_))
                    if !timeout.is_zero() && quiet < IDLE_TIMEOUT && quiet_ok() =>
                {
                    quiet += timeout;
                }
                r => break r?,
            }
        };
        if n == 0 {
            return Err(Error::PeerDisconnected);
        }
        self.put(&first[..n])
    }

    /// Reads the next message. Once its first bytes are in, the rest must arrive within
    /// `timeout`.
    pub async fn read_message(
        &mut self,
        conn: &mut BoxAsyncReadVectored,
        timeout: Duration,
        quiet_ok: impl Fn() -> bool,
    ) -> Result<Message<'_>> {
        if self.buffered() == 0 {
            self.wait_for_bytes(conn, timeout, &quiet_ok).await?;
        }
        while self.buffered() < LEN_PREFIX {
            self.make_room(LEN_PREFIX)?;
            self.fill(conn, timeout).await?;
        }
        let buf = self.buf.as_ref().unwrap();
        let len_bytes: [u8; LEN_PREFIX] =
            buf[self.start..self.start + LEN_PREFIX].try_into().unwrap();
        let total = LEN_PREFIX + u32::from_be_bytes(len_bytes) as usize;
        self.make_room(total)?;
        while self.buffered() < total {
            self.fill(conn, timeout).await?;
        }
        let at = self.start;
        self.start += total;
        let whole = &self.buf.as_ref().unwrap()[at..at + total];
        match Message::deserialize(whole, &[]) {
            Ok((msg, _)) => Ok(msg),
            Err(e) => Err(Error::Deserialize(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::CHUNK_SIZE;
    use crate::wire::AsyncReadVectored;
    use crate::wire::msg::{
        ExtendedMessage, MAX_MSG_LEN, PeerExtendedMessageIds, Piece, UtMetadata, UtMetadataData,
    };
    use std::io::IoSliceMut;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use tokio::io::{AsyncRead, ReadBuf};

    /// A stream that hands out its bytes `step` at a time.
    struct Trickle {
        bytes: Vec<u8>,
        at: usize,
        step: usize,
    }

    impl Trickle {
        fn boxed(bytes: Vec<u8>, step: usize) -> BoxAsyncReadVectored {
            Box::new(Self { bytes, at: 0, step })
        }
    }

    impl AsyncRead for Trickle {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
            out: &mut ReadBuf<'_>,
        ) -> Poll<std::io::Result<()>> {
            let n = self
                .step
                .min(self.bytes.len() - self.at)
                .min(out.remaining());
            let at = self.at;
            out.put_slice(&self.bytes[at..at + n]);
            self.at += n;
            Poll::Ready(Ok(()))
        }
    }

    impl AsyncReadVectored for Trickle {
        fn poll_read_vectored(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &mut [IoSliceMut<'_>],
        ) -> Poll<std::io::Result<usize>> {
            unreachable!("the reader reads into one slice")
        }
    }

    fn handshake_bytes() -> Vec<u8> {
        let mut hs = vec![19u8];
        hs.extend_from_slice(b"BitTorrent protocol");
        hs.extend_from_slice(&[0u8; 8]);
        hs.extend_from_slice(&[0xaa; 20]);
        hs.extend_from_slice(&[0xbb; 20]);
        hs
    }

    fn encode(msg: &Message<'_>) -> Vec<u8> {
        let mut buf = vec![0u8; MAX_MSG_LEN];
        let n = msg
            .serialize(&mut buf, &PeerExtendedMessageIds::my)
            .unwrap();
        buf.truncate(n);
        buf
    }

    const T: Duration = Duration::from_secs(5);

    #[tokio::test]
    async fn handshake_in_pieces_then_a_message() {
        let mut bytes = handshake_bytes();
        bytes.extend(encode(&Message::Have(7)));
        for step in [1, 3, 40, 1000] {
            let mut conn = Trickle::boxed(bytes.clone(), step);
            let mut r = MsgReader::new();
            let h = r.read_handshake(&mut conn, &[], T).await.unwrap();
            assert_eq!(h.info_hash.0, [0xaa; 20]);
            assert_eq!(h.peer_id.0, [0xbb; 20]);
            let m = r.read_message(&mut conn, T, || false).await.unwrap();
            assert!(matches!(m, Message::Have(7)), "{m:?}");
        }
    }

    #[tokio::test]
    async fn handshake_with_its_first_bytes_already_read() {
        let hs = handshake_bytes();
        let mut conn = Trickle::boxed(hs[20..].to_vec(), 7);
        let mut r = MsgReader::new();
        let h = r.read_handshake(&mut conn, &hs[..20], T).await.unwrap();
        assert_eq!(h.peer_id.0, [0xbb; 20]);
        assert!(r.into_leftover().is_empty());
    }

    #[tokio::test]
    async fn bytes_past_the_handshake_are_kept() {
        let mut bytes = handshake_bytes();
        let have = encode(&Message::Have(3));
        bytes.extend(&have);
        let mut conn = Trickle::boxed(bytes, 1000);
        let mut r = MsgReader::new();
        r.read_handshake(&mut conn, &[], T).await.unwrap();
        let left = r.into_leftover();
        assert_eq!(left, have);
        let mut r = MsgReader::with_leftover(&left).unwrap();
        let mut empty = Trickle::boxed(Vec::new(), 1);
        let m = r.read_message(&mut empty, T, || false).await.unwrap();
        assert!(matches!(m, Message::Have(3)));
    }

    #[tokio::test]
    async fn handshake_cut_short() {
        let hs = handshake_bytes();
        let mut conn = Trickle::boxed(hs[..40].to_vec(), 10);
        let err = MsgReader::new()
            .read_handshake(&mut conn, &[], T)
            .await
            .unwrap_err();
        assert!(
            matches!(err, Error::PeerDisconnectedReadingHandshake),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn not_a_handshake() {
        let mut conn = Trickle::boxed(b"GET / HTTP/1.1\r\n".to_vec(), 100);
        let err = MsgReader::new()
            .read_handshake(&mut conn, &[], T)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::DeserializeHandshake(_)), "{err:?}");
    }

    /// Blocks in every chunking, so messages start at every offset of the buffer and the
    /// rest of one often has to move to the front.
    #[tokio::test]
    async fn blocks_at_every_offset() {
        let block: Vec<u8> = (0..CHUNK_SIZE).map(|i| (i % 251) as u8).collect();
        let mut bytes = Vec::new();
        for i in 0..20u32 {
            bytes.extend(encode(&Message::KeepAlive));
            bytes.extend(encode(&Message::Piece(Piece::from_data(i, i * 2, &block))));
            bytes.extend(encode(&Message::Have(i)));
        }
        for step in [1usize, 5, 13, 4096, 9000, BUFLEN, 1 << 20] {
            let mut conn = Trickle::boxed(bytes.clone(), step);
            let mut r = MsgReader::new();
            for i in 0..20u32 {
                let m = r.read_message(&mut conn, T, || false).await.unwrap();
                assert!(matches!(m, Message::KeepAlive), "{m:?}");
                match r.read_message(&mut conn, T, || false).await.unwrap() {
                    Message::Piece(p) => {
                        assert_eq!((p.index, p.begin), (i, i * 2));
                        let (a, b) = p.data();
                        assert!(b.is_empty());
                        assert_eq!(a, &block[..]);
                    }
                    other => panic!("{other:?}"),
                }
                let m = r.read_message(&mut conn, T, || false).await.unwrap();
                assert!(matches!(m, Message::Have(n) if n == i), "{m:?}");
            }
            let err = r.read_message(&mut conn, T, || false).await.unwrap_err();
            assert!(matches!(err, Error::PeerDisconnected), "{err:?}");
        }
    }

    #[tokio::test]
    async fn metadata_pieces_in_one_slice() {
        let data = vec![9u8; CHUNK_SIZE as usize];
        let mut bytes = Vec::new();
        for piece in 0..8u32 {
            bytes.extend(encode(&Message::Extended(ExtendedMessage::UtMetadata(
                UtMetadata::Data(UtMetadataData::from_bytes(piece, CHUNK_SIZE * 8, &data)),
            ))));
        }
        let mut conn = Trickle::boxed(bytes, 7000);
        let mut r = MsgReader::new();
        for piece in 0..8u32 {
            match r.read_message(&mut conn, T, || false).await.unwrap() {
                Message::Extended(ExtendedMessage::UtMetadata(UtMetadata::Data(d))) => {
                    assert_eq!(d.piece(), piece);
                    assert!(d.data().into_iter().flatten().all(|b| *b == 9));
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn a_message_longer_than_the_buffer() {
        let len = (BUFLEN as u32).to_be_bytes();
        let mut conn = Trickle::boxed(len.to_vec(), 100);
        let err = MsgReader::new()
            .read_message(&mut conn, T, || false)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::MessageTooLong(_)), "{err:?}");
    }

    #[tokio::test]
    async fn the_buffer_goes_back_while_idle() {
        let mut bytes = encode(&Message::Have(1));
        bytes.extend(encode(&Message::Interested));
        let mut conn = Trickle::boxed(bytes, 1000);
        let mut r = MsgReader::new();
        r.read_message(&mut conn, T, || false).await.unwrap();
        r.read_message(&mut conn, T, || false).await.unwrap();
        // Nothing left: the next read would wait, so the buffer is given back first.
        let mut pending = Box::new(Pending) as BoxAsyncReadVectored;
        let wait = r.read_message(&mut pending, Duration::from_millis(20), || false);
        assert!(matches!(wait.await, Err(Error::Timeout(_))));
        assert!(r.buf.is_none());
    }

    struct Pending;

    impl AsyncRead for Pending {
        fn poll_read(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &mut ReadBuf<'_>,
        ) -> Poll<std::io::Result<()>> {
            Poll::Pending
        }
    }

    impl AsyncReadVectored for Pending {
        fn poll_read_vectored(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &mut [IoSliceMut<'_>],
        ) -> Poll<std::io::Result<usize>> {
            Poll::Pending
        }
    }

    #[tokio::test]
    async fn a_quiet_peer_we_dont_wait_on_may_stay_quiet() {
        let mut pending = Box::new(Pending) as BoxAsyncReadVectored;
        let mut r = MsgReader::new();
        // Paused time: the reader's timeouts run out at once.
        tokio::time::pause();
        let started = tokio::time::Instant::now();
        let err = r
            .read_message(&mut pending, Duration::from_secs(10), || true)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Timeout(_)));
        // It waited IDLE_TIMEOUT and one more `timeout`, not one `timeout`.
        let waited = started.elapsed().as_secs();
        assert_eq!(waited, (IDLE_TIMEOUT + Duration::from_secs(10)).as_secs());
    }
}
