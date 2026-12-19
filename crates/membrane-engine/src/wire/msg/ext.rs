//! Extended messages (BEP 10): the extended handshake, magnet metadata (BEP 9, `ut_metadata`),
//! peer exchange (BEP 11, `ut_pex`), hole punching (BEP 55, `ut_holepunch`) and pieces a
//! peer no longer has (BEP 54, `lt_donthave`).
//!
//! Each side names the extensions it speaks in its extended handshake, with the id it wants
//! to receive them under. We receive under [`PeerExtendedMessageIds::MINE`] and send under the
//! ids the peer gave.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};

use bytes::Bytes;

use super::{BLOCK, EncodeError, Split};
use crate::bencode::{self, Encoder, SliceEncoder, Value};

/// Our ids for the extensions we receive.
const MY_UT_METADATA: u8 = 3;
const MY_UT_PEX: u8 = 1;
const MY_UT_HOLEPUNCH: u8 = 4;
const MY_LT_DONTHAVE: u8 = 7;

#[derive(Debug, thiserror::Error)]
pub enum ExtError {
    #[error("bencode: {0}")]
    Bencode(#[from] bencode::DecodeError),
    #[error("empty extended message")]
    Empty,
    #[error("ut_metadata: unknown msg_type {0}")]
    MetadataType(i64),
    #[error("ut_metadata: no {0}")]
    MetadataMissing(&'static str),
    #[error("ut_metadata: bytes after a request or reject")]
    MetadataTrailing,
    #[error("ut_metadata: piece {piece} of {total_size} bytes can't hold {len} bytes")]
    MetadataSize {
        piece: u32,
        total_size: u32,
        len: usize,
    },
    #[error("ut_holepunch: {0}")]
    Holepunch(&'static str),
    #[error("lt_donthave: {0} bytes, expected 4")]
    DontHave(usize),
}

/// The ids a side receives extensions under; `None` for one it doesn't speak.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PeerExtendedMessageIds {
    pub ut_metadata: Option<u8>,
    pub ut_pex: Option<u8>,
    pub ut_holepunch: Option<u8>,
    pub lt_donthave: Option<u8>,
}

impl PeerExtendedMessageIds {
    pub const MINE: Self = Self {
        ut_metadata: Some(MY_UT_METADATA),
        ut_pex: Some(MY_UT_PEX),
        ut_holepunch: Some(MY_UT_HOLEPUNCH),
        lt_donthave: Some(MY_LT_DONTHAVE),
    };

    pub fn my() -> Self {
        Self::MINE
    }
}

/// The extended handshake: what each side speaks, and a few facts about it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ExtendedHandshake<'a> {
    pub m: PeerExtendedMessageIds,
    /// The port it listens on.
    pub p: Option<u32>,
    /// Client name and version.
    pub v: Option<&'a [u8]>,
    /// Our address, as the peer sees it.
    pub yourip: Option<IpAddr>,
    pub ipv4: Option<Ipv4Addr>,
    pub ipv6: Option<Ipv6Addr>,
    /// How many requests it queues.
    pub reqq: Option<u32>,
    /// The size of the torrent's info dictionary (BEP 9).
    pub metadata_size: Option<u32>,
    pub upload_only: Option<u32>,
}

impl<'a> ExtendedHandshake<'a> {
    /// Ours: the extensions we speak, nothing else yet.
    pub fn new() -> Self {
        Self {
            m: PeerExtendedMessageIds::MINE,
            ..Default::default()
        }
    }

    pub fn peer_extended_messages(&self) -> PeerExtendedMessageIds {
        self.m
    }

    /// The address the peer says it has, if it says.
    pub fn ip_addr(&self) -> Option<IpAddr> {
        self.ipv4.map(IpAddr::V4).or(self.ipv6.map(IpAddr::V6))
    }

    pub fn port(&self) -> Option<u16> {
        self.p.and_then(|p| u16::try_from(p).ok())
    }

    fn decode(v: &Value<'a>) -> Self {
        let ip = |key| -> Option<IpAddr> {
            let b = v.bytes_of(key)?;
            match b.len() {
                4 => Some(IpAddr::from(<[u8; 4]>::try_from(b).ok()?)),
                16 => Some(IpAddr::from(<[u8; 16]>::try_from(b).ok()?)),
                _ => None,
            }
        };
        let m = v.get("m");
        // An id of 0 means the peer turned the extension off.
        let ext_id = |name| m.and_then(|m| m.int_of::<u8>(name)).filter(|&id| id != 0);
        Self {
            m: PeerExtendedMessageIds {
                ut_metadata: ext_id("ut_metadata"),
                ut_pex: ext_id("ut_pex"),
                ut_holepunch: ext_id("ut_holepunch"),
                lt_donthave: ext_id("lt_donthave"),
            },
            p: v.int_of("p"),
            v: v.bytes_of("v"),
            yourip: ip("yourip"),
            ipv4: match ip("ipv4") {
                Some(IpAddr::V4(a)) => Some(a),
                _ => None,
            },
            ipv6: match ip("ipv6") {
                Some(IpAddr::V6(a)) => Some(a),
                _ => None,
            },
            reqq: v.int_of("reqq"),
            metadata_size: v.int_of("metadata_size"),
            upload_only: v.int_of("upload_only"),
        }
    }

