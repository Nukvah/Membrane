//! The Statistics page: a month day by day, months side by side, all-time totals and the
//! torrents that uploaded the most. Built on the data cap's per-day counts (`usage.rs`).

use chrono::{Datelike, NaiveDate};
use membrane_core::{Shape, TorrentRow};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::rc::Rc;

use crate::{
    AppWindow, StatBar, StatsData, TopRow, format, rules,
    settings::Settings,
    usage::{self, Usage},
};

/// How many torrents "Shared the most" lists.
const TOP: usize = 5;

pub struct StatsView {
    /// The month the first group shows ("2026-11"); `None` follows the current month.
    shown: Option<String>,
    days: Rc<VecModel<StatBar>>,
    months: Rc<VecModel<StatBar>>,
    /// Month key of each bar in `months`.
    month_keys: Vec<String>,
    top: Rc<VecModel<TopRow>>,
}

impl StatsView {
    pub fn new(ui: &AppWindow) -> Self {
        let v = Self {
            shown: None,
            days: Rc::new(VecModel::default()),
            months: Rc::new(VecModel::default()),
            month_keys: Vec::new(),
            top: Rc::new(VecModel::default()),
        };
        let d = ui.global::<StatsData>();
        d.set_days(ModelRc::from(v.days.clone()));
        d.set_months(ModelRc::from(v.months.clone()));
        d.set_top(ModelRc::from(v.top.clone()));
        v
    }

    /// Back to the current month (the page was opened again).
    pub fn reset(&mut self) {
        self.shown = None;
    }

    /// A month before (-1) or after (+1) the one shown, within the months counted.
    pub fn step(&mut self, usage: &Usage, by: i32) {
        let keys = counted_months(usage, false);
        let current = self
            .shown
            .clone()
            .unwrap_or_else(|| usage.month.month.clone());
        let Some(i) = keys.iter().position(|k| *k == current) else {
            return;
        };
        let j = i as i32 + by;
        if j >= 0 && (j as usize) < keys.len() {
            self.pick(usage, &keys[j as usize]);
        }
    }

    /// A bar of the months chart was clicked.
    pub fn pick_bar(&mut self, usage: &Usage, i: usize) {
        if let Some(key) = self.month_keys.get(i).cloned() {
            self.pick(usage, &key);
        }
    }

    fn pick(&mut self, usage: &Usage, key: &str) {
        self.shown = (key != usage.month.month).then(|| key.to_owned());
    }

    pub fn push(
        &mut self,
        ui: &AppWindow,
        usage: &Usage,
        settings: &Settings,
        rows: &[TorrentRow],
        meta: &rules::Meta,
        today: NaiveDate,
    ) {
        let d = ui.global::<StatsData>();
        self.push_month(&d, usage, settings, today);
        self.push_months(&d, usage, settings, today);
        push_all_time(&d, usage);
        self.push_top(&d, rows, meta);
    }

