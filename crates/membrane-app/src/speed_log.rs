//! The speed of all torrents together, one sample a second for the last hour: the sidebar's
//! small cell graph (the last minute) and the big one it opens (1 min to 1 hour).

use std::collections::VecDeque;

use membrane_core::{Shape, TorrentRow};

use crate::format;
use crate::view::{BusyRow, SpeedBig, SpeedGraph};

/// Seconds kept: the big graph's longest span.
pub const KEPT: usize = 3600;
/// Spans the big graph can show, in seconds.
pub const SPANS: [u32; 4] = [60, 300, 900, 3600];
/// Seconds the sidebar's graph covers.
const SMALL: usize = 60;
/// The lowest top a scale has, in bytes a second.
const FLOOR: f64 = 100_000.0;
/// Columns the big graph has unless the window says otherwise.
const DEFAULT_COLS: usize = 80;

#[derive(Default)]
pub struct SpeedLog {
    /// Download and upload in bytes a second, newest last.
    samples: VecDeque<(f64, f64)>,
}

/// The span the big graph shows: one of [`SPANS`], else 1 minute.
pub fn span(secs: u32) -> u32 {
    if SPANS.contains(&secs) {
        secs
    } else {
        SPANS[0]
    }
}

/// A round top for the graph's scale, at or above `max` (bytes a second). Never under
/// 100 KB/s, so a trickle doesn't fill the graph.
pub fn nice(max: f64) -> f64 {
    let max = max.max(FLOOR);
    let mag = 10f64.powf(max.log10().floor());
    [1.0, 1.5, 2.0, 2.5, 4.0, 5.0, 8.0, 10.0]
        .iter()
        .map(|m| m * mag)
        .find(|v| *v >= max)
        .unwrap_or(10.0 * mag)
}

/// Averages `v` into `n` columns, oldest first. With fewer samples than columns, a sample
/// spans several columns.
fn columns(v: &[f64], n: usize) -> Vec<f64> {
    if v.is_empty() || n == 0 {
        return Vec::new();
    }
    (0..n)
        .map(|i| {
            let a = i * v.len() / n;
            let b = ((i + 1) * v.len() / n).max(a + 1).min(v.len());
            v[a..b].iter().sum::<f64>() / (b - a) as f64
        })
        .collect()
}

/// Each value as a share of `top`, 0 to 1.
fn shares(v: &[f64], top: f64) -> Vec<f32> {
    v.iter().map(|b| (b / top).clamp(0.0, 1.0) as f32).collect()
}

impl SpeedLog {
    pub fn push(&mut self, down: f64, up: f64) {
        if self.samples.len() == KEPT {
            self.samples.pop_front();
        }
        self.samples.push_back((down.max(0.0), up.max(0.0)));
    }

    /// Forgets everything (another computer is shown now).
    pub fn clear(&mut self) {
        self.samples.clear();
    }

    /// The last `secs` seconds, padded with zeros in front while the log is shorter.
    fn last(&self, secs: usize) -> (Vec<f64>, Vec<f64>) {
        let have = self.samples.len().min(secs);
        let pad = secs - have;
        let tail = self.samples.iter().skip(self.samples.len() - have);
        let mut down = vec![0.0; pad];
        let mut up = vec![0.0; pad];
        for &(d, u) in tail {
            down.push(d);
            up.push(u);
        }
        (down, up)
    }

    /// The sidebar's graph: the last minute, a sample a second, each side on its own scale.
    pub fn small(&self) -> SpeedGraph {
        let (down, up) = self.last(SMALL);
        let dt = nice(down.iter().cloned().fold(0.0, f64::max));
        let ut = nice(up.iter().cloned().fold(0.0, f64::max));
        SpeedGraph {
            down: shares(&down, dt),
            up: shares(&up, ut),
        }
    }

