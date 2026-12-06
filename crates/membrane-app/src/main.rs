//! Membrane desktop app: librqbit behind a Slint window.
//!
//! Usage: `membrane [--dir DOWNLOAD_DIR] [--state STATE_DIR | --no-state] [MAGNET | URL | FILE.torrent]...`
//!
//! Torrents and their progress are saved in the state folder (see `paths::state_dir`) and
//! come back on the next start without a full recheck.
//!
//! Set `MEMBRANE_RSS_LOG=1` to print memory, peers and speeds to stderr every 5 seconds.
//! Set `MEMBRANE_PEERS=ip:port,...` to hand extra peers to every torrent (local swarm testing).
//! Set `MEMBRANE_DOWN_LIMIT` / `MEMBRANE_UP_LIMIT` (bytes per second) to cap speeds.
//! Set `MEMBRANE_THEME=light` or `dark` to override the system theme (until Settings has it).

mod detail_view;
mod format;
mod geo;
mod list;
mod open;
mod paths;
mod tree;

use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use detail_view::DetailView;
use list::{Column, FILTERS, ListState};
use membrane_core::{
    AddRequest, Engine, EngineOptions, Preview, PreviewTask, Priority, Source, Status, TorrentRow,
};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use tree::FileTree;

slint::include_modules!();

/// How long a notice stays at the bottom of the list.
const NOTICE_TIME: Duration = Duration::from_secs(8);

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "warn,membrane=info".into()),
        )
        .init();

    let mut dir: Option<PathBuf> = None;
    let mut state: Option<PathBuf> = paths::state_dir();
    let mut sources = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--dir" => dir = args.next().map(PathBuf::from),
            "--state" => state = args.next().map(PathBuf::from),
            "--no-state" => state = None,
            _ => sources.push(a),
        }
    }
    let dir = dir.unwrap_or_else(paths::default_download_dir);

    let mut opts = EngineOptions::new(&dir);
    opts.state_dir = state.as_ref().map(|s| s.join("session"));
    if let Ok(peers) = std::env::var("MEMBRANE_PEERS") {
        opts.initial_peers = peers
            .split(',')
            .filter_map(|p| p.trim().parse().ok())
            .collect();
    }
    opts.download_limit = std::env::var("MEMBRANE_DOWN_LIMIT")
        .ok()
        .and_then(|v| v.parse().ok());
    opts.upload_limit = std::env::var("MEMBRANE_UP_LIMIT")
        .ok()
        .and_then(|v| v.parse().ok());
    let started = Instant::now();
    let engine = Rc::new(Engine::start(opts)?);
    tracing::info!(
        "engine up with {} saved torrents in {} ms",
        engine.snapshot().len(),
        started.elapsed().as_millis()
    );
    for s in &sources {
        engine.add(s);
    }

    let ui = AppWindow::new()?;
    let app = App {
        engine: engine.clone(),
        list: ListState::default(),
        rows_model: Rc::new(VecModel::default()),
        chips_model: Rc::new(VecModel::default()),
        files_model: Rc::new(VecModel::default()),
        add: AddState::default(),
        last_folder: paths::LastFolder::new(state.as_deref()),
        favorites: paths::FavoriteFolders::new(state.as_deref()),
        favorites_model: Rc::new(VecModel::default()),
        notice_until: None,
        native_dialog_open: false,
        drops: Vec::new(),
        remove_ids: Vec::new(),
        detail: DetailView::default(),
    };
    match std::env::var("MEMBRANE_THEME").as_deref() {
        Ok("dark") => ui.global::<Tokens>().set_dark(true),
        Ok("light") => ui.global::<Tokens>().set_dark(false),
        _ => {}
    }
    app.detail.attach(&ui);
    ui.set_torrents(ModelRc::from(app.rows_model.clone()));
    ui.set_chips(ModelRc::from(app.chips_model.clone()));
    ui.set_add_files(ModelRc::from(app.files_model.clone()));
    ui.set_add_favorites(ModelRc::from(app.favorites_model.clone()));
    APP.with(|a| *a.borrow_mut() = Some((app, ui.as_weak())));
    wire(&ui);
    with_app(|app, ui| app.refresh(ui));

    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_secs(1), || {
        with_app(|app, ui| app.refresh(ui))
    });

    let _rss_timer = rss_logger(engine.clone(), ui.as_weak());

    ui.run()?;
    drop(timer);
    // Drop the UI state (and its engine handle) before the engine shuts down.
    APP.with(|a| a.borrow_mut().take());
    Ok(())
}

