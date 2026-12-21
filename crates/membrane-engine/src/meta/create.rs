//! Making a .torrent from a file or a folder (Create torrent, and the tests' swarms): v1,
//! v2 (BEP 52) or hybrid (both in one).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::Context;
use bytes::Bytes;

use crate::bencode::Encoder;
use crate::meta::sha1::Sha1;
use crate::meta::sha256::Sha256;
use crate::meta::{CHUNK_SIZE, Id20, TorrentFile, merkle};
use crate::tasks::Blocking;

/// Piece length when none is given.
const DEFAULT_PIECE_LENGTH: u32 = 2 * 1024 * 1024;

/// Which BitTorrent versions a new torrent is for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TorrentVersion {
    /// SHA-1 pieces only (BEP 3).
    #[default]
    V1,
    /// Merkle trees only (BEP 52): clients without v2 can't read it.
    V2,
    /// Both: every client can use it, and v2 clients get per-file hashes.
    Hybrid,
}

impl TorrentVersion {
    fn v1(self) -> bool {
        self != Self::V2
    }
    fn v2(self) -> bool {
        self != Self::V1
    }
}

#[derive(Debug, Clone, Default)]
pub struct CreateTorrentOptions<'a> {
    pub version: TorrentVersion,
    /// The torrent's name; the file's or folder's name if not given.
    pub name: Option<&'a str>,
    pub trackers: Vec<String>,
    pub piece_length: Option<u32>,
    /// Only for the trackers listed (no DHT or peer exchange).
    pub private: bool,
    pub comment: Option<&'a str>,
    /// Web seeds (BEP 19), written as `url-list`.
    pub web_seeds: Vec<String>,
    /// Torrents that share files with this one (BEP 38 `similar`), so a client that has
    /// one of them can reuse its files.
    pub similar: Vec<Id20>,
    /// Bytes hashed so far, for a progress bar.
    pub progress: Option<&'a AtomicU64>,
}

#[derive(Debug)]
pub struct CreateTorrentResult {
    /// The new torrent, read back from `bytes`.
    pub torrent: TorrentFile,
    /// The .torrent file.
    pub bytes: Bytes,
    /// The folder the torrent's files are in, to seed it from.
    pub output_folder: PathBuf,
}

impl CreateTorrentResult {
    pub fn info_hash(&self) -> Id20 {
        self.torrent.info_hash
    }

    pub fn as_bytes(&self) -> anyhow::Result<Bytes> {
        Ok(self.bytes.clone())
    }
}

/// A name as torrent bytes; a name that isn't valid Unicode is an error.
fn name_bytes(name: &std::ffi::OsStr) -> anyhow::Result<Vec<u8>> {
    Ok(name
        .to_str()
        .with_context(|| format!("{name:?} is not a valid Unicode name"))?
        .as_bytes()
        .to_vec())
}

/// The files of the torrent: the file itself, or every file under the folder in name
/// order (so the same folder always makes the same torrent).
fn input_files(path: &Path) -> Vec<PathBuf> {
    if !path.is_dir() {
        return vec![path.to_owned()];
    }
    walkdir::WalkDir::new(path)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(walkdir::DirEntry::into_path)
        .collect()
}

/// A file's v2 hashes: its piece layer (empty when it fits in one piece) and its root
/// (`None` when it is empty).
#[derive(Default)]
struct FileTree {
    layer: Vec<u8>,
    root: Option<[u8; 32]>,
}

/// Builds one file's Merkle tree a block at a time, keeping one piece's leaves at most.
struct TreeBuilder {
    per_piece: usize,
    piece_length: u32,
    block: Sha256,
    in_block: usize,
    leaves: Vec<u8>,
    layer: Vec<u8>,
}

impl TreeBuilder {
    fn new(piece_length: u32) -> Self {
        let per_piece = (piece_length / CHUNK_SIZE) as usize;
        Self {
            per_piece,
            piece_length,
            block: Sha256::new(),
            in_block: 0,
            leaves: Vec::with_capacity(per_piece * merkle::HASH_LEN),
            layer: Vec::new(),
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            if self.in_block == 0 && self.leaves.len() == self.per_piece * merkle::HASH_LEN {
                self.layer
                    .extend_from_slice(&merkle::root_of_layer(&self.leaves, [0; 32]));
                self.leaves.clear();
            }
            let n = data.len().min(CHUNK_SIZE as usize - self.in_block);
            self.block.update(&data[..n]);
            self.in_block += n;
            data = &data[n..];
            if self.in_block == CHUNK_SIZE as usize {
                let leaf = std::mem::replace(&mut self.block, Sha256::new()).finish();
                self.leaves.extend_from_slice(&leaf);
                self.in_block = 0;
            }
        }
    }