    fn encode(&self, e: &mut impl Encoder) -> Result<(), EncodeError> {
        let ip = |a: IpAddr| match a {
            IpAddr::V4(a) => a.octets().to_vec(),
            IpAddr::V6(a) => a.octets().to_vec(),
        };
        // Keys in sorted order.
        e.dict()?;
        if let Some(a) = self.ipv4 {
            e.key("ipv4")?;
            e.bytes(&a.octets())?;
        }
        if let Some(a) = self.ipv6 {
            e.key("ipv6")?;
            e.bytes(&a.octets())?;
        }
        e.key("m")?;
        e.dict()?;
        if let Some(id) = self.m.lt_donthave {
            e.key("lt_donthave")?;
            e.int(id.into())?;
        }
        if let Some(id) = self.m.ut_holepunch {
            e.key("ut_holepunch")?;
            e.int(id.into())?;
        }
        if let Some(id) = self.m.ut_metadata {
            e.key("ut_metadata")?;
            e.int(id.into())?;
        }
        if let Some(id) = self.m.ut_pex {
            e.key("ut_pex")?;
            e.int(id.into())?;
        }
        e.end()?;
        if let Some(n) = self.metadata_size {
            e.key("metadata_size")?;
            e.int(n.into())?;
        }
        if let Some(p) = self.p {
            e.key("p")?;
            e.int(p.into())?;
        }
        if let Some(n) = self.reqq {
            e.key("reqq")?;
            e.int(n.into())?;
        }
        if let Some(n) = self.upload_only {
            e.key("upload_only")?;
            e.int(n.into())?;
        }
        if let Some(v) = self.v {
            e.key("v")?;
            e.bytes(v)?;
        }
        if let Some(a) = self.yourip {
            e.key("yourip")?;
            e.bytes(&ip(a))?;
        }
        e.end()?;
        Ok(())
    }
}

/// A piece of the info dictionary (16 KiB, the last one shorter), as received.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UtMetadataData<'a> {
    piece: u32,
    total_size: u32,
    data: [&'a [u8]; 2],
}

impl<'a> UtMetadataData<'a> {
    pub fn from_bytes(piece: u32, total_size: u32, data: &'a [u8]) -> Self {
        Self {
            piece,
            total_size,
            data: [data, &[]],
        }
    }

    pub fn piece(&self) -> u32 {
        self.piece
    }

    pub fn total_size(&self) -> u32 {
        self.total_size
    }