thread_local! {
    static APP: RefCell<Option<(App, slint::Weak<AppWindow>)>> = const { RefCell::new(None) };
}

/// Runs `f` with the app state on the UI thread. If the state is busy (a property change
/// called back into us), `f` runs right after the current call instead.
fn with_app(f: impl FnOnce(&mut App, &AppWindow) + 'static) {
    let f = match APP.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return Some(f);
        };
        if let Some((app, ui)) = guard.as_mut()
            && let Some(ui) = ui.upgrade()
        {
            f(app, &ui);
        }
        None
    }) {
        Some(f) => f,
        None => return,
    };
    slint::Timer::single_shot(Duration::ZERO, move || with_app(f));
}

/// Same, from any thread.
fn with_app_later(f: impl FnOnce(&mut App, &AppWindow) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || with_app(f));
}

fn after(delay: Duration, f: impl FnOnce(&mut App, &AppWindow) + 'static) {
    slint::Timer::single_shot(delay, move || with_app(f));
}

fn wire(ui: &AppWindow) {
    ui.on_filter_changed(|i| {
        with_app(move |app, ui| {
            app.list.set_filter(i.max(0) as usize);
            app.push_list(ui);
        })
    });
    ui.on_search_edited(|text| {
        with_app(move |app, ui| {
            app.list.set_search(&text);
            app.push_list(ui);
        })
    });
    ui.on_sort_by(|col| {
        with_app(move |app, ui| {
            if let Some(c) = Column::from_index(col) {
                app.list.click_column(c);
                app.push_list(ui);
            }
        })
    });
    ui.on_row_pressed(|id, ctrl, shift| {
        let Ok(id) = usize::try_from(id) else { return };
        with_app(move |app, ui| {
            app.list.press(id, ctrl, shift);
            app.push_list(ui);
        })
    });
    ui.on_row_opened(|id| {
        let Ok(id) = usize::try_from(id) else { return };
        with_app(move |app, _| {
            if let Some(path) = app.engine.local_path(id, None) {
                open::reveal(&path);
            }
        })
    });
    ui.on_open_folder_selected(|| {
        with_app(|app, _| {
            if let Some(path) = app.list.focused().and_then(|r| app.engine.local_path(r.id, None)) {
                open::reveal(&path);
            }
        })
    });
    ui.on_row_menu(|id| {
        let Ok(id) = usize::try_from(id) else { return };
        with_app(move |app, ui| {
            app.list.press_for_menu(id);
            app.push_list(ui);
        })
    });
    ui.on_select_all(|| {
        with_app(|app, ui| {
            app.list.select_all();
            app.push_list(ui);
        })
    });
    ui.on_resume_selected(|| {
        with_app(|app, _| {
            app.engine.resume(&app.list.selected_ids());
            after(Duration::from_millis(250), |app, ui| app.refresh(ui));
        })
    });
    ui.on_pause_selected(|| {
        with_app(|app, _| {
            app.engine.pause(&app.list.selected_ids());
            after(Duration::from_millis(250), |app, ui| app.refresh(ui));
        })
    });
    ui.on_remove_selected(|| with_app(|app, ui| app.ask_remove(ui)));
    ui.on_remove_confirm(|delete| {
        with_app(move |app, ui| {
            let ids = std::mem::take(&mut app.remove_ids);
            app.engine.remove(&ids, delete);
            ui.set_remove_open(false);
            ui.invoke_focus_list();
            after(Duration::from_millis(250), |app, ui| app.refresh(ui));
        })
    });
    ui.on_remove_cancel(|| {
        with_app(|app, ui| {
            app.remove_ids.clear();
            ui.set_remove_open(false);
            ui.invoke_focus_list();
        })
    });
    ui.on_dismiss_notice(|| {
        with_app(|app, ui| {
            app.notice_until = None;
            ui.set_notice(SharedString::new());
        })
    });

    ui.on_open_add(|paste| with_app(move |app, ui| app.open_add(ui, paste)));
    ui.on_add_source_edited(|text| with_app(move |app, ui| app.source_edited(ui, &text)));
    ui.on_add_save_dir_edited(|_| with_app(|app, ui| app.push_add(ui)));
    ui.on_add_toggle_file(|i| {
        with_app(move |app, ui| {
            app.add.tree.toggle(i as usize);
            app.push_add(ui);
        })
    });
    ui.on_add_expand_file(|i| {
        with_app(move |app, ui| {
            app.add.tree.expand(i as usize);
            app.push_add(ui);
        })
    });
    ui.on_add_browse_file(|| with_app(|app, ui| app.browse_file(ui)));
    ui.on_add_browse_folder(|| with_app(|app, ui| app.browse_folder(ui)));
    ui.on_add_pick_favorite(|i| {
        with_app(move |app, ui| {
            if let Some(p) = usize::try_from(i).ok().and_then(|i| app.favorites.list.get(i)) {
                ui.set_add_save_dir(p.display().to_string().into());
                app.push_add(ui);
            }
        })
    });
    ui.on_add_star_save_dir(|| {
        with_app(|app, ui| {
            let dir = PathBuf::from(ui.get_add_save_dir().trim());
            if !dir.as_os_str().is_empty() {
                app.favorites.toggle(&dir);
                app.push_add(ui);
            }
        })
    });
    ui.on_add_confirm(|| with_app(|app, ui| app.confirm_add(ui)));
    ui.on_add_cancel(|| with_app(|app, ui| app.close_add(ui)));

    wire_detail(ui);
    wire_drops(ui);
}

