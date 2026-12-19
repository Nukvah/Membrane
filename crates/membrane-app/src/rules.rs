//! What Membrane decides on its own every second: the download queue, seeding goals and
//! scheduled limits, plus what it remembers per torrent to do that (`torrents.toml`).
//! No UI or engine calls here, so all of it can be tested with plain rows.

use std::{
    collections::{BTreeMap, HashMap},
    num::NonZeroU32,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use chrono::{Datelike, NaiveDateTime, Timelike};
use membrane_core::{Status, TorrentRow};
use serde::{Deserialize, Serialize};

use crate::settings::{Rate, SLOW_CAP, Schedule, Seeding, Settings};

/// What Membrane keeps per torrent (by info hash).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TorrentMeta {
    /// When it finished downloading (Unix seconds).
    pub completed: Option<i64>,
    /// When it was added (Unix seconds). Unknown for torrents added before Membrane kept it.
    pub added: Option<i64>,
    /// Bytes uploaded over its whole life. The engine only counts since the torrent last
    /// started, so the ratio went back to 0 after every pause or restart.
    pub uploaded: u64,
    /// Waiting in the download queue (paused by Membrane, not by the user).
    pub queued: bool,
    /// Started by the user while the queue was full: runs regardless of the queue.
    pub forced: bool,
    /// Seeding goal reached and acted on; not acted on again if the user resumes it.
    pub goal_done: bool,
    /// Name shown in the list instead of the torrent's own (Rename in the menu).
    pub name: Option<String>,
    /// This torrent's own speed caps (Torrent options); the global ones still apply.
    pub down_limit: Option<Rate>,
    pub up_limit: Option<Rate>,
    /// Own seeding goal instead of the one in Settings.
    pub seeding: Option<Seeding>,
    /// Categories, tags or labels brought over from another app (Settings › Import).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct MetaFile {
    torrents: BTreeMap<String, TorrentMeta>,
    /// Torrents downloading into an "Unfinished" folder: that folder → where the files go
    /// once complete.
    staged: BTreeMap<PathBuf, PathBuf>,
}

pub struct Meta {
    file: Option<PathBuf>,
    pub map: BTreeMap<String, TorrentMeta>,
    pub staged: BTreeMap<PathBuf, PathBuf>,
    /// Engine's uploaded count per torrent id at the last look.
    last_up: HashMap<usize, u64>,
    dirty: bool,
}