    fn finish(mut self) -> FileTree {
        if self.in_block > 0 {
            self.leaves.extend_from_slice(&self.block.finish());
        }
        if self.leaves.is_empty() {
            return FileTree::default();
        }
        if self.layer.is_empty() {
            // One piece: the root is over its own blocks.
            let root = merkle::root_of_layer(&self.leaves, [0; 32]);
            return FileTree {
                layer: Vec::new(),
                root: Some(root),
            };
        }
        self.leaves.resize(self.per_piece * merkle::HASH_LEN, 0);
        self.layer
            .extend_from_slice(&merkle::root_of_layer(&self.leaves, [0; 32]));
        let root = merkle::root_of_piece_layer(&self.layer, self.piece_length);
        FileTree {
            layer: self.layer,
            root: Some(root),
        }
    }
}

/// What hashing the files gives.
struct Hashed {
    lengths: Vec<u64>,
    /// v1 piece hashes, over the files with padding between them for a hybrid.
    pieces: Vec<u8>,
    /// One per file, for v2 and hybrid.
    trees: Vec<FileTree>,
}

/// Padding after a file of `len` bytes so the next one starts a piece (hybrid v1 layout).
fn padding_after(len: u64, piece_length: u32) -> u64 {
    match len % piece_length as u64 {
        0 => 0,
        rem => piece_length as u64 - rem,
    }
}

/// Hashes the files in one pass: v1 pieces over the files as one run of bytes (the last
/// piece may be short), and for v2 each file's tree.
fn hash_files(
    files: &[PathBuf],
    piece_length: u32,
    version: TorrentVersion,
    progress: Option<&AtomicU64>,
) -> anyhow::Result<Hashed> {
    let mut buf = vec![0u8; 256 * 1024];
    let mut out = Hashed {
        lengths: Vec::with_capacity(files.len()),
        pieces: Vec::new(),
        trees: Vec::new(),
    };
    let mut piece = Sha1::new();
    let mut in_piece = 0u32;
    let v1_bytes = |data: &[u8], piece: &mut Sha1, in_piece: &mut u32, out: &mut Hashed| {
        let mut data = data;
        while !data.is_empty() {
            let n = data.len().min((piece_length - *in_piece) as usize);
            piece.update(&data[..n]);
            *in_piece += n as u32;
            data = &data[n..];
            if *in_piece == piece_length {
                out.pieces
                    .extend_from_slice(&std::mem::replace(piece, Sha1::new()).finish());
                *in_piece = 0;
            }
        }
    };
    for (i, file) in files.iter().enumerate() {
        let mut f = std::fs::File::open(file).with_context(|| format!("error opening {file:?}"))?;
        let mut tree = version.v2().then(|| TreeBuilder::new(piece_length));
        let mut len = 0u64;
        loop {
            let n = f
                .read(&mut buf)
                .with_context(|| format!("error reading {file:?}"))?;
            if n == 0 {
                break;
            }
            if version.v1() {
                v1_bytes(&buf[..n], &mut piece, &mut in_piece, &mut out);
            }
            if let Some(t) = &mut tree {
                t.update(&buf[..n]);
            }
            len += n as u64;
            if let Some(p) = progress {
                p.fetch_add(n as u64, Ordering::Relaxed);
            }
        }
        out.lengths.push(len);
        out.trees.extend(tree.map(TreeBuilder::finish));
        if version == TorrentVersion::Hybrid && i + 1 < files.len() {
            let zeros = vec![0u8; padding_after(len, piece_length) as usize];
            v1_bytes(&zeros, &mut piece, &mut in_piece, &mut out);
        }
    }
    if in_piece > 0 {
        out.pieces.extend_from_slice(&piece.finish());
    }
    Ok(out)
}

