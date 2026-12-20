//! Bencode (BEP 3), the encoding of .torrent files, tracker replies and the extended peer
//! messages.
//!
//! Reading borrows: strings in a [`Value`] point into the input, so a message read from a
//! connection's buffer is never copied. Writing goes through [`Encoder`], which writes keys in
//! the order given: callers write them sorted, as the format asks.

use std::fmt;

/// Nesting deeper than this is refused, so a hostile peer can't exhaust the stack.
const MAX_DEPTH: u32 = 64;

#[derive(Clone, PartialEq, Eq)]
pub enum Value<'a> {
    Int(i64),
    Bytes(&'a [u8]),
    List(Vec<Value<'a>>),
    /// Keys in the order they came.
    Dict(Vec<(&'a [u8], Value<'a>)>),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    #[error("bencode ends early")]
    Eof,
    #[error("bencode: unexpected byte {0:#04x} at {1}")]
    Unexpected(u8, usize),
    #[error("bencode: bad number at {0}")]
    BadNumber(usize),
    #[error("bencode: nested too deep")]
    TooDeep,
    #[error("bencode: {0} bytes after the value")]
    Trailing(usize),
}

/// Reads one value from the start of `b`; returns it and how many bytes it took.
pub fn decode_prefix(b: &[u8]) -> Result<(Value<'_>, usize), DecodeError> {
    let mut pos = 0;
    let v = value(b, &mut pos, 0)?;
    Ok((v, pos))
}

/// Reads one value that must fill `b` exactly.
pub fn decode(b: &[u8]) -> Result<Value<'_>, DecodeError> {
    let (v, len) = decode_prefix(b)?;
    if len != b.len() {
        return Err(DecodeError::Trailing(b.len() - len));
    }
    Ok(v)
}

/// How many bytes the value at the start of `b` takes. Checks it like [`decode_prefix`]
/// does, without building it: a file list of 60,000 dicts costs nothing to step over.
pub fn skip_prefix(b: &[u8]) -> Result<usize, DecodeError> {
    let mut pos = 0;
    skip(b, &mut pos, 0)?;
    Ok(pos)
}

/// Calls `f` with each key of the dict at the start of `b` and its value exactly as
/// written, in order. Returns how many bytes the dict takes.
pub fn for_each_entry<'a, E: From<DecodeError>>(
    b: &'a [u8],
    mut f: impl FnMut(&'a [u8], &'a [u8]) -> Result<(), E>,
) -> Result<usize, E> {
    if byte(b, 0)? != b'd' {
        return Err(DecodeError::Unexpected(b[0], 0).into());
    }
    let mut pos = 1;
    while byte(b, pos)? != b'e' {
        let c = byte(b, pos)?;
        if !c.is_ascii_digit() {
            return Err(DecodeError::Unexpected(c, pos).into());
        }
        let k = bytes(b, &mut pos)?;
        let start = pos;
        skip(b, &mut pos, 1)?;
        f(k, &b[start..pos])?;
    }
    Ok(pos + 1)
}

/// Calls `f` with each item of the list at the start of `b`, exactly as written. Returns
/// how many bytes the list takes.
pub fn for_each_item<'a, E: From<DecodeError>>(
    b: &'a [u8],
    mut f: impl FnMut(&'a [u8]) -> Result<(), E>,
) -> Result<usize, E> {
    if byte(b, 0)? != b'l' {
        return Err(DecodeError::Unexpected(b[0], 0).into());
    }
    let mut pos = 1;
    while byte(b, pos)? != b'e' {
        let start = pos;
        skip(b, &mut pos, 1)?;
        f(&b[start..pos])?;
    }
    Ok(pos + 1)
}

fn skip(b: &[u8], pos: &mut usize, depth: u32) -> Result<(), DecodeError> {
    if depth > MAX_DEPTH {
        return Err(DecodeError::TooDeep);
    }
    match byte(b, *pos)? {
        b'i' => {
            *pos += 1;
            number(b, pos, b'e')?;
        }
        b'l' => {
            *pos += 1;
            while byte(b, *pos)? != b'e' {
                skip(b, pos, depth + 1)?;
            }
            *pos += 1;
        }
        b'd' => {
            *pos += 1;
            while byte(b, *pos)? != b'e' {
                let c = byte(b, *pos)?;
                if !c.is_ascii_digit() {
                    return Err(DecodeError::Unexpected(c, *pos));
                }
                bytes(b, pos)?;
                skip(b, pos, depth + 1)?;
            }
            *pos += 1;
        }
        b'0'..=b'9' => {
            bytes(b, pos)?;
        }
        c => return Err(DecodeError::Unexpected(c, *pos)),
    }
    Ok(())
}

