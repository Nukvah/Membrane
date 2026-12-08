//! The "Smoother scrolling" setting: draw with the graphics card (OpenGL, FemtoVG) instead
//! of the CPU. A start that draws with it but never gets its window up leaves a marker in
//! the state folder; the next start sees it, draws with the CPU again and turns the
//! setting off, so a driver that can't draw Membrane doesn't lock it out.

use std::fs;
use std::path::{Path, PathBuf};

const MARKER: &str = "gpu-start";

pub struct Start {
    /// Draw with the graphics card this run.
    pub gpu: bool,
    /// The last start with the graphics card didn't get its window up.
    pub failed_before: bool,
    marker: Option<PathBuf>,
}

/// Decides this run's renderer from the setting and what happened last time.
pub fn begin(state: Option<&Path>, want: bool) -> Start {
    let marker = state.map(|d| d.join(MARKER));
    let failed_before = marker.as_ref().is_some_and(|m| m.exists());
    if let Some(m) = &marker {
        let _ = fs::remove_file(m);
    }
    let gpu = want && !failed_before;
    if gpu && let Some(m) = &marker {
        if let Some(dir) = m.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let _ = fs::write(m, b"");
    }
    Start {
        gpu,
        failed_before: want && failed_before,
        marker: if gpu { marker } else { None },
    }
}

impl Start {
    /// The window is up and drawn: the graphics card works, forget the marker.
    pub fn confirm(&mut self) {
        if let Some(m) = self.marker.take() {
            let _ = fs::remove_file(m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_that_never_confirms_falls_back_once() {
        let dir = std::env::temp_dir().join(format!("membrane-gpu-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        // Off: software, nothing left behind.
        let s = begin(Some(&dir), false);
        assert!(!s.gpu && !s.failed_before);
        // On: GPU, and a marker until confirmed.
        let s = begin(Some(&dir), true);
        assert!(s.gpu && !s.failed_before);
        drop(s);
        // Never confirmed: software, and it says so.
        let s = begin(Some(&dir), true);
        assert!(!s.gpu && s.failed_before);
        // The marker is gone again, so turning it back on tries once more.
        let mut s = begin(Some(&dir), true);
        assert!(s.gpu && !s.failed_before);
        s.confirm();
        let s = begin(Some(&dir), true);
        assert!(s.gpu && !s.failed_before);
        let _ = fs::remove_dir_all(&dir);
    }
}
