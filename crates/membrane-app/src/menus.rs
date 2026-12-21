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

use crate::view::{CreateFile, ModelRc, SharedString, VecModel};
use membrane_core::{
    CreateRequest, Engine, PreviewTask, Priority, Status, TorrentRow, TorrentVersion,
};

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
    /// The .torrent file just made, for Show in folder.
    done_path: Option<PathBuf>,
    /// Its info hash, to find it in the list.
    done_hash: Option<String>,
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
                o.set_down_value(number(r.value));
                o.set_down_unit(unit_index(r.unit));
                o.set_down_pos(slider_pos(r));
            } else {
                o.set_up_on(true);
                o.set_up_value(number(r.value));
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
    // Seeding right away is on until switched off; nothing made yet.
    c.set_seed(true);
    c.set_piece_auto("Auto".into());
    c.set_done_id(-1);
    c.on_browse_file(|| with_app(|app, ui| app.browse_create(ui, false)));
    c.on_browse_folder(|| with_app(|app, ui| app.browse_create(ui, true)));
    c.on_create(|| with_app(|app, ui| app.pick_torrent_file(ui)));
    c.on_stop(|| with_app(|app, ui| app.stop_create(ui)));
    c.on_browse_save(|| with_app(|app, ui| app.browse_create_save(ui)));
    c.on_clear(|| with_app(|app, ui| app.clear_create(ui)));
    c.on_show_in_folder(|| with_app(|app, _| app.show_created()));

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
            4 => Priority::Max,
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
                            ui.set_prompt_hint(format!(
                                "Could not rename: {}",
                                membrane_core::friendly_error(&format!("{e:#}"))
                            ));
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
        o.set_save_dir(dir.display().to_string());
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
        o.set_down_value(v);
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
        o.set_up_value(v);
        o.set_up_unit(u);
        o.set_up_pos(p);
        let global = &self.settings.settings.seeding;
        o.set_seed_global(seeding_text(global));
        let own = m.seeding.clone();
        o.set_seed_mode(i32::from(own.is_some()));
        let s = own.unwrap_or_else(|| global.clone());
        o.set_seed_ratio(if s.ratio > 0.0 {
            number(s.ratio)
        } else {
            SharedString::new()
        });
        o.set_seed_days(if s.days > 0.0 {
            number(s.days)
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
                        .set_save_dir(p.display().to_string());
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

    /// Start over / Create another: an empty page, ready for the next one. Trackers, Private,
    /// piece size and seeding stay, since the next torrent often goes to the same place.
    fn clear_create(&mut self, ui: &AppWindow) {
        if self.create.task.is_some() {
            return;
        }
        let c = ui.global::<CreateData>();
        for set in [
            CreateData::set_source,
            CreateData::set_source_title,
            CreateData::set_source_info,
            CreateData::set_name,
            CreateData::set_comment,
            CreateData::set_hint,
            CreateData::set_save_dir,
            CreateData::set_done_file,
            CreateData::set_done_note,
            CreateData::set_magnet,
            // Web seeds point at these files: the next torrent needs its own.
            CreateData::set_web_seeds,
        ] {
            set(&c, SharedString::new());
        }
        c.set_hint_is_error(false);
        c.set_piece_auto("Auto".into());
        c.set_bytes(0.0);
        c.set_files(ModelRc::default());
        c.set_file_count(0);
        c.set_done(false);
        c.set_done_id(-1);
        self.create.done_path = None;
        self.create.done_hash = None;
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
        if c.get_done() {
            self.clear_create(ui);
        }
        let is_folder = path.is_dir();
        let files = list_files(&path);
        let bytes: u64 = files.iter().map(|f| f.1).sum();
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let count = if is_folder {
            format!(
                "{} {} · ",
                files.len(),
                if files.len() == 1 { "file" } else { "files" }
            )
        } else {
            String::new()
        };
        c.set_source(path.display().to_string());
        c.set_is_folder(is_folder);
        c.set_source_title(title.clone());
        c.set_source_info(format!(
            "{count}{} · {}",
            format::size(bytes),
            path.display()
        ));
        c.set_name(title);
        c.set_bytes(bytes as f64);
        c.set_piece_auto(format!("Auto · {}", piece_label(auto_piece_length(bytes))));
        c.set_file_count(files.len() as i32);
        let biggest = files.first().map_or(1, |f| f.1.max(1));
        let rows: Vec<CreateFile> = if is_folder {
            files
                .iter()
                .take(MAX_LISTED)
                .map(|(p, len)| CreateFile {
                    path: p.clone(),
                    size: format::size(*len),
                    share: (*len as f64 / biggest as f64) as f32,
                })
                .collect()
        } else {
            Vec::new()
        };
        c.set_files(ModelRc::new(VecModel::from(rows)));
        // The .torrent goes next to what is shared, unless another folder is picked.
        c.set_save_dir(
            path.parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
        );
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

    /// Change… beside "Save the .torrent to".
    fn browse_create_save(&mut self, ui: &AppWindow) {
        if self.native_dialog_open {
            return;
        }
        let start = PathBuf::from(ui.global::<CreateData>().get_save_dir().as_str());
        self.native_dialog_open = true;
        std::thread::spawn(move || {
            let mut d = rfd::FileDialog::new().set_title("Save the .torrent file in");
            if start.is_dir() {
                d = d.set_directory(start);
            }
            let picked = d.pick_folder();
            with_app_later(move |app, ui| {
                app.native_dialog_open = false;
                if let Some(p) = picked {
                    ui.global::<CreateData>()
                        .set_save_dir(p.display().to_string());
                }
            });
        });
    }

    /// Create pressed: the .torrent goes in the chosen folder, named after the torrent.
    fn pick_torrent_file(&mut self, ui: &AppWindow) {
        let c = ui.global::<CreateData>();
        if c.get_busy() {
            return;
        }
        let source = PathBuf::from(c.get_source().trim());
        if !source.exists() {
            c.set_hint("That file or folder doesn't exist any more.".into());
            c.set_hint_is_error(true);
            return;
        }
        let dir_text = c.get_save_dir().trim().to_owned();
        let dir = if dir_text.is_empty() {
            source.parent().map(Path::to_owned).unwrap_or_default()
        } else {
            PathBuf::from(dir_text)
        };
        if !dir.is_dir() {
            c.set_hint(format!("The folder {} doesn't exist.", dir.display()));
            c.set_hint_is_error(true);
            return;
        }
        let name = c.get_name().trim().to_owned();
        let base = if c.get_is_folder() && !name.is_empty() {
            name
        } else {
            source
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "new".into())
        };
        let to = free_torrent_path(&dir, &safe_file_name(&base));
        self.start_create(ui, source, to);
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
        if let Some(bad) = trackers.iter().find(|t| !is_tracker(t)) {
            c.set_hint(format!(
                "Not a tracker address: {bad}. It starts with udp://, http:// or https://."
            ));
            c.set_hint_is_error(true);
            return;
        }
        let web_seeds: Vec<String> = c
            .get_web_seeds()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect();
        if let Some(bad) = web_seeds.iter().find(|w| !is_web_seed(w)) {
            c.set_hint(format!(
                "Not a web seed address: {bad}. It starts with http:// or https://."
            ));
            c.set_hint_is_error(true);
            return;
        }
        let comment = c.get_comment().trim().to_owned();
        let name = c.get_name().trim().to_owned();
        let req = CreateRequest {
            version: membrane_core::TorrentVersion::Hybrid,
            path: source.clone(),
            trackers: trackers.clone(),
            web_seeds,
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
        let piece = req.piece_length.unwrap_or(1 << 20);
        self.create.generation += 1;
        let generation = self.create.generation;
        self.create.progress = Arc::new(AtomicU64::new(0));
        self.create.total = folder_size(&source);
        self.create.started = Some(std::time::Instant::now());
        c.set_hint(SharedString::new());
        c.set_hint_is_error(false);
        c.set_busy(true);
        c.set_progress(0.0);
        c.set_progress_label(format!("0 B of {}", format::size(self.create.total)));
        c.set_eta(SharedString::new());
        let total = self.create.total;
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
                            app.create_done(ui, &path, &trackers, seed, total, piece);
                            after(Duration::from_millis(250), |app, ui| app.refresh(ui));
                        }
                        Err(e) => {
                            c.set_hint(format!(
                                "Could not create it: {}",
                                membrane_core::friendly_error(&format!("{e:#}"))
                            ));
                            c.set_hint_is_error(true);
                        }
                    }
                })
            },
        ));
        self.tick_create(ui, generation);
    }

    /// The torrent is made: the page shows where it went, its magnet link and what's next.
    fn create_done(
        &mut self,
        ui: &AppWindow,
        path: &Path,
        trackers: &[String],
        seed: bool,
        total: u64,
        piece: u32,
    ) {
        let c = ui.global::<CreateData>();
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let dir = path
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let summary = std::fs::read(path)
            .ok()
            .and_then(|b| membrane_core::torrent_summary(&b).ok());
        let pieces = summary
            .as_ref()
            .map_or(total.div_ceil(piece.max(1) as u64), |s| {
                s.piece_count as u64
            });
        let mut note = format!("In {dir}");
        if seed {
            note.push_str(" · seeding from the files where they are");
        }
        note.push_str(&format!(
            " · {} pieces of {}",
            thousands(pieces),
            piece_label(piece)
        ));
        let magnet = summary.as_ref().map_or_else(String::new, |s| {
            let enc = url_encode;
            let mut link = format!("magnet:?xt=urn:btih:{}&dn={}", s.info_hash, enc(&s.name));
            for t in trackers {
                link.push_str("&tr=");
                link.push_str(&enc(t));
            }
            link
        });
        self.create.done_path = Some(path.to_owned());
        self.create.done_hash = summary.map(|s| s.info_hash);
        c.set_done_file(file);
        c.set_done_note(note);
        c.set_magnet(magnet);
        c.set_done_id(-1);
        c.set_done(true);
        if seed {
            self.find_created(ui, 0);
        }
    }

    /// Looks for the new torrent in the list, for Show in list; it shows up after a moment.
    fn find_created(&mut self, ui: &AppWindow, tries: u32) {
        let Some(hash) = self.create.done_hash.clone() else {
            return;
        };
        let c = ui.global::<CreateData>();
        if !c.get_done() {
            return;
        }
        if let Some(r) = self.local().all().iter().find(|r| r.info_hash == hash) {
            c.set_done_id(r.id as i32);
        } else if tries < 20 {
            after(Duration::from_millis(500), move |app, ui| {
                app.find_created(ui, tries + 1)
            });
        }
    }

    fn show_created(&mut self) {
        if let Some(p) = &self.create.done_path {
            open::reveal(p);
        }
    }

    fn tick_create(&mut self, ui: &AppWindow, generation: u64) {
        if generation != self.create.generation || self.create.task.is_none() {
            return;
        }
        let done = self.create.progress.load(Ordering::Relaxed);
        let total = self.create.total.max(1);
        let c = ui.global::<CreateData>();
        c.set_progress((done as f64 / total as f64) as f32);
        c.set_progress_label(format!(
            "{} of {}",
            format::size(done),
            format::size(self.create.total)
        ));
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
        } else {
            SharedString::new()
        });
        after(Duration::from_millis(200), move |app, ui| {
            app.tick_create(ui, generation)
        });
    }
}