fn byte(b: &[u8], pos: usize) -> Result<u8, DecodeError> {
    b.get(pos).copied().ok_or(DecodeError::Eof)
}

/// Digits up to `end`, with an optional minus sign; no leading zeros, no "-0".
fn number(b: &[u8], pos: &mut usize, end: u8) -> Result<i64, DecodeError> {
    let start = *pos;
    let stop = start
        + b[start..]
            .iter()
            .position(|&c| c == end)
            .ok_or(DecodeError::Eof)?;
    let digits = &b[start..stop];
    let (neg, abs) = match digits.split_first() {
        Some((b'-', rest)) => (true, rest),
        _ => (false, digits),
    };
    let ok = !abs.is_empty()
        && abs.iter().all(u8::is_ascii_digit)
        && (abs == b"0" || abs[0] != b'0')
        && !(neg && abs == b"0");
    if !ok {
        return Err(DecodeError::BadNumber(start));
    }
    let n = std::str::from_utf8(digits)
        .ok()
        .and_then(|s| s.parse::<i64>().ok())
        .ok_or(DecodeError::BadNumber(start))?;
    *pos = stop + 1;
    Ok(n)
}

fn bytes<'a>(b: &'a [u8], pos: &mut usize) -> Result<&'a [u8], DecodeError> {
    let at = *pos;
    let len = number(b, pos, b':')?;
    let len = usize::try_from(len).map_err(|_| DecodeError::BadNumber(at))?;
    let end = pos.checked_add(len).ok_or(DecodeError::BadNumber(at))?;
    let s = b.get(*pos..end).ok_or(DecodeError::Eof)?;
    *pos = end;
    Ok(s)
}

fn value<'a>(b: &'a [u8], pos: &mut usize, depth: u32) -> Result<Value<'a>, DecodeError> {
    if depth > MAX_DEPTH {
        return Err(DecodeError::TooDeep);
    }
    match byte(b, *pos)? {
        b'i' => {
            *pos += 1;
            Ok(Value::Int(number(b, pos, b'e')?))
        }
        b'l' => {
            *pos += 1;
            let mut list = Vec::new();
            while byte(b, *pos)? != b'e' {
                list.push(value(b, pos, depth + 1)?);
            }
            *pos += 1;
            Ok(Value::List(list))
        }
        b'd' => {
            *pos += 1;
            let mut dict = Vec::new();
            while byte(b, *pos)? != b'e' {
                let c = byte(b, *pos)?;
                if !c.is_ascii_digit() {
                    return Err(DecodeError::Unexpected(c, *pos));
                }
                let k = bytes(b, pos)?;
                dict.push((k, value(b, pos, depth + 1)?));
            }
            *pos += 1;
            Ok(Value::Dict(dict))
        }
        b'0'..=b'9' => Ok(Value::Bytes(bytes(b, pos)?)),
        c => Err(DecodeError::Unexpected(c, *pos)),
    }
}

impl<'a> Value<'a> {
    /// A dictionary's value for `key` (the first, if a peer sent it twice).
    pub fn get(&self, key: &str) -> Option<&Value<'a>> {
        match self {
            Value::Dict(d) => d.iter().find(|(k, _)| *k == key.as_bytes()).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn int(&self) -> Option<i64> {
        match self {
            Value::Int(n) => Some(*n),
            _ => None,
        }
    }

    pub fn bytes(&self) -> Option<&'a [u8]> {
        match self {
            Value::Bytes(b) => Some(b),
            _ => None,
        }
    }

    pub fn str(&self) -> Option<&'a str> {
        self.bytes().and_then(|b| std::str::from_utf8(b).ok())
    }

    pub fn list(&self) -> Option<&[Value<'a>]> {
        match self {
            Value::List(l) => Some(l),
            _ => None,
        }
    }

    pub fn dict(&self) -> Option<&[(&'a [u8], Value<'a>)]> {
        match self {
            Value::Dict(d) => Some(d),
            _ => None,
        }
    }

    /// `key`'s value as an integer that fits `T`.
    pub fn int_of<T: TryFrom<i64>>(&self, key: &str) -> Option<T> {
        self.get(key)?.int().and_then(|n| T::try_from(n).ok())
    }

    pub fn bytes_of(&self, key: &str) -> Option<&'a [u8]> {
        self.get(key)?.bytes()
    }
}

