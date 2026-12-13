//! Settings › Import: brings torrents over from qBittorrent and Transmission, with the
//! same save folders, file names and progress, so finished data is reused instead of
//! downloaded again. The other app's folders are only read, never changed.
//!
//! Where each app keeps its torrents:
//! - qBittorrent: `BT_backup`, one `<hash>.fastresume` (libtorrent resume data plus
//!   qBittorrent's own `qBt-*` keys) and one `<hash>.torrent` per torrent. Windows:
//!   `%LOCALAPPDATA%\qBittorrent\BT_backup`; Debian: `~/.local/share/qBittorrent/BT_backup`
//!   (before 4.2 `~/.local/share/data/qBittorrent`). With resume data in a database
//!   (`torrents.db`, an Advanced setting) there is no BT_backup to read.
//! - Transmission: a config folder with `resume/` and `torrents/`. Windows:
//!   `%LOCALAPPDATA%\transmission`; Debian: `~/.config/transmission` (GTK and Qt),
//!   `~/.config/transmission-daemon`, and the packaged service's
//!   `/var/lib/transmission-daemon/.config/transmission-daemon`. Transmission 4 names files
//!   `<hash>.torrent` / `<hash>.resume`; older versions `<name>.<16 hex>.torrent` / `.resume`.

pub mod bencode;
mod qbit;
pub mod running;
mod transmission;

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use membrane_core::TorrentSummary;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Client {
    Qbit,
    Transmission,
}

impl Client {
    pub fn name(self) -> &'static str {
        match self {
            Client::Qbit => "qBittorrent",
            Client::Transmission => "Transmission",
        }
    }
}

/// One folder holding an app's torrents.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub client: Client,
    /// "Transmission app", "transmission-daemon service", "Chosen folder"…
    pub label: String,
    /// BT_backup for qBittorrent, the config folder (with resume/ and torrents/) for Transmission.
    pub dir: PathBuf,
    /// qBittorrent keeps its resume data in `torrents.db` here: nothing to read.
    pub database: bool,
}

/// How the torrent stands in the other app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Downloading,
    Seeding,
    Paused,
    /// Paused and complete.
    Completed,
}

/// One torrent found in the other app, ready to add.
#[derive(Debug, Clone)]
pub struct Item {
    /// Hex v1 info hash (lowercase).
    pub info_hash: String,
    pub name: String,
    /// The .torrent file; `None` for a magnet link without its file list yet.
    pub torrent: Option<Vec<u8>>,
    /// For torrents without a file list.
    pub magnet: Option<String>,
    pub total_bytes: u64,
    /// One file: its name (for the icon). `None` for a folder or unknown.
    pub single_file: Option<String>,
    /// Folder the torrent's own folder (or single file) sits in.
    pub save_dir: PathBuf,
    /// The torrent's own folder inside `save_dir` (multi-file torrents).
    pub root_folder: Option<String>,
    /// Files saved under another path inside the torrent's folder.
    pub renamed: HashMap<usize, PathBuf>,
    /// Files to download, when some are skipped.
    pub only_files: Option<Vec<usize>>,
    pub skipped_files: usize,
    /// Files in the torrent (padding left out); 0 while the file list is unknown.
    pub files: usize,
    /// Finished pieces, BitTorrent bitfield order.
    pub have: Option<Vec<u8>>,
    /// Share of the wanted bytes on disk, 0..1.
    pub progress: f32,
    pub state: State,
    pub labels: Vec<String>,
    /// Bytes per second.
    pub down_limit: Option<u32>,
    pub up_limit: Option<u32>,
    pub ratio_limit: Option<f64>,
    pub seeding_minutes: Option<u64>,
    pub uploaded: u64,
    pub added: Option<i64>,
    pub completed: Option<i64>,
    /// Name shown in the other app, if renamed there.
    pub display_name: Option<String>,
    pub sequential: bool,
    /// Finished files that aren't where the other app left them.
    pub missing: bool,
}

impl Item {
    pub fn paused(&self) -> bool {
        matches!(self.state, State::Paused | State::Completed)
    }

    /// The folder the files are in (the torrent's own folder, or the save folder).
    pub fn folder(&self) -> PathBuf {
        match &self.root_folder {
            Some(r) => self.save_dir.join(r),
            None => self.save_dir.clone(),
        }
    }
}

/// What reading a place gave.
#[derive(Debug, Default)]
pub struct Scan {
    pub items: Vec<Item>,
    /// Resume files that couldn't be read (broken, or no .torrent and no info hash).
    pub unreadable: usize,
}

