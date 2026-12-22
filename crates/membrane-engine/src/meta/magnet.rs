//! Magnet links (BEP 9): an info hash (v1 `btih`, v2 `btmh` or both, BEP 52), maybe a
//! name, trackers and a file selection.

use anyhow::{Context, bail};

use super::{Id20, Id32};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Magnet {
    /// The v1 info hash; `None` for a v2-only link.
    id20: Option<Id20>,
    /// The v2 info hash (SHA-256); `None` for a v1 link.
    id32: Option<Id32>,
    pub trackers: Vec<String>,
    pub name: Option<String>,
    /// Web seeds ("ws", BEP 19).
    pub web_seeds: Vec<String>,
    select_only: Option<Vec<usize>>,
}

/// Files a link may select at most: more than any torrent has. A link can name a range of
/// billions in a few characters.
const MAX_FILES: usize = 1 << 20;

impl Magnet {
    pub fn from_id20(id20: Id20, trackers: Vec<String>, select_only: Option<Vec<usize>>) -> Self {
        Self {
            id20: Some(id20),
            id32: None,
            trackers,
            name: None,
            web_seeds: Vec::new(),
            select_only,
        }
    }

    pub fn as_id20(&self) -> Option<Id20> {
        self.id20
    }

    pub fn as_id32(&self) -> Option<Id32> {
        self.id32
    }

    /// The info hash peers, trackers and the DHT know the torrent by: the v1 one, or for a
    /// v2-only link the v2 one cut to 20 bytes.
    pub fn info_hash(&self) -> Id20 {
        match (self.id20, self.id32) {
            (Some(id), _) => id,
            (None, Some(id)) => id.truncate(),
            (None, None) => unreachable!("a magnet link has an info hash"),
        }
    }

    /// Files to fetch ("so", BEP 53).
    pub fn get_select_only(&self) -> Option<Vec<usize>> {
        self.select_only.clone()
    }

    /// A `magnet:` link, or a bare 40-digit hex info hash.
    pub fn parse(s: &str) -> anyhow::Result<Self> {
        if s.len() == 40
            && let Ok(id) = s.parse::<Id20>()
        {
            return Ok(Self::from_id20(id, Vec::new(), None));
        }
        let url = url::Url::parse(s).context("magnet link must be a valid URL")?;
        if url.scheme() != "magnet" {
            bail!("expected scheme magnet");
        }
        let (mut id20, mut id32, mut name, mut trackers, mut files) =
            (None, None, None, Vec::new(), Vec::new());
        let mut web_seeds = Vec::new();
        for (key, value) in url.query_pairs() {
            match &*key {
                "xt" => {
                    if let Some(h) = value.strip_prefix("urn:btih:") {
                        id20 = Some(h.parse::<Id20>()?);
                    } else if let Some(h) = value.strip_prefix("urn:btmh:") {
                        id32 = Some(parse_btmh(h)?);
                    } else {
                        bail!("expected xt to start with btih or btmh");
                    }
                }
                "tr" => trackers.push(value.into_owned()),
                "ws" if !value.is_empty() => web_seeds.push(value.into_owned()),
                "dn" if !value.is_empty() => name = Some(value.into_owned()),
                "so" => {
                    for part in value.split(',').filter(|p| !p.is_empty()) {
                        let room = MAX_FILES - files.len();
                        match part.split_once('-') {
                            Some((a, b)) => {
                                if let (Ok(a), Ok(b)) = (a.parse::<usize>(), b.parse::<usize>()) {
                                    files.extend((a..=b).take(room));
                                }
                            }
                            None => files.extend(part.parse::<usize>().ok().into_iter().take(room)),
                        }
                    }
                }
                _ => {}
            }
        }
        if id20.is_none() && id32.is_none() {
            bail!("did not find infohash");
        }
        Ok(Self {
            id20,
            id32,
            trackers,
            name,
            web_seeds,
            select_only: (!files.is_empty()).then_some(files),
        })
    }
}

/// A v2 info hash as a magnet link writes it: a multihash, `1220` (SHA-256, 32 bytes) and
/// 64 hex digits.
fn parse_btmh(h: &str) -> anyhow::Result<Id32> {
    let digest = h
        .strip_prefix("1220")
        .context("a btmh info hash must be a SHA-256 multihash (1220…)")?;
    let mut out = [0u8; 32];
    hex::decode_to_slice(digest, &mut out).context("a btmh info hash is 1220 and 64 hex digits")?;
    Ok(Id32(out))
}