impl Meta {
    pub fn load(state_dir: Option<&Path>) -> Self {
        let file = state_dir.map(|d| d.join("torrents.toml"));
        let saved = file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| toml::from_str::<MetaFile>(&t).ok())
            .unwrap_or_default();
        Self {
            file,
            map: saved.torrents,
            staged: saved.staged,
            last_up: HashMap::new(),
            dirty: false,
        }
    }

    pub fn get(&self, hash: &str) -> Option<&TorrentMeta> {
        self.map.get(hash)
    }

    fn entry(&mut self, hash: &str) -> &mut TorrentMeta {
        self.dirty = true;
        self.map.entry(hash.to_owned()).or_default()
    }

    /// Track uploads and completion for the rows the engine reports. `first_seen_done`
    /// gives the completion time for torrents that were finished before Membrane saw them
    /// finish (the time their files were last written). Returns how many torrents are new
    /// and how many were seen finishing their download.
    pub fn observe(
        &mut self,
        rows: &[TorrentRow],
        now: i64,
        first_seen_done: impl Fn(&TorrentRow) -> Option<i64>,
    ) -> (usize, usize) {
        let (mut new, mut finished_now) = (0, 0);
        for r in rows
            .iter()
            .filter(|r| !r.pending && !r.info_hash.is_empty())
        {
            let last = self.last_up.insert(r.id, r.uploaded_bytes);
            let added = match last {
                Some(l) if r.uploaded_bytes >= l => r.uploaded_bytes - l,
                // Counting started again (paused and resumed).
                Some(_) => r.uploaded_bytes,
                // First look since the app started: the engine counts from zero then too.
                None => r.uploaded_bytes,
            };
            let finished = r.total_bytes > 0 && r.done_bytes >= r.total_bytes;
            let has_meta = self.map.contains_key(&r.info_hash);
            if added > 0 {
                self.entry(&r.info_hash).uploaded += added;
            }
            if finished
                && self
                    .map
                    .get(&r.info_hash)
                    .is_none_or(|m| m.completed.is_none())
            {
                // Seen finishing now if it was being watched; else when its files were written.
                let when = if has_meta && last.is_some() {
                    finished_now += 1;
                    now
                } else {
                    first_seen_done(r).unwrap_or(now)
                };
                self.entry(&r.info_hash).completed = Some(when.min(now));
            }
            // Not while checking: a torrent shows 0 % until its saved progress is read.
            if !finished
                && r.status != Status::Checking
                && self
                    .map
                    .get(&r.info_hash)
                    .is_some_and(|m| m.completed.is_some())
            {
                // Files were added (or rechecked and found missing): not complete any more.
                self.entry(&r.info_hash).completed = None;
            }
            if !has_meta {
                // Remember every torrent, so "seen before" above means something. Every
                // torrent already had an entry when this was added, so one without is new.
                self.entry(&r.info_hash).added = Some(now);
                new += 1;
            }
        }
        (new, finished_now)
    }

    /// The torrent left the list. (Not done in `observe`: a torrent being moved is
    /// briefly missing from the engine and must keep what is known about it.)
    pub fn forget(&mut self, hash: &str) {
        if self.map.remove(hash).is_some() {
            self.dirty = true;
        }
    }

    pub fn uploaded(&self, r: &TorrentRow) -> u64 {
        self.get(&r.info_hash)
            .map_or(r.uploaded_bytes, |m| m.uploaded.max(r.uploaded_bytes))
    }

    pub fn ratio(&self, r: &TorrentRow) -> f32 {
        if r.done_bytes == 0 {
            0.0
        } else {
            (self.uploaded(r) as f64 / r.done_bytes as f64) as f32
        }
    }

    pub fn set_queued(&mut self, hash: &str, queued: bool) {
        if self.map.get(hash).is_some_and(|m| m.queued == queued) {
            return;
        }
        self.entry(hash).queued = queued;
    }

    pub fn set_forced(&mut self, hash: &str, forced: bool) {
        if self.map.get(hash).is_some_and(|m| m.forced == forced) {
            return;
        }
        self.entry(hash).forced = forced;
    }

    /// Files downloading into `unfinished` go to `done` when complete.
    pub fn stage(&mut self, unfinished: PathBuf, done: PathBuf) {
        self.staged.insert(unfinished, done);
        self.dirty = true;
    }

    pub fn unstage(&mut self, unfinished: &Path) {
        if self.staged.remove(unfinished).is_some() {
            self.dirty = true;
        }
    }

    /// Change what is kept for one torrent (name, limits, seeding goal).
    pub fn edit(&mut self, hash: &str, f: impl FnOnce(&mut TorrentMeta)) {
        f(self.entry(hash));
    }

    pub fn set_goal_done(&mut self, hash: &str) {
        self.entry(hash).goal_done = true;
    }

    pub fn is_queued(&self, hash: &str) -> bool {
        self.get(hash).is_some_and(|m| m.queued)
    }

    pub fn save(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        let Some(file) = &self.file else { return };
        let Ok(text) = toml::to_string(&MetaFile {
            torrents: self.map.clone(),
            staged: self.staged.clone(),
        }) else {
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
}

/// Torrents to pause and to start so that at most `max` download at once.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct QueueStep {
    pub pause: Vec<usize>,
    pub start: Vec<usize>,
}

/// How long a torrent the queue just started counts as running, while it checks its
/// files and finds peers.
const START_GRACE: Duration = Duration::from_secs(15);

#[derive(Default)]
pub struct Queue {
    started: HashMap<usize, Instant>,
}

