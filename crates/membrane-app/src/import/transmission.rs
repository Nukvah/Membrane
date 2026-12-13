//! Transmission's config folder: `resume/<x>.resume` (bencoded) with `torrents/<x>.torrent`
//! (or `<x>.magnet` for a magnet link without its file list). Newer versions write some
//! keys in snake_case ("done_date") where older ones used dashes ("done-date").

use std::path::{Path, PathBuf};

use membrane_core::TorrentSummary;

use super::bencode::Value;
use super::{Item, Scan, State, bencode, default_paths, finish, layout, parts};

/// Transmission's block size: its completion bitfield has one bit per 16 KiB.
const BLOCK: u64 = 16 * 1024;

pub fn scan(dir: &Path) -> Scan {
    let mut out = Scan::default();
    let Ok(entries) = std::fs::read_dir(dir.join("resume")) else {
        return out;
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "resume"))
        .collect();
    files.sort();
    for f in files {
        match read(dir, &f) {
            Some(item) => out.items.push(item),
            None => out.unreadable += 1,
        }
    }
    out
}

/// The first of the keys that is there (old dashed name, new snake_case name).
fn any<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|k| v.get(k))
}

fn read(dir: &Path, resume: &Path) -> Option<Item> {
    let r = bencode::decode(&std::fs::read(resume).ok()?)?;
    let stem = resume.file_stem()?.to_str()?.to_owned();
    let torrents = dir.join("torrents");
    let torrent = std::fs::read(torrents.join(format!("{stem}.torrent"))).ok();
    let summary = torrent
        .as_deref()
        .and_then(|b| membrane_core::torrent_summary(b).ok());
    let text = |keys: &[&str]| {
        any(&r, keys)
            .and_then(Value::text)
            .filter(|s| !s.is_empty())
    };
    let int = |keys: &[&str]| any(&r, keys).and_then(Value::int);
    let destination = PathBuf::from(text(&["destination"])?);
    let paused = int(&["paused"]) == Some(1);

    let speed = |keys: &[&str]| -> Option<u32> {
        let d = any(&r, keys)?;
        if any(d, &["use-speed-limit", "use_speed_limit"]).and_then(Value::int) != Some(1) {
            return None;
        }
        let bps = match any(d, &["speed-Bps", "speed_Bps"]).and_then(Value::int) {
            Some(b) => b,
            None => d.int_of("speed")? * 1000,
        };
        u32::try_from(bps).ok().filter(|&b| b > 0)
    };
    // Mode 1 is the torrent's own ratio; 0 follows the global one, 2 is unlimited.
    let ratio_limit = any(&r, &["ratio-limit", "seed_ratio_limit"]).and_then(|d| {
        let mode = any(d, &["ratio-mode", "ratio_mode"]).and_then(Value::int);
        let ratio = any(d, &["ratio-limit", "seed_ratio_limit"]).and_then(Value::float);
        (mode == Some(1))
            .then_some(ratio)
            .flatten()
            .filter(|r| *r > 0.0)
    });

    let mut item = Item {
        info_hash: String::new(),
        display_name: None,
        name: text(&["name"]).unwrap_or_else(|| stem.clone()),
        torrent: None,
        magnet: None,
        total_bytes: 0,
        single_file: None,
        save_dir: destination.clone(),
        root_folder: None,
        renamed: Default::default(),
        only_files: None,
        skipped_files: 0,
        files: 0,
        have: None,
        progress: 0.0,
        state: if paused {
            State::Paused
        } else {
            State::Downloading
        },
        labels: r
            .get("labels")
            .map(Value::list)
            .unwrap_or_default()
            .iter()
            .filter_map(Value::text)
            .collect(),
        down_limit: speed(&["speed-limit-down", "speed_limit_down"]),
        up_limit: speed(&["speed-limit-up", "speed_limit_up"]),
        ratio_limit,
        seeding_minutes: None,
        uploaded: int(&["uploaded"]).unwrap_or(0).max(0) as u64,
        added: int(&["added-date", "added_date"]).filter(|&t| t > 0),
        completed: int(&["done-date", "done_date"]).filter(|&t| t > 0),
        sequential: int(&["sequential_download", "sequential-download"]) == Some(1),
        missing: false,
    };

    let Some(t) = summary else {
        // A magnet link without its file list: Transmission keeps the link itself.
        let link = std::fs::read_to_string(torrents.join(format!("{stem}.magnet"))).ok()?;
        let link = link.trim().to_owned();
        let hash = link
            .split(['?', '&'])
            .find_map(|p| p.strip_prefix("xt=urn:btih:"))
            .filter(|h| h.len() == 40)?
            .to_ascii_lowercase();
        item.info_hash = hash;
        item.magnet = Some(link);
        return Some(item);
    };
    item.info_hash = t.info_hash.clone();
    item.name = t.name.clone();

    let have = completion(&r, &t);
    let dnd: Vec<i64> = r
        .get("dnd")
        .map(|d| d.list().iter().filter_map(Value::int).collect())
        .unwrap_or_default();
    let skipped: Vec<usize> = dnd
        .iter()
        .enumerate()
        .filter(|(_, v)| **v == 1)
        .map(|(i, _)| i)
        .collect();
    if !skipped.is_empty() {
        let skipped_set: std::collections::HashSet<usize> = skipped.iter().copied().collect();
        item.only_files = Some(
            (0..t.files.len())
                .filter(|i| !skipped_set.contains(i))
                .collect(),
        );
        item.skipped_files = skipped
            .iter()
            .filter(|&&i| t.files.get(i).is_some_and(|f| !f.padding))
            .count();
    }

    // File paths as Transmission keeps them, the torrent's own folder included.
    let mut actual = default_paths(&t);
    let saved: Vec<String> = r
        .get("files")
        .map(|f| {
            f.list()
                .iter()
                .map(|v| v.text().unwrap_or_default())
                .collect()
        })
        .unwrap_or_default();
    if saved.len() == actual.len() {
        for (slot, s) in actual.iter_mut().zip(&saved) {
            if !s.is_empty() {
                *slot = parts(s);
            }
        }
    } else if let Some(name) =
        text(&["name"]).filter(|n| *n != t.name && actual.iter().all(|p| p.len() > 1))
    {
        // Only the torrent's folder was renamed (older versions keep no file list).
        for p in &mut actual {
            p[0] = name.clone();
        }
    }

    // Unfinished torrents may still sit in the incomplete folder.
    let mut base = destination;
    if let Some(inc) = text(&["incomplete-dir", "incomplete_dir"]).map(PathBuf::from) {
        let first = actual
            .first()
            .map(|p| p.iter().collect::<PathBuf>())
            .unwrap_or_default();
        if !base.join(&first).exists() && inc.join(&first).exists() {
            base = inc;
        }
    }
    let (save_dir, root, renamed) = layout(&t, &base, &actual);
    item.save_dir = save_dir;
    item.root_folder = root;
    item.renamed = renamed;
    item.total_bytes = t.total_bytes;
    item.files = t.files.iter().filter(|f| !f.padding).count();
    item.single_file = (item.root_folder.is_none() && t.files.len() == 1).then(|| t.name.clone());
    item.have = Some(have);
    item.torrent = torrent;
    finish(&mut item, &t);
    item.state = match (paused, item.progress >= 1.0) {
        (true, true) => State::Completed,
        (true, false) => State::Paused,
        (false, true) => State::Seeding,
        (false, false) => State::Downloading,
    };
    Some(item)
}

