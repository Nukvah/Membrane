//! Data used this month, counted per day, for the monthly data cap.
//!
//! Saved in the state folder as `usage.toml`: the month and, for each day so far, the
//! bytes received and sent. A new month starts from zero on the 1st (local time).
//!
//! Ended months are kept in `usage-history.toml` for the Statistics page, with the date
//! counting started and how many torrents were added and finished since.

use std::path::PathBuf;

use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Month {
    /// "2026-12".
    pub month: String,
    /// Index 0 is the 1st. `[down, up]` bytes.
    pub days: Vec<[u64; 2]>,
    /// The 80 % warning was shown this month.
    pub warned: bool,
    /// The cap was reached this month and its action has run.
    pub capped: bool,
    /// Torrents the "Pause all" action paused, by info hash, to resume next month.
    pub paused_by_cap: Vec<String>,
    /// Resume anyway: the cap was reached and the user chose to carry on until the 1st.
    pub carry_on: bool,
}

impl Month {
    pub fn new(today: NaiveDate) -> Self {
        Self {
            month: month_key(today),
            ..Default::default()
        }
    }

    pub fn down(&self) -> u64 {
        self.days.iter().map(|d| d[0]).sum()
    }

    pub fn up(&self) -> u64 {
        self.days.iter().map(|d| d[1]).sum()
    }

    /// What counts towards the cap.
    pub fn used(&self, count_uploads: bool) -> u64 {
        self.down() + if count_uploads { self.up() } else { 0 }
    }

    /// Where this month will end up at the pace so far (bytes).
    pub fn projection(&self, today: NaiveDate, count_uploads: bool) -> u64 {
        let elapsed = today.day() as f64;
        (self.used(count_uploads) as f64 / elapsed * days_in_month(today) as f64) as u64
    }
}

/// An ended month, kept for Statistics.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PastMonth {
    /// "2026-11".
    pub month: String,
    /// Index 0 is the 1st. `[down, up]` bytes.
    pub days: Vec<[u64; 2]>,
}

impl PastMonth {
    pub fn down(&self) -> u64 {
        self.days.iter().map(|d| d[0]).sum()
    }

    pub fn up(&self) -> u64 {
        self.days.iter().map(|d| d[1]).sum()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    /// The first day counted, "2026-12-01".
    pub since: String,
    /// Ended months, oldest first.
    pub months: Vec<PastMonth>,
    /// Torrents added and finished downloading since `since`.
    pub added: u64,
    pub finished: u64,
}

impl History {
    pub fn since(&self) -> Option<NaiveDate> {
        NaiveDate::parse_from_str(&self.since, "%Y-%m-%d").ok()
    }

    pub fn get(&self, month: &str) -> Option<&PastMonth> {
        self.months.iter().find(|m| m.month == month)
    }
}

pub struct Usage {
    file: Option<PathBuf>,
    history_file: Option<PathBuf>,
    pub month: Month,
    pub history: History,
    /// Engine counters at the last count, so only the difference is added.
    last: Option<(u64, u64)>,
    dirty: bool,
    history_dirty: bool,
}

impl Usage {
    pub fn load(state_dir: Option<&std::path::Path>, today: NaiveDate) -> Self {
        let file = state_dir.map(|d| d.join("usage.toml"));
        let month = file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| toml::from_str::<Month>(&t).ok())
            .unwrap_or_else(|| Month::new(today));
        let history_file = state_dir.map(|d| d.join("usage-history.toml"));
        let history = history_file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| toml::from_str::<History>(&t).ok())
            .unwrap_or_default();
        let mut u = Self {
            file,
            history_file,
            month,
            history,
            last: None,
            dirty: false,
            history_dirty: false,
        };
        if u.history.since().is_none() {
            // Counting started with the oldest month still on disk: its first day with data.
            let first = month_start(&u.month.month)
                .and_then(|m| {
                    let i = u.month.days.iter().position(|d| d[0] + d[1] > 0)?;
                    m.with_day(i as u32 + 1)
                })
                .filter(|d| *d <= today)
                .unwrap_or(today);
            u.history.since = first.format("%Y-%m-%d").to_string();
            u.history_dirty = true;
        }
        u.roll(today);
        u
    }

    /// Start a new month if the calendar moved on. Returns the month that ended, if any.
    pub fn roll(&mut self, today: NaiveDate) -> Option<Month> {
        if self.month.month == month_key(today) {
            return None;
        }
        self.dirty = true;
        let ended = std::mem::replace(&mut self.month, Month::new(today));
        if !ended.month.is_empty() && self.history.get(&ended.month).is_none() {
            self.history.months.push(PastMonth {
                month: ended.month.clone(),
                days: ended.days.clone(),
            });
            self.history.months.sort_by(|a, b| a.month.cmp(&b.month));
            self.history_dirty = true;
        }
        Some(ended)
    }

    /// Torrents added and finished downloading since the last call.
    pub fn note(&mut self, added: usize, finished: usize) {
        if added + finished > 0 {
            self.history.added += added as u64;
            self.history.finished += finished as u64;
            self.history_dirty = true;
        }
    }

    /// All time (down, up): the months kept and this one.
    pub fn all_time(&self) -> (u64, u64) {
        let past = self
            .history
            .months
            .iter()
            .filter(|m| m.month != self.month.month);
        let (d, u) = past.fold((0, 0), |(d, u), m| (d + m.down(), u + m.up()));
        (d + self.month.down(), u + self.month.up())
    }

    /// Add what the engine moved since the last call. `total` is the engine's running
    /// count of bytes (down, up) since it started; a smaller number means it restarted.
    pub fn count(&mut self, today: NaiveDate, total: (u64, u64)) {
        let (d, u) = match self.last {
            Some((ld, lu)) if total.0 >= ld && total.1 >= lu => (total.0 - ld, total.1 - lu),
            Some(_) => total,
            None => (0, 0),
        };
        self.last = Some(total);
        if d == 0 && u == 0 {
            return;
        }
        let i = today.day0() as usize;
        if self.month.days.len() <= i {
            self.month.days.resize(i + 1, [0, 0]);
        }
        self.month.days[i][0] += d;
        self.month.days[i][1] += u;
        self.dirty = true;
    }

    /// The engine was replaced: its counters start again from zero.
    pub fn engine_restarted(&mut self) {
        self.last = Some((0, 0));
    }

    pub fn mark(&mut self) {
        self.dirty = true;
    }

    pub fn save(&mut self) {
        if std::mem::take(&mut self.dirty) {
            write_toml(self.file.as_ref(), &self.month);
        }
        if std::mem::take(&mut self.history_dirty) {
            write_toml(self.history_file.as_ref(), &self.history);
        }
    }
}