    pub fn len(&self) -> usize {
        self.data[0].len() + self.data[1].len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The bytes, in the one or two slices they arrived in.
    pub fn data(&self) -> [&'a [u8]; 2] {
        self.data
    }

    pub fn copy_to_slice(&self, out: &mut [u8]) {
        let [a, b] = self.data;
        out[..a.len()].copy_from_slice(a);
        out[a.len()..a.len() + b.len()].copy_from_slice(b);
    }

    /// Every piece is a whole block, the last one what is left; nothing past the end.
    fn check(&self) -> Result<(), ExtError> {
        let expected = u64::from(self.total_size)
            .checked_sub(u64::from(self.piece) * u64::from(BLOCK))
            .map(|left| left.min(BLOCK.into()));
        match expected {
            Some(n) if n > 0 && n == self.len() as u64 => Ok(()),
            _ => Err(ExtError::MetadataSize {
                piece: self.piece,
                total_size: self.total_size,
                len: self.len(),
            }),
        }
    }
}

/// A `ut_metadata` message as received.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UtMetadata<'a> {
    Request(u32),
    Data(UtMetadataData<'a>),
    Reject(u32),
}

/// A `ut_metadata` message to send.
#[derive(Debug, Clone)]
pub enum MetadataOut {
    Request(u32),
    Data {
        piece: u32,
        total_size: u32,
        data: Bytes,
    },
    Reject(u32),
}

impl MetadataOut {
    fn encode(&self, out: &mut [u8]) -> Result<usize, EncodeError> {
        let (msg_type, piece, data) = match self {
            MetadataOut::Request(p) => (0, *p, None),
            MetadataOut::Data {
                piece,
                total_size,
                data,
            } => (1, *piece, Some((*total_size, data))),
            MetadataOut::Reject(p) => (2, *p, None),
        };
        let mut e = SliceEncoder::new(out);
        e.dict()?;
        e.key("msg_type")?;
        e.int(msg_type)?;
        e.key("piece")?;
        e.int(piece.into())?;
        if let Some((total, _)) = data {
            e.key("total_size")?;
            e.int(total.into())?;
        }
        e.end()?;
        if let Some((_, d)) = data {
            e.raw(d)?;
        }
        Ok(e.len)
    }
}

fn metadata<'a>(mut r: Split<'a>) -> Result<UtMetadata<'a>, super::DecodeError> {
    // The bencoded header must be read in one slice; the data after it may wrap.
    let [first, _] = r.halves();
    let parsed = match bencode::decode_prefix(first) {
        Ok(ok) => ok,
        Err(_) if first.len() < r.len() => return Err(super::DecodeError::NeedContiguous),
        Err(e) => return Err(ExtError::from(e).into()),
    };
    let (header, used) = parsed;
    r.take(used);
    let piece = header
        .int_of::<u32>("piece")
        .ok_or(ExtError::MetadataMissing("piece"))?;
    let msg_type = header
        .get("msg_type")
        .and_then(Value::int)
        .ok_or(ExtError::MetadataMissing("msg_type"))?;
    let bare = |m: UtMetadata<'a>| {
        if r.is_empty() {
            Ok(m)
        } else {
            Err(ExtError::MetadataTrailing)
        }
    };
    Ok(match msg_type {
        0 => bare(UtMetadata::Request(piece))?,
        2 => bare(UtMetadata::Reject(piece))?,
        1 => {
            let total_size = header
                .int_of::<u32>("total_size")
                .ok_or(ExtError::MetadataMissing("total_size"))?;
            let d = UtMetadataData {
                piece,
                total_size,
                data: r.halves(),
            };
            d.check()?;
            UtMetadata::Data(d)
        }
        other => return Err(ExtError::MetadataType(other).into()),
    })
}

/// A `ut_pex` message as received: peers that joined and left since the last one.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct UtPex<'a> {
    added: &'a [u8],
    added_f: &'a [u8],
    added6: &'a [u8],
    added6_f: &'a [u8],
    dropped: &'a [u8],
    dropped6: &'a [u8],
}

/// A peer from a `ut_pex` message, with its flags (encryption, seed and so on; 0 if none).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PexPeerInfo {
    pub flags: u8,
    pub addr: SocketAddr,
}

fn compact_v4(b: &[u8]) -> impl Iterator<Item = SocketAddr> + Clone + '_ {
    b.chunks_exact(6).map(|c| {
        SocketAddr::V4(SocketAddrV4::new(
            Ipv4Addr::new(c[0], c[1], c[2], c[3]),
            u16::from_be_bytes([c[4], c[5]]),
        ))
    })
}

fn compact_v6(b: &[u8]) -> impl Iterator<Item = SocketAddr> + Clone + '_ {
    b.chunks_exact(18).map(|c| {
        let ip: [u8; 16] = c[..16].try_into().unwrap();
        SocketAddr::V6(SocketAddrV6::new(
            ip.into(),
            u16::from_be_bytes([c[16], c[17]]),
            0,
            0,
        ))
    })
}

impl<'a> UtPex<'a> {
    fn decode(v: &Value<'a>) -> Self {
        let b = |k| v.bytes_of(k).unwrap_or_default();
        Self {
            added: b("added"),
            added_f: b("added.f"),
            added6: b("added6"),
            added6_f: b("added6.f"),
            dropped: b("dropped"),
            dropped6: b("dropped6"),
        }
    }

    pub fn added_peers(&self) -> impl Iterator<Item = PexPeerInfo> + Clone + 'a {
        let flags = |f: &'a [u8]| {
            move |(i, addr)| PexPeerInfo {
                flags: f.get(i).copied().unwrap_or(0),
                addr,
            }
        };
        compact_v4(self.added)
            .enumerate()
            .map(flags(self.added_f))
            .chain(
                compact_v6(self.added6)
                    .enumerate()
                    .map(flags(self.added6_f)),
            )
    }

    pub fn dropped_peers(&self) -> impl Iterator<Item = PexPeerInfo> + Clone + 'a {
        compact_v4(self.dropped)
            .chain(compact_v6(self.dropped6))
            .map(|addr| PexPeerInfo { flags: 0, addr })
    }
}

/// A `ut_pex` message to send.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PexOut {
    added: Vec<u8>,
    added_f: Vec<u8>,
    added6: Vec<u8>,
    added6_f: Vec<u8>,
    dropped: Vec<u8>,
    dropped6: Vec<u8>,
}

