//! Download rules: which feed items a rule takes, and why it leaves the others.
//!
//! Plain text by default: every word in Must contain has to be in the title, `a | b` takes
//! either, `*` stands for any text; any one word of Must not contain skips the item. Case and
//! the dots or underscores some titles use between words don't matter. Regular expressions
//! are opt-in, for both fields.

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

/// A rule as kept in `feeds.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    pub id: u32,
    pub name: String,
    pub on: bool,
    /// Feed ids; empty for all feeds, also ones added later.
    pub feeds: Vec<u32>,
    pub must: String,
    pub must_not: String,
    pub regex: bool,
    /// Size bounds in GB (10^9 bytes); items whose size is unknown pass.
    pub min_gb: Option<f64>,
    pub max_gb: Option<f64>,
    pub episodes_once: bool,
    /// "S02E01" or a date: older episodes are left alone. Empty for any.
    pub from_episode: String,
    /// Where it saves; `None` for the default folder.
    pub save_dir: Option<String>,
    pub paused: bool,
    pub notify: bool,
    /// When it was made (Unix seconds): it only takes items that arrive after this.
    pub created: i64,
    /// How many torrents it has added, and when it last did.
    pub added: u32,
    pub last_added: Option<i64>,
    /// Episodes it has taken ("s2e6", "2026-12-21"), for Download each episode once.
    pub taken: Vec<String>,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            on: true,
            feeds: Vec::new(),
            must: String::new(),
            must_not: String::new(),
            regex: false,
            min_gb: None,
            max_gb: None,
            episodes_once: true,
            from_episode: String::new(),
            save_dir: None,
            paused: false,
            notify: true,
            created: 0,
            added: 0,
            last_added: None,
            taken: Vec::new(),
        }
    }
}

/// What a rule makes of an item.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Not for this rule (Must contain missed): not worth mentioning.
    Miss,
    /// It matches but is left alone, and why ("has 720p").
    Skip(String),
    Take,
}

/// A rule ready to match: its patterns built once, when it is made or edited.
pub struct Matcher {
    must: Vec<Regex>,
    must_not: Vec<Regex>,
    min: Option<u64>,
    max: Option<u64>,
    episodes_once: bool,
    from: Option<Episode>,
    /// Shown instead of matching when a pattern can't be read.
    pub problem: Option<String>,
}

impl Matcher {
    pub fn new(rule: &Rule) -> Self {
        let mut problem = None;
        let mut build = |text: &str, all: bool| -> Vec<Regex> {
            let res = if rule.regex {
                regex_terms(text)
            } else {
                Ok(plain_terms(text, all))
            };
            res.unwrap_or_else(|e| {
                problem.get_or_insert(e);
                Vec::new()
            })
        };
        let must = build(&rule.must, true);
        let must_not = build(&rule.must_not, false);
        let gb = |v: Option<f64>| v.filter(|v| *v > 0.0).map(|v| (v * 1e9) as u64);
        Self {
            must,
            must_not,
            min: gb(rule.min_gb),
            max: gb(rule.max_gb),
            episodes_once: rule.episodes_once,
            from: Episode::parse(&rule.from_episode),
            problem,
        }
    }

    /// Whether the rule takes an item (`taken`: the episodes it already has).
    pub fn check(&self, title: &str, size: Option<u64>, taken: &[String]) -> Verdict {
        if self.problem.is_some() || self.must.is_empty() {
            return Verdict::Miss;
        }
        let text = normal(title);
        if !self.must.iter().all(|r| r.is_match(&text)) {
            return Verdict::Miss;
        }
        if let Some(r) = self.must_not.iter().find(|r| r.is_match(&text)) {
            let word = r
                .find(&text)
                .map(|m| m.as_str().trim().to_owned())
                .unwrap_or_default();
            return Verdict::Skip(format!("has {word}"));
        }
        if let Some(size) = size {
            if self.min.is_some_and(|m| size < m) {
                return Verdict::Skip("too small".into());
            }
            if self.max.is_some_and(|m| size > m) {
                return Verdict::Skip("too big".into());
            }
        }
        let ep = Episode::find(title);
        if let (Some(from), Some(ep)) = (&self.from, &ep)
            && ep.before(from)
        {
            return Verdict::Skip(format!("{} is before {}", ep.label(), from.label()));
        }
        if self.episodes_once
            && let Some(ep) = &ep
            && taken.iter().any(|t| *t == ep.key())
        {
            return Verdict::Skip(format!("{} already added", ep.label()));
        }
        Verdict::Take
    }

