//! `membrane.log` in the state folder: Membrane's warnings and errors, kept between runs, so
//! that a problem seen on a desktop with no console (the engine's "self-check failed"
//! lines above all) can still be read and sent afterwards. Each such line names the swarm
//! recording that covers it, when downloads are recorded.
//!
//! The logger starts before the state folder is known (and before it is known that this
//! is the one running Membrane), so the file is opened later with [`open`]; until then
//! lines go only to the console.

use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

/// Past this size at start, the log is moved to `membrane.old.log` and a new one begun.
const ROTATE_AT: u64 = 2 * 1024 * 1024;
/// At most this much is written in one run, so a flood of warnings can't fill the disk.
const MAX_PER_RUN: u64 = 8 * 1024 * 1024;

struct Log {
    file: File,
    written: u64,
}

static LOG: OnceLock<Mutex<Log>> = OnceLock::new();

/// The log file's path in `state`.
pub fn path(state: &Path) -> PathBuf {
    state.join("membrane.log")
}

/// Starts writing to `membrane.log` in `state`; logged and skipped if it can't be opened.
pub fn open(state: &Path) {
    let p = path(state);
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > ROTATE_AT) {
        let _ = std::fs::rename(&p, state.join("membrane.old.log"));
    }
    match OpenOptions::new().create(true).append(true).open(&p) {
        Ok(file) => {
            let _ = LOG.set(Mutex::new(Log { file, written: 0 }));
        }
        Err(e) => tracing::warn!("can't open the log file {}: {e}", p.display()),
    }
}

/// The `MakeWriter` for the file layer: writes to the file once [`open`] has opened it.
#[derive(Clone, Copy)]
pub struct Writer;

impl Write for Writer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(log) = LOG.get()
            && let Ok(mut log) = log.lock()
            && log.written < MAX_PER_RUN
        {
            log.written += buf.len() as u64;
            log.file.write_all(buf)?;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Writer {
    type Writer = Writer;

    fn make_writer(&'a self) -> Self::Writer {
        Writer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_big_log_is_moved_aside_at_start() {
        let dir = std::env::temp_dir().join(format!("membrane-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(path(&dir), vec![b'x'; ROTATE_AT as usize + 1]).unwrap();
        open(&dir);
        let mut w = Writer;
        w.write_all(b"self-check failed: Starfall\n").unwrap();
        assert!(dir.join("membrane.old.log").exists());
        let now = std::fs::read_to_string(path(&dir)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(now, "self-check failed: Starfall\n");
    }
}