    fn push_month(&mut self, d: &StatsData, usage: &Usage, s: &Settings, today: NaiveDate) {
        let current = self.shown.is_none();
        let (key, days) = match &self.shown {
            Some(k) => match usage.history.get(k) {
                Some(m) => (k.clone(), m.days.clone()),
                None => (k.clone(), Vec::new()),
            },
            None => (usage.month.month.clone(), usage.month.days.clone()),
        };
        let first = usage::month_start(&key).unwrap_or(today);
        let length = usage::days_in_month(first) as usize;
        let keys = counted_months(usage, false);
        let at = keys.iter().position(|k| *k == key).unwrap_or(0);
        d.set_month_title(first.format("%B %Y").to_string().into());
        d.set_can_prev(at > 0);
        d.set_can_next(at + 1 < keys.len());
        d.set_current(current);

        let down: u64 = days.iter().map(|x| x[0]).sum();
        let up: u64 = days.iter().map(|x| x[1]).sum();
        let elapsed = if current {
            today.day() as u64
        } else {
            length as u64
        };
        d.set_down(format::size(down).into());
        d.set_up(format::size(up).into());
        d.set_down_sub(format!("about {} a day", format::size(down / elapsed.max(1))).into());
        d.set_up_sub(format!("about {} a day", format::size(up / elapsed.max(1))).into());
        d.set_ratio(
            if down > 0 {
                format!("{:.2}", up as f64 / down as f64)
            } else {
                "–".into()
            }
            .into(),
        );
        let busiest = days
            .iter()
            .enumerate()
            .max_by_key(|(_, x)| x[0] + x[1])
            .filter(|(_, x)| x[0] + x[1] > 0);
        match busiest {
            Some((i, x)) => {
                d.set_busiest(format::size(x[0] + x[1]).into());
                let day = first.with_day(i as u32 + 1).unwrap_or(first);
                d.set_busiest_sub(day.format("%A, %b %-d").to_string().into());
            }
            None => {
                d.set_busiest("–".into());
                d.set_busiest_sub("Nothing moved yet".into());
            }
        }

        let peak = days.iter().map(|x| x[0].max(x[1])).max().unwrap_or(0);
        let (top, ticks) = scale(peak);
        d.set_day_ticks(ModelRc::new(VecModel::from(ticks)));
        let labels = [1, 8, 15, 22, length];
        let bars = (0..length)
            .map(|i| {
                let [down, up] = days.get(i).copied().unwrap_or([0, 0]);
                let day = first.with_day(i as u32 + 1).unwrap_or(first);
                let future = current && day > today;
                StatBar {
                    down: (down as f64 / top) as f32,
                    up: (up as f64 / top) as f32,
                    has_data: !future,
                    current: current && day == today,
                    label: if labels.contains(&(i + 1)) {
                        (i + 1).to_string().into()
                    } else {
                        SharedString::new()
                    },
                    tip_title: day.format("%a, %b %-d").to_string().into(),
                    tip_down: format::size(down).into(),
                    tip_up: format::size(up).into(),
                }
            })
            .collect();
        crate::sync_model(&self.days, bars);

        let cap = &s.cap;
        let used = down + if cap.count_uploads { up } else { 0 };
        let line = if !cap.on || cap.bytes() == 0 {
            "No monthly data cap is set".to_owned()
        } else {
            let of = format!("of {} used", format::size(cap.bytes()).replace(".0 ", " "));
            if current {
                let left = length as u32 - today.day() + 1;
                format!(
                    "{} {of} · resets in {left} {} · on pace for {}",
                    format::size(used),
                    if left == 1 { "day" } else { "days" },
                    format::size(usage.month.projection(today, cap.count_uploads))
                )
            } else {
                format!("{} {of}", format::size(used))
            }
        };
        d.set_cap_line(line.into());
        d.set_cap_on(cap.on && cap.bytes() > 0);
    }

    fn push_months(&mut self, d: &StatsData, usage: &Usage, s: &Settings, today: NaiveDate) {
        let all = d.get_range() == 1;
        let since = usage.history.since().unwrap_or(today);
        let keys = if all {
            counted_months(usage, true)
        } else {
            last_months(today, 12)
        };
        let shown = self
            .shown
            .clone()
            .unwrap_or_else(|| usage.month.month.clone());
        let totals: Vec<Option<(u64, u64)>> = keys
            .iter()
            .map(|k| {
                if *k == usage.month.month {
                    Some((usage.month.down(), usage.month.up()))
                } else {
                    usage.history.get(k).map(|m| (m.down(), m.up()))
                }
            })
            .collect();
        let peak = totals
            .iter()
            .flatten()
            .map(|(d, u)| (*d).max(*u))
            .max()
            .unwrap_or(0);
        // The cap's line only when some month comes near it; else it squashes the bars.
        let cap =
            (s.cap.on && s.cap.bytes() > 0 && peak * 2 >= s.cap.bytes()).then(|| s.cap.bytes());
        let (top, ticks) = scale(peak.max(cap.unwrap_or(0)));
        d.set_month_ticks(ModelRc::new(VecModel::from(ticks)));
        d.set_month_cap(cap.map_or(-1.0, |c| (c as f64 / top) as f32));
        d.set_month_cap_label(
            cap.map_or(String::new(), |c| {
                format!("Cap {}", format::size(c).replace(".0 ", " "))
            })
            .into(),
        );
        let bars = keys
            .iter()
            .zip(&totals)
            .map(|(k, t)| {
                let first = usage::month_start(k).unwrap_or(today);
                let (down, up) = t.unwrap_or((0, 0));
                StatBar {
                    down: (down as f64 / top) as f32,
                    up: (up as f64 / top) as f32,
                    has_data: t.is_some(),
                    current: *k == shown,
                    label: if all && keys.len() > 12 {
                        first.format("%b %y")
                    } else {
                        first.format("%b")
                    }
                    .to_string()
                    .into(),
                    tip_title: first.format("%B %Y").to_string().into(),
                    tip_down: format::size(down).into(),
                    tip_up: format::size(up).into(),
                }
            })
            .collect();
        crate::sync_model(&self.months, bars);
        self.month_keys = keys;
        // Months before counting started, at the start of the 12.
        let not_counted = totals.iter().take_while(|t| t.is_none()).count();
        d.set_not_counted(not_counted as i32);
        d.set_has_past(!usage.history.months.is_empty());
        d.set_past_note(
            format!(
                "Past months show up here once {} is over.",
                today.format("%B")
            )
            .into(),
        );
        d.set_since_note(format!("Membrane counts from {}.", since.format("%b %-d, %Y")).into());
    }