    /// The words of the title that Must contain matched, to highlight.
    pub fn hits(&self, title: &str) -> Vec<(usize, usize)> {
        let text = normal(title);
        let mut out: Vec<(usize, usize)> = self
            .must
            .iter()
            .flat_map(|r| r.find_iter(&text).map(|m| (m.start(), m.end())))
            .filter(|(a, b)| b > a)
            .collect();
        out.sort();
        out
    }
}

/// The title with dots and underscores between words as spaces, so "Moonforge.S02E06" reads
/// like "Moonforge S02E06". Same length in bytes, so match positions fit the title.
fn normal(title: &str) -> String {
    title.replace(['.', '_'], " ")
}

/// Plain words: each word (or `a | b` group) a case-insensitive pattern; `*` is any text.
/// With `all` the words come separately (all must match); otherwise every alternative is
/// its own pattern (any skips).
fn plain_terms(text: &str, all: bool) -> Vec<Regex> {
    let joined = text.replace(" |", "|").replace("| ", "|");
    let mut out = Vec::new();
    for word in joined.split_whitespace() {
        let alts: Vec<String> = word
            .split('|')
            .filter(|a| !a.is_empty())
            .map(|a| {
                a.split('*')
                    .map(|p| regex::escape(&normal(p)))
                    .collect::<Vec<_>>()
                    .join(".*?")
            })
            .collect();
        if alts.is_empty() {
            continue;
        }
        let groups: Vec<String> = if all { vec![alts.join("|")] } else { alts };
        for g in groups {
            if let Ok(r) = RegexBuilder::new(&format!("(?:{g})"))
                .case_insensitive(true)
                .build()
            {
                out.push(r);
            }
        }
    }
    out
}

fn regex_terms(text: &str) -> Result<Vec<Regex>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    RegexBuilder::new(text.trim())
        .case_insensitive(true)
        .size_limit(1 << 20)
        .build()
        .map(|r| vec![r])
        .map_err(|_| "That regular expression can't be read".to_owned())
}

/// An episode number or a date in a title.
#[derive(Debug, Clone, PartialEq)]
pub enum Episode {
    Numbered(u32, u32),
    Dated(String),
}

impl Episode {
    /// S02E06, s2e6, 2x06, or a date 2026-12-21 / 2026.12.21.
    pub fn find(title: &str) -> Option<Self> {
        static NUM: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
        static XNUM: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
        static DATE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
        let num = NUM.get_or_init(|| Regex::new(r"(?i)\bs(\d{1,3})[ ._-]?e(\d{1,4})").unwrap());
        let xnum = XNUM.get_or_init(|| Regex::new(r"(?i)\b(\d{1,2})x(\d{2,3})\b").unwrap());
        let date = DATE.get_or_init(|| {
            Regex::new(r"\b((?:19|20)\d\d)[ ._-](0[1-9]|1[0-2])[ ._-](0[1-9]|[12]\d|3[01])\b")
                .unwrap()
        });
        if let Some(c) = num.captures(title).or_else(|| xnum.captures(title)) {
            return Some(Self::Numbered(c[1].parse().ok()?, c[2].parse().ok()?));
        }
        date.captures(title)
            .map(|c| Self::Dated(format!("{}-{}-{}", &c[1], &c[2], &c[3])))
    }

    /// What Starting from holds: an episode or a date; empty for none.
    pub fn parse(text: &str) -> Option<Self> {
        let t = text.trim();
        if t.is_empty() {
            return None;
        }
        Self::find(t)
    }