/// Finished pieces from the resume file: `progress.blocks` (one bit per 16 KiB block,
/// "all" or "none"), older files' `progress.bitfield`, or `progress.have = "all"`.
fn completion(r: &Value, t: &TorrentSummary) -> Vec<u8> {
    let n = t.piece_count as usize;
    let mut have = vec![0u8; n.div_ceil(8)];
    let all = |have: &mut Vec<u8>| {
        for i in 0..n {
            have[i / 8] |= 0x80 >> (i % 8);
        }
    };
    let Some(prog) = r.get("progress") else {
        return have;
    };
    if prog.get("have").and_then(Value::bytes) == Some(b"all") {
        all(&mut have);
        return have;
    }
    let Some(blocks) = prog
        .get("blocks")
        .or_else(|| prog.get("bitfield"))
        .and_then(Value::bytes)
    else {
        return have;
    };
    match blocks {
        b"all" => all(&mut have),
        b"none" | b"" => {}
        raw => {
            let bit = |i: u64| {
                raw.get((i / 8) as usize)
                    .is_some_and(|b| b & (0x80 >> (i % 8)) != 0)
            };
            let plen = u64::from(t.piece_length.max(1));
            for p in 0..n as u64 {
                let (start, end) = (p * plen, ((p + 1) * plen).min(t.total_bytes));
                if end > start && (start / BLOCK..end.div_ceil(BLOCK)).all(bit) {
                    have[p as usize / 8] |= 0x80 >> (p % 8);
                }
            }
        }
    }
    have
}