/// The places on this computer that hold torrents of either app, most likely first.
pub fn detect() -> Vec<Place> {
    let mut found = Vec::new();
    for (client, label, dir) in candidates() {
        let dir_ok = match client {
            Client::Qbit => dir.is_dir(),
            Client::Transmission => dir.join("resume").is_dir() || dir.join("torrents").is_dir(),
        };
        if dir_ok && !found.iter().any(|p: &Place| p.dir == dir) {
            found.push(Place {
                client,
                label: label.to_owned(),
                database: client == Client::Qbit && qbit::uses_database(&dir),
                dir,
            });
        } else if client == Client::Qbit
            && let Some(parent) = dir.parent()
            && parent.join("torrents.db").is_file()
            && !found.iter().any(|p: &Place| p.dir == dir)
        {
            found.push(Place {
                client,
                label: label.to_owned(),
                dir,
                database: true,
            });
        }
    }
    found
}

fn candidates() -> Vec<(Client, &'static str, PathBuf)> {
    let mut c = Vec::new();
    #[cfg(windows)]
    {
        let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
        if let Some(local) = env("LOCALAPPDATA") {
            c.push((
                Client::Qbit,
                "qBittorrent",
                local.join("qBittorrent").join("BT_backup"),
            ));
            c.push((
                Client::Transmission,
                "Transmission app",
                local.join("transmission"),
            ));
            c.push((
                Client::Transmission,
                "transmission-daemon",
                local.join("transmission-daemon"),
            ));
        }
        if let Some(roaming) = env("APPDATA") {
            c.push((
                Client::Transmission,
                "Transmission app",
                roaming.join("transmission"),
            ));
        }
    }
    #[cfg(not(windows))]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".local/share"));
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        c.push((
            Client::Qbit,
            "qBittorrent",
            data.join("qBittorrent/BT_backup"),
        ));
        c.push((
            Client::Qbit,
            "qBittorrent (older version)",
            data.join("data/qBittorrent/BT_backup"),
        ));
        c.push((
            Client::Qbit,
            "qBittorrent (Flatpak)",
            home.join(".var/app/org.qbittorrent.qBittorrent/data/qBittorrent/BT_backup"),
        ));
        c.push((
            Client::Transmission,
            "Transmission app",
            config.join("transmission"),
        ));
        c.push((
            Client::Transmission,
            "transmission-daemon",
            config.join("transmission-daemon"),
        ));
        c.push((
            Client::Transmission,
            "Transmission (Flatpak)",
            home.join(".var/app/com.transmissionbt.Transmission/config/transmission"),
        ));
        c.push((
            Client::Transmission,
            "transmission-daemon service",
            PathBuf::from("/var/lib/transmission-daemon/.config/transmission-daemon"),
        ));
    }
    c
}

/// Works out what a folder the user picked holds: a BT_backup, a qBittorrent profile
/// (portable installs keep `profile/qBittorrent/data/BT_backup` next to the .exe) or a
/// Transmission config folder.
pub fn place_from_folder(dir: &Path) -> Option<Place> {
    let has_ext = |d: &Path, ext: &str| {
        std::fs::read_dir(d).is_ok_and(|mut it| {
            it.any(|e| {
                e.is_ok_and(|e| {
                    e.path()
                        .extension()
                        .is_some_and(|x| x.eq_ignore_ascii_case(ext))
                })
            })
        })
    };
    let qbit_dirs = [
        dir.to_path_buf(),
        dir.join("BT_backup"),
        dir.join("data/BT_backup"),
        dir.join("qBittorrent/data/BT_backup"),
        dir.join("profile/qBittorrent/data/BT_backup"),
        dir.join("data/qBittorrent/BT_backup"),
    ];
    if let Some(d) = qbit_dirs.iter().find(|d| has_ext(d, "fastresume")) {
        return Some(Place {
            client: Client::Qbit,
            label: "Chosen folder".into(),
            dir: d.clone(),
            database: false,
        });
    }
    let tr_dirs = [
        dir.to_path_buf(),
        dir.parent().map(Path::to_path_buf).unwrap_or_default(),
    ];
    if let Some(d) = tr_dirs
        .iter()
        .find(|d| has_ext(&d.join("resume"), "resume"))
    {
        return Some(Place {
            client: Client::Transmission,
            label: "Chosen folder".into(),
            dir: d.clone(),
            database: false,
        });
    }
    None
}

/// How many torrents a place holds, without reading them.
pub fn count(place: &Place) -> usize {
    let (dir, ext) = match place.client {
        Client::Qbit => (place.dir.clone(), "fastresume"),
        Client::Transmission => (place.dir.join("resume"), "resume"),
    };
    std::fs::read_dir(dir).map_or(0, |it| {
        it.filter(|e| {
            e.as_ref()
                .is_ok_and(|e| e.path().extension().is_some_and(|x| x == ext))
        })
        .count()
    })
}

