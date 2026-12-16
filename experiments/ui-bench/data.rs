// Placeholder data shared by both prototypes (included with `include!`).
// 61 torrents, 12 files: the same counts as the real window in the reference screenshot.

pub struct PTorrent {
    pub name: String,
    pub size: String,
    pub progress: f32,
    pub status: &'static str,
    /// 0 active or done, 1 paused, 2 error.
    pub kind: i32,
    pub folder: bool,
}

const WORDS: [&str; 16] = [
    "Starfall", "Moonforge", "Mirelle", "Harbor", "Lantern", "Quiet", "Orbit", "Cinder",
    "Velvet", "Northwind", "Glass", "Paper", "Ember", "Tidewater", "Hollow", "Saffron",
];

pub fn placeholder_torrents() -> Vec<PTorrent> {
    (0..61)
        .map(|i| {
            let n = 3 + (i * 7) % 9;
            let mut name = format!("[Group{}] ", i % 5);
            for w in 0..n {
                name.push_str(WORDS[(i * 3 + w * 5) % WORDS.len()]);
                name.push(if w % 3 == 2 { '.' } else { ' ' });
            }
            name.push_str(if i % 3 == 0 { "(1080p) [Batch]" } else { "1080p.mkv" });
            let (progress, status, kind) = match i % 6 {
                1 => (0.0, "Files missing", 2),
                3 => (0.0, "Paused", 1),
                _ => (1.0, "Completed", 0),
            };
            PTorrent {
                name,
                size: format!("{}.{} GB", 1 + (i * 13) % 90, i % 10),
                progress,
                status,
                kind,
                folder: i % 3 == 0,
            }
        })
        .collect()
}

pub fn placeholder_sides() -> Vec<(&'static str, &'static str)> {
    vec![("All torrents", "61"), ("Downloading", "0"), ("Seeding", "0"), ("Paused", "6"), ("Completed", "48"), ("Errors", "7")]
}

pub fn placeholder_folders() -> Vec<(&'static str, &'static str)> {
    vec![("Starfall", "22"), ("Moonforge", "2")]
}

pub fn placeholder_details() -> Vec<(&'static str, &'static str)> {
    vec![("Progress", "100% · completed"), ("Peers", "-"), ("Ratio", "0.00"), ("Save to", "~/Downloads")]
}

pub fn placeholder_files() -> Vec<(String, String)> {
    (1..=12)
        .map(|i| (format!("…S01E{i:02}.1080p.Placeholder.Release.Group.Name.x265-STARFALL.mkv"), format!("1.{i} GB · 100%")))
        .collect()
}

/// Auto-scroll for the "scrolling" measurement: set MEMBRANE_PROTO_SCROLL=1.
pub fn scroll_mode() -> bool {
    std::env::var_os("MEMBRANE_PROTO_SCROLL").is_some()
}
