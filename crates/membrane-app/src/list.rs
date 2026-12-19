//! The torrent list: sidebar views, filters, search, sorting and selection. No UI types here,
//! so it can be tested on its own.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
};

use chrono::{DateTime, Datelike, Local, TimeZone};
use membrane_core::{Shape, Status, TorrentRow};

use crate::paths;

/// The sidebar's status filters, in order (index shared with the UI). Errors shows only
/// while some torrent has one.
pub const FILTERS: [&str; 6] = [
    "All torrents",
    "Downloading",
    "Seeding",
    "Paused",
    "Completed",
    "Errors",
];
pub const ERRORS: usize = 5;
/// Sidebar keys from here up are starred folders (index into the favourites).
pub const FOLDER_KEY: usize = 100;

/// What the list shows: torrents in a state, or those saved under a starred folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filter {
    Status(usize),
    Folder(PathBuf),
}

impl Default for Filter {
    fn default() -> Self {
        Filter::Status(0)
    }
}

/// Sort keys, in the order the Sort menu lists them (index shared with the UI).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    /// What is moving first: downloading, file list, stuck, errors, queued, paused, then
    /// the finished ones (uploading first). Has no direction.
    Activity,
    Name,
    Added,
    Size,
    Progress,
    /// Time left, then Done: running ones by time left, the ones not moving, then the
    /// finished ones by when they finished.
    TimeLeft,
    Down,
    Up,
    Ratio,
    Peers,
}

const KEYS: [SortKey; 10] = [
    SortKey::Activity,
    SortKey::Name,
    SortKey::Added,
    SortKey::Size,
    SortKey::Progress,
    SortKey::TimeLeft,
    SortKey::Down,
    SortKey::Up,
    SortKey::Ratio,
    SortKey::Peers,
];
/// Names kept in settings, in the order of `KEYS`.
const SLUGS: [&str; 10] = [
    "activity",
    "name",
    "added",
    "size",
    "progress",
    "time-left",
    "down",
    "up",
    "ratio",
    "peers",
];

impl SortKey {
    pub fn from_index(i: i32) -> Option<Self> {
        KEYS.get(usize::try_from(i).ok()?).copied()
    }

    pub fn index(self) -> i32 {
        self as i32
    }

    pub fn slug(self) -> &'static str {
        SLUGS[self as usize]
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        SLUGS.iter().position(|x| *x == s).map(|i| KEYS[i])
    }
}

/// A view's sort: the key, and whether it runs against the key's own order (A to Z,
/// newest, biggest, soonest, fastest, highest, most first).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    pub key: SortKey,
    pub rev: bool,
}

/// When it was added, for the Added filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Added {
    Today,
    Week,
    Month,
}

/// One filter picked from the search field. Two of one kind mean either; different
/// kinds mean both. Name filters all have to match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chip {
    Folder(PathBuf),
    Tracker(String),
    Added(Added),
    Name(String),
}

impl Chip {
    fn kind(&self) -> u8 {
        match self {
            Chip::Folder(_) => 0,
            Chip::Tracker(_) => 1,
            Chip::Added(_) => 2,
            Chip::Name(_) => 3,
        }
    }
}

#[derive(Default)]
pub struct ListState {
    pub filter: Filter,
    search: String,
    /// Each view's own sort, by `view_key`; views not in here use their default.
    sorts: HashMap<String, Sort>,
    chips: Vec<Chip>,
    /// For tests: the time to count days from instead of the clock.
    pub now: Option<DateTime<Local>>,
    selected: BTreeSet<usize>,
    anchor: Option<usize>,
    rows: Vec<TorrentRow>,
    /// Indexes into `rows`, in display order.
    visible: Vec<usize>,
}

impl ListState {
    pub fn set_rows(&mut self, rows: Vec<TorrentRow>) {
        self.rows = rows;
        let ids: BTreeSet<usize> = self.rows.iter().map(|r| r.id).collect();
        self.selected.retain(|id| ids.contains(id));
        if self.anchor.is_some_and(|a| !ids.contains(&a)) {
            self.anchor = None;
        }
        self.recompute();
    }

    pub fn set_search(&mut self, text: &str) {
        self.search = text.trim().to_lowercase();
        self.recompute();
    }

