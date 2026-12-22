//! The files Membrane keeps its own things in (settings, what the data cap counted, feeds,
//! watched folders…), read and written so that a crash, a power cut or a full disk never
//! costs what was in them:
//!
//! - A new copy is written beside the old one, waits until it is on the disk, and only then
//!   takes its place. Waiting can take a while on a busy hard drive, so a thread does it.
//! - A copy that couldn't be written is kept and tried again.
//! - A file that doesn't read is kept as `<name>.damaged` before anything replaces it.

use std::{
    collections::{HashMap, HashSet},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::{
        LazyLock, Mutex,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::Duration,
};

/// How long after a failed write it is tried again.
const TRY_AGAIN: Duration = Duration::from_secs(30);

enum Job {
    /// Write a file, or with `None` delete it.
    Put(PathBuf, Option<Vec<u8>>),
    /// Say when everything before this is done (or has failed).
    Flush(Sender<()>),
}

static WRITER: LazyLock<Mutex<Sender<Job>>> = LazyLock::new(|| {
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("saving".into())
        .stack_size(128 * 1024)
        .spawn(move || run(&rx))
        .expect("a thread for saving");
    Mutex::new(tx)
});

/// Files that are there but couldn't be read: never written over in this run.
static UNREAD: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);

fn send(job: Job) {
    let _ = WRITER.lock().unwrap().send(job);
}

fn run(jobs: &Receiver<Job>) {
    let mut failed: HashMap<PathBuf, Vec<u8>> = HashMap::new();
    loop {
        let first = if failed.is_empty() {
            jobs.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            jobs.recv_timeout(TRY_AGAIN)
        };
        let mut done = Vec::new();
        let mut puts: HashMap<PathBuf, Option<Vec<u8>>> = HashMap::new();
        for (path, bytes) in failed.drain() {
            puts.insert(path, Some(bytes));
        }
        let first = match first {
            Err(RecvTimeoutError::Disconnected) => return,
            first => first.ok(),
        };
        // Only the newest copy of each file.
        for job in first.into_iter().chain(jobs.try_iter()) {
            match job {
                Job::Put(path, bytes) => {
                    puts.insert(path, bytes);
                }
                Job::Flush(tx) => done.push(tx),
            }
        }
        for (path, bytes) in puts {
            let Some(bytes) = bytes else {
                let _ = std::fs::remove_file(&path);
                continue;
            };
            if std::fs::read(&path).is_ok_and(|old| old == bytes) {
                continue;
            }
            if let Err(e) = replace(&path, &bytes, true) {
                tracing::warn!("saving {}: {e}", path.display());
                failed.insert(path, bytes);
            }
        }
        for tx in done {
            let _ = tx.send(());
        }
    }
}

/// Writes a file soon, readable by this user only (some hold a password's hash or private
/// feed addresses).
pub fn write(path: &Path, bytes: impl Into<Vec<u8>>) {
    if UNREAD.lock().unwrap().contains(path) {
        tracing::warn!("not writing {}: it couldn't be read", path.display());
        return;
    }
    send(Job::Put(path.to_owned(), Some(bytes.into())));
}

pub fn remove(path: &Path) {
    send(Job::Put(path.to_owned(), None));
}

/// Waits until everything is written; before Membrane ends.
pub fn flush() {
    let (tx, rx) = channel();
    send(Job::Flush(tx));
    let _ = rx.recv();
}

/// Reads a file with `parse`. `None` if there is none, or it doesn't read; the damaged file is
/// then kept beside it.
pub fn read<T, E: std::fmt::Display>(
    path: &Path,
    parse: impl FnOnce(&str) -> Result<T, E>,
) -> Option<T> {
    flush();
    let mut tries = 0;
    let bytes = loop {
        match std::fs::read(path) {
            Ok(b) => break b,
            Err(e) if e.kind() == ErrorKind::NotFound => return None,
            // A virus scanner or a backup may hold it for a moment.
            Err(_) if tries < 5 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                tracing::warn!("reading {}: {e}", path.display());
                UNREAD.lock().unwrap().insert(path.to_owned());
                return None;
            }
        }
    };
    let parsed = match std::str::from_utf8(&bytes) {
        Ok(text) => parse(text).map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };
    match parsed {
        Ok(v) => Some(v),
        Err(e) => {
            let aside = beside(path, ".damaged");
            tracing::warn!(
                "{} is damaged, kept as {}: {e}",
                path.display(),
                aside.display()
            );
            if let Err(e) = std::fs::rename(path, &aside) {
                tracing::warn!("keeping {}: {e}", path.display());
                UNREAD.lock().unwrap().insert(path.to_owned());
            }
            None
        }
    }
}

