//! uTP packets (BEP 29): a 20-byte header, optional extensions, then the payload.
//!
//! ```text
//! 0       4       8               16              24              32
//! +-------+-------+---------------+---------------+---------------+
//! | type  | ver   | extension     | connection_id                 |
//! +-------+-------+---------------+---------------+---------------+
//! | timestamp_microseconds                                        |
//! +---------------+---------------+---------------+---------------+
//! | timestamp_difference_microseconds                             |
//! +---------------+---------------+---------------+---------------+
//! | wnd_size                                                      |
//! +---------------+---------------+---------------+---------------+
//! | seq_nr                        | ack_nr                        |
//! +---------------+---------------+---------------+---------------+
//! ```
//!
//! The only extension in use is the selective ack (1): a bitmask of the packets after
//! `ack_nr + 1` that arrived.

pub const HEADER: usize = 20;
const VERSION: u8 = 1;
const EXT_SACK: u8 = 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Data = 0,
    Fin = 1,
    State = 2,
    Reset = 3,
    Syn = 4,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Header {
    pub conn_id: u16,
    pub ts: u32,
    pub ts_diff: u32,
    pub wnd: u32,
    pub seq: u16,
    pub ack: u16,
}

#[derive(Debug)]
pub struct Packet<'a> {
    pub kind: Kind,
    pub h: Header,
    /// The selective ack bitmask: bit `i` (byte `i / 8`, lowest bit first) is `ack + 2 + i`.
    pub sack: Option<&'a [u8]>,
    pub payload: &'a [u8],
}

/// Whether the first byte could start a uTP packet: DHT messages start with `d`.
pub fn looks_like_utp(b: &[u8]) -> bool {
    b.len() >= HEADER && b[0] & 0x0f == VERSION && b[0] >> 4 <= 4
}

pub fn parse(b: &[u8]) -> Option<Packet<'_>> {
    if !looks_like_utp(b) {
        return None;
    }
    let kind = match b[0] >> 4 {
        0 => Kind::Data,
        1 => Kind::Fin,
        2 => Kind::State,
        3 => Kind::Reset,
        _ => Kind::Syn,
    };
    let u16_at = |i: usize| u16::from_be_bytes([b[i], b[i + 1]]);
    let u32_at = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let h = Header {
        conn_id: u16_at(2),
        ts: u32_at(4),
        ts_diff: u32_at(8),
        wnd: u32_at(12),
        seq: u16_at(16),
        ack: u16_at(18),
    };
    let mut next = b[1];
    let mut at = HEADER;
    let mut sack = None;
    while next != 0 {
        let (&ty, &len) = (b.get(at)?, b.get(at + 1)?);
        let data = b.get(at + 2..at + 2 + usize::from(len))?;
        if next == EXT_SACK {
            sack = Some(data);
        }
        next = ty;
        at += 2 + usize::from(len);
    }
    Some(Packet {
        kind,
        h,
        sack,
        payload: &b[at..],
    })
}

pub fn write(out: &mut Vec<u8>, kind: Kind, h: &Header, sack: Option<&[u8]>, payload: &[u8]) {
    out.clear();
    out.push(((kind as u8) << 4) | VERSION);
    out.push(if sack.is_some() { EXT_SACK } else { 0 });
    out.extend_from_slice(&h.conn_id.to_be_bytes());
    out.extend_from_slice(&h.ts.to_be_bytes());
    out.extend_from_slice(&h.ts_diff.to_be_bytes());
    out.extend_from_slice(&h.wnd.to_be_bytes());
    out.extend_from_slice(&h.seq.to_be_bytes());
    out.extend_from_slice(&h.ack.to_be_bytes());
    if let Some(s) = sack {
        out.push(0);
        out.push(s.len() as u8);
        out.extend_from_slice(s);
    }
    out.extend_from_slice(payload);
}

/// `a` comes before `b` in sequence space (which wraps at 2^16).
pub fn before(a: u16, b: u16) -> bool {
    (a.wrapping_sub(b) as i16) < 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_with_sack() {
        let h = Header {
            conn_id: 7,
            ts: 1,
            ts_diff: 2,
            wnd: 3,
            seq: 4,
            ack: 5,
        };
        let mut b = Vec::new();
        write(&mut b, Kind::State, &h, Some(&[0b101, 0, 0, 0]), b"hi");
        let p = parse(&b).unwrap();
        assert_eq!(p.kind, Kind::State);
        assert_eq!(p.h, h);
        assert_eq!(p.sack, Some(&[0b101u8, 0, 0, 0][..]));
        assert_eq!(p.payload, b"hi");
    }

    #[test]
    fn dht_messages_are_not_utp() {
        assert!(!looks_like_utp(
            b"d1:ad2:id20:aaaaaaaaaaaaaaaaaaaae1:q4:ping1:t2:aa1:y1:qe"
        ));
    }

    #[test]
    fn sequence_numbers_wrap() {
        assert!(before(65535, 0));
        assert!(before(1, 2));
        assert!(!before(2, 1));
        assert!(!before(0, 65535));
    }
}