    pub fn set_filter(&mut self, filter: Filter) {
        self.filter = filter;
        self.recompute();
    }

    pub fn chips(&self) -> &[Chip] {
        &self.chips
    }

    /// Adds a filter, or takes it away if it is on. Only one Added filter at a time.
    pub fn toggle_chip(&mut self, chip: Chip) {
        if let Some(i) = self.chips.iter().position(|c| c == &chip) {
            self.chips.remove(i);
        } else {
            if matches!(chip, Chip::Added(_)) {
                self.chips.retain(|c| !matches!(c, Chip::Added(_)));
            }
            if !matches!(&chip, Chip::Name(n) if n.is_empty()) {
                self.chips.push(chip);
            }
        }
        self.recompute();
    }

    pub fn remove_chip(&mut self, i: usize) {
        if i < self.chips.len() {
            self.chips.remove(i);
            self.recompute();
        }
    }

    pub fn clear_chips(&mut self) {
        self.chips.clear();
        self.search.clear();
        self.recompute();
    }

    /// The current view's sort.
    pub fn sort(&self) -> Sort {
        self.sort_of(&self.filter)
    }

    pub fn sort_of(&self, view: &Filter) -> Sort {
        self.sorts
            .get(&view_key(view))
            .copied()
            .unwrap_or_else(|| default_sort(view))
    }

    /// Sort menu: sort the current view by this key, in the key's own order; picking the
    /// current key keeps its direction.
    pub fn pick_sort(&mut self, key: SortKey) {
        let cur = self.sort();
        let rev = key == cur.key && cur.rev;
        self.set_sort(Sort { key, rev });
    }

    /// Sort menu: the key's own order, or the other way.
    pub fn set_sort_rev(&mut self, rev: bool) {
        let cur = self.sort();
        self.set_sort(Sort {
            rev: rev && cur.key != SortKey::Activity,
            ..cur
        });
    }

    fn set_sort(&mut self, sort: Sort) {
        let key = view_key(&self.filter);
        if sort == default_sort(&self.filter) {
            self.sorts.remove(&key);
        } else {
            self.sorts.insert(key, sort);
        }
        self.recompute();
    }

    /// The sorts that differ from the defaults, to keep in settings: "view" to "key" or
    /// "key:rev".
    pub fn saved_sorts(&self) -> BTreeMap<String, String> {
        self.sorts
            .iter()
            .map(|(view, s)| {
                let v = if s.rev {
                    format!("{}:rev", s.key.slug())
                } else {
                    s.key.slug().into()
                };
                (view.clone(), v)
            })
            .collect()
    }

    pub fn load_sorts(&mut self, saved: &BTreeMap<String, String>) {
        self.sorts = saved
            .iter()
            .filter_map(|(view, v)| {
                let (slug, rev) = match v.strip_suffix(":rev") {
                    Some(s) => (s, true),
                    None => (v.as_str(), false),
                };
                Some((
                    view.clone(),
                    Sort {
                        key: SortKey::from_slug(slug)?,
                        rev,
                    },
                ))
            })
            .collect();
        self.recompute();
    }

    fn now(&self) -> DateTime<Local> {
        self.now.unwrap_or_else(Local::now)
    }

    /// Passes the filters and the search (whatever the view).
    pub fn passes(&self, r: &TorrentRow) -> bool {
        self.passes_with(r, &self.chips)
            && (self.search.is_empty() || r.name.to_lowercase().contains(&self.search))
    }

    fn passes_with(&self, r: &TorrentRow, chips: &[Chip]) -> bool {
        let now = self.now();
        let mut kinds = [None::<bool>; 3];
        for c in chips {
            let hit = match c {
                Chip::Folder(f) => paths::same_folder(&save_folder(r), f),
                Chip::Tracker(h) => r.trackers.iter().any(|t| t == h),
                Chip::Added(a) => added_within(r, *a, now),
                Chip::Name(n) => {
                    if !r.name.to_lowercase().contains(n.as_str()) {
                        return false;
                    }
                    continue;
                }
            };
            let k = &mut kinds[c.kind() as usize];
            *k = Some(k.unwrap_or(false) || hit);
        }
        kinds.iter().all(|k| k.unwrap_or(true))
    }

