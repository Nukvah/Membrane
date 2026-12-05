//! Where Membrane keeps things on disk.

use std::path::{Path, PathBuf};

/// Folder for the saved session (torrent list, fast-resume bitfields) and small app state.
/// Windows: `%APPDATA%\Membrane`. Linux: `$XDG_DATA_HOME/membrane`, else `~/.local/share/membrane`.
pub fn state_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Membrane"));
    }
    if let Some(d) = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(d).join("membrane"));
    }
    std::env::home_dir().map(|h| h.join(".local").join("share").join("membrane"))
}

pub fn default_download_dir() -> PathBuf {
    std::env::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Downloads")
        .join("Membrane")
}

/// Free space on the drive that holds `path`, even if `path` doesn't exist yet.
pub fn free_space(path: &Path) -> Option<u64> {
    let mut p = path;
    loop {
        if p.exists() {
            return fs4::available_space(p).ok();
        }
        p = p.parent()?;
    }
}

/// The save folder picked last time, kept in a one-line text file.
pub struct LastFolder(Option<PathBuf>);

impl LastFolder {
    pub fn new(state_dir: Option<&Path>) -> Self {
        Self(state_dir.map(|d| d.join("last-save-folder.txt")))
    }

    pub fn load(&self) -> Option<PathBuf> {
        let text = std::fs::read_to_string(self.0.as_ref()?).ok()?;
        let line = text.lines().next()?.trim();
        (!line.is_empty()).then(|| PathBuf::from(line))
    }

    pub fn save(&self, folder: &Path) {
        let Some(file) = &self.0 else { return };
        let Some(text) = folder.to_str() else { return };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(file, format!("{text}\n")) {
            tracing::warn!("saving {}: {e}", file.display());
        }
    }
}
