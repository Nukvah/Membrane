//! Where a torrent's bytes are on a web seed: each file's URL path and its place in the
//! torrent.

use std::ops::Range;

use crate::meta::TorrentInfo;

use super::{WebSeed, WebSeedKind};

#[derive(Debug)]
struct File {
    /// Bytes from the start of the torrent.
    offset: u64,
    len: u64,
    /// A padding file (BEP 47): zeroes that no server has.
    padding: bool,
    /// The path after the seed's URL, percent-encoded: `name` for one file, `name/dir/file`
    /// for several.
    path: String,
}

/// A torrent's files in order, as a web seed sees them.
#[derive(Debug)]
pub struct Layout {
    files: Vec<File>,
    multi_file: bool,
    piece_len: u64,
    total: u64,
}

/// One part of a byte range of the torrent: from one file, or zeroes.
#[derive(Debug, PartialEq, Eq)]
pub enum Part {
    /// Bytes `range` of the file at this URL.
    Http {
        url: String,
        range: Range<u64>,
    },
    Zeroes(u64),
}

fn encode(b: &[u8]) -> String {
    urlencoding::encode_binary(b).into_owned()
}

impl Layout {
    pub fn new(info: &TorrentInfo) -> Self {
        let name = encode(info.name_bytes().unwrap_or(b"torrent-content"));
        let multi_file = info.is_multi_file();
        let mut files = Vec::new();
        for f in info.iter_file_details_ext() {
            let path = if multi_file {
                let mut p = name.clone();
                for c in f.details.filename.iter_components_bytes() {
                    p.push('/');
                    p.push_str(&encode(c));
                }
                p
            } else {
                name.clone()
            };
            files.push(File {
                offset: f.offset,
                len: f.details.len,
                padding: f.details.attrs().padding,
                path,
            });
        }
        Self {
            files,
            multi_file,
            piece_len: u64::from(info.lengths().default_piece_length()),
            total: info.lengths().total_length(),
        }
    }

    pub fn piece_len(&self) -> u64 {
        self.piece_len
    }

    pub fn total(&self) -> u64 {
        self.total
    }

    /// A file's URL on a BEP 19 seed: a URL ending in `/` is a folder that holds the
    /// torrent's name; for several files any URL is that folder.
    fn file_url(&self, seed: &url::Url, path: &str) -> String {
        let base = seed.as_str();
        if base.ends_with('/') {
            format!("{base}{path}")
        } else if self.multi_file {
            format!("{base}/{path}")
        } else {
            base.to_owned()
        }
    }

    /// Torrent bytes `range` as HTTP requests (one per file it crosses) and zeroes.
    pub fn parts(&self, seed: &WebSeed, range: Range<u64>) -> Vec<Part> {
        debug_assert_eq!(seed.kind, WebSeedKind::Files);
        let mut out = Vec::new();
        let first = self
            .files
            .partition_point(|f| f.offset + f.len <= range.start);
        for f in &self.files[first..] {
            if f.offset >= range.end {
                break;
            }
            let start = range.start.max(f.offset) - f.offset;
            let end = range.end.min(f.offset + f.len) - f.offset;
            if start >= end {
                continue;
            }
            if f.padding {
                out.push(Part::Zeroes(end - start));
            } else {
                out.push(Part::Http {
                    url: self.file_url(&seed.url, &f.path),
                    range: start..end,
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::TorrentInfo;

    fn info(body: &str, pieces: usize) -> TorrentInfo {
        let mut v = format!("d{body}12:piece lengthi16e6:pieces{}:", pieces * 20).into_bytes();
        v.extend(std::iter::repeat_n(0u8, pieces * 20));
        v.push(b'e');
        TorrentInfo::from_bytes(v.into()).unwrap()
    }

    fn seed(u: &str) -> WebSeed {
        WebSeed::parse(u, WebSeedKind::Files).unwrap()
    }

    #[test]
    fn one_file() {
        let l = Layout::new(&info("6:lengthi40e4:name11:Starfall go", 3));
        assert_eq!(
            l.parts(&seed("https://m.example/pub/"), 10..30),
            [Part::Http {
                url: "https://m.example/pub/Starfall%20go".into(),
                range: 10..30
            }]
        );
        assert_eq!(
            l.parts(&seed("https://m.example/file.bin"), 0..40),
            [Part::Http {
                url: "https://m.example/file.bin".into(),
                range: 0..40
            }]
        );
    }

    #[test]
    fn several_files_with_padding() {
        let body = "5:filesl\
            d6:lengthi10e4:pathl1:a5:x.binee\
            d4:attr1:p6:lengthi6e4:pathl4:.pad1:6ee\
            d6:lengthi20e4:pathl5:y.binee\
            e4:name9:Moonforge";
        let l = Layout::new(&info(body, 3));
        assert_eq!(
            l.parts(&seed("https://m.example/t"), 5..30),
            [
                Part::Http {
                    url: "https://m.example/t/Moonforge/a/x.bin".into(),
                    range: 5..10
                },
                Part::Zeroes(6),
                Part::Http {
                    url: "https://m.example/t/Moonforge/y.bin".into(),
                    range: 0..14
                },
            ]
        );
    }
}