    /// How many torrents in the current view this filter would leave, with the other
    /// kinds of filter on (for the filter menu).
    pub fn chip_count(&self, chip: &Chip) -> usize {
        let mut chips: Vec<Chip> = self
            .chips
            .iter()
            .filter(|c| c.kind() != chip.kind() || matches!(c, Chip::Name(_)))
            .cloned()
            .collect();
        chips.push(chip.clone());
        self.rows
            .iter()
            .filter(|r| matches_filter(r, &self.filter) && self.passes_with(r, &chips))
            .count()
    }

    /// Torrents in a view, after the filters and the search (the sidebar's counts).
    pub fn count(&self, view: &Filter) -> usize {
        self.rows
            .iter()
            .filter(|r| matches_filter(r, view) && self.passes(r))
            .count()
    }

    /// Torrents in the current view before the filters and the search.
    pub fn view_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| matches_filter(r, &self.filter))
            .count()
    }

    /// Every save folder and tracker host torrents use, for the filter menu.
    pub fn folders_and_trackers(&self) -> (Vec<PathBuf>, Vec<(String, bool)>) {
        let mut folders: Vec<PathBuf> = Vec::new();
        let mut hosts: BTreeMap<String, bool> = BTreeMap::new();
        for r in &self.rows {
            let f = save_folder(r);
            if !f.as_os_str().is_empty() && !folders.iter().any(|x| paths::same_folder(x, &f)) {
                folders.push(f);
            }
            for h in &r.trackers {
                *hosts.entry(h.clone()).or_default() |= r.private;
            }
        }
        folders.sort_by_key(|f| f.to_string_lossy().to_lowercase());
        (folders, hosts.into_iter().collect())
    }

    /// The quiet label a row sits under, for the current sort (None: no label).
    pub fn group(&self, r: &TorrentRow) -> Option<String> {
        group(r, self.sort().key, self.now())
    }

    fn recompute(&mut self) {
        let sort = self.sort();
        let mut visible: Vec<usize> = (0..self.rows.len())
            .filter(|&i| {
                let r = &self.rows[i];
                matches_filter(r, &self.filter) && self.passes(r)
            })
            .collect();
        visible.sort_by(|&a, &b| {
            let (a, b) = (&self.rows[a], &self.rows[b]);
            // Rows under a label stay together, in the order of the labels.
            band(a, sort.key)
                .cmp(&band(b, sort.key))
                .then_with(|| {
                    let o = compare(a, b, sort.key);
                    if sort.rev { o.reverse() } else { o }
                })
                // Ties keep the added order, so rows don't jump around every second.
                .then(a.id.cmp(&b.id))
        });
        self.visible = visible;
        // Actions only touch rows the user can see.
        let shown: BTreeSet<usize> = self.visible().map(|r| r.id).collect();
        self.selected.retain(|id| shown.contains(id));
    }

    pub fn all(&self) -> &[TorrentRow] {
        &self.rows
    }

    pub fn visible(&self) -> impl Iterator<Item = &TorrentRow> {
        self.visible.iter().map(|&i| &self.rows[i])
    }

    pub fn is_selected(&self, id: usize) -> bool {
        self.selected.contains(&id)
    }

    /// Click on a row. Ctrl toggles it, Shift selects the range from the last click.
    pub fn press(&mut self, id: usize, ctrl: bool, shift: bool) {
        let order: Vec<usize> = self.visible().map(|r| r.id).collect();
        match (ctrl, shift, self.anchor) {
            (_, true, Some(anchor)) => {
                let (Some(a), Some(b)) = (
                    order.iter().position(|&x| x == anchor),
                    order.iter().position(|&x| x == id),
                ) else {
                    self.selected = BTreeSet::from([id]);
                    self.anchor = Some(id);
                    return;
                };
                let (lo, hi) = (a.min(b), a.max(b));
                if !ctrl {
                    self.selected.clear();
                }
                self.selected.extend(&order[lo..=hi]);
            }
            (true, _, _) => {
                if !self.selected.remove(&id) {
                    self.selected.insert(id);
                }
                self.anchor = Some(id);
            }
            _ => {
                self.selected = BTreeSet::from([id]);
                self.anchor = Some(id);
            }
        }
    }

    /// Right click: act on the row under the pointer unless it's part of the selection.
    pub fn press_for_menu(&mut self, id: usize) {
        if !self.selected.contains(&id) {
            self.selected = BTreeSet::from([id]);
            self.anchor = Some(id);
        }
    }

    pub fn select_all(&mut self) {
        self.selected = self.visible().map(|r| r.id).collect();
    }

    pub fn selected_rows(&self) -> impl Iterator<Item = &TorrentRow> {
        self.rows.iter().filter(|r| self.selected.contains(&r.id))
    }

    /// The torrent the detail bubble shows: the last one clicked, if still selected,
    /// else the first selected one.
    pub fn focused(&self) -> Option<&TorrentRow> {
        let id = self
            .anchor
            .filter(|a| self.selected.contains(a))
            .or_else(|| self.selected.first().copied())?;
        self.rows.iter().find(|r| r.id == id)
    }

    pub fn selected_ids(&self) -> Vec<usize> {
        self.selected.iter().copied().collect()
    }

    pub fn can_resume(&self) -> bool {
        self.selected_rows().any(|r| {
            !r.pending && matches!(r.status, Status::Paused | Status::Error | Status::Queued)
        })
    }

    pub fn can_pause(&self) -> bool {
        self.selected_rows().any(|r| {
            !r.pending && !matches!(r.status, Status::Paused | Status::Error | Status::Fetching)
        })
    }

    pub fn can_remove(&self) -> bool {
        !self.selected.is_empty()
    }
}