    pub fn key(&self) -> String {
        match self {
            Self::Numbered(s, e) => format!("s{s}e{e}"),
            Self::Dated(d) => d.clone(),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Numbered(s, e) => format!("S{s:02}E{e:02}"),
            Self::Dated(d) => d.clone(),
        }
    }

    fn before(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Numbered(a, b), Self::Numbered(c, d)) => (a, b) < (c, d),
            (Self::Dated(a), Self::Dated(b)) => a < b,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(must: &str, not: &str) -> Rule {
        Rule {
            must: must.into(),
            must_not: not.into(),
            ..Rule::default()
        }
    }

    #[test]
    fn words_and_alternatives() {
        let m = Matcher::new(&rule("moonforge 1080p", "720p | 2160p | cam"));
        assert_eq!(
            m.check("Moonforge S02E06 The Glass Orchard 1080p WEB", None, &[]),
            Verdict::Take
        );
        assert_eq!(
            m.check("Moonforge.S02E06.1080p.WEB", None, &[]),
            Verdict::Take
        );
        assert_eq!(m.check("Moonforge S02E06 720p", None, &[]), Verdict::Miss);
        assert_eq!(
            m.check("Moonforge S02E06 1080p CAM", None, &[]),
            Verdict::Skip("has CAM".into())
        );
        let either = Matcher::new(&rule("northwind amd64|arm64", ""));
        assert_eq!(
            either.check("Northwind Linux 24.10 arm64", None, &[]),
            Verdict::Take
        );
        assert_eq!(
            either.check("Northwind Linux 24.10 i386", None, &[]),
            Verdict::Miss
        );
        let star = Matcher::new(&rule("open*lens", ""));
        assert_eq!(star.check("Open Lens #214", None, &[]), Verdict::Take);
    }

    #[test]
    fn episodes_once_and_from() {
        let r = Rule {
            from_episode: "S02E01".into(),
            ..rule("moonforge", "")
        };
        let m = Matcher::new(&r);
        let taken = vec!["s2e6".to_owned()];
        assert_eq!(
            m.check("Moonforge S02E06 REPACK", None, &taken),
            Verdict::Skip("S02E06 already added".into())
        );
        assert_eq!(m.check("Moonforge S02E07", None, &taken), Verdict::Take);
        assert_eq!(
            m.check("Moonforge S01E09", None, &taken),
            Verdict::Skip("S01E09 is before S02E01".into())
        );
        // No episode number: taken.
        assert_eq!(
            m.check("Moonforge Behind the Scenes", None, &taken),
            Verdict::Take
        );
        assert_eq!(
            Episode::find("Show 2x05 x264"),
            Some(Episode::Numbered(2, 5))
        );
        assert_eq!(
            Episode::find("News 2026.12.21 720p"),
            Some(Episode::Dated("2026-12-21".into()))
        );
    }

    #[test]
    fn size_and_regex() {
        let r = Rule {
            max_gb: Some(4.0),
            ..rule("northwind", "")
        };
        let m = Matcher::new(&r);
        assert_eq!(
            m.check("Northwind DVD", Some(5_000_000_000), &[]),
            Verdict::Skip("too big".into())
        );
        assert_eq!(m.check("Northwind DVD", None, &[]), Verdict::Take);
        let re = Matcher::new(&Rule {
            regex: true,
            ..rule(r"^moonforge s\d+e\d+ .*1080p", "")
        });
        assert_eq!(
            re.check("Moonforge S02E06 x 1080p", None, &[]),
            Verdict::Take
        );
        let bad = Matcher::new(&Rule {
            regex: true,
            ..rule("(", "")
        });
        assert!(bad.problem.is_some());
    }

    #[test]
    fn hits_line_up_with_the_title() {
        let m = Matcher::new(&rule("moonforge 1080p", ""));
        let t = "Moonforge.S02E06.1080p";
        let h: Vec<&str> = m.hits(t).iter().map(|(a, b)| &t[*a..*b]).collect();
        assert_eq!(h, ["Moonforge", "1080p"]);
    }
}
