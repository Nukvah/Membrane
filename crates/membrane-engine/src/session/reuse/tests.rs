use super::*;
use crate::bencode::Encoder;
use crate::meta::Id20;

const KIB: u64 = 1024;
const MIB: u64 = 1024 * KIB;

/// An info dict with these files (in a folder), piece length and piece hashes, where
/// piece `i`'s hash is `hash(i)`.
fn info(
    name: &str,
    files: &[(&str, u64)],
    piece_length: u32,
    hash: impl Fn(u32) -> u8,
    similar: &[Id20],
    collections: &[&str],
) -> TorrentInfo {
    let total: u64 = files.iter().map(|f| f.1).sum();
    let pieces = total.div_ceil(piece_length as u64) as u32;
    let mut w = Vec::new();
    w.dict().unwrap();
    if !collections.is_empty() {
        w.key("collections").unwrap();
        w.list().unwrap();
        for c in collections {
            w.bytes(c.as_bytes()).unwrap();
        }
        w.end().unwrap();
    }
    w.key("files").unwrap();
    w.list().unwrap();
    for (path, len) in files {
        w.dict().unwrap();
        w.key("length").unwrap();
        w.int(*len as i64).unwrap();
        w.key("path").unwrap();
        w.list().unwrap();
        w.bytes(path.as_bytes()).unwrap();
        w.end().unwrap();
        w.end().unwrap();
    }
    w.end().unwrap();
    w.key("name").unwrap();
    w.bytes(name.as_bytes()).unwrap();
    w.key("piece length").unwrap();
    w.int(piece_length.into()).unwrap();
    w.key("pieces").unwrap();
    let mut h = Vec::new();
    for i in 0..pieces {
        h.extend([hash(i); 20]);
    }
    w.bytes(&h).unwrap();
    if !similar.is_empty() {
        w.key("similar").unwrap();
        w.list().unwrap();
        for s in similar {
            w.bytes(&s.0).unwrap();
        }
        w.end().unwrap();
    }
    w.end().unwrap();
    TorrentInfo::from_bytes(w.into()).unwrap()
}

fn file_infos(info: &TorrentInfo) -> Vec<FileInfo> {
    info.iter_file_details_ext()
        .map(|fd| FileInfo {
            relative_filename: fd.details.filename.to_pathbuf(),
            offset_in_torrent: fd.offset,
            piece_range: fd.pieces,
            len: fd.details.len,
            attrs: fd.details.attrs(),
        })
        .collect()
}

fn have<'a>(id: usize, info: &'a TorrentInfo, files: &'a [FileInfo], done: bool) -> Have<'a> {
    Have {
        id,
        info_hash: info.info_hash(),
        name: format!("Moonforge {id}"),
        info,
        files,
        collections: Vec::new(),
        folder: PathBuf::from("/old").join(id.to_string()),
        renamed: HashMap::new(),
        progress: files
            .iter()
            .map(|f| if done { f.len } else { f.len / 2 })
            .collect(),
    }
}

#[test]
fn same_pieces_is_exact() {
    // Old: Starfall.bin alone, pieces 0..2 hash 10, 11. New: a 16 KiB note first, then
    // the same file starting on a piece boundary (pieces 1..3).
    let old = info(
        "Old",
        &[("Starfall.bin", 32 * KIB)],
        16 * 1024,
        |i| 10 + i as u8,
        &[],
        &[],
    );
    let new = info(
        "New",
        &[("Note.txt", 16 * KIB), ("Renamed.bin", 32 * KIB)],
        16 * 1024,
        |i| if i == 0 { 1 } else { 9 + i as u8 },
        &[],
        &[],
    );
    let (of, nf) = (file_infos(&old), file_infos(&new));
    let found = find(&new, &nf, &[], &[have(4, &old, &of, true)]);
    assert_eq!(
        found,
        vec![ReuseFile {
            file: 1,
            from: 4,
            from_name: "Moonforge 4".into(),
            source: PathBuf::from("/old/4/Starfall.bin"),
            len: 32 * KIB,
            exact: true,
        }]
    );
}