/// Files listed under "What to share"; the rest are counted only.
const MAX_LISTED: usize = 200;

/// Every file in a folder (path inside it, "/" between folders) with its size, biggest
/// first; a single file is listed by its name.
fn list_files(path: &Path) -> Vec<(String, u64)> {
    if path.is_file() {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        return vec![(name, path.metadata().map(|m| m.len()).unwrap_or(0))];
    }
    let mut out = Vec::new();
    let mut stack = vec![path.to_owned()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(e.path()),
                Ok(t) if t.is_file() => {
                    let p = e.path();
                    let rel = p
                        .strip_prefix(path)
                        .unwrap_or(&p)
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("/");
                    out.push((rel, e.metadata().map(|m| m.len()).unwrap_or(0)));
                }
                _ => {}
            }
        }
    }
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// "name.torrent" in `dir`, or "name (2).torrent" and so on when that is taken.
fn free_torrent_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(format!("{name}.torrent"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{name} ({n}).torrent")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

/// A tracker address Create accepts: udp://, http:// or https:// and something after it.
fn is_tracker(t: &str) -> bool {
    ["udp://", "http://", "https://"]
        .iter()
        .any(|s| t.len() > s.len() && t[..s.len()].eq_ignore_ascii_case(s))
}

fn is_web_seed(t: &str) -> bool {
    ["http://", "https://"]
        .iter()
        .any(|s| t.len() > s.len() && t[..s.len()].eq_ignore_ascii_case(s))
}

/// 1,248 with thousands separated.
fn thousands(n: u64) -> String {
    let d = n.to_string();
    let mut out = String::new();
    for (i, ch) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Percent-encodes a magnet link value.
fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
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
    use super::{is_tracker, safe_file_name, url_encode};

    #[test]
    fn trackers_and_magnet_values() {
        assert!(is_tracker("udp://tracker.moonforge.example:6969"));
        assert!(is_tracker("HTTPS://torrent.moonforge.example/announce"));
        assert!(!is_tracker("tracker.moonforge.example:6969"));
        assert!(!is_tracker("udp://"));
        assert_eq!(url_encode("Starfall Field/1"), "Starfall+Field%2F1");
    }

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

// ---- Right-click menus of the list and the Files page ----

/// What the torrent list's right-click menu needs that its rows don't say.
#[derive(Debug, Default, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct TorrentMenu {
    /// Torrents it acts on.
    pub count: usize,
    /// Their size together.
    pub size: String,
    /// Pieces in order: -1 when every one is finished, 0 off, 1 on, 2 some.
    pub in_order: i32,
    /// What its own settings change ("ratio 3 · ↑ 1 MB/s"), empty for none or several.
    pub settings: String,
    /// Trackers of the one torrent.
    pub trackers: usize,
    /// Move to: the favourite folders, then where they are now if that is none of them.
    pub folders: Vec<MenuFolder>,
    /// Another Membrane's list: only Pause, Resume and Remove work.
    pub remote: bool,
}

#[derive(Debug, Default, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct MenuFolder {
    pub path: String,
    pub label: String,
    pub detail: String,
    /// "212 GB free", empty when the drive can't be read.
    pub free: String,
    pub favorite: bool,
    /// Every torrent it acts on is saved here.
    pub here: bool,
}

/// What the Files page's right-click menu says of the picked lines.
#[derive(Debug, Default, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct FileMenu {
    pub lines: usize,
    pub files: usize,
    pub size: String,
    /// Some of it is on disk.
    pub on_disk: bool,
    /// All of it is downloaded.
    pub done: bool,
    /// 0 High, 1 Normal, 2 Skip, 3 mixed, 4 Max (as the tree lines).
    pub priority: i32,
    pub remote: bool,
}