/// The v2 `file tree`: folders as dicts, each file as `{"": {length, pieces root}}`. `paths`
/// come in sorted order, as `input_files` lists them, so each folder is written once.
fn write_file_tree(
    w: &mut Vec<u8>,
    paths: &[Vec<Vec<u8>>],
    lengths: &[u64],
    trees: &[FileTree],
) -> anyhow::Result<()> {
    w.dict()?;
    let mut open: &[Vec<u8>] = &[];
    for ((parts, len), tree) in paths.iter().zip(lengths).zip(trees) {
        let (name, folders) = parts.split_last().context("a file with no name")?;
        let common = open.iter().zip(folders).take_while(|(a, b)| a == b).count();
        for _ in common..open.len() {
            w.end()?;
        }
        for f in &folders[common..] {
            w.bytes(f)?;
            w.dict()?;
        }
        open = folders;
        w.bytes(name)?;
        w.dict()?;
        w.bytes(b"")?;
        w.dict()?;
        w.key("length")?;
        w.int(*len as i64)?;
        if let Some(root) = &tree.root {
            w.key("pieces root")?;
            w.bytes(root)?;
        }
        w.end()?;
        w.end()?;
    }
    for _ in 0..open.len() {
        w.end()?;
    }
    w.end()?;
    Ok(())
}