fn finished(r: &TorrentRow) -> bool {
    !r.pending && r.total_bytes > 0 && r.done_bytes >= r.total_bytes
}

/// Where it was saved: a multi-file torrent's own folder sits inside its save folder.
pub fn save_folder(r: &TorrentRow) -> PathBuf {
    match (&r.shape, r.folder.file_name(), r.folder.parent()) {
        (Shape::Folder, Some(n), Some(p)) if n.to_string_lossy() == r.name => p.to_owned(),
        _ => r.folder.clone(),
    }
}

/// The key a view's sort is kept under: "status-2", or "folder:" and the folder.
fn view_key(view: &Filter) -> String {
    match view {
        Filter::Status(i) => format!("status-{i}"),
        Filter::Folder(f) => format!("folder:{}", f.display()),
    }
}

/// Seeding starts by upload speed, Downloading by time left, Paused and Completed by
/// date added; everything else by Activity.
fn default_sort(view: &Filter) -> Sort {
    let key = match view {
        Filter::Status(1) => SortKey::TimeLeft,
        Filter::Status(2) => SortKey::Up,
        Filter::Status(3) | Filter::Status(4) => SortKey::Added,
        _ => SortKey::Activity,
    };
    Sort { key, rev: false }
}

fn when_added(r: &TorrentRow) -> Option<DateTime<Local>> {
    Local.timestamp_opt(r.added_at?, 0).single()
}

fn added_within(r: &TorrentRow, a: Added, now: DateTime<Local>) -> bool {
    let Some(at) = when_added(r) else {
        return false;
    };
    let days = (now.date_naive() - at.date_naive()).num_days();
    match a {
        Added::Today => days == 0,
        Added::Week => days < 7,
        Added::Month => at.year() == now.year() && at.month() == now.month(),
    }
}

/// Activity's order of states.
fn activity_rank(r: &TorrentRow) -> u8 {
    if finished(r) {
        return 6;
    }
    if has_error(r) {
        return 3;
    }
    match r.status {
        Status::Downloading => 0,
        Status::Fetching | Status::Checking => 1,
        Status::Stalled => 2,
        Status::Error => 3,
        Status::Queued => 4,
        Status::Paused | Status::Seeding => 5,
    }
}

/// Which label a row sits under; rows sort by this first and the direction never flips it.
fn band(r: &TorrentRow, key: SortKey) -> u8 {
    match key {
        SortKey::Activity => activity_rank(r),
        SortKey::TimeLeft => time_band(r),
        SortKey::Down => u8::from(r.down_speed < 1.0),
        SortKey::Up => u8::from(r.up_speed < 1.0),
        SortKey::Peers => u8::from(r.peers_live == 0),
        SortKey::Added => u8::from(r.added_at.is_none()),
        _ => 0,
    }
}

