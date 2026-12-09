//! Window size and whether it was maximized, kept in `<state>/window.toml` between runs.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, LogicalSize};

use crate::AppWindow;

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// Logical size, so it means the same at any scaling.
    width: f32,
    height: f32,
    maximized: bool,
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

    /// Before the window is first shown.
    pub fn apply(&self, ui: &AppWindow) {
        let s = &self.saved;
        // Smaller than the minimum (or nothing saved): keep the default size.
        if s.width >= 1180.0 && s.height >= 640.0 && s.width <= 10000.0 && s.height <= 10000.0 {
            ui.window().set_size(LogicalSize::new(s.width, s.height));
        }
        if s.maximized {
            ui.window().set_maximized(true);
        }
    }

    /// Note the window as it is now; written when it changed.
    pub fn remember(&mut self, ui: &AppWindow) {
        let w = ui.window();
        let maximized = crate::chrome::is_maximized(ui);
        let mut new = self.saved.clone();
        new.maximized = maximized;
        // A maximized or minimized window's size says nothing about the size to come back to.
        if !maximized && !w.is_minimized() {
            let size = w.size().to_logical(w.scale_factor());
            if size.width >= 1.0 && size.height >= 1.0 {
                new.width = size.width.round();
                new.height = size.height.round();
            }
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
