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
    fn etas() {
        assert_eq!(eta(Duration::from_secs(42)), "42 s");
        assert_eq!(eta(Duration::from_secs(180)), "3 min");
        assert_eq!(eta(Duration::from_secs(4800)), "1 h 20 min");
    }
}
