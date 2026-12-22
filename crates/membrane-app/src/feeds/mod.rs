//! RSS and Atom feeds: when each is read, what is new in it, and what the rules add.
//!
//! Nothing here runs while there are no feeds: no thread, no timer. With feeds, the app's
//! one-second tick asks [`Feeds::tick`] which ones are due, and the fetch thread reads them.
//! Between checks only `feeds.toml` is in memory; a feed's items are read from disk when an
//! answer comes in, merged, written back and dropped. While the Feeds page is open they stay
//! loaded ([`Feeds::open_page`]).
//!
//! No UI or engine calls here: the app adds what [`Feeds::on_done`] hands back.

pub mod fetch;
pub mod parse;
pub mod rule;
pub mod store;

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::{Duration, Instant},
};

use fetch::{Done, Fetcher, Job, Outcome};
use rule::{Episode, Matcher, Rule, Verdict};
use store::{Config, Feed, Item, State, Store, key_of};

/// The longest a failing feed waits before it is tried again.
const MAX_BACKOFF: Duration = Duration::from_secs(6 * 3600);
/// A site can ask to be left alone for longer, up to this.
const MAX_WAIT: Duration = Duration::from_secs(7 * 24 * 3600);
/// Episodes a rule remembers.
const MAX_TAKEN: usize = 500;

/// A torrent the app should add for a feed item.
#[derive(Debug, Clone, PartialEq)]
pub struct ToAdd {
    pub feed: u32,
    pub key: u64,
    pub title: String,
    pub link: String,
    /// `None`: the default folder.
    pub save_dir: Option<String>,
    pub paused: bool,
    /// The rule that took it; `None` when added by hand.
    pub rule: Option<u32>,
    pub notify: bool,
}

/// The look at an address in Add feed.
#[derive(Debug, Clone, PartialEq)]
pub enum Probe {
    Reading(String),
    Found {
        url: String,
        title: String,
        items: usize,
        newest: Option<i64>,
        magnets: bool,
        sizes: bool,
        ttl: Option<u32>,
    },
    Failed {
        url: String,
        why: String,
    },
}

pub struct Feeds {
    store: Store,
    pub cfg: Config,
    /// When each feed is next read.
    due: HashMap<u32, Instant>,
    busy: HashSet<u32>,
    fetcher: Option<Fetcher>,
    version: String,
    /// Each feed's items while the Feeds page is open.
    pub items: Option<HashMap<u32, Vec<Item>>>,
    pub probe: Option<Probe>,
    /// Said once, in the app's notice line.
    pub notices: Vec<String>,
}

/// One preview row: the item, what the rule makes of it, and the matched byte ranges.
pub type Previewed = (Item, Verdict, Vec<(usize, usize)>);

impl Feeds {
    pub fn load(state: Option<&Path>, version: &str) -> Self {
        let store = Store::new(state);
        let cfg = store.load_config();
        let mut f = Self {
            store,
            cfg,
            due: HashMap::new(),
            busy: HashSet::new(),
            fetcher: None,
            version: version.to_owned(),
            items: None,
            probe: None,
            notices: Vec::new(),
        };
        let now = Instant::now();
        let unix = unix_now();
        for (i, feed) in f.cfg.feeds.iter().enumerate() {
            // Overdue ones are spread over the first minute, so a start doesn't read them all at once.
            let since = feed
                .checked
                .map(|c| Duration::from_secs((unix - c).max(0) as u64));
            let every = f.every(feed);
            let left = since.map(|s| every.saturating_sub(s)).unwrap_or_default();
            let spread = Duration::from_secs(5 + (i as u64 * 7) % 55);
            f.due.insert(feed.id, now + left.max(spread));
        }
        f
    }

    fn save(&self) {
        self.store.save_config(&self.cfg);
    }

    /// Minutes between checks of a feed, as it stands: its own or the default, never more
    /// often than the feed asks.
    pub fn every(&self, feed: &Feed) -> Duration {
        let min = feed
            .every_min
            .unwrap_or(self.cfg.settings.every_min)
            .max(feed.ttl_min.unwrap_or(0).min(24 * 60))
            .max(5);
        Duration::from_secs(min as u64 * 60)
    }

