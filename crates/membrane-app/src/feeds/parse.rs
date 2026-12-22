//! Reading an RSS 2.0 or Atom feed into its items, one pass over the text (quick-xml's pull
//! reader), keeping only what a torrent client needs from each item.
//!
//! Elements are matched by their local name, so `torrent:infoHash`, `nyaa:infoHash` and a
//! plain `infoHash` all count. Unknown elements are skipped.

use quick_xml::{Reader, events::Event};

/// What a feed holds, as read.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Parsed {
    pub title: String,
    /// `<ttl>`: the feed asks not to be read more often than this (minutes).
    pub ttl_min: Option<u32>,
    pub items: Vec<RawItem>,
}

/// One item of a feed.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct RawItem {
    pub title: String,
    /// What to add: a magnet link or the address of a .torrent file.
    pub link: String,
    /// The item's web page, when the feed gives one apart from the download.
    pub page: String,
    /// Its id in the feed (`<guid>`, `<id>`); empty when it has none.
    pub guid: String,
    pub size: Option<u64>,
    /// When it was published (Unix seconds).
    pub date: Option<i64>,
    /// Hex v1 info hash, from the feed or the magnet link.
    pub info_hash: Option<String>,
}

#[derive(Default)]
struct Draft {
    item: RawItem,
    /// `<link>`, `<enclosure>` and `<magnetURI>` candidates, picked from in [`Draft::finish`].
    links: Vec<String>,
    enclosure: Option<(String, bool)>,
    magnet: Option<String>,
    comments: Option<String>,
}

impl Draft {
    fn finish(mut self) -> Option<RawItem> {
        let is_torrent = |l: &str| {
            let l = l.to_ascii_lowercase();
            l.starts_with("magnet:")
                || l.split(['?', '#'])
                    .next()
                    .is_some_and(|p| p.ends_with(".torrent"))
        };
        // A magnet first (no second request), then an enclosure that says it is a torrent,
        // then a link that looks like one, then any enclosure, then the first link.
        let link = self
            .magnet
            .clone()
            .filter(|m| m.to_ascii_lowercase().starts_with("magnet:"))
            .or_else(|| {
                self.enclosure
                    .as_ref()
                    .filter(|(_, t)| *t)
                    .map(|(u, _)| u.clone())
            })
            .or_else(|| self.links.iter().find(|l| is_torrent(l)).cloned())
            .or_else(|| self.enclosure.as_ref().map(|(u, _)| u.clone()))
            .or_else(|| self.links.first().cloned())?;
        let page = self
            .links
            .iter()
            .find(|l| **l != link && !is_torrent(l))
            .cloned()
            .or(self.comments.take())
            .unwrap_or_default();
        self.item.link = link;
        self.item.page = page;
        if self.item.info_hash.is_none() {
            self.item.info_hash = magnet_hash(&self.item.link);
        }
        if let Some(h) = &mut self.item.info_hash {
            if h.len() != 40 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
                self.item.info_hash = None;
            } else {
                h.make_ascii_lowercase();
            }
        }
        if self.item.title.trim().is_empty() {
            self.item.title = self.item.link.clone();
        }
        self.item.title = squash(&self.item.title);
        Some(self.item)
    }
}

