//! The peer messages Membrane speaks, read and written straight from and into a connection's
//! buffers.
//!
//! - BEP 3: the handshake, choke, unchoke, interested, not interested, have, bitfield,
//!   request, piece, cancel and keep-alive.
//! - BEP 6, the fast extension: have all, have none, reject, suggest, allowed fast.
//! - BEP 52 (BitTorrent v2): hash request, hashes and hash reject, for piece layers.
//! - BEP 10, extended messages, with BEP 9 (magnet metadata), BEP 11 (peer exchange) and
//!   BEP 55 (hole punching): see [`ext`].
//!
//! A connection reads into a ring buffer, so a message may wrap around its end: [`decode`]
//! takes the two halves. Blocks of a piece come back as the two slices they sit in, never
//! copied; a message that has to be read in one piece (a bitfield, the bencoded part of an
//! extended message) asks for the buffer to be made contiguous first.

pub mod ext;

use crate::meta::{HashRequest, Id20, MAX_HASHES};

pub use ext::{
    ExtendedHandshake, ExtendedMessage, Holepunch, HolepunchError, MetadataOut,
    PeerExtendedMessageIds, PexOut, UtMetadata, UtMetadataData, UtPex,
};

/// A block: the unit peers ask for, 16 KiB.
pub const BLOCK: u32 = 16 * 1024;

/// The length prefix and the message id.
const PREAMBLE: usize = 5;
/// A piece message before its block: the preamble, the index and the offset.
pub const PIECE_PREAMBLE: usize = PREAMBLE + 8;

/// A hash request's fields after the preamble: the root, base, index, count and proof layers.
const HASH_REQUEST_LEN: usize = 32 + 16;

/// Uncles a hashes message may carry: a tree of 2^32 pieces is 32 levels high.
const MAX_UNCLES: usize = 30;

const METADATA_MSG_LEN: usize = PREAMBLE
    + 1
    + b"d8:msg_typei1e5:piecei4294967295e10:total_sizei4294967295ee".len()
    + BLOCK as usize;
const HASHES_MSG_LEN: usize = PREAMBLE + HASH_REQUEST_LEN + (MAX_HASHES as usize + MAX_UNCLES) * 32;

/// The largest message we take or send: [`MAX_HASHES`] hashes with their proof, or a
/// metadata piece (16 KiB and its bencoded header); a piece message is shorter.
pub const MAX_MSG_LEN: usize = if HASHES_MSG_LEN > METADATA_MSG_LEN {
    HASHES_MSG_LEN
} else {
    METADATA_MSG_LEN
};

const PSTR: &[u8; 19] = b"BitTorrent protocol";
pub const HANDSHAKE_LEN: usize = 1 + 19 + 8 + 20 + 20;

mod id {
    pub const CHOKE: u8 = 0;
    pub const UNCHOKE: u8 = 1;
    pub const INTERESTED: u8 = 2;
    pub const NOT_INTERESTED: u8 = 3;
    pub const HAVE: u8 = 4;
    pub const BITFIELD: u8 = 5;
    pub const REQUEST: u8 = 6;
    pub const PIECE: u8 = 7;
    pub const CANCEL: u8 = 8;
    pub const SUGGEST: u8 = 0x0d;
    pub const HAVE_ALL: u8 = 0x0e;
    pub const HAVE_NONE: u8 = 0x0f;
    pub const REJECT: u8 = 0x10;
    pub const ALLOWED_FAST: u8 = 0x11;
    pub const EXTENDED: u8 = 20;
    pub const HASH_REQUEST: u8 = 21;
    pub const HASHES: u8 = 22;
    pub const HASH_REJECT: u8 = 23;

