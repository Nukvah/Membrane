//! Save to in the Add torrent window: the favourite folders, and the subfolders inside
//! them that can be opened (they are not favourites themselves), plus making a new one.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Subfolders listed at most per folder; a folder of thousands is a list nobody scrolls.
const MAX_SUBFOLDERS: usize = 200;

/// What a row of Save to is.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub path: PathBuf,
    /// 0 for a favourite, deeper for a subfolder inside one.
    pub depth: usize,
    /// It has subfolders, and they show.
    pub kids: bool,
    pub open: bool,
    /// The "New folder in …" row at the end of the opened folder `path`.
    pub make: bool,
}

/// The folders opened in the window and what was read of the disk, kept while it is open.
#[derive(Debug, Default)]
pub struct Browse {
    open: Vec<PathBuf>,
    children: HashMap<PathBuf, Vec<PathBuf>>,
    has_kids: HashMap<PathBuf, bool>,
}

impl Browse {
    /// The rows under the favourites, opened folders' subfolders right under them.
    pub fn rows(&mut self, favorites: &[PathBuf]) -> Vec<Row> {
        let mut out = Vec::new();
        for f in favorites {
            self.push(&mut out, f, 0);
        }
        out
    }

    fn push(&mut self, out: &mut Vec<Row>, dir: &Path, depth: usize) {
        let kids = self.has_kids(dir);
        let open = kids && self.open.iter().any(|o| o == dir);
        out.push(Row {
            path: dir.to_owned(),
            depth,
            kids,
            open,
            make: false,
        });
        // An empty folder can still get its first subfolder: open it to show "New folder".
        let opened = self.open.iter().any(|o| o == dir);
        if !opened {
            return;
        }
        for c in self.children(dir) {
            self.push(out, &c, depth + 1);
        }
        out.push(Row {
            path: dir.to_owned(),
            depth: depth + 1,
            kids: false,
            open: false,
            make: true,
        });
    }

    fn children(&mut self, dir: &Path) -> Vec<PathBuf> {
        self.children
            .entry(dir.to_owned())
            .or_insert_with(|| subfolders(dir))
            .clone()
    }

    fn has_kids(&mut self, dir: &Path) -> bool {
        if let Some(c) = self.children.get(dir) {
            return !c.is_empty();
        }
        *self
            .has_kids
            .entry(dir.to_owned())
            .or_insert_with(|| first_subfolder(dir))
    }

    /// Opens or closes a folder's subfolders.
    pub fn toggle(&mut self, dir: &Path) {
        if let Some(i) = self.open.iter().position(|o| o == dir) {
            // Closing a folder closes the ones inside it too.
            self.open.remove(i);
            self.open.retain(|o| !o.starts_with(dir));
        } else {
            self.open.push(dir.to_owned());
        }
    }

    /// Makes folder `name` inside `parent` and shows it there.
    pub fn make(&mut self, parent: &Path, name: &str) -> anyhow::Result<PathBuf> {
        let name = name.trim();
        membrane_core::check_file_name(name)?;
        let dir = parent.join(name);
        if dir.exists() {
            anyhow::bail!("{name} is already there");
        }
        std::fs::create_dir(&dir)?;
        self.children.remove(parent);
        self.has_kids.insert(parent.to_owned(), true);
        if !self.open.iter().any(|o| o == parent) {
            self.open.push(parent.to_owned());
        }
        Ok(dir)
    }
}

/// Folders a person keeps things in: not hidden ones or the system's own.
fn listed(name: &str) -> bool {
    !name.starts_with('.')
        && !name.starts_with('$')
        && !name.eq_ignore_ascii_case("System Volume Information")
}

/// Subfolders of `dir`, A to Z with case ignored.
fn subfolders(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| listed(&e.file_name().to_string_lossy()))
        .map(|e| e.path())
        .take(MAX_SUBFOLDERS)
        .collect();
    out.sort_by_key(|p| {
        p.file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    out
}

fn first_subfolder(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|rd| {
        rd.filter_map(Result::ok).any(|e| {
            e.file_type().is_ok_and(|t| t.is_dir()) && listed(&e.file_name().to_string_lossy())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opened_favourites_list_their_subfolders_and_a_new_folder_row() {
        let root =
            std::env::temp_dir().join(format!("membrane-save-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let maps = root.join("Maps");
        for d in ["Starfall", "regional", "Sea charts", ".cache"] {
            std::fs::create_dir_all(maps.join(d)).unwrap();
        }
        std::fs::create_dir_all(maps.join("regional").join("North")).unwrap();
        std::fs::write(maps.join("readme.txt"), b"x").unwrap();
        let music = root.join("Music");
        std::fs::create_dir_all(&music).unwrap();

        let mut b = Browse::default();
        let favs = [maps.clone(), music.clone()];
        let rows = b.rows(&favs);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].kids && !rows[0].open);
        assert!(!rows[1].kids);

        b.toggle(&maps);
        let rows = b.rows(&favs);
        let names: Vec<String> = rows
            .iter()
            .map(|r| {
                let n = r.path.file_name().unwrap().to_string_lossy().into_owned();
                if r.make { format!("+{n}") } else { n }
            })
            .collect();
        assert_eq!(
            names,
            [
                "Maps",
                "regional",
                "Sea charts",
                "Starfall",
                "+Maps",
                "Music"
            ]
        );
        assert_eq!(rows[1].depth, 1);
        assert!(rows[1].kids);

        let made = b.make(&music, "Moonforge").unwrap();
        assert!(made.is_dir());
        let rows = b.rows(&favs);
        assert!(rows.iter().any(|r| r.path == made && r.depth == 1));
        assert!(b.make(&music, "Moonforge").is_err());
        assert!(b.make(&music, "a/b").is_err());

        // Closing a folder closes the ones inside it.
        b.toggle(&maps.join("regional"));
        b.toggle(&maps);
        b.toggle(&maps);
        let rows = b.rows(&favs);
        assert!(!rows.iter().any(|r| r.path.ends_with("North")));
        let _ = std::fs::remove_dir_all(&root);
    }
}