/// Time left's three parts: running with an estimate, not moving, done.
fn time_band(r: &TorrentRow) -> u8 {
    if finished(r) {
        2
    } else if r.eta.is_some() && r.status == Status::Downloading {
        0
    } else {
        1
    }
}

fn group(r: &TorrentRow, key: SortKey, now: DateTime<Local>) -> Option<String> {
    let label = match key {
        SortKey::Activity if finished(r) => "Finished",
        SortKey::TimeLeft => match time_band(r) {
            0 => return None,
            1 => "Not moving: stuck, waiting or paused",
            _ => "Done",
        },
        SortKey::Down if r.down_speed < 1.0 => "Not downloading",
        SortKey::Up if r.up_speed < 1.0 => "Not uploading",
        SortKey::Peers if r.peers_live == 0 => "No peers",
        SortKey::Added => return Some(added_group(r, now)),
        _ => return None,
    };
    Some(label.into())
}

/// Today, Yesterday, Past 7 days, Earlier in December, then months.
fn added_group(r: &TorrentRow, now: DateTime<Local>) -> String {
    let Some(at) = when_added(r) else {
        return "Date not known".into();
    };
    let days = (now.date_naive() - at.date_naive()).num_days();
    match days {
        ..=0 => "Today".into(),
        1 => "Yesterday".into(),
        2..7 => "Past 7 days".into(),
        _ if at.year() == now.year() && at.month() == now.month() => {
            format!("Earlier in {}", at.format("%B"))
        }
        _ if at.year() == now.year() => at.format("%B").to_string(),
        _ => at.format("%B %Y").to_string(),
    }
}

fn has_error(r: &TorrentRow) -> bool {
    r.status == Status::Error || r.error.as_deref().is_some_and(|e| !e.is_empty())
}

/// Saved in this folder or below it (a multi-file torrent's own folder sits inside it).
pub fn in_folder(r: &TorrentRow, folder: &Path) -> bool {
    !r.folder.as_os_str().is_empty() && r.folder.starts_with(folder)
}

pub fn matches_filter(r: &TorrentRow, filter: &Filter) -> bool {
    let filter = match filter {
        Filter::Folder(f) => return in_folder(r, f),
        Filter::Status(i) => *i,
    };
    match filter {
        1 => matches!(
            r.status,
            Status::Downloading
                | Status::Stalled
                | Status::Queued
                | Status::Checking
                | Status::Fetching
        ),
        2 => r.status == Status::Seeding,
        // Paused at 100 % reads "Completed" in the row, so it is counted there.
        3 => r.status == Status::Paused && !finished(r),
        4 => finished(r),
        ERRORS => has_error(r),
        _ => true,
    }
}