fn write_toml(file: Option<&PathBuf>, value: &impl Serialize) {
    let Some(file) = file else { return };
    let Ok(text) = toml::to_string(value) else {
        return;
    };
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = file.with_extension("toml.tmp");
    if let Err(e) = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, file)) {
        tracing::warn!("saving {}: {e}", file.display());
    }
}

/// The 1st of a month key ("2026-12").
pub fn month_start(key: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(&format!("{key}-01"), "%Y-%m-%d").ok()
}

pub fn month_key(d: NaiveDate) -> String {
    format!("{:04}-{:02}", d.year(), d.month())
}

pub fn days_in_month(d: NaiveDate) -> u32 {
    let first = d.with_day(1).unwrap();
    let next = first.checked_add_months(chrono::Months::new(1)).unwrap();
    (next - first).num_days() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    #[test]
    fn counts_differences_per_day() {
        let mut u = Usage::load(None, day(12, 5));
        u.count(day(12, 5), (1000, 50)); // first reading only sets the baseline
        u.count(day(12, 5), (3000, 150));
        u.count(day(12, 6), (4000, 150));
        assert_eq!(u.month.days[4], [2000, 100]);
        assert_eq!(u.month.days[5], [1000, 0]);
        assert_eq!(u.month.used(true), 3100);
        assert_eq!(u.month.used(false), 3000);
        // The engine restarted: its counters went back to zero.
        u.engine_restarted();
        u.count(day(12, 6), (500, 10));
        assert_eq!(u.month.days[5], [1500, 10]);
    }

    #[test]
    fn new_month_starts_from_zero() {
        let mut u = Usage::load(None, day(11, 30));
        u.count(day(11, 30), (0, 0));
        u.count(day(11, 30), (10, 0));
        let ended = u.roll(day(12, 1)).unwrap();
        assert_eq!(ended.down(), 10);
        assert_eq!(u.month.month, "2026-12");
        assert_eq!(u.month.used(true), 0);
    }

    #[test]
    fn resume_anyway_lasts_until_the_month_ends() {
        let mut u = Usage::load(None, day(11, 30));
        u.month.capped = true;
        u.month.carry_on = true;
        // Saved and read back, it holds; a file from before it existed reads as off.
        let saved: Month = toml::from_str(&toml::to_string(&u.month).unwrap()).unwrap();
        assert!(saved.carry_on);
        let old: Month = toml::from_str("month = \"2026-11\"\ncapped = true\n").unwrap();
        assert!(!old.carry_on);
        u.roll(day(12, 1)).unwrap();
        assert!(!u.month.carry_on);
        assert!(!u.month.capped);
    }

    #[test]
    fn ended_months_are_kept() {
        let mut u = Usage::load(None, day(11, 30));
        assert_eq!(u.history.since, "2026-11-30");
        u.count(day(11, 30), (0, 0));
        u.count(day(11, 30), (10, 4));
        u.roll(day(12, 1));
        u.count(day(12, 1), (25, 4));
        assert_eq!(u.history.months.len(), 1);
        assert_eq!(u.history.months[0].month, "2026-11");
        assert_eq!(u.history.months[0].days[29], [10, 4]);
        assert_eq!(u.all_time(), (25, 4));
        // Rolling again in the same month keeps one copy.
        assert!(u.roll(day(12, 2)).is_none());
        assert_eq!(u.history.months.len(), 1);
        u.note(2, 1);
        assert_eq!((u.history.added, u.history.finished), (2, 1));
    }

    #[test]
    fn projection_and_month_length() {
        let mut m = Month::new(day(12, 5));
        m.days = vec![[100, 0]; 5];
        assert_eq!(m.projection(day(12, 5), true), 3100);
        assert_eq!(days_in_month(day(2, 10)), 28);
        assert_eq!(days_in_month(day(12, 31)), 31);
    }
}
