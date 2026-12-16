//! The swarm recording format, read and written. Plain `std`, so that the bench tool
//! (`tools/swarmbench`) builds this same file in to read recordings.
//!
//! A file is a header, then zstd frames of records (one frame per write, every 30 s). A record is the time since the
//! record before it in milliseconds, one byte for its kind, then its fields. Every number
//! is a variable-length integer (LEB128) unless said otherwise. See the wiki page
//! "Shalidors-Insights", step 6b, for what is recorded and why.

use std::io::{self, Read, Write};

pub const MAGIC: &[u8; 4] = b"MBSR";
pub const VERSION: u8 = 2;
/// The oldest format still read: version 2 only added records.
pub const VERSION_OLDEST: u8 = 1;

/// The operating system the recording was made on.
pub const OS_OTHER: u8 = 0;
pub const OS_WINDOWS: u8 = 1;
pub const OS_LINUX: u8 = 2;

/// Header flags.
pub const FLAG_MAGNET: u32 = 1;
/// A port listens for incoming peers (whether any can reach it shows at the end).
pub const FLAG_LISTENING: u32 = 2;
pub const FLAG_DHT: u32 = 4;
pub const FLAG_PEX: u32 = 8;
pub const FLAG_LSD: u32 = 16;
pub const FLAG_SEQUENTIAL: u32 = 32;

/// Where we heard of a peer.
pub const SOURCES: [&str; 6] = ["other", "tracker", "dht", "pex", "local", "incoming"];

/// Peer flags in [`Record::PeerJoin`].
pub const PEER_UTP: u8 = 1;
pub const PEER_IPV6: u8 = 2;
/// It connected to us.
pub const PEER_INCOMING: u8 = 4;
/// Both sides offered the fast extension.
pub const PEER_FAST: u8 = 8;
/// It offered the extension protocol (BEP 10).
pub const PEER_EXTENDED: u8 = 16;
/// It offered the DHT (BEP 5).
pub const PEER_DHT: u8 = 32;

/// Why a peer left.
pub const LEFT: [&str; 6] = ["unknown", "them", "us", "timeout", "error", "ban"];
pub const LEFT_UNKNOWN: u8 = 0;
pub const LEFT_THEM: u8 = 1;
pub const LEFT_US: u8 = 2;
pub const LEFT_TIMEOUT: u8 = 3;
pub const LEFT_ERROR: u8 = 4;
pub const LEFT_BAN: u8 = 5;

/// Why a dial failed.
pub const DIAL: [&str; 4] = ["other", "timeout", "refused", "handshake"];
pub const DIAL_OTHER: u8 = 0;
pub const DIAL_TIMEOUT: u8 = 1;
pub const DIAL_REFUSED: u8 = 2;
pub const DIAL_HANDSHAKE: u8 = 3;

/// Why a recording ended.
pub const END: [&str; 4] = ["stopped", "seeded", "full", "error"];
pub const END_STOPPED: u8 = 0;
/// Finished and seeded 10 more minutes.
pub const END_SEEDED: u8 = 1;
/// Reached its size limit.
pub const END_FULL: u8 = 2;
pub const END_ERROR: u8 = 3;

/// What a [`Record::SelfCheck`] found (the engine's "self-check failed" log lines).
pub const CHECK: [&str; 2] = [
    "block stuck being written",
    "peer idle though it unchoked us",
];
/// A block was still being written after 10 s.
pub const CHECK_WRITE_STUCK: u8 = 0;
/// A peer that unchoked us and has a piece we want got no request for 30 s.
pub const CHECK_PEER_IDLE: u8 = 1;

/// A peer's choking and interest, and ours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flag {
    /// It chokes us.
    ChokedUs,
    UnchokedUs,
    /// It wants pieces from us.
    Interested,
    NotInterested,
    /// We choke it.
    WeChoke,
    WeUnchoke,
}

impl Flag {
    const ALL: [Flag; 6] = [
        Flag::ChokedUs,
        Flag::UnchokedUs,
        Flag::Interested,
        Flag::NotInterested,
        Flag::WeChoke,
        Flag::WeUnchoke,
    ];

