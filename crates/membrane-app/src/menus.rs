//! The right-click menus and what they open. Torrent list: Move location, Rename,
//! Torrent options, Force re-check, Force re-announce, Create torrent. Files tab: Open,
//! Open containing folder, Rename, Priority of the selected files.

use std::{
    collections::HashMap,
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use membrane_core::{CreateRequest, Engine, PreviewTask, Priority, Status, TorrentRow};
use slint::{ComponentHandle, SharedString};

use crate::{
    App, AppWindow, CreateData, DetailData, OptionsData, after, format, open,
    settings::{Rate, SeedAction, Seeding, number, parse_number},
    settings_view::{read_rate, slider_pos, slider_rate, unit_index},
    with_app, with_app_later,
};

/// What the one-line prompt is renaming.
pub enum Prompt {
    Torrent { hash: String },
    File { id: usize, file: usize },
}

/// The torrent the options dialog is for.
pub struct OptionsFor {
    id: usize,
    hash: String,
    /// The folder shown when it opened (moving happens only if this changes).
    save_dir: PathBuf,
}

#[derive(Default)]
pub struct CreateState {
    task: Option<PreviewTask>,
    progress: Arc<AtomicU64>,
    total: u64,
    generation: u64,
    /// When reading the files started, for "about 20 s left".
    started: Option<std::time::Instant>,
}

/// Speed caps set on the engine per torrent, so they're only set again when they change.
pub type Applied = HashMap<usize, (Option<NonZeroU32>, Option<NonZeroU32>)>;

pub fn wire(ui: &AppWindow) {
    ui.on_remove_selected_with_files(|| {
        with_app(|app, ui| {
            app.ask_remove(ui);
            ui.set_remove_delete_files(true);
        })
    });
    ui.on_move_selected(|| {
        with_app(|app, ui| {
            if app.local_only(ui) {
                app.move_selected(ui);
            }
        })
    });
    ui.on_rename_selected(|| {
        with_app(|app, ui| {
            if app.local_only(ui) {
                app.rename_selected(ui);
            }
        })
    });
    ui.on_options_selected(|| {
        with_app(|app, ui| {
            if app.local_only(ui) {
                app.open_options(ui);
            }
        })
    });
    ui.on_recheck_selected(|| {
        with_app(|app, ui| {
            if !app.local_only(ui) {
                return;
            }
            app.engine().recheck(&app.list.selected_ids());
            after(Duration::from_millis(250), |app, ui| app.refresh(ui));
        })
    });
    ui.on_reannounce_selected(|| {
        with_app(|app, ui| {
            if !app.local_only(ui) {
                return;
            }
            app.engine().reannounce(&app.list.selected_ids());
            app.notice(ui, "Asking the trackers for peers now.".into());
        })
    });
    ui.on_create_torrent(|| with_app(|app, ui| app.open_create(ui)));
    ui.on_export_selected(|| {
        with_app(|app, ui| {
            if app.local_only(ui) {
                app.export_selected(ui);
            }
        })
    });
    ui.on_prompt_confirm(|text| with_app(move |app, ui| app.prompt_confirm(ui, &text)));
    ui.on_prompt_cancel(|| {
        with_app(|app, ui| {
            app.prompt = None;
            ui.set_prompt_open(false);
            ui.invoke_focus_list();
        })
    });

    let o = ui.global::<OptionsData>();
    o.on_browse_save_dir(|| with_app(|app, ui| app.browse_options_folder(ui)));
    o.on_slider_moved(|which, pos| {
        with_app(move |_, ui| {
            let o = ui.global::<OptionsData>();
            let r = slider_rate(pos);
            if which == 0 {
                o.set_down_on(true);
                o.set_down_value(number(r.value).into());
                o.set_down_unit(unit_index(r.unit));
                o.set_down_pos(slider_pos(r));
            } else {
                o.set_up_on(true);
                o.set_up_value(number(r.value).into());
                o.set_up_unit(unit_index(r.unit));
                o.set_up_pos(slider_pos(r));
            }
        })
    });
    o.on_save(|| with_app(|app, ui| app.save_options(ui)));
    o.on_cancel(|| {
        with_app(|app, ui| {
            app.options_for = None;
            ui.set_options_open(false);
            ui.invoke_focus_list();
        })
    });

    let c = ui.global::<CreateData>();
    c.on_browse_file(|| with_app(|app, ui| app.browse_create(ui, false)));
    c.on_browse_folder(|| with_app(|app, ui| app.browse_create(ui, true)));
    c.on_create(|| with_app(|app, ui| app.pick_torrent_file(ui)));
    c.on_stop(|| with_app(|app, ui| app.stop_create(ui)));

    let d = ui.global::<DetailData>();
    d.on_file_pressed(|line, ctrl, shift| {
        with_app(move |app, ui| {
            app.detail.select(
                line.max(0) as usize,
                ctrl,
                shift,
                &ui.global::<DetailData>(),
            )
        })
    });
    d.on_file_menu(|line| {
        with_app(move |app, ui| {
            app.detail
                .select_for_menu(line.max(0) as usize, &ui.global::<DetailData>())
        })
    });
    d.on_files_open(|| {
        with_app(|app, ui| {
            let Some((id, file, _)) = app.detail.single_file() else {
                return;
            };
            let Some(path) = app.engine().local_path(id, Some(file)) else {
                return;
            };
            if !open::open(&path) {
                app.notice(ui, "That file isn't on disk yet.".into());
            }
        })
    });
    d.on_files_reveal(|| {
        with_app(|app, _| {
            let Some((id, file, hops)) = app.detail.reveal_target() else {
                return;
            };
            let Some(path) = app.engine().local_path(id, Some(file)) else {
                return;
            };
            if let Some(p) = path.ancestors().nth(hops) {
                open::reveal(p);
            }
        })
    });
    d.on_files_rename(|| {
        with_app(|app, ui| {
            let Some((id, file, name)) = app.detail.single_file() else {
                return;
            };
            app.prompt = Some(Prompt::File { id, file });
            open_prompt(ui, "Rename file", "New name", &name);
        })
    });
    d.on_files_priority(|p| {
        let p = match p {
            0 => Priority::High,
            2 => Priority::Skip,
            _ => Priority::Normal,
        };
        with_app(move |app, _| {
            let Some((id, files)) = app.detail.selected_files() else {
                return;
            };
            app.engine().set_priority(id, &files, p);
            after(Duration::from_millis(150), |app, ui| app.push_detail(ui));
        })
    });
}

fn open_prompt(ui: &AppWindow, title: &str, label: &str, text: &str) {
    ui.set_prompt_title(title.into());
    ui.set_prompt_label(label.into());
    ui.set_prompt_text(text.into());
    ui.set_prompt_hint(SharedString::new());
    ui.set_prompt_open(true);
}

/// A torrent's save folder as the user thinks of it: the folder its own folder sits in
/// for a multi-file torrent, else the folder of its one file.
fn save_dir(engine: &Engine, id: usize) -> Option<PathBuf> {
    let of = engine.output_folder(id)?;
    Some(if has_own_folder(engine, id) {
        of.parent().map(Path::to_owned).unwrap_or(of)
    } else {
        of
    })
}

fn has_own_folder(engine: &Engine, id: usize) -> bool {
    engine.output_folder(id).is_some() && engine.output_folder(id) == engine.local_path(id, None)
}

/// Where the engine should put a torrent's files when the user picks `dir`.
fn target_folder(engine: &Engine, id: usize, dir: &Path) -> Option<PathBuf> {
    let of = engine.output_folder(id)?;
    Some(match (has_own_folder(engine, id), of.file_name()) {
        (true, Some(name)) => dir.join(name),
        _ => dir.to_owned(),
    })
}

fn seeding_text(s: &Seeding) -> String {
    let mut parts = Vec::new();
    if s.ratio > 0.0 {
        parts.push(format!("ratio {}", number(s.ratio)));
    }
    if s.days > 0.0 {
        parts.push(format!("{} days", number(s.days)));
    }
    if parts.is_empty() {
        return "no limit".into();
    }
    let then = match s.then {
        SeedAction::Pause => "pause",
        SeedAction::Remove => "remove",
    };
    format!("stop at {}, then {then}", parts.join(" or "))
}

impl App {
    /// Which list menu items apply to the selection.
    pub fn push_menu_state(&self, ui: &AppWindow) {
        let rows: Vec<&TorrentRow> = self.list.selected_rows().collect();
        ui.set_one_selected(rows.len() == 1 && !rows[0].pending);
        ui.set_can_recheck(
            !rows.is_empty()
                && rows
                    .iter()
                    .all(|r| !r.pending && r.status != Status::Checking),
        );
        ui.set_can_reannounce(rows.iter().any(|r| {
            !r.pending
                && matches!(
                    r.status,
                    Status::Downloading | Status::Seeding | Status::Stalled
                )
        }));
    }

    /// Per-torrent caps from what is kept per torrent; only changes reach the engine.
    pub fn apply_torrent_limits(&mut self, rows: &[TorrentRow]) {
        let engine = self.engine().clone();
        self.applied
            .retain(|id, _| rows.iter().any(|r| r.id == *id));
        for r in rows.iter().filter(|r| !r.pending) {
            let m = self.meta.get(&r.info_hash);
            let want = (
                m.and_then(|m| m.down_limit).and_then(Rate::bytes_per_sec),
                m.and_then(|m| m.up_limit).and_then(Rate::bytes_per_sec),
            );
            let known = self.applied.get(&r.id).copied().unwrap_or((None, None));
            if known != want || (!self.applied.contains_key(&r.id) && want != (None, None)) {
                engine.set_torrent_limits(r.id, want.0, want.1);
                self.applied.insert(r.id, want);
            }
        }
    }

    // ---- Move location ----

    fn move_selected(&mut self, ui: &AppWindow) {
        if self.native_dialog_open {
            return;
        }
        let ids: Vec<usize> = self
            .list
            .selected_rows()
            .filter(|r| !r.pending)
            .map(|r| r.id)
            .collect();
        let Some(&first) = ids.first() else { return };
        let start = save_dir(self.engine(), first).unwrap_or_default();
        self.native_dialog_open = true;
        let _ = ui;
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title("Move to")
                .set_directory(start)
                .pick_folder();
            with_app_later(move |app, ui| {
                app.native_dialog_open = false;
                if let Some(dir) = picked {
                    for id in ids {
                        app.move_torrent(ui, id, &dir);
                    }
                }
            });
        });
    }

    /// Move one torrent's files into `dir` (into its own folder there, if it has one).
    pub fn move_torrent(&mut self, ui: &AppWindow, id: usize, dir: &Path) {
        let engine = self.engine().clone();
        let Some(to) = target_folder(&engine, id, dir) else {
            return;
        };
        if engine.output_folder(id).as_deref() == Some(to.as_path()) || !self.moving.insert(id) {
            return;
        }
        self.notice(ui, "Moving the files…".into());
        engine.relocate(id, to, move |result| {
            with_app_later(move |app, ui| {
                app.moving.remove(&id);
                // A new copy of the torrent: its own caps go on again.
                app.applied.remove(&id);
                match result {
                    Ok(_) => app.notice(ui, "Moved.".into()),
                    Err(e) => app.notice(
                        ui,
                        format!(
                            "Could not move the files: {}",
                            membrane_core::friendly_error(&format!("{e:#}"))
                        ),
                    ),
                }
                app.refresh(ui);
            })
        });
    }

    // ---- Rename (torrent and file) ----

    fn rename_selected(&mut self, ui: &AppWindow) {
        let Some(r) = self.list.selected_rows().find(|r| !r.pending) else {
            return;
        };
        self.prompt = Some(Prompt::Torrent {
            hash: r.info_hash.clone(),
        });
        let name = r.name.clone();
        open_prompt(
            ui,
            "Rename torrent",
            "Name in the list (files on disk keep theirs)",
            &name,
        );
    }

    fn prompt_confirm(&mut self, ui: &AppWindow, text: &str) {
        let text = text.trim().to_owned();
        match self.prompt.take() {
            None => {}
            Some(Prompt::Torrent { hash }) => {
                // Empty or the torrent's own name: back to the torrent's own name.
                let own = self
                    .engine()
                    .snapshot()
                    .into_iter()
                    .find(|r| r.info_hash == hash)
                    .map(|r| r.name);
                let name =
                    (!text.is_empty() && own.as_deref() != Some(text.as_str())).then_some(text);
                self.meta.edit(&hash, |m| m.name = name);
                self.meta.save();
                self.refresh(ui);
            }
            Some(Prompt::File { id, file }) => {
                let engine = self.engine().clone();
                engine.rename_file(id, file, &text, move |result| {
                    with_app_later(move |app, ui| match result {
                        Ok(()) => {
                            app.applied.remove(&id);
                            app.detail.reload_files();
                            app.refresh(ui);
                        }
                        Err(e) => {
                            // Show why in the prompt and let the user try another name.
                            app.prompt = Some(Prompt::File { id, file });
                            ui.set_prompt_hint(
                                format!(
                                    "Could not rename: {}",
                                    membrane_core::friendly_error(&format!("{e:#}"))
                                )
                                .into(),
                            );
                            ui.set_prompt_open(true);
                        }
                    })
                });
            }
        }
        ui.set_prompt_open(false);
        ui.invoke_focus_list();
    }

    // ---- Torrent options ----

    fn open_options(&mut self, ui: &AppWindow) {
        let Some(r) = self.list.selected_rows().find(|r| !r.pending).cloned() else {
            return;
        };
        let engine = self.engine().clone();
        let Some(dir) = save_dir(&engine, r.id) else {
            return;
        };
        let m = self.meta.get(&r.info_hash).cloned().unwrap_or_default();
        let o = ui.global::<OptionsData>();
        o.set_name(r.name.as_str().into());
        o.set_save_dir(dir.display().to_string().into());
        o.set_save_note(
            if has_own_folder(&engine, r.id) {
                "Changing it moves the torrent's folder there."
            } else {
                "Changing it moves the file there."
            }
            .into(),
        );
        let speed = &self.settings.settings.speed;
        let set_rate = |on: bool, rate: Rate| {
            (
                on,
                number(rate.value),
                unit_index(rate.unit),
                slider_pos(rate),
            )
        };
        let (on, v, u, p) = set_rate(
            m.down_limit.is_some(),
            m.down_limit.unwrap_or(if speed.down_on {
                speed.down
            } else {
                Rate::mb(1.0)
            }),
        );
        o.set_down_on(on);
        o.set_down_value(v.into());
        o.set_down_unit(u);
        o.set_down_pos(p);
        let (on, v, u, p) = set_rate(
            m.up_limit.is_some(),
            m.up_limit.unwrap_or(if speed.up_on {
                speed.up
            } else {
                Rate::kb(500.0)
            }),
        );
        o.set_up_on(on);
        o.set_up_value(v.into());
        o.set_up_unit(u);
        o.set_up_pos(p);
        let global = &self.settings.settings.seeding;
        o.set_seed_global(seeding_text(global).into());
        let own = m.seeding.clone();
        o.set_seed_mode(i32::from(own.is_some()));
        let s = own.unwrap_or_else(|| global.clone());
        o.set_seed_ratio(if s.ratio > 0.0 {
            number(s.ratio).into()
        } else {
            SharedString::new()
        });
        o.set_seed_days(if s.days > 0.0 {
            number(s.days).into()
        } else {
            SharedString::new()
        });
        o.set_seed_then(i32::from(s.then == SeedAction::Remove));
        o.set_in_order(engine.sequential(r.id));
        self.options_for = Some(OptionsFor {
            id: r.id,
            hash: r.info_hash.clone(),
            save_dir: dir,
        });
        ui.set_options_open(true);
    }

    fn browse_options_folder(&mut self, ui: &AppWindow) {
        if self.native_dialog_open {
            return;
        }
        self.native_dialog_open = true;
        let start = PathBuf::from(ui.global::<OptionsData>().get_save_dir().as_str());
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title("Save torrent to")
                .set_directory(start)
                .pick_folder();
            with_app_later(move |app, ui| {
                app.native_dialog_open = false;
                if let Some(p) = picked
                    && ui.get_options_open()
                {
                    ui.global::<OptionsData>()
                        .set_save_dir(p.display().to_string().into());
                }
            });
        });
    }

    fn save_options(&mut self, ui: &AppWindow) {
        let Some(target) = self.options_for.take() else {
            return;
        };
        let o = ui.global::<OptionsData>();
        let rate = |on: bool, text: SharedString, unit: i32| {
            on.then(|| read_rate(&text, unit, Rate::kb(0.0)))
                .filter(|r| r.value > 0.0)
        };
        let down = rate(o.get_down_on(), o.get_down_value(), o.get_down_unit());
        let up = rate(o.get_up_on(), o.get_up_value(), o.get_up_unit());
        let seeding = (o.get_seed_mode() == 1).then(|| {
            let num = |t: SharedString| {
                if t.trim().is_empty() {
                    0.0
                } else {
                    parse_number(&t).unwrap_or(0.0).max(0.0)
                }
            };
            Seeding {
                ratio: num(o.get_seed_ratio()),
                days: num(o.get_seed_days()),
                then: if o.get_seed_then() == 1 {
                    SeedAction::Remove
                } else {
                    SeedAction::Pause
                },
            }
        });
        self.meta.edit(&target.hash, |m| {
            // A new goal may be reached again.
            if m.seeding != seeding {
                m.goal_done = false;
            }
            m.down_limit = down;
            m.up_limit = up;
            m.seeding = seeding;
        });
        self.meta.save();
        let rows = self.local().all().to_vec();
        self.apply_torrent_limits(&rows);
        let engine = self.engine().clone();
        if engine.sequential(target.id) != o.get_in_order() {
            engine.set_sequential(target.id, o.get_in_order());
        }

        let dir_text = o.get_save_dir().trim().to_owned();
        let dir = PathBuf::from(&dir_text);
        ui.set_options_open(false);
        ui.invoke_focus_list();
        if !dir_text.is_empty() && !crate::paths::same_folder(&dir, &target.save_dir) {
            self.move_torrent(ui, target.id, &dir);
        }
    }

    // ---- Create .torrent file (from a torrent in the list) ----

    fn export_selected(&mut self, ui: &AppWindow) {
        if self.native_dialog_open {
            return;
        }
        let Some(r) = self.list.selected_rows().find(|r| !r.pending).cloned() else {
            return;
        };
        let Some(bytes) = self.engine().torrent_file(r.id) else {
            self.notice(ui, "Its file list hasn't arrived yet.".into());
            return;
        };
        let dir = self
            .last_export
            .clone()
            .unwrap_or_else(|| self.default_save_dir());
        let name = format!("{}.torrent", safe_file_name(&r.name));
        self.native_dialog_open = true;
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title("Save the .torrent file")
                .add_filter("Torrent files", &["torrent"])
                .set_directory(dir)
                .set_file_name(name)
                .save_file();
            with_app_later(move |app, ui| {
                app.native_dialog_open = false;
                if let Some(to) = picked {
                    app.save_torrent_file(ui, to, &bytes);
                }
            });
        });
    }

    pub fn save_torrent_file(&mut self, ui: &AppWindow, mut to: PathBuf, bytes: &[u8]) {
        if to.extension().is_none() {
            to.set_extension("torrent");
        }
        self.last_export = to.parent().map(Path::to_owned);
        let file = to
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match std::fs::write(&to, bytes) {
            Ok(()) => self.notice(ui, format!("Saved {file}.")),
            Err(e) => self.notice(
                ui,
                format!(
                    "Could not save {file}: {}",
                    membrane_core::friendly_error(&e.to_string())
                ),
            ),
        }
    }

    // ---- Create torrent ----

    /// The Create torrent page; what was filled in stays until a torrent is made.
    fn open_create(&mut self, ui: &AppWindow) {
        if ui.get_view() != 2 {
            ui.set_view(2);
        }
    }

    /// Back to the list after a torrent was made, ready for the next one.
    fn finish_create(&mut self, ui: &AppWindow) {
        let c = ui.global::<CreateData>();
        for set in [
            CreateData::set_source,
            CreateData::set_source_title,
            CreateData::set_source_info,
            CreateData::set_name,
            CreateData::set_comment,
            CreateData::set_hint,
        ] {
            set(&c, SharedString::new());
        }
        c.set_private(false);
        c.set_piece_size(0);
        c.set_seed(true);
        c.set_piece_auto("Auto".into());
        if ui.get_view() == 2 {
            ui.set_view(0);
            ui.invoke_focus_list();
        }
    }

    /// Stop reading the files; the page keeps what was filled in.
    fn stop_create(&mut self, ui: &AppWindow) {
        self.create.task = None;
        self.create.generation += 1;
        ui.global::<CreateData>().set_busy(false);
    }

    /// A file or folder picked or dropped on the page.
    pub fn set_create_source(&mut self, ui: &AppWindow, path: PathBuf) {
        let c = ui.global::<CreateData>();
        if c.get_busy() {
            return;
        }
        let is_folder = path.is_dir();
        let (files, bytes) = count_files(&path);
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let count = if is_folder {
            format!("{} {} · ", files, if files == 1 { "file" } else { "files" })
        } else {
            String::new()
        };
        c.set_source(path.display().to_string().into());
        c.set_is_folder(is_folder);
        c.set_source_title(title.clone().into());
        c.set_source_info(format!("{count}{} · {}", format::size(bytes), path.display()).into());
        c.set_name(title.into());
        c.set_piece_auto(format!("Auto · {}", piece_label(auto_piece_length(bytes))).into());
        c.set_hint(SharedString::new());
        c.set_hint_is_error(false);
    }

    fn browse_create(&mut self, ui: &AppWindow, folder: bool) {
        if self.native_dialog_open {
            return;
        }
        self.native_dialog_open = true;
        let _ = ui;
        std::thread::spawn(move || {
            let d = rfd::FileDialog::new().set_title(if folder {
                "Folder to share"
            } else {
                "File to share"
            });
            let picked = if folder {
                d.pick_folder()
            } else {
                d.pick_file()
            };
            with_app_later(move |app, ui| {
                app.native_dialog_open = false;
                if let Some(p) = picked {
                    app.set_create_source(ui, p);
                }
            });
        });
    }

    /// Create pressed: ask where the .torrent file goes, then make it.
    fn pick_torrent_file(&mut self, ui: &AppWindow) {
        if self.native_dialog_open {
            return;
        }
        let c = ui.global::<CreateData>();
        let source = PathBuf::from(c.get_source().trim());
        if !source.exists() {
            c.set_hint("That file or folder doesn't exist.".into());
            c.set_hint_is_error(true);
            return;
        }
        let name = source
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "new".into());
        let dir = source.parent().map(Path::to_owned).unwrap_or_default();
        self.native_dialog_open = true;
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title("Save the .torrent file")
                .add_filter("Torrent files", &["torrent"])
                .set_directory(dir)
                .set_file_name(format!("{name}.torrent"))
                .save_file();
            with_app_later(move |app, ui| {
                app.native_dialog_open = false;
                if let Some(to) = picked {
                    app.start_create(ui, source, to);
                }
            });
        });
    }

    fn start_create(&mut self, ui: &AppWindow, source: PathBuf, mut save_to: PathBuf) {
        if save_to.extension().is_none() {
            save_to.set_extension("torrent");
        }
        let c = ui.global::<CreateData>();
        let trackers: Vec<String> = c
            .get_trackers()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect();
        if let Some(bad) = trackers.iter().find(|t| {
            !(t.starts_with("udp://") || t.starts_with("http://") || t.starts_with("https://"))
        }) {
            c.set_hint(
                format!(
                    "Not a tracker address: {bad}. It starts with udp://, http:// or https://."
                )
                .into(),
            );
            c.set_hint_is_error(true);
            return;
        }
        let comment = c.get_comment().trim().to_owned();
        let name = c.get_name().trim().to_owned();
        let req = CreateRequest {
            path: source.clone(),
            trackers,
            private: c.get_private(),
            comment: (!comment.is_empty()).then_some(comment),
            // A single file is seeded under its own name, so only a folder's can change.
            name: (c.get_is_folder() && !name.is_empty()).then_some(name),
            piece_length: Some(match c.get_piece_size() {
                1 => 256 << 10,
                2 => 1 << 20,
                3 => 4 << 20,
                4 => 16 << 20,
                _ => auto_piece_length(folder_size(&source)),
            }),
            save_to,
            seed: c.get_seed(),
        };
        let seed = req.seed;
        self.create.generation += 1;
        let generation = self.create.generation;
        self.create.progress = Arc::new(AtomicU64::new(0));
        self.create.total = folder_size(&source);
        self.create.started = Some(std::time::Instant::now());
        c.set_busy(true);
        c.set_progress(0.0);
        c.set_progress_label(format!("0 B of {}", format::size(self.create.total)).into());
        c.set_eta(SharedString::new());
        self.create.task = Some(self.engine().create_torrent(
            req,
            self.create.progress.clone(),
            move |result| {
                with_app_later(move |app, ui| {
                    if generation != app.create.generation {
                        return;
                    }
                    app.create.task = None;
                    let c = ui.global::<CreateData>();
                    c.set_busy(false);
                    match result {
                        Ok(path) => {
                            let file = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            app.finish_create(ui);
                            app.notice(
                                ui,
                                if seed {
                                    format!("Saved {file} and started seeding it.")
                                } else {
                                    format!("Saved {file}.")
                                },
                            );
                            after(Duration::from_millis(250), |app, ui| app.refresh(ui));
                        }
                        Err(e) => {
                            c.set_hint(
                                format!(
                                    "Could not create it: {}",
                                    membrane_core::friendly_error(&format!("{e:#}"))
                                )
                                .into(),
                            );
                            c.set_hint_is_error(true);
                        }
                    }
                })
            },
        ));
        self.tick_create(ui, generation);
    }

    fn tick_create(&mut self, ui: &AppWindow, generation: u64) {
        if generation != self.create.generation || self.create.task.is_none() {
            return;
        }
        let done = self.create.progress.load(Ordering::Relaxed);
        let total = self.create.total.max(1);
        let c = ui.global::<CreateData>();
        c.set_progress((done as f64 / total as f64) as f32);
        c.set_progress_label(
            format!(
                "{} of {}",
                format::size(done),
                format::size(self.create.total)
            )
            .into(),
        );
        let elapsed = self
            .create
            .started
            .map_or(0.0, |t| t.elapsed().as_secs_f64());
        c.set_eta(if done > 0 && elapsed > 1.0 {
            let left = (total.saturating_sub(done)) as f64 * elapsed / done as f64;
            format!(
                "about {} left",
                format::eta(Duration::from_secs(left as u64))
            )
            .into()
        } else {
            SharedString::new()
        });
        after(Duration::from_millis(200), move |app, ui| {
            app.tick_create(ui, generation)
        });
    }
}