fn settings_hint(m: &crate::rules::TorrentMeta) -> String {
    let mut parts = Vec::new();
    if let Some(s) = &m.seeding {
        if s.ratio > 0.0 {
            parts.push(format!("ratio {}", number(s.ratio)));
        }
        if s.days > 0.0 {
            parts.push(format!("{} days", number(s.days)));
        }
    }
    let rate = |r: Rate| {
        format!(
            "{} {}",
            number(r.value),
            match r.unit {
                crate::settings::RateUnit::Kb => "KB/s",
                crate::settings::RateUnit::Mb => "MB/s",
            }
        )
    };
    if let Some(r) = m.down_limit {
        parts.push(format!("↓ {}", rate(r)));
    }
    if let Some(r) = m.up_limit {
        parts.push(format!("↑ {}", rate(r)));
    }
    parts.join(" · ")
}

impl App {
    /// Right-click on a row: it becomes the selection unless it is in it, then what the
    /// menu needs to know.
    pub fn torrent_menu(&mut self, ui: &AppWindow, id: usize) -> TorrentMenu {
        self.list.press_for_menu(id);
        self.push_list(ui);
        let rows: Vec<TorrentRow> = self.list.selected_rows().cloned().collect();
        let remote = self.viewing.is_some();
        let mut menu = TorrentMenu {
            count: rows.len(),
            size: format::size(rows.iter().map(|r| r.total_bytes).sum()),
            in_order: -1,
            remote,
            ..Default::default()
        };
        if remote || rows.is_empty() {
            return menu;
        }
        let engine = self.engine().clone();
        let unfinished: Vec<&TorrentRow> = rows
            .iter()
            .filter(|r| !r.pending && (r.total_bytes == 0 || r.done_bytes < r.total_bytes))
            .collect();
        if !unfinished.is_empty() {
            let on = unfinished
                .iter()
                .filter(|r| engine.sequential(r.id))
                .count();
            menu.in_order = match on {
                0 => 0,
                n if n == unfinished.len() => 1,
                _ => 2,
            };
        }
        if let [one] = rows.as_slice() {
            menu.trackers = one.trackers.len();
            if let Some(m) = self.meta.get(&one.info_hash) {
                menu.settings = settings_hint(m);
            }
        }
        let dirs: Vec<PathBuf> = rows
            .iter()
            .filter(|r| !r.pending)
            .filter_map(|r| save_dir(&engine, r.id))
            .collect();
        let here =
            |p: &Path| !dirs.is_empty() && dirs.iter().all(|d| crate::paths::same_folder(d, p));
        let free = |p: &Path| {
            crate::paths::free_space(p)
                .map(|f| format!("{} free", format::size(f)))
                .unwrap_or_default()
        };
        let labels = crate::paths::favorite_labels(&self.favorites.list);
        for (p, label) in self.favorites.list.iter().zip(labels) {
            menu.folders.push(MenuFolder {
                path: p.display().to_string(),
                label,
                detail: p.display().to_string(),
                free: free(p),
                favorite: true,
                here: here(p),
            });
        }
        if let Some(d) = dirs.first()
            && here(d)
            && !self.favorites.contains(d)
        {
            menu.folders.push(MenuFolder {
                path: d.display().to_string(),
                label: d
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| d.display().to_string()),
                detail: d.display().to_string(),
                free: free(d),
                favorite: false,
                here: true,
            });
        }
        menu
    }

    /// Move to: a folder from the menu.
    pub fn move_selected_to(&mut self, ui: &AppWindow, dir: &Path) {
        if dir.as_os_str().is_empty() || !self.local_only(ui) {
            return;
        }
        let ids: Vec<usize> = self
            .list
            .selected_rows()
            .filter(|r| !r.pending)
            .map(|r| r.id)
            .collect();
        for id in ids {
            self.move_torrent(ui, id, dir);
        }
    }

    /// Pieces in order for every selected unfinished torrent.
    pub fn sequential_selected(&mut self, ui: &AppWindow, on: bool) {
        if !self.local_only(ui) {
            return;
        }
        let engine = self.engine().clone();
        for r in self.list.selected_rows().filter(|r| !r.pending) {
            engine.set_sequential(r.id, on);
        }
    }

    /// Magnet links of the selected torrents, one per line.
    pub fn magnet_links(&mut self, ui: &AppWindow) -> String {
        if !self.local_only(ui) {
            return String::new();
        }
        let engine = self.engine().clone();
        let links: Vec<String> = self
            .list
            .selected_rows()
            .filter(|r| !r.pending)
            .filter_map(|r| engine.magnet_link(r.id, TorrentVersion::Hybrid))
            .collect();
        match links.len() {
            0 => {}
            1 => self.notice(ui, "Magnet link copied.".into()),
            n => self.notice(ui, format!("{n} magnet links copied.")),
        }
        links.join("\n")
    }

    /// The Info page's Magnet link row: the selected torrent's link with both hashes
    /// ("both"), or a hybrid's v1 or v2 hash alone ("v1", "v2").
    pub fn magnet_link(&mut self, ui: &AppWindow, which: &str) -> String {
        if !self.local_only(ui) {
            return String::new();
        }
        let hashes = match which {
            "v1" => TorrentVersion::V1,
            "v2" => TorrentVersion::V2,
            _ => TorrentVersion::Hybrid,
        };
        let Some(id) = self.list.selected_rows().find(|r| !r.pending).map(|r| r.id) else {
            return String::new();
        };
        let link = self.engine().magnet_link(id, hashes).unwrap_or_default();
        if !link.is_empty() {
            self.notice(ui, "Magnet link copied.".into());
        }
        link
    }

    /// Right-click on a Files page line: it becomes the selection unless it is in it.
    pub fn file_menu(&mut self, ui: &AppWindow, line: usize) -> FileMenu {
        let d = ui.global::<DetailData>();
        self.detail.select_for_menu(line, &d);
        let (files, bytes, done, priority) = self.detail.selection_summary();
        FileMenu {
            lines: d.get_files_picked().max(0) as usize,
            files,
            size: format::size(bytes),
            on_disk: done > 0,
            done: bytes > 0 && done >= bytes,
            priority: match priority {
                Some(Priority::High) => 0,
                Some(Priority::Normal) => 1,
                Some(Priority::Skip) => 2,
                None => 3,
                Some(Priority::Max) => 4,
            },
            remote: self.viewing.is_some(),
        }
    }

    /// Where the picked Files page lines are on disk, one per line.
    pub fn file_paths(&mut self, ui: &AppWindow) -> String {
        let Some((id, anchors)) = self.detail.selected_anchors() else {
            return String::new();
        };
        let engine = self.engine().clone();
        let paths: Vec<String> = anchors
            .into_iter()
            .filter_map(|(file, hops)| {
                let p = engine.local_path(id, Some(file))?;
                Some(p.ancestors().nth(hops)?.display().to_string())
            })
            .collect();
        match paths.len() {
            0 => {}
            1 => self.notice(ui, "Path copied.".into()),
            n => self.notice(ui, format!("{n} paths copied.")),
        }
        paths.join("\n")
    }
}