    fn push_top(&mut self, d: &StatsData, rows: &[TorrentRow], meta: &rules::Meta) {
        let by_ratio = d.get_top_by() == 1;
        let mut list: Vec<(&TorrentRow, u64, f32)> = rows
            .iter()
            .filter(|r| !r.pending)
            .map(|r| (r, meta.uploaded(r), meta.ratio(r)))
            .filter(|(_, up, _)| *up > 0)
            .collect();
        if by_ratio {
            list.sort_by(|a, b| b.2.total_cmp(&a.2).then(b.1.cmp(&a.1)));
        } else {
            list.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.total_cmp(&a.2)));
        }
        list.truncate(TOP);
        let best_up = list.iter().map(|x| x.1).max().unwrap_or(1).max(1) as f32;
        let best_ratio = list
            .iter()
            .map(|x| x.2)
            .fold(0.0f32, f32::max)
            .max(f32::EPSILON);
        let items = list
            .into_iter()
            .map(|(r, up, ratio)| TopRow {
                name: meta
                    .get(&r.info_hash)
                    .and_then(|m| m.name.clone())
                    .unwrap_or_else(|| r.name.clone())
                    .into(),
                folder: r.shape == Shape::Folder,
                uploaded: format::size(up).into(),
                share: if by_ratio {
                    ratio / best_ratio
                } else {
                    up as f32 / best_up
                },
                ratio: format!("ratio {ratio:.2}").into(),
            })
            .collect();
        crate::sync_model(&self.top, items);
    }
}

fn push_all_time(d: &StatsData, usage: &Usage) {
    let (down, up) = usage.all_time();
    d.set_all_down(format::size(down).into());
    d.set_all_up(format::size(up).into());
    d.set_all_ratio(
        if down > 0 {
            format!("{:.2}", up as f64 / down as f64)
        } else {
            "–".into()
        }
        .into(),
    );
    d.set_all_added(usage.history.added.to_string().into());
    d.set_all_finished(usage.history.finished.to_string().into());
    d.set_all_since(
        usage
            .history
            .since()
            .map_or(String::new(), |s| s.format("%b %-d, %Y").to_string())
            .into(),
    );
}

/// Months with counts, oldest first: the kept ones and this one. `from_since` adds the
/// month counting started in even if nothing was kept for it.
fn counted_months(usage: &Usage, from_since: bool) -> Vec<String> {
    let mut keys: Vec<String> = usage
        .history
        .months
        .iter()
        .map(|m| m.month.clone())
        .collect();
    if from_since && let Some(s) = usage.history.since() {
        keys.push(usage::month_key(s));
    }
    keys.push(usage.month.month.clone());
    keys.sort();
    keys.dedup();
    keys
}

/// The `n` months up to and including this one, oldest first.
fn last_months(today: NaiveDate, n: u32) -> Vec<String> {
    let first = today.with_day(1).unwrap_or(today);
    (0..n)
        .rev()
        .filter_map(|i| first.checked_sub_months(chrono::Months::new(i)))
        .map(usage::month_key)
        .collect()
}

/// A round top for a chart whose highest bar is `peak` bytes, and the labels of its five
/// grid lines from the bottom: 0 and four even steps (1, 2, 2.5 or 5 times a power of ten).
fn scale(peak: u64) -> (f64, Vec<SharedString>) {
    let want = (peak.max(1) as f64) / 4.0;
    let mut step = 1.0;
    'outer: for p in 0..16 {
        for m in [1.0, 2.0, 2.5, 5.0] {
            let s = m * 10f64.powi(p);
            if s >= want {
                step = s;
                break 'outer;
            }
        }
    }
    let ticks = (0..5)
        .map(|i| {
            if i == 0 {
                "0".into()
            } else {
                tick(step * i as f64).into()
            }
        })
        .collect();
    (step * 4.0, ticks)
}

/// "20 GB", "1.5 TB", "250 MB": like `format::size` without a trailing ".0".
fn tick(bytes: f64) -> String {
    format::size(bytes as u64).replace(".0 ", " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_is_round() {
        let (top, t) = scale(64_000_000_000);
        assert_eq!(top, 80e9);
        assert_eq!(t, ["0", "20 GB", "40 GB", "60 GB", "80 GB"]);
        let (top, t) = scale(1_420_000_000_000);
        assert_eq!(top, 2e12);
        assert_eq!(t[2], "1 TB");
        assert_eq!(scale(0).0, 4.0);
    }

    #[test]
    fn twelve_months_end_with_this_one() {
        let d = NaiveDate::from_ymd_opt(2026, 3, 15).unwrap();
        let m = last_months(d, 12);
        assert_eq!(m.first().unwrap(), "2025-04");
        assert_eq!(m.last().unwrap(), "2026-03");
        assert_eq!(m.len(), 12);
    }
}
