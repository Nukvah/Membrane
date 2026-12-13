//! qBittorrent's BT_backup: `<hash>.fastresume` (bencoded libtorrent resume data with
//! qBittorrent's `qBt-*` keys) next to `<hash>.torrent`.

use std::path::{Path, PathBuf};

use super::{Item, Scan, State, bencode, default_paths, finish, layout, magnet, parts};

/// qBittorrent keeps its resume data in `torrents.db` (Advanced › Resume data storage).
pub fn uses_database(bt_backup: &Path) -> bool {
    let db = bt_backup
        .parent()
        .is_some_and(|p| p.join("torrents.db").is_file());
    db && !std::fs::read_dir(bt_backup).is_ok_and(|mut it| {
        it.any(|e| e.is_ok_and(|e| e.path().extension().is_some_and(|x| x == "fastresume")))
    })
}

pub fn scan(dir: &Path) -> Scan {
    let mut out = Scan::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "fastresume"))
        .collect();
    files.sort();
    for f in files {
        match read(&f) {
            Some(item) => out.items.push(item),
            None => out.unreadable += 1,
        }
    }
    out
}

fn read(fastresume: &Path) -> Option<Item> {
    let r = bencode::decode(&std::fs::read(fastresume).ok()?)?;
    let torrent = std::fs::read(fastresume.with_extension("torrent")).ok();
    let summary = torrent
        .as_deref()
        .and_then(|b| membrane_core::torrent_summary(b).ok());
    let hash = match &summary {
        Some(t) => t.info_hash.clone(),
        None => match r.get("info-hash").and_then(|v| v.bytes()) {
            Some(h) if h.len() == 20 => h.iter().map(|b| format!("{b:02x}")).collect(),
            _ => {
                let stem = fastresume.file_stem()?.to_str()?.to_ascii_lowercase();
                (stem.len() == 40 && stem.bytes().all(|b| b.is_ascii_hexdigit())).then_some(stem)?
            }
        },
    };
    let save = r.str_of("save_path").or_else(|| r.str_of("qBt-savePath"))?;
    let save_dir = PathBuf::from(save);
    let own_name = r.str_of("qBt-name");
    let name = summary
        .as_ref()
        .map(|t| t.name.clone())
        .or_else(|| r.str_of("name"))
        .or_else(|| own_name.clone())
        .unwrap_or_else(|| hash.clone());

    let stopped = (r.int_of("paused") == Some(1) && r.int_of("auto_managed") != Some(1))
        || r.int_of("qBt-stopped") == Some(1);
    let rate = |k: &str| {
        r.int_of(k)
            .filter(|&n| n > 0)
            .and_then(|n| u32::try_from(n).ok())
    };
    let mut labels: Vec<String> = r.str_of("qBt-category").into_iter().collect();
    labels.extend(
        r.get("qBt-tags")
            .map(|t| t.list())
            .unwrap_or_default()
            .iter()
            .filter_map(|t| t.text()),
    );
    let trackers: Vec<String> = r
        .get("trackers")
        .map(|t| t.list())
        .unwrap_or_default()
        .iter()
        .flat_map(|tier| tier.list().iter().filter_map(|t| t.text()))
        .collect();

    let mut item = Item {
        info_hash: hash.clone(),
        display_name: own_name.filter(|n| *n != name),
        name: name.clone(),
        torrent: None,
        magnet: None,
        total_bytes: 0,
        single_file: None,
        save_dir: save_dir.clone(),
        root_folder: None,
        renamed: Default::default(),
        only_files: None,
        skipped_files: 0,
        files: 0,
        have: None,
        progress: 0.0,
        state: State::Downloading,
        labels,
        down_limit: rate("download_rate_limit"),
        up_limit: rate("upload_rate_limit"),
        // Kept ×1000; -2 means "use the global limit", -1 "none".
        ratio_limit: r
            .int_of("qBt-ratioLimit")
            .filter(|&n| n >= 0)
            .map(|n| n as f64 / 1000.0),
        seeding_minutes: r
            .int_of("qBt-seedingTimeLimit")
            .filter(|&n| n >= 0)
            .map(|n| n as u64),
        uploaded: r.int_of("total_uploaded").unwrap_or(0).max(0) as u64,
        added: r.int_of("added_time").filter(|&t| t > 0),
        completed: r.int_of("completed_time").filter(|&t| t > 0),
        sequential: r.int_of("sequential_download") == Some(1),
        missing: false,
    };

    let Some(t) = summary else {
        // A magnet link still waiting for its file list.
        item.magnet = Some(magnet(&hash, &name, &trackers));
        item.state = if stopped {
            State::Paused
        } else {
            State::Downloading
        };
        return Some(item);
    };

    // libtorrent keeps one byte per piece; bit 0 is "have".
    let pieces = r.get("pieces").and_then(|p| p.bytes()).unwrap_or_default();
    let mut have = vec![0u8; (t.piece_count as usize).div_ceil(8)];
    if pieces.len() == t.piece_count as usize {
        for (i, b) in pieces.iter().enumerate() {
            if b & 1 != 0 {
                have[i / 8] |= 0x80 >> (i % 8);
            }
        }
    }
    let priorities: Vec<i64> = r
        .get("file_priority")
        .map(|p| p.list().iter().filter_map(|v| v.int()).collect())
        .unwrap_or_default();
    let skipped: Vec<usize> = priorities
        .iter()
        .enumerate()
        .filter(|(_, p)| **p == 0)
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
    let mapped: Vec<String> = r
        .get("mapped_files")
        .map(|m| {
            m.list()
                .iter()
                .map(|v| v.text().unwrap_or_default())
                .collect()
        })
        .unwrap_or_default();
    let mut actual = default_paths(&t);
    for (i, m) in mapped.iter().enumerate() {
        if !m.is_empty()
            && let Some(slot) = actual.get_mut(i)
        {
            *slot = parts(m);
        }
    }
    let (save_dir, root, renamed) = layout(&t, &save_dir, &actual);
    item.save_dir = save_dir;
    item.root_folder = root;
    item.renamed = renamed;
    item.total_bytes = t.total_bytes;
    item.files = t.files.iter().filter(|f| !f.padding).count();
    item.single_file = (item.root_folder.is_none() && t.files.len() == 1).then(|| t.name.clone());
    item.have = Some(have);
    item.torrent = torrent;
    finish(&mut item, &t);
    item.state = match (stopped, item.progress >= 1.0) {
        (true, true) => State::Completed,
        (true, false) => State::Paused,
        (false, true) => State::Seeding,
        (false, false) => State::Downloading,
    };
    Some(item)
}

