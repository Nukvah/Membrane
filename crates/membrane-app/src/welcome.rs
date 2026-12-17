//! The first start (no settings file yet): the welcome page with a few quick settings
//! (ui/src/main/WelcomePage.svelte, docs/design/welcome).
//!
//! Most of its rows are the real settings (`SettingsData`) and apply right away, like the
//! Settings pages. Skip puts back the settings the page opened with. Start keeps them, makes
//! Membrane the app for magnet links if that switch is on, and opens Settings › Import when
//! the user chose to bring torrents over. A new Interface size needs a restart, so Start then
//! restarts Membrane by itself.

use std::{path::Path, time::Instant};

use crate::view::SharedString;

use crate::{
    App, AppWindow, RESTART_DELAY, SettingsData, UpdateData, WelcomeData, handlers,
    import::{self, Client},
    settings::{Rate, Settings, number, parse_number},
    update_view, with_app, with_app_later,
};

/// What the welcome page opened with, for Skip.
pub struct Opened {
    settings: Settings,
    /// The app found with torrents to bring over.
    found: Option<Client>,
}

/// Show the page on the first start (or with `MEMBRANE_TEST_WELCOME=1`).
pub fn wanted(app: &App) -> bool {
    app.settings.fresh || std::env::var_os("MEMBRANE_TEST_WELCOME").is_some()
}

impl App {
    pub(crate) fn open_welcome(&mut self, ui: &AppWindow) {
        self.welcome = Some(Opened {
            settings: self.settings.settings.clone(),
            found: None,
        });
        let w = ui.global::<WelcomeData>();
        w.set_size_at_start(crate::scale::size_index(
            self.settings.settings.app.interface_size,
        ));
        w.set_scale_hint(
            if cfg!(windows) {
                "Auto follows Windows scaling. Bigger helps on a TV."
            } else {
                "Auto follows your desktop's scaling. Bigger helps on a TV."
            }
            .into(),
        );
        w.set_handler_hint(
            if cfg!(windows) {
                "Explorer and your browser hand them to Membrane"
            } else {
                "Your browser and file manager hand them to Membrane"
            }
            .into(),
        );
        let speed = &self.settings.settings.speed;
        w.set_down(limit_text(speed.down_on, speed.down));
        w.set_up(limit_text(speed.up_on, speed.up));
        // On unless Membrane already opens them (then the page says so instead).
        w.set_handler_on(true);
        self.push_skip_note(ui);
        w.set_open(true);
        // Reading the other apps' folders can take a moment with thousands of torrents.
        std::thread::spawn(|| {
            let found = find_other_app();
            with_app_later(move |app, ui| app.welcome_found(ui, found));
        });
    }

    fn welcome_found(&mut self, ui: &AppWindow, found: Option<(Client, usize)>) {
        let Some(opened) = self.welcome.as_mut() else {
            return;
        };
        let w = ui.global::<WelcomeData>();
        let Some((client, n)) = found else {
            w.set_found(false);
            return;
        };
        opened.found = Some(client);
        let name = client.name();
        let place = if cfg!(windows) {
            "this PC"
        } else {
            "this computer"
        };
        w.set_client(if client == Client::Qbit { 0 } else { 1 });
        // Bringing them over is picked unless the user says Not now.
        w.set_bring(1);
        w.set_found_title(format!(
            "{name} has {} on {place}",
            crate::import_view::plural(n, "torrent")
        ));
        w.set_found_hint(
            format!(
                "Bring them over with their folders and progress. Nothing downloads again and {name} is left as it is."
            ),
        );
        w.set_found(true);
        self.push_skip_note(ui);
    }

    /// The save folder as the welcome page and the empty list show it, and the welcome
    /// page's line on what Skip leaves.
    pub(crate) fn push_skip_note(&self, ui: &AppWindow) {
        ui.global::<WelcomeData>()
            .set_folder(short_path(&self.base.folder(&self.settings.settings)));
        let Some(opened) = &self.welcome else { return };
        let s = &opened.settings;
        let folder = self.base.folder(s);
        let mut parts = vec![short_path(&folder)];
        parts.push(
            if s.speed.down_on || s.speed.up_on {
                "your speed limits"
            } else {
                "no limits"
            }
            .into(),
        );
        if s.app.close_to_tray {
            parts.push("tray on".into());
        }
        if s.app.theme == crate::settings::Theme::System {
            parts.push("theme follows system".into());
        }
        if s.updates.check {
            parts.push("update check on".into());
        }
        parts.push("nothing imported".into());
        ui.global::<WelcomeData>()
            .set_skip_note(format!("Skip keeps these defaults: {}.", parts.join(", ")));
    }