    fn kind(self) -> u8 {
        K_FLAG + self as u8
    }

    pub fn name(self) -> &'static str {
        match self {
            Flag::ChokedUs => "chokes us",
            Flag::UnchokedUs => "unchokes us",
            Flag::Interested => "interested",
            Flag::NotInterested => "not interested",
            Flag::WeChoke => "we choke",
            Flag::WeUnchoke => "we unchoke",
        }
    }
}

/// The pieces a peer has, in whichever form is smallest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PieceSet {
    None,
    All,
    /// The pieces it has, ascending.
    Have(Vec<u32>),
    /// The pieces it lacks, ascending.
    Lack(Vec<u32>),
    /// One bit a piece, the first piece in the high bit of the first byte.
    Bits(Vec<u8>),
}

impl PieceSet {
    /// The smallest form of `has` (one bool a piece).
    pub fn from_bits(has: impl Iterator<Item = bool>, pieces: u32) -> Self {
        let mut have = Vec::new();
        let mut lack = Vec::new();
        let mut bits = vec![0u8; pieces.div_ceil(8) as usize];
        for (i, h) in has.take(pieces as usize).enumerate() {
            let i = i as u32;
            if h {
                have.push(i);
                bits[(i / 8) as usize] |= 0x80 >> (i % 8);
            } else {
                lack.push(i);
            }
        }
        // A short bitfield lacks the rest.
        let counted = have.len() + lack.len();
        lack.extend(counted as u32..pieces);
        if have.is_empty() {
            return PieceSet::None;
        }
        if lack.is_empty() {
            return PieceSet::All;
        }
        let sizes = [list_len(&have), list_len(&lack), bits.len()];
        let min = *sizes.iter().min().unwrap_or(&0);
        if sizes[0] == min {
            PieceSet::Have(have)
        } else if sizes[1] == min {
            PieceSet::Lack(lack)
        } else {
            PieceSet::Bits(bits)
        }
    }

    /// How many pieces it holds, of `pieces`.
    pub fn count(&self, pieces: u32) -> u32 {
        match self {
            PieceSet::None => 0,
            PieceSet::All => pieces,
            PieceSet::Have(v) => v.len() as u32,
            PieceSet::Lack(v) => pieces.saturating_sub(v.len() as u32),
            PieceSet::Bits(b) => b.iter().map(|x| x.count_ones()).sum(),
        }
    }

    fn write(&self, out: &mut Vec<u8>) {
        match self {
            PieceSet::None => out.push(0),
            PieceSet::All => out.push(1),
            PieceSet::Have(v) => {
                out.push(2);
                put_list(out, v);
            }
            PieceSet::Lack(v) => {
                out.push(3);
                put_list(out, v);
            }
            PieceSet::Bits(b) => {
                out.push(4);
                out.extend_from_slice(b);
            }
        }
    }

    fn read(r: &mut &[u8], pieces: u32) -> io::Result<Self> {
        Ok(match byte(r)? {
            0 => PieceSet::None,
            1 => PieceSet::All,
            2 => PieceSet::Have(get_list(r)?),
            3 => PieceSet::Lack(get_list(r)?),
            4 => {
                let n = pieces.div_ceil(8) as usize;
                if r.len() < n {
                    return Err(bad("short bitfield"));
                }
                let (b, rest) = r.split_at(n);
                *r = rest;
                PieceSet::Bits(b.to_vec())
            }
            k => return Err(bad(&format!("unknown piece set form {k}"))),
        })
    }
}

/// Bytes a sorted list takes: its length, then each as the distance from the one before.
fn list_len(v: &[u32]) -> usize {
    let mut n = varint_len(v.len() as u64);
    let mut prev = 0u32;
    for (i, &x) in v.iter().enumerate() {
        let d = if i == 0 { x } else { x - prev - 1 };
        n += varint_len(u64::from(d));
        prev = x;
    }
    n
}

