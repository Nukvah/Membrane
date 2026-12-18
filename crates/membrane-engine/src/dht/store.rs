//! The saved table: our id, port and the nodes we knew, so the next start begins from nodes
//! instead of the bootstrap routers.
//!
//! Our own format is `{"id": hex, "port": n, "nodes": [{"id": hex, "addr": "ip:port"}]}`.
//! The file librqbit-dht wrote before (same name, `dht.json`) reads too: its nodes are the
//! objects with an `"id"` and an `"addr"`, wherever they sit in its bucket tree.

use std::net::SocketAddr;
use std::path::Path;

use serde_json::{Value, json};

use crate::meta::Id20;

#[derive(Debug, Default, PartialEq)]
pub struct Saved {
    pub id: Option<Id20>,
    pub port: Option<u16>,
    pub nodes: Vec<(Id20, SocketAddr)>,
}

fn hex_id(v: Option<&Value>) -> Option<Id20> {
    let s = v?.as_str()?;
    let b = hex::decode(s).ok()?;
    Some(Id20(b.try_into().ok()?))
}

fn walk(v: &Value, out: &mut Vec<(Id20, SocketAddr)>) {
    match v {
        Value::Object(m) => {
            let id = hex_id(m.get("id"));
            let addr = m
                .get("addr")
                .and_then(Value::as_str)
                .and_then(|a| a.parse().ok());
            if let (Some(id), Some(addr)) = (id, addr) {
                out.push((id, addr));
                return;
            }
            m.values().for_each(|v| walk(v, out));
        }
        Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
        _ => {}
    }
}

pub fn parse(text: &str) -> Option<Saved> {
    let v: Value = serde_json::from_str(text).ok()?;
    let mut nodes = Vec::new();
    if v.get("nodes").is_some() {
        walk(&v["nodes"], &mut nodes);
        return Some(Saved {
            id: hex_id(v.get("id")),
            port: v
                .get("port")
                .and_then(Value::as_u64)
                .and_then(|p| p.try_into().ok()),
            nodes,
        });
    }
    // librqbit-dht's file: {"addr", "table": {"id", "buckets": ...}, "table_v6", ...}
    if let Some(t) = v.get("table") {
        walk(t, &mut nodes);
    }
    if let Some(t) = v.get("table_v6") {
        walk(t, &mut nodes);
    }
    Some(Saved {
        id: hex_id(v.get("table").and_then(|t| t.get("id"))),
        port: v
            .get("addr")
            .and_then(Value::as_str)
            .and_then(|a| a.parse::<SocketAddr>().ok())
            .map(|a| a.port()),
        nodes,
    })
}

pub fn load(path: &Path) -> Option<Saved> {
    parse(&std::fs::read_to_string(path).ok()?)
}

pub fn to_json(id: &Id20, port: u16, nodes: &[(Id20, SocketAddr)]) -> String {
    let nodes: Vec<Value> = nodes
        .iter()
        .map(|(id, addr)| json!({"id": id.as_string(), "addr": addr.to_string()}))
        .collect();
    json!({"id": id.as_string(), "port": port, "nodes": nodes}).to_string()
}

/// Writes through a temporary file, so a crash halfway leaves the old file whole.
pub fn save(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_what_it_writes() {
        let n = (Id20([7; 20]), "10.0.0.7:6881".parse().unwrap());
        let s = parse(&to_json(&Id20([1; 20]), 4242, &[n])).unwrap();
        assert_eq!(
            s,
            Saved {
                id: Some(Id20([1; 20])),
                port: Some(4242),
                nodes: vec![n]
            }
        );
    }

    #[test]
    fn reads_the_old_librqbit_file() {
        let a = "aa".repeat(20);
        let b = "bb".repeat(20);
        let old = format!(
            r#"{{"addr":"0.0.0.0:51413","table":{{"id":"{a}","size":1,"buckets":{{"data":[
            {{"start":"{a}","end":"{a}","data":{{"Leaf":{{"nodes":[
            {{"id":"{b}","addr":"10.0.0.9:6881","status":"good"}}]}}}}}}]}}}},
            "table_v6":null,"peer_store":null}}"#
        );
        let s = parse(&old).unwrap();
        assert_eq!(s.id, Some(Id20([0xaa; 20])));
        assert_eq!(s.port, Some(51413));
        assert_eq!(
            s.nodes,
            vec![(Id20([0xbb; 20]), "10.0.0.9:6881".parse().unwrap())]
        );
    }
}