#[test]
fn each_of_many_files_of_one_length_finds_its_own() {
    // The same pages in another order, among one that starts the same and ends otherwise.
    let pages = |order: &[u32]| -> TorrentInfo {
        let names: Vec<String> = order.iter().map(|n| format!("page {n}.png")).collect();
        let files: Vec<(&str, u64)> = names.iter().map(|n| (n.as_str(), 32 * KIB)).collect();
        let hash = |i: u32| match (order[i as usize / 2], i % 2) {
            // Page 9 has the first piece of page 0.
            (9, 0) => 0,
            (n, half) => (n * 2 + half) as u8,
        };
        info("Pages", &files, 16 * 1024, hash, &[], &[])
    };
    let (old, new) = (pages(&[9, 0, 1, 2, 3]), pages(&[3, 2, 1, 0]));
    let (of, nf) = (file_infos(&old), file_infos(&new));
    let found = find(&new, &nf, &[], &[have(4, &old, &of, true)]);
    let pairs: Vec<_> = (found.iter())
        .map(|r| {
            (
                r.file,
                r.exact,
                r.source.file_name().unwrap().to_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        pairs,
        [
            (0, true, "page 3.png"),
            (1, true, "page 2.png"),
            (2, true, "page 1.png"),
            (3, true, "page 0.png")
        ]
    );
}

#[test]
fn unfinished_or_other_hashes_are_not_offered() {
    let old = info(
        "Old",
        &[("Starfall.bin", 32 * KIB)],
        16 * 1024,
        |i| 10 + i as u8,
        &[],
        &[],
    );
    let other = info(
        "New",
        &[("Starfall.bin", 32 * KIB)],
        16 * 1024,
        |i| 50 + i as u8,
        &[],
        &[],
    );
    let (of, nf) = (file_infos(&old), file_infos(&other));
    assert!(
        find(&old, &of, &[], &[have(1, &old, &of, false)]).is_empty(),
        "itself / unfinished"
    );
    // Small and other hashes: no guess on a small file, even with the same name.
    assert!(find(&other, &nf, &[], &[have(1, &old, &of, true)]).is_empty());
}

#[test]
fn big_files_are_guessed_by_name_or_relation() {
    // Different piece lengths: hashes can't be compared.
    let old = info(
        "Old",
        &[("Harbor.tif", 3 * MIB), ("Coast.tif", 2 * MIB)],
        256 * 1024,
        |_| 1,
        &[],
        &[],
    );
    let new = info(
        "New",
        &[("Harbor.tif", 3 * MIB), ("Other.tif", 2 * MIB)],
        512 * 1024,
        |_| 2,
        &[],
        &[],
    );
    let (of, nf) = (file_infos(&old), file_infos(&new));
    let found = find(&new, &nf, &[], &[have(7, &old, &of, true)]);
    assert_eq!(found.len(), 1, "only the same name: {found:?}");
    assert_eq!((found[0].file, found[0].exact), (0, false));

    // Named in `similar`: a file of the same size counts too.
    let new = info(
        "New",
        &[("Harbor.tif", 3 * MIB), ("Other.tif", 2 * MIB)],
        512 * 1024,
        |_| 2,
        &[old.info_hash()],
        &[],
    );
    let nf = file_infos(&new);
    let found = find(&new, &nf, &[], &[have(7, &old, &of, true)]);
    assert_eq!(found.iter().map(|r| r.file).collect::<Vec<_>>(), vec![0, 1]);

    // Or a shared collection, from outside the info dict.
    let new = info(
        "New",
        &[("Other.tif", 2 * MIB)],
        512 * 1024,
        |_| 2,
        &[],
        &[],
    );
    let old = info(
        "Old",
        &[("Harbor.tif", 3 * MIB), ("Coast.tif", 2 * MIB)],
        256 * 1024,
        |_| 1,
        &[],
        &["mirelle-maps"],
    );
    let (of, nf) = (file_infos(&old), file_infos(&new));
    let found = find(
        &new,
        &nf,
        &[Bytes::from_static(b"mirelle-maps")],
        &[have(7, &old, &of, true)],
    );
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].source, PathBuf::from("/old/7/Coast.tif"));
}

#[test]
fn info_reads_similar_and_collections() {
    let s = Id20([7; 20]);
    let i = info("A", &[("a", 1)], 16384, |_| 0, &[s], &["one", "two"]);
    assert_eq!(i.similar(), &[s]);
    assert_eq!(
        i.collections().collect::<Vec<_>>(),
        vec![b"one".as_slice(), b"two"]
    );
}

