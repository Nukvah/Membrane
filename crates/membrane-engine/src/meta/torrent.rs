//! .torrent files: the info dict and what comes with it, for v1 (BEP 3), v2 (BEP 52) and
//! hybrid torrents (both in one info dict).
//!
//! A v2 torrent's files each start at a piece boundary. A v2-only torrent is laid out as if
//! a padding file (BEP 47) filled the rest of each file's last piece, the last file's too, as
//! libtorrent does and hybrid torrents spell out, so the rest of the engine sees one run of
//! whole pieces either way.
//!
//! A [`TorrentInfo`] keeps the raw info dict and points into it: names and paths are
//! decoded only when asked for, so a torrent with 60,000 files costs a few bytes per file.

use std::{borrow::Cow, collections::HashSet, ops::Range, path::PathBuf};

use bytes::Bytes;
use encoding_rs::Encoding;

use super::{
    CHUNK_SIZE, Id20, Id32, Lengths, MetaError, disk_name, merkle, sha1::sha1, sha256::sha256,
};
use crate::bencode::{self, Value};

/// BEP 47 file attributes.
#[derive(serde::Serialize, serde::Deserialize, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileDetailsAttrs {
    pub symlink: bool,
    pub hidden: bool,
    pub padding: bool,
    pub executable: bool,
}

impl FileDetailsAttrs {
    fn parse(b: &[u8]) -> Self {
        let mut a = Self::default();
        for c in b {
            match c {
                b'l' => a.symlink = true,
                b'h' => a.hidden = true,
                b'p' => a.padding = true,
                b'x' => a.executable = true,
                _ => {}
            }
        }
        a
    }
}

#[derive(Debug, Clone)]
struct FileEntry {
    len: u64,
    /// Indexes into `TorrentInfo::parts`; empty for a single-file torrent (the name is used).
    parts: Range<u32>,
    attrs: FileDetailsAttrs,
    /// Where its v2 `pieces root` (32 bytes) starts in `raw`; 0 for none (v1, empty files,
    /// padding).
    root: u32,
}

/// A file in a v2 `file tree`.
struct TreeFile {
    len: u64,
    /// Indexes into the tree's own path list.
    parts: Range<u32>,
    attrs: FileDetailsAttrs,
    root: u32,
}

/// A checked info dict: at least one file, every file named, no `..`, no duplicate paths.
/// For a hybrid, the v1 and v2 parts name the same files in the same order.
#[derive(Debug, Clone)]
pub struct TorrentInfo {
    raw: Bytes,
    name: Option<Range<u32>>,
    /// The v1 SHA-1 piece hashes; `None` for a v2-only torrent.
    pieces: Option<Range<u32>>,
    /// Has a v2 `file tree` (`meta version` 2).
    v2: bool,
    private: bool,
    multi_file: bool,
    files: Vec<FileEntry>,
    /// Path components of every file, as spans of `raw`.
    parts: Vec<Range<u32>>,
    encoding: &'static Encoding,
    lengths: Lengths,
    /// BEP 38 `similar`: torrents that share files with this one.
    similar: Vec<Id20>,
    /// BEP 38 `collections` named inside the info dict, as spans of `raw`.
    collections: Vec<Range<u32>>,
    /// Once given its piece layers: they check a v2-only torrent's pieces, and answer
    /// peers' hash requests. A hybrid fetched by magnet gets them while it runs.
    pub(super) v2_check: super::piece_hash::V2Slot,
    /// A hybrid checks each piece against its v2 tree too (see `piece_hash`).
    pub(super) check_both: bool,
}

/// A parsed .torrent file.
#[derive(Debug, Clone)]
pub struct TorrentFile {
    /// The v1 info hash, or the truncated v2 one for a v2-only torrent: the id the wire,
    /// trackers and the DHT use.
    pub info_hash: Id20,
    pub info: TorrentInfo,
    /// v2 `piece layers`, checked against each file's `pieces root`.
    pub piece_layers: PieceLayers,
    /// "announce-list" flattened in order, or "announce" when that list is empty.
    pub trackers: Vec<Bytes>,
    /// Web seeds: "url-list" (BEP 19, a string or a list) and "httpseeds" (BEP 17).
    pub url_list: Vec<Bytes>,
    pub httpseeds: Vec<Bytes>,
    pub comment: Option<Bytes>,
    pub created_by: Option<Bytes>,
    pub creation_date: Option<i64>,
    /// BEP 38 `collections` outside the info dict (the info dict's are in `info`).
    pub collections: Vec<Bytes>,
}

/// All the files' paths together. A v2 file tree names a folder once for all its files, so
/// a small torrent could spell out terabytes of paths; a million files take under 200 MB.
const MAX_PATH_BYTES: usize = 256 * 1024 * 1024;

fn span(raw: &[u8], part: &[u8]) -> Range<u32> {
    let start = part.as_ptr() as usize - raw.as_ptr() as usize;
    start as u32..(start + part.len()) as u32
}

/// What a .torrent file says around its info dict.
#[derive(Debug, Clone, Default)]
pub struct AroundInfo {
    /// See [`TorrentFile::trackers`], and so on.
    pub trackers: Vec<Bytes>,
    pub url_list: Vec<Bytes>,
    pub httpseeds: Vec<Bytes>,
    pub collections: Vec<Bytes>,
}

