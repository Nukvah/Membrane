//! The torrent list: filter chips, search, sorting and selection. No UI types here,
//! so it can be tested on its own.

use std::{cmp::Ordering, collections::BTreeSet};

use membrane_core::{Status, TorrentRow};

pub const FILTERS: [&str; 5] = ["All", "Downloading", "Seeding", "Paused", "Errors"];

/// Sortable columns, in the order the header shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    Size,
    Progress,
    Status,
    Down,
    Up,
    Eta,
    Peers,
    Ratio,
}

impl Column {
    pub fn from_index(i: i32) -> Option<Self> {
        use Column::*;
        [Name, Size, Progress, Status, Down, Up, Eta, Peers, Ratio]
            .get(usize::try_from(i).ok()?)
            .copied()
    }

    pub fn index(self) -> i32 {
        self as i32
    }

    /// Numbers read best largest first; text and status A to Z. Time left / completed
    /// starts with the longest wait on top and the oldest finished torrents at the bottom.
    fn starts_descending(self) -> bool {
        !matches!(self, Column::Name | Column::Status)
    }
}

#[derive(Default)]
pub struct ListState {
    pub filter: usize,
    search: String,
    /// `None` keeps the order torrents were added in.
    pub sort: Option<(Column, bool)>,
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

    pub fn set_filter(&mut self, filter: usize) {
        self.filter = filter;
        self.recompute();
    }

    /// Header click: sort by this column, or flip the order if it already is.
    /// A third click goes back to the order torrents were added in.
    pub fn click_column(&mut self, col: Column) {
        self.sort = match self.sort {
            Some((c, desc)) if c == col && desc == col.starts_descending() => Some((col, !desc)),
            Some((c, _)) if c == col => None,
            _ => Some((col, col.starts_descending())),
        };
        self.recompute();
    }

    /// Sort button: sort by this column (`None`: the order torrents were added in),
    /// starting in the column's natural order; picking the current column keeps the order.
    pub fn pick_sort(&mut self, col: Option<Column>) {
        self.sort = match (col, self.sort) {
            (Some(c), Some((cur, desc))) if c == cur => Some((c, desc)),
            (Some(c), _) => Some((c, c.starts_descending())),
            (None, _) => None,
        };
        self.recompute();
    }

    /// Sort button: ascending or descending. Nothing to flip in the added order.
    pub fn set_sort_desc(&mut self, desc: bool) {
        if let Some((c, _)) = self.sort {
            self.sort = Some((c, desc));
            self.recompute();
        }
    }

    fn recompute(&mut self) {
        let mut visible: Vec<usize> = (0..self.rows.len())
            .filter(|&i| {
                let r = &self.rows[i];
                matches_filter(r, self.filter)
                    && (self.search.is_empty() || r.name.to_lowercase().contains(&self.search))
            })
            .collect();
        if let Some((col, desc)) = self.sort {
            visible.sort_by(|&a, &b| {
                let o = compare(&self.rows[a], &self.rows[b], col);
                let o = if desc { o.reverse() } else { o };
                // Ties keep the added order, so rows don't jump around every second.
                o.then(self.rows[a].id.cmp(&self.rows[b].id))
            });
        }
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
        self.selected_rows()
            .any(|r| !r.pending && matches!(r.status, Status::Paused | Status::Error | Status::Queued))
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

pub fn matches_filter(r: &TorrentRow, filter: usize) -> bool {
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
        3 => r.status == Status::Paused,
        4 => r.status == Status::Error,
        _ => true,
    }
}

fn status_order(s: Status) -> u8 {
    match s {
        Status::Downloading => 0,
        Status::Stalled => 1,
        Status::Fetching => 2,
        Status::Checking => 3,
        Status::Queued => 4,
        Status::Seeding => 5,
        Status::Paused => 6,
        Status::Error => 7,
    }
}

fn compare(a: &TorrentRow, b: &TorrentRow, col: Column) -> Ordering {
    let f = |x: f64, y: f64| x.partial_cmp(&y).unwrap_or(Ordering::Equal);
    match col {
        Column::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        Column::Size => a.total_bytes.cmp(&b.total_bytes),
        Column::Progress => f(a.progress() as f64, b.progress() as f64),
        Column::Status => status_order(a.status).cmp(&status_order(b.status)),
        Column::Down => f(a.down_speed, b.down_speed),
        Column::Up => f(a.up_speed, b.up_speed),
        Column::Eta => when(a).cmp(&when(b)),
        Column::Peers => a.peers_live.cmp(&b.peers_live),
        Column::Ratio => f(a.ratio() as f64, b.ratio() as f64),
    }
}

/// One timeline for the time-left / completed column: finished torrents by when they
/// finished, then running ones by when they will finish, then those that won't finish
/// on their own (stalled, paused, waiting), which show ∞.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum When {
    Finished(i64),
    Due(u64),
    Never,
}

fn when(r: &TorrentRow) -> When {
    let finished = r.total_bytes > 0 && r.done_bytes >= r.total_bytes;
    match (finished, r.eta) {
        (true, _) => When::Finished(r.completed_at.unwrap_or(i64::MAX)),
        (false, Some(eta)) if r.status != Status::Stalled => When::Due(eta.as_secs()),
        (false, _) => When::Never,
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
        s.set_filter(3);
        assert_eq!(ids(&s), [2]);
        s.set_filter(0);
        s.set_search("  STAR ");
        assert_eq!(ids(&s), [1]);
        s.set_search("");
        assert_eq!(ids(&s), [0, 1, 2, 3]);
    }

    #[test]
    fn sort_button_picks_and_flips() {
        let mut l = ListState::default();
        l.pick_sort(Some(Column::Size));
        assert_eq!(l.sort, Some((Column::Size, Column::Size.starts_descending())));
        l.set_sort_desc(false);
        l.pick_sort(Some(Column::Size));
        assert_eq!(l.sort, Some((Column::Size, false)));
        l.pick_sort(None);
        l.set_sort_desc(true);
        assert_eq!(l.sort, None);
    }

    #[test]
    fn sorting_cycles() {
        let mut s = state();
        s.click_column(Column::Size);
        assert_eq!(ids(&s), [0, 2, 1, 3]);
        s.click_column(Column::Size);
        assert_eq!(ids(&s), [3, 1, 2, 0]);
        s.click_column(Column::Size);
        assert_eq!(ids(&s), [0, 1, 2, 3]);
        s.click_column(Column::Name);
        assert_eq!(ids(&s), [3, 2, 0, 1]);
    }

    #[test]
    fn time_column_runs_from_never_to_oldest_finished() {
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
        for (i, at) in [(1, 2000), (4, 1000)] {
            rows[i].done_bytes = 100;
            rows[i].completed_at = Some(at);
        }
        let mut s = ListState::default();
        s.set_rows(rows);
        s.click_column(Column::Eta);
        assert_eq!(ids(&s), [2, 3, 0, 1, 4]);
        s.click_column(Column::Eta);
        assert_eq!(ids(&s), [4, 1, 0, 3, 2]);
    }

    #[test]
    fn selection() {
        let mut s = state();
        s.press(1, false, false);
        s.press(3, false, true);
        assert_eq!(s.selected_ids(), [1, 2, 3]);
        assert!(s.can_resume() && s.can_pause());
        s.press(2, true, false);
        assert_eq!(s.selected_ids(), [1, 3]);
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