/// `magnet:?xt=urn:btih:…&xt=urn:btmh:…&tr=…&so=…` (trackers as given, not escaped).
impl std::fmt::Display for Magnet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "magnet:")?;
        let mut sep = '?';
        let mut next = |f: &mut std::fmt::Formatter<'_>| {
            let s = sep;
            sep = '&';
            write!(f, "{s}")
        };
        if let Some(id) = self.id20 {
            next(f)?;
            write!(f, "xt=urn:btih:{}", id.as_string())?;
        }
        if let Some(id) = self.id32 {
            next(f)?;
            write!(f, "xt=urn:btmh:1220{}", id.as_string())?;
        }
        for t in &self.trackers {
            next(f)?;
            write!(f, "tr={t}")?;
        }
        if let Some(so) = self.select_only.as_ref().filter(|s| !s.is_empty()) {
            next(f)?;
            write!(f, "so=")?;
            for (i, n) in so.iter().enumerate() {
                if i > 0 {
                    write!(f, ",")?;
                }
                write!(f, "{n}")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "c12fe1c06bba254a9dc9f519b335aa7c1367a88a";

    #[test]
    fn a_huge_file_range_is_cut() {
        let link = |so: &str| format!("magnet:?xt=urn:btih:{HASH}&so={so}");
        for so in [
            "0-4294967295",
            "3-18446744073709551615",
            "0-900000,0-900000,0-900000",
        ] {
            let files = Magnet::parse(&link(so)).unwrap().get_select_only();
            assert_eq!(files.unwrap().len(), MAX_FILES, "{so}");
        }
    }

    #[test]
    fn reads_web_seeds() {
        let m = Magnet::parse(&format!(
            "magnet:?xt=urn:btih:{HASH}&ws=https%3A%2F%2Fmirror.example%2FMoonforge%2F&ws="
        ))
        .unwrap();
        assert_eq!(m.web_seeds, ["https://mirror.example/Moonforge/"]);
    }

    #[test]
    fn reads_a_full_link() {
        let m = Magnet::parse(&format!(
            "magnet:?xt=urn:btih:{HASH}&dn=Starfall%20Atlas&tr=udp%3A%2F%2Ftracker.example%3A6969&so=0,2-4,x"
        ))
        .unwrap();
        assert_eq!(m.as_id20().unwrap().as_string(), HASH);
        assert_eq!(m.name.as_deref(), Some("Starfall Atlas"));
        assert_eq!(m.trackers, ["udp://tracker.example:6969"]);
        assert_eq!(m.get_select_only(), Some(vec![0, 2, 3, 4]));
    }

    #[test]
    fn bare_hash_base32_and_v2_only() {
        assert!(Magnet::parse(HASH).unwrap().as_id20().is_some());
        let b32 = Magnet::parse("magnet:?xt=urn:btih:YEX6DQDLXISUVHOJ6UM3GNNKPQJWPKEK").unwrap();
        assert_eq!(b32.as_id20().unwrap().as_string(), HASH);
        let v2hex = "c8995b8e74ed5db66c4b23b76281f2df6d3eb29e775823bbc4d28590071d5608";
        let v2 = Magnet::parse(&format!("magnet:?xt=urn:btmh:1220{v2hex}")).unwrap();
        assert!(v2.as_id20().is_none());
        assert_eq!(v2.as_id32().unwrap().as_string(), v2hex);
        assert_eq!(v2.info_hash().as_string(), v2hex[..40]);
        assert_eq!(Magnet::parse(&v2.to_string()).unwrap(), v2);
        // Both: the v1 hash is the one used on the wire.
        let both = Magnet::parse(&format!(
            "magnet:?xt=urn:btih:{HASH}&xt=urn:btmh:1220{v2hex}&dn=Atlas"
        ))
        .unwrap();
        assert_eq!(both.info_hash().as_string(), HASH);
        assert_eq!(both.as_id32(), v2.as_id32());
        // Not SHA-256, or cut short.
        assert!(Magnet::parse("magnet:?xt=urn:btmh:1114aabb").is_err());
        assert!(Magnet::parse("magnet:?xt=urn:btmh:1220aabb").is_err());
        assert!(Magnet::parse("magnet:?dn=Moonforge").is_err());
        assert!(Magnet::parse("https://example.com/x").is_err());
    }

    #[test]
    fn writes_back() {
        let id: Id20 = HASH.parse().unwrap();
        let m = Magnet::from_id20(
            id,
            vec!["http://tracker.example/announce".into()],
            Some(vec![1, 3]),
        );
        assert_eq!(
            m.to_string(),
            format!("magnet:?xt=urn:btih:{HASH}&tr=http://tracker.example/announce&so=1,3")
        );
        assert_eq!(Magnet::parse(&m.to_string()).unwrap().as_id20(), Some(id));
    }
}