impl AroundInfo {
    /// Reads only that much of a .torrent file: its file list, most of the work with tens of
    /// thousands of files, is stepped over unread.
    pub fn from_bytes(bytes: &Bytes) -> Result<Self, MetaError> {
        Ok(Self::of(bytes, &split_info(bytes)?.1))
    }

    fn of(bytes: &Bytes, top: &Value) -> Self {
        let mut trackers: Vec<Bytes> = top
            .get("announce-list")
            .and_then(Value::list)
            .unwrap_or_default()
            .iter()
            .filter_map(Value::list)
            .flatten()
            .filter_map(Value::bytes)
            .map(|s| bytes.slice_ref(s))
            .collect();
        if trackers.is_empty() {
            trackers.extend(top.bytes_of("announce").map(|s| bytes.slice_ref(s)));
        }
        let strings = |key: &str| -> Vec<Bytes> {
            match top.get(key) {
                Some(Value::Bytes(s)) if !s.is_empty() => vec![bytes.slice_ref(s)],
                Some(Value::List(l)) => l
                    .iter()
                    .filter_map(Value::bytes)
                    .filter(|s| !s.is_empty())
                    .map(|s| bytes.slice_ref(s))
                    .collect(),
                _ => Vec::new(),
            }
        };
        Self {
            trackers,
            url_list: strings("url-list"),
            httpseeds: strings("httpseeds"),
            collections: strings("collections"),
        }
    }
}

/// The raw info dict of a .torrent file, and everything around it, decoded.
fn split_info(bytes: &Bytes) -> Result<(&[u8], Value<'_>), MetaError> {
    if bytes.first() != Some(&b'd') {
        return Err(MetaError::NotADict);
    }
    // The info dict is stepped over here and read once by `TorrentInfo`; only the small
    // values around it are decoded.
    let mut raw_info = None;
    let mut rest = Vec::new();
    bencode::for_each_entry::<MetaError>(bytes, |k, v| {
        if k == b"info" {
            raw_info.get_or_insert(v);
        } else {
            rest.push((k, bencode::decode(v)?));
        }
        Ok(())
    })?;
    let raw_info = raw_info.ok_or(MetaError::Missing("info"))?;
    Ok((raw_info, Value::Dict(rest)))
}

/// Reads a .torrent file. Bytes after its end are ignored, as other clients do.
pub fn torrent_from_bytes(bytes: &Bytes) -> Result<TorrentFile, MetaError> {
    let (raw_info, top) = split_info(bytes)?;
    let info = TorrentInfo::from_bytes(bytes.slice_ref(raw_info))?;
    let owned = |v: Option<&[u8]>| v.map(|s| bytes.slice_ref(s));
    let around = AroundInfo::of(bytes, &top);
    let piece_layers = PieceLayers::read(bytes, top.get("piece layers"), &info)?;
    Ok(TorrentFile {
        info_hash: info.info_hash(),
        piece_layers,
        info,
        trackers: around.trackers,
        url_list: around.url_list,
        httpseeds: around.httpseeds,
        comment: owned(top.bytes_of("comment")),
        created_by: owned(top.bytes_of("created by")),
        creation_date: top.get("creation date").and_then(Value::int),
        collections: around.collections,
    })
}