impl Queue {
    /// One step of the queue. `hold` stops it starting anything (data cap reached).
    pub fn step(
        &mut self,
        rows: &[TorrentRow],
        meta: &mut Meta,
        max: u32,
        hold: bool,
        now: Instant,
    ) -> QueueStep {
        self.started
            .retain(|_, t| now.duration_since(*t) < START_GRACE);
        let mut step = QueueStep::default();
        let unfinished =
            |r: &&TorrentRow| !r.pending && !(r.total_bytes > 0 && r.done_bytes >= r.total_bytes);
        // Queued torrents that the user started or that turn out finished leave the queue.
        // A finished one the queue had paused goes on to seed: a torrent that was still
        // checking its files (made with Create torrent, or restored at start) looked
        // unfinished until the check was done.
        for r in rows.iter().filter(|r| !r.pending) {
            if meta.is_queued(&r.info_hash)
                && (!unfinished(&r) || !matches!(r.status, Status::Paused | Status::Queued))
            {
                meta.set_queued(&r.info_hash, false);
                if !unfinished(&r) && matches!(r.status, Status::Paused | Status::Queued) && !hold {
                    step.start.push(r.id);
                }
            }
            if meta.get(&r.info_hash).is_some_and(|m| m.forced)
                && (!unfinished(&r) || r.status == Status::Paused)
            {
                meta.set_forced(&r.info_hash, false);
            }
        }
        if max == 0 {
            // No limit: everything waiting may go.
            let waiting: Vec<&TorrentRow> = rows
                .iter()
                .filter(unfinished)
                .filter(|r| meta.is_queued(&r.info_hash))
                .collect();
            for r in waiting {
                if !hold {
                    step.start.push(r.id);
                    meta.set_queued(&r.info_hash, false);
                }
            }
            return step;
        }
        let running: Vec<&TorrentRow> = rows
            .iter()
            .filter(unfinished)
            .filter(|r| !meta.is_queued(&r.info_hash))
            // A torrent checking its files doesn't download yet, and may well be complete:
            // the queue decides about it once the check is done.
            .filter(|r| {
                matches!(
                    r.status,
                    Status::Downloading | Status::Stalled | Status::Fetching
                ) || self.started.contains_key(&r.id)
            })
            .collect();
        let counted: Vec<&&TorrentRow> = running
            .iter()
            .filter(|r| !meta.get(&r.info_hash).is_some_and(|m| m.forced))
            .collect();
        let max = max as usize;
        if counted.len() > max {
            // The ones added last wait.
            let mut extra: Vec<&&TorrentRow> =
                counted.iter().copied().filter(|r| !r.pending).collect();
            extra.sort_by_key(|r| std::cmp::Reverse(r.id));
            for r in extra.into_iter().take(counted.len() - max) {
                if self.started.contains_key(&r.id) && r.status == Status::Paused {
                    continue;
                }
                step.pause.push(r.id);
                meta.set_queued(&r.info_hash, true);
            }
        } else if counted.len() < max && !hold {
            let mut waiting: Vec<&TorrentRow> = rows
                .iter()
                .filter(unfinished)
                .filter(|r| meta.is_queued(&r.info_hash))
                .collect();
            waiting.sort_by_key(|r| r.id);
            for r in waiting.into_iter().take(max - counted.len()) {
                step.start.push(r.id);
                meta.set_queued(&r.info_hash, false);
                self.started.insert(r.id, now);
            }
        }
        step
    }
}

/// The seeding goal for a torrent: its own if it has one, else the one in Settings.
pub fn seeding_for<'a>(r: &TorrentRow, meta: &'a Meta, global: &'a Seeding) -> &'a Seeding {
    meta.get(&r.info_hash)
        .and_then(|m| m.seeding.as_ref())
        .unwrap_or(global)
}

/// Whether a seeding torrent has reached its goal.
pub fn seeding_done(r: &TorrentRow, meta: &Meta, global: &Seeding, now: i64) -> bool {
    let rules = seeding_for(r, meta, global);
    if r.status != Status::Seeding || meta.get(&r.info_hash).is_some_and(|m| m.goal_done) {
        return false;
    }
    let by_ratio = rules.ratio > 0.0 && f64::from(meta.ratio(r)) >= rules.ratio;
    let by_days = rules.days > 0.0
        && meta
            .get(&r.info_hash)
            .and_then(|m| m.completed)
            .is_some_and(|c| (now - c) as f64 >= rules.days * 86400.0);
    by_ratio || by_days
}

/// Whether the scheduled limits apply at this local time.
pub fn schedule_active(s: &Schedule, now: NaiveDateTime) -> bool {
    if !s.on {
        return false;
    }
    let minute = (now.hour() * 60 + now.minute()) as u16;
    let weekday = now.weekday().num_days_from_monday() as usize;
    if s.from == s.to {
        return s.days[weekday];
    }
    if s.from < s.to {
        s.days[weekday] && (s.from..s.to).contains(&minute)
    } else {
        // Over midnight: the evening belongs to today, the early hours to yesterday.
        let yesterday = (weekday + 6) % 7;
        (minute >= s.from && s.days[weekday]) || (minute < s.to && s.days[yesterday])
    }
}

