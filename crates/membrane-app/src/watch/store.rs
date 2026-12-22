//! What watched folders keep on disk: `watch.toml` (settings and folders) and per folder a
//! small file of the files it took and its recent list (`watch/<id>.json`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WatchSettings {
    /// Off: no folder is watched.
    pub on: bool,
    /// More than this many files in one go wait on the page; 0 never asks.
    pub ask_above: u32,
    /// Seconds between looks at a network share.
    pub network_secs: u32,
    pub notify: bool,
}

impl Default for WatchSettings {
    fn default() -> Self {
        Self {
            on: true,
            ask_above: 20,
            network_secs: 60,
            notify: false,
        }
    }
}

/// What happens to a file once it was taken.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum After {
    #[default]
    Leave,
    /// Gets `.added` on the end.
    Rename,
    /// Recycle Bin (Windows) or Trash; never deleted outright.
    Recycle,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folder {
    pub id: u32,
    pub path: String,
    pub on: bool,
    pub subfolders: bool,
    pub magnets: bool,
    /// `None`: the default folder, as Add torrent.
    pub save_dir: Option<String>,
    pub paused: bool,
    pub after: After,
    /// Torrents added from it.
    pub added: u32,
    /// When it was added (Unix seconds).
    pub created: i64,
    /// Torrent files that were in it when it was added, waiting for "Add these" or
    /// "Leave them" (relative paths).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub existing: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub settings: WatchSettings,
    pub folders: Vec<Folder>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EntryState {
    #[default]
    Added,
    /// The torrent was already in the list.
    Listed,
    NotTorrent,
    /// Still being written: tried again shortly.
    Waiting,
    /// Couldn't be read or added (`note` says why).
    Failed,
    /// Many arrived at once: waits for Add.
    Held,
}

impl EntryState {
    pub fn is_problem(self) -> bool {
        matches!(self, Self::NotTorrent | Self::Failed | Self::Held)
    }
}

/// A file in a folder's recent list.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    /// Its place in the folder, hashed.
    pub key: u64,
    /// Relative to the folder.
    pub file: String,
    /// The torrent's name, once read.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub magnet: bool,
    pub size: Option<u64>,
    pub at: i64,
    pub state: EntryState,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub after: String,
    pub hash: Option<String>,
    /// A problem that was shown on the page already.
    pub ack: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    seen: Vec<u64>,
    log: Vec<Entry>,
}

pub struct Store {
    dir: Option<PathBuf>,
}

impl Store {
    /// `state`: the app's state folder; `None` keeps nothing (tests, --no-state).
    pub fn new(state: Option<&Path>) -> Self {
        Self {
            dir: state.map(Path::to_path_buf),
        }
    }

    fn config_path(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("watch.toml"))
    }

    fn data_path(&self, id: u32) -> Option<PathBuf> {
        self.dir
            .as_ref()
            .map(|d| d.join("watch").join(format!("{id}.json")))
    }

    pub fn load_config(&self) -> Config {
        let Some(p) = self.config_path() else {
            return Config::default();
        };
        match std::fs::read_to_string(&p) {
            Ok(t) => toml::from_str(&t).unwrap_or_else(|e| {
                tracing::warn!("{}: {e}", p.display());
                Config::default()
            }),
            Err(_) => Config::default(),
        }
    }

    pub fn save_config(&self, c: &Config) {
        let Some(p) = self.config_path() else { return };
        match toml::to_string(c) {
            Ok(t) => write(&p, t.as_bytes()),
            Err(e) => tracing::warn!("watch.toml: {e}"),
        }
    }

    pub fn load_data(&self, id: u32) -> (Vec<u64>, Vec<Entry>) {
        let d: Data = self
            .data_path(id)
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        (d.seen, d.log)
    }

    pub fn save_data(&self, id: u32, seen: &[u64], log: &[Entry]) {
        let Some(p) = self.data_path(id) else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let d = Data {
            seen: seen.to_vec(),
            log: log.to_vec(),
        };
        match serde_json::to_vec(&d) {
            Ok(b) => write(&p, &b),
            Err(e) => tracing::warn!("watched folder data: {e}"),
        }
    }

    pub fn remove_data(&self, id: u32) {
        if let Some(p) = self.data_path(id) {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn write(path: &Path, bytes: &[u8]) {
    let tmp = path.with_extension("tmp");
    if let Err(e) = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path)) {
        tracing::warn!("writing {}: {e}", path.display());
    }
}

/// Moves a file to the Recycle Bin, so it can be put back. Refused where there is none (a
/// network drive, a USB stick): asked to recycle there, Windows deletes the file for good.
#[cfg(windows)]
pub fn recycle(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW,
        SHFileOperationW,
    };
    if !path.is_absolute() {
        return Err("not a full path".into());
    }
    if !super::os::has_recycle_bin(path) {
        return Err("this drive has none".into());
    }
    // Two NULs: the call takes a list.
    let from: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    // SAFETY: from is double-NUL terminated and outlives the call.
    match unsafe { SHFileOperationW(&mut op) } {
        0 if op.fAnyOperationsAborted == 0 => Ok(()),
        0 => Err("cancelled".into()),
        e => Err(format!("error {e}")),
    }
}

/// Moves a file to the Trash (freedesktop.org spec, home trash), so it can be put back.
#[cfg(not(windows))]
pub fn recycle(path: &Path) -> Result<(), String> {
    recycle_to(path, &data_home()?)
}

#[cfg(not(windows))]
fn data_home() -> Result<PathBuf, String> {
    Ok(std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or("no home folder")?)
}

#[cfg(not(windows))]
pub(super) fn recycle_to(path: &Path, data: &Path) -> Result<(), String> {
    let trash = data.join("Trash");
    let files = trash.join("files");
    let info = trash.join("info");
    std::fs::create_dir_all(&files).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&info).map_err(|e| e.to_string())?;
    let name = path
        .file_name()
        .ok_or("no file name")?
        .to_string_lossy()
        .into_owned();
    let abs = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
    let mut n = 1;
    let mut pick = name.clone();
    // The info file is made first and exclusively: it reserves the name.
    let info_file = loop {
        let f = info.join(format!("{pick}.trashinfo"));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&f)
        {
            Ok(mut file) => {
                use std::io::Write;
                let when = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S");
                let enc = encode_path(&abs);
                let _ = write!(file, "[Trash Info]\nPath={enc}\nDeletionDate={when}\n");
                break f;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 1000 => {
                n += 1;
                pick = format!("{name}.{n}");
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    match std::fs::rename(path, files.join(&pick)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(info_file);
            Err(if e.raw_os_error() == Some(libc::EXDEV) {
                "it is on another drive".into()
            } else {
                e.to_string()
            })
        }
    }
}

#[cfg(not(windows))]
fn encode_path(p: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::new();
    for b in p.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(b) {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