/// Reads every torrent of a place. Slow for big lists: run it off the UI thread.
pub fn scan(place: &Place) -> Scan {
    if place.database {
        return Scan::default();
    }
    match place.client {
        Client::Qbit => qbit::scan(&place.dir),
        Client::Transmission => transmission::scan(&place.dir),
    }
}

/// Splits a path as another app wrote it ("a/b", "a\\b") into parts.
fn parts(p: &str) -> Vec<String> {
    p.split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".")
        .map(str::to_owned)
        .collect()
}

/// Where Membrane should put a torrent whose files the other app keeps at `actual[i]`
/// (relative to `base`): the save folder, the torrent's own folder, and renamed files.
/// Each file's path in Membrane is `<save>/<root>/<path in torrent>` unless renamed.
fn layout(
    t: &TorrentSummary,
    base: &Path,
    actual: &[Vec<String>],
) -> (PathBuf, Option<String>, HashMap<usize, PathBuf>) {
    let mut renamed = HashMap::new();
    let join = |p: &[String]| p.iter().collect::<PathBuf>();
    if t.files.len() == 1 && t.files[0].path.len() <= 1 {
        // A single file: saved right in the save folder as the torrent's name.
        let wanted = actual
            .first()
            .cloned()
            .unwrap_or_else(|| vec![t.name.clone()]);
        if wanted != [t.name.clone()] {
            renamed.insert(0, join(&wanted));
        }
        return (base.to_path_buf(), None, renamed);
    }
    // All files under one folder: that folder is the torrent's own (even renamed).
    let first = actual.first().and_then(|p| p.first()).cloned();
    let common = first.filter(|f| actual.iter().all(|p| p.len() > 1 && p.first() == Some(f)));
    for (i, (f, a)) in t.files.iter().zip(actual).enumerate() {
        let inside = match &common {
            Some(_) => &a[1..],
            None => &a[..],
        };
        if inside != f.path.as_slice() {
            renamed.insert(i, join(inside));
        }
    }
    (base.to_path_buf(), common, renamed)
}

/// Each file's path relative to the save folder as the torrent itself names it.
fn default_paths(t: &TorrentSummary) -> Vec<Vec<String>> {
    if t.files.len() == 1 && t.files[0].path.len() <= 1 {
        return vec![vec![t.name.clone()]];
    }
    t.files
        .iter()
        .map(|f| {
            std::iter::once(t.name.clone())
                .chain(f.path.iter().cloned())
                .collect()
        })
        .collect()
}

fn has_piece(have: &[u8], i: u32) -> bool {
    have.get(i as usize / 8)
        .is_some_and(|b| b & (0x80 >> (i % 8)) != 0)
}

/// Progress over the wanted files, and whether a finished file is missing on disk.
fn progress_and_missing(
    t: &TorrentSummary,
    have: &[u8],
    wanted: &dyn Fn(usize) -> bool,
    path_of: &dyn Fn(usize) -> PathBuf,
) -> (f32, bool) {
    let (mut total, mut done) = (0u64, 0u64);
    let mut missing = false;
    let plen = u64::from(t.piece_length.max(1));
    let mut offset = 0u64;
    for (i, f) in t.files.iter().enumerate() {
        let start = offset;
        offset += f.len;
        if f.padding || !wanted(i) || f.len == 0 {
            continue;
        }
        total += f.len;
        let mut file_done = 0u64;
        for p in f.pieces.clone() {
            if has_piece(have, p) {
                let (ps, pe) = (u64::from(p) * plen, (u64::from(p) + 1) * plen);
                file_done += pe.min(start + f.len) - ps.max(start);
            }
        }
        done += file_done;
        if file_done == f.len && !missing && !path_of(i).is_file() {
            missing = true;
        }
    }
    let progress = if total == 0 {
        0.0
    } else {
        (done as f64 / total as f64) as f32
    };
    (progress, missing)
}

/// Fills in the progress and file checks once the layout and bitfield are known.
fn finish(item: &mut Item, t: &TorrentSummary) {
    let Some(have) = item.have.clone() else {
        return;
    };
    // A set: torrents can have tens of thousands of files.
    let only: Option<HashSet<usize>> = item
        .only_files
        .as_ref()
        .map(|o| o.iter().copied().collect());
    let wanted = |i: usize| only.as_ref().is_none_or(|o| o.contains(&i));
    let folder = item.folder();
    let path_of = |i: usize| match item.renamed.get(&i) {
        Some(p) => folder.join(p),
        None if item.root_folder.is_none() && t.files.len() == 1 => folder.join(&t.name),
        None => folder.join(t.files[i].path.iter().collect::<PathBuf>()),
    };
    let (progress, missing) = progress_and_missing(t, &have, &wanted, &path_of);
    item.progress = progress;
    item.missing = missing;
}