/// Flags of a peer in a `ut_pex` message (BEP 11).
pub mod pex_flags {
    /// It prefers encryption.
    pub const ENCRYPTION: u8 = 0x01;
    /// It has every piece.
    pub const SEED: u8 = 0x02;
    /// It speaks uTP.
    pub const UTP: u8 = 0x04;
    /// It speaks hole punching (BEP 55): the peer that sent the message can be asked for a
    /// rendezvous with it.
    pub const HOLEPUNCH: u8 = 0x08;
    /// It takes connections: the sender reached it by connecting to it.
    pub const REACHABLE: u8 = 0x10;
}

impl PexOut {
    /// `live`: the peers that joined, with their flags ([`pex_flags`]); `closed`: those that
    /// left.
    pub fn from_addrs(
        live: impl Iterator<Item = (SocketAddr, u8)>,
        closed: impl Iterator<Item = SocketAddr>,
    ) -> Self {
        fn compact(addrs: impl Iterator<Item = (SocketAddr, u8)>) -> [Vec<u8>; 4] {
            let [mut v4, mut f4, mut v6, mut f6]: [Vec<u8>; 4] = Default::default();
            for (a, flags) in addrs {
                match a {
                    SocketAddr::V4(a) => {
                        v4.extend(a.ip().octets());
                        v4.extend(a.port().to_be_bytes());
                        f4.push(flags);
                    }
                    SocketAddr::V6(a) => {
                        v6.extend(a.ip().octets());
                        v6.extend(a.port().to_be_bytes());
                        f6.push(flags);
                    }
                }
            }
            [v4, f4, v6, f6]
        }
        let [added, added_f, added6, added6_f] = compact(live);
        let [dropped, _, dropped6, _] = compact(closed.map(|a| (a, 0)));
        Self {
            added,
            added_f,
            added6,
            added6_f,
            dropped,
            dropped6,
        }
    }

    /// As the peer will read it.
    pub fn as_received(&self) -> UtPex<'_> {
        UtPex {
            added: &self.added,
            added_f: &self.added_f,
            added6: &self.added6,
            added6_f: &self.added6_f,
            dropped: &self.dropped,
            dropped6: &self.dropped6,
        }
    }

    fn encode(&self, e: &mut impl Encoder) -> Result<(), EncodeError> {
        e.dict()?;
        // Keys in sorted order.
        for (k, v) in [
            ("added", &self.added),
            ("added.f", &self.added_f),
            ("added6", &self.added6),
            ("added6.f", &self.added6_f),
            ("dropped", &self.dropped),
            ("dropped6", &self.dropped6),
        ] {
            if !v.is_empty() {
                e.key(k)?;
                e.bytes(v)?;
            }
        }
        e.end()?;
        Ok(())
    }
}

/// A hole punching message (BEP 55). Peers that can't reach each other directly (both
/// behind routers) meet through a peer connected to both, the relay: the one that wants
/// the connection asks the relay for a rendezvous with the other; the relay tells each of
/// them to connect to the other, and both send uTP at once, so each router lets the other's
/// packets in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holepunch {
    /// To the relay: put me in touch with this peer.
    Rendezvous(SocketAddr),
    /// From the relay: connect to this peer now (over uTP).
    Connect(SocketAddr),
    /// From the relay: the rendezvous with this peer can't happen.
    Error(SocketAddr, HolepunchError),
}

/// Why a rendezvous can't happen (BEP 55 error codes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolepunchError {
    /// The address isn't a peer (code 1).
    NoSuchPeer,
    /// The relay isn't connected to it (code 2).
    NotConnected,
    /// It doesn't speak hole punching (code 3).
    NoSupport,
    /// It is the peer that asked (code 4).
    NoSelf,
    /// A code BEP 55 doesn't name.
    Other(u32),
}

impl HolepunchError {
    fn code(self) -> u32 {
        match self {
            Self::NoSuchPeer => 1,
            Self::NotConnected => 2,
            Self::NoSupport => 3,
            Self::NoSelf => 4,
            Self::Other(c) => c,
        }
    }

    fn from_code(c: u32) -> Self {
        // Some clients send the code little-endian (1 arrives as 0x01000000).
        let c = if c > 0xff && c.swap_bytes() <= 0xff {
            c.swap_bytes()
        } else {
            c
        };
        match c {
            1 => Self::NoSuchPeer,
            2 => Self::NotConnected,
            3 => Self::NoSupport,
            4 => Self::NoSelf,
            c => Self::Other(c),
        }
    }
}