    pub fn name(id: u8) -> &'static str {
        match id {
            CHOKE => "choke",
            UNCHOKE => "unchoke",
            INTERESTED => "interested",
            NOT_INTERESTED => "not interested",
            HAVE => "have",
            BITFIELD => "bitfield",
            REQUEST => "request",
            PIECE => "piece",
            CANCEL => "cancel",
            SUGGEST => "suggest",
            HAVE_ALL => "have all",
            HAVE_NONE => "have none",
            REJECT => "reject",
            ALLOWED_FAST => "allowed fast",
            EXTENDED => "extended",
            HASH_REQUEST => "hash request",
            HASHES => "hashes",
            HASH_REJECT => "hash reject",
            _ => "unknown",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    /// Not the whole message yet: this many more bytes at least.
    #[error("{0} more bytes needed")]
    NotEnoughData(usize),
    /// The message wraps around the buffer's end and has to be read in one slice.
    #[error("needs a contiguous buffer")]
    NeedContiguous,
    #[error("unknown message id {0}")]
    UnknownId(u8),
    #[error("{name} message of {len} bytes, expected {expected}")]
    BadLength {
        name: &'static str,
        len: usize,
        expected: usize,
    },
    #[error("handshake: not the BitTorrent protocol")]
    NotBitTorrent,
    #[error("extended message: {0}")]
    Extended(#[from] ext::ExtError),
}

#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    #[error("no room left in the buffer")]
    Full,
    #[error("the peer has no id for {0} (no extended handshake, or it doesn't speak it)")]
    PeerLacks(&'static str),
}

impl From<crate::bencode::EncodeError> for EncodeError {
    fn from(_: crate::bencode::EncodeError) -> Self {
        EncodeError::Full
    }
}

/// A block asked for, cancelled or refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request {
    pub index: u32,
    pub begin: u32,
    pub length: u32,
}

impl Request {
    pub fn new(index: u32, begin: u32, length: u32) -> Self {
        Self {
            index,
            begin,
            length,
        }
    }
}

/// A block received: where it goes and its bytes, in one or two slices.
#[derive(Clone, Copy)]
pub struct Piece<'a> {
    pub index: u32,
    pub begin: u32,
    data: [&'a [u8]; 2],
}

impl<'a> Piece<'a> {
    pub fn from_data(index: u32, begin: u32, block: &'a [u8]) -> Self {
        Self {
            index,
            begin,
            data: [block, &[]],
        }
    }

    /// The block's bytes, in the two slices of the ring buffer they arrived in.
    pub fn data(&self) -> (&'a [u8], &'a [u8]) {
        (self.data[0], self.data[1])
    }

    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.data[0].len() + self.data[1].len()
    }
}

impl std::fmt::Debug for Piece<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Piece {{ index: {}, begin: {}, len: {} }}",
            self.index,
            self.begin,
            self.len()
        )
    }
}

/// Hashes received for a request: the range, then its proof, in one or two slices.
#[derive(Clone, Copy)]
pub struct Hashes<'a> {
    pub req: HashRequest,
    data: [&'a [u8]; 2],
}

impl<'a> Hashes<'a> {
    pub fn from_data(req: HashRequest, hashes: &'a [u8]) -> Self {
        Self {
            req,
            data: [hashes, &[]],
        }
    }

    pub fn to_vec(&self) -> Vec<u8> {
        self.data.concat()
    }

    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.data[0].len() + self.data[1].len()
    }
}

impl std::fmt::Debug for Hashes<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Hashes {{ {:?}, {} bytes }}", self.req, self.len())
    }
}

