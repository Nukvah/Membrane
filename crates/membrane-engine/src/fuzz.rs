//! Broken input for everything that reads what strangers send: peers, uTP packets, DHT nodes
//! and trackers. The release build stops the whole app on a panic, so none of it may.
//!
//! Each [`TARGETS`] entry takes any bytes. The test below feeds them real messages with
//! random damage, quickly, on every test run; `fuzz/` runs the same targets under
//! cargo-fuzz, which looks for new paths for as long as it is let.

use std::io::IoSliceMut;
use std::net::SocketAddr;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use bytes::Bytes;

use crate::exchange::{metadata, pex};
use crate::meta::hashes::{HashRequest, LayersWanted, MAX_HASHES};
use crate::meta::{Magnet, PieceLayers, TorrentInfo, torrent_from_bytes};
use crate::net::{lsd, utp};
use crate::wire::msg::{ExtendedMessage, Handshake, Message, PeerExtendedMessageIds, UtMetadata};
use crate::{bencode, dht::krpc, tracker};

/// What a target does with its input, and its name.
pub type Target = (&'static str, fn(&[u8]));

pub const TARGETS: &[Target] = &[
    ("bencode", bencoded),
    ("peer_message", peer_message),
    ("handshake", handshake),
    ("hash_exchange", hash_exchange),
    ("utp", utp_packets),
    ("dht", dht_message),
    ("tracker", tracker_answer),
    ("lsd", local_discovery),
    ("magnet", magnet),
    ("torrent", torrent_file),
];

/// Runs one target by name.
pub fn run(name: &str, data: &[u8]) {
    let (_, f) = TARGETS
        .iter()
        .find(|(n, _)| *n == name)
        .expect("a target's name");
    f(data);
}

/// The first byte, which picks a variant, and the rest.
fn choice(data: &[u8]) -> (u8, &[u8]) {
    data.split_first().map_or((0, data), |(c, rest)| (*c, rest))
}

fn bencoded(data: &[u8]) {
    if let Ok(v) = bencode::decode(data) {
        let again = bencode::encode(&v);
        assert!(bencode::decode(&again).is_ok());
    }
    let _ = bencode::skip_prefix(data);
}

/// A message, in one piece or wrapped around the end of a ring buffer.
fn peer_message(data: &[u8]) {
    let (at, data) = choice(data);
    let (a, b) = data.split_at(usize::from(at).min(data.len()));
    let Ok((msg, len)) = Message::deserialize(a, b) else {
        return;
    };
    assert!(len <= data.len());
    let _ = format!("{msg:?}");
    let mut out = vec![0; 2 * data.len() + 1024];
    let _ = msg.serialize(&mut out, &PeerExtendedMessageIds::my);
    let from = SocketAddr::from(([203, 0, 113, 9], 6881));
    match msg {
        Message::Piece(p) => {
            let _ = (p.data(), p.len());
        }
        Message::Hashes(h) => {
            let _ = (h.to_vec(), h.len());
        }
        Message::Extended(ExtendedMessage::UtPex(m)) => {
            let _ = pex::peers_to_try(from, &m);
            m.dropped_peers().for_each(drop);
        }
        Message::Extended(ExtendedMessage::UtMetadata(UtMetadata::Data(d))) => {
            if let Ok(mut got) = metadata::Received::new(d.total_size()) {
                let check = metadata::InfoCheck::of(Default::default(), None);
                let _ = got.add(&d, &check);
            }
        }
        Message::Extended(ExtendedMessage::Handshake(h)) => {
            let _ = (h.ip_addr(), h.port(), h.peer_extended_messages());
        }
        _ => {}
    }
}

fn handshake(data: &[u8]) {
    if let Ok((h, len)) = Handshake::deserialize(data) {
        assert!(len <= data.len());
        let _ = (h.supports_extended(), h.supports_fast(), h.supports_v2());
        let _ = crate::meta::describe_peer_id(&h.peer_id);
    }
}

/// A v2 torrent, with its piece layers and without.
fn v2_torrents() -> &'static (TorrentInfo, TorrentInfo) {
    static T: OnceLock<(TorrentInfo, TorrentInfo)> = OnceLock::new();
    T.get_or_init(|| {
        let raw = Bytes::from_static(include_bytes!("meta/testdata/libtorrent-v2.torrent"));
        let read = || torrent_from_bytes(&raw).expect("a good torrent").info;
        let (with, without) = (read(), read());
        let layers = PieceLayers::from_torrent(&raw, &with).expect("its layers");
        with.attach_piece_layers(layers);
        (with, without)
    })
}