impl fmt::Debug for Value<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Int(n) => write!(f, "{n}"),
            Value::Bytes(b) => match std::str::from_utf8(b) {
                Ok(s) if s.chars().all(|c| !c.is_control()) => write!(f, "{s:?}"),
                _ => write!(f, "<{} bytes>", b.len()),
            },
            Value::List(l) => f.debug_list().entries(l).finish(),
            Value::Dict(d) => f
                .debug_map()
                .entries(d.iter().map(|(k, v)| (String::from_utf8_lossy(k), v)))
                .finish(),
        }
    }
}

/// Writes bencode into a byte buffer.
///
/// Dictionaries: [`Encoder::dict`], then `key` and a value for each entry in sorted key order,
/// then [`Encoder::end`].
pub trait Encoder {
    fn raw(&mut self, b: &[u8]) -> Result<(), EncodeError>;

    fn int(&mut self, n: i64) -> Result<(), EncodeError> {
        let mut buf = itoa(n);
        buf.insert(0, b'i');
        buf.push(b'e');
        self.raw(&buf)
    }

    fn bytes(&mut self, b: &[u8]) -> Result<(), EncodeError> {
        let mut len = itoa(b.len() as i64);
        len.push(b':');
        self.raw(&len)?;
        self.raw(b)
    }

    fn dict(&mut self) -> Result<(), EncodeError> {
        self.raw(b"d")
    }

    fn list(&mut self) -> Result<(), EncodeError> {
        self.raw(b"l")
    }

    fn end(&mut self) -> Result<(), EncodeError> {
        self.raw(b"e")
    }

    /// A dictionary key; the value follows.
    fn key(&mut self, k: &str) -> Result<(), EncodeError> {
        self.bytes(k.as_bytes())
    }

    fn value(&mut self, v: &Value<'_>) -> Result<(), EncodeError> {
        match v {
            Value::Int(n) => self.int(*n),
            Value::Bytes(b) => self.bytes(b),
            Value::List(l) => {
                self.list()?;
                l.iter().try_for_each(|v| self.value(v))?;
                self.end()
            }
            Value::Dict(d) => {
                let mut d: Vec<_> = d.iter().collect();
                d.sort_by(|a, b| a.0.cmp(b.0));
                self.dict()?;
                for (k, v) in d {
                    self.bytes(k)?;
                    self.value(v)?;
                }
                self.end()
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EncodeError {
    #[error("no room left in the buffer")]
    Full,
}

fn itoa(n: i64) -> Vec<u8> {
    n.to_string().into_bytes()
}

impl Encoder for Vec<u8> {
    fn raw(&mut self, b: &[u8]) -> Result<(), EncodeError> {
        self.extend_from_slice(b);
        Ok(())
    }
}

/// Writes into a fixed buffer, such as a connection's write buffer.
pub struct SliceEncoder<'a> {
    buf: &'a mut [u8],
    pub len: usize,
}

impl<'a> SliceEncoder<'a> {
    pub fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, len: 0 }
    }
}

impl Encoder for SliceEncoder<'_> {
    fn raw(&mut self, b: &[u8]) -> Result<(), EncodeError> {
        let end = self.len + b.len();
        self.buf
            .get_mut(self.len..end)
            .ok_or(EncodeError::Full)?
            .copy_from_slice(b);
        self.len = end;
        Ok(())
    }
}