#[test]
fn place_links_exact_and_copies_guesses() {
    let td = tempfile::tempdir().unwrap();
    let src = td.path().join("old");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("a.bin"), b"starfall").unwrap();
    std::fs::write(src.join("b.bin"), b"moonforge").unwrap();
    std::fs::write(src.join("c.bin"), b"mirelle!").unwrap();
    let new = td.path().join("new");
    std::fs::create_dir_all(&new).unwrap();
    // The storage made empty files; one already has data of its own.
    std::fs::write(new.join("a.bin"), b"").unwrap();
    std::fs::write(new.join("c.bin"), b"keep me!").unwrap();
    let fi = |name: &str, len: u64| FileInfo {
        relative_filename: PathBuf::from(name),
        offset_in_torrent: 0,
        piece_range: 0..1,
        attrs: Default::default(),
        len,
    };
    let files = vec![fi("a.bin", 8), fi("b.bin", 9), fi("c.bin", 8)];
    let r = |file: usize, name: &str, len: u64, exact: bool| ReuseFile {
        file,
        from: 1,
        from_name: "Old".into(),
        source: src.join(name),
        len,
        exact,
    };
    let reuse = vec![
        r(0, "a.bin", 8, true),
        r(1, "b.bin", 9, false),
        r(2, "c.bin", 8, false),
    ];
    let placed = place(&new, &HashMap::new(), &files, |_| true, &reuse);
    assert_eq!(placed, HashSet::from([0, 1]));
    assert_eq!(std::fs::read(new.join("a.bin")).unwrap(), b"starfall");
    assert_eq!(std::fs::read(new.join("b.bin")).unwrap(), b"moonforge");
    assert_eq!(
        std::fs::read(new.join("c.bin")).unwrap(),
        b"keep me!",
        "never over data"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let ino = |p: &Path| std::fs::metadata(p).unwrap().ino();
        assert_eq!(
            ino(&new.join("a.bin")),
            ino(&src.join("a.bin")),
            "exact: linked"
        );
        assert_ne!(
            ino(&new.join("b.bin")),
            ino(&src.join("b.bin")),
            "guess: copied"
        );
    }
}

/// A v2-only info dict with these files (top-level names, sorted) and their roots.
fn v2_info(name: &str, files: &[(&str, u64, [u8; 32])], piece_length: u32) -> TorrentInfo {
    let mut w = Vec::new();
    w.dict().unwrap();
    w.key("file tree").unwrap();
    w.dict().unwrap();
    for (path, len, root) in files {
        w.bytes(path.as_bytes()).unwrap();
        w.dict().unwrap();
        w.key("").unwrap();
        w.dict().unwrap();
        w.key("length").unwrap();
        w.int(*len as i64).unwrap();
        w.key("pieces root").unwrap();
        w.bytes(root).unwrap();
        w.end().unwrap();
        w.end().unwrap();
    }
    w.end().unwrap();
    w.key("meta version").unwrap();
    w.int(2).unwrap();
    w.key("name").unwrap();
    w.bytes(name.as_bytes()).unwrap();
    w.key("piece length").unwrap();
    w.int(piece_length.into()).unwrap();
    w.end().unwrap();
    TorrentInfo::from_bytes(w.into()).unwrap()
}

#[test]
fn the_same_v2_root_is_exact_whatever_the_piece_length_or_name() {
    // A small file, after another one, under another name and piece length: only the
    // root says it is the same.
    let old = v2_info("Old", &[("Starfall.bin", 40 * KIB, [7; 32])], 16 * 1024);
    let new = v2_info(
        "New",
        &[
            ("Atlas.txt", 5 * KIB, [1; 32]),
            ("Mirelle.bin", 40 * KIB, [7; 32]),
            ("Other.bin", 40 * KIB, [8; 32]),
        ],
        64 * 1024,
    );
    let (of, nf) = (file_infos(&old), file_infos(&new));
    let found = find(&new, &nf, &[], &[have(2, &old, &of, true)]);
    assert_eq!(found.len(), 1, "{found:?}");
    // Padding sits between v2 files: find it by name.
    let mirelle = nf
        .iter()
        .position(|f| f.relative_filename.ends_with("Mirelle.bin"))
        .unwrap();
    assert_eq!((found[0].file, found[0].exact), (mirelle, true));
    assert_eq!(found[0].source, PathBuf::from("/old/2/Starfall.bin"));
    // Not finished: not offered.
    assert!(find(&new, &nf, &[], &[have(2, &old, &of, false)]).is_empty());
}