fn put_list(out: &mut Vec<u8>, v: &[u32]) {
    put(out, v.len() as u64);
    let mut prev = 0u32;
    for (i, &x) in v.iter().enumerate() {
        let d = if i == 0 { x } else { x - prev - 1 };
        put(out, u64::from(d));
        prev = x;
    }
}

fn get_list(r: &mut &[u8]) -> io::Result<Vec<u32>> {
    let n = get(r)?;
    if n > r.len() as u64 {
        return Err(bad("list longer than the record"));
    }
    let mut v = Vec::with_capacity(n as usize);
    let mut prev = 0u32;
    for i in 0..n {
        let d = get32(r)?;
        let x = if i == 0 {
            d
        } else {
            prev.checked_add(d)
                .and_then(|x| x.checked_add(1))
                .ok_or_else(|| bad("list overflows"))?
        };
        v.push(x);
        prev = x;
    }
    Ok(v)
}

/// One thing that happened, or a sample. Peers are numbers, counted from 1 in the order
/// they were first seen in this recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record {
    /// A peer connected. `source` indexes [`SOURCES`]; `flags` are the `PEER_*` bits.
    PeerJoin {
        peer: u32,
        source: u8,
        flags: u8,
    },
    /// How many requests it takes (its extension handshake's `reqq`).
    PeerReqq {
        peer: u32,
        max: u32,
    },
    /// The client it says it is, with its version ("BitComet 2.07"), from its extension
    /// handshake or its peer id; at most [`CLIENT_MAX`] characters.
    PeerClient {
        peer: u32,
        name: String,
    },
    /// Its pieces when it connected.
    PeerPieces {
        peer: u32,
        set: PieceSet,
    },
    /// Pieces it got since (HAVE messages), collected over about a second, ascending.
    Haves {
        peer: u32,
        pieces: Vec<u32>,
    },
    Flag {
        peer: u32,
        flag: Flag,
    },
    /// It refused a request (fast extension).
    Reject {
        peer: u32,
    },
    /// It stopped sending: no block for twice its usual time while it had requests.
    Stall {
        peer: u32,
    },
    /// It sent again after a stall, `waited_ms` after its last block.
    StallEnd {
        peer: u32,
        waited_ms: u32,
    },
    /// It sent data that failed the check; `clear`: the piece came from it alone, or its
    /// blocks were found to be the bad ones. Not clear: one of several senders.
    BadData {
        peer: u32,
        clear: bool,
    },
    /// It left: `why` indexes [`LEFT`]; it was connected `lived_ms`.
    PeerLeft {
        peer: u32,
        why: u8,
        lived_ms: u32,
    },
    /// Its speed to us (`down`) and ours to it (`up`), each a [`speed_byte`], present only
    /// when it changed. `busy`: it had our requests all the time since its last sample.
    Speed {
        peer: u32,
        busy: bool,
        down: Option<u8>,
        up: Option<u8>,
    },
    /// Request to block, over the last few seconds.
    Rtt {
        peer: u32,
        min_ms: u32,
        median_ms: u32,
    },
    /// Dials that failed over the last 10 s, for one reason ([`DIAL`]).
    DialFailed {
        why: u8,
        count: u32,
    },
    /// A tracker's answer. Trackers are numbers from 0 in the torrent's list.
    Tracker {
        tracker: u32,
        seeds: u32,
        leechers: u32,
        peers: u32,
        interval_s: u32,
    },
    /// New peer addresses heard of over the last minute, from one source ([`SOURCES`]).
    PeersFound {
        source: u8,
        count: u32,
    },
    /// We finished a piece (it passed its check).
    PieceDone {
        piece: u32,
    },
    /// Our speed caps (bytes a second, 0 for none) and connection limits, at the start and
    /// when they change.
    Limits {
        down: u32,
        up: u32,
        peers_torrent: u32,
        peers_total: u32,
    },
    /// We have every piece we want.
    Finished,
    /// From here on the recording is lean: speeds every 5 s, round trips every 30 s, and
    /// while downloading no HAVEs of pieces we have.
    Lean,
    /// The recording ends: `why` indexes [`END`]; `incoming` peers from the internet
    /// had connected to us by then (any at all: reachable).
    End {
        why: u8,
        incoming: u32,
    },
    /// The engine caught itself in a state that should never last (`what` indexes
    /// [`CHECK`]), `secs` long, about `piece` and the peer (0: none). Version 2.
    SelfCheck {
        what: u8,
        peer: u32,
        piece: u32,
        secs: u32,
    },
    /// Nothing downloaded for a minute while unfinished: `peers_with` connected peers have
    /// a piece we want, `unchoked_with` of them unchoke us. Version 2.
    Stuck {
        peers_with: u32,
        unchoked_with: u32,
    },
    /// Something downloaded again after [`Record::Stuck`], `waited_s` after the last block
    /// before it. Version 2.
    Unstuck {
        waited_s: u32,
    },
}