impl TorrentInfo {
    /// Reads and checks a bencoded info dict (from a .torrent file or from peers).
    pub fn from_bytes(raw: Bytes) -> Result<Self, MetaError> {
        if raw.first() != Some(&b'd') {
            return Err(MetaError::NotADict);
        }
        // The file list is read one entry at a time, never as a whole tree: a torrent with
        // 60,000 files would otherwise build 60,000 dicts just to read them once.
        let mut raw_files = None;
        let mut raw_tree = None;
        let mut rest = Vec::new();
        let len = bencode::for_each_entry::<MetaError>(&raw, |k, v| {
            if k == b"files" {
                raw_files.get_or_insert(v);
            } else if k == b"file tree" {
                raw_tree.get_or_insert(v);
            } else {
                rest.push((k, bencode::decode(v)?));
            }
            Ok(())
        })?;
        if len != raw.len() {
            return Err(bencode::DecodeError::Trailing(raw.len() - len).into());
        }
        let v = Value::Dict(rest);
        let piece_length = v
            .int_of::<u32>("piece length")
            .ok_or(MetaError::Missing("piece length"))?;
        let v2 = match v.get("meta version").map(|m| m.int()) {
            None | Some(Some(1)) => false,
            Some(Some(2)) => true,
            Some(Some(n)) => return Err(MetaError::UnknownVersion(n)),
            Some(None) => return Err(MetaError::BadField("meta version")),
        };
        let pieces = v.bytes_of("pieces");
        if !v2 && pieces.is_none() {
            return Err(MetaError::Missing("pieces"));
        }
        if v2 && (piece_length < CHUNK_SIZE || !piece_length.is_power_of_two()) {
            return Err(MetaError::BadPieceLength(piece_length));
        }
        let name = v.bytes_of("name");
        let private = v.get("private").and_then(Value::int) == Some(1);

        let mut files = Vec::new();
        let mut parts = Vec::new();
        let mut multi_file = false;
        if pieces.is_some() {
            multi_file = Self::read_v1_files(&raw, &v, raw_files, &mut files, &mut parts)?;
        }
        if v2 {
            let raw_tree = raw_tree.ok_or(MetaError::Missing("file tree"))?;
            let mut tree = Vec::new();
            let mut tree_parts = Vec::new();
            walk_tree(
                &raw,
                raw_tree,
                &mut Vec::new(),
                &mut tree,
                &mut tree_parts,
                0,
            )?;
            if tree.is_empty() {
                return Err(MetaError::NoFiles);
            }
            if pieces.is_some() {
                let v1_name = name.map(|n| span(&raw, n));
                let text = |r: &Range<u32>| &raw[r.start as usize..r.end as usize];
                let mut tree_iter = tree.iter();
                let mut offset = 0u64;
                for f in files.iter_mut() {
                    if f.attrs.padding {
                        offset = offset.wrapping_add(f.len);
                        continue;
                    }
                    let t = tree_iter.next().ok_or(MetaError::HybridMismatch)?;
                    let v1_path = match (&v1_name, multi_file) {
                        (_, true) => &parts[f.parts.start as usize..f.parts.end as usize],
                        (Some(n), false) => std::slice::from_ref(n),
                        (None, false) => return Err(MetaError::HybridMismatch),
                    };
                    let tree_path = &tree_parts[t.parts.start as usize..t.parts.end as usize];
                    if t.len != f.len
                        || !v1_path.iter().map(text).eq(tree_path.iter().map(text))
                        || (f.len > 0 && !offset.is_multiple_of(piece_length as u64))
                    {
                        return Err(MetaError::HybridMismatch);
                    }
                    // A sum too big is refused below.
                    offset = offset.wrapping_add(f.len);
                    f.root = t.root;
                }
                if tree_iter.next().is_some() {
                    return Err(MetaError::HybridMismatch);
                }
            } else {
                multi_file = !(tree.len() == 1 && tree[0].parts.len() == 1);
                // Padding after the last file too, as libtorrent lays it out: its peers ask
                // for whole blocks of the last piece, padding included.
                for t in tree {
                    let rem = t.len % piece_length as u64;
                    files.push(FileEntry {
                        len: t.len,
                        parts: t.parts,
                        attrs: t.attrs,
                        root: t.root,
                    });
                    if rem != 0 {
                        files.push(FileEntry {
                            len: piece_length as u64 - rem,
                            parts: 0..0,
                            attrs: FileDetailsAttrs {
                                padding: true,
                                ..Default::default()
                            },
                            root: 0,
                        });
                    }
                }
                parts = tree_parts;
            }
        }
        // Exact sizes: with a big file list, the room a growing list leaves spare is megabytes.
        files.shrink_to_fit();
        parts.shrink_to_fit();
        let total: u64 = files
            .iter()
            .try_fold(0u64, |a, f| a.checked_add(f.len))
            .ok_or(MetaError::TooManyPieces)?;
        let lengths = Lengths::new(total, piece_length)?;
        // Extra hashes are ignored, like libtorrent does; too few can't work.
        if let Some(pieces) = pieces
            && (!pieces.len().is_multiple_of(20)
                || pieces.len() < lengths.total_pieces() as usize * 20)
        {
            return Err(MetaError::BadField("pieces"));
        }

        let mut detect = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
        if let Some(n) = name {
            detect.feed(n, false);
        }
        for p in &parts {
            detect.feed(&raw[p.start as usize..p.end as usize], false);
        }
        let encoding = detect.guess(None, chardetng::Utf8Detection::Allow);

        // BEP 38. Odd entries (not 20 bytes, empty names) are skipped, not an error.
        let similar = v
            .get("similar")
            .and_then(Value::list)
            .unwrap_or_default()
            .iter()
            .filter_map(Value::bytes)
            .filter_map(|b| <[u8; 20]>::try_from(b).ok().map(Id20))
            .collect();
        let collections = v
            .get("collections")
            .and_then(Value::list)
            .unwrap_or_default()
            .iter()
            .filter_map(Value::bytes)
            .filter(|b| !b.is_empty())
            .map(|b| span(&raw, b))
            .collect();

        let info = Self {
            name: name.map(|n| span(&raw, n)),
            pieces: pieces.map(|p| span(&raw, p)),
            v2,
            raw,
            private,
            multi_file,
            files,
            parts,
            encoding,
            lengths,
            similar,
            collections,
            v2_check: Default::default(),
            check_both: false,
        };
        info.check_paths()?;
        Ok(info)
    }