/// The speed caps to use now: the normal or scheduled ones, held to 1 MB/s when the data
/// cap's "Slow" action is on.
pub fn limits(
    s: &Settings,
    scheduled: bool,
    slow: bool,
) -> (Option<NonZeroU32>, Option<NonZeroU32>) {
    let (mut down, mut up) = if scheduled {
        (
            s.schedule.down.bytes_per_sec(),
            s.schedule.up.bytes_per_sec(),
        )
    } else {
        (
            s.speed
                .down_on
                .then(|| s.speed.down.bytes_per_sec())
                .flatten(),
            s.speed.up_on.then(|| s.speed.up.bytes_per_sec()).flatten(),
        )
    };
    if slow {
        let slow = NonZeroU32::new(SLOW_CAP).unwrap();
        down = Some(down.map_or(slow, |d| d.min(slow)));
        up = Some(up.map_or(slow, |u| u.min(slow)));
    }
    (down, up)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn row(id: usize, status: Status, done: u64) -> TorrentRow {
        TorrentRow {
            id,
            info_hash: format!("h{id}"),
            name: format!("Starfall {id}"),
            total_bytes: 100,
            done_bytes: done,
            uploaded_bytes: 0,
            status,
            down_speed: 0.0,
            up_speed: 0.0,
            eta: None,
            peers_live: 0,
            peers_seen: 0,
            error: None,
            pending: false,
            completed_at: None,
            added_at: None,
            folder: Default::default(),
            shape: Default::default(),
            trackers: Vec::new(),
            private: false,
            partial: None,
            swarm: None,
        }
    }

    #[test]
    fn queue_keeps_at_most_max_running() {
        let mut meta = Meta::load(None);
        let mut q = Queue::default();
        let t0 = Instant::now();
        let rows: Vec<_> = (0..5).map(|i| row(i, Status::Downloading, 10)).collect();
        let step = q.step(&rows, &mut meta, 3, false, t0);
        assert_eq!(step.pause, vec![4, 3]);
        assert!(meta.is_queued("h4") && meta.is_queued("h3"));

        // Engine paused them; one of the running ones finishes: the oldest waiting starts.
        let mut rows = rows;
        rows[3].status = Status::Paused;
        rows[4].status = Status::Paused;
        rows[0].done_bytes = 100;
        rows[0].status = Status::Seeding;
        let step = q.step(&rows, &mut meta, 3, false, t0);
        assert_eq!(
            step,
            QueueStep {
                pause: vec![],
                start: vec![3]
            }
        );
        // While it starts up (still paused for a moment) nothing else starts or stops.
        let step = q.step(&rows, &mut meta, 3, false, t0 + Duration::from_secs(1));
        assert_eq!(step, QueueStep::default());

        // Data cap reached: nothing starts.
        rows[3].status = Status::Downloading;
        rows[1].status = Status::Paused; // the user paused one
        let step = q.step(&rows, &mut meta, 3, true, t0 + Duration::from_secs(20));
        assert!(step.start.is_empty());
        let step = q.step(&rows, &mut meta, 3, false, t0 + Duration::from_secs(20));
        assert_eq!(step.start, vec![4]);
    }

    #[test]
    fn checking_torrents_are_not_queued() {
        // Three downloads running, and a torrent made with Create torrent checking its files.
        let mut meta = Meta::load(None);
        let mut q = Queue::default();
        let t0 = Instant::now();
        let mut rows: Vec<_> = (0..3).map(|i| row(i, Status::Downloading, 10)).collect();
        rows.push(row(3, Status::Checking, 40));
        let step = q.step(&rows, &mut meta, 3, false, t0);
        assert_eq!(step, QueueStep::default());
        assert!(!meta.is_queued("h3"));
    }

    #[test]
    fn finished_queued_torrent_seeds() {
        // Queued (and paused) by an older version while it checked, then found complete.
        let mut meta = Meta::load(None);
        let mut q = Queue::default();
        let mut rows: Vec<_> = (0..3).map(|i| row(i, Status::Downloading, 10)).collect();
        rows.push(row(3, Status::Paused, 100));
        meta.set_queued("h3", true);
        let step = q.step(&rows, &mut meta, 3, false, Instant::now());
        assert_eq!(step.start, vec![3]);
        assert!(!meta.is_queued("h3"));
    }

    #[test]
    fn forced_torrents_do_not_count() {
        let mut meta = Meta::load(None);
        let mut q = Queue::default();
        let rows: Vec<_> = (0..3).map(|i| row(i, Status::Downloading, 10)).collect();
        meta.set_forced("h2", true);
        let step = q.step(&rows, &mut meta, 2, false, Instant::now());
        assert_eq!(step, QueueStep::default());
    }

    #[test]
    fn uploads_add_up_across_restarts() {
        let mut meta = Meta::load(None);
        let mut r = row(0, Status::Seeding, 100);
        r.uploaded_bytes = 50;
        meta.observe(std::slice::from_ref(&r), 1000, |_| Some(500));
        assert_eq!(meta.get("h0").unwrap().completed, Some(500));
        r.uploaded_bytes = 80;
        meta.observe(std::slice::from_ref(&r), 1001, |_| None);
        // Paused and resumed: the engine starts counting at zero again.
        r.uploaded_bytes = 30;
        meta.observe(std::slice::from_ref(&r), 1002, |_| None);
        assert_eq!(meta.uploaded(&r), 110);
        assert!((meta.ratio(&r) - 1.1).abs() < 1e-6);
    }

    #[test]
    fn completion_seen_live_uses_now() {
        let mut meta = Meta::load(None);
        let mut r = row(0, Status::Downloading, 50);
        meta.observe(std::slice::from_ref(&r), 1000, |_| Some(1));
        r.done_bytes = 100;
        r.status = Status::Seeding;
        meta.observe(std::slice::from_ref(&r), 1500, |_| Some(1));
        assert_eq!(meta.get("h0").unwrap().completed, Some(1500));
    }

    #[test]
    fn seeding_goals() {
        let mut meta = Meta::load(None);
        let mut r = row(0, Status::Seeding, 100);
        r.uploaded_bytes = 150;
        meta.observe(std::slice::from_ref(&r), 0, |_| Some(0));
        let ratio = Seeding {
            ratio: 2.0,
            days: 0.0,
            ..Default::default()
        };
        assert!(!seeding_done(&r, &meta, &ratio, 10));
        r.uploaded_bytes = 200;
        meta.observe(std::slice::from_ref(&r), 10, |_| None);
        assert!(seeding_done(&r, &meta, &ratio, 10));
        let days = Seeding {
            ratio: 0.0,
            days: 7.0,
            ..Default::default()
        };
        assert!(!seeding_done(&r, &meta, &days, 6 * 86400));
        assert!(seeding_done(&r, &meta, &days, 7 * 86400));
        meta.set_goal_done("h0");
        assert!(!seeding_done(&r, &meta, &days, 8 * 86400));
        assert!(!seeding_done(&r, &meta, &Seeding::default(), 99 * 86400));
    }

    #[test]
    fn own_seeding_goal_wins_over_settings() {
        let mut meta = Meta::load(None);
        let mut r = row(0, Status::Seeding, 100);
        r.uploaded_bytes = 150;
        meta.observe(&[r.clone()], 0, |_| None);
        let global = Seeding {
            ratio: 1.0,
            ..Default::default()
        };
        assert!(seeding_done(&r, &meta, &global, 0));
        // Its own goal: ratio 2, not reached yet.
        meta.edit("h0", |m| {
            m.seeding = Some(Seeding {
                ratio: 2.0,
                ..Default::default()
            })
        });
        assert!(!seeding_done(&r, &meta, &global, 0));
        // Own goal "no limit" keeps it seeding although Settings would stop it.
        meta.edit("h0", |m| m.seeding = Some(Seeding::default()));
        assert!(!seeding_done(&r, &meta, &global, 0));
    }

    #[test]
    fn schedule_hours_and_days() {
        let at = |d: u32, h: u32, m: u32| {
            NaiveDate::from_ymd_opt(2026, 12, d)
                .unwrap()
                .and_hms_opt(h, m, 0)
                .unwrap()
        };
        // 2026-12-07 is a Monday.
        let mut s = Schedule {
            on: true,
            ..Default::default()
        };
        assert!(schedule_active(&s, at(7, 8, 0)));
        assert!(schedule_active(&s, at(7, 17, 59)));
        assert!(!schedule_active(&s, at(7, 18, 0)));
        assert!(!schedule_active(&s, at(12, 10, 0))); // Saturday
        // Overnight, Friday only: Friday 23:00 and Saturday 03:00 count.
        s.from = 22 * 60;
        s.to = 6 * 60;
        s.days = [false, false, false, false, true, false, false];
        assert!(schedule_active(&s, at(11, 23, 0)));
        assert!(schedule_active(&s, at(12, 3, 0)));
        assert!(!schedule_active(&s, at(11, 3, 0)));
        s.on = false;
        assert!(!schedule_active(&s, at(11, 23, 0)));
    }

    #[test]
    fn slow_holds_both_ways_to_one_mb() {
        let mut s = Settings::default();
        assert_eq!(limits(&s, false, false), (None, None));
        s.speed.up_on = true; // 5 MB/s
        let (d, u) = limits(&s, false, true);
        assert_eq!((d.unwrap().get(), u.unwrap().get()), (1_000_000, 1_000_000));
        s.schedule.on = true; // 2 MB/s and 256 KB/s
        let (d, u) = limits(&s, true, true);
        assert_eq!((d.unwrap().get(), u.unwrap().get()), (1_000_000, 256_000));
    }
}
