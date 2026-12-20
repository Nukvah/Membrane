//! v2 and hybrid .torrent files, made here from made-up file contents.

use bytes::Bytes;

use super::{Id32, MetaError, merkle::tree_of, sha1::sha1, sha256::sha256, torrent_from_bytes};
use crate::bencode::{Value, encode};

const PIECE: u32 = 32768;

/// A v1 file list: path, length, padding.
type V1List = Vec<(Vec<&'static [u8]>, u64, bool)>;

/// A made-up file: its path in the torrent and its bytes.
struct F {
    path: Vec<&'static [u8]>,
    data: Vec<u8>,
}

fn f(path: &[&'static [u8]], len: usize, seed: u8) -> F {
    F {
        path: path.to_vec(),
        data: (0..len).map(|i| (i % 253) as u8 ^ seed).collect(),
    }
}

struct Trees {
    roots: Vec<Option<[u8; 32]>>,
    layers: Vec<Vec<u8>>,
}

fn trees(files: &[F]) -> Trees {
    let mut t = Trees {
        roots: Vec::new(),
        layers: Vec::new(),
    };
    for file in files {
        let tree = tree_of(&file.data, PIECE);
        t.roots.push(tree.as_ref().map(|x| x.1));
        t.layers.push(tree.map(|x| x.0).unwrap_or_default());
    }
    t
}

/// Inserts a file's leaf into a file tree, making folders on the way.
fn insert<'a>(tree: &mut Vec<(&'a [u8], Value<'a>)>, path: &[&'a [u8]], leaf: Value<'a>) {
    let (first, rest) = path.split_first().unwrap();
    if rest.is_empty() {
        tree.push((first, Value::Dict(vec![(b"", leaf)])));
        return;
    }
    let at = match tree.iter().position(|(k, _)| k == first) {
        Some(i) => i,
        None => {
            tree.push((first, Value::Dict(Vec::new())));
            tree.len() - 1
        }
    };
    let Value::Dict(sub) = &mut tree[at].1 else {
        unreachable!()
    };
    insert(sub, rest, leaf);
}

fn file_tree<'a>(files: &'a [F], t: &'a Trees) -> Value<'a> {
    let mut tree = Vec::new();
    for (file, root) in files.iter().zip(&t.roots) {
        let mut leaf = vec![(&b"length"[..], Value::Int(file.data.len() as i64))];
        if let Some(r) = root {
            leaf.push((b"pieces root", Value::Bytes(r)));
        }
        insert(&mut tree, &file.path, Value::Dict(leaf));
    }
    Value::Dict(tree)
}

fn layers<'a>(t: &'a Trees) -> Value<'a> {
    Value::Dict(
        t.roots
            .iter()
            .zip(&t.layers)
            .filter(|(_, l)| !l.is_empty())
            .map(|(r, l)| (&r.as_ref().unwrap()[..], Value::Bytes(l)))
            .collect(),
    )
}

fn torrent(info: Value<'_>, extra: Vec<(&[u8], Value<'_>)>) -> (Vec<u8>, Bytes) {
    let raw_info = encode(&info);
    let mut top = extra;
    top.push((b"info", info));
    (raw_info, Bytes::from(encode(&Value::Dict(top))))
}

fn v2_info<'a>(name: &'a [u8], tree: Value<'a>) -> Value<'a> {
    Value::Dict(vec![
        (b"name", Value::Bytes(name)),
        (b"piece length", Value::Int(PIECE as i64)),
        (b"meta version", Value::Int(2)),
        (b"file tree", tree),
    ])
}

/// The v1 half of a hybrid: the files with padding after each one not ending on a piece,
/// and the SHA-1 of every piece over that layout.
fn v1_half(files: &[F]) -> (Vec<u8>, V1List) {
    let mut bytes = Vec::new();
    let mut list = Vec::new();
    for (i, file) in files.iter().enumerate() {
        bytes.extend_from_slice(&file.data);
        list.push((file.path.clone(), file.data.len() as u64, false));
        let rem = file.data.len() % PIECE as usize;
        if i + 1 < files.len() && rem != 0 {
            let pad = PIECE as usize - rem;
            bytes.resize(bytes.len() + pad, 0);
            list.push((vec![&b".pad"[..]], pad as u64, true));
        }
    }
    let hashes = bytes.chunks(PIECE as usize).flat_map(sha1).collect();
    (hashes, list)
}