    fn backoff(&self, feed: &Feed, retry_after: Option<Duration>) -> Duration {
        let every = self.every(feed);
        let grown = every * 2u32.pow(feed.fails.min(4));
        grown
            .min(MAX_BACKOFF)
            .max(retry_after.unwrap_or_default().min(MAX_WAIT))
    }

    pub fn next_check(&self) -> Option<Instant> {
        self.due.values().min().copied()
    }

    pub fn next_due(&self, id: u32) -> Option<Instant> {
        self.due.get(&id).copied()
    }

    pub fn is_busy(&self, id: u32) -> bool {
        self.busy.contains(&id)
    }

    /// Called every second: the feeds that are due go to the fetch thread. `done` is how
    /// the thread hands answers back (to the main thread).
    pub fn tick(&mut self, capped: bool, done: &(impl Fn(Done) + Clone + Send + 'static)) {
        if self.cfg.feeds.is_empty() || !self.cfg.settings.on {
            return;
        }
        if capped && !self.cfg.settings.check_when_capped {
            return;
        }
        let now = Instant::now();
        let ids: Vec<u32> = self
            .cfg
            .feeds
            .iter()
            .filter(|f| !self.busy.contains(&f.id) && self.due.get(&f.id).is_none_or(|d| *d <= now))
            .map(|f| f.id)
            .collect();
        for id in ids {
            self.read(id, done);
        }
    }

    fn fetcher(&mut self, done: &(impl Fn(Done) + Clone + Send + 'static)) -> Option<&Fetcher> {
        if self.fetcher.is_none() {
            self.fetcher = Fetcher::start(&self.version, done.clone());
        }
        self.fetcher.as_ref()
    }

    fn read(&mut self, id: u32, done: &(impl Fn(Done) + Clone + Send + 'static)) {
        let Some(feed) = self.cfg.feeds.iter().find(|f| f.id == id).cloned() else {
            return;
        };
        let job = Job {
            feed: id,
            url: feed.url,
            etag: feed.etag,
            last_modified: feed.last_modified,
        };
        if self.fetcher(done).is_some_and(|f| f.send(job)) {
            self.busy.insert(id);
        }
    }

    /// Check now: one feed, or every feed for `None`.
    pub fn check_now(&mut self, id: Option<u32>, done: &(impl Fn(Done) + Clone + Send + 'static)) {
        let ids: Vec<u32> = self
            .cfg
            .feeds
            .iter()
            .map(|f| f.id)
            .filter(|f| id.is_none_or(|i| i == *f))
            .collect();
        for i in ids {
            if !self.busy.contains(&i) {
                self.read(i, done);
            }
        }
    }

    /// Add feed: read the address once to show what it holds.
    pub fn look(&mut self, url: &str, done: &(impl Fn(Done) + Clone + Send + 'static)) {
        let url = url.trim().to_owned();
        self.probe = Some(Probe::Reading(url.clone()));
        let job = Job {
            feed: 0,
            url,
            etag: None,
            last_modified: None,
        };
        if !self.fetcher(done).is_some_and(|f| f.send(job)) {
            self.probe = None;
        }
    }

    /// Adds a feed; with `everything`, also a rule that takes all its new items.
    pub fn add_feed(
        &mut self,
        url: &str,
        name: &str,
        every_min: Option<u32>,
        everything: bool,
    ) -> u32 {
        let id = self.cfg.feeds.iter().map(|f| f.id).max().unwrap_or(0) + 1;
        let (title, ttl) = match &self.probe {
            Some(Probe::Found {
                url: u, title, ttl, ..
            }) if u == url.trim() => (title.clone(), *ttl),
            _ => (String::new(), None),
        };
        let name = if name.trim().is_empty() {
            title
        } else {
            name.trim().to_owned()
        };
        let name = if name.is_empty() { host_of(url) } else { name };
        self.cfg.feeds.push(Feed {
            id,
            name: name.clone(),
            url: url.trim().to_owned(),
            every_min,
            ttl_min: ttl,
            ..Feed::default()
        });
        if everything {
            let rid = self.next_rule_id();
            self.cfg.rules.push(Rule {
                id: rid,
                name: format!("Everything from {name}"),
                feeds: vec![id],
                must: "*".into(),
                episodes_once: false,
                created: unix_now(),
                ..Rule::default()
            });
        }
        self.due.insert(id, Instant::now());
        self.probe = None;
        if let Some(items) = &mut self.items {
            items.insert(id, Vec::new());
        }
        self.save();
        id
    }

    pub fn edit_feed(&mut self, id: u32, url: &str, name: &str, every_min: Option<u32>) {
        let Some(f) = self.cfg.feeds.iter_mut().find(|f| f.id == id) else {
            return;
        };
        if f.url != url.trim() {
            f.url = url.trim().to_owned();
            f.etag = None;
            f.last_modified = None;
            f.error = None;
            f.fails = 0;
            self.due.insert(id, Instant::now());
        }
        if !name.trim().is_empty() {
            f.name = name.trim().to_owned();
        }
        f.every_min = every_min;
        self.save();
    }

    pub fn remove_feed(&mut self, id: u32) {
        self.cfg.feeds.retain(|f| f.id != id);
        for r in &mut self.cfg.rules {
            r.feeds.retain(|f| *f != id);
        }
        let prefix = format!("{id}:");
        self.cfg.waiting.retain(|w| !w.starts_with(&prefix));
        self.due.remove(&id);
        self.store.remove_items(id);
        if let Some(items) = &mut self.items {
            items.remove(&id);
        }
        if self.cfg.feeds.is_empty() {
            // Nothing left to read: the fetch thread ends.
            self.fetcher = None;
        }
        self.save();
    }

    pub fn next_rule_id(&self) -> u32 {
        self.cfg.rules.iter().map(|r| r.id).max().unwrap_or(0) + 1
    }

    pub fn new_rule(&mut self, from: Option<&str>) -> u32 {
        let id = self.next_rule_id();
        let must = from.map(rule_words).unwrap_or_default();
        let name = if must.is_empty() {
            "New rule".to_owned()
        } else {
            title_case(&must)
        };
        self.cfg.rules.push(Rule {
            id,
            name,
            must,
            created: unix_now(),
            ..Rule::default()
        });
        self.save();
        id
    }

    pub fn set_rule(&mut self, rule: Rule) {
        if let Some(r) = self.cfg.rules.iter_mut().find(|r| r.id == rule.id) {
            *r = rule;
            self.save();
        }
    }

    pub fn remove_rule(&mut self, id: u32) {
        self.cfg.rules.retain(|r| r.id != id);
        self.save();
    }

    pub fn duplicate_rule(&mut self, id: u32) -> Option<u32> {
        let mut r = self.cfg.rules.iter().find(|r| r.id == id)?.clone();
        r.id = self.next_rule_id();
        r.name = format!("{} (copy)", r.name);
        r.added = 0;
        r.last_added = None;
        r.taken.clear();
        r.created = unix_now();
        let nid = r.id;
        self.cfg.rules.push(r);
        self.save();
        Some(nid)
    }

    pub fn set_settings(&mut self, s: store::FeedSettings) {
        let interval = s.every_min != self.cfg.settings.every_min;
        self.cfg.settings = s;
        if interval {
            // New interval: each feed counts it from its last check.
            let now = Instant::now();
            let unix = unix_now();
            let feeds = self.cfg.feeds.clone();
            for f in &feeds {
                let since = f
                    .checked
                    .map(|c| Duration::from_secs((unix - c).max(0) as u64))
                    .unwrap_or_default();
                self.due
                    .insert(f.id, now + self.every(f).saturating_sub(since));
            }
        }
        self.save();
    }

    // ---- The page ----

    /// The Feeds page opened: every feed's items come into memory.
    pub fn open_page(&mut self) {
        if self.items.is_none() {
            let items = self
                .cfg
                .feeds
                .iter()
                .map(|f| (f.id, self.store.load_items(f.id)))
                .collect();
            self.items = Some(items);
        }
    }

    /// The page closed: new items it showed count as seen, and the items leave memory.
    pub fn close_page(&mut self) {
        let Some(items) = self.items.take() else {
            return;
        };
        for (id, mut list) in items {
            let mut changed = false;
            for it in list.iter_mut().filter(|i| i.state == State::New) {
                it.state = State::Seen;
                changed = true;
            }
            if changed {
                self.store.save_items(id, &list);
            }
        }
    }

    /// New items, per feed id (for the counts), read from disk when the page is closed.
    pub fn fresh_counts(&self) -> HashMap<u32, usize> {
        let count = |l: &[Item]| l.iter().filter(|i| i.state == State::New).count();
        match &self.items {
            Some(m) => m.iter().map(|(k, v)| (*k, count(v))).collect(),
            None => self
                .cfg
                .feeds
                .iter()
                .map(|f| (f.id, count(&self.store.load_items(f.id))))
                .collect(),
        }
    }

    fn with_items<R>(&mut self, feed: u32, f: impl FnOnce(&mut Vec<Item>) -> R) -> R {
        if let Some(m) = &mut self.items {
            let list = m.entry(feed).or_default();
            let r = f(list);
            self.store.save_items(feed, list);
            r
        } else {
            let mut list = self.store.load_items(feed);
            let r = f(&mut list);
            self.store.save_items(feed, &list);
            r
        }
    }

    pub fn item(&self, feed: u32, key: u64) -> Option<Item> {
        match &self.items {
            Some(m) => m.get(&feed)?.iter().find(|i| i.key == key).cloned(),
            None => self
                .store
                .load_items(feed)
                .into_iter()
                .find(|i| i.key == key),
        }
    }

    pub fn mark_seen(&mut self, feed: u32, key: u64) {
        self.with_items(feed, |l| {
            if let Some(i) = l.iter_mut().find(|i| i.key == key && i.state == State::New) {
                i.state = State::Seen;
            }
        });
    }

    /// Download by hand (or Download anyway).
    pub fn take_by_hand(&mut self, feed: u32, key: u64, paused: bool) -> Option<ToAdd> {
        let it = self.item(feed, key)?;
        Some(ToAdd {
            feed,
            key,
            title: it.title,
            link: it.link,
            save_dir: None,
            paused,
            rule: None,
            notify: false,
        })
    }

    /// The engine has the torrent, or couldn't add it.
    pub fn added(&mut self, add: &ToAdd, ok: bool) {
        // A rule's episode that couldn't be added is free again, for another release of it.
        if !ok
            && let Some(rule) = add
                .rule
                .and_then(|id| self.cfg.rules.iter_mut().find(|r| r.id == id))
            && let Some(ep) = Episode::find(&add.title)
        {
            let key = ep.key();
            rule.taken.retain(|t| *t != key);
            rule.added = rule.added.saturating_sub(1);
            self.save();
        }
        self.with_items(add.feed, |l| {
            if let Some(i) = l.iter_mut().find(|i| i.key == add.key) {
                if ok {
                    i.state = if add.rule.is_some() {
                        State::Ruled
                    } else {
                        State::Added
                    };
                    i.rule = add.rule;
                    if add.rule.is_none() {
                        i.note.clear();
                    }
                } else {
                    i.state = State::Failed;
                    i.note.clear();
                }
            }
        });
    }

    // ---- Answers from the fetch thread ----

    /// An answer came in. Returns what the rules took, for the app to add.
    pub fn on_done(&mut self, done: Done, capped: bool) -> Vec<ToAdd> {
        if done.feed == 0 {
            self.probe_done(done);
            return Vec::new();
        }
        let id = done.feed;
        self.busy.remove(&id);
        let Some(pos) = self.cfg.feeds.iter().position(|f| f.id == id) else {
            return Vec::new();
        };
        // Moved to another address while it was being read: read the new one.
        if self.cfg.feeds[pos].url != done.url {
            self.due.insert(id, Instant::now());
            return Vec::new();
        }
        let first = self.cfg.feeds[pos].checked.is_none();
        let parsed = match done.outcome {
            Outcome::Unchanged => {
                let f = &mut self.cfg.feeds[pos];
                f.checked = Some(unix_now());
                f.error = None;
                f.fails = 0;
                let every = self.every(&self.cfg.feeds[pos]);
                self.due.insert(id, Instant::now() + every);
                self.save();
                return Vec::new();
            }
            Outcome::Failed { why, retry_after } => {
                let f = &mut self.cfg.feeds[pos];
                f.error = Some(why);
                f.fails = f.fails.saturating_add(1);
                let wait = self.backoff(&self.cfg.feeds[pos], retry_after);
                self.due.insert(id, Instant::now() + wait);
                self.save();
                return Vec::new();
            }
            Outcome::Read {
                parsed,
                etag,
                last_modified,
            } => {
                let f = &mut self.cfg.feeds[pos];
                f.etag = etag;
                f.last_modified = last_modified;
                f.ttl_min = parsed.ttl_min;
                f.checked = Some(unix_now());
                f.error = None;
                f.fails = 0;
                if f.name.is_empty() && !parsed.title.is_empty() {
                    f.name = parsed.title.clone();
                }
                parsed
            }
        };
        let every = self.every(&self.cfg.feeds[pos]);
        self.due.insert(id, Instant::now() + every);

        let now = unix_now();
        let keep = self.cfg.settings.keep.max(10) as usize;
        let settings = self.cfg.settings.clone();
        let mut rules = std::mem::take(&mut self.cfg.rules);
        let mut waiting = Vec::new();
        let mut notices = Vec::new();
        let adds = self.with_items(id, |list| {
            let mut known: HashSet<u64> = list.iter().map(|i| i.key).collect();
            let mut fresh: Vec<Item> = Vec::new();
            for r in parsed.items {
                let key = key_of(&r.guid, &r.link, &r.title);
                if !known.insert(key) {
                    continue;
                }
                fresh.push(Item {
                    key,
                    title: r.title,
                    link: r.link,
                    page: r.page,
                    size: r.size,
                    date: r.date.unwrap_or(now),
                    seen: now,
                    hash: r.info_hash,
                    // What a feed holds when it is first read is not news.
                    state: if first { State::Seen } else { State::New },
                    note: String::new(),
                    rule: None,
                });
            }
            // The first read of a feed leaves what's there alone: rules take what comes next.
            let adds = if first {
                Vec::new()
            } else {
                apply_rules(
                    id,
                    &mut fresh,
                    &mut rules,
                    &settings,
                    capped,
                    &mut waiting,
                    &mut notices,
                )
            };
            list.extend(fresh);
            list.sort_by(|a, b| b.date.cmp(&a.date).then(b.seen.cmp(&a.seen)));
            // Oldest go first; items waiting for the cap stay.
            let mut kept = 0;
            list.retain(|i| {
                kept += 1;
                kept <= keep || i.state == State::Waiting
            });
            adds
        });
        self.cfg.rules = rules;
        self.cfg.waiting.extend(waiting);
        self.notices.extend(notices);
        self.save();
        adds
    }

    fn probe_done(&mut self, done: Done) {
        let still = matches!(&self.probe, Some(Probe::Reading(u)) if *u == done.url);
        if !still {
            return;
        }
        self.probe = Some(match done.outcome {
            Outcome::Read { parsed, .. } => Probe::Found {
                url: done.url,
                title: parsed.title,
                items: parsed.items.len(),
                newest: parsed.items.iter().filter_map(|i| i.date).max(),
                magnets: parsed.items.iter().any(|i| i.link.starts_with("magnet:")),
                sizes: parsed.items.iter().any(|i| i.size.is_some()),
                ttl: parsed.ttl_min,
            },
            Outcome::Unchanged => Probe::Failed {
                url: done.url,
                why: "No answer".into(),
            },
            Outcome::Failed { why, .. } => Probe::Failed { url: done.url, why },
        });
    }

    /// Torrents a rule took while the data cap was reached, now that it lifted.
    pub fn release_waiting(&mut self) -> Vec<ToAdd> {
        if self.cfg.waiting.is_empty() {
            return Vec::new();
        }
        let waiting = std::mem::take(&mut self.cfg.waiting);
        let mut out = Vec::new();
        for w in &waiting {
            let Some((feed, key)) = w.split_once(':') else {
                continue;
            };
            let (Ok(feed), Ok(key)) = (feed.parse::<u32>(), key.parse::<u64>()) else {
                continue;
            };
            let Some(it) = self.item(feed, key) else {
                continue;
            };
            let rule = it
                .rule
                .and_then(|r| self.cfg.rules.iter().find(|x| x.id == r));
            out.push(ToAdd {
                feed,
                key,
                title: it.title,
                link: it.link,
                save_dir: rule.and_then(|r| r.save_dir.clone()),
                paused: rule.is_some_and(|r| r.paused),
                rule: it.rule,
                notify: rule.is_some_and(|r| r.notify) && self.cfg.settings.notify,
            });
        }
        self.save();
        out
    }

    /// Rule preview: what `rule` makes of every item now in its feeds (page open).
    pub fn preview(&self, rule: &Rule) -> Vec<Previewed> {
        let Some(items) = &self.items else {
            return Vec::new();
        };
        let m = Matcher::new(rule);
        let mut taken = rule.taken.clone();
        let mut out = Vec::new();
        let mut feeds: Vec<&Feed> = self
            .cfg
            .feeds
            .iter()
            .filter(|f| rule.feeds.is_empty() || rule.feeds.contains(&f.id))
            .collect();
        feeds.sort_by_key(|f| f.id);
        let mut all: Vec<&Item> = feeds
            .iter()
            .filter_map(|f| items.get(&f.id))
            .flatten()
            .collect();
        // Oldest first, the way they came in, so "already added" falls on the later ones.
        all.sort_by_key(|it| it.date);
        for it in all {
            // What this rule added stays a match, though its episode is taken now.
            if it.rule == Some(rule.id) && matches!(it.state, State::Ruled | State::Waiting) {
                out.push((it.clone(), Verdict::Take, m.hits(&it.title)));
                continue;
            }
            let v = m.check(&it.title, it.size, &taken);
            if v == Verdict::Miss {
                continue;
            }
            if v == Verdict::Take
                && rule.episodes_once
                && let Some(ep) = Episode::find(&it.title)
                && !taken.contains(&ep.key())
            {
                taken.push(ep.key());
            }
            out.push((it.clone(), v, m.hits(&it.title)));
        }
        out.reverse();
        out
    }
}

/// Runs the rules over a feed's new items: marks skipped ones, returns the ones to add.
fn apply_rules(
    feed: u32,
    fresh: &mut [Item],
    rules: &mut [Rule],
    settings: &store::FeedSettings,
    capped: bool,
    waiting: &mut Vec<String>,
    notices: &mut Vec<String>,
) -> Vec<ToAdd> {
    let mut out = Vec::new();
    // Oldest first, so the first release of an episode wins.
    let mut order: Vec<usize> = (0..fresh.len()).collect();
    order.sort_by_key(|&i| fresh[i].date);
    for rule in rules
        .iter_mut()
        .filter(|r| r.on && (r.feeds.is_empty() || r.feeds.contains(&feed)))
    {
        let m = Matcher::new(rule);
        let mut takes = Vec::new();
        for &i in &order {
            let it = &mut fresh[i];
            if it.state != State::New && it.state != State::Seen {
                continue;
            }
            match m.check(&it.title, it.size, &rule.taken) {
                Verdict::Miss => {}
                Verdict::Skip(why) => {
                    if it.rule.is_none() {
                        it.state = State::Skipped;
                        it.rule = Some(rule.id);
                        it.note = why;
                    }
                }
                Verdict::Take => {
                    if let Some(ep) = Episode::find(&it.title)
                        && rule.episodes_once
                    {
                        rule.taken.push(ep.key());
                    }
                    takes.push(i);
                }
            }
        }
        if takes.len() > settings.max_per_check as usize {
            notices.push(format!(
                "The rule {} matched {} new items, more than {} at once, so it added none. Narrow it or raise the limit in Settings › Feeds.",
                rule.name,
                takes.len(),
                settings.max_per_check
            ));
            for &i in &takes {
                fresh[i].note = format!("{} matched too many at once", rule.name);
                fresh[i].rule = Some(rule.id);
            }
            // Leave the episodes free, so a narrower rule can still take them.
            let n = takes.len();
            let keep = rule.taken.len().saturating_sub(n);
            rule.taken.truncate(keep);
            continue;
        }
        for i in takes {
            let it = &mut fresh[i];
            it.rule = Some(rule.id);
            it.note.clear();
            rule.added += 1;
            rule.last_added = Some(it.seen);
            if capped && settings.wait_when_capped {
                it.state = State::Waiting;
                it.note = "Waits for next month (data cap)".into();
                waiting.push(format!("{feed}:{}", it.key));
                continue;
            }
            it.state = State::Ruled;
            out.push(ToAdd {
                feed,
                key: it.key,
                title: it.title.clone(),
                link: it.link.clone(),
                save_dir: rule.save_dir.clone(),
                paused: rule.paused || capped,
                rule: Some(rule.id),
                notify: rule.notify && settings.notify,
            });
        }
        if rule.taken.len() > MAX_TAKEN {
            let extra = rule.taken.len() - MAX_TAKEN;
            rule.taken.drain(..extra);
        }
    }
    out
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn host_of(url: &str) -> String {
    reqwest::Url::parse(url.trim())
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|h| h.trim_start_matches("www.").to_owned())
        })
        .unwrap_or_else(|| url.trim().to_owned())
}

/// Make a rule like this: the title's words before the episode number or the quality, so
/// "Moonforge S02E06 The Glass Orchard 1080p WEB" gives "moonforge 1080p".
pub fn rule_words(title: &str) -> String {
    let t = title.replace(['.', '_'], " ");
    let words: Vec<&str> = t.split_whitespace().collect();
    let stop = words.iter().position(|w| {
        let l = w.to_ascii_lowercase();
        Episode::find(w).is_some()
            || l.starts_with('[')
            || l.starts_with('(')
            || l.starts_with(|c: char| c.is_ascii_digit())
    });
    let mut name: Vec<String> = words[..stop.unwrap_or(words.len().min(3))]
        .iter()
        .take(4)
        .map(|w| w.to_lowercase())
        .collect();
    if let Some(q) = words
        .iter()
        .map(|w| w.to_ascii_lowercase())
        .find(|w| matches!(w.as_str(), "480p" | "720p" | "1080p" | "2160p" | "4k"))
    {
        name.push(q);
    }
    name.join(" ")
}

fn title_case(words: &str) -> String {
    words
        .split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f)
                    if !w.ends_with('p')
                        || !w[..w.len() - 1].chars().all(|c| c.is_ascii_digit()) =>
                {
                    f.to_uppercase().collect::<String>() + c.as_str()
                }
                _ => w.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use parse::{Parsed, RawItem};

    fn raw(title: &str, guid: &str, date: i64) -> RawItem {
        RawItem {
            title: title.into(),
            link: format!("magnet:?xt=urn:btih:{guid}"),
            guid: guid.into(),
            date: Some(date),
            ..RawItem::default()
        }
    }

    fn read(f: &mut Feeds, id: u32, items: Vec<RawItem>, capped: bool) -> Vec<ToAdd> {
        let url = f.cfg.feeds.iter().find(|x| x.id == id).unwrap().url.clone();
        f.on_done(
            Done {
                feed: id,
                url,
                outcome: Outcome::Read {
                    parsed: Parsed {
                        items,
                        ..Parsed::default()
                    },
                    etag: None,
                    last_modified: None,
                },
            },
            capped,
        )
    }

    #[test]
    fn rules_take_new_items_once_per_episode() {
        let mut f = Feeds::load(None, "0.0.0");
        let id = f.add_feed("https://releases.example/rss", "Moonforge", None, false);
        f.open_page();
        // First read: the backlog is left alone even though a rule would match it.
        let r = f.new_rule(None);
        let mut rule = f.cfg.rules[0].clone();
        rule.must = "moonforge 1080p".into();
        rule.must_not = "720p".into();
        f.set_rule(rule);
        assert!(
            read(
                &mut f,
                id,
                vec![raw("Moonforge S02E05 1080p", "a", 1)],
                false
            )
            .is_empty()
        );

        let adds = read(
            &mut f,
            id,
            vec![
                raw("Moonforge S02E05 1080p", "a", 1),
                raw("Moonforge S02E06 1080p WEB", "b", 2),
                raw("Moonforge S02E06 720p WEB", "c", 2),
                raw("Moonforge S02E06 1080p REPACK", "d", 3),
            ],
            false,
        );
        assert_eq!(adds.len(), 1);
        assert_eq!(adds[0].title, "Moonforge S02E06 1080p WEB");
        assert_eq!(adds[0].rule, Some(r));
        let items = &f.items.as_ref().unwrap()[&id];
        let st = |t: &str| items.iter().find(|i| i.title == t).unwrap().state;
        // Must contain missed: not this rule's business.
        assert_eq!(st("Moonforge S02E06 720p WEB"), State::New);
        assert_eq!(st("Moonforge S02E06 1080p REPACK"), State::Skipped);
        assert_eq!(st("Moonforge S02E05 1080p"), State::Seen);
        assert_eq!(f.cfg.rules[0].added, 1);
    }

    #[test]
    fn too_many_matches_add_none() {
        let mut f = Feeds::load(None, "0.0.0");
        f.cfg.settings.max_per_check = 2;
        let id = f.add_feed("https://x.example/rss", "X", None, true);
        read(&mut f, id, vec![], false);
        let adds = read(
            &mut f,
            id,
            (0..3)
                .map(|i| raw(&format!("Item {i}"), &format!("g{i}"), i))
                .collect(),
            false,
        );
        assert!(adds.is_empty());
        assert_eq!(f.notices.len(), 1);
        let adds = read(&mut f, id, vec![raw("One more", "z", 9)], false);
        assert_eq!(adds.len(), 1);
    }

    #[test]
    fn data_cap_waits_or_pauses() {
        let mut f = Feeds::load(None, "0.0.0");
        let id = f.add_feed("https://x.example/rss", "X", None, true);
        read(&mut f, id, vec![], false);
        let adds = read(&mut f, id, vec![raw("A", "a", 1)], true);
        assert!(adds[0].paused);
        f.cfg.settings.wait_when_capped = true;
        f.open_page();
        let adds = read(&mut f, id, vec![raw("B", "b", 2)], true);
        assert!(adds.is_empty());
        assert_eq!(f.cfg.waiting.len(), 1);
        let later = f.release_waiting();
        assert_eq!(later.len(), 1);
        assert_eq!(later[0].title, "B");
    }

    #[test]
    fn failures_back_off() {
        let mut f = Feeds::load(None, "0.0.0");
        let id = f.add_feed("https://x.example/rss", "X", None, false);
        let before = Instant::now();
        f.on_done(
            Done {
                feed: id,
                url: "https://x.example/rss".into(),
                outcome: Outcome::Failed {
                    why: "Not reachable".into(),
                    retry_after: None,
                },
            },
            false,
        );
        let feed = &f.cfg.feeds[0];
        assert_eq!(feed.error.as_deref(), Some("Not reachable"));
        assert!(f.due[&id] >= before + Duration::from_secs(55 * 60));
    }

    #[test]
    fn a_site_cannot_ask_to_wait_forever() {
        let mut f = Feeds::load(None, "0.0.0");
        let id = f.add_feed("https://x.example/rss", "X", None, false);
        let failed = Done {
            feed: id,
            url: "https://x.example/rss".into(),
            outcome: Outcome::Failed {
                why: "The site asks to slow down".into(),
                retry_after: Some(Duration::from_secs(u64::MAX)),
            },
        };
        f.on_done(failed, false);
        assert!(f.due[&id] <= Instant::now() + MAX_WAIT);
    }

    #[test]
    fn rule_words_from_a_title() {
        assert_eq!(
            rule_words("Moonforge S02E06 The Glass Orchard 1080p WEB"),
            "moonforge 1080p"
        );
        assert_eq!(
            rule_words("Northwind.Linux.24.10.2.amd64.DVD"),
            "northwind linux"
        );
        assert_eq!(title_case("moonforge 1080p"), "Moonforge 1080p");
    }
}
