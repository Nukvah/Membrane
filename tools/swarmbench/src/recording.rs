//! Swarm recordings made by Membrane with `--record-swarm`: `swarmbench dump FILE` prints
//! one as plain text, one line per record, so what it holds can be read before it is sent.

// The format lives in the engine; this tool builds the same file in rather than depending
// on the whole engine.
#[path = "../../../crates/membrane-engine/src/record/format.rs"]
#[allow(dead_code)]
pub mod format;

use std::{fmt::Write as _, io::Read, path::Path};

use anyhow::Context;
use format::{Record, Recording};

/// Reads a recording, even one cut short.
pub fn read(path: &Path) -> anyhow::Result<Recording> {
    let mut f = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let rec = format::read_recording(&mut f, |r| {
        let mut out = Vec::new();
        let ok = match zstd::stream::read::Decoder::new(r) {
            Ok(mut d) => d.read_to_end(&mut out).is_ok(),
            Err(_) => false,
        };
        (out, ok)
    })?;
    Ok(rec)
}

/// Prints the recording as text.
pub fn dump(path: &Path) -> anyhow::Result<()> {
    let rec = read(path)?;
    print(&to_text(&rec))
}

/// Prints `text`, quietly stopping if the reader went away.
pub fn print(text: &str) -> anyhow::Result<()> {
    let mut out = std::io::stdout().lock();
    match std::io::Write::write_all(&mut out, text.as_bytes()) {
        // Piped into `head`: fine.
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        r => Ok(r?),
    }
}

fn to_text(rec: &Recording) -> String {
    let h = &rec.header;
    let mut s = String::new();
    let os = match h.os {
        format::OS_WINDOWS => "Windows",
        format::OS_LINUX => "Linux",
        _ => "other",
    };
    let mut flags = Vec::new();
    for (bit, name) in [
        (format::FLAG_MAGNET, "from a magnet link"),
        (format::FLAG_LISTENING, "listening"),
        (format::FLAG_DHT, "DHT"),
        (format::FLAG_PEX, "peer exchange"),
        (format::FLAG_LSD, "local discovery"),
        (format::FLAG_SEQUENTIAL, "sequential"),
    ] {
        if h.flags & bit != 0 {
            flags.push(name);
        }
    }
    let _ = writeln!(
        s,
        "# Membrane {} on {os}: {} pieces of {} KiB, {} had at the start, {} wanted; {}",
        h.app_version,
        h.pieces,
        h.piece_len / 1024,
        h.have,
        h.wanted,
        flags.join(", ")
    );
    for (at, r) in &rec.records {
        let _ = writeln!(s, "{:>10.3}  {}", *at as f64 / 1000.0, line(r, h.pieces));
    }
    if !rec.complete {
        let _ = writeln!(
            s,
            "# cut short: Membrane stopped before the recording ended"
        );
    }
    s
}

fn name(list: &[&'static str], i: u8) -> &'static str {
    list.get(usize::from(i)).copied().unwrap_or("?")
}

fn speed(b: u8) -> String {
    let bps = format::speed_of(b);
    if bps >= 1024.0 * 1024.0 {
        format!("{:.2} MiB/s", bps / 1024.0 / 1024.0)
    } else {
        format!("{:.0} KiB/s", bps / 1024.0)
    }
}

fn line(r: &Record, pieces: u32) -> String {
    match r {
        Record::PeerJoin {
            peer,
            source,
            flags,
        } => {
            let mut what = vec![name(&format::SOURCES, *source)];
            what.push(if flags & format::PEER_UTP != 0 {
                "uTP"
            } else {
                "TCP"
            });
            what.push(if flags & format::PEER_IPV6 != 0 {
                "IPv6"
            } else {
                "IPv4"
            });
            for (bit, n) in [
                (format::PEER_INCOMING, "came to us"),
                (format::PEER_FAST, "fast"),
                (format::PEER_EXTENDED, "extensions"),
                (format::PEER_DHT, "dht"),
            ] {
                if flags & bit != 0 {
                    what.push(n);
                }
            }
            format!("peer {peer} joins: {}", what.join(", "))
        }
        Record::PeerReqq { peer, max } => format!("peer {peer} takes {max} requests"),
        Record::PeerPieces { peer, set } => {
            let form = match set {
                format::PieceSet::None => "nothing".to_owned(),
                format::PieceSet::All => "everything (seed)".to_owned(),
                other => format!("{} of {pieces} pieces", other.count(pieces)),
            };
            format!("peer {peer} has {form}")
        }
        Record::Haves { peer, pieces } => {
            let list: Vec<String> = pieces.iter().take(12).map(u32::to_string).collect();
            let more = if pieces.len() > 12 { " …" } else { "" };
            format!(
                "peer {peer} got {} piece(s): {}{more}",
                pieces.len(),
                list.join(" ")
            )
        }
        Record::Flag { peer, flag } => format!("peer {peer}: {}", flag.name()),
        Record::Reject { peer } => format!("peer {peer} rejects a request"),
        Record::Stall { peer } => format!("peer {peer} stalls"),
        Record::StallEnd { peer, waited_ms } => {
            format!("peer {peer} sends again after {waited_ms} ms")
        }
        Record::BadData { peer, clear } => format!(
            "peer {peer} sent bad data{}",
            if *clear { "" } else { " (one of several)" }
        ),
        Record::PeerLeft {
            peer,
            why,
            lived_ms,
        } => format!(
            "peer {peer} leaves ({}) after {:.1} s",
            name(&format::LEFT, *why),
            f64::from(*lived_ms) / 1000.0
        ),
        Record::Speed {
            peer,
            busy,
            down,
            up,
        } => {
            let mut parts = Vec::new();
            if let Some(d) = down {
                parts.push(format!("down {}", speed(*d)));
            }
            if let Some(u) = up {
                parts.push(format!("up {}", speed(*u)));
            }
            parts.push(if *busy { "kept busy" } else { "not kept busy" }.into());
            format!("peer {peer} speed: {}", parts.join(", "))
        }
        Record::Rtt {
            peer,
            min_ms,
            median_ms,
        } => format!("peer {peer} round trip: lowest {min_ms} ms, median {median_ms} ms"),
        Record::DialFailed { why, count } => {
            format!("{count} dial(s) failed: {}", name(&format::DIAL, *why))
        }
        Record::Tracker {
            tracker,
            seeds,
            leechers,
            peers,
            interval_s,
        } => format!(
            "tracker {tracker}: {seeds} seeds, {leechers} leechers, gave {peers} peers, next in {interval_s} s"
        ),
        Record::PeersFound { source, count } => format!(
            "{count} new peer address(es) from {}",
            name(&format::SOURCES, *source)
        ),
        Record::PieceDone { piece } => format!("we finished piece {piece}"),
        Record::Limits {
            down,
            up,
            peers_torrent,
            peers_total,
        } => {
            let cap = |v: u32| {
                if v == 0 {
                    "none".to_owned()
                } else {
                    format!("{} KiB/s", v / 1024)
                }
            };
            format!(
                "our caps: down {}, up {}; peers {peers_torrent} per torrent, {peers_total} in all",
                cap(*down),
                cap(*up)
            )
        }
        Record::Finished => "we have every piece we want".into(),
        Record::Lean => "over 1 MB an hour: lean from here".into(),
        Record::End { why, incoming } => format!(
            "end ({}); peers from the internet that reached us: {incoming}",
            name(&format::END, *why)
        ),
    }
}