/// In the order a file tree's sorted keys give.
fn sample() -> Vec<F> {
    vec![
        f(&[b"Starfall.mkv"], 3 * PIECE as usize + 5000, 1),
        f(&[b"extras", b"Mirelle.png"], PIECE as usize, 4),
        f(&[b"extras", b"Moonforge.txt"], 700, 2),
        f(&[b"extras", b"empty"], 0, 3),
    ]
}

#[test]
fn v2_only_folder() {
    let files = sample();
    let t = trees(&files);
    let (raw_info, bytes) = torrent(
        v2_info(b"Starfall", file_tree(&files, &t)),
        vec![(b"piece layers", layers(&t))],
    );
    let tf = torrent_from_bytes(&bytes).unwrap();
    let info = &tf.info;
    assert!(info.is_v2() && !info.is_v1() && info.is_multi_file());
    let v2 = Id32(sha256(&raw_info));
    assert_eq!(info.info_hash_v2(), Some(v2));
    assert_eq!(tf.info_hash, v2.truncate());
    assert_eq!(info.get_hash(0), None);

    // Each file starts a piece: padding fills the rest of the ones that don't end on one.
    let got: Vec<_> = info
        .iter_file_details_ext()
        .map(|f| {
            (
                f.details.filename.to_string(),
                f.offset,
                f.pieces.clone(),
                f.details.attrs().padding,
                f.details.pieces_root().copied(),
            )
        })
        .collect();
    let sep = std::path::MAIN_SEPARATOR;
    assert_eq!(got[0], ("Starfall.mkv".into(), 0, 0..4, false, t.roots[0]));
    assert_eq!(
        (got[1].1, got[1].3, got[1].4),
        (3 * 32768 + 5000, true, None)
    );
    assert_eq!(
        got[2],
        (
            format!("extras{sep}Mirelle.png"),
            4 * 32768,
            4..5,
            false,
            t.roots[1]
        )
    );
    // A file ending on a piece needs no padding.
    assert_eq!(
        got[3],
        (
            format!("extras{sep}Moonforge.txt"),
            5 * 32768,
            5..6,
            false,
            t.roots[2]
        )
    );
    assert_eq!(got.len(), 6);
    assert!(got[4].3);
    assert_eq!(got[5].0, format!("extras{sep}empty"));
    assert_eq!((got[5].1, got[5].3, got[5].4), (6 * 32768, false, None));
    assert_eq!(info.lengths().total_pieces(), 6);
    assert_eq!(info.lengths().total_length(), 6 * 32768);

    // Only the file bigger than a piece has a layer.
    assert_eq!(tf.piece_layers.len(), 1);
    let root = t.roots[0].unwrap();
    assert_eq!(
        tf.piece_layers.get(&root).unwrap().as_ref(),
        &t.layers[0][..]
    );
}

#[test]
fn v2_only_single_file_is_named_by_its_key() {
    let files = vec![f(&[b"Starfall.iso"], 40000, 9)];
    let t = trees(&files);
    let (_, bytes) = torrent(
        v2_info(b"something else", file_tree(&files, &t)),
        vec![(b"piece layers", layers(&t))],
    );
    let tf = torrent_from_bytes(&bytes).unwrap();
    assert!(!tf.info.is_multi_file());
    let names: Vec<_> = tf
        .info
        .iter_file_details()
        .map(|f| (f.filename.to_vec(), f.len, f.attrs().padding))
        .collect();
    assert_eq!(
        names,
        [
            (vec!["Starfall.iso".to_string()], 40000, false),
            (vec![".pad".to_string()], 2 * 32768 - 40000, true)
        ]
    );
    assert_eq!(tf.piece_layers.len(), 1);
}