    /// The big graph over `secs` seconds in `cols` columns, its numbers and who is busiest.
    pub fn big(&self, secs: u32, cols: usize, rows: &[TorrentRow]) -> SpeedBig {
        let secs = span(secs);
        let cols = if cols == 0 {
            DEFAULT_COLS
        } else {
            cols.min(400)
        };
        // Average and peak cover the time Membrane was running, not the padding.
        let have = self.samples.len().min(secs as usize);
        let (down, up) = self.last(secs as usize);
        let real = |v: &[f64]| v[v.len() - have..].to_vec();
        let (rd, ru) = (real(&down), real(&up));
        let peak = |v: &[f64]| v.iter().cloned().fold(0.0, f64::max);
        let avg = |v: &[f64]| {
            if v.is_empty() {
                0.0
            } else {
                v.iter().sum::<f64>() / v.len() as f64
            }
        };
        let (dc, uc) = (columns(&down, cols), columns(&up, cols));
        let dt = nice(peak(&dc));
        let ut = nice(peak(&uc));
        let now = self.samples.back().copied().unwrap_or_default();

        let mut busy: Vec<&TorrentRow> = rows
            .iter()
            .filter(|r| r.down_speed + r.up_speed >= 1024.0)
            .collect();
        busy.sort_by(|a, b| (b.down_speed + b.up_speed).total_cmp(&(a.down_speed + a.up_speed)));
        let busiest = busy
            .into_iter()
            .take(3)
            .map(|r| BusyRow {
                id: r.id as i32,
                name: r.name.clone(),
                file: match &r.shape {
                    Shape::File(f) => f.clone(),
                    _ => r.name.clone(),
                },
                folder: r.shape == Shape::Folder,
                down: if r.down_speed >= 1024.0 {
                    format::speed(r.down_speed)
                } else {
                    Default::default()
                },
                up: if r.up_speed >= 1024.0 {
                    format::speed(r.up_speed)
                } else {
                    Default::default()
                },
            })
            .collect();

        SpeedBig {
            span: secs as i32,
            down: shares(&dc, dt),
            up: shares(&uc, ut),
            down_top: format::speed(dt).replace(".0 ", " "),
            up_top: format::speed(ut).replace(".0 ", " "),
            down_now: format::speed(now.0),
            down_peak: format::speed(peak(&rd)),
            down_avg: format::speed(avg(&rd)),
            up_now: format::speed(now.1),
            up_peak: format::speed(peak(&ru)),
            up_avg: format::speed(avg(&ru)),
            busiest,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nice_tops() {
        assert_eq!(nice(0.0), 100e3);
        assert_eq!(nice(30e3), 100e3);
        assert_eq!(nice(6.8e6), 8e6);
        assert_eq!(nice(10.7e6), 15e6);
        assert_eq!(nice(1.9e6), 2e6);
        assert_eq!(nice(900e3), 1e6);
    }

    #[test]
    fn columns_average_and_stretch() {
        assert_eq!(columns(&[1.0, 3.0, 5.0, 7.0], 2), vec![2.0, 6.0]);
        assert_eq!(columns(&[1.0, 3.0], 4), vec![1.0, 1.0, 3.0, 3.0]);
        assert!(columns(&[], 4).is_empty());
    }

    #[test]
    fn small_is_a_minute_padded_in_front() {
        let mut log = SpeedLog::default();
        log.push(4e6, 1e6);
        log.push(8e6, 2e6);
        let g = log.small();
        assert_eq!(g.down.len(), SMALL);
        assert_eq!(g.down[0], 0.0);
        assert_eq!(g.down[SMALL - 1], 1.0);
        assert_eq!(g.down[SMALL - 2], 0.5);
        assert_eq!(g.up[SMALL - 1], 1.0);
    }

    #[test]
    fn keeps_an_hour() {
        let mut log = SpeedLog::default();
        for i in 0..KEPT + 10 {
            log.push(i as f64, 0.0);
        }
        assert_eq!(log.samples.len(), KEPT);
        assert_eq!(log.samples.front().unwrap().0, 10.0);
    }

    #[test]
    fn big_numbers_skip_the_padding() {
        let mut log = SpeedLog::default();
        log.push(2e6, 0.0);
        log.push(4e6, 0.0);
        let b = log.big(300, 60, &[]);
        assert_eq!(b.span, 300);
        assert_eq!(b.down.len(), 60);
        assert_eq!(b.down_avg, format::speed(3e6));
        assert_eq!(b.down_peak, format::speed(4e6));
        assert_eq!(b.down_now, format::speed(4e6));
        assert_eq!(log.big(42, 0, &[]).span, 60);
    }
}