impl Holepunch {
    /// The peer the message is about.
    pub fn addr(&self) -> SocketAddr {
        match *self {
            Self::Rendezvous(a) | Self::Connect(a) | Self::Error(a, _) => a,
        }
    }

    /// Binary, not bencoded: the type, the address family, the address, the port, and for
    /// an error its code (all big-endian). Bytes after that are ignored, as BEP 55 asks.
    fn decode(b: &[u8]) -> Result<Self, ExtError> {
        let (&[msg_type, family], rest) = b
            .split_first_chunk::<2>()
            .ok_or(ExtError::Holepunch("too short"))?;
        let (addr, rest) = match family {
            0 => {
                let (a, rest) = rest
                    .split_first_chunk::<6>()
                    .ok_or(ExtError::Holepunch("too short for IPv4"))?;
                let ip = Ipv4Addr::new(a[0], a[1], a[2], a[3]);
                let port = u16::from_be_bytes([a[4], a[5]]);
                (SocketAddr::V4(SocketAddrV4::new(ip, port)), rest)
            }
            1 => {
                let (a, rest) = rest
                    .split_first_chunk::<18>()
                    .ok_or(ExtError::Holepunch("too short for IPv6"))?;
                let ip: [u8; 16] = a[..16].try_into().unwrap();
                let port = u16::from_be_bytes([a[16], a[17]]);
                (
                    SocketAddr::V6(SocketAddrV6::new(ip.into(), port, 0, 0)),
                    rest,
                )
            }
            _ => return Err(ExtError::Holepunch("unknown address family")),
        };
        Ok(match msg_type {
            0 => Self::Rendezvous(addr),
            1 => Self::Connect(addr),
            2 => {
                let code = rest
                    .first_chunk::<4>()
                    .ok_or(ExtError::Holepunch("error without its code"))?;
                Self::Error(addr, HolepunchError::from_code(u32::from_be_bytes(*code)))
            }
            _ => return Err(ExtError::Holepunch("unknown message type")),
        })
    }

    fn encode(&self, out: &mut [u8]) -> Result<usize, EncodeError> {
        let mut buf = [0u8; 2 + 18 + 4];
        let (msg_type, addr, code) = match *self {
            Self::Rendezvous(a) => (0, a, None),
            Self::Connect(a) => (1, a, None),
            Self::Error(a, e) => (2, a, Some(e.code())),
        };
        buf[0] = msg_type;
        let mut n = 2;
        match addr {
            SocketAddr::V4(a) => {
                buf[1] = 0;
                buf[n..n + 4].copy_from_slice(&a.ip().octets());
                n += 4;
            }
            SocketAddr::V6(a) => {
                buf[1] = 1;
                buf[n..n + 16].copy_from_slice(&a.ip().octets());
                n += 16;
            }
        }
        buf[n..n + 2].copy_from_slice(&addr.port().to_be_bytes());
        n += 2;
        if let Some(c) = code {
            buf[n..n + 4].copy_from_slice(&c.to_be_bytes());
            n += 4;
        }
        out.get_mut(..n)
            .ok_or(EncodeError::Full)?
            .copy_from_slice(&buf[..n]);
        Ok(n)
    }
}