    /// The v1 file list ("length" or "files") into `files` and `parts`; true for a folder.
    fn read_v1_files(
        raw: &Bytes,
        v: &Value,
        raw_files: Option<&[u8]>,
        files: &mut Vec<FileEntry>,
        parts: &mut Vec<Range<u32>>,
    ) -> Result<bool, MetaError> {
        let attrs = |d: &Value| FileDetailsAttrs::parse(d.bytes_of("attr").unwrap_or_default());
        Ok(match (v.get("length"), raw_files) {
            (Some(len), None) => {
                let len = len
                    .int()
                    .and_then(|n| u64::try_from(n).ok())
                    .ok_or(MetaError::BadField("length"))?;
                files.push(FileEntry {
                    len,
                    parts: 0..0,
                    attrs: attrs(v),
                    root: 0,
                });
                false
            }
            (None, Some(list)) => {
                if list.first() != Some(&b'l') {
                    return Err(MetaError::BadField("files"));
                }
                bencode::for_each_item::<MetaError>(list, |item| {
                    let f = &bencode::decode(item)?;
                    let len = f
                        .int_of::<u64>("length")
                        .ok_or(MetaError::BadField("files.length"))?;
                    let path = f
                        .get("path")
                        .and_then(Value::list)
                        .ok_or(MetaError::BadField("files.path"))?;
                    let start = parts.len() as u32;
                    for p in path {
                        parts.push(span(
                            raw,
                            p.bytes().ok_or(MetaError::BadField("files.path"))?,
                        ));
                    }
                    files.push(FileEntry {
                        len,
                        parts: start..parts.len() as u32,
                        attrs: attrs(f),
                        root: 0,
                    });
                    Ok(())
                })?;
                if files.is_empty() {
                    return Err(MetaError::NoFiles);
                }
                true
            }
            _ => return Err(MetaError::BothSingleAndMulti),
        })
    }

    fn check_paths(&self) -> Result<(), MetaError> {
        let mut path_bytes = 0;
        for f in self.iter_file_details() {
            let parts = f.filename.iter_components_bytes();
            path_bytes += parts.map(<[u8]>::len).sum::<usize>();
            if path_bytes > MAX_PATH_BYTES {
                return Err(MetaError::PathsTooLong);
            }
        }
        // A hash of each path rather than the path: megabytes with tens of thousands of files.
        let hasher = std::collections::hash_map::RandomState::new();
        let mut seen: Vec<(u64, u32)> = Vec::with_capacity(self.files.len());
        for (i, f) in self.iter_file_details().enumerate() {
            let mut any = false;
            // As they will be used: a legacy encoding may have a `\` byte inside a letter.
            for part in f.filename.iter_components() {
                any |= !matches!(&*part, "" | ".");
                if part == ".." {
                    return Err(MetaError::PathTraversal);
                }
                if part.contains(['/', '\\']) {
                    return Err(MetaError::SeparatorInName);
                }
            }
            if !any {
                return Err(MetaError::FileNoName);
            }
            // Padding files are never written, and two of one length share a name.
            if f.attrs().padding {
                continue;
            }
            let p = f.filename.to_pathbuf();
            if p.as_os_str().is_empty() {
                return Err(MetaError::FileNoName);
            }
            seen.push((std::hash::BuildHasher::hash_one(&hasher, &p), i as u32));
        }
        seen.sort_unstable();
        // The same hash twice is the same path twice, all but never by chance: those are compared.
        for same in seen.chunk_by(|a, b| a.0 == b.0).filter(|s| s.len() > 1) {
            let mut paths = HashSet::new();
            for f in same.iter().filter_map(|s| self.file_details(s.1 as usize)) {
                if !paths.insert(f.filename.to_pathbuf()) {
                    return Err(MetaError::DuplicateFilenames);
                }
            }
        }
        Ok(())
    }

    fn bytes(&self, r: &Range<u32>) -> &[u8] {
        &self.raw[r.start as usize..r.end as usize]
    }

    /// The info dict exactly as written; its SHA-1 is the info hash.
    pub fn raw_bytes(&self) -> &Bytes {
        &self.raw
    }

    /// The v1 info hash (SHA-1 of the info dict), or the truncated v2 one for a v2-only
    /// torrent.
    pub fn info_hash(&self) -> Id20 {
        match self.pieces {
            Some(_) => Id20(sha1(&self.raw)),
            None => Id32(sha256(&self.raw)).truncate(),
        }
    }

    /// The v2 info hash (SHA-256 of the info dict), for v2 and hybrid torrents.
    pub fn info_hash_v2(&self) -> Option<Id32> {
        self.v2.then(|| Id32(sha256(&self.raw)))
    }

    /// Has v1 SHA-1 piece hashes (v1 and hybrid torrents).
    pub fn is_v1(&self) -> bool {
        self.pieces.is_some()
    }

    /// Has a v2 file tree (v2 and hybrid torrents).
    pub fn is_v2(&self) -> bool {
        self.v2
    }

    /// v1, v2 only, or hybrid (both).
    pub fn version(&self) -> super::TorrentVersion {
        match (self.is_v1(), self.v2) {
            (true, true) => super::TorrentVersion::Hybrid,
            (false, true) => super::TorrentVersion::V2,
            _ => super::TorrentVersion::V1,
        }
    }

    /// The name as written (not decoded), for web seed URLs.
    pub fn name_bytes(&self) -> Option<&[u8]> {
        self.name.as_ref().map(|n| self.bytes(n))
    }