#[derive(Debug)]
pub enum Message<'a> {
    KeepAlive,
    Choke,
    Unchoke,
    Interested,
    NotInterested,
    Have(u32),
    Bitfield(&'a [u8]),
    Request(Request),
    Piece(Piece<'a>),
    Cancel(Request),
    Suggest(u32),
    HaveAll,
    HaveNone,
    Reject(Request),
    AllowedFast(u32),
    Extended(ExtendedMessage<'a>),
    HashRequest(HashRequest),
    Hashes(Hashes<'a>),
    HashReject(HashRequest),
}

/// The 68-byte handshake that opens every connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Handshake {
    pub reserved: u64,
    pub info_hash: Id20,
    pub peer_id: Id20,
}

impl Handshake {
    /// Reserved bit for extended messages (BEP 10).
    pub const EXTENDED: u64 = 1 << 20;
    /// Reserved bit for the fast extension (BEP 6).
    pub const FAST: u64 = 0x04;
    /// Reserved bit for BitTorrent v2 (BEP 52): set for v2 and hybrid torrents. On a hybrid
    /// torrent's connection both sides having it lets them send hash requests.
    pub const V2: u64 = 0x10;

    /// With the extended-messages bit set.
    pub fn new(info_hash: Id20, peer_id: Id20) -> Self {
        Self {
            reserved: Self::EXTENDED,
            info_hash,
            peer_id,
        }
    }

    pub fn supports_extended(&self) -> bool {
        self.reserved & Self::EXTENDED != 0
    }

    pub fn supports_fast(&self) -> bool {
        self.reserved & Self::FAST != 0
    }

    pub fn supports_v2(&self) -> bool {
        self.reserved & Self::V2 != 0
    }

    /// Reads a handshake from the start of `b`; returns it and its length.
    pub fn deserialize(b: &[u8]) -> Result<(Handshake, usize), DecodeError> {
        if let Some(&n) = b.first()
            && n != 19
        {
            return Err(DecodeError::NotBitTorrent);
        }
        if b.len() < HANDSHAKE_LEN {
            return Err(DecodeError::NotEnoughData(HANDSHAKE_LEN - b.len()));
        }
        if &b[1..20] != PSTR {
            return Err(DecodeError::NotBitTorrent);
        }
        let id = |at: usize| Id20::new(b[at..at + 20].try_into().unwrap());
        let h = Handshake {
            reserved: u64::from_be_bytes(b[20..28].try_into().unwrap()),
            info_hash: id(28),
            peer_id: id(48),
        };
        Ok((h, HANDSHAKE_LEN))
    }

    /// Writes the handshake; `buf` must hold [`HANDSHAKE_LEN`] bytes.
    #[must_use]
    pub fn serialize_unchecked_len(&self, buf: &mut [u8]) -> usize {
        buf[0] = 19;
        buf[1..20].copy_from_slice(PSTR);
        buf[20..28].copy_from_slice(&self.reserved.to_be_bytes());
        buf[28..48].copy_from_slice(&self.info_hash.0);
        buf[48..68].copy_from_slice(&self.peer_id.0);
        HANDSHAKE_LEN
    }
}

/// Writes a piece message's header for a block of `len` bytes; the block follows it.
/// `buf` must hold [`PIECE_PREAMBLE`] bytes.
pub fn piece_preamble(index: u32, begin: u32, len: u32, buf: &mut [u8]) -> usize {
    buf[0..4].copy_from_slice(&(9 + len).to_be_bytes());
    buf[4] = id::PIECE;
    buf[5..9].copy_from_slice(&index.to_be_bytes());
    buf[9..13].copy_from_slice(&begin.to_be_bytes());
    PIECE_PREAMBLE
}

/// Reads from a message that may wrap around the end of a ring buffer.
#[derive(Clone, Copy)]
pub(crate) struct Split<'a> {
    a: &'a [u8],
    b: &'a [u8],
}

impl<'a> Split<'a> {
    pub fn new(a: &'a [u8], b: &'a [u8]) -> Self {
        if a.is_empty() {
            Self { a: b, b: &[] }
        } else {
            Self { a, b }
        }
    }

    pub fn len(&self) -> usize {
        self.a.len() + self.b.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The next `len` bytes as two slices, and moves past them.
    pub fn take(&mut self, len: usize) -> Option<[&'a [u8]; 2]> {
        if len > self.len() {
            return None;
        }
        let in_a = len.min(self.a.len());
        let (a0, a1) = self.a.split_at(in_a);
        let (b0, b1) = self.b.split_at(len - in_a);
        *self = Split::new(a1, b1);
        Some([a0, b0])
    }

    /// The next `N` bytes, copied.
    pub fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let [x, y] = self.take(N)?;
        let mut out = [0u8; N];
        out[..x.len()].copy_from_slice(x);
        out[x.len()..].copy_from_slice(y);
        Some(out)
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.array::<1>().map(|[b]| b)
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_be_bytes)
    }

    /// The next `len` bytes in one slice, or `None` if they wrap around.
    pub fn contiguous(&mut self, len: usize) -> Option<&'a [u8]> {
        match self.take(len)? {
            [x, []] => Some(x),
            [[], y] => Some(y),
            _ => None,
        }
    }

    /// Only the first `len` bytes.
    pub fn limit(self, len: usize) -> Self {
        let in_a = len.min(self.a.len());
        Split::new(&self.a[..in_a], &self.b[..(len - in_a).min(self.b.len())])
    }

    pub fn halves(&self) -> [&'a [u8]; 2] {
        [self.a, self.b]
    }
}