const K_PEER_JOIN: u8 = 1;
const K_PEER_REQQ: u8 = 2;
const K_PEER_PIECES: u8 = 3;
const K_HAVES: u8 = 4;
/// Six kinds, one per [`Flag`].
const K_FLAG: u8 = 5;
const K_REJECT: u8 = 11;
const K_STALL: u8 = 12;
const K_STALL_END: u8 = 13;
const K_BAD_DATA: u8 = 14;
const K_PEER_LEFT: u8 = 15;
/// The low 3 bits: down present, up present, busy.
const K_SPEED: u8 = 16;
const K_RTT: u8 = 24;
const K_DIAL_FAILED: u8 = 25;
const K_TRACKER: u8 = 26;
const K_PEERS_FOUND: u8 = 27;
const K_PIECE_DONE: u8 = 28;
const K_LIMITS: u8 = 29;
const K_FINISHED: u8 = 30;
const K_LEAN: u8 = 31;
const K_END: u8 = 32;
const K_PEER_CLIENT: u8 = 33;
const K_SELF_CHECK: u8 = 34;
const K_STUCK: u8 = 35;
const K_UNSTUCK: u8 = 36;

/// The longest client name kept, in characters.
pub const CLIENT_MAX: usize = 40;

impl Record {
    /// Appends the record, `dt_ms` after the one before.
    pub fn write(&self, dt_ms: u64, out: &mut Vec<u8>) {
        put(out, dt_ms);
        match self {
            Record::PeerJoin {
                peer,
                source,
                flags,
            } => {
                out.push(K_PEER_JOIN);
                put(out, u64::from(*peer));
                out.push(*source);
                out.push(*flags);
            }
            Record::PeerReqq { peer, max } => {
                out.push(K_PEER_REQQ);
                put(out, u64::from(*peer));
                put(out, u64::from(*max));
            }
            Record::PeerClient { peer, name } => {
                out.push(K_PEER_CLIENT);
                put(out, u64::from(*peer));
                put(out, name.len() as u64);
                out.extend_from_slice(name.as_bytes());
            }
            Record::PeerPieces { peer, set } => {
                out.push(K_PEER_PIECES);
                put(out, u64::from(*peer));
                set.write(out);
            }
            Record::Haves { peer, pieces } => {
                out.push(K_HAVES);
                put(out, u64::from(*peer));
                put_list(out, pieces);
            }
            Record::Flag { peer, flag } => {
                out.push(flag.kind());
                put(out, u64::from(*peer));
            }
            Record::Reject { peer } => {
                out.push(K_REJECT);
                put(out, u64::from(*peer));
            }
            Record::Stall { peer } => {
                out.push(K_STALL);
                put(out, u64::from(*peer));
            }
            Record::StallEnd { peer, waited_ms } => {
                out.push(K_STALL_END);
                put(out, u64::from(*peer));
                put(out, u64::from(*waited_ms));
            }
            Record::BadData { peer, clear } => {
                out.push(K_BAD_DATA);
                put(out, u64::from(*peer));
                out.push(u8::from(*clear));
            }
            Record::PeerLeft {
                peer,
                why,
                lived_ms,
            } => {
                out.push(K_PEER_LEFT);
                put(out, u64::from(*peer));
                out.push(*why);
                put(out, u64::from(*lived_ms));
            }
            Record::Speed {
                peer,
                busy,
                down,
                up,
            } => {
                let bits =
                    u8::from(down.is_some()) | u8::from(up.is_some()) << 1 | u8::from(*busy) << 2;
                out.push(K_SPEED + bits);
                put(out, u64::from(*peer));
                out.extend(down.iter().chain(up.iter()));
            }
            Record::Rtt {
                peer,
                min_ms,
                median_ms,
            } => {
                out.push(K_RTT);
                put(out, u64::from(*peer));
                put(out, u64::from(*min_ms));
                put(out, u64::from(median_ms.saturating_sub(*min_ms)));
            }
            Record::DialFailed { why, count } => {
                out.push(K_DIAL_FAILED);
                out.push(*why);
                put(out, u64::from(*count));
            }
            Record::Tracker {
                tracker,
                seeds,
                leechers,
                peers,
                interval_s,
            } => {
                out.push(K_TRACKER);
                for v in [tracker, seeds, leechers, peers, interval_s] {
                    put(out, u64::from(*v));
                }
            }
            Record::PeersFound { source, count } => {
                out.push(K_PEERS_FOUND);
                out.push(*source);
                put(out, u64::from(*count));
            }
            Record::PieceDone { piece } => {
                out.push(K_PIECE_DONE);
                put(out, u64::from(*piece));
            }
            Record::Limits {
                down,
                up,
                peers_torrent,
                peers_total,
            } => {
                out.push(K_LIMITS);
                for v in [down, up, peers_torrent, peers_total] {
                    put(out, u64::from(*v));
                }
            }
            Record::Finished => out.push(K_FINISHED),
            Record::Lean => out.push(K_LEAN),
            Record::End { why, incoming } => {
                out.push(K_END);
                out.push(*why);
                put(out, u64::from(*incoming));
            }
            Record::SelfCheck {
                what,
                peer,
                piece,
                secs,
            } => {
                out.push(K_SELF_CHECK);
                out.push(*what);
                for v in [peer, piece, secs] {
                    put(out, u64::from(*v));
                }
            }
            Record::Stuck {
                peers_with,
                unchoked_with,
            } => {
                out.push(K_STUCK);
                put(out, u64::from(*peers_with));
                put(out, u64::from(*unchoked_with));
            }
            Record::Unstuck { waited_s } => {
                out.push(K_UNSTUCK);
                put(out, u64::from(*waited_s));
            }
        }
    }