    pub fn name(&self) -> Option<Cow<'_, str>> {
        self.name
            .as_ref()
            .map(|n| self.encoding.decode(self.bytes(n)).0)
            .filter(|n| !n.is_empty())
    }

    pub fn name_or_else<'a, D: Into<Cow<'a, str>>>(
        &'a self,
        default: impl Fn() -> D,
    ) -> Cow<'a, str> {
        self.name().unwrap_or_else(|| default().into())
    }

    pub fn lengths(&self) -> &Lengths {
        &self.lengths
    }

    pub fn private(&self) -> bool {
        self.private
    }

    /// Files in a folder ("files"), not one file ("length").
    pub fn is_multi_file(&self) -> bool {
        self.multi_file
    }

    /// Torrents that share files with this one (BEP 38 `similar`).
    pub fn similar(&self) -> &[Id20] {
        &self.similar
    }

    /// The collections this torrent belongs to, named in its info dict (BEP 38).
    pub fn collections(&self) -> impl Iterator<Item = &[u8]> + '_ {
        self.collections.iter().map(|r| self.bytes(r))
    }

    /// The SHA-1 piece `piece` must have; `None` for a v2-only torrent.
    pub fn get_hash(&self, piece: u32) -> Option<&[u8]> {
        let start = self.pieces.as_ref()?.start as usize + piece as usize * 20;
        (piece < self.lengths.total_pieces()).then(|| &self.raw[start..start + 20])
    }

    pub fn compare_hash(&self, piece: u32, hash: [u8; 20]) -> Option<bool> {
        Some(self.get_hash(piece)? == hash)
    }

    /// Always at least one file.
    pub fn iter_file_details(&self) -> impl Iterator<Item = FileDetails<'_>> {
        self.files.iter().map(move |f| FileDetails {
            filename: FileName {
                info: self,
                entry: f,
            },
            len: f.len,
        })
    }

    /// One file of the list, padding included, by index.
    pub(super) fn file_details(&self, idx: usize) -> Option<FileDetails<'_>> {
        let f = self.files.get(idx)?;
        Some(FileDetails {
            filename: FileName {
                info: self,
                entry: f,
            },
            len: f.len,
        })
    }

    /// The root of file `idx`'s v2 Merkle tree: the same bytes give the same root in any
    /// torrent, whatever its piece length. `None` for v1 torrents, padding and empty files.
    pub fn pieces_root_of(&self, idx: usize) -> Option<[u8; 32]> {
        self.pieces_root_ref(idx).copied()
    }

    pub(crate) fn pieces_root_ref(&self, idx: usize) -> Option<&[u8; 32]> {
        self.file_details(idx)?.pieces_root()
    }

    /// The bytes of the torrent's files, padding left out.
    pub fn files_length(&self) -> u64 {
        self.files
            .iter()
            .filter(|f| !f.attrs.padding)
            .map(|f| f.len)
            .sum()
    }

    pub fn iter_file_lengths(&self) -> impl Iterator<Item = u64> + '_ {
        self.files.iter().map(|f| f.len)
    }

    /// Files with their offset in the torrent and the pieces that hold them.
    pub fn iter_file_details_ext(&self) -> impl Iterator<Item = FileDetailsExt<'_>> {
        self.iter_file_details().scan(0u64, move |at, details| {
            let offset = *at;
            *at += details.len;
            Some(FileDetailsExt {
                pieces: self.lengths.iter_pieces_within_offset(offset, details.len),
                details,
                offset,
            })
        })
    }
}

/// Reads a v2 `file tree` (or a folder in it) into `out`, depth first in the order written.
/// A file is a key whose value holds only the empty key; anything else with a dict is a
/// folder.
fn walk_tree(
    raw: &[u8],
    dict: &[u8],
    path: &mut Vec<Range<u32>>,
    out: &mut Vec<TreeFile>,
    parts: &mut Vec<Range<u32>>,
    depth: u32,
) -> Result<(), MetaError> {
    const BAD: MetaError = MetaError::BadField("file tree");
    if depth > 64 || dict.first() != Some(&b'd') {
        return Err(BAD);
    }
    bencode::for_each_entry::<MetaError>(dict, |k, v| {
        if k.is_empty() || v.first() != Some(&b'd') {
            return Err(BAD);
        }
        let (mut leaf, mut other) = (None, false);
        bencode::for_each_entry::<MetaError>(v, |k, v| {
            if k.is_empty() {
                leaf.get_or_insert(v);
            } else {
                other = true;
            }
            Ok(())
        })?;
        path.push(span(raw, k));
        match (leaf, other) {
            (Some(leaf), false) => {
                let f = bencode::decode(leaf)?;
                let len = f
                    .int_of::<u64>("length")
                    .ok_or(MetaError::BadField("file tree length"))?;
                let root = match f.bytes_of("pieces root") {
                    _ if len == 0 => 0,
                    Some(r) if r.len() == 32 => span(raw, r).start,
                    _ => return Err(MetaError::BadField("pieces root")),
                };
                let start = parts.len() as u32;
                parts.extend(path.iter().cloned());
                out.push(TreeFile {
                    len,
                    parts: start..parts.len() as u32,
                    attrs: FileDetailsAttrs::parse(f.bytes_of("attr").unwrap_or_default()),
                    root,
                });
            }
            (None, _) => walk_tree(raw, v, path, out, parts, depth + 1)?,
            (Some(_), true) => return Err(BAD),
        }
        path.pop();
        Ok(())
    })?;
    Ok(())
}