impl<'a> Message<'a> {
    /// Reads one message from the start of a ring buffer's two halves; returns it and its
    /// length on the wire.
    pub fn deserialize(
        first: &'a [u8],
        second: &'a [u8],
    ) -> Result<(Message<'a>, usize), DecodeError> {
        let mut r = Split::new(first, second);
        let Some(len) = r.u32() else {
            return Err(DecodeError::NotEnoughData(4 - r.len()));
        };
        // A message longer than the connection's buffer fails there (it can't fill up).
        let len = len as usize;
        if r.len() < len {
            return Err(DecodeError::NotEnoughData(len - r.len()));
        }
        let total = 4 + len;
        if len == 0 {
            return Ok((Message::KeepAlive, total));
        }
        let mut r = r.limit(len);
        let msg_id = r.u8().unwrap();
        let body = len - 1;
        let expect = |n: usize| {
            if body == n {
                Ok(())
            } else {
                Err(DecodeError::BadLength {
                    name: id::name(msg_id),
                    len: body,
                    expected: n,
                })
            }
        };
        let hash_request = |r: &mut Split<'a>| HashRequest {
            root: r.array().unwrap(),
            base: r.u32().unwrap(),
            index: r.u32().unwrap(),
            count: r.u32().unwrap(),
            proof_layers: r.u32().unwrap(),
        };
        let request = |r: &mut Split<'a>| Request {
            index: r.u32().unwrap(),
            begin: r.u32().unwrap(),
            length: r.u32().unwrap(),
        };
        let msg = match msg_id {
            id::CHOKE => expect(0).map(|_| Message::Choke)?,
            id::UNCHOKE => expect(0).map(|_| Message::Unchoke)?,
            id::INTERESTED => expect(0).map(|_| Message::Interested)?,
            id::NOT_INTERESTED => expect(0).map(|_| Message::NotInterested)?,
            id::HAVE_ALL => expect(0).map(|_| Message::HaveAll)?,
            id::HAVE_NONE => expect(0).map(|_| Message::HaveNone)?,
            id::HAVE | id::SUGGEST | id::ALLOWED_FAST => {
                expect(4)?;
                let i = r.u32().unwrap();
                match msg_id {
                    id::HAVE => Message::Have(i),
                    id::SUGGEST => Message::Suggest(i),
                    _ => Message::AllowedFast(i),
                }
            }
            id::REQUEST | id::CANCEL | id::REJECT => {
                expect(12)?;
                let q = request(&mut r);
                match msg_id {
                    id::REQUEST => Message::Request(q),
                    id::CANCEL => Message::Cancel(q),
                    _ => Message::Reject(q),
                }
            }
            id::BITFIELD => {
                if body == 0 {
                    return Err(DecodeError::BadLength {
                        name: "bitfield",
                        len: 0,
                        expected: 1,
                    });
                }
                Message::Bitfield(r.contiguous(body).ok_or(DecodeError::NeedContiguous)?)
            }
            id::PIECE => {
                if body <= 8 {
                    return Err(DecodeError::BadLength {
                        name: "piece",
                        len: body,
                        expected: 9,
                    });
                }
                let index = r.u32().unwrap();
                let begin = r.u32().unwrap();
                let data = r.take(body - 8).unwrap();
                Message::Piece(Piece { index, begin, data })
            }
            id::EXTENDED => Message::Extended(ExtendedMessage::deserialize(r)?),
            id::HASH_REQUEST | id::HASH_REJECT => {
                expect(HASH_REQUEST_LEN)?;
                let q = hash_request(&mut r);
                match msg_id {
                    id::HASH_REQUEST => Message::HashRequest(q),
                    _ => Message::HashReject(q),
                }
            }
            id::HASHES => {
                if body < HASH_REQUEST_LEN || !(body - HASH_REQUEST_LEN).is_multiple_of(32) {
                    return Err(DecodeError::BadLength {
                        name: "hashes",
                        len: body,
                        expected: HASH_REQUEST_LEN,
                    });
                }
                let req = hash_request(&mut r);
                let data = r.take(body - HASH_REQUEST_LEN).unwrap();
                Message::Hashes(Hashes { req, data })
            }
            other => return Err(DecodeError::UnknownId(other)),
        };
        Ok((msg, total))
    }

    /// Writes the message into `out`; returns its length. `peer_ext` gives the ids the peer
    /// chose for extended messages (from its extended handshake).
    pub fn serialize(
        &self,
        out: &mut [u8],
        peer_ext: &dyn Fn() -> PeerExtendedMessageIds,
    ) -> Result<usize, EncodeError> {
        let simple =
            |out: &mut [u8], msg_id: u8, payload: &[&[u8]]| -> Result<usize, EncodeError> {
                let body: usize = payload.iter().map(|p| p.len()).sum();
                let total = PREAMBLE + body;
                let out = out.get_mut(..total).ok_or(EncodeError::Full)?;
                out[..4].copy_from_slice(&(1 + body as u32).to_be_bytes());
                out[4] = msg_id;
                let mut at = PREAMBLE;
                for p in payload {
                    out[at..at + p.len()].copy_from_slice(p);
                    at += p.len();
                }
                Ok(total)
            };
        let hash_request = |q: &HashRequest| {
            let mut b = [0u8; HASH_REQUEST_LEN];
            b[..32].copy_from_slice(&q.root);
            for (i, n) in [q.base, q.index, q.count, q.proof_layers]
                .iter()
                .enumerate()
            {
                b[32 + 4 * i..36 + 4 * i].copy_from_slice(&n.to_be_bytes());
            }
            b
        };
        let request = |q: &Request| {
            let mut b = [0u8; 12];
            b[..4].copy_from_slice(&q.index.to_be_bytes());
            b[4..8].copy_from_slice(&q.begin.to_be_bytes());
            b[8..].copy_from_slice(&q.length.to_be_bytes());
            b
        };
        match self {
            Message::KeepAlive => {
                out.get_mut(..4).ok_or(EncodeError::Full)?.fill(0);
                Ok(4)
            }
            Message::Choke => simple(out, id::CHOKE, &[]),
            Message::Unchoke => simple(out, id::UNCHOKE, &[]),
            Message::Interested => simple(out, id::INTERESTED, &[]),
            Message::NotInterested => simple(out, id::NOT_INTERESTED, &[]),
            Message::HaveAll => simple(out, id::HAVE_ALL, &[]),
            Message::HaveNone => simple(out, id::HAVE_NONE, &[]),
            Message::Have(i) => simple(out, id::HAVE, &[&i.to_be_bytes()]),
            Message::Suggest(i) => simple(out, id::SUGGEST, &[&i.to_be_bytes()]),
            Message::AllowedFast(i) => simple(out, id::ALLOWED_FAST, &[&i.to_be_bytes()]),
            Message::Request(q) => simple(out, id::REQUEST, &[&request(q)]),
            Message::Cancel(q) => simple(out, id::CANCEL, &[&request(q)]),
            Message::Reject(q) => simple(out, id::REJECT, &[&request(q)]),
            Message::Bitfield(b) => simple(out, id::BITFIELD, &[b]),
            Message::Piece(p) => simple(
                out,
                id::PIECE,
                &[
                    &p.index.to_be_bytes(),
                    &p.begin.to_be_bytes(),
                    p.data[0],
                    p.data[1],
                ],
            ),
            Message::HashRequest(q) => simple(out, id::HASH_REQUEST, &[&hash_request(q)]),
            Message::HashReject(q) => simple(out, id::HASH_REJECT, &[&hash_request(q)]),
            Message::Hashes(h) => simple(
                out,
                id::HASHES,
                &[&hash_request(&h.req), h.data[0], h.data[1]],
            ),
            Message::Extended(e) => {
                let body = out.get_mut(PREAMBLE..).ok_or(EncodeError::Full)?;
                let n = e.serialize(body, peer_ext)?;
                out[..4].copy_from_slice(&(1 + n as u32).to_be_bytes());
                out[4] = id::EXTENDED;
                Ok(PREAMBLE + n)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> PeerExtendedMessageIds {
        PeerExtendedMessageIds::default()
    }

    /// Writes `msg`, then reads it back split at every point; `check` sees each result.
    fn round_trip(msg: Message<'_>, check: impl Fn(&Message<'_>)) {
        let mut buf = [0u8; MAX_MSG_LEN];
        let len = msg.serialize(&mut buf, &none).unwrap();
        for split in 0..=len {
            let (a, b) = buf[..len].split_at(split);
            match Message::deserialize(a, b) {
                Ok((m, n)) => {
                    assert_eq!(n, len);
                    check(&m);
                }
                Err(DecodeError::NeedContiguous) => {}
                Err(e) => panic!("split {split}: {e}"),
            }
        }
        // Whole, it always reads.
        let (m, _) = Message::deserialize(&buf[..len], &[]).unwrap();
        check(&m);
    }

    #[test]
    fn every_fixed_message_round_trips() {
        let q = Request::new(7, 16384, 16384);
        round_trip(Message::Have(42), |m| {
            assert!(matches!(m, Message::Have(42)))
        });
        round_trip(Message::Request(q), |m| {
            assert!(matches!(m, Message::Request(r) if *r == q))
        });
        round_trip(Message::Cancel(q), |m| {
            assert!(matches!(m, Message::Cancel(r) if *r == q))
        });
        round_trip(Message::Reject(q), |m| {
            assert!(matches!(m, Message::Reject(r) if *r == q))
        });
        round_trip(Message::AllowedFast(3), |m| {
            assert!(matches!(m, Message::AllowedFast(3)))
        });
        round_trip(Message::Suggest(9), |m| {
            assert!(matches!(m, Message::Suggest(9)))
        });
        round_trip(Message::HaveAll, |m| assert!(matches!(m, Message::HaveAll)));
        round_trip(Message::HaveNone, |m| {
            assert!(matches!(m, Message::HaveNone))
        });
        round_trip(Message::Choke, |m| assert!(matches!(m, Message::Choke)));
        round_trip(Message::Unchoke, |m| assert!(matches!(m, Message::Unchoke)));
        round_trip(Message::Interested, |m| {
            assert!(matches!(m, Message::Interested))
        });
        round_trip(Message::NotInterested, |m| {
            assert!(matches!(m, Message::NotInterested))
        });
        round_trip(Message::KeepAlive, |m| {
            assert!(matches!(m, Message::KeepAlive))
        });
        round_trip(Message::Bitfield(&[0xff, 0x80]), |m| {
            assert!(matches!(m, Message::Bitfield(b) if *b == [0xff, 0x80]))
        });
    }

    #[test]
    fn hash_messages_round_trip() {
        let q = HashRequest {
            root: [9; 32],
            base: 2,
            index: 512,
            count: 512,
            proof_layers: 11,
        };
        round_trip(Message::HashRequest(q), |m| {
            assert!(matches!(m, Message::HashRequest(r) if *r == q))
        });
        round_trip(Message::HashReject(q), |m| {
            assert!(matches!(m, Message::HashReject(r) if *r == q))
        });
        // The most a hashes message carries fits a buffer.
        let hashes: Vec<u8> = (0..(MAX_HASHES as usize + MAX_UNCLES) * 32)
            .map(|i| i as u8)
            .collect();
        round_trip(Message::Hashes(Hashes::from_data(q, &hashes)), |m| {
            let Message::Hashes(h) = m else {
                panic!("{m:?}")
            };
            assert_eq!((h.req, h.to_vec()), (q, hashes.clone()));
        });
        // Hashes must be whole.
        let mut buf = [0u8; 200];
        let n = Message::Hashes(Hashes::from_data(q, &[1; 33]))
            .serialize(&mut buf, &none)
            .unwrap();
        assert!(matches!(
            Message::deserialize(&buf[..n], &[]),
            Err(DecodeError::BadLength { name: "hashes", .. })
        ));
    }

    #[test]
    fn a_piece_comes_back_in_the_slices_it_arrived_in() {
        let block: Vec<u8> = (0..=255).collect();
        round_trip(Message::Piece(Piece::from_data(5, 32768, &block)), |m| {
            let Message::Piece(p) = m else {
                panic!("{m:?}")
            };
            assert_eq!((p.index, p.begin, p.len()), (5, 32768, 256));
            let (a, b) = p.data();
            assert_eq!([a, b].concat(), block);
        });
    }

    #[test]
    fn short_input_asks_for_more() {
        let mut buf = [0u8; 32];
        let len = Message::Have(1).serialize(&mut buf, &none).unwrap();
        assert!(matches!(
            Message::deserialize(&buf[..2], &[]),
            Err(DecodeError::NotEnoughData(2))
        ));
        assert!(matches!(
            Message::deserialize(&buf[..len - 1], &[]),
            Err(DecodeError::NotEnoughData(1))
        ));
    }

    #[test]
    fn refuses_wrong_lengths_and_ids() {
        // "have" with 3 bytes, and an unknown id.
        assert!(matches!(
            Message::deserialize(&[0, 0, 0, 4, 4, 0, 0, 1], &[]),
            Err(DecodeError::BadLength { name: "have", .. })
        ));
        assert!(matches!(
            Message::deserialize(&[0, 0, 0, 1, 99], &[]),
            Err(DecodeError::UnknownId(99))
        ));
        // A piece message without a byte of block.
        assert!(matches!(
            Message::deserialize(&[0, 0, 0, 9, 7, 0, 0, 0, 0, 0, 0, 0, 0], &[]),
            Err(DecodeError::BadLength { name: "piece", .. })
        ));
    }

    #[test]
    fn handshake_round_trips() {
        let h = Handshake {
            reserved: Handshake::EXTENDED | Handshake::FAST,
            info_hash: Id20::new([7; 20]),
            peer_id: Id20::new(*b"-MB0101-abcdefghijkl"),
        };
        let mut buf = [0u8; HANDSHAKE_LEN];
        assert_eq!(h.serialize_unchecked_len(&mut buf), HANDSHAKE_LEN);
        let (back, len) = Handshake::deserialize(&buf).unwrap();
        assert_eq!((back, len), (h, HANDSHAKE_LEN));
        assert!(back.supports_extended() && back.supports_fast());
        assert!(matches!(
            Handshake::deserialize(&buf[..30]),
            Err(DecodeError::NotEnoughData(38))
        ));
        buf[3] = b'x';
        assert!(matches!(
            Handshake::deserialize(&buf),
            Err(DecodeError::NotBitTorrent)
        ));
    }

    #[test]
    fn piece_preamble_matches_a_piece_message() {
        let block = [9u8; 100];
        let mut a = [0u8; 200];
        let n = Message::Piece(Piece::from_data(3, 4, &block))
            .serialize(&mut a, &none)
            .unwrap();
        let mut b = [0u8; 200];
        let p = piece_preamble(3, 4, 100, &mut b);
        b[p..p + 100].copy_from_slice(&block);
        assert_eq!(&a[..n], &b[..p + 100]);
    }
}
