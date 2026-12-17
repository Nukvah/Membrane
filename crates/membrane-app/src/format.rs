//! Human-readable numbers for the list (decimal units, like the mockups).

use std::time::Duration;

pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if u == 0 || v >= 100.0 {
        format!("{v:.0} {}", UNITS[u])
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

pub fn speed(bytes_per_sec: f64) -> String {
    format!("{}/s", size(bytes_per_sec.max(0.0) as u64))
}

pub fn eta(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s / 60),
        3600..86400 => format!("{} h {} min", s / 3600, (s % 3600) / 60),
        _ => format!("{} d", s / 86400),
    }
}

/// Time left in the list's time column: "42s left", "12m left", "1h 20m left", "3d left".
pub fn left(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s}s left"),
        60..3600 => format!("{}m left", s / 60),
        3600..86400 => format!("{}h {}m left", s / 3600, (s % 3600) / 60),
        _ => format!("{}d left", s / 86400),
    }
}

/// When a torrent finished: the time if today, "Dec 3" this year, else "Dec 2025".
pub fn finished_on(
    at: chrono::DateTime<chrono::Local>,
    now: chrono::DateTime<chrono::Local>,
) -> String {
    use chrono::Datelike;
    if at.date_naive() == now.date_naive() {
        at.format("%H:%M").to_string()
    } else if at.year() == now.year() {
        format!("{} {}", at.format("%b"), at.day())
    } else {
        at.format("%b %Y").to_string()
    }
}

/// When a torrent was added: "today 18:02", "yesterday 09:14", "Dec 3", "Dec 3, 2025".
pub fn added_on(
    at: chrono::DateTime<chrono::Local>,
    now: chrono::DateTime<chrono::Local>,
) -> String {
    use chrono::Datelike;
    let days = (now.date_naive() - at.date_naive()).num_days();
    match days {
        0 => format!("today {}", at.format("%H:%M")),
        1 => format!("yesterday {}", at.format("%H:%M")),
        _ if at.year() == now.year() => format!("{} {}", at.format("%b"), at.day()),
        _ => format!("{} {}, {}", at.format("%b"), at.day(), at.year()),
    }
}

/// A moment in full: "14 Dec 2026, 21:40".
pub fn stamp(at: chrono::DateTime<chrono::Local>) -> String {
    at.format("%-d %b %Y, %H:%M").to_string()
}

/// "Dec 1".
pub fn day(d: chrono::NaiveDate) -> String {
    use chrono::Datelike;
    format!("{} {}", d.format("%b"), d.day())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(640_000_000), "640 MB");
        assert_eq!(size(4_200_000_000), "4.2 GB");
        assert_eq!(speed(320_000.0), "320 KB/s");
    }

    #[test]
    fn time_column() {
        use chrono::{Local, TimeZone};
        assert_eq!(left(Duration::from_secs(720)), "12m left");
        assert_eq!(left(Duration::from_secs(4800)), "1h 20m left");
        let now = Local.with_ymd_and_hms(2026, 12, 6, 15, 0, 0).unwrap();
        assert_eq!(
            finished_on(Local.with_ymd_and_hms(2026, 12, 6, 9, 5, 0).unwrap(), now),
            "09:05"
        );
        assert_eq!(
            finished_on(Local.with_ymd_and_hms(2026, 12, 3, 9, 5, 0).unwrap(), now),
            "Dec 3"
        );
        assert_eq!(
            finished_on(Local.with_ymd_and_hms(2025, 7, 3, 9, 5, 0).unwrap(), now),
            "Jul 2025"
        );
        assert_eq!(
            added_on(Local.with_ymd_and_hms(2026, 12, 6, 9, 5, 0).unwrap(), now),
            "today 09:05"
        );
        assert_eq!(
            added_on(Local.with_ymd_and_hms(2026, 12, 5, 18, 2, 0).unwrap(), now),
            "yesterday 18:02"
        );
        assert_eq!(
            added_on(Local.with_ymd_and_hms(2026, 3, 9, 9, 5, 0).unwrap(), now),
            "Mar 9"
        );
        assert_eq!(
            added_on(Local.with_ymd_and_hms(2025, 7, 3, 9, 5, 0).unwrap(), now),
            "Jul 3, 2025"
        );
    }

    #[test]
    fn etas() {
        assert_eq!(eta(Duration::from_secs(42)), "42 s");
        assert_eq!(eta(Duration::from_secs(180)), "3 min");
        assert_eq!(eta(Duration::from_secs(4800)), "1 h 20 min");
    }
}
