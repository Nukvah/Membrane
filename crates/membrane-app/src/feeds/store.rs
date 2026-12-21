//! What feeds keep on disk: `feeds.toml` (settings, feeds, rules) and one small file of
//! items per feed (`feeds/<id>.json`), written only when something in it changed.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::rule::Rule;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FeedSettings {
    /// Off: no feed is read, rules wait.
    pub on: bool,
    /// Default minutes between checks.
    pub every_min: u32,
    /// Items kept per feed.
    pub keep: u32,
    /// Keep checking while the monthly data cap is reached.
    pub check_when_capped: bool,
    /// At most this many torrents a check may add on its own; a rule that matches more stops.
    pub max_per_check: u32,
    /// At the data cap: false adds rule downloads paused, true leaves them waiting.
    pub wait_when_capped: bool,
    pub notify: bool,
}

impl Default for FeedSettings {
    fn default() -> Self {
        Self {
            on: true,
            every_min: 30,
            keep: 50,
            check_when_capped: false,
            max_per_check: 10,
            wait_when_capped: false,
            notify: true,
        }
    }
}

/// A feed as kept in `feeds.toml`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Feed {
    pub id: u32,
    pub name: String,
    pub url: String,
    /// Minutes between checks; `None` follows Settings › Feeds.
    pub every_min: Option<u32>,
    /// What the feed asks for (`<ttl>`, minutes).
    pub ttl_min: Option<u32>,
    /// For "has it changed?" requests.
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// Last check that reached the feed (Unix seconds).
    pub checked: Option<i64>,
    /// Why the last check failed; cleared by one that works.
    pub error: Option<String>,
    pub fails: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub settings: FeedSettings,
    pub feeds: Vec<Feed>,
    pub rules: Vec<Rule>,
    /// Items a rule took while the data cap was reached ("feed:key"), added when it lifts.
    pub waiting: Vec<String>,
}

/// What happened to an item.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    #[default]
    New,
    /// A rule added it (`rule` says which).
    Ruled,
    /// Added by hand.
    Added,
    /// A rule matched it but left it (`note` says why).
    Skipped,
    Seen,
    /// Adding it failed (`note` says why).
    Failed,
    /// A rule took it while the data cap was reached; added once the month turns.
    Waiting,
}

/// One item of a feed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    /// Hash of its guid (or link) to know it again.
    pub key: u64,
    pub title: String,
    pub link: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub page: String,
    pub size: Option<u64>,
    /// Published, or first seen when the feed doesn't say (Unix seconds).
    pub date: i64,
    /// When Membrane first saw it (Unix seconds).
    pub seen: i64,
    pub hash: Option<String>,
    pub state: State,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub rule: Option<u32>,
}

/// FNV-1a of its guid (or link, or title): the same in every run and Rust version.
pub fn key_of(guid: &str, link: &str, title: &str) -> u64 {
    let id = if !guid.is_empty() {
        guid
    } else if !link.is_empty() {
        link
    } else {
        title
    };
    id.bytes().fold(0xcbf29ce484222325_u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    })
}

pub struct Store {
    dir: Option<PathBuf>,
}

impl Store {
    /// `state`: the app's state folder; `None` keeps nothing (tests, --no-state).
    pub fn new(state: Option<&Path>) -> Self {
        Self {
            dir: state.map(Path::to_path_buf),
        }
    }

    fn config_path(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("feeds.toml"))
    }

    fn items_path(&self, id: u32) -> Option<PathBuf> {
        self.dir
            .as_ref()
            .map(|d| d.join("feeds").join(format!("{id}.json")))
    }

    pub fn load_config(&self) -> Config {
        let Some(p) = self.config_path() else {
            return Config::default();
        };
        match std::fs::read_to_string(&p) {
            Ok(t) => toml::from_str(&t).unwrap_or_else(|e| {
                tracing::warn!("{}: {e}", p.display());
                Config::default()
            }),
            Err(_) => Config::default(),
        }
    }

    pub fn save_config(&self, c: &Config) {
        let Some(p) = self.config_path() else { return };
        match toml::to_string(c) {
            Ok(t) => write(&p, t.as_bytes()),
            Err(e) => tracing::warn!("feeds.toml: {e}"),
        }
    }

    pub fn load_items(&self, id: u32) -> Vec<Item> {
        let Some(p) = self.items_path(id) else {
            return Vec::new();
        };
        std::fs::read(&p)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save_items(&self, id: u32, items: &[Item]) {
        let Some(p) = self.items_path(id) else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        match serde_json::to_vec(items) {
            Ok(b) => write(&p, &b),
            Err(e) => tracing::warn!("feed items: {e}"),
        }
    }

    pub fn remove_items(&self, id: u32) {
        if let Some(p) = self.items_path(id) {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn write(path: &Path, bytes: &[u8]) {
    let tmp = path.with_extension("tmp");
    if let Err(e) = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path)) {
        tracing::warn!("writing {}: {e}", path.display());
    }
}