fn wire_detail(ui: &AppWindow) {
    let d = ui.global::<DetailData>();
    d.on_tab_changed(|tab| {
        with_app(move |app, ui| {
            app.detail.tab = tab.clamp(0, 3) as usize;
            app.push_detail(ui);
        })
    });
    d.on_country_picked(|i| {
        with_app(move |app, ui| {
            app.detail.pick_country(i);
            app.push_detail(ui);
        })
    });
    d.on_add_tracker(|url| {
        with_app(move |app, ui| {
            let Some(id) = app.list.focused().map(|r| r.id) else {
                return;
            };
            if url.trim().is_empty() {
                return;
            }
            app.engine.add_tracker(id, &url);
            let d = ui.global::<DetailData>();
            d.set_adding_tracker(false);
            d.set_new_tracker(SharedString::new());
            after(Duration::from_millis(400), |app, ui| app.refresh(ui));
        })
    });
    d.on_file_expand(|line| {
        with_app(move |app, ui| app.detail.expand(line.max(0) as usize, &ui.global::<DetailData>()))
    });
    d.on_file_search(|q| {
        with_app(move |app, ui| app.detail.search_files(q.as_str(), &ui.global::<DetailData>()))
    });
    d.on_file_open(|line| {
        with_app(move |app, ui| {
            let Some((id, file)) = app.detail.file_at(line.max(0) as usize) else { return };
            let Some(path) = app.engine.local_path(id, Some(file)) else { return };
            if !open::open(&path) {
                app.notice(ui, "That file isn't on disk yet.".into());
            }
        })
    });
    d.on_file_toggle(|line| {
        with_app(move |app, ui| {
            let line = line.max(0) as usize;
            if let Some(p) = app.detail.toggle_priority(line) {
                app.set_priority(ui, line, p);
            }
        })
    });
    d.on_file_priority(|line, p| {
        let p = match p {
            0 => Priority::High,
            2 => Priority::Skip,
            _ => Priority::Normal,
        };
        with_app(move |app, ui| app.set_priority(ui, line.max(0) as usize, p))
    });
}

