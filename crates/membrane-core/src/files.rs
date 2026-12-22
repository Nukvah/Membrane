//! Moving and renaming a torrent's files on disk. Nothing already there is written over,
//! and a file another torrent uses too stays where it is for that one.

use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

use anyhow::Context;

/// A file to move.
pub(crate) struct Moving {
    /// Its path inside the torrent's folder.
    pub name: PathBuf,
    /// Another torrent uses it at the same place, so it must also stay there.
    pub keep: bool,
}

/// Whether something is at `path`; a link counts, wherever it leads.
fn taken(path: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(false),
        Err(e) => Err(e),
    }
}

/// The two paths lead to one and the same file: through a link to its folder, or written
/// with other capitals on Windows.
fn same(a: &Path, b: &Path) -> bool {
    matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

fn already_there(path: &Path) -> Error {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    Error::new(
        ErrorKind::AlreadyExists,
        format!("a file named {name} is already there"),
    )
}

/// Copies a file and makes sure it is on the disk, not only in memory, before the caller
/// deletes the first one. Leaves nothing behind when it fails.
fn copy(src: &Path, dst: &Path) -> Result<()> {
    let done = std::fs::copy(src, dst).and_then(|_| {
        // A read-only file can't be opened for this; the system writes it in its own time.
        match std::fs::File::options().write(true).open(dst) {
            Ok(f) => f.sync_all(),
            Err(e) if e.kind() == ErrorKind::PermissionDenied => Ok(()),
            Err(e) => Err(e),
        }
    });
    if done.is_err() {
        let _ = std::fs::remove_file(dst);
    }
    done
}

/// Puts one file at `dst`, where nothing is yet: renamed if it can be, else copied (another
/// drive). With `keep`, `src` stays as well (the same file under both names if possible).
pub(crate) fn move_file(src: &Path, dst: &Path, keep: bool) -> Result<()> {
    if taken(dst)? {
        if !same(src, dst) {
            return Err(already_there(dst));
        }
        // The same place. Only the name's capitals can differ.
        return if keep || src.file_name() == dst.file_name() {
            Ok(())
        } else {
            std::fs::rename(src, dst)
        };
    }
    if keep {
        return std::fs::hard_link(src, dst).or_else(|_| copy(src, dst));
    }
    if std::fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    copy(src, dst)?;
    std::fs::remove_file(src).inspect_err(|_| {
        let _ = std::fs::remove_file(dst);
    })
}

/// Makes `dir` and what is missing above it, noting the new ones in `made`.
fn make_dir(dir: &Path, made: &mut Vec<PathBuf>) -> Result<()> {
    let missing: Vec<&Path> = dir.ancestors().take_while(|d| !d.exists()).collect();
    std::fs::create_dir_all(dir)?;
    made.extend(missing.into_iter().rev().map(Path::to_owned));
    Ok(())
}

/// Moves `files` from one folder to another, then removes the folders left empty: `from`
/// itself only when it is the torrent's `own`. Fails before touching anything if a file is
/// in the way, and puts back what it moved if it fails later.
pub(crate) fn move_files(
    from: &Path,
    to: &Path,
    files: &[Moving],
    own: bool,
) -> anyhow::Result<()> {
    let mut there = Vec::new();
    for f in files {
        let (src, dst) = (from.join(&f.name), to.join(&f.name));
        // A skipped file was never written.
        if !taken(&src).with_context(|| format!("looking at {}", src.display()))? {
            continue;
        }
        if taken(&dst)? && !same(&src, &dst) {
            return Err(already_there(&dst).into());
        }
        there.push((f, src, dst));
    }

    let mut made = Vec::new();
    for (n, (f, src, dst)) in there.iter().enumerate() {
        let moved = match dst.parent() {
            Some(dir) => make_dir(dir, &mut made),
            None => Ok(()),
        }
        .and_then(|()| move_file(src, dst, f.keep));
        let Err(e) = moved else { continue };
        let mut stuck = 0;
        for (f, src, dst) in &there[..n] {
            let back = if same(src, dst) {
                Ok(())
            } else if f.keep {
                std::fs::remove_file(dst)
            } else {
                move_file(dst, src, false)
            };
            if let Err(e) = back {
                tracing::warn!("putting {} back: {e}", dst.display());
                stuck += 1;
            }
        }
        for d in made.iter().rev() {
            let _ = std::fs::remove_dir(d);
        }
        let what = match stuck {
            0 => format!("moving {}", src.display()),
            _ => format!("moving {} ({stuck} files stayed moved)", src.display()),
        };
        return Err(e).context(what);
    }

    // Empty folders the torrent made, deepest first; the folder itself last.
    let mut dirs: Vec<PathBuf> = files
        .iter()
        .flat_map(|f| f.name.ancestors().skip(1))
        .filter(|a| own || !a.as_os_str().is_empty())
        .map(|a| from.join(a))
        .collect();
    dirs.sort_by_key(|d| (std::cmp::Reverse(d.components().count()), d.clone()));
    dirs.dedup();
    for d in dirs {
        let _ = std::fs::remove_dir(d);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);

    impl Tmp {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("membrane-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }

        /// Writes a file, its folders too.
        fn put(&self, name: &str, text: &str) {
            let p = self.0.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }

        fn get(&self, name: &str) -> Option<String> {
            std::fs::read_to_string(self.0.join(name)).ok()
        }

        fn go(&self, files: &[(&str, bool)], own: bool) -> anyhow::Result<()> {
            let files: Vec<Moving> = files
                .iter()
                .map(|&(name, keep)| Moving {
                    name: name.into(),
                    keep,
                })
                .collect();
            move_files(&self.0.join("from"), &self.0.join("to"), &files, own)
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const FILES: [(&str, bool); 3] = [
        ("disc 1/a.flac", false),
        ("notes.txt", false),
        ("skipped.bin", false),
    ];

    #[test]
    fn moves_files_and_cleans_up() {
        let t = Tmp::new("move");
        t.put("from/disc 1/a.flac", "aaa");
        t.put("from/notes.txt", "n");
        t.go(&FILES, true).unwrap();
        assert_eq!(t.get("to/disc 1/a.flac").unwrap(), "aaa");
        assert_eq!(t.get("to/notes.txt").unwrap(), "n");
        assert!(!t.0.join("from").exists(), "the emptied folder is removed");
    }

    #[test]
    fn a_folder_the_user_picked_stays() {
        let t = Tmp::new("move-picked");
        t.put("from/notes.txt", "n");
        t.go(&FILES, false).unwrap();
        assert!(t.0.join("from").exists());
    }

    #[test]
    fn a_file_in_the_way_is_never_written_over() {
        let t = Tmp::new("move-over");
        t.put("from/disc 1/a.flac", "aaa");
        t.put("from/notes.txt", "n");
        t.put("to/notes.txt", "mine");
        let e = t.go(&FILES, true).unwrap_err();
        assert!(format!("{e:#}").contains("notes.txt is already there"));
        assert_eq!(t.get("to/notes.txt").unwrap(), "mine");
        assert_eq!(t.get("from/disc 1/a.flac").unwrap(), "aaa");
        assert_eq!(t.get("from/notes.txt").unwrap(), "n");
        assert!(!t.0.join("to/disc 1").exists(), "nothing was moved");
    }

    #[test]
    fn a_failed_move_puts_everything_back() {
        let t = Tmp::new("move-back");
        t.put("from/disc 1/a.flac", "aaa");
        t.put("from/disc 2/b.flac", "bbb");
        // A file where the second one needs a folder.
        t.put("to/disc 2", "mine");
        let files = [("disc 1/a.flac", false), ("disc 2/b.flac", false)];
        t.go(&files, true).unwrap_err();
        assert_eq!(t.get("from/disc 1/a.flac").unwrap(), "aaa");
        assert_eq!(t.get("from/disc 2/b.flac").unwrap(), "bbb");
        assert_eq!(t.get("to/disc 2").unwrap(), "mine");
        assert!(!t.0.join("to/disc 1").exists());
    }

    #[test]
    fn a_file_another_torrent_uses_stays_there_too() {
        let t = Tmp::new("move-shared");
        t.put("from/disc 1/a.flac", "aaa");
        t.put("from/notes.txt", "n");
        t.go(&[("disc 1/a.flac", true), ("notes.txt", false)], true)
            .unwrap();
        assert_eq!(t.get("from/disc 1/a.flac").unwrap(), "aaa");
        assert_eq!(t.get("to/disc 1/a.flac").unwrap(), "aaa");
        assert!(!t.0.join("from/notes.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn moving_through_a_link_to_the_same_folder_loses_nothing() {
        let t = Tmp::new("move-link");
        t.put("from/notes.txt", "n");
        std::os::unix::fs::symlink(t.0.join("from"), t.0.join("to")).unwrap();
        t.go(&FILES, true).unwrap();
        assert_eq!(t.get("to/notes.txt").unwrap(), "n");
        // A link that leads nowhere is in the way as well.
        std::os::unix::fs::symlink("nowhere", t.0.join("link")).unwrap();
        assert!(move_file(&t.0.join("from/notes.txt"), &t.0.join("link"), false).is_err());
    }
}
