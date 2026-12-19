//! Magnet links (BEP 9): an info hash, maybe a name, trackers and a file selection.

use anyhow::{Context, bail};

use super::Id20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Magnet {
    /// The v1 info hash; `None` for a v2-only link, which Membrane can't fetch.
    id20: Option<Id20>,
    pub trackers: Vec<String>,
    pub name: Option<String>,
    /// Web seeds ("ws", BEP 19).
    pub web_seeds: Vec<String>,
    select_only: Option<Vec<usize>>,
}

impl Magnet {
    pub fn from_id20(id20: Id20, trackers: Vec<String>, select_only: Option<Vec<usize>>) -> Self {
        Self {
            id20: Some(id20),
            trackers,
            name: None,
            web_seeds: Vec::new(),
            select_only,
        }
    }

    pub fn as_id20(&self) -> Option<Id20> {
        self.id20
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
        let (mut id20, mut v2, mut name, mut trackers, mut files) =
            (None, false, None, Vec::new(), Vec::new());
        let mut web_seeds = Vec::new();
        for (key, value) in url.query_pairs() {
            match &*key {
                "xt" => {
                    if let Some(h) = value.strip_prefix("urn:btih:") {
                        id20 = Some(h.parse::<Id20>()?);
                    } else if value.starts_with("urn:btmh:") {
                        v2 = true;
                    } else {
                        bail!("expected xt to start with btih or btmh");
                    }
                }
                "tr" => trackers.push(value.into_owned()),
                "ws" if !value.is_empty() => web_seeds.push(value.into_owned()),
                "dn" if !value.is_empty() => name = Some(value.into_owned()),
                "so" => {
                    for part in value.split(',').filter(|p| !p.is_empty()) {
                        match part.split_once('-') {
                            Some((a, b)) => {
                                if let (Ok(a), Ok(b)) = (a.parse::<usize>(), b.parse::<usize>()) {
                                    files.extend(a..=b);
                                }
                            }
                            None => files.extend(part.parse::<usize>().ok()),
                        }
                    }
                }
                _ => {}
            }
        }
        if id20.is_none() && !v2 {
            bail!("did not find infohash");
        }
        Ok(Self {
            id20,
            trackers,
            name,
            web_seeds,
            select_only: (!files.is_empty()).then_some(files),
        })
    }
}

/// `magnet:?xt=urn:btih:…&tr=…&so=…` (trackers as given, not escaped).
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
        let v2 = Magnet::parse("magnet:?xt=urn:btmh:1220aabb").unwrap();
        assert!(v2.as_id20().is_none());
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