/// Magnet link from what a resume file remembers.
fn magnet(hash: &str, name: &str, trackers: &[String]) -> String {
    let enc = |s: &str| {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect::<String>()
    };
    let mut m = format!("magnet:?xt=urn:btih:{hash}");
    if !name.is_empty() {
        m += &format!("&dn={}", enc(name));
    }
    for t in trackers {
        m += &format!("&tr={}", enc(t));
    }
    m
}

#[cfg(test)]
pub(crate) mod fixture {
    //! A real .torrent file (made up content) for the readers' tests.
    use super::bencode::{Value, dict, encode, s};

    pub const PIECE: usize = 16384;

    /// `files`: (path parts, length). One entry with one part makes a single-file torrent.
    pub fn torrent(name: &str, files: &[(&[&str], usize)]) -> Vec<u8> {
        let total: usize = files.iter().map(|f| f.1).sum();
        let pieces = total.div_ceil(PIECE);
        let mut info = vec![
            ("name", s(name)),
            ("piece length", Value::Int(PIECE as i64)),
            ("pieces", Value::Bytes(vec![7; pieces * 20])),
        ];
        if files.len() == 1 && files[0].0.len() == 1 {
            info.push(("length", Value::Int(files[0].1 as i64)));
        } else {
            info.push((
                "files",
                Value::List(
                    files
                        .iter()
                        .map(|(p, l)| {
                            dict(vec![
                                ("length", Value::Int(*l as i64)),
                                ("path", Value::List(p.iter().map(|x| s(x)).collect())),
                            ])
                        })
                        .collect(),
                ),
            ));
        }
        encode(&dict(vec![
            ("announce", s("http://tracker.invalid/announce")),
            ("info", dict(info)),
        ]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_keeps_the_torrents_own_folder() {
        let bytes = fixture::torrent("Mirelle", &[(&["a.txt"], 10), (&["sub", "b.txt"], 10)]);
        let t = membrane_core::torrent_summary(&bytes).unwrap();
        let base = Path::new("/srv/data");
        let (save, root, renamed) = layout(&t, base, &default_paths(&t));
        assert_eq!(
            (save.as_path(), root.as_deref(), renamed.len()),
            (base, Some("Mirelle"), 0)
        );

        // Root folder renamed, one file renamed.
        let actual = vec![parts("Mirelle v3/a.txt"), parts("Mirelle v3\\sub\\c.txt")];
        let (_, root, renamed) = layout(&t, base, &actual);
        assert_eq!(root.as_deref(), Some("Mirelle v3"));
        assert_eq!(renamed.get(&1), Some(&PathBuf::from("sub").join("c.txt")));
        assert!(!renamed.contains_key(&0));

        // No subfolder (qBittorrent's "Don't create subfolder"): files sit in the save folder.
        let actual = vec![parts("a.txt"), parts("sub/b.txt")];
        let (_, root, renamed) = layout(&t, base, &actual);
        assert_eq!(root, None);
        assert!(renamed.is_empty());
    }

    #[test]
    fn single_file_renamed() {
        let bytes = fixture::torrent("Moonforge.iso", &[(&["Moonforge.iso"], 10)]);
        let t = membrane_core::torrent_summary(&bytes).unwrap();
        let (_, root, renamed) = layout(&t, Path::new("/x"), &[parts("Moonforge 25.iso")]);
        assert_eq!(root, None);
        assert_eq!(renamed.get(&0), Some(&PathBuf::from("Moonforge 25.iso")));
    }

    #[test]
    fn magnet_link_is_escaped() {
        let m = magnet("ab12", "Starfall FLAC", &["udp://t.invalid:80".into()]);
        assert_eq!(
            m,
            "magnet:?xt=urn:btih:ab12&dn=Starfall%20FLAC&tr=udp%3A%2F%2Ft.invalid%3A80"
        );
    }

    #[test]
    fn picked_folder_finds_portable_qbittorrent() {
        let tmp = scratch::tempdir();
        let bt = tmp.join("profile/qBittorrent/data/BT_backup");
        std::fs::create_dir_all(&bt).unwrap();
        std::fs::write(bt.join("x.fastresume"), b"de").unwrap();
        let p = place_from_folder(&tmp).unwrap();
        assert_eq!((p.client, p.dir), (Client::Qbit, bt));
    }
}

#[cfg(test)]
pub(crate) mod scratch {
    use std::path::PathBuf;

    pub fn tempdir() -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!(
            "membrane-import-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}