    /// A speed limit box lost focus: empty turns the limit off, a number turns it on in MB/s.
    fn welcome_limits(&mut self, ui: &AppWindow) {
        let w = ui.global::<WelcomeData>();
        let d = ui.global::<SettingsData>();
        let read = |text: SharedString| -> Option<f64> {
            if text.trim().is_empty() {
                None
            } else {
                parse_number(&text).filter(|v| *v > 0.0)
            }
        };
        match read(w.get_down()) {
            Some(v) => {
                d.set_down_value(number(v));
                d.set_down_unit(1);
                d.set_down_on(true);
            }
            None => d.set_down_on(false),
        }
        match read(w.get_up()) {
            Some(v) => {
                d.set_up_value(number(v));
                d.set_up_unit(1);
                d.set_up_on(true);
            }
            None => d.set_up_on(false),
        }
        self.settings_changed(ui);
        let speed = &self.settings.settings.speed;
        w.set_down(limit_text(speed.down_on, speed.down));
        w.set_up(limit_text(speed.up_on, speed.up));
    }

    fn welcome_start(&mut self, ui: &AppWindow) {
        self.welcome_limits(ui);
        let Some(opened) = self.welcome.take() else {
            return;
        };
        let w = ui.global::<WelcomeData>();
        w.set_open(false);
        self.settings.save();
        if w.get_handler_on() && self.handler != handlers::Handler::Membrane {
            self.use_membrane_for_links(ui);
        }
        let bring = opened.found.filter(|_| w.get_bring() == 1);
        if self.settings.settings.app.interface_size != opened.settings.app.interface_size {
            // The interface size is picked before the window opens: start again, and open
            // the import there.
            let mut more = Vec::new();
            if let Some(c) = bring {
                more.push("--open-import".to_owned());
                more.push(
                    if c == Client::Qbit {
                        "qbittorrent"
                    } else {
                        "transmission"
                    }
                    .to_owned(),
                );
            }
            self.relaunch = Some(more);
            self.quit(ui);
            return;
        }
        if let Some(client) = bring {
            self.open_import(ui, Some(client));
        }
    }

    /// Skip: put back what the page opened with.
    fn welcome_skip(&mut self, ui: &AppWindow) {
        let Some(opened) = self.welcome.take() else {
            return;
        };
        ui.global::<WelcomeData>().set_open(false);
        let from = opened.settings;
        let folder_changed = from.downloads.folder != self.settings.settings.downloads.folder;
        self.settings.settings.downloads.folder = from.downloads.folder.clone();
        // Show the old values, then apply them as if they had been switched back by hand.
        let folder = self.base.folder(&from);
        self.settings_view.push(ui, &from, &folder);
        self.settings_changed(ui);
        if self.settings.settings.updates.check != from.updates.check {
            ui.global::<UpdateData>().set_check_on(from.updates.check);
            self.settings.settings.updates = from.updates.clone();
            update_view::push_settings(self, ui);
        }
        self.settings.save();
        self.push_settings(ui);
        if folder_changed && self.base.cli_dir.is_none() {
            self.restart_at = Some(Instant::now() + RESTART_DELAY);
        }
    }

    /// Settings › Import, with `client`'s torrents shown if given.
    pub(crate) fn open_import(&mut self, ui: &AppWindow, client: Option<Client>) {
        if let Some(c) = client {
            let _ = self.import.pick_client(c);
        }
        ui.global::<SettingsData>().set_page(3);
        ui.set_view(1);
        self.import_opened(ui);
    }
}

pub fn wire(ui: &AppWindow) {
    let w = ui.global::<WelcomeData>();
    w.on_limits_edited(|| with_app(|app, ui| app.welcome_limits(ui)));
    w.on_start(|| with_app(|app, ui| app.welcome_start(ui)));
    w.on_skip(|| with_app(|app, ui| app.welcome_skip(ui)));
    ui.on_open_import(|| with_app(|app, ui| app.open_import(ui, None)));
}

/// Start this program again, with the same state folder; it waits for this one to quit.
pub fn relaunch(args: &[String], more: &[String]) -> anyhow::Result<()> {
    std::process::Command::new(std::env::current_exe()?)
        .arg("--after-update")
        .args(args)
        .args(more)
        .spawn()?;
    Ok(())
}

/// The app with the most torrents Membrane can read, and how many.
fn find_other_app() -> Option<(Client, usize)> {
    let places = import::detect();
    [Client::Qbit, Client::Transmission]
        .into_iter()
        .map(|c| {
            let n: usize = places
                .iter()
                .filter(|p| p.client == c && !p.database)
                .map(import::count)
                .sum();
            (c, n)
        })
        .filter(|&(_, n)| n > 0)
        .max_by_key(|&(_, n)| n)
}

fn limit_text(on: bool, rate: Rate) -> SharedString {
    if !on {
        return SharedString::new();
    }
    number(rate.value * rate.unit.bytes() / 1e6)
}

/// `~/Downloads/Membrane` for a folder under the home folder on Linux; the full path elsewhere.
fn short_path(p: &Path) -> String {
    if !cfg!(windows)
        && let Some(home) = std::env::home_dir()
        && let Ok(rest) = p.strip_prefix(&home)
    {
        return Path::new("~").join(rest).display().to_string();
    }
    p.display().to_string()
}
