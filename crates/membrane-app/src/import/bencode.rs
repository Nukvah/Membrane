//! Just enough bencode to read other apps' resume files (and to write test fixtures).

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Bytes(Vec<u8>),
    List(Vec<Value>),
    Dict(BTreeMap<Vec<u8>, Value>),
}

/// Reads one value; trailing bytes are ignored. `None` for anything malformed.
pub fn decode(b: &[u8]) -> Option<Value> {
    let mut pos = 0;
    value(b, &mut pos, 0)
}

fn value(b: &[u8], pos: &mut usize, depth: u32) -> Option<Value> {
    if depth > 64 {
        return None;
    }
    match *b.get(*pos)? {
        b'i' => {
            let end = *pos + 1 + b[*pos + 1..].iter().position(|&c| c == b'e')?;
            let n = std::str::from_utf8(&b[*pos + 1..end]).ok()?.parse().ok()?;
            *pos = end + 1;
            Some(Value::Int(n))
        }
        b'l' => {
            *pos += 1;
            let mut list = Vec::new();
            while *b.get(*pos)? != b'e' {
                list.push(value(b, pos, depth + 1)?);
            }
            *pos += 1;
            Some(Value::List(list))
        }
        b'd' => {
            *pos += 1;
            let mut dict = BTreeMap::new();
            while *b.get(*pos)? != b'e' {
                let Value::Bytes(k) = value(b, pos, depth + 1)? else {
                    return None;
                };
                let v = value(b, pos, depth + 1)?;
                dict.insert(k, v);
            }
            *pos += 1;
            Some(Value::Dict(dict))
        }
        b'0'..=b'9' => {
            let colon = *pos + b[*pos..].iter().position(|&c| c == b':')?;
            let len: usize = std::str::from_utf8(&b[*pos..colon]).ok()?.parse().ok()?;
            let start = colon + 1;
            let end = start.checked_add(len)?;
            let bytes = b.get(start..end)?.to_vec();
            *pos = end;
            Some(Value::Bytes(bytes))
        }
        _ => None,
    }
}

impl Value {
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Dict(d) => d.get(key.as_bytes()),
            _ => None,
        }
    }

    pub fn int(&self) -> Option<i64> {
        match self {
            Value::Int(n) => Some(*n),
            // Some apps keep numbers as text ("2.000000").
            Value::Bytes(b) => std::str::from_utf8(b)
                .ok()?
                .trim()
                .parse::<f64>()
                .ok()
                .map(|f| f as i64),
            _ => None,
        }
    }

    pub fn float(&self) -> Option<f64> {
        match self {
            Value::Int(n) => Some(*n as f64),
            Value::Bytes(b) => std::str::from_utf8(b).ok()?.trim().parse().ok(),
            _ => None,
        }
    }

    pub fn bytes(&self) -> Option<&[u8]> {
        match self {
            Value::Bytes(b) => Some(b),
            _ => None,
        }
    }

    /// Text, with bytes that aren't UTF-8 replaced.
    pub fn text(&self) -> Option<String> {
        self.bytes()
            .map(|b| String::from_utf8_lossy(b).into_owned())
    }

    pub fn list(&self) -> &[Value] {
        match self {
            Value::List(l) => l,
            _ => &[],
        }
    }

    /// A key's value as text, empty text counting as none.
    pub fn str_of(&self, key: &str) -> Option<String> {
        self.get(key)
            .and_then(Value::text)
            .filter(|s| !s.is_empty())
    }

    pub fn int_of(&self, key: &str) -> Option<i64> {
        self.get(key).and_then(Value::int)
    }
}

#[cfg(test)]
pub fn encode(v: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    fn go(v: &Value, out: &mut Vec<u8>) {
        match v {
            Value::Int(n) => out.extend(format!("i{n}e").bytes()),
            Value::Bytes(b) => {
                out.extend(format!("{}:", b.len()).bytes());
                out.extend(b);
            }
            Value::List(l) => {
                out.push(b'l');
                l.iter().for_each(|v| go(v, out));
                out.push(b'e');
            }
            Value::Dict(d) => {
                out.push(b'd');
                for (k, v) in d {
                    go(&Value::Bytes(k.clone()), out);
                    go(v, out);
                }
                out.push(b'e');
            }
        }
    }
    go(v, &mut out);
    out
}

/// Builds a dict from `(key, value)` pairs, for test fixtures.
#[cfg(test)]
pub fn dict(pairs: Vec<(&str, Value)>) -> Value {
    Value::Dict(
        pairs
            .into_iter()
            .map(|(k, v)| (k.as_bytes().to_vec(), v))
            .collect(),
    )
}

#[cfg(test)]
pub fn s(t: &str) -> Value {
    Value::Bytes(t.as_bytes().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let v = dict(vec![
            ("a", Value::Int(-3)),
            ("b", Value::List(vec![s("x"), Value::Int(7)])),
            ("c", dict(vec![("d", s("Moonforge"))])),
        ]);
        assert_eq!(decode(&encode(&v)), Some(v));
    }

    #[test]
    fn broken_input_is_none() {
        assert_eq!(decode(b"d3:abc"), None);
        assert_eq!(decode(b"5:ab"), None);
        assert_eq!(decode(b"i12"), None);
        assert_eq!(decode(b"x"), None);
    }
}