/// A peer asks for hashes, or answers when we ask: requests are made from the input, with
/// a real file's root so that they get past the first check.
fn hash_exchange(data: &[u8]) {
    let (with, without) = v2_torrents();
    let mut wanted = LayersWanted::of(without);
    let requests = wanted.requests();
    let (pick, data) = choice(data);
    let Some(real) = requests.get(usize::from(pick) % requests.len().max(1)) else {
        return;
    };
    if let Some((n, _)) = data.split_first_chunk::<16>() {
        let n = |i: usize| u32::from_be_bytes([n[i], n[i + 1], n[i + 2], n[i + 3]]);
        let q = HashRequest {
            root: real.root,
            base: n(0),
            index: n(4),
            count: n(8),
            proof_layers: n(12),
        };
        if let Some(answer) = with.answer_hashes(&q) {
            assert!(answer.len() <= 2 * MAX_HASHES as usize * 32);
        }
    }
    let _ = wanted.add(real, data);
    // Our own answer, damaged by the input.
    let mut answer = with.answer_hashes(real).unwrap_or_default();
    for (a, d) in answer.iter_mut().zip(data) {
        *a ^= d;
    }
    let _ = wanted.add(real, &answer);
}

/// Packets for one connection, each with its length in front: some as they came, some with
/// numbers near the ones the connection expects. Time passes and data is read in between.
fn utp_packets(mut data: &[u8]) {
    let start = Instant::now();
    let mut now = start;
    let mut out = Vec::new();
    let mut c = utp::conn::Conn::outgoing(100, utp::conn::DIAL_SYNS, now, &mut out);
    let _ = c.write(&[7; 3000], now, &mut out);
    let mut buf = [0; 1000];
    while let [how, len, rest @ ..] = data {
        let (raw, rest) = rest.split_at(usize::from(*len).min(rest.len()));
        data = rest;
        if let Some(mut p) = utp::packet::parse(raw) {
            if how & 1 != 0 {
                // Our own numbers, as an answer would have them.
                if let Some(ours) = out.last().and_then(|o| utp::packet::parse(o)) {
                    p.h.ack = ours.h.seq.wrapping_sub(p.h.ack % 8);
                    p.h.seq = ours.h.ack.wrapping_add(1 + p.h.seq % 8);
                }
            }
            c.on_packet(&p, now, &mut out);
        }
        now += Duration::from_millis(u64::from(how >> 4) * 100);
        match how >> 1 & 7 {
            0 => c.tick(now, &mut out),
            1 => drop(c.read(&mut [IoSliceMut::new(&mut buf)])),
            2 => drop(c.write(&[9; 5000], now, &mut out)),
            3 => c.send_ack(now, &mut out),
            4 => c.flush(now, &mut out),
            _ => {}
        }
        if out.len() > 64 {
            out.drain(..out.len() - 1);
        }
    }
}

fn dht_message(data: &[u8]) {
    let _ = krpc::parse(data);
}

fn tracker_answer(data: &[u8]) {
    let (how, data) = choice(data);
    tracker::read_any(how, data);
}

fn local_discovery(data: &[u8]) {
    let _ = lsd::Search::read(data);
}

fn magnet(data: &[u8]) {
    if let Ok(m) = Magnet::parse(&String::from_utf8_lossy(data)) {
        let _ = (m.get_select_only(), m.to_string());
    }
}

/// A file's path in the torrent's folder: nothing in it may lead out.
fn assert_inside(p: &std::path::Path) {
    let normal = |c| matches!(c, std::path::Component::Normal(_));
    assert!(
        p.components().next().is_some() && p.components().all(normal),
        "{p:?}"
    );
}

/// The metadata peers send for a magnet link, when its hash fits.
fn torrent_file(data: &[u8]) {
    let raw = Bytes::copy_from_slice(data);
    if let Ok(t) = torrent_from_bytes(&raw) {
        for f in t.info.iter_file_details() {
            assert_inside(&f.filename.to_pathbuf());
        }
        let _ = t.info.name();
        if let Ok(layers) = PieceLayers::from_torrent(&raw, &t.info) {
            t.info.attach_piece_layers(layers);
        }
        if LayersWanted::of(&t.info).bytes() < 1 << 20 {
            let _ = LayersWanted::of(&t.info).requests();
        }
    }
}