fn hybrid_info<'a>(
    files: &'a [F],
    t: &'a Trees,
    hashes: &'a [u8],
    list: &'a [(Vec<&'static [u8]>, u64, bool)],
) -> Value<'a> {
    let v1_files = list
        .iter()
        .map(|(path, len, pad)| {
            let mut d = vec![
                (&b"length"[..], Value::Int(*len as i64)),
                (
                    b"path",
                    Value::List(path.iter().map(|p| Value::Bytes(p)).collect()),
                ),
            ];
            if *pad {
                d.push((b"attr", Value::Bytes(b"p")));
            }
            Value::Dict(d)
        })
        .collect();
    let Value::Dict(mut d) = v2_info(b"Starfall", file_tree(files, t)) else {
        unreachable!()
    };
    d.push((b"files", Value::List(v1_files)));
    d.push((b"pieces", Value::Bytes(hashes)));
    Value::Dict(d)
}

#[test]
fn hybrid_has_both_hashes_and_roots_on_v1_files() {
    let files = sample();
    let t = trees(&files);
    let (hashes, list) = v1_half(&files);
    let (raw_info, bytes) = torrent(
        hybrid_info(&files, &t, &hashes, &list),
        vec![(b"piece layers", layers(&t))],
    );
    let tf = torrent_from_bytes(&bytes).unwrap();
    assert!(tf.info.is_v1() && tf.info.is_v2());
    assert_eq!(tf.info_hash.0, sha1(&raw_info));
    assert_eq!(tf.info.info_hash_v2(), Some(Id32(sha256(&raw_info))));
    assert_eq!(tf.info.get_hash(1), Some(&hashes[20..40]));
    let roots: Vec<_> = tf
        .info
        .iter_file_details()
        .filter(|f| !f.attrs().padding)
        .map(|f| f.pieces_root().copied())
        .collect();
    assert_eq!(roots, t.roots);
    assert_eq!(tf.piece_layers.len(), 1);
}