/// The piece size "Auto" picks: about 1,500 pieces, from 256 KiB to 16 MiB.
fn auto_piece_length(bytes: u64) -> u32 {
    let mut piece: u32 = 256 << 10;
    while piece < (16 << 20) && bytes / piece as u64 > 1500 {
        piece *= 2;
    }
    piece
}

/// A piece size in the units the size picker shows: "256 KB", "2 MB".
fn piece_label(bytes: u32) -> String {
    if bytes >= 1 << 20 {
        format!("{} MB", bytes >> 20)
    } else {
        format!("{} KB", bytes >> 10)
    }
}

/// Files and bytes in a file, or in all files under a folder.
fn count_files(path: &Path) -> (u64, u64) {
    if path.is_file() {
        return (1, path.metadata().map(|m| m.len()).unwrap_or(0));
    }
    let (mut files, mut total) = (0, 0);
    let mut stack = vec![path.to_owned()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(e.path()),
                Ok(t) if t.is_file() => {
                    files += 1;
                    total += e.metadata().map(|m| m.len()).unwrap_or(0);
                }
                _ => {}
            }
        }
    }
    (files, total)
}

/// Bytes in a file, or in all files under a folder.
fn folder_size(path: &Path) -> u64 {
    if path.is_file() {
        return path.metadata().map(|m| m.len()).unwrap_or(0);
    }
    let mut total = 0;
    let mut stack = vec![path.to_owned()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(e.path()),
                Ok(t) if t.is_file() => total += e.metadata().map(|m| m.len()).unwrap_or(0),
                _ => {}
            }
        }
    }
    total
}

/// A torrent name as a file name: characters Windows or Linux refuse become "_".
fn safe_file_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let s = s.trim_end_matches(['.', ' ']).trim();
    if s.is_empty() {
        "torrent".into()
    } else {
        s.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::safe_file_name;

    #[test]
    fn file_names_are_safe() {
        assert_eq!(
            safe_file_name("Starfall: Live / 2024?"),
            "Starfall_ Live _ 2024_"
        );
        assert_eq!(safe_file_name("Moonforge..."), "Moonforge");
        assert_eq!(safe_file_name("  "), "torrent");
    }
}
