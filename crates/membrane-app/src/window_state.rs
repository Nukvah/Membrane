//! Window size and whether it was maximized, kept in `<state>/window.toml` between runs.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::AppWindow;

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// Logical size, so it means the same at any scaling.
    width: f32,
    height: f32,
    maximized: bool,
    /// The Add torrent window's logical size.
    add_width: f32,
    add_height: f32,
}

pub struct WindowState {
    file: Option<PathBuf>,
    saved: Saved,
}

impl WindowState {
    pub fn load(state_dir: Option<&Path>) -> Self {
        let file = state_dir.map(|d| d.join("window.toml"));
        let saved = file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default();
        Self { file, saved }
    }

    /// Before the window is made.
    pub fn apply(&self, ui: &AppWindow) {
        let s = &self.saved;
        // Smaller than the minimum (or nothing saved): keep the default size.
        let fits =
            s.width >= 1180.0 && s.height >= 640.0 && s.width <= 10000.0 && s.height <= 10000.0;
        ui.set_geometry(
            fits.then_some((s.width as f64, s.height as f64)),
            s.maximized,
        );
        if s.add_width <= 10000.0 && s.add_height <= 10000.0 {
            ui.set_add_geometry((s.add_width as f64, s.add_height as f64));
        }
    }

    /// Note the window as it is now; written when it changed.
    pub fn remember(&mut self, ui: &AppWindow) {
        let ((width, height), maximized) = ui.geometry();
        let mut new = self.saved.clone();
        new.maximized = maximized;
        let (aw, ah) = ui.add_geometry();
        (new.add_width, new.add_height) = (aw.round() as f32, ah.round() as f32);
        // A maximized window's size says nothing about the size to come back to.
        if !maximized {
            new.width = width.round() as f32;
            new.height = height.round() as f32;
        }
        if new == self.saved {
            return;
        }
        self.saved = new;
        let Some(file) = &self.file else { return };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match toml::to_string(&self.saved) {
            Ok(text) => {
                if let Err(e) = std::fs::write(file, text) {
                    tracing::warn!("saving {}: {e}", file.display());
                }
            }
            Err(e) => tracing::warn!("window state: {e}"),
        }
    }
}