/// What the Remove dialog lists: the torrents, where their files are and what is on disk.
#[derive(Debug, Default, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct RemoveInfo {
    pub rows: Vec<RemoveRow>,
    /// Bytes on disk, all of them together.
    pub disk: String,
    /// "drive D", "drives D and F"; empty when unknown.
    pub drives: String,
    pub seeding: usize,
    pub private: usize,
    pub unfinished: usize,
    /// The one torrent's percentage, for "It isn't finished: 62% downloaded".
    pub percent: String,
}

#[derive(Debug, Default, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct RemoveRow {
    pub name: String,
    pub path: String,
    /// "1.9 GB", "864 MB of 1.6 GB", "nothing yet".
    pub size: String,
    pub folder: bool,
}

impl App {
    pub fn remove_info(&self) -> RemoveInfo {
        let rows: Vec<&TorrentRow> = self
            .list
            .selected_rows()
            .filter(|r| self.remove_ids.is_empty() || self.remove_ids.contains(&r.id))
            .collect();
        let local = self.viewing.is_none();
        let engine = local.then(|| self.engine().clone());
        let path = |r: &TorrentRow| {
            engine
                .as_ref()
                .and_then(|e| e.local_path(r.id, None))
                .unwrap_or_else(|| r.folder.clone())
        };
        let mut drives: Vec<String> = rows
            .iter()
            .filter_map(|r| {
                let p = path(r);
                let s = p.to_string_lossy();
                let b = s.as_bytes();
                (b.len() >= 2 && b[1] == b':').then(|| s[..1].to_uppercase())
            })
            .collect();
        drives.sort();
        drives.dedup();
        let done = |r: &TorrentRow| r.total_bytes > 0 && r.done_bytes >= r.total_bytes;
        RemoveInfo {
            rows: rows
                .iter()
                .map(|r| RemoveRow {
                    name: r.name.clone(),
                    path: path(r).display().to_string(),
                    size: if r.pending || r.total_bytes == 0 {
                        "nothing yet".into()
                    } else if done(r) {
                        format::size(r.total_bytes)
                    } else {
                        format!(
                            "{} of {}",
                            format::size(r.done_bytes),
                            format::size(r.total_bytes)
                        )
                    },
                    folder: !matches!(r.shape, membrane_core::Shape::File(_)),
                })
                .collect(),
            disk: format::size(rows.iter().map(|r| r.done_bytes).sum()),
            drives: match drives.as_slice() {
                [] => String::new(),
                [one] => format!("drive {one}"),
                many => format!("drives {}", many.join(" and ")),
            },
            seeding: rows.iter().filter(|r| r.status == Status::Seeding).count(),
            private: rows.iter().filter(|r| r.private).count(),
            unfinished: rows.iter().filter(|r| !r.pending && !done(r)).count(),
            percent: match rows.as_slice() {
                [one] if one.total_bytes > 0 => format!(
                    "{}%",
                    (one.done_bytes as f64 / one.total_bytes as f64 * 100.0).floor()
                ),
                _ => String::new(),
            },
        }
    }
}