/// Good input for each target, to damage: random bytes alone rarely get past the first
/// check.
pub fn examples(name: &str) -> Vec<Vec<u8>> {
    let message = |id: u8, body: &[u8]| {
        let mut m = vec![0]; // not wrapped
        m.extend((body.len() as u32 + 1).to_be_bytes());
        m.push(id);
        m.extend(body);
        m
    };
    let with = |first: u8, rest: &[u8]| [&[first][..], rest].concat();
    match name {
        "bencode" => vec![b"d1:ad1:bi-42ee1:cl3:abc0:lee1:dd1:e1:fee".to_vec()],
        "peer_message" => vec![
            message(4, &[0, 0, 0, 3]),
            message(5, &[0xff; 9]),
            message(6, &[0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 64, 0]),
            message(7, &[1; 40]),
            message(20, b"\x00d1:md11:upload_onlyi3e11:ut_metadatai2e12:ut_holepunchi4e6:ut_pexi1ee13:metadata_sizei20000e1:pi6881e4:reqqi500e1:v8:Starfall6:yourip4:\x01\x02\x03\x04e"),
            message(20, b"\x01d5:added12:\x01\x02\x03\x04\x1a\xe1\x05\x06\x07\x08\x1a\xe17:added.f2:\x01\x026:added618:abcdefghijklmnop\x1a\xe17:dropped6:\x01\x02\x03\x04\x1a\xe1e"),
            message(20, b"\x02d8:msg_typei1e5:piecei0e10:total_sizei10eeabcdefghij"),
            message(20, b"\x02d8:msg_typei0e5:piecei3ee"),
            message(20, &[3, 0, 0, 0, 5]),
            message(20, &[4, 1, 0, 1, 2, 3, 4, 26, 225, 0, 0, 0, 0]),
            message(21, &[1; 48]),
            message(22, &[2; 48 + 64]),
            message(23, &[3; 48]),
        ],
        "handshake" => {
            let mut hs = b"\x13BitTorrent protocol".to_vec();
            hs.extend([0, 0, 0, 0, 0, 0x10, 0, 0x15]);
            hs.extend([0xaa; 20]);
            hs.extend(b"-MB0510-starfall0001");
            vec![hs]
        }
        "hash_exchange" => LayersWanted::of(&v2_torrents().1)
            .requests()
            .iter()
            .enumerate()
            .take(8)
            .map(|(i, q)| {
                let n = [q.base, q.index, q.count, q.proof_layers];
                let n: Vec<u8> = n.iter().flat_map(|n| n.to_be_bytes()).collect();
                with(i as u8, &n)
            })
            .collect(),
        "utp" => {
            use utp::packet::{Header, Kind, write};
            let packets: Vec<Vec<u8>> = [Kind::State, Kind::Data, Kind::Data, Kind::Fin]
                .into_iter()
                .enumerate()
                .map(|(i, kind)| {
                    let mut p = Vec::new();
                    let h = Header {
                        conn_id: 100,
                        ts: 1000 * i as u32,
                        ts_diff: 500,
                        wnd: 100_000,
                        seq: i as u16,
                        ack: 0,
                    };
                    let sack = (i == 2).then_some(&[1u8, 0, 0, 0][..]);
                    write(&mut p, kind, &h, sack, &vec![5; 50 * i]);
                    p
                })
                .collect();
            let one = |how: u8| {
                packets
                    .iter()
                    .flat_map(|p| [&[how, p.len() as u8][..], p].concat())
                    .collect::<Vec<u8>>()
            };
            vec![one(1), [one(0x13), one(0x25), one(0x07)].concat()]
        }
        "dht" => vec![
            b"d2:ip6:\x01\x02\x03\x04\x1a\xe11:rd2:id20:abcdefghij01234567895:nodes26:abcdefghij0123456789\x05\x06\x07\x08\x1a\xe15:token4:abcd6:valuesl6:\x05\x06\x07\x08\x1a\xe1ee1:t2:aa1:y1:re".to_vec(),
            b"d1:ad2:id20:abcdefghij01234567899:info_hash20:mnopqrstuvwxyz123456e1:q9:get_peers1:t2:aa1:y1:qe".to_vec(),
            b"d1:eli201e5:Errore1:t2:aa1:y1:ee".to_vec(),
        ],
        "tracker" => vec![
            with(0, b"d8:completei5e11:external ip4:\x01\x02\x03\x0410:incompletei3e8:intervali1800e5:peers12:\x01\x02\x03\x04\x1a\xe1\x05\x06\x07\x08\x1a\xe16:peers618:abcdefghijklmnop\x1a\xe1e"),
            with(0, b"d8:intervali1800e5:peersld2:ip9:127.0.0.14:porti6881eeee"),
            with(0, b"d14:failure reason8:Starfall8:retry in2:10e"),
            with(1, b"d5:filesd20:abcdefghij0123456789d8:completei5e10:downloadedi50e10:incompletei10eeee"),
            with(2, &[0, 0, 0, 1, 0, 0, 0, 9, 0, 0, 7, 8, 0, 0, 0, 1, 0, 0, 0, 2, 1, 2, 3, 4, 26, 225]),
            with(2, &[0, 0, 0, 0, 0, 0, 0, 9, 1, 2, 3, 4, 5, 6, 7, 8]),
            with(3, &[&[0, 0, 0, 1, 0, 0, 0, 9][..], &[3; 12 + 18]].concat()),
            with(2, b"\0\0\0\x03\0\0\0\x09no such torrent"),
        ],
        "lsd" => vec![b"BT-SEARCH * HTTP/1.1\r\nHost: 239.192.152.143:6771\r\nPort: 6881\r\nInfohash: 000102030405060708090a0b0c0d0e0f10111213\r\ncookie: abc\r\n\r\n\r\n".to_vec()],
        "magnet" => vec![
            b"magnet:?xt=urn:btih:000102030405060708090a0b0c0d0e0f10111213&dn=Star%20fall&tr=http%3A%2F%2Ftracker.example%2Fannounce&so=0,2-5&x.pe=1.2.3.4:5".to_vec(),
            b"magnet:?xt=urn:btmh:1220000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f".to_vec(),
        ],
        "torrent" => vec![
            include_bytes!("meta/testdata/libtorrent-hybrid.torrent").to_vec(),
            include_bytes!("meta/testdata/libtorrent-v2.torrent").to_vec(),
            include_bytes!("meta/testdata/libtorrent-v2single.torrent").to_vec(),
        ],
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{RngExt, SeedableRng, rngs::SmallRng};

    /// Numbers where arithmetic goes wrong.
    const EDGES: [u32; 8] = [
        0,
        1,
        0x7f,
        0xff,
        0x7fff_ffff,
        0x8000_0000,
        0xffff_fffe,
        u32::MAX,
    ];

    /// One to four random changes.
    fn damage(b: &mut Vec<u8>, rng: &mut SmallRng) {
        for _ in 0..rng.random_range(1..5) {
            let at = rng.random_range(0..=b.len());
            match rng.random_range(0..8) {
                0 => b.truncate(at),
                1 => b.insert(at, rng.random()),
                2 if at < b.len() => drop(b.remove(at)),
                3 if at + 4 <= b.len() => {
                    let n = EDGES[rng.random_range(0..EDGES.len())];
                    b[at..at + 4].copy_from_slice(&n.to_be_bytes());
                }
                // A digit: bencoded lengths and numbers.
                4 => {
                    let digits: Vec<usize> =
                        (0..b.len()).filter(|&i| b[i].is_ascii_digit()).collect();
                    if !digits.is_empty() {
                        let i = digits[rng.random_range(0..digits.len())];
                        b[i] = b'0' + rng.random_range(0..10);
                    }
                }
                // A long number.
                5 => {
                    let n = [
                        i64::MAX.to_string(),
                        i64::MIN.to_string(),
                        "4294967295".into(),
                    ];
                    let n = n[rng.random_range(0..n.len())].bytes();
                    let end = (at + rng.random_range(0..3)).min(b.len());
                    b.splice(at..end, n);
                }
                // A part twice.
                6 => {
                    let end = (at + rng.random_range(0..64)).min(b.len());
                    let part = b[at..end].to_vec();
                    b.splice(at..at, part);
                }
                _ if at < b.len() => b[at] = rng.random(),
                _ => {}
            }
        }
    }

    #[test]
    fn broken_input_stops_nothing() {
        // MEMBRANE_FUZZ_ROUNDS runs it for longer.
        let rounds = std::env::var("MEMBRANE_FUZZ_ROUNDS")
            .ok()
            .and_then(|r| r.parse().ok())
            .unwrap_or(2000);
        for (name, target) in TARGETS {
            let good = examples(name);
            assert!(!good.is_empty(), "{name} has no examples");
            for (i, g) in good.iter().enumerate() {
                target(g);
                for round in 0..rounds {
                    let mut rng = SmallRng::seed_from_u64((i as u64) << 32 | round);
                    let mut b = g.clone();
                    damage(&mut b, &mut rng);
                    let ok = std::panic::catch_unwind(|| target(&b)).is_ok();
                    assert!(
                        ok,
                        "{name}, example {i}, round {round}: {}",
                        b.escape_ascii()
                    );
                }
            }
        }
    }
}