    /// Reads one record and the time since the one before; `pieces` is the torrent's
    /// piece count (from the header).
    pub fn read(r: &mut &[u8], pieces: u32) -> io::Result<(u64, Record)> {
        let dt = get(r)?;
        let kind = byte(r)?;
        let rec = match kind {
            K_PEER_JOIN => Record::PeerJoin {
                peer: get32(r)?,
                source: byte(r)?,
                flags: byte(r)?,
            },
            K_PEER_REQQ => Record::PeerReqq {
                peer: get32(r)?,
                max: get32(r)?,
            },
            K_PEER_CLIENT => {
                let peer = get32(r)?;
                let n = usize::try_from(get(r)?).map_err(|_| bad("client name too long"))?;
                if n > CLIENT_MAX * 4 || n > r.len() {
                    return Err(bad("client name too long"));
                }
                let (name, rest) = r.split_at(n);
                *r = rest;
                Record::PeerClient {
                    peer,
                    name: String::from_utf8_lossy(name).into_owned(),
                }
            }
            K_PEER_PIECES => Record::PeerPieces {
                peer: get32(r)?,
                set: PieceSet::read(r, pieces)?,
            },
            K_HAVES => Record::Haves {
                peer: get32(r)?,
                pieces: get_list(r)?,
            },
            k if (K_FLAG..K_FLAG + 6).contains(&k) => Record::Flag {
                peer: get32(r)?,
                flag: Flag::ALL[usize::from(k - K_FLAG)],
            },
            K_REJECT => Record::Reject { peer: get32(r)? },
            K_STALL => Record::Stall { peer: get32(r)? },
            K_STALL_END => Record::StallEnd {
                peer: get32(r)?,
                waited_ms: get32(r)?,
            },
            K_BAD_DATA => Record::BadData {
                peer: get32(r)?,
                clear: byte(r)? != 0,
            },
            K_PEER_LEFT => Record::PeerLeft {
                peer: get32(r)?,
                why: byte(r)?,
                lived_ms: get32(r)?,
            },
            k if (K_SPEED..K_SPEED + 8).contains(&k) => {
                let bits = k - K_SPEED;
                let peer = get32(r)?;
                let down = if bits & 1 != 0 { Some(byte(r)?) } else { None };
                let up = if bits & 2 != 0 { Some(byte(r)?) } else { None };
                Record::Speed {
                    peer,
                    busy: bits & 4 != 0,
                    down,
                    up,
                }
            }
            K_RTT => {
                let peer = get32(r)?;
                let min_ms = get32(r)?;
                let more = get32(r)?;
                Record::Rtt {
                    peer,
                    min_ms,
                    median_ms: min_ms.saturating_add(more),
                }
            }
            K_DIAL_FAILED => Record::DialFailed {
                why: byte(r)?,
                count: get32(r)?,
            },
            K_TRACKER => Record::Tracker {
                tracker: get32(r)?,
                seeds: get32(r)?,
                leechers: get32(r)?,
                peers: get32(r)?,
                interval_s: get32(r)?,
            },
            K_PEERS_FOUND => Record::PeersFound {
                source: byte(r)?,
                count: get32(r)?,
            },
            K_PIECE_DONE => Record::PieceDone { piece: get32(r)? },
            K_LIMITS => Record::Limits {
                down: get32(r)?,
                up: get32(r)?,
                peers_torrent: get32(r)?,
                peers_total: get32(r)?,
            },
            K_FINISHED => Record::Finished,
            K_LEAN => Record::Lean,
            K_END => Record::End {
                why: byte(r)?,
                incoming: get32(r)?,
            },
            K_SELF_CHECK => Record::SelfCheck {
                what: byte(r)?,
                peer: get32(r)?,
                piece: get32(r)?,
                secs: get32(r)?,
            },
            K_STUCK => Record::Stuck {
                peers_with: get32(r)?,
                unchoked_with: get32(r)?,
            },
            K_UNSTUCK => Record::Unstuck {
                waited_s: get32(r)?,
            },
            k => return Err(bad(&format!("unknown record kind {k}"))),
        };
        Ok((dt, rec))
    }
}

