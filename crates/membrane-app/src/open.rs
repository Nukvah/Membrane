//! Open a downloaded file with its usual app, or show a torrent in the file manager.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Show `path` in the file manager: its folder, with it selected where the system can.
/// Falls back to the nearest folder that exists, so a torrent that has not started still opens
/// somewhere useful.
pub fn reveal(path: &Path) {
    if !path.exists() {
        if let Some(dir) = existing_ancestor(path) {
            spawn(open_command(&dir));
        }
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("explorer.exe");
        // explorer wants the quotes after the comma, which normal argument quoting can't give.
        c.raw_arg(format!("/select,\"{}\"", path.display()));
        spawn(c);
    }
    #[cfg(not(windows))]
    {
        let dir = if path.is_dir() {
            path.to_owned()
        } else {
            path.parent().unwrap_or(path).to_owned()
        };
        spawn(open_command(&dir));
    }
}

/// Open a file (or folder) with its usual app. `false` when it isn't on disk yet.
pub fn open(path: &Path) -> bool {
    if !path.exists() {
        return false;
    }
    spawn(open_command(path));
    true
}

fn open_command(path: &Path) -> Command {
    #[cfg(windows)]
    let mut c = Command::new("explorer.exe");
    #[cfg(not(windows))]
    let mut c = Command::new("xdg-open");
    c.arg(path);
    c
}

fn spawn(mut c: Command) {
    match c.spawn() {
        // Reap it in the background so no zombie stays behind.
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => tracing::warn!("opening {c:?}: {e}"),
    }
}

fn existing_ancestor(path: &Path) -> Option<PathBuf> {
    path.ancestors().find(|p| p.is_dir()).map(Path::to_owned)
}

/// Open a web page in the default browser.
pub fn url(url: &str) {
    #[cfg(windows)]
    let mut c = Command::new("explorer.exe");
    #[cfg(not(windows))]
    let mut c = Command::new("xdg-open");
    c.arg(url);
    spawn(c);
}
