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

/// The third-party licences file the packages ship: next to the program on Windows (and in
/// portable copies), `/usr/share/doc/membrane` from the .deb. None in a plain dev build.
pub fn licenses_file() -> Option<PathBuf> {
    const NAME: &str = "THIRD-PARTY-LICENSES.txt";
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join(NAME)));
    let deb = (!cfg!(windows)).then(|| Path::new("/usr/share/doc/membrane").join(NAME));
    beside.into_iter().chain(deb).find(|p| p.is_file())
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

/// Free and total space of the drive that holds `path`, even if `path` doesn't exist yet.
pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
    let mut p = path;
    loop {
        if p.exists() {
            return Some((fs4::available_space(p).ok()?, fs4::total_space(p).ok()?));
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

/// Favourite save folders for the add dialog, one per line, in the order they were starred.
pub struct FavoriteFolders {
    file: Option<PathBuf>,
    pub list: Vec<PathBuf>,
}

/// Enough to pick from at a glance; starring one more drops the oldest.
const MAX_FAVORITES: usize = 8;

impl FavoriteFolders {
    pub fn new(state_dir: Option<&Path>) -> Self {
        let file = state_dir.map(|d| d.join("favorite-folders.txt"));
        let list = file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .map(|t| {
                t.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(PathBuf::from)
                    .collect()
            })
            .unwrap_or_default();
        Self { file, list }
    }

    pub fn contains(&self, folder: &Path) -> bool {
        self.list.iter().any(|f| same_folder(f, folder))
    }

    /// Star or unstar a folder. Returns whether it is a favourite now.
    pub fn toggle(&mut self, folder: &Path) -> bool {
        let starred = if self.contains(folder) {
            self.list.retain(|f| !same_folder(f, folder));
            false
        } else {
            self.list.push(folder.to_owned());
            if self.list.len() > MAX_FAVORITES {
                self.list.remove(0);
            }
            true
        };
        self.save();
        starred
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        let text: String = self
            .list
            .iter()
            .filter_map(|p| p.to_str())
            .map(|p| format!("{p}\n"))
            .collect();
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(file, text) {
            tracing::warn!("saving {}: {e}", file.display());
        }
    }
}

/// Same folder, ignoring a trailing separator (and case on Windows).
pub fn same_folder(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        let s = p.to_string_lossy();
        let s = s.trim_end_matches(['/', '\\']);
        if cfg!(windows) {
            s.to_lowercase()
        } else {
            s.to_owned()
        }
    };
    norm(a) == norm(b)
}

/// Short name for a favourite: its last folder, with the one above it when two would
/// otherwise read the same.
pub fn favorite_labels(list: &[PathBuf]) -> Vec<String> {
    let last = |p: &Path| {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| p.display().to_string())
    };
    list.iter()
        .map(|p| {
            let name = last(p);
            let clash = list.iter().filter(|q| last(q) == name).count() > 1;
            match (clash, p.parent().and_then(|q| q.file_name())) {
                (true, Some(parent)) => format!("{}/{name}", parent.to_string_lossy()),
                _ => name,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favorites_star_and_unstar() {
        let mut f = FavoriteFolders::new(None);
        assert!(f.toggle(Path::new("/data/Moonforge")));
        assert!(f.contains(Path::new("/data/Moonforge/")));
        assert!(f.toggle(Path::new("/media/Moonforge")));
        assert_eq!(
            favorite_labels(&f.list),
            ["data/Moonforge", "media/Moonforge"]
        );
        assert!(!f.toggle(Path::new("/data/Moonforge")));
        assert_eq!(favorite_labels(&f.list), ["Moonforge"]);
        for i in 0..10 {
            f.toggle(&PathBuf::from(format!("/x/{i}")));
        }
        assert_eq!(f.list.len(), MAX_FAVORITES);
    }
}