/// What the recording is of, before the records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// Membrane's version.
    pub app_version: String,
    /// `OS_*`.
    pub os: u8,
    pub piece_len: u32,
    pub pieces: u32,
    /// `FLAG_*`.
    pub flags: u32,
    /// Pieces we had when the recording started.
    pub have: u32,
    /// Pieces we want (files picked), had or not.
    pub wanted: u32,
}

impl Header {
    pub fn write(&self, w: &mut impl Write) -> io::Result<()> {
        let mut out = Vec::with_capacity(32);
        out.extend_from_slice(MAGIC);
        out.push(VERSION);
        put(&mut out, self.app_version.len() as u64);
        out.extend_from_slice(self.app_version.as_bytes());
        out.push(self.os);
        for v in [
            self.piece_len,
            self.pieces,
            self.flags,
            self.have,
            self.wanted,
        ] {
            put(&mut out, u64::from(v));
        }
        w.write_all(&out)
    }

    pub fn read(r: &mut impl Read) -> io::Result<Self> {
        let mut magic = [0u8; 5];
        r.read_exact(&mut magic)?;
        if &magic[..4] != MAGIC {
            return Err(bad("not a Membrane swarm recording"));
        }
        if !(VERSION_OLDEST..=VERSION).contains(&magic[4]) {
            return Err(bad(&format!("recording format {} not known", magic[4])));
        }
        let n = read_varint(r)?;
        if n > 64 {
            return Err(bad("version text too long"));
        }
        let mut v = vec![0u8; n as usize];
        r.read_exact(&mut v)?;
        let mut os = [0u8];
        r.read_exact(&mut os)?;
        let mut f = [0u32; 5];
        for x in &mut f {
            *x = u32::try_from(read_varint(r)?).map_err(|_| bad("header number too large"))?;
        }
        Ok(Header {
            app_version: String::from_utf8_lossy(&v).into_owned(),
            os: os[0],
            piece_len: f[0],
            pieces: f[1],
            flags: f[2],
            have: f[3],
            wanted: f[4],
        })
    }
}