/// A v2 torrent's `piece layers`: for each file bigger than a piece, the SHA-256 of each of
/// its pieces, keyed by the file's `pieces root`. A file that fits in one piece has none (its
/// root is its piece's hash).
#[derive(Debug, Clone, Default)]
pub struct PieceLayers {
    /// By root.
    layers: Vec<PieceLayer>,
}

/// One file's piece layer, with the few nodes of its tree that answering peers' hash
/// requests needs most (see [`merkle::UPPER_FROM`]).
#[derive(Debug, Clone)]
pub(super) struct PieceLayer {
    pub root: [u8; 32],
    pub hashes: Bytes,
    pub upper: Box<[[u8; 32]]>,
}

impl PieceLayers {
    /// Keeps the layers of `info`'s files, each checked against the file's root. A layer
    /// that is missing can come from peers later; one that is wrong refuses the torrent.
    pub(super) fn read(
        bytes: &Bytes,
        v: Option<&Value>,
        info: &TorrentInfo,
    ) -> Result<Self, MetaError> {
        let mut layers = Vec::new();
        let (Some(v), true) = (v, info.is_v2()) else {
            return Ok(Self { layers });
        };
        let given: std::collections::HashMap<&[u8], &[u8]> = v
            .dict()
            .ok_or(MetaError::BadField("piece layers"))?
            .iter()
            .filter_map(|(k, v)| Some((*k, v.bytes()?)))
            .collect();
        let piece_length = info.lengths().default_piece_length();
        let mut seen = HashSet::new();
        for f in info.iter_file_details() {
            let Some(root) = f.pieces_root() else {
                continue;
            };
            if f.len <= piece_length as u64 || !seen.insert(root) {
                continue;
            }
            let Some(layer) = given.get(&root[..]) else {
                continue;
            };
            let want = f.len.div_ceil(piece_length as u64) as usize * merkle::HASH_LEN;
            let bad = || MetaError::BadPieceLayer(f.filename.to_string());
            if layer.len() != want {
                return Err(bad());
            }
            let pad = merkle::zero_root(merkle::piece_levels(piece_length));
            let (got, upper) = merkle::layer_tree(layer, pad);
            if got != *root {
                return Err(bad());
            }
            layers.push(PieceLayer {
                root: *root,
                hashes: bytes.slice_ref(layer),
                upper: upper.into(),
            });
        }
        layers.shrink_to_fit();
        layers.sort_unstable_by_key(|l| l.root);
        Ok(Self { layers })
    }

    /// The piece layer of the file whose tree has this root.
    pub fn get(&self, root: &[u8; 32]) -> Option<&Bytes> {
        self.layer(root).map(|l| &l.hashes)
    }

    pub(super) fn layer(&self, root: &[u8; 32]) -> Option<&PieceLayer> {
        self.layers
            .binary_search_by_key(root, |l| l.root)
            .ok()
            .map(|i| &self.layers[i])
    }

    pub fn len(&self) -> usize {
        self.layers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }
}

pub struct FileDetails<'a> {
    pub filename: FileName<'a>,
    pub len: u64,
}

impl<'a> FileDetails<'a> {
    pub fn attrs(&self) -> FileDetailsAttrs {
        self.filename.entry.attrs
    }

    /// The root of the file's v2 Merkle tree; `None` for v1 torrents, empty files and padding.
    pub fn pieces_root(&self) -> Option<&'a [u8; 32]> {
        self.filename.pieces_root()
    }
}

pub struct FileDetailsExt<'a> {
    pub details: FileDetails<'a>,
    /// Bytes from the start of the torrent.
    pub offset: u64,
    /// The pieces that hold some of it.
    pub pieces: Range<u32>,
}

impl FileDetailsExt<'_> {
    pub fn pieces_usize(&self) -> Range<usize> {
        self.pieces.start as usize..self.pieces.end as usize
    }
}

/// A file's path inside the torrent, decoded on demand.
#[derive(Clone, Copy)]
pub struct FileName<'a> {
    info: &'a TorrentInfo,
    entry: &'a FileEntry,
}

impl<'a> FileName<'a> {
    fn pieces_root(&self) -> Option<&'a [u8; 32]> {
        let at = self.entry.root as usize;
        (at != 0).then(|| {
            self.info.raw[at..at + 32]
                .try_into()
                .expect("checked when read")
        })
    }

    pub fn iter_components_bytes(&self) -> impl Iterator<Item = &'a [u8]> + use<'a> {
        let info = self.info;
        let parts = &info.parts[self.entry.parts.start as usize..self.entry.parts.end as usize];
        // v2 padding has no name of its own; a v1 single file is named by the torrent's name.
        let fallback = if !parts.is_empty() {
            None
        } else if self.entry.attrs.padding {
            Some(&b".pad"[..])
        } else if !info.multi_file {
            Some(
                info.name
                    .as_ref()
                    .map_or(&b"torrent-content"[..], |n| info.bytes(n)),
            )
        } else {
            None
        };
        fallback
            .into_iter()
            .chain(parts.iter().map(move |p| info.bytes(p)))
    }

    /// Decoded with the torrent's detected encoding; bad bytes become U+FFFD.
    pub fn iter_components(&self) -> impl Iterator<Item = Cow<'a, str>> + use<'a> {
        let enc = self.info.encoding;
        self.iter_components_bytes().map(move |p| enc.decode(p).0)
    }

    pub fn to_vec(&self) -> Vec<String> {
        self.iter_components().map(Cow::into_owned).collect()
    }

    /// Where the file goes on disk, inside the torrent's folder.
    pub fn to_pathbuf(&self) -> PathBuf {
        self.iter_components()
            .filter(|c| !matches!(&**c, "" | "."))
            .map(|c| disk_name(&c).into_owned())
            .collect()
    }
}