#[test]
fn hybrid_halves_must_agree() {
    let files = sample();
    let t = trees(&files);
    let (hashes, list) = v1_half(&files);
    let mismatch = |list: &[(Vec<&'static [u8]>, u64, bool)]| {
        let (_, bytes) = torrent(hybrid_info(&files, &t, &hashes, list), vec![]);
        matches!(torrent_from_bytes(&bytes), Err(MetaError::HybridMismatch))
    };
    // A file of another length, another name, a padding file missing, a file too many.
    let mut l = list.clone();
    l[2].1 += 1;
    assert!(mismatch(&l));
    let mut l = list.clone();
    l[2].0 = vec![b"extras", b"Moonforge.doc"];
    assert!(mismatch(&l));
    let mut l = list.clone();
    l.remove(1);
    assert!(mismatch(&l));
    let mut l = list.clone();
    l.push((vec![b"more"], 1, false));
    assert!(mismatch(&l));
}

#[test]
fn missing_layers_are_fine_wrong_ones_are_not() {
    let files = sample();
    let t = trees(&files);
    let (_, bytes) = torrent(v2_info(b"Starfall", file_tree(&files, &t)), vec![]);
    assert!(torrent_from_bytes(&bytes).unwrap().piece_layers.is_empty());

    let mut bad = t.layers[0].clone();
    bad[5] ^= 1;
    let root = t.roots[0].unwrap();
    let (_, bytes) = torrent(
        v2_info(b"Starfall", file_tree(&files, &t)),
        vec![(
            b"piece layers",
            Value::Dict(vec![(&root[..], Value::Bytes(&bad))]),
        )],
    );
    let e = torrent_from_bytes(&bytes).unwrap_err();
    assert!(
        matches!(e, MetaError::BadPieceLayer(ref n) if n == "Starfall.mkv"),
        "{e}"
    );

    // One hash short.
    let short = &t.layers[0][..t.layers[0].len() - 32];
    let (_, bytes) = torrent(
        v2_info(b"Starfall", file_tree(&files, &t)),
        vec![(
            b"piece layers",
            Value::Dict(vec![(&root[..], Value::Bytes(short))]),
        )],
    );
    assert!(torrent_from_bytes(&bytes).is_err());
}

#[test]
fn refuses_broken_v2() {
    let files = vec![f(&[b"a"], 100, 0)];
    let t = trees(&files);
    let with = |key: &'static [u8], v: Value<'_>| {
        let Value::Dict(mut d) = v2_info(b"x", file_tree(&files, &t)) else {
            unreachable!()
        };
        d.retain(|(k, _)| *k != key);
        d.push((key, v));
        let (_, bytes) = torrent(Value::Dict(d), vec![]);
        torrent_from_bytes(&bytes)
    };
    assert!(matches!(
        with(b"meta version", Value::Int(3)),
        Err(MetaError::UnknownVersion(3))
    ));
    assert!(matches!(
        with(b"piece length", Value::Int(40000)),
        Err(MetaError::BadPieceLength(40000))
    ));
    assert!(matches!(
        with(b"piece length", Value::Int(8192)),
        Err(MetaError::BadPieceLength(8192))
    ));
    // A file with no root, a node that is both a file and a folder, an empty tree, a "..".
    let leaf = |len| {
        Value::Dict(vec![(
            &b""[..],
            Value::Dict(vec![(&b"length"[..], Value::Int(len))]),
        )])
    };
    assert!(with(b"file tree", Value::Dict(vec![(b"a", leaf(5))])).is_err());
    let Value::Dict(mut both) = leaf(0) else {
        unreachable!()
    };
    both.push((b"b", leaf(0)));
    assert!(with(b"file tree", Value::Dict(vec![(b"a", Value::Dict(both))])).is_err());
    assert!(matches!(
        with(b"file tree", Value::Dict(vec![])),
        Err(MetaError::NoFiles)
    ));
    assert!(matches!(
        with(
            b"file tree",
            Value::Dict(vec![(b"..", file_tree(&files, &t))])
        ),
        Err(MetaError::PathTraversal)
    ));
    // No file tree at all.
    let (_, bytes) = torrent(
        Value::Dict(vec![
            (b"name", Value::Bytes(b"x")),
            (b"piece length", Value::Int(PIECE as i64)),
            (b"meta version", Value::Int(2)),
        ]),
        vec![],
    );
    assert!(matches!(
        torrent_from_bytes(&bytes),
        Err(MetaError::Missing("file tree"))
    ));
}

/// Torrents libtorrent 2.1 made of made-up files (random bytes, 32 KiB pieces), with the
/// hashes and layout libtorrent itself reports for them.
mod libtorrent {
    use super::*;

    fn read(b: &'static [u8]) -> super::super::TorrentFile {
        torrent_from_bytes(&Bytes::from_static(b)).unwrap()
    }

    /// Path, offset, length and padding of each file, padding as libtorrent counts it.
    fn layout(t: &super::super::TorrentFile) -> Vec<(String, u64, u64, bool)> {
        t.info
            .iter_file_details_ext()
            .map(|f| {
                let pad = f.details.attrs().padding;
                let name = if pad {
                    String::new()
                } else {
                    f.details.filename.to_vec().join("/")
                };
                (name, f.offset, f.details.len, pad)
            })
            .collect()
    }

    fn folder_layout() -> Vec<(String, u64, u64, bool)> {
        let n = |s: &str| s.to_string();
        vec![
            (n("Starfall.mkv"), 0, 103304, false),
            (n(""), 103304, 27768, true),
            (n("extras/Mirelle.png"), 131072, 32768, false),
            (n("extras/Moonforge.txt"), 163840, 700, false),
            (n(""), 164540, 32068, true),
            (n("extras/zz.bin"), 196608, 70000, false),
            (n(""), 266608, 28304, true),
        ]
    }

    #[test]
    fn v2_folder() {
        let t = read(include_bytes!("testdata/libtorrent-v2.torrent"));
        assert!(t.info.is_v2() && !t.info.is_v1());
        assert_eq!(
            t.info.info_hash_v2().unwrap().as_string(),
            "2fc53a264954f5c06d375a36dd1f52ce814474d5b18b11f544f3b974179e82ab"
        );
        assert_eq!(layout(&t), folder_layout());
        assert_eq!(t.info.lengths().total_pieces(), 9);
        // Starfall.mkv and zz.bin are bigger than a piece, and their layers check out.
        assert_eq!(t.piece_layers.len(), 2);
    }

    #[test]
    fn hybrid_folder() {
        let t = read(include_bytes!("testdata/libtorrent-hybrid.torrent"));
        assert!(t.info.is_v2() && t.info.is_v1());
        assert_eq!(
            t.info_hash.as_string(),
            "0251cb4373d1bcfd31b5816147a9dbe847320831"
        );
        assert_eq!(
            t.info.info_hash_v2().unwrap().as_string(),
            "e8242416ed8b3c9dd5ecb7ce3164069b2a00817ec1c067c192a561dff41d1858"
        );
        assert_eq!(layout(&t), folder_layout());
        assert_eq!(t.info.lengths().total_pieces(), 9);
        assert_eq!(t.piece_layers.len(), 2);
        let roots = t
            .info
            .iter_file_details()
            .filter(|f| !f.attrs().padding)
            .filter(|f| f.pieces_root().is_some())
            .count();
        assert_eq!(roots, 4);
    }

    #[test]
    fn v2_single_file() {
        let t = read(include_bytes!("testdata/libtorrent-v2single.torrent"));
        assert!(!t.info.is_multi_file());
        assert_eq!(t.info_hash, t.info.info_hash_v2().unwrap().truncate());
        assert_eq!(
            t.info.info_hash_v2().unwrap().as_string(),
            "2cdcb970cc953d9b0236152c2d66413de7102bc9bd8f8aa6fc8566bbe269dd05"
        );
        let n = |s: &str| s.to_string();
        assert_eq!(
            layout(&t),
            [
                (n("Single.iso"), 0, 100000, false),
                (n(""), 100000, 31072, true)
            ]
        );
        assert_eq!(t.info.lengths().total_pieces(), 4);
    }

    #[test]
    fn hybrid_single_file() {
        let t = read(include_bytes!("testdata/libtorrent-hybridsingle.torrent"));
        assert!(!t.info.is_multi_file() && t.info.is_v1() && t.info.is_v2());
        assert_eq!(
            t.info_hash.as_string(),
            "e92c997cc237236a86d43b3aab0e563b9141b80f"
        );
        assert_eq!(
            t.info.info_hash_v2().unwrap().as_string(),
            "d015777820268bb0e1367a63b687b9e68ade564130a1820e0c68a1803b3bfb67"
        );
        assert_eq!(layout(&t), [("Single.iso".to_string(), 0, 100000, false)]);
        assert_eq!(t.info.lengths().total_pieces(), 4);
    }
}

/// Hashes every piece the way the checks do: the torrent's bytes in order, padding marked.
fn check_all(tf: &super::TorrentFile, files: &[F]) -> Vec<Option<bool>> {
    let mut info = tf.info.clone();
    info.attach_piece_layers(tf.piece_layers.clone());
    let mut bytes: Vec<(u8, bool)> = Vec::new();
    let mut data = files.iter();
    for f in info.iter_file_details() {
        if f.attrs().padding {
            bytes.extend(std::iter::repeat_n((0, true), f.len as usize));
        } else {
            bytes.extend(data.next().unwrap().data.iter().map(|b| (*b, false)));
        }
    }
    let lengths = *info.lengths();
    (0..lengths.total_pieces())
        .map(|p| {
            let mut h = info.piece_hasher();
            let start = p as usize * PIECE as usize;
            let end = (start + PIECE as usize).min(bytes.len());
            for (b, pad) in &bytes[start..end] {
                h.update(&[*b], *pad);
            }
            info.piece_matches(p, h)
        })
        .collect()
}

#[test]
fn v2_pieces_check_by_merkle_tree() {
    let mut files = sample();
    files.push(f(&[b"zz.bin"], PIECE as usize + 1, 5));
    let t = trees(&files);
    let (_, bytes) = torrent(
        v2_info(b"Starfall", file_tree(&files, &t)),
        vec![(b"piece layers", layers(&t))],
    );
    let tf = torrent_from_bytes(&bytes).unwrap();
    assert!(!tf.info.has_all_piece_layers());
    let mut info = tf.info.clone();
    info.attach_piece_layers(tf.piece_layers.clone());
    assert!(info.has_all_piece_layers());
    let n = info.lengths().total_pieces() as usize;
    assert_eq!(check_all(&tf, &files), vec![Some(true); n]);

    // One changed byte fails its piece only.
    files[0].data[PIECE as usize + 3] ^= 1;
    let mut want = vec![Some(true); n];
    want[1] = Some(false);
    assert_eq!(check_all(&tf, &files), want);
}