/// Files dragged onto the window. winit reports one event per file and nothing for
/// dragged text, so magnet links come in through Ctrl+V or the add dialog.
fn wire_drops(ui: &AppWindow) {
    use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
    ui.window().on_winit_window_event(|_, event| {
        match event {
            WindowEvent::HoveredFile(_) => with_app(|_, ui| ui.set_drop_hover(true)),
            WindowEvent::HoveredFileCancelled => with_app(|_, ui| ui.set_drop_hover(false)),
            WindowEvent::DroppedFile(path) => {
                let path = path.clone();
                with_app(move |app, _| {
                    if app.drops.is_empty() {
                        // The rest of a multi-file drop arrives in the same burst.
                        after(Duration::from_millis(60), |app, ui| app.take_drops(ui));
                    }
                    app.drops.push(path);
                });
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

#[derive(Default)]
struct AddState {
    source: Option<Source>,
    preview: Option<Preview>,
    task: Option<PreviewTask>,
    error: Option<String>,
    tree: FileTree,
    /// Bumped on every edit so late answers for old text are ignored.
    generation: u64,
}

struct App {
    engine: Rc<Engine>,
    list: ListState,
    rows_model: Rc<VecModel<TorrentItem>>,
    chips_model: Rc<VecModel<FilterChip>>,
    files_model: Rc<VecModel<FileRow>>,
    add: AddState,
    last_folder: paths::LastFolder,
    favorites: paths::FavoriteFolders,
    favorites_model: Rc<VecModel<SaveFolder>>,
    notice_until: Option<Instant>,
    native_dialog_open: bool,
    drops: Vec<PathBuf>,
    remove_ids: Vec<usize>,
    detail: DetailView,
}

impl App {
    fn refresh(&mut self, ui: &AppWindow) {
        self.list.set_rows(self.engine.snapshot());
        self.detail.record_speeds(self.list.all());
        self.push_list(ui);

        for n in self.engine.take_notices() {
            self.notice(ui, n);
        }
        if self.notice_until.is_some_and(|t| Instant::now() >= t) {
            self.notice_until = None;
            ui.set_notice(SharedString::new());
        }

        let rows = self.list.all();
        let down: f64 = rows.iter().map(|r| r.down_speed).sum();
        let up: f64 = rows.iter().map(|r| r.up_speed).sum();
        ui.set_total_down(format::speed(down).into());
        ui.set_total_up(format::speed(up).into());
        ui.set_free_space(
            paths::free_space(self.engine.download_dir())
                .map(format::size)
                .unwrap_or_default()
                .into(),
        );
    }

    fn set_priority(&mut self, ui: &AppWindow, line: usize, p: Priority) {
        let Some((id, files)) = self.detail.files_under(line) else {
            return;
        };
        self.engine.set_priority(id, &files, p);
        // librqbit applies the file list in the background; show it once it has.
        after(Duration::from_millis(150), |app, ui| app.push_detail(ui));
        let _ = ui;
    }

    fn notice(&mut self, ui: &AppWindow, text: String) {
        ui.set_notice(text.into());
        self.notice_until = Some(Instant::now() + NOTICE_TIME);
    }

    fn push_detail(&mut self, ui: &AppWindow) {
        self.detail.refresh(&self.engine, self.list.focused(), ui);
    }

    fn push_list(&mut self, ui: &AppWindow) {
        let rows = self.list.all();
        for (i, label) in FILTERS.iter().enumerate() {
            let chip = FilterChip {
                label: SharedString::from(*label),
                count: rows.iter().filter(|r| list::matches_filter(r, i)).count() as i32,
            };
            set_row(&self.chips_model, i, chip);
        }
        let items: Vec<TorrentItem> = self
            .list
            .visible()
            .map(|r| to_item(r, self.list.is_selected(r.id)))
            .collect();
        sync_model(&self.rows_model, items);
        ui.set_torrent_count(rows.len() as i32);
        ui.set_can_resume(self.list.can_resume());
        ui.set_can_pause(self.list.can_pause());
        ui.set_can_remove(self.list.can_remove());
        let (col, desc) = self.list.sort.map_or((-1, false), |(c, d)| (c.index(), d));
        ui.set_sort_column(col);
        ui.set_sort_desc(desc);
        self.push_detail(ui);
    }

    fn ask_remove(&mut self, ui: &AppWindow) {
        let rows: Vec<&TorrentRow> = self.list.selected_rows().collect();
        let title = match rows.as_slice() {
            [] => return,
            [one] => format!("Remove “{}”?", one.name),
            many => format!("Remove {} torrents?", many.len()),
        };
        self.remove_ids = rows.iter().map(|r| r.id).collect();
        ui.set_remove_title(title.into());
        ui.set_remove_detail(
            "It leaves the list. Downloaded files stay on disk unless you tick the box below."
                .into(),
        );
        ui.set_remove_delete_files(false);
        ui.set_remove_open(true);
    }

    // ---- Add dialog ----

    fn default_save_dir(&self) -> PathBuf {
        self.last_folder
            .load()
            .unwrap_or_else(|| self.engine.download_dir().to_owned())
    }

    fn open_add(&mut self, ui: &AppWindow, paste: bool) {
        if ui.get_add_open() || ui.get_remove_open() {
            return;
        }
        self.add = AddState {
            generation: self.add.generation + 1,
            ..Default::default()
        };
        ui.set_add_source(SharedString::new());
        ui.set_add_paste(paste);
        ui.set_add_save_dir(self.default_save_dir().display().to_string().into());
        ui.set_add_start_now(true);
        self.push_add(ui);
        ui.set_add_open(true);
    }

    fn close_add(&mut self, ui: &AppWindow) {
        self.add = AddState {
            generation: self.add.generation + 1,
            ..Default::default()
        };
        ui.set_add_open(false);
        self.files_model.clear();
        ui.invoke_focus_list();
    }

    fn source_edited(&mut self, ui: &AppWindow, text: &str) {
        self.add.generation += 1;
        self.add.task = None;
        self.add.preview = None;
        self.add.error = None;
        self.add.tree = FileTree::default();
        self.add.source = Source::parse(text);
        if self.add.source.is_none() && !text.trim().is_empty() {
            self.add.error =
                Some("Not a magnet link, a link to a .torrent file or a .torrent file.".into());
        }
        if self.add.source.is_some() {
            // Wait for typing to pause before asking the network.
            let generation = self.add.generation;
            after(Duration::from_millis(250), move |app, ui| {
                app.start_preview(ui, generation)
            });
        }
        self.push_add(ui);
    }

    fn start_preview(&mut self, ui: &AppWindow, generation: u64) {
        if generation != self.add.generation || !ui.get_add_open() {
            return;
        }
        let Some(source) = self.add.source.clone() else {
            return;
        };
        self.add.task = Some(self.engine.preview(source, move |result| {
            with_app_later(move |app, ui| app.preview_done(ui, generation, result))
        }));
    }

    fn preview_done(&mut self, ui: &AppWindow, generation: u64, result: anyhow::Result<Preview>) {
        if generation != self.add.generation {
            return;
        }
        self.add.task = None;
        match result {
            Ok(p) => {
                self.add.tree =
                    FileTree::new(&p.files, p.has_root_folder.then_some(p.name.as_str()));
                self.add.preview = Some(p);
            }
            Err(e) => {
                tracing::info!("preview failed: {e:#}");
                self.add.error = Some(format!(
                    "Could not read it: {}",
                    membrane_core::friendly_error(&format!("{e:#}"))
                ));
            }
        }
        self.push_add(ui);
    }

    fn push_add(&self, ui: &AppWindow) {
        let a = &self.add;
        let (hint, is_error) = match (&a.error, &a.preview, &a.source) {
            (Some(e), _, _) => (e.clone(), true),
            (None, Some(p), _) if p.already_added => ("Already in your list.".into(), true),
            (None, Some(_), _) => (String::new(), false),
            (None, None, Some(s)) if s.is_magnet() => (
                "Asking peers for the file list… You can add it now and pick files later.".into(),
                false,
            ),
            (None, None, Some(_)) => ("Reading the torrent…".into(), false),
            (None, None, None) => (String::new(), false),
        };
        ui.set_add_hint(hint.into());
        ui.set_add_hint_is_error(is_error);

        let lines: Vec<FileRow> = a
            .tree
            .lines()
            .map(|l| FileRow {
                depth: l.depth as i32,
                name: l.name.into(),
                size: format::size(l.len).into(),
                checked: l.checked as i32,
                folder: l.folder,
                expanded: l.expanded,
            })
            .collect();
        sync_model(&self.files_model, lines);

        let (checked, total) = (a.tree.checked_count(), a.tree.file_count());
        ui.set_add_selected_size(match a.preview {
            Some(_) => format::size(a.tree.checked_bytes()).into(),
            None => "–".into(),
        });
        let save_dir = PathBuf::from(ui.get_add_save_dir().trim());
        let labels = paths::favorite_labels(&self.favorites.list);
        let favorites: Vec<SaveFolder> = self
            .favorites
            .list
            .iter()
            .zip(labels)
            .map(|(p, label)| SaveFolder {
                label: label.into(),
                path: p.display().to_string().into(),
                current: paths::same_folder(p, &save_dir),
            })
            .collect();
        sync_model(&self.favorites_model, favorites);
        ui.set_add_save_dir_starred(self.favorites.contains(&save_dir));
        ui.set_add_free_space(
            paths::free_space(&save_dir)
                .map(format::size)
                .unwrap_or_else(|| "–".into())
                .into(),
        );
        let label = match (&a.preview, total, checked) {
            (Some(_), 1, _) | (None, _, _) => "Add".to_owned(),
            (Some(_), _, 1) => "Add 1 file".to_owned(),
            (Some(_), _, n) => format!("Add {n} files"),
        };
        ui.set_add_confirm_label(label.into());
        let can = a.source.is_some()
            && a.error.is_none()
            && match &a.preview {
                Some(p) => !p.already_added && checked > 0,
                None => true,
            };
        ui.set_add_can_confirm(can);
    }

    fn confirm_add(&mut self, ui: &AppWindow) {
        let Some(source) = self.add.source.clone() else {
            return;
        };
        let save_text = ui.get_add_save_dir().trim().to_owned();
        let save_dir = (!save_text.is_empty()).then(|| PathBuf::from(&save_text));
        let mut req = match &self.add.preview {
            Some(p) => AddRequest {
                source: p.source(),
                save_dir: None,
                root_folder: p.has_root_folder.then(|| p.name.clone()),
                only_files: self.add.tree.only_files(),
                paused: false,
            },
            None => AddRequest {
                root_folder: source.magnet_name(),
                ..AddRequest::new(source)
            },
        };
        req.paused = !ui.get_add_start_now();
        if let Some(dir) = save_dir {
            self.last_folder.save(&dir);
            // The engine's own folder needs no override, so it can name the torrent's
            // folder itself once it knows whether there is more than one file.
            if dir != self.engine.download_dir() {
                req.save_dir = Some(dir);
            }
        }
        self.engine.add_with(req);
        self.close_add(ui);
        after(Duration::from_millis(250), |app, ui| app.refresh(ui));
    }

    fn browse_file(&mut self, ui: &AppWindow) {
        if self.native_dialog_open {
            return;
        }
        self.native_dialog_open = true;
        let start = PathBuf::from(ui.get_add_save_dir().as_str());
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title("Open a .torrent file")
                .add_filter("Torrent files", &["torrent"])
                .set_directory(start)
                .pick_file();
            with_app_later(move |app, ui| {
                app.native_dialog_open = false;
                if let Some(path) = picked
                    && ui.get_add_open()
                {
                    let text = path.display().to_string();
                    ui.set_add_source(text.as_str().into());
                    app.source_edited(ui, &text);
                }
            });
        });
    }

    fn browse_folder(&mut self, ui: &AppWindow) {
        if self.native_dialog_open {
            return;
        }
        self.native_dialog_open = true;
        let start = PathBuf::from(ui.get_add_save_dir().as_str());
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title("Save downloads to")
                .set_directory(start)
                .pick_folder();
            with_app_later(move |app, ui| {
                app.native_dialog_open = false;
                if let Some(path) = picked
                    && ui.get_add_open()
                {
                    ui.set_add_save_dir(path.display().to_string().into());
                    app.push_add(ui);
                }
            });
        });
    }

    fn take_drops(&mut self, ui: &AppWindow) {
        ui.set_drop_hover(false);
        let drops = std::mem::take(&mut self.drops);
        let sources: Vec<(String, Source)> = drops
            .iter()
            .filter_map(|p| {
                let text = p.display().to_string();
                Source::parse(&text).map(|s| (text, s))
            })
            .collect();
        if sources.len() < drops.len() {
            self.notice(ui, "Only .torrent files can be dropped here.".into());
        }
        match sources.as_slice() {
            [] => {}
            [(text, _)] => {
                // One file: show the dialog, so files and folder can be picked.
                if ui.get_add_open() {
                    ui.set_add_source(text.as_str().into());
                    self.source_edited(ui, text);
                } else if !ui.get_remove_open() {
                    self.open_add(ui, false);
                    ui.set_add_source(text.as_str().into());
                    self.source_edited(ui, text);
                }
            }
            many => {
                for (_, s) in many {
                    self.engine.add_with(AddRequest::new(s.clone()));
                }
                self.notice(ui, format!("Added {} torrents.", many.len()));
                after(Duration::from_millis(250), |app, ui| app.refresh(ui));
            }
        }
    }
}

pub(crate) fn set_row<T: Clone + PartialEq + 'static>(model: &VecModel<T>, i: usize, value: T) {
    if i < model.row_count() {
        if model.row_data(i).as_ref() != Some(&value) {
            model.set_row_data(i, value);
        }
    } else {
        model.push(value);
    }
}