/// Two rows in the key's own order (the direction flips it).
fn compare(a: &TorrentRow, b: &TorrentRow, key: SortKey) -> Ordering {
    let f = |x: f64, y: f64| x.partial_cmp(&y).unwrap_or(Ordering::Equal);
    match key {
        SortKey::Activity => match activity_rank(a) {
            // No estimate yet: under the ones that have one.
            0 => a
                .eta
                .map_or(u64::MAX, |d| d.as_secs())
                .cmp(&b.eta.map_or(u64::MAX, |d| d.as_secs())),
            6 => f(b.up_speed, a.up_speed).then(b.completed_at.cmp(&a.completed_at)),
            _ => Ordering::Equal,
        },
        SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        SortKey::Added => b.added_at.cmp(&a.added_at),
        SortKey::Size => b.total_bytes.cmp(&a.total_bytes),
        SortKey::Progress => f(b.progress() as f64, a.progress() as f64),
        SortKey::TimeLeft => match time_band(a) {
            0 => a.eta.cmp(&b.eta),
            // Done: the latest done on top; no date (finished before it was kept) last.
            2 => b.completed_at.cmp(&a.completed_at),
            _ => Ordering::Equal,
        },
        SortKey::Down => f(b.down_speed, a.down_speed),
        SortKey::Up => f(b.up_speed, a.up_speed),
        SortKey::Ratio => f(b.ratio() as f64, a.ratio() as f64),
        SortKey::Peers => b
            .peers_live
            .cmp(&a.peers_live)
            .then(b.peers_seen.cmp(&a.peers_seen)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: usize, name: &str, status: Status, total: u64, down: f64) -> TorrentRow {
        TorrentRow {
            id,
            info_hash: format!("h{id}"),
            completed_at: None,
            added_at: None,
            name: name.into(),
            total_bytes: total,
            done_bytes: 0,
            uploaded_bytes: 0,
            status,
            down_speed: down,
            up_speed: 0.0,
            eta: None,
            peers_live: 0,
            peers_seen: 0,
            error: None,
            pending: false,
            folder: PathBuf::from(format!(
                "/data/{}",
                if id.is_multiple_of(2) {
                    "Video"
                } else {
                    "Audio"
                }
            )),
            shape: Default::default(),
            trackers: Vec::new(),
            private: false,
            partial: None,
            swarm: None,
        }
    }

    fn state() -> ListState {
        let mut s = ListState::default();
        s.set_rows(vec![
            row(0, "Moonforge OS", Status::Downloading, 300, 5.0),
            row(1, "Starfall Recordings", Status::Seeding, 100, 0.0),
            row(2, "Mirelle Dataset", Status::Paused, 200, 0.0),
            row(3, "Kestrel assets", Status::Error, 50, 0.0),
        ]);
        s
    }

    fn ids(s: &ListState) -> Vec<usize> {
        s.visible().map(|r| r.id).collect()
    }

    #[test]
    fn filters_and_search() {
        let mut s = state();
        s.set_filter(Filter::Status(3));
        assert_eq!(ids(&s), [2]);
        s.set_filter(Filter::Status(ERRORS));
        assert_eq!(ids(&s), [3]);
        s.set_filter(Filter::Folder("/data/Audio".into()));
        // Activity: the error first, then the rest.
        assert_eq!(ids(&s), [3, 1]);
        s.set_filter(Filter::Folder("/data/Aud".into()));
        assert_eq!(ids(&s), [] as [usize; 0]);
        s.set_filter(Filter::Status(0));
        s.set_search("  STAR ");
        assert_eq!(ids(&s), [1]);
        s.set_search("");
        assert_eq!(ids(&s), [0, 3, 1, 2]);
    }

    #[test]
    fn each_view_keeps_its_own_sort() {
        let mut l = ListState::default();
        assert_eq!(l.sort().key, SortKey::Activity);
        l.pick_sort(SortKey::Size);
        l.set_sort_rev(true);
        l.pick_sort(SortKey::Size);
        assert_eq!(
            l.sort(),
            Sort {
                key: SortKey::Size,
                rev: true
            }
        );
        l.set_filter(Filter::Status(2));
        assert_eq!(l.sort().key, SortKey::Up);
        l.set_filter(Filter::Status(0));
        assert_eq!(l.sort().key, SortKey::Size);
        // Activity has no direction.
        l.pick_sort(SortKey::Activity);
        l.set_sort_rev(true);
        assert!(!l.sort().rev);
        // Only what differs from the defaults is kept, and it comes back.
        l.set_filter(Filter::Status(3));
        l.pick_sort(SortKey::Name);
        l.set_sort_rev(true);
        let saved = l.saved_sorts();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved["status-3"], "name:rev");
        let mut m = ListState::default();
        m.load_sorts(&saved);
        m.set_filter(Filter::Status(3));
        assert_eq!(
            m.sort(),
            Sort {
                key: SortKey::Name,
                rev: true
            }
        );
    }

    #[test]
    fn sorting_by_size_and_name() {
        let mut s = state();
        s.pick_sort(SortKey::Size);
        assert_eq!(ids(&s), [0, 2, 1, 3]);
        s.set_sort_rev(true);
        assert_eq!(ids(&s), [3, 1, 2, 0]);
        s.pick_sort(SortKey::Name);
        assert_eq!(ids(&s), [3, 2, 0, 1]);
    }

    #[test]
    fn activity_puts_moving_first_and_finished_last() {
        use std::time::Duration;
        let mut rows = vec![
            row(0, "Moonforge OS", Status::Paused, 100, 0.0),
            row(1, "Starfall Recordings", Status::Seeding, 100, 0.0),
            row(2, "Mirelle Dataset", Status::Downloading, 100, 5.0),
            row(3, "Kestrel assets", Status::Downloading, 100, 5.0),
            row(4, "Lumen Archive", Status::Seeding, 100, 0.0),
            row(5, "Harbor maps", Status::Queued, 100, 0.0),
        ];
        rows[2].eta = Some(Duration::from_secs(3600));
        rows[3].eta = Some(Duration::from_secs(60));
        for i in [1, 4] {
            rows[i].done_bytes = 100;
        }
        rows[4].up_speed = 2000.0;
        let mut s = ListState::default();
        s.set_rows(rows);
        assert_eq!(ids(&s), [3, 2, 5, 0, 4, 1]);
        assert_eq!(s.group(&s.all()[1]).as_deref(), Some("Finished"));
        assert_eq!(s.group(&s.all()[0]), None);
    }

    #[test]
    fn time_left_then_done() {
        use std::time::Duration;
        let mut rows = vec![
            row(0, "Moonforge OS", Status::Downloading, 100, 5.0),
            row(1, "Starfall Recordings", Status::Seeding, 100, 0.0),
            row(2, "Mirelle Dataset", Status::Paused, 100, 0.0),
            row(3, "Kestrel assets", Status::Downloading, 100, 5.0),
            row(4, "Lumen Archive", Status::Seeding, 100, 0.0),
        ];
        rows[0].eta = Some(Duration::from_secs(60));
        rows[3].eta = Some(Duration::from_secs(3600));
        for (i, at) in [(1, 1000), (4, 2000)] {
            rows[i].done_bytes = 100;
            rows[i].completed_at = Some(at);
        }
        let mut s = ListState::default();
        s.set_rows(rows);
        s.pick_sort(SortKey::TimeLeft);
        // Running soonest first, then not moving, then done with the latest on top.
        assert_eq!(ids(&s), [0, 3, 2, 4, 1]);
        // The other way flips inside each part; the parts stay put.
        s.set_sort_rev(true);
        assert_eq!(ids(&s), [3, 0, 2, 1, 4]);
        let labels: Vec<Option<String>> = s.visible().map(|r| s.group(r)).collect();
        assert_eq!(labels[0], None);
        assert_eq!(
            labels[2].as_deref(),
            Some("Not moving: stuck, waiting or paused")
        );
        assert_eq!(labels[4].as_deref(), Some("Done"));
    }

    #[test]
    fn idle_ones_sit_under_their_label() {
        let mut s = state();
        s.pick_sort(SortKey::Down);
        assert_eq!(ids(&s), [0, 1, 2, 3]);
        s.set_sort_rev(true);
        assert_eq!(ids(&s)[0], 0);
        assert_eq!(s.group(&s.all()[1]).as_deref(), Some("Not downloading"));
    }

    #[test]
    fn filters_combine_and_counts_follow() {
        let mut rows = vec![
            row(0, "Moonforge OS", Status::Downloading, 300, 5.0),
            row(1, "Starfall Recordings", Status::Seeding, 100, 0.0),
            row(2, "Mirelle Dataset", Status::Paused, 200, 0.0),
            row(3, "Kestrel assets", Status::Error, 50, 0.0),
        ];
        rows[0].trackers = vec!["tracker.moonforge.example".into()];
        rows[1].trackers = vec![
            "tracker.moonforge.example".into(),
            "open.starfall.test".into(),
        ];
        rows[3].trackers = vec!["open.starfall.test".into()];
        rows[3].private = true;
        let mut s = ListState::default();
        s.set_rows(rows);
        // Two folders: either one.
        s.toggle_chip(Chip::Folder("/data/Video".into()));
        s.toggle_chip(Chip::Folder("/data/Audio".into()));
        assert_eq!(ids(&s), [0, 3, 1, 2]);
        // A folder and a tracker: both.
        s.toggle_chip(Chip::Tracker("open.starfall.test".into()));
        assert_eq!(ids(&s), [3, 1]);
        assert_eq!(s.count(&Filter::Status(2)), 1);
        assert_eq!(s.count(&Filter::Status(1)), 0);
        assert_eq!(s.view_count(), 4);
        // What another tracker would leave, with the folders still on.
        assert_eq!(
            s.chip_count(&Chip::Tracker("tracker.moonforge.example".into())),
            2
        );
        s.toggle_chip(Chip::Tracker("open.starfall.test".into()));
        assert_eq!(s.chips().len(), 2);
        s.remove_chip(0);
        assert_eq!(ids(&s), [3, 1]);
        s.toggle_chip(Chip::Name("kestrel".into()));
        assert_eq!(ids(&s), [3]);
        s.set_search("star");
        assert_eq!(ids(&s), [] as [usize; 0]);
        s.clear_chips();
        assert_eq!(ids(&s), [0, 3, 1, 2]);
        let (folders, trackers) = s.folders_and_trackers();
        assert_eq!(
            folders,
            [PathBuf::from("/data/Audio"), PathBuf::from("/data/Video")]
        );
        assert_eq!(
            trackers,
            [
                ("open.starfall.test".to_string(), true),
                ("tracker.moonforge.example".to_string(), false)
            ]
        );
    }

    #[test]
    fn added_filter_and_labels() {
        let now = Local.with_ymd_and_hms(2026, 12, 17, 15, 0, 0).unwrap();
        let at = |d: i64| (now - chrono::Duration::days(d)).timestamp();
        let mut rows = vec![
            row(0, "Moonforge OS", Status::Downloading, 300, 5.0),
            row(1, "Starfall Recordings", Status::Seeding, 100, 0.0),
            row(2, "Mirelle Dataset", Status::Paused, 200, 0.0),
            row(3, "Kestrel assets", Status::Seeding, 50, 0.0),
            row(4, "Lumen Archive", Status::Seeding, 50, 0.0),
        ];
        rows[0].added_at = Some(at(0));
        rows[1].added_at = Some(at(1));
        rows[2].added_at = Some(at(4));
        rows[3].added_at = Some(at(30));
        let mut s = ListState {
            now: Some(now),
            ..Default::default()
        };
        s.set_rows(rows);
        s.pick_sort(SortKey::Added);
        assert_eq!(ids(&s), [0, 1, 2, 3, 4]);
        let labels: Vec<String> = s.visible().filter_map(|r| s.group(r)).collect();
        assert_eq!(
            labels,
            [
                "Today",
                "Yesterday",
                "Past 7 days",
                "November",
                "Date not known"
            ]
        );
        s.toggle_chip(Chip::Added(Added::Week));
        assert_eq!(ids(&s), [0, 1, 2]);
        s.toggle_chip(Chip::Added(Added::Today));
        assert_eq!(s.chips().len(), 1);
        assert_eq!(ids(&s), [0]);
    }

    #[test]
    fn save_folder_leaves_out_the_torrents_own_folder() {
        let mut r = row(0, "Moonforge OS", Status::Paused, 1, 0.0);
        r.shape = Shape::Folder;
        r.folder = PathBuf::from("/data/Video/Moonforge OS");
        assert_eq!(save_folder(&r), PathBuf::from("/data/Video"));
        r.shape = Shape::File("Moonforge OS.iso".into());
        r.folder = PathBuf::from("/data/Video");
        assert_eq!(save_folder(&r), PathBuf::from("/data/Video"));
    }

    #[test]
    fn selection() {
        let mut s = state();
        // Shown in Activity's order: 0, 3, 1, 2.
        s.press(1, false, false);
        s.press(3, false, true);
        assert_eq!(s.selected_ids(), [1, 3]);
        assert!(s.can_resume() && s.can_pause());
        s.press(2, true, false);
        assert_eq!(s.selected_ids(), [1, 2, 3]);
        s.press_for_menu(0);
        assert_eq!(s.selected_ids(), [0]);
        assert!(!s.can_resume());
        // Removed torrents drop out of the selection.
        s.select_all();
        s.set_rows(vec![row(
            1,
            "Starfall Recordings",
            Status::Seeding,
            100,
            0.0,
        )]);
        assert_eq!(s.selected_ids(), [1]);
    }
}