/// Actions of the right-click menus that answer with something.
pub fn wire_context_menus(ui: &AppWindow) {
    fn answer<T: serde::Serialize + Default>(
        f: impl FnOnce(&mut App, &AppWindow) -> T,
    ) -> Result<serde_json::Value, String> {
        let mut out = None;
        let mut f = Some(f);
        crate::try_with_app(&mut |app, ui| {
            if let Some(f) = f.take() {
                out = Some(f(app, ui));
            }
        });
        serde_json::to_value(out.unwrap_or_default()).map_err(|e| e.to_string())
    }
    fn args<T: serde::de::DeserializeOwned>(v: serde_json::Value) -> Result<T, String> {
        serde_json::from_value(v).map_err(|e| e.to_string())
    }
    let cb = &ui.props().callbacks;
    cb.register("torrent-menu", |v| {
        let (id,): (i32,) = args(v)?;
        let Ok(id) = usize::try_from(id) else {
            return Ok(serde_json::Value::Null);
        };
        answer(|app, ui| app.torrent_menu(ui, id))
    });
    cb.register("remove-info", |_| answer(|app, _| app.remove_info()));
    cb.register("move-to", |v| {
        let (dir,): (String,) = args(v)?;
        with_app(move |app, ui| app.move_selected_to(ui, Path::new(dir.trim())));
        Ok(serde_json::Value::Null)
    });
    cb.register("sequential-selected", |v| {
        let (on,): (bool,) = args(v)?;
        with_app(move |app, ui| app.sequential_selected(ui, on));
        Ok(serde_json::Value::Null)
    });
    cb.register("magnet-links", |_| answer(|app, ui| app.magnet_links(ui)));
    cb.register("DetailData.magnet-link", |v| {
        let (which,): (String,) = args(v)?;
        answer(move |app, ui| app.magnet_link(ui, &which))
    });
    cb.register("DetailData.file-menu-info", |v| {
        let (line,): (i32,) = args(v)?;
        let line = line.max(0) as usize;
        answer(move |app, ui| app.file_menu(ui, line))
    });
    cb.register("DetailData.file-paths", |_| {
        answer(|app, ui| app.file_paths(ui))
    });
    cb.register("DetailData.file-expand-all", |v| {
        let (line, open): (i32, bool) = args(v)?;
        with_app(move |app, ui| {
            app.detail
                .expand_all(line.max(0) as usize, open, &ui.global::<DetailData>())
        });
        Ok(serde_json::Value::Null)
    });
}
