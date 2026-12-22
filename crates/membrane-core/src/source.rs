//! Where a torrent comes from: a magnet link, an http(s) URL, a .torrent file or its bytes.

use std::path::PathBuf;

use anyhow::Context;
use membrane_engine::meta::Magnet;
use membrane_engine::session::{AddFrom, MAX_TORRENT_FILE};

#[derive(Debug, Clone)]
pub enum Source {
    /// `magnet:` or `http(s)://` link.
    Link(String),
    /// A `.torrent` file on disk.
    File(PathBuf),
    /// The contents of a `.torrent` file.
    Bytes(bytes::Bytes),
}

impl Source {
    /// Reads what a user pasted, typed or dropped. Accepts magnet links, http(s) links,
    /// bare info hashes (40 hex or 32 base32 characters), `file://` URLs and paths to
    /// `.torrent` files. Surrounding whitespace and quotes are ignored.
    pub fn parse(text: &str) -> Option<Self> {
        let t = text.trim().trim_matches(|c| c == '"' || c == '\'').trim();
        if t.is_empty() {
            return None;
        }
        let lower = t.to_ascii_lowercase();
        if lower.starts_with("magnet:?") {
            return Some(Self::Link(t.to_owned()));
        }
        if lower.starts_with("http://") || lower.starts_with("https://") {
            return Some(Self::Link(t.to_owned()));
        }
        let is_hash = (t.len() == 40 && t.chars().all(|c| c.is_ascii_hexdigit()))
            || (t.len() == 32
                && t.chars()
                    .all(|c| matches!(c, 'a'..='z' | 'A'..='Z' | '2'..='7')));
        if is_hash {
            return Some(Self::Link(format!("magnet:?xt=urn:btih:{t}")));
        }
        let path = match t.strip_prefix("file://") {
            Some(rest) => PathBuf::from(percent_decode(rest)),
            None => PathBuf::from(t),
        };
        let is_torrent = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("torrent"));
        is_torrent.then_some(Self::File(path))
    }

    pub fn is_magnet(&self) -> bool {
        matches!(self, Self::Link(l) if l.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("magnet:")))
    }

    /// Short name for messages and placeholder rows.
    pub fn label(&self) -> String {
        match self {
            Self::Link(l) if self.is_magnet() => Magnet::parse(l)
                .ok()
                .and_then(|m| m.name)
                .unwrap_or_else(|| "Magnet link".into()),
            Self::Link(l) => l.rsplit('/').next().unwrap_or(l).to_owned(),
            Self::File(p) => p
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string()),
            Self::Bytes(_) => "torrent".into(),
        }
    }

    /// A magnet link's info hash (a v2-only link's cut to 20 bytes), in hex as
    /// [`crate::TorrentRow::info_hash`] has it.
    pub fn magnet_hash(&self) -> Option<String> {
        match self {
            Self::Link(l) if self.is_magnet() => {
                Magnet::parse(l).ok().map(|m| m.info_hash().as_string())
            }
            _ => None,
        }
    }

    /// The trackers a magnet link names (`tr=`).
    pub fn magnet_trackers(&self) -> Vec<String> {
        match self {
            Self::Link(l) if self.is_magnet() => {
                Magnet::parse(l).map(|m| m.trackers).unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }

    /// The web seeds (`ws=`) a magnet link names.
    pub fn magnet_web_seeds(&self) -> Vec<String> {
        match self {
            Self::Link(l) if self.is_magnet() => {
                Magnet::parse(l).map(|m| m.web_seeds).unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }

    /// The magnet link's display name, which becomes the torrent's folder.
    pub fn magnet_name(&self) -> Option<String> {
        match self {
            Self::Link(l) if self.is_magnet() => Magnet::parse(l).ok().and_then(|m| m.name),
            _ => None,
        }
    }

    pub(crate) fn to_add_from(&self) -> anyhow::Result<AddFrom> {
        Ok(match self {
            Self::Link(l) => AddFrom::Link(l.clone()),
            Self::File(p) => {
                let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
                if size > MAX_TORRENT_FILE as u64 {
                    anyhow::bail!("{} is too big to be a torrent file", p.display());
                }
                let bytes = std::fs::read(p).with_context(|| format!("reading {}", p.display()))?;
                AddFrom::File(bytes.into())
            }
            Self::Bytes(b) => AddFrom::File(b.clone()),
        })
    }
}

/// Decodes `%20` and friends in `file://` URLs from file managers.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) =
                u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or(""), 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    let decoded = String::from_utf8_lossy(&out).into_owned();
    // file:///C:/x on Windows
    if cfg!(windows) {
        decoded.trim_start_matches('/').to_owned()
    } else {
        decoded
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_what_users_paste() {
        let hash = "0123456789abcdef0123456789abcdef01234567";
        assert!(matches!(
            Source::parse(&format!("  magnet:?xt=urn:btih:{hash}&dn=Starfall \n")),
            Some(Source::Link(_))
        ));
        assert!(Source::parse(hash).unwrap().is_magnet());
        assert!(matches!(
            Source::parse("https://example.org/Moonforge.torrent"),
            Some(Source::Link(_))
        ));
        assert!(matches!(
            Source::parse("\"/tmp/Mirelle Set.torrent\""),
            Some(Source::File(_))
        ));
        match Source::parse("file:///tmp/Mirelle%20Set.torrent") {
            Some(Source::File(p)) if !cfg!(windows) => {
                assert_eq!(p, PathBuf::from("/tmp/Mirelle Set.torrent"))
            }
            other => assert!(cfg!(windows) && other.is_some()),
        }
        assert!(Source::parse("hello there").is_none());
        assert!(Source::parse("/tmp/notes.txt").is_none());
    }

    #[test]
    fn magnet_label() {
        let s = Source::parse(
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Kestrel+Assets",
        )
        .unwrap();
        assert_eq!(s.magnet_name().as_deref(), Some("Kestrel Assets"));
        assert_eq!(
            Source::parse("0123456789abcdef0123456789abcdef01234567")
                .unwrap()
                .label(),
            "Magnet link"
        );
    }
}