#[cfg(test)]
mod tests {
    use super::super::bencode::{Value, dict, encode, s};
    use super::super::{fixture, scratch};
    use super::*;

    #[test]
    fn reads_a_fastresume() {
        let tmp = scratch::tempdir();
        let bt = tmp.join("BT_backup");
        let data = tmp.join("Datasets");
        std::fs::create_dir_all(data.join("Mirelle v3/sub")).unwrap();
        // 3 pieces: a.bin fills pieces 0-1, sub/b.bin piece 2.
        let bytes = fixture::torrent(
            "Mirelle",
            &[(&["a.bin"], 2 * fixture::PIECE), (&["sub", "b.bin"], 100)],
        );
        let t = membrane_core::torrent_summary(&bytes).unwrap();
        std::fs::create_dir_all(&bt).unwrap();
        std::fs::write(bt.join(format!("{}.torrent", t.info_hash)), &bytes).unwrap();
        std::fs::write(data.join("Mirelle v3/a.bin"), vec![0; 2 * fixture::PIECE]).unwrap();
        let resume = dict(vec![
            ("save_path", s(data.to_str().unwrap())),
            ("pieces", Value::Bytes(vec![1, 1, 0])),
            ("paused", Value::Int(1)),
            ("auto_managed", Value::Int(0)),
            (
                "mapped_files",
                Value::List(vec![s("Mirelle v3/a.bin"), s("Mirelle v3/sub/b.bin")]),
            ),
            ("qBt-category", s("Data")),
            ("qBt-tags", Value::List(vec![s("big")])),
            ("qBt-ratioLimit", Value::Int(2500)),
            ("qBt-seedingTimeLimit", Value::Int(-2)),
            ("download_rate_limit", Value::Int(-1)),
            ("upload_rate_limit", Value::Int(50_000)),
            ("total_uploaded", Value::Int(1234)),
        ]);
        std::fs::write(
            bt.join(format!("{}.fastresume", t.info_hash)),
            encode(&resume),
        )
        .unwrap();

        let scan = scan(&bt);
        assert_eq!(scan.unreadable, 0);
        let it = &scan.items[0];
        assert_eq!(it.info_hash, t.info_hash);
        assert_eq!(it.save_dir, data);
        assert_eq!(it.root_folder.as_deref(), Some("Mirelle v3"));
        assert!(it.renamed.is_empty());
        assert_eq!(it.have.as_deref(), Some(&[0b1100_0000][..]));
        assert!(
            it.progress
                > 0.99 * (2.0 * fixture::PIECE as f32) / (2.0 * fixture::PIECE as f32 + 100.0)
        );
        assert_eq!(it.state, State::Paused);
        assert!(!it.missing);
        assert_eq!(it.labels, ["Data", "big"]);
        assert_eq!((it.down_limit, it.up_limit), (None, Some(50_000)));
        assert_eq!((it.ratio_limit, it.seeding_minutes), (Some(2.5), None));
        assert_eq!(it.uploaded, 1234);
    }

    #[test]
    fn finished_file_not_on_disk_is_missing() {
        let tmp = scratch::tempdir();
        let bytes = fixture::torrent("Harbor.mkv", &[(&["Harbor.mkv"], 1000)]);
        let t = membrane_core::torrent_summary(&bytes).unwrap();
        std::fs::write(tmp.join(format!("{}.torrent", t.info_hash)), &bytes).unwrap();
        let resume = dict(vec![
            ("save_path", s("/nowhere/at/all")),
            ("pieces", Value::Bytes(vec![1])),
        ]);
        std::fs::write(
            tmp.join(format!("{}.fastresume", t.info_hash)),
            encode(&resume),
        )
        .unwrap();
        let it = &scan(&tmp).items[0];
        assert!(it.missing);
        assert_eq!(it.state, State::Seeding);
        assert_eq!(it.single_file.as_deref(), Some("Harbor.mkv"));
    }

    #[test]
    fn magnet_without_metadata() {
        let tmp = scratch::tempdir();
        let hash = "0123456789abcdef0123456789abcdef01234567";
        let resume = dict(vec![
            ("save_path", s("/srv")),
            ("qBt-name", s("Saltmarsh")),
            (
                "trackers",
                Value::List(vec![Value::List(vec![s("udp://t.invalid:1")])]),
            ),
        ]);
        std::fs::write(tmp.join(format!("{hash}.fastresume")), encode(&resume)).unwrap();
        let it = &scan(&tmp).items[0];
        assert_eq!(it.info_hash, hash);
        assert!(it.torrent.is_none());
        assert!(
            it.magnet
                .as_ref()
                .unwrap()
                .starts_with(&format!("magnet:?xt=urn:btih:{hash}&dn=Saltmarsh"))
        );
    }
}