/// Makes a torrent of `path` (a file or a folder).
pub async fn create_torrent<'a>(
    path: &'a Path,
    options: CreateTorrentOptions<'a>,
    blocking: &Blocking,
) -> anyhow::Result<CreateTorrentResult> {
    let base = path
        .file_name()
        .with_context(|| format!("{path:?} has no name"))?;
    let name = match options.name {
        Some(n) => n.as_bytes().to_vec(),
        None => name_bytes(base)?,
    };
    let folder = path.is_dir();
    let output_folder = if folder {
        path.to_owned()
    } else {
        path.canonicalize()
            .with_context(|| format!("{path:?} doesn't exist"))?
            .parent()
            .context("the file has no folder")?
            .to_owned()
    };
    let files = input_files(path);
    let piece_length = options.piece_length.unwrap_or(DEFAULT_PIECE_LENGTH);
    let version = options.version;
    if version.v2() && (piece_length < CHUNK_SIZE || !piece_length.is_power_of_two()) {
        anyhow::bail!("a v2 torrent's piece length must be a power of two of at least 16 KiB");
    }
    let hashed = {
        let _slot = blocking.slots().acquire_owned().await?;
        blocking.now(|| hash_files(&files, piece_length, version, options.progress))?
    };
    let lengths = &hashed.lengths;
    // Each file's path inside the torrent; a single file is named by the torrent's name.
    let paths: Vec<Vec<Vec<u8>>> = if folder {
        files
            .iter()
            .map(|file| {
                file.strip_prefix(path)
                    .context("a file outside the folder")?
                    .components()
                    .map(|c| name_bytes(c.as_os_str()))
                    .collect()
            })
            .collect::<anyhow::Result<_>>()?
    } else {
        vec![vec![name.clone()]]
    };

    // The info dictionary, keys in sorted order as bencode asks.
    let mut info = Vec::new();
    info.dict()?;
    if version.v2() {
        info.key("file tree")?;
        write_file_tree(&mut info, &paths, lengths, &hashed.trees)?;
    }
    if version.v1() {
        if folder {
            info.key("files")?;
            info.list()?;
            let last = files.len().saturating_sub(1);
            for (i, (parts, len)) in paths.iter().zip(lengths).enumerate() {
                info.dict()?;
                info.key("length")?;
                info.int(*len as i64)?;
                info.key("path")?;
                info.list()?;
                for part in parts {
                    info.bytes(part)?;
                }
                info.end()?;
                info.end()?;
                let pad = padding_after(*len, piece_length);
                if version == TorrentVersion::Hybrid && i < last && pad > 0 {
                    // BEP 47 padding, named as libtorrent names it.
                    info.dict()?;
                    info.key("attr")?;
                    info.bytes(b"p")?;
                    info.key("length")?;
                    info.int(pad as i64)?;
                    info.key("path")?;
                    info.list()?;
                    info.bytes(b".pad")?;
                    info.bytes(pad.to_string().as_bytes())?;
                    info.end()?;
                    info.end()?;
                }
            }
            info.end()?;
        } else {
            info.key("length")?;
            info.int(lengths.first().copied().unwrap_or(0) as i64)?;
        }
    }
    if version.v2() {
        info.key("meta version")?;
        info.int(2)?;
    }
    info.key("name")?;
    info.bytes(&name)?;
    info.key("piece length")?;
    info.int(piece_length.into())?;
    if version.v1() {
        info.key("pieces")?;
        info.bytes(&hashed.pieces)?;
    }
    if options.private {
        info.key("private")?;
        info.int(1)?;
    }
    if !options.similar.is_empty() {
        info.key("similar")?;
        info.list()?;
        for h in &options.similar {
            info.bytes(&h.0)?;
        }
        info.end()?;
    }
    info.end()?;

    let mut t = Vec::with_capacity(info.len() + 256);
    t.dict()?;
    // Old clients read only "announce"; one tracker per tier, as most clients write it.
    if let Some(first) = options.trackers.first() {
        t.key("announce")?;
        t.bytes(first.as_bytes())?;
        t.key("announce-list")?;
        t.list()?;
        for tracker in &options.trackers {
            t.list()?;
            t.bytes(tracker.as_bytes())?;
            t.end()?;
        }
        t.end()?;
    }
    if let Some(c) = options.comment {
        t.key("comment")?;
        t.bytes(c.as_bytes())?;
    }
    t.key("created by")?;
    t.bytes(b"Membrane")?;
    if let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        t.key("creation date")?;
        t.int(now.as_secs() as i64)?;
    }
    t.key("encoding")?;
    t.bytes(b"utf-8")?;
    t.key("info")?;
    t.raw(&info)?;
    if version.v2() {
        let mut layers: Vec<(&[u8; 32], &[u8])> = hashed
            .trees
            .iter()
            .filter(|t| !t.layer.is_empty())
            .filter_map(|t| Some((t.root.as_ref()?, &t.layer[..])))
            .collect();
        layers.sort_by_key(|(r, _)| *r);
        layers.dedup_by_key(|(r, _)| *r);
        t.key("piece layers")?;
        t.dict()?;
        for (root, layer) in layers {
            t.bytes(root)?;
            t.bytes(layer)?;
        }
        t.end()?;
    }
    if !options.web_seeds.is_empty() {
        t.key("url-list")?;
        t.list()?;
        for w in &options.web_seeds {
            t.bytes(w.as_bytes())?;
        }
        t.end()?;
    }
    t.end()?;

    let bytes = Bytes::from(t);
    let torrent =
        crate::meta::torrent_from_bytes(&bytes).context("the new torrent doesn't read back")?;
    Ok(CreateTorrentResult {
        torrent,
        bytes,
        output_folder,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{CreateTorrentOptions, TorrentVersion, create_torrent};
    use crate::tasks::Blocking;

    const PIECE: u32 = 32 * 1024;

    use crate::meta::sha1::sha1;

    fn data(len: u32, seed: u32) -> Vec<u8> {
        (0..len)
            .map(|i| i.wrapping_add(seed).wrapping_mul(2654435761).to_be_bytes()[1])
            .collect()
    }

    async fn pieces(path: &Path) -> Vec<u8> {
        let t = create_torrent(
            path,
            CreateTorrentOptions {
                piece_length: Some(PIECE),
                ..Default::default()
            },
            &Blocking::new(1),
        )
        .await
        .unwrap();
        // It reads back as a valid torrent.
        let bytes = t.as_bytes().unwrap();
        let back = crate::meta::torrent_from_bytes(&bytes).unwrap();
        assert_eq!(back.info_hash, t.info_hash());
        let n = back.info.lengths().total_pieces();
        (0..n)
            .flat_map(|i| back.info.get_hash(i).unwrap().to_vec())
            .collect()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn web_seeds_are_written_as_url_list() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Mirelle.bin");
        std::fs::write(&file, data(PIECE, 3)).unwrap();
        let t = create_torrent(
            &file,
            CreateTorrentOptions {
                piece_length: Some(PIECE),
                web_seeds: vec!["https://mirror.example/Mirelle.bin".into()],
                ..Default::default()
            },
            &Blocking::new(1),
        )
        .await
        .unwrap();
        let back = crate::meta::torrent_from_bytes(&t.as_bytes().unwrap()).unwrap();
        assert_eq!(back.url_list.len(), 1);
        assert_eq!(&back.url_list[0][..], b"https://mirror.example/Mirelle.bin");
    }

    // A file that ends exactly on a piece boundary got the hash of an empty extra piece:
    // one hash more than the torrent has pieces.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_of_whole_pieces_has_one_hash_per_piece() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Starfall.bin");
        let content = data(2 * PIECE, 1);
        std::fs::write(&file, &content).unwrap();

        let hashes = pieces(&file).await;
        let want: Vec<u8> = content.chunks(PIECE as usize).flat_map(sha1).collect();
        assert_eq!(hashes, want);
    }

    // Files are hashed in name order. An empty last file must not cost the last part
    // piece of the files before it its hash.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_empty_last_file_keeps_the_last_piece() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Moonforge");
        std::fs::create_dir_all(&folder).unwrap();
        let a = data(PIECE + PIECE / 2, 2);
        std::fs::write(folder.join("a.flac"), &a).unwrap();
        std::fs::write(folder.join("z.txt"), b"").unwrap();

        let hashes = pieces(&folder).await;
        let want: Vec<u8> = a.chunks(PIECE as usize).flat_map(sha1).collect();
        assert_eq!(hashes, want);
    }

    async fn make(path: &Path, version: TorrentVersion) -> crate::meta::TorrentFile {
        let t = create_torrent(
            path,
            CreateTorrentOptions {
                piece_length: Some(PIECE),
                version,
                ..Default::default()
            },
            &Blocking::new(1),
        )
        .await
        .unwrap();
        // Reading it back checks the piece layers and, for a hybrid, that both halves agree.
        crate::meta::torrent_from_bytes(&t.as_bytes().unwrap()).unwrap()
    }

    /// A folder with files of several sizes, one empty, one in a subfolder.
    fn atlas(dir: &Path) -> std::path::PathBuf {
        let folder = dir.join("Atlas");
        std::fs::create_dir_all(folder.join("maps")).unwrap();
        std::fs::write(folder.join("a.bin"), data(2 * PIECE + 100, 1)).unwrap();
        std::fs::write(folder.join("maps").join("b.bin"), data(700, 2)).unwrap();
        std::fs::write(folder.join("maps").join("c.bin"), b"").unwrap();
        std::fs::write(folder.join("z.bin"), data(PIECE, 3)).unwrap();
        folder
    }

    /// Hashes every piece from the files on disk, padding marked, as the checks do.
    fn check(info: &crate::meta::TorrentInfo, folder: &Path) -> Vec<Option<bool>> {
        let mut bytes: Vec<(u8, bool)> = Vec::new();
        for f in info.iter_file_details() {
            if f.attrs().padding {
                bytes.extend(std::iter::repeat_n((0, true), f.len as usize));
            } else {
                let d = std::fs::read(folder.join(f.filename.to_pathbuf())).unwrap();
                bytes.extend(d.into_iter().map(|b| (b, false)));
            }
        }
        (0..info.lengths().total_pieces())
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

    fn roots(t: &crate::meta::TorrentFile) -> Vec<(String, Option<[u8; 32]>)> {
        t.info
            .iter_file_details()
            .filter(|f| !f.attrs().padding)
            .map(|f| (f.filename.to_string(), f.pieces_root().copied()))
            .collect()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn v2_and_hybrid_torrents_check_out() {
        let dir = tempfile::tempdir().unwrap();
        let folder = atlas(dir.path());

        let v2 = make(&folder, TorrentVersion::V2).await;
        assert!(v2.info.is_v2() && !v2.info.is_v1());
        // a.bin is the only file bigger than a piece.
        assert_eq!(v2.piece_layers.len(), 1);
        let mut info = v2.info.clone();
        info.attach_piece_layers(v2.piece_layers.clone());
        assert!(info.has_all_piece_layers());
        let got = check(&info, &folder);
        assert!(got.iter().all(|c| *c == Some(true)), "{got:?}");

        let hybrid = make(&folder, TorrentVersion::Hybrid).await;
        assert!(hybrid.info.is_v2() && hybrid.info.is_v1());
        assert_eq!(roots(&hybrid), roots(&v2));
        assert_eq!(
            hybrid.info.lengths().total_pieces(),
            v2.info.lengths().total_pieces()
        );
        let got = check(&hybrid.info, &folder);
        assert!(got.iter().all(|c| *c == Some(true)), "{got:?}");
        // Each file starts a piece in the v1 layout too.
        let starts: Vec<u64> = hybrid
            .info
            .iter_file_details_ext()
            .filter(|f| !f.details.attrs().padding && f.details.len > 0)
            .map(|f| f.offset)
            .collect();
        assert_eq!(starts, [0, 3 * PIECE as u64, 4 * PIECE as u64]);
    }

    /// Each piece's verdict, hashed from the files on disk as the checks do.
    fn verdicts(info: &crate::meta::TorrentInfo, folder: &Path) -> Vec<crate::meta::PieceVerdict> {
        let mut bytes: Vec<(u8, bool)> = Vec::new();
        for f in info.iter_file_details() {
            if f.attrs().padding {
                bytes.extend(std::iter::repeat_n((0, true), f.len as usize));
            } else {
                let d = std::fs::read(folder.join(f.filename.to_pathbuf())).unwrap();
                bytes.extend(d.into_iter().map(|b| (b, false)));
            }
        }
        (0..info.lengths().total_pieces())
            .map(|p| {
                let mut h = info.piece_hasher();
                let start = p as usize * PIECE as usize;
                let end = (start + PIECE as usize).min(bytes.len());
                for (b, pad) in &bytes[start..end] {
                    h.update(&[*b], *pad);
                }
                info.piece_verdict(p, h)
            })
            .collect()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_hybrid_whose_halves_disagree_is_caught_only_when_checking_both() {
        use crate::meta::{PieceLayers, PieceVerdict, torrent_from_bytes};
        use bytes::Bytes;
        let dir = tempfile::tempdir().unwrap();
        let folder = atlas(dir.path());
        let made = create_torrent(
            &folder,
            CreateTorrentOptions {
                piece_length: Some(PIECE),
                version: TorrentVersion::Hybrid,
                ..Default::default()
            },
            &Blocking::new(1),
        )
        .await
        .unwrap();
        let both = |bytes: &Bytes| {
            let mut info = torrent_from_bytes(bytes).unwrap().info;
            info.attach_piece_layers(PieceLayers::from_torrent(bytes, &info).unwrap());
            info.set_check_both(true);
            info
        };
        // Honest: every piece passes both checks.
        let info = both(&made.bytes);
        assert!(
            verdicts(&info, &folder)
                .iter()
                .all(|v| *v == PieceVerdict::Good)
        );

        // A byte of a.bin changed, and the v1 hash of its first piece made to match: the
        // v2 tree still describes the old bytes.
        let path = folder.join("a.bin");
        let mut a = std::fs::read(&path).unwrap();
        let old = sha1(&a[..PIECE as usize]);
        a[10] ^= 0xff;
        std::fs::write(&path, &a).unwrap();
        let new = sha1(&a[..PIECE as usize]);
        let at = made.bytes.windows(20).position(|w| w == old).unwrap();
        let mut forged = made.bytes.to_vec();
        forged[at..at + 20].copy_from_slice(&new);
        let forged = Bytes::from(forged);
        let got = verdicts(&both(&forged), &folder);
        assert_eq!(got[0], PieceVerdict::Inconsistent);
        assert!(got[1..].iter().all(|v| *v == PieceVerdict::Good));
        // SHA-1 alone, the default: it passes.
        let mut v1_only = both(&forged);
        v1_only.set_check_both(false);
        assert_eq!(verdicts(&v1_only, &folder)[0], PieceVerdict::Good);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_single_file_v2_torrent_is_named_by_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Starfall.iso");
        std::fs::write(&file, data(3 * PIECE + 5, 4)).unwrap();
        for version in [TorrentVersion::V2, TorrentVersion::Hybrid] {
            let t = make(&file, version).await;
            assert!(!t.info.is_multi_file());
            let names: Vec<_> = roots(&t).into_iter().map(|(n, _)| n).collect();
            assert_eq!(names, ["Starfall.iso"]);
        }
        // v2 needs a piece length that is a power of two.
        let bad = create_torrent(
            &file,
            CreateTorrentOptions {
                piece_length: Some(40000),
                version: TorrentVersion::Hybrid,
                ..Default::default()
            },
            &Blocking::new(1),
        )
        .await;
        assert!(bad.is_err());
    }
}