/// Update rows in place so Slint only re-renders what changed.
pub(crate) fn sync_model<T: Clone + PartialEq + 'static>(model: &VecModel<T>, items: Vec<T>) {
    let n = items.len();
    for (i, item) in items.into_iter().enumerate() {
        set_row(model, i, item);
    }
    while model.row_count() > n {
        model.remove(model.row_count() - 1);
    }
}

fn status_code(s: Status) -> i32 {
    match s {
        Status::Queued => 0,
        Status::Downloading => 1,
        Status::Seeding => 2,
        Status::Paused => 3,
        Status::Stalled => 4,
        Status::Error => 5,
        Status::Checking => 6,
        Status::Fetching => 7,
    }
}

fn to_item(r: &TorrentRow, selected: bool) -> TorrentItem {
    let live = matches!(
        r.status,
        Status::Downloading | Status::Seeding | Status::Stalled
    );
    TorrentItem {
        id: i32::try_from(r.id).unwrap_or(-1),
        name: r.name.as_str().into(),
        size: if r.total_bytes == 0 {
            "–".into()
        } else {
            format::size(r.total_bytes).into()
        },
        progress: r.progress(),
        percent: if r.pending {
            "–".into()
        } else {
            format!("{:.0}%", (r.progress() * 100.0).floor()).into()
        },
        status: status_code(r.status),
        down: if live && r.status != Status::Seeding {
            format::speed(r.down_speed).into()
        } else {
            "–".into()
        },
        up: if live && r.up_speed >= 1.0 {
            format::speed(r.up_speed).into()
        } else {
            "–".into()
        },
        eta: match (r.status, r.eta) {
            (Status::Stalled, _) => "∞".into(),
            (_, Some(d)) => format::eta(d).into(),
            _ => "–".into(),
        },
        peers: if live {
            format!("{} / {}", r.peers_live, r.peers_seen).into()
        } else {
            "–".into()
        },
        ratio: if r.pending {
            "–".into()
        } else {
            format!("{:.2}", r.ratio()).into()
        },
        error: r.error.as_deref().unwrap_or_default().into(),
        selected,
    }
}