fn beside(path: &Path, end: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(end);
    name.into()
}

/// Puts a new copy in place of a file now: afterwards the whole old one or the whole new one is
/// there, whatever happens. A link keeps leading to the file. `private`: only this user may
/// read it; else it keeps the rights it had.
pub fn replace(path: &Path, bytes: &[u8], private: bool) -> std::io::Result<()> {
    let path = &std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = beside(path, ".tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::File::options();
    o.create(true).truncate(true).write(true);
    #[cfg(not(unix))]
    let _ = private; // The user's folder already keeps others out.
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let written = o.open(&tmp).and_then(|mut f| {
        #[cfg(unix)]
        if !private && let Ok(m) = std::fs::metadata(path) {
            f.set_permissions(m.permissions())?;
        }
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("membrane-saved-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn number(text: &str) -> Result<u32, std::num::ParseIntError> {
        text.parse()
    }

    #[test]
    fn the_newest_copy_is_read_back() {
        let d = dir("newest");
        let f = d.join("sub").join("count.txt");
        assert_eq!(read(&f, number), None);
        for i in 0..200 {
            write(&f, i.to_string());
        }
        assert_eq!(read(&f, number), Some(199));
        remove(&f);
        assert_eq!(read(&f, number), None);
        assert!(!f.exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_damaged_file_is_kept() {
        let d = dir("damaged");
        let f = d.join("count.txt");
        for bad in [&b"\0\0\0\0"[..], b"12x", b"\xff\xfe"] {
            std::fs::write(&f, bad).unwrap();
            assert_eq!(read(&f, number), None);
            write(&f, "7");
            assert_eq!(read(&f, number), Some(7));
            assert_eq!(std::fs::read(d.join("count.txt.damaged")).unwrap(), bad);
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_failed_write_leaves_the_old_copy_and_is_tried_again() {
        let d = dir("full");
        let f = d.join("count.txt");
        write(&f, "1");
        flush();
        // A folder with something in it where the new copy goes: writing fails.
        let tmp = d.join("count.txt.tmp");
        std::fs::create_dir_all(tmp.join("x")).unwrap();
        write(&f, "2");
        flush();
        assert_eq!(std::fs::read(&f).unwrap(), b"1");
        std::fs::remove_dir_all(&tmp).unwrap();
        assert_eq!(read(&f, number), Some(2));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_written_over() {
        let d = dir("unread");
        // Not a file at all: reading fails, but something is there.
        let f = d.join("count.txt");
        std::fs::create_dir(&f).unwrap();
        assert_eq!(read(&f, number), None);
        std::fs::remove_dir(&f).unwrap();
        write(&f, "7");
        flush();
        assert!(!f.exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_and_the_rights_stay() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("link");
        let real = d.join("real.txt");
        std::fs::write(&real, "1").unwrap();
        std::fs::set_permissions(&real, PermissionsExt::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink(&real, d.join("link.txt")).unwrap();
        let mode = || std::fs::metadata(&real).unwrap().permissions().mode() & 0o777;
        replace(&d.join("link.txt"), b"2", false).unwrap();
        assert_eq!(
            (std::fs::read(&real).unwrap().as_slice(), mode()),
            (&b"2"[..], 0o640)
        );
        replace(&d.join("link.txt"), b"3", true).unwrap();
        assert_eq!(
            (std::fs::read(&real).unwrap().as_slice(), mode()),
            (&b"3"[..], 0o600)
        );
        assert!(d.join("link.txt").is_symlink());
        let _ = std::fs::remove_dir_all(d);
    }
}
