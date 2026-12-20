//! .torrent files (BEP 3, v1): the info dict, and what comes with it.
//!
//! A [`TorrentInfo`] keeps the raw info dict and points into it: names and paths are
//! decoded only when asked for, so a torrent with 60,000 files costs a few bytes per file.

use std::{borrow::Cow, collections::HashSet, ops::Range, path::PathBuf};

use bytes::Bytes;
use encoding_rs::Encoding;

use super::{Id20, Lengths, MetaError, sha1::sha1};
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
}

/// A checked info dict: at least one file, every file named, no `..`, no duplicate paths.
#[derive(Debug, Clone)]
pub struct TorrentInfo {
    raw: Bytes,
    name: Option<Range<u32>>,
    pieces: Range<u32>,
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
}

/// A parsed .torrent file.
#[derive(Debug, Clone)]
pub struct TorrentFile {
    pub info_hash: Id20,
    pub info: TorrentInfo,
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

fn span(raw: &[u8], part: &[u8]) -> Range<u32> {
    let start = part.as_ptr() as usize - raw.as_ptr() as usize;
    start as u32..(start + part.len()) as u32
}

/// Reads a .torrent file. Bytes after its end are ignored, as other clients do.
pub fn torrent_from_bytes(bytes: &Bytes) -> Result<TorrentFile, MetaError> {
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
    let top = Value::Dict(rest);
    let raw_info = raw_info.ok_or(MetaError::Missing("info"))?;
    let info = TorrentInfo::from_bytes(bytes.slice_ref(raw_info))?;
    let owned = |v: Option<&[u8]>| v.map(|s| bytes.slice_ref(s));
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
        trackers.extend(owned(top.bytes_of("announce")));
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
    Ok(TorrentFile {
        info_hash: info.info_hash(),
        info,
        trackers,
        url_list: strings("url-list"),
        httpseeds: strings("httpseeds"),
        comment: owned(top.bytes_of("comment")),
        created_by: owned(top.bytes_of("created by")),
        creation_date: top.get("creation date").and_then(Value::int),
        collections: strings("collections"),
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
        let mut rest = Vec::new();
        let len = bencode::for_each_entry::<MetaError>(&raw, |k, v| {
            if k == b"files" {
                if raw_files.is_none() {
                    raw_files = Some(v);
                }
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
        let pieces = v.bytes_of("pieces").ok_or(MetaError::Missing("pieces"))?;
        let name = v.bytes_of("name");
        let private = v.get("private").and_then(Value::int) == Some(1);

        let mut files = Vec::new();
        let mut parts = Vec::new();
        let attrs = |d: &Value| FileDetailsAttrs::parse(d.bytes_of("attr").unwrap_or_default());
        let multi_file = match (v.get("length"), raw_files) {
            (Some(len), None) => {
                let len = len
                    .int()
                    .and_then(|n| u64::try_from(n).ok())
                    .ok_or(MetaError::BadField("length"))?;
                files.push(FileEntry {
                    len,
                    parts: 0..0,
                    attrs: attrs(&v),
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
                            &raw,
                            p.bytes().ok_or(MetaError::BadField("files.path"))?,
                        ));
                    }
                    files.push(FileEntry {
                        len,
                        parts: start..parts.len() as u32,
                        attrs: attrs(f),
                    });
                    Ok(())
                })?;
                if files.is_empty() {
                    return Err(MetaError::NoFiles);
                }
                true
            }
            _ => return Err(MetaError::BothSingleAndMulti),
        };
        // Exact sizes: with a big file list, the room a growing list leaves spare is megabytes.
        files.shrink_to_fit();
        parts.shrink_to_fit();
        let total: u64 = files
            .iter()
            .try_fold(0u64, |a, f| a.checked_add(f.len))
            .ok_or(MetaError::TooManyPieces)?;
        let lengths = Lengths::new(total, piece_length)?;
        // Extra hashes are ignored, like libtorrent does; too few can't work.
        if !pieces.len().is_multiple_of(20) || pieces.len() < lengths.total_pieces() as usize * 20 {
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
            pieces: span(&raw, pieces),
            raw,
            private,
            multi_file,
            files,
            parts,
            encoding,
            lengths,
            similar,
            collections,
        };
        info.check_paths()?;
        Ok(info)
    }

    fn check_paths(&self) -> Result<(), MetaError> {
        let mut seen = HashSet::new();
        for f in self.iter_file_details() {
            let mut any = false;
            for part in f.filename.iter_components_bytes() {
                any = true;
                if part == b".." {
                    return Err(MetaError::PathTraversal);
                }
                if part.contains(&b'/') || part.contains(&b'\\') {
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
            if !seen.insert(p) {
                return Err(MetaError::DuplicateFilenames);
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

    pub fn info_hash(&self) -> Id20 {
        Id20(sha1(&self.raw))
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

    /// The SHA-1 piece `piece` must have.
    pub fn get_hash(&self, piece: u32) -> Option<&[u8]> {
        let start = self.pieces.start as usize + piece as usize * 20;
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

pub struct FileDetails<'a> {
    pub filename: FileName<'a>,
    pub len: u64,
}

impl FileDetails<'_> {
    pub fn attrs(&self) -> FileDetailsAttrs {
        self.filename.entry.attrs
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
    pub fn iter_components_bytes(&self) -> impl Iterator<Item = &'a [u8]> + use<'a> {
        let info = self.info;
        let single = (!info.multi_file).then(|| {
            info.name
                .as_ref()
                .map_or(&b"torrent-content"[..], |n| info.bytes(n))
        });
        let parts = &info.parts[self.entry.parts.start as usize..self.entry.parts.end as usize];
        single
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

    pub fn to_pathbuf(&self) -> PathBuf {
        self.iter_components().map(|c| c.into_owned()).collect()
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