/// A speed (bytes a second) as one byte: 0 under 512 B/s, else steps of about 6.8 %
/// from 1 KiB/s (1) to 16 GiB/s (255).
pub fn speed_byte(bps: f64) -> u8 {
    // NaN too.
    if bps.is_nan() || bps < 512.0 {
        return 0;
    }
    let step = (bps / 1024.0).ln() / SPEED_STEP_LN;
    (step.round() + 1.0).clamp(1.0, 255.0) as u8
}

/// The speed a [`speed_byte`] stands for, in bytes a second.
pub fn speed_of(b: u8) -> f64 {
    if b == 0 {
        0.0
    } else {
        1024.0 * (SPEED_STEP_LN * f64::from(b - 1)).exp()
    }
}

/// ln of the step between speed bytes: 254 steps span 2^24 (1 KiB/s to 16 GiB/s).
const SPEED_STEP_LN: f64 = 24.0 * std::f64::consts::LN_2 / 254.0;

/// LEB128.
pub fn put(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn varint_len(mut v: u64) -> usize {
    let mut n = 1;
    while v >= 0x80 {
        v >>= 7;
        n += 1;
    }
    n
}

fn get(r: &mut &[u8]) -> io::Result<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let b = byte(r)?;
        v |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Ok(v);
        }
    }
    Err(bad("number too long"))
}

fn get32(r: &mut &[u8]) -> io::Result<u32> {
    u32::try_from(get(r)?).map_err(|_| bad("number too large"))
}

fn read_varint(r: &mut impl Read) -> io::Result<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let mut b = [0u8];
        r.read_exact(&mut b)?;
        v |= u64::from(b[0] & 0x7f) << shift;
        if b[0] & 0x80 == 0 {
            return Ok(v);
        }
    }
    Err(bad("number too long"))
}

fn byte(r: &mut &[u8]) -> io::Result<u8> {
    let (&b, rest) = r.split_first().ok_or_else(|| bad("record cut short"))?;
    *r = rest;
    Ok(b)
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_owned())
}

/// Reads a whole recording: the header and every record with its time from the start
/// in milliseconds. A recording cut short (Membrane was killed) yields what was written
/// before; `complete` says whether it ended properly.
pub struct Recording {
    pub header: Header,
    pub records: Vec<(u64, Record)>,
    pub complete: bool,
}