/// Reads a feed. Errors when the text isn't XML or has neither items nor a channel or feed.
pub fn parse(text: &str) -> anyhow::Result<Parsed> {
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(false);
    let mut out = Parsed::default();
    let mut path: Vec<String> = Vec::new();
    let mut draft: Option<Draft> = None;
    let mut text_buf = String::new();
    let mut seen_root = false;

    loop {
        let ev = match reader.read_event() {
            Ok(e) => e,
            Err(e) => {
                // A feed cut off or broken near the end still gives the items read so far.
                if out.items.is_empty() {
                    anyhow::bail!("not a feed ({e})");
                }
                break;
            }
        };
        match ev {
            Event::Start(e) => {
                let name = local(e.local_name().as_ref());
                if matches!(name.as_str(), "rss" | "feed" | "channel" | "rdf") {
                    seen_root = true;
                }
                if matches!(name.as_str(), "item" | "entry") {
                    draft = Some(Draft::default());
                }
                if let Some(d) = draft.as_mut() {
                    attrs_of(&name, &e, d);
                }
                path.push(name);
                text_buf.clear();
            }
            Event::Empty(e) => {
                let name = local(e.local_name().as_ref());
                if let Some(d) = draft.as_mut() {
                    attrs_of(&name, &e, d);
                }
            }
            Event::Text(t) => text_buf.push_str(&t.xml10_content()),
            Event::CData(t) => text_buf.push_str(&t.xml10_content()),
            Event::GeneralRef(r) => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    text_buf.push(c);
                } else {
                    text_buf.push_str(match &*r.into_inner() {
                        "amp" => "&",
                        "lt" => "<",
                        "gt" => ">",
                        "quot" => "\"",
                        "apos" => "'",
                        "nbsp" => " ",
                        _ => "",
                    });
                }
            }
            Event::End(_) => {
                let Some(name) = path.pop() else { continue };
                let value = text_buf.trim().to_owned();
                text_buf.clear();
                if matches!(name.as_str(), "item" | "entry") {
                    if let Some(item) = draft.take().and_then(Draft::finish) {
                        out.items.push(item);
                    }
                    continue;
                }
                let parent = path.last().map(String::as_str).unwrap_or("");
                match draft.as_mut() {
                    Some(d) => text_of(&name, value, d),
                    None if name == "title" && matches!(parent, "channel" | "feed") => {
                        out.title = squash(&value)
                    }
                    None if name == "ttl" => out.ttl_min = value.parse().ok(),
                    None => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !seen_root && out.items.is_empty() {
        anyhow::bail!("not an RSS or Atom feed");
    }
    Ok(out)
}

fn local(name: &str) -> String {
    name.to_ascii_lowercase()
}

fn attrs_of(name: &str, e: &quick_xml::events::BytesStart, d: &mut Draft) {
    let get = |key: &str| {
        e.attributes().flatten().find_map(|a| {
            (local(a.key.local_name().as_ref()) == key)
                .then(|| {
                    a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                        .ok()
                        .map(|v| v.trim().to_owned())
                })
                .flatten()
        })
    };
    match name {
        "enclosure" => {
            if let Some(url) = get("url").filter(|u| !u.is_empty()) {
                let kind = get("type").unwrap_or_default();
                let torrent = kind.contains("bittorrent") || kind.contains("x-torrent");
                if let Some(len) = get("length")
                    .and_then(|l| l.parse::<u64>().ok())
                    .filter(|l| *l > 0)
                {
                    d.item.size.get_or_insert(len);
                }
                if d.enclosure.as_ref().is_none_or(|(_, t)| !t && torrent) {
                    d.enclosure = Some((url, torrent));
                }
            }
        }
        // Atom: <link href="…" rel="enclosure" length="…"/>.
        "link" => {
            if let Some(href) = get("href").filter(|h| !h.is_empty()) {
                let rel = get("rel").unwrap_or_default();
                let kind = get("type").unwrap_or_default();
                if rel == "enclosure" || kind.contains("bittorrent") {
                    let torrent = kind.contains("bittorrent") || href.ends_with(".torrent");
                    if let Some(len) = get("length")
                        .and_then(|l| l.parse::<u64>().ok())
                        .filter(|l| *l > 0)
                    {
                        d.item.size.get_or_insert(len);
                    }
                    d.enclosure = Some((href, torrent));
                } else {
                    d.links.push(href);
                }
            }
        }
        _ => {}
    }
}

fn text_of(name: &str, value: String, d: &mut Draft) {
    if value.is_empty() {
        return;
    }
    match name {
        "title" => d.item.title = value,
        "link" => d.links.push(value),
        "guid" | "id" => d.item.guid = value,
        "comments" => d.comments = Some(value),
        "magneturi" => d.magnet = Some(value),
        "infohash" => d.item.info_hash = Some(value),
        "contentlength" => d.item.size = value.parse().ok().or(d.item.size),
        // nyaa:size and the like: "1.4 GiB".
        "size" => d.item.size = d.item.size.or_else(|| human_size(&value)),
        "pubdate" | "published" | "updated" | "date" if d.item.date.is_none() => {
            d.item.date = date(&value);
        }
        _ => {}
    }
}

/// Spaces in a row become one; line breaks go.
fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The v1 info hash of a magnet link, hex (base32 ones are turned into hex).
pub fn magnet_hash(link: &str) -> Option<String> {
    let lower = link.to_ascii_lowercase();
    let at = lower.find("xt=urn:btih:")? + "xt=urn:btih:".len();
    let rest = &link[at..];
    let h: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect();
    match h.len() {
        40 if h.chars().all(|c| c.is_ascii_hexdigit()) => Some(h.to_ascii_lowercase()),
        32 => base32_hex(&h),
        _ => None,
    }
}

fn base32_hex(s: &str) -> Option<String> {
    let mut bits: u64 = 0;
    let mut n = 0;
    let mut out = String::with_capacity(40);
    for c in s.chars() {
        let v = match c.to_ascii_uppercase() {
            c @ 'A'..='Z' => c as u64 - 'A' as u64,
            c @ '2'..='7' => c as u64 - '2' as u64 + 26,
            _ => return None,
        };
        bits = (bits << 5) | v;
        n += 5;
        while n >= 4 {
            n -= 4;
            out.push(char::from_digit(((bits >> n) & 0xF) as u32, 16)?);
        }
    }
    (out.len() == 40).then_some(out)
}

/// "1.4 GiB", "820 MB", "96.3 MiB" to bytes.
pub fn human_size(s: &str) -> Option<u64> {
    let s = s.trim();
    let split = s.find(|c: char| c.is_ascii_alphabetic())?;
    let num: f64 = s[..split].trim().replace(',', ".").parse().ok()?;
    let unit = s[split..].trim().to_ascii_lowercase();
    let mul: f64 = match unit.as_str() {
        "b" | "bytes" => 1.0,
        "kb" | "kib" => 1024.0,
        "mb" | "mib" => 1024.0 * 1024.0,
        "gb" | "gib" => 1024.0 * 1024.0 * 1024.0,
        "tb" | "tib" => 1024.0_f64.powi(4),
        _ => return None,
    };
    Some((num * mul) as u64)
}

/// RFC 2822 (RSS) or RFC 3339 (Atom) to Unix seconds.
fn date(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc2822(s)
        .or_else(|_| chrono::DateTime::parse_from_rfc3339(s))
        .map(|d| d.timestamp())
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rss_with_torrent_extensions() {
        let feed = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:torrent="http://xmlns.ezrss.it/0.1/">
<channel>
  <title>Moonforge  Releases</title>
  <ttl>45</ttl>
  <item>
    <title>Moonforge S02E06 The Glass Orchard 1080p WEB</title>
    <link>https://releases.example/view/6</link>
    <guid isPermaLink="false">mf-206</guid>
    <pubDate>Mon, 21 Dec 2026 15:12:00 +0000</pubDate>
    <enclosure url="https://releases.example/get/6.torrent?k=a&amp;b=c" length="1503238553" type="application/x-bittorrent"/>
    <torrent:infoHash>0123456789ABCDEF0123456789ABCDEF01234567</torrent:infoHash>
  </item>
  <item>
    <title><![CDATA[Open Lens #214: Cameras & heat]]></title>
    <link>magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&amp;dn=x</link>
    <comments>https://openlens.example/214</comments>
  </item>
</channel></rss>"#;
        let p = parse(feed).unwrap();
        assert_eq!(p.title, "Moonforge Releases");
        assert_eq!(p.ttl_min, Some(45));
        assert_eq!(p.items.len(), 2);
        let a = &p.items[0];
        assert_eq!(a.link, "https://releases.example/get/6.torrent?k=a&b=c");
        assert_eq!(a.page, "https://releases.example/view/6");
        assert_eq!(a.guid, "mf-206");
        assert_eq!(a.size, Some(1503238553));
        assert_eq!(
            a.info_hash.as_deref(),
            Some("0123456789abcdef0123456789abcdef01234567")
        );
        assert!(a.date.is_some());
        let b = &p.items[1];
        assert_eq!(b.title, "Open Lens #214: Cameras & heat");
        assert!(b.link.starts_with("magnet:"));
        assert_eq!(b.page, "https://openlens.example/214");
        assert_eq!(
            b.info_hash.as_deref(),
            Some("0123456789abcdef0123456789abcdef01234567")
        );
    }

    #[test]
    fn atom() {
        let feed = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>Quiet Films</title>
<entry><title>Paper Boats (1928)</title><id>urn:qf:1</id><updated>2026-12-20T12:30:00Z</updated>
<link rel="alternate" href="https://quietfilms.example/1"/>
<link rel="enclosure" type="application/x-bittorrent" length="1200" href="https://quietfilms.example/1.torrent"/>
</entry></feed>"#;
        let p = parse(feed).unwrap();
        assert_eq!(p.title, "Quiet Films");
        let a = &p.items[0];
        assert_eq!(a.link, "https://quietfilms.example/1.torrent");
        assert_eq!(a.page, "https://quietfilms.example/1");
        assert_eq!(a.size, Some(1200));
        assert_eq!(a.guid, "urn:qf:1");
    }

    #[test]
    fn nyaa_size_and_base32_magnet() {
        let feed = r#"<rss><channel><title>t</title><item><title>a</title>
<link>magnet:?xt=urn:btih:AERUKZ4JVPG66AJDIVTYTK6N54ASGRLH&amp;dn=a</link><size>1.5 GiB</size></item></channel></rss>"#;
        let p = parse(feed).unwrap();
        assert_eq!(p.items[0].size, Some(1610612736));
        assert_eq!(
            p.items[0].info_hash.as_deref(),
            Some("0123456789abcdef0123456789abcdef01234567")
        );
    }

    #[test]
    fn not_a_feed() {
        assert!(parse("<html><body>hi</body></html>").is_err());
        assert!(parse("just text").is_err());
    }

    /// Feeds come from anyone, and a panic closes the app. More rounds by hand:
    /// `MEMBRANE_FUZZ_ROUNDS=1000000 cargo test --release -p membrane-app broken_feeds`.
    #[test]
    fn broken_feeds_stop_nothing() {
        const GOOD: [&str; 2] = [
            r#"<rss xmlns:torrent="x"><channel><title>Moonforge é</title><ttl>45</ttl><item><title><![CDATA[Atlas & 1.4 GB]]></title><link>magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&amp;dn=x</link><guid>m-1</guid><pubDate>Mon, 21 Dec 2026 15:12:00 +0000</pubDate><enclosure url="https://x.example/6.torrent" length="150" type="application/x-bittorrent"/><torrent:infoHash>0123</torrent:infoHash><torrent:contentLength>99</torrent:contentLength><description>Size: 1,4 GiB</description></item></channel></rss>"#,
            r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>Starfall</title><entry><title>Lens &#x1F600;</title><id>urn:1</id><updated>2026-12-21T15:12:00Z</updated><link rel="enclosure" href="https://x.example/a.torrent" length="7"/><summary type="html">700 MB</summary></entry></feed>"#,
        ];
        const BITS: [&str; 12] = [
            "<",
            ">",
            "&",
            "&#x110000;",
            "]]>",
            "<item>",
            "</item>",
            "\"",
            "é",
            "99999999999999999999",
            "-1",
            "ſ",
        ];
        let rounds = std::env::var("MEMBRANE_FUZZ_ROUNDS")
            .ok()
            .and_then(|r| r.parse().ok())
            .unwrap_or(5_000);
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut below = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for round in 0..rounds {
            let mut text: Vec<char> = GOOD[round % GOOD.len()].chars().collect();
            for _ in 0..=below(6) {
                let at = below(text.len());
                let end = (at + below(30)).min(text.len());
                match below(3) {
                    0 => drop(text.drain(at..end)),
                    1 => drop(text.splice(at..end, BITS[below(BITS.len())].chars())),
                    _ => {
                        let again = text[at..end].to_vec();
                        text.splice(at..at, again);
                    }
                }
                if text.is_empty() {
                    break;
                }
            }
            let text: String = text.into_iter().collect();
            if let Ok(p) = parse(&text) {
                for i in &p.items {
                    let _ = magnet_hash(&i.link);
                }
            }
            let _ = human_size(&text);
            let _ = magnet_hash(&text);
        }
    }
}