pub fn encode(v: &Value<'_>) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = out.value(v);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_kind() {
        let v = decode(b"d3:agei-42e4:listl1:ai0ee4:name7:Mirellee").unwrap();
        assert_eq!(v.int_of::<i32>("age"), Some(-42));
        assert_eq!(v.get("name").and_then(Value::str), Some("Mirelle"));
        let list = v.get("list").and_then(Value::list).unwrap();
        assert_eq!(list, &[Value::Bytes(b"a"), Value::Int(0)]);
    }

    #[test]
    fn round_trips() {
        let src: &[u8] = b"d1:ai1e1:bl2:xye1:cd0:0:ee";
        assert_eq!(encode(&decode(src).unwrap()), src);
    }

    #[test]
    fn sorts_keys_when_writing() {
        let v = Value::Dict(vec![(b"z", Value::Int(1)), (b"a", Value::Int(2))]);
        assert_eq!(encode(&v), b"d1:ai2e1:zi1ee");
    }

    #[test]
    fn prefix_leaves_the_rest() {
        let (v, len) = decode_prefix(b"d1:xi5eeRAW").unwrap();
        assert_eq!(v.int_of::<u8>("x"), Some(5));
        assert_eq!(len, 8);
        assert_eq!(decode(b"i1eX"), Err(DecodeError::Trailing(1)));
    }

    #[test]
    fn refuses_bad_input() {
        for bad in [
            &b"i01e"[..],
            b"i-0e",
            b"ie",
            b"i1",
            b"5:abc",
            b"l",
            b"d1:a",
            b"di1ei2ee",
            b"x",
            b"99999999999999999999:a",
            b"-1:a",
        ] {
            assert!(decode(bad).is_err(), "{:?}", String::from_utf8_lossy(bad));
        }
        let deep = format!("{}{}", "l".repeat(100), "e".repeat(100));
        assert_eq!(decode(deep.as_bytes()), Err(DecodeError::TooDeep));
    }

    #[test]
    fn skipping_checks_what_decoding_checks() {
        for good in [
            &b"i-5e"[..],
            b"0:",
            b"le",
            b"de",
            b"d1:ald1:bi1eeee",
            b"l1:xi2ee",
        ] {
            assert_eq!(
                skip_prefix(good),
                Ok(good.len()),
                "{:?}",
                String::from_utf8_lossy(good)
            );
        }
        assert_eq!(skip_prefix(b"d1:xi5eeRAW"), Ok(8));
        for bad in [
            &b"i01e"[..],
            b"ie",
            b"5:abc",
            b"l",
            b"d1:a",
            b"di1ei2ee",
            b"x",
            b"-1:a",
        ] {
            assert!(
                skip_prefix(bad).is_err(),
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
        let deep = format!("{}{}", "l".repeat(100), "e".repeat(100));
        assert_eq!(skip_prefix(deep.as_bytes()), Err(DecodeError::TooDeep));
    }

    #[test]
    fn walks_a_dict_and_a_list_as_written() {
        let mut seen = Vec::new();
        let len = for_each_entry::<DecodeError>(b"d1:ai1e1:bl1:xe1:cdeeRAW", |k, v| {
            seen.push((k.to_vec(), v.to_vec()));
            Ok(())
        })
        .unwrap();
        assert_eq!(len, 21);
        assert_eq!(
            seen,
            [
                (b"a".to_vec(), b"i1e".to_vec()),
                (b"b".to_vec(), b"l1:xe".to_vec()),
                (b"c".to_vec(), b"de".to_vec()),
            ]
        );
        let mut items = Vec::new();
        let len = for_each_item::<DecodeError>(b"li1e1:xdeeZ", |v| {
            items.push(v.to_vec());
            Ok(())
        })
        .unwrap();
        assert_eq!(len, 10);
        assert_eq!(items, [b"i1e".to_vec(), b"1:x".to_vec(), b"de".to_vec()]);
        assert!(for_each_entry::<DecodeError>(b"le", |_, _| Ok(())).is_err());
        assert!(for_each_item::<DecodeError>(b"de", |_| Ok(())).is_err());
        assert!(for_each_entry::<DecodeError>(b"d1:ai1e", |_, _| Ok(())).is_err());
        assert!(for_each_entry::<DecodeError>(b"di1ei2ee", |_, _| Ok(())).is_err());
    }

    #[test]
    fn writes_into_a_slice() {
        let mut buf = [0u8; 8];
        let mut e = SliceEncoder::new(&mut buf);
        e.dict().unwrap();
        e.key("a").unwrap();
        e.int(7).unwrap();
        e.end().unwrap();
        let n = e.len;
        assert_eq!(&buf[..n], b"d1:ai7ee");
        let mut small = [0u8; 3];
        assert_eq!(
            SliceEncoder::new(&mut small).bytes(b"abc"),
            Err(EncodeError::Full)
        );
    }
}