#[cfg(test)]
mod tests {
    use super::super::bencode::{dict, encode, s};
    use super::super::{fixture, scratch};
    use super::*;

    #[test]
    fn reads_a_resume_file() {
        let tmp = scratch::tempdir();
        let media = tmp.join("media");
        std::fs::create_dir_all(media.join("Tidewater/talks")).unwrap();
        std::fs::create_dir_all(tmp.join("resume")).unwrap();
        std::fs::create_dir_all(tmp.join("torrents")).unwrap();
        // 4 pieces of 16 KiB = 4 blocks: first file pieces 0-1, second 2-3.
        let p = fixture::PIECE;
        let bytes = fixture::torrent(
            "Tidewater",
            &[(&["one.ogg"], 2 * p), (&["talks", "two.ogg"], 2 * p)],
        );
        let t = membrane_core::torrent_summary(&bytes).unwrap();
        std::fs::write(
            tmp.join(format!("torrents/{}.torrent", t.info_hash)),
            &bytes,
        )
        .unwrap();
        std::fs::write(media.join("Tidewater/one.ogg"), vec![0; 2 * p]).unwrap();
        let resume = dict(vec![
            ("destination", s(media.to_str().unwrap())),
            ("paused", Value::Int(0)),
            ("labels", Value::List(vec![s("talks")])),
            (
                "progress",
                dict(vec![("blocks", Value::Bytes(vec![0b1100_0000]))]),
            ),
            ("dnd", Value::List(vec![Value::Int(0), Value::Int(0)])),
            (
                "speed-limit-up",
                dict(vec![
                    ("speed-Bps", Value::Int(64_000)),
                    ("use-speed-limit", Value::Int(1)),
                ]),
            ),
            (
                "ratio-limit",
                dict(vec![
                    ("ratio-limit", s("2.000000")),
                    ("ratio-mode", Value::Int(1)),
                ]),
            ),
        ]);
        std::fs::write(
            tmp.join(format!("resume/{}.resume", t.info_hash)),
            encode(&resume),
        )
        .unwrap();

        let scan = scan(&tmp);
        let it = &scan.items[0];
        assert_eq!(it.info_hash, t.info_hash);
        assert_eq!(it.root_folder.as_deref(), Some("Tidewater"));
        assert_eq!(it.have.as_deref(), Some(&[0b1100_0000][..]));
        assert!((it.progress - 0.5).abs() < 0.01);
        assert_eq!(it.state, State::Downloading);
        assert!(!it.missing);
        assert_eq!(it.labels, ["talks"]);
        assert_eq!((it.up_limit, it.ratio_limit), (Some(64_000), Some(2.0)));
    }

    #[test]
    fn incomplete_folder_and_all_blocks() {
        let tmp = scratch::tempdir();
        let (dest, part) = (tmp.join("done"), tmp.join("part"));
        std::fs::create_dir_all(&part).unwrap();
        std::fs::create_dir_all(tmp.join("resume")).unwrap();
        std::fs::create_dir_all(tmp.join("torrents")).unwrap();
        let bytes = fixture::torrent("Kestrel.zip", &[(&["Kestrel.zip"], 3000)]);
        let t = membrane_core::torrent_summary(&bytes).unwrap();
        // Transmission 3 names: <name>.<16 hex>.
        let stem = format!("Kestrel.zip.{}", &t.info_hash[..16]);
        std::fs::write(tmp.join(format!("torrents/{stem}.torrent")), &bytes).unwrap();
        std::fs::write(part.join("Kestrel.zip"), vec![0; 3000]).unwrap();
        let resume = dict(vec![
            ("destination", s(dest.to_str().unwrap())),
            ("incomplete-dir", s(part.to_str().unwrap())),
            ("paused", Value::Int(1)),
            ("progress", dict(vec![("blocks", s("all"))])),
        ]);
        std::fs::write(tmp.join(format!("resume/{stem}.resume")), encode(&resume)).unwrap();
        let it = &scan(&tmp).items[0];
        assert_eq!(it.save_dir, part);
        assert_eq!(it.state, State::Completed);
        assert!(!it.missing);
    }
}