/// An extended message, received or to send.
#[derive(Debug, Clone)]
pub enum ExtendedMessage<'a> {
    Handshake(ExtendedHandshake<'a>),
    UtMetadata(UtMetadata<'a>),
    UtPex(UtPex<'a>),
    /// To send only.
    MetadataOut(&'a MetadataOut),
    /// To send only.
    PexOut(&'a PexOut),
    UtHolepunch(Holepunch),
    /// The peer no longer has this piece (BEP 54).
    DontHave(u32),
    /// One we don't speak, by the id it came under.
    Other(u8),
}

impl<'a> ExtendedMessage<'a> {
    pub(super) fn deserialize(mut r: Split<'a>) -> Result<Self, super::DecodeError> {
        let ext_id = r.u8().ok_or(ExtError::Empty)?;
        let dict = |mut r: Split<'a>| -> Result<Value<'a>, super::DecodeError> {
            let b = r
                .contiguous(r.len())
                .ok_or(super::DecodeError::NeedContiguous)?;
            Ok(bencode::decode(b).map_err(ExtError::from)?)
        };
        Ok(match ext_id {
            0 => ExtendedMessage::Handshake(ExtendedHandshake::decode(&dict(r)?)),
            MY_UT_METADATA => ExtendedMessage::UtMetadata(metadata(r)?),
            MY_UT_PEX => ExtendedMessage::UtPex(UtPex::decode(&dict(r)?)),
            MY_UT_HOLEPUNCH => {
                let b = r
                    .contiguous(r.len())
                    .ok_or(super::DecodeError::NeedContiguous)?;
                ExtendedMessage::UtHolepunch(Holepunch::decode(b)?)
            }
            MY_LT_DONTHAVE => {
                let piece = r.u32().ok_or(ExtError::DontHave(r.len()))?;
                if !r.is_empty() {
                    return Err(ExtError::DontHave(4 + r.len()).into());
                }
                ExtendedMessage::DontHave(piece)
            }
            other => ExtendedMessage::Other(other),
        })
    }

    /// Writes the extended id and the payload; returns their length.
    pub(super) fn serialize(
        &self,
        out: &mut [u8],
        peer_ext: &dyn Fn() -> PeerExtendedMessageIds,
    ) -> Result<usize, EncodeError> {
        let ext_id = match self {
            ExtendedMessage::Handshake(_) => 0,
            ExtendedMessage::UtMetadata(_) | ExtendedMessage::MetadataOut(_) => peer_ext()
                .ut_metadata
                .ok_or(EncodeError::PeerLacks("ut_metadata"))?,
            ExtendedMessage::UtPex(_) | ExtendedMessage::PexOut(_) => {
                peer_ext().ut_pex.ok_or(EncodeError::PeerLacks("ut_pex"))?
            }
            ExtendedMessage::UtHolepunch(_) => peer_ext()
                .ut_holepunch
                .ok_or(EncodeError::PeerLacks("ut_holepunch"))?,
            ExtendedMessage::DontHave(_) => peer_ext()
                .lt_donthave
                .ok_or(EncodeError::PeerLacks("lt_donthave"))?,
            ExtendedMessage::Other(id) => *id,
        };
        let (head, body) = out.split_first_mut().ok_or(EncodeError::Full)?;
        *head = ext_id;
        let mut e = SliceEncoder::new(body);
        let n = match self {
            ExtendedMessage::Handshake(h) => {
                h.encode(&mut e)?;
                e.len
            }
            ExtendedMessage::PexOut(p) => {
                p.encode(&mut e)?;
                e.len
            }
            ExtendedMessage::MetadataOut(m) => m.encode(body)?,
            ExtendedMessage::UtHolepunch(h) => h.encode(body)?,
            ExtendedMessage::DontHave(piece) => {
                let b = body.get_mut(..4).ok_or(EncodeError::Full)?;
                b.copy_from_slice(&piece.to_be_bytes());
                4
            }
            ExtendedMessage::UtMetadata(m) => {
                let owned = match *m {
                    UtMetadata::Request(p) => MetadataOut::Request(p),
                    UtMetadata::Reject(p) => MetadataOut::Reject(p),
                    UtMetadata::Data(d) => MetadataOut::Data {
                        piece: d.piece,
                        total_size: d.total_size,
                        data: Bytes::from([d.data[0], d.data[1]].concat()),
                    },
                };
                owned.encode(body)?
            }
            ExtendedMessage::UtPex(_) | ExtendedMessage::Other(_) => {
                // Received messages; nothing sends them back as they are.
                e.dict()?;
                e.end()?;
                e.len
            }
        };
        Ok(1 + n)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{MAX_MSG_LEN, Message};
    use super::*;

    fn mine() -> PeerExtendedMessageIds {
        PeerExtendedMessageIds::MINE
    }

    fn write(m: ExtendedMessage<'_>) -> Vec<u8> {
        let mut buf = vec![0u8; MAX_MSG_LEN];
        let n = Message::Extended(m).serialize(&mut buf, &mine).unwrap();
        buf.truncate(n);
        buf
    }

    #[test]
    fn handshake_round_trips() {
        let mut h = ExtendedHandshake::new();
        h.v = Some(b"Membrane 0.1.1");
        h.yourip = Some("10.1.2.3".parse().unwrap());
        h.metadata_size = Some(31337);
        h.reqq = Some(250);
        h.p = Some(6881);
        let buf = write(ExtendedMessage::Handshake(h.clone()));
        let (m, _) = Message::deserialize(&buf, &[]).unwrap();
        let Message::Extended(ExtendedMessage::Handshake(back)) = m else {
            panic!("{m:?}")
        };
        assert_eq!(back, h);
        assert_eq!(back.port(), Some(6881));
    }

    #[test]
    fn upload_only_and_lt_donthave_round_trip() {
        let mut h = ExtendedHandshake::new();
        h.upload_only = Some(1);
        let buf = write(ExtendedMessage::Handshake(h.clone()));
        let (m, _) = Message::deserialize(&buf, &[]).unwrap();
        let Message::Extended(ExtendedMessage::Handshake(back)) = m else {
            panic!("{m:?}")
        };
        assert_eq!(back.upload_only, Some(1));
        assert_eq!(back.m.lt_donthave, Some(MY_LT_DONTHAVE));

        let buf = write(ExtendedMessage::DontHave(1234));
        // length 6, id 20, extended id, then the piece
        assert_eq!(&buf[4..], &[20, MY_LT_DONTHAVE, 0, 0, 0x04, 0xd2]);
        let (m, _) = Message::deserialize(&buf, &[]).unwrap();
        assert!(
            matches!(m, Message::Extended(ExtendedMessage::DontHave(1234))),
            "{m:?}"
        );
    }

    #[test]
    fn lt_donthave_of_the_wrong_length_is_an_error() {
        for payload in [&[0u8, 0, 1][..], &[0, 0, 0, 1, 9]] {
            let mut buf = Vec::new();
            buf.extend_from_slice(&(2 + payload.len() as u32).to_be_bytes());
            buf.extend_from_slice(&[20, MY_LT_DONTHAVE]);
            buf.extend_from_slice(payload);
            assert!(Message::deserialize(&buf, &[]).is_err());
        }
    }

    #[test]
    fn handshake_without_m_or_with_zero_ids() {
        fn parse(payload: &[u8]) -> ExtendedHandshake<'_> {
            ExtendedHandshake::decode(&bencode::decode(payload).unwrap())
        }
        let h = parse(b"d1:pi100e4:reqqi250ee");
        assert_eq!(h.m, PeerExtendedMessageIds::default());
        assert_eq!((h.p, h.reqq), (Some(100), Some(250)));
        let h = parse(b"d1:md11:ut_metadatai0e6:ut_pexi7eee");
        assert_eq!(
            h.m,
            PeerExtendedMessageIds {
                ut_metadata: None,
                ut_pex: Some(7),
                ut_holepunch: None,
                lt_donthave: None,
            }
        );
    }

    #[test]
    fn metadata_round_trips_split_anywhere() {
        let data = [0x42u8; 5];
        let out = MetadataOut::Data {
            piece: 0,
            total_size: 5,
            data: Bytes::copy_from_slice(&data),
        };
        let buf = write(ExtendedMessage::MetadataOut(&out));
        let header_end = buf.iter().position(|&b| b == 0x42).unwrap();
        for split in 0..buf.len() {
            let (a, b) = buf.split_at(split);
            match Message::deserialize(a, b) {
                Ok((Message::Extended(ExtendedMessage::UtMetadata(UtMetadata::Data(d))), _)) => {
                    assert_eq!((d.piece(), d.total_size(), d.len()), (0, 5, 5));
                    let mut back = [0u8; 5];
                    d.copy_to_slice(&mut back);
                    assert_eq!(back, data);
                }
                Err(crate::wire::msg::DecodeError::NeedContiguous) => {
                    assert!(split > 6 && split < header_end, "split {split}");
                }
                other => panic!("split {split}: {other:?}"),
            }
        }
    }

    #[test]
    fn metadata_requests_and_rejects() {
        for (out, want) in [
            (MetadataOut::Request(42), UtMetadata::Request(42)),
            (MetadataOut::Reject(43), UtMetadata::Reject(43)),
        ] {
            let mut buf = write(ExtendedMessage::MetadataOut(&out));
            let (m, _) = Message::deserialize(&buf, &[]).unwrap();
            assert!(
                matches!(m, Message::Extended(ExtendedMessage::UtMetadata(got)) if got == want)
            );
            // A byte after a request is an error.
            buf.push(0);
            buf[3] += 1;
            assert!(Message::deserialize(&buf, &[]).is_err());
        }
    }

    #[test]
    fn metadata_sizes_are_checked() {
        let ok = |piece, total, len| {
            UtMetadataData {
                piece,
                total_size: total,
                data: [&[0u8; 16384][..len], &[]],
            }
            .check()
            .is_ok()
        };
        assert!(ok(0, 3, 3));
        assert!(ok(1, 16384 + 10, 10));
        assert!(!ok(0, 0, 0));
        assert!(!ok(0, 3, 4));
        assert!(!ok(1, 16384, 1));
        assert!(!ok(0, 40000, 100));
    }

    #[test]
    fn pex_from_another_client() {
        // A ut_pex message from a real client: two IPv4 peers with flags.
        let hex = "64353a616464656431323ab99f9d14b56797f969861090373a61646465642e66323a0c00363a616464656436303a383a6164646564362e66303a373a64726f70706564303a383a64726f7070656436303a65";
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        let pex = UtPex::decode(&bencode::decode(&bytes).unwrap());
        let added: Vec<_> = pex.added_peers().collect();
        assert_eq!(added.len(), 2);
        assert_eq!(added[0].addr, "185.159.157.20:46439".parse().unwrap());
        assert_eq!(added[0].flags, 12);
        assert_eq!(added[1].addr, "151.249.105.134:4240".parse().unwrap());
        assert_eq!(pex.dropped_peers().count(), 0);
    }

    #[test]
    fn pex_round_trips() {
        let live: Vec<SocketAddr> = vec!["1.2.3.4:5".parse().unwrap(), "[::1]:6".parse().unwrap()];
        let gone: Vec<SocketAddr> = vec!["9.9.9.9:9".parse().unwrap()];
        let flagged = live.iter().zip([pex_flags::HOLEPUNCH, pex_flags::SEED]);
        let out = PexOut::from_addrs(flagged.map(|(a, f)| (*a, f)), gone.iter().copied());
        let buf = write(ExtendedMessage::PexOut(&out));
        let (m, _) = Message::deserialize(&buf, &[]).unwrap();
        let Message::Extended(ExtendedMessage::UtPex(p)) = m else {
            panic!("{m:?}")
        };
        assert_eq!(p.added_peers().map(|p| p.addr).collect::<Vec<_>>(), live);
        let flags: Vec<u8> = p.added_peers().map(|p| p.flags).collect();
        assert_eq!(flags, vec![pex_flags::HOLEPUNCH, pex_flags::SEED]);
        assert_eq!(p.dropped_peers().map(|p| p.addr).collect::<Vec<_>>(), gone);
        assert_eq!(p, out.as_received());
    }

    #[test]
    fn sending_needs_the_peers_id() {
        let out = PexOut::default();
        let mut buf = [0u8; 64];
        let none = PeerExtendedMessageIds::default;
        assert!(matches!(
            Message::Extended(ExtendedMessage::PexOut(&out)).serialize(&mut buf, &none),
            Err(EncodeError::PeerLacks("ut_pex"))
        ));
    }
    #[test]
    fn holepunch_round_trips() {
        for h in [
            Holepunch::Rendezvous("198.51.100.7:6881".parse().unwrap()),
            Holepunch::Connect("[2001:db8::5]:51413".parse().unwrap()),
            Holepunch::Error("203.0.113.9:1".parse().unwrap(), HolepunchError::NoSupport),
            Holepunch::Error("203.0.113.9:1".parse().unwrap(), HolepunchError::Other(77)),
        ] {
            let buf = write(ExtendedMessage::UtHolepunch(h));
            let (m, _) = Message::deserialize(&buf, &[]).unwrap();
            assert!(
                matches!(m, Message::Extended(ExtendedMessage::UtHolepunch(got)) if got == h),
                "{h:?}"
            );
        }
    }

    #[test]
    fn holepunch_bytes_as_bep55_has_them() {
        // Connect to 198.51.100.7:6881: type 1, IPv4, the address, the port.
        let b = [1, 0, 198, 51, 100, 7, 0x1a, 0xe1];
        let want = Holepunch::Connect("198.51.100.7:6881".parse().unwrap());
        assert_eq!(Holepunch::decode(&b).unwrap(), want);
        let mut out = [0u8; 32];
        let n = want.encode(&mut out).unwrap();
        assert_eq!(&out[..n], &b);
        // An error carries its code; trailing bytes are ignored.
        let e = [2, 0, 198, 51, 100, 7, 0x1a, 0xe1, 0, 0, 0, 2, 0xff];
        assert_eq!(
            Holepunch::decode(&e).unwrap(),
            Holepunch::Error(want.addr(), HolepunchError::NotConnected)
        );
        // Some clients send the code little-endian: it still reads as the same error.
        let le = [2, 0, 198, 51, 100, 7, 0x1a, 0xe1, 3, 0, 0, 0];
        assert_eq!(
            Holepunch::decode(&le).unwrap(),
            Holepunch::Error(want.addr(), HolepunchError::NoSupport)
        );
        assert_eq!(
            HolepunchError::from_code(0x0400_0000),
            HolepunchError::NoSelf
        );
        assert_eq!(
            HolepunchError::from_code(0x0102),
            HolepunchError::Other(0x0102)
        );
        // Too short, or an unknown family or type.
        for bad in [
            &b[..7],
            &[1, 2, 0, 0, 0, 0, 0, 0][..],
            &[9, 0, 1, 2, 3, 4, 5, 6][..],
            &e[..10],
        ] {
            assert!(Holepunch::decode(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn handshake_names_holepunch() {
        let h = ExtendedHandshake::new();
        let buf = write(ExtendedMessage::Handshake(h.clone()));
        let (m, _) = Message::deserialize(&buf, &[]).unwrap();
        let Message::Extended(ExtendedMessage::Handshake(back)) = m else {
            panic!("{m:?}")
        };
        assert_eq!(back.m.ut_holepunch, Some(MY_UT_HOLEPUNCH));
    }
}