impl std::fmt::Display for FileName<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (i, c) in self.iter_components().enumerate() {
            if i > 0 {
                write!(f, "{}", std::path::MAIN_SEPARATOR)?;
            }
            f.write_str(&c)?;
        }
        Ok(())
    }
}

impl std::fmt::Debug for FileName<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An info dict with the given body (without "piece length"/"pieces"), pieces of 32 KiB.
    fn info(body: &str, total: u64) -> Vec<u8> {
        let n = total.div_ceil(32768) as usize;
        let mut v = format!("d{body}12:piece lengthi32768e6:pieces{}:", n * 20).into_bytes();
        v.extend(std::iter::repeat_n(7u8, n * 20));
        v.push(b'e');
        v
    }

    fn file(top: &str, info: &[u8], tail: &str) -> Bytes {
        let mut v = format!("d{top}4:info").into_bytes();
        v.extend_from_slice(info);
        v.extend_from_slice(format!("e{tail}").as_bytes());
        v.into()
    }

    #[test]
    fn single_file() {
        let i = info("6:lengthi40000e4:name12:Starfall.iso", 40000);
        let t = torrent_from_bytes(&file("8:announce22:http://tracker.example", &i, "")).unwrap();
        assert_eq!(t.info_hash, Id20(sha1(&i)));
        assert_eq!(t.info.raw_bytes().as_ref(), &i[..]);
        assert_eq!(t.trackers, [Bytes::from_static(b"http://tracker.example")]);
        assert_eq!(t.info.name().as_deref(), Some("Starfall.iso"));
        assert!(!t.info.is_multi_file() && !t.info.private());
        let files: Vec<_> = t
            .info
            .iter_file_details()
            .map(|f| (f.filename.to_vec(), f.len))
            .collect();
        assert_eq!(files, [(vec!["Starfall.iso".to_string()], 40000)]);
        assert_eq!(t.info.lengths().total_pieces(), 2);
        assert_eq!(t.info.compare_hash(1, [7; 20]), Some(true));
        assert_eq!(t.info.compare_hash(2, [7; 20]), None);
    }

    #[test]
    fn web_seeds_as_a_string_or_a_list() {
        let i = info("6:lengthi40000e4:name12:Starfall.iso", 40000);
        let t = torrent_from_bytes(&file(
            "9:httpseedsl21:http://seed.example/s0:e8:url-list21:https://m.example/pub",
            &i,
            "",
        ))
        .unwrap();
        assert_eq!(t.url_list, [Bytes::from_static(b"https://m.example/pub")]);
        assert_eq!(t.httpseeds, [Bytes::from_static(b"http://seed.example/s")]);
    }

    #[test]
    fn folder_with_padding_and_tiers() {
        let i = info(
            "5:filesld6:lengthi100e4:pathl1:a5:x.binee\
             d4:attr1:p6:lengthi32668e4:pathl4:.pad5:32668eed6:lengthi10e4:pathl5:y.bineee\
             4:name9:Moonforge7:privatei1e",
            32778,
        );
        let top = "13:announce-listll5:http1el5:http2ee";
        // Trailing bytes after the file are ignored.
        let t = torrent_from_bytes(&file(top, &i, "\n")).unwrap();
        assert_eq!(t.trackers.len(), 2);
        assert!(t.info.is_multi_file() && t.info.private());
        let f: Vec<_> = t
            .info
            .iter_file_details_ext()
            .map(|f| {
                (
                    f.details.filename.to_pathbuf(),
                    f.offset,
                    f.pieces,
                    f.details.attrs().padding,
                )
            })
            .collect();
        assert_eq!(f[0], (PathBuf::from("a").join("x.bin"), 0, 0..1, false));
        assert!(f[1].3);
        assert_eq!(f[2], (PathBuf::from("y.bin"), 32768, 1..2, false));
    }

    #[test]
    fn first_of_a_repeated_key_wins_and_junk_inside_is_refused() {
        // A file list and an info dict given twice: the first is used, as before.
        let i = info(
            "5:filesld6:lengthi10e4:pathl5:a.bineee5:filesld6:lengthi99e4:pathl5:b.bineee4:name1:x",
            10,
        );
        let t = torrent_from_bytes(&file("4:infoi1e", &i, "")).unwrap_err();
        assert!(t.to_string().contains("dict"), "{t}");
        let mut twice = b"d4:info".to_vec();
        twice.extend_from_slice(&i);
        twice.extend_from_slice(b"4:infodee");
        let t = torrent_from_bytes(&twice.into()).unwrap();
        let names: Vec<_> = t
            .info
            .iter_file_details()
            .map(|f| f.filename.to_pathbuf())
            .collect();
        assert_eq!(names, [PathBuf::from("a.bin")]);

        // An entry of the file list that isn't a dict, and bytes after the info dict's end.
        let bad = info("5:filesli1ee4:name1:x", 1);
        assert!(TorrentInfo::from_bytes(bad.into()).is_err());
        let mut junk = info("6:lengthi1e4:name1:x", 1);
        junk.push(b'x');
        assert!(TorrentInfo::from_bytes(junk.into()).is_err());
    }

    #[test]
    fn decodes_legacy_encodings() {
        // "Mirelle" in Shift-JIS katakana: ミレル
        let name = [0x83, 0x7e, 0x83, 0x8c, 0x83, 0x8b];
        let mut body = b"6:lengthi5e4:name6:".to_vec();
        body.extend_from_slice(&name);
        let n = 20;
        let mut i = b"d".to_vec();
        i.extend_from_slice(&body);
        i.extend_from_slice(format!("12:piece lengthi32768e6:pieces{n}:").as_bytes());
        i.extend(std::iter::repeat_n(0u8, n));
        i.push(b'e');
        let t = TorrentInfo::from_bytes(i.into()).unwrap();
        assert_eq!(t.name().as_deref(), Some("ミレル"));
    }

    #[test]
    fn a_backslash_byte_inside_a_letter_is_no_separator() {
        // ソ in Shift-JIS is 0x83 0x5C, and 0x5C alone is a backslash.
        let mut body = b"5:filesld6:lengthi5e4:pathl6:".to_vec();
        body.extend_from_slice(&[0x83, 0x5c, 0x83, 0x8c, 0x83, 0x8b]);
        body.extend_from_slice(b"eee4:name8:");
        body.extend_from_slice(&[0x83, 0x7e, 0x83, 0x8c, 0x83, 0x8b, 0x83, 0x8c]);
        let mut i = b"d".to_vec();
        i.extend_from_slice(&body);
        i.extend_from_slice(b"12:piece lengthi32768e6:pieces20:");
        i.extend([0u8; 20]);
        i.push(b'e');
        let t = TorrentInfo::from_bytes(i.into()).unwrap();
        let f = t.iter_file_details().next().unwrap();
        assert_eq!(f.filename.to_pathbuf(), PathBuf::from("ソレル"));
    }

    #[test]
    fn a_long_folder_name_cannot_be_repeated_without_end() {
        // One folder of 1 MB, a file tree of 300 files in it: 300 MB of paths.
        let folder = "x".repeat(1 << 20);
        let mut tree = format!("d{}:{folder}d", folder.len());
        for n in 0..300 {
            tree += &format!(
                "3:{n:03}d0:d6:lengthi1e11:pieces root32:{}ee",
                "r".repeat(32)
            );
        }
        tree += "ee";
        let info = format!("d9:file tree{tree}12:meta versioni2e4:name1:x12:piece lengthi16384ee");
        let e = TorrentInfo::from_bytes(info.into_bytes().into()).unwrap_err();
        assert!(matches!(e, MetaError::PathsTooLong), "{e}");
    }

    #[test]
    fn refuses_broken_ones() {
        let bad = |body: &str, total| {
            TorrentInfo::from_bytes(info(body, total).into())
                .unwrap_err()
                .to_string()
        };
        assert!(bad("5:filesld6:lengthi1e4:pathl2:..eee4:name1:x", 1).contains("traversal"));
        let e = bad("5:filesld6:lengthi1e4:pathl3:a/beee4:name1:x", 1);
        assert!(e.contains("separator"), "{e}");
        assert!(
            bad(
                "5:filesld6:lengthi1e4:pathl1:aeed6:lengthi1e4:pathl1:aeee4:name1:x",
                2
            )
            .contains("duplicate")
        );
        assert!(bad("5:filesle4:name1:x", 1).contains("no files"));
        assert!(bad("5:filesld6:lengthi1e4:pathleee4:name1:x", 1).contains("no name"));
        assert!(bad("5:filesld6:lengthi1e4:pathl0:1:.eee4:name1:x", 1).contains("no name"));
        assert!(bad("6:lengthi0e4:name1:x", 1).contains("0 length"));
        assert!(bad("5:filesld6:lengthi1e4:pathl1:aeee6:lengthi1e4:name1:x", 1).contains("both"));
        // 20 bytes of hashes for a torrent of two pieces.
        assert!(bad("6:lengthi40000e4:name1:x", 1).contains("pieces"));
        // One hash too many is fine.
        assert!(TorrentInfo::from_bytes(info("6:lengthi10e4:name1:x", 40000).into()).is_ok());
        assert!(torrent_from_bytes(&Bytes::from_static(b"d8:announce1:xe")).is_err());
        assert!(torrent_from_bytes(&Bytes::from_static(b"le")).is_err());
    }
}