/// Prints memory and peers to stderr every 5 s when MEMBRANE_RSS_LOG is set.
/// Linux: RSS and PSS. Windows: Working Set and Private Bytes.
fn rss_logger(engine: Rc<Engine>, ui: slint::Weak<AppWindow>) -> Option<slint::Timer> {
    std::env::var_os("MEMBRANE_RSS_LOG")?;
    let start = std::time::Instant::now();
    let t = slint::Timer::default();
    t.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(5),
        move || {
            let rows = engine.snapshot();
            let live: u32 = rows.iter().map(|r| r.peers_live).sum();
            let seen: u32 = rows.iter().map(|r| r.peers_seen).sum();
            let down: f64 = rows.iter().map(|r| r.down_speed).sum();
            let up: f64 = rows.iter().map(|r| r.up_speed).sum();
            let done: Vec<String> = rows
                .iter()
                .map(|r| format!("{:.1}%", r.progress() * 100.0))
                .collect();
            let window = ui
                .upgrade()
                .map(|u| {
                    let s = u.window().size();
                    format!("{}x{}", s.width, s.height)
                })
                .unwrap_or_default();
            let kib = |v: Option<u64>| v.map_or_else(|| "?".into(), |b| (b / 1024).to_string());
            let m = membrane_core::process_memory();
            eprintln!(
                "t={} resident_kib={} private_kib={} torrents={} peers_live={live} peers_seen={seen} \
                 down={} up={} done=[{}] window={window}",
                start.elapsed().as_secs(),
                kib(m.map(|m| m.resident)),
                kib(m.map(|m| m.private)),
                rows.len(),
                format::speed(down),
                format::speed(up),
                done.join(" "),
            );
        },
    );
    Some(t)
}