/// Reads a recording from `r`, decompressing it with `decode` (the zstd stream reader;
/// passed in so this file needs nothing but `std`). `decode` should return what it
/// could read even if the stream is cut short, and whether it was.
pub fn read_recording(
    r: &mut impl Read,
    decode: impl FnOnce(&mut dyn Read) -> (Vec<u8>, bool),
) -> io::Result<Recording> {
    let header = Header::read(r)?;
    let (body, mut complete) = decode(r);
    let mut s = body.as_slice();
    let mut records = Vec::new();
    let mut at = 0u64;
    while !s.is_empty() {
        match Record::read(&mut s, header.pieces) {
            Ok((dt, rec)) => {
                at += dt;
                records.push((at, rec));
            }
            Err(_) if !complete => {
                // The last record was cut in half where the file ends.
                break;
            }
            Err(e) => return Err(e),
        }
    }
    if !matches!(records.last(), Some((_, Record::End { .. }))) {
        complete = false;
    }
    Ok(Recording {
        header,
        records,
        complete,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_read_back() {
        let recs = vec![
            Record::PeerJoin {
                peer: 1,
                source: 2,
                flags: PEER_FAST | PEER_EXTENDED,
            },
            Record::PeerReqq { peer: 1, max: 250 },
            Record::PeerClient {
                peer: 1,
                name: "Starfall µ 1.2".to_owned(),
            },
            Record::PeerPieces {
                peer: 1,
                set: PieceSet::Have(vec![0, 5, 6, 900]),
            },
            Record::PeerPieces {
                peer: 2,
                set: PieceSet::Bits(vec![0xff; 125]),
            },
            Record::Haves {
                peer: 1,
                pieces: vec![7, 8, 20],
            },
            Record::Flag {
                peer: 1,
                flag: Flag::WeUnchoke,
            },
            Record::Speed {
                peer: 300,
                busy: true,
                down: Some(140),
                up: None,
            },
            Record::Rtt {
                peer: 1,
                min_ms: 40,
                median_ms: 380,
            },
            Record::PeerLeft {
                peer: 1,
                why: LEFT_TIMEOUT,
                lived_ms: 123_456,
            },
            Record::Tracker {
                tracker: 0,
                seeds: 1200,
                leechers: 30,
                peers: 50,
                interval_s: 1800,
            },
            Record::Lean,
            Record::SelfCheck {
                what: CHECK_PEER_IDLE,
                peer: 7,
                piece: 1051,
                secs: 30,
            },
            Record::Stuck {
                peers_with: 12,
                unchoked_with: 3,
            },
            Record::Unstuck { waited_s: 95 },
            Record::End {
                why: END_SEEDED,
                incoming: 0,
            },
        ];
        let mut out = Vec::new();
        for (i, r) in recs.iter().enumerate() {
            r.write(i as u64 * 300, &mut out);
        }
        let mut s = out.as_slice();
        for (i, r) in recs.iter().enumerate() {
            let (dt, back) = Record::read(&mut s, 1000).unwrap();
            assert_eq!(dt, i as u64 * 300);
            assert_eq!(&back, r);
        }
        assert!(s.is_empty());
    }

    #[test]
    fn piece_sets_take_the_smallest_form() {
        let n = 1000;
        assert_eq!(PieceSet::from_bits((0..n).map(|_| true), n), PieceSet::All);
        assert_eq!(
            PieceSet::from_bits((0..n).map(|_| false), n),
            PieceSet::None
        );
        // A short bitfield lacks the rest.
        assert_eq!(PieceSet::from_bits(std::iter::empty(), n), PieceSet::None);
        assert_eq!(
            PieceSet::from_bits((0..n).map(|i| i == 3 || i == 500), n),
            PieceSet::Have(vec![3, 500])
        );
        assert_eq!(
            PieceSet::from_bits((0..n).map(|i| i != 999), n),
            PieceSet::Lack(vec![999])
        );
        let half = PieceSet::from_bits((0..n).map(|i| i % 2 == 0), n);
        assert!(matches!(half, PieceSet::Bits(_)));
        assert_eq!(half.count(n), 500);
    }

    #[test]
    fn speeds_keep_within_a_step() {
        for bps in [1024.0, 50_000.0, 2_000_000.0, 125_000_000.0, 10e9] {
            let back = speed_of(speed_byte(bps));
            assert!((back / bps - 1.0).abs() < 0.035, "{bps} -> {back}");
        }
        assert_eq!(speed_byte(0.0), 0);
        assert_eq!(speed_byte(100.0), 0);
        assert_eq!(speed_byte(1e12), 255);
    }

    #[test]
    fn header_reads_back() {
        let h = Header {
            app_version: "0.1.2".into(),
            os: OS_LINUX,
            piece_len: 262_144,
            pieces: 3034,
            flags: FLAG_MAGNET | FLAG_DHT,
            have: 0,
            wanted: 3034,
        };
        let mut out = Vec::new();
        h.write(&mut out).unwrap();
        assert_eq!(Header::read(&mut out.as_slice()).unwrap(), h);
    }
}
