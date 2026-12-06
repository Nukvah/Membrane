//! Membrane desktop app: librqbit behind a Slint window.
//!
//! Usage: `membrane [--dir DOWNLOAD_DIR] [--state STATE_DIR | --no-state] [MAGNET | URL | FILE.torrent]...`
//!
//! Torrents and their progress are saved in the state folder (see `paths::state_dir`) and
//! come back on the next start without a full recheck.
//!
//! Set `MEMBRANE_RSS_LOG=1` to print memory, peers and speeds to stderr every 5 seconds.
//! Set `MEMBRANE_PEERS=ip:port,...` to hand extra peers to every torrent (local swarm testing).
//! Set `MEMBRANE_DOWN_LIMIT` / `MEMBRANE_UP_LIMIT` (bytes per second) to cap speeds,
//! overriding the limits in Settings (local swarm testing).
//! Set `MEMBRANE_THEME=light` or `dark` to override the theme setting.
//!
//! Settings are kept in `settings.toml` (see `settings::default_path`); with `--state DIR`
//! they are kept in that folder instead, and `--no-state` keeps nothing.

mod autostart;
mod detail_view;
mod format;
mod geo;
mod list;
mod menus;
mod notify;
mod open;
mod paths;
mod rules;
mod settings;
mod settings_view;
mod tree;
mod tree_model;
mod usage;

use std::{
    cell::RefCell,
    collections::HashSet,
    num::NonZeroU32,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use detail_view::DetailView;
use list::{Column, FILTERS, ListState};
use membrane_core::{
    AddRequest, Engine, EngineOptions, Preview, PreviewTask, Priority, Source, Status, TorrentRow,
};
use settings::{CapAction, SeedAction, Settings};
use settings_view::SettingsView;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use tree::{FileTree, Line};
use tree_model::TreeModel;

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
    // Test aid: check that notifications reach the desktop without waiting for a cap.
    if std::env::var_os("MEMBRANE_TEST_NOTIFY").is_some() {
        notify::send("Membrane", "Notifications work.");
    }

    raise_open_file_limit();

    let mut dir: Option<PathBuf> = None;
    let mut state: Option<PathBuf> = paths::state_dir();
    let mut settings_path = settings::default_path();
    let mut sources = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--dir" => dir = args.next().map(PathBuf::from),
            "--state" => {
                state = args.next().map(PathBuf::from);
                settings_path = state.as_ref().map(|s| s.join("settings.toml"));
            }
            "--no-state" => {
                state = None;
                settings_path = None;
            }
            _ => sources.push(a),
        }
    }
    let store = settings::Store::load(settings_path);
    let env_limit = |k: &str| {
        std::env::var(k)
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .and_then(NonZeroU32::new)
    };
    let base = EngineBase {
        cli_dir: dir,
        state: state.clone(),
        initial_peers: std::env::var("MEMBRANE_PEERS")
            .map(|peers| {
                peers
                    .split(',')
                    .filter_map(|p| p.trim().parse().ok())
                    .collect()
            })
            .unwrap_or_default(),
        env_limits: (env_limit("MEMBRANE_DOWN_LIMIT"), env_limit("MEMBRANE_UP_LIMIT")),
    };
    let started = Instant::now();
    let engine = Rc::new(Engine::start(base.options(&store.settings))?);
    tracing::info!(
        "engine up with {} saved torrents in {} ms",
        engine.snapshot().len(),
        started.elapsed().as_millis()
    );
    let today = chrono::Local::now().date_naive();

    let ui = AppWindow::new()?;
    let mut app = App {
        engine: Some(engine.clone()),
        settings: store,
        base,
        settings_view: SettingsView::new(&ui),
        usage: usage::Usage::load(state.as_deref(), today),
        meta: rules::Meta::load(state.as_deref()),
        queue: rules::Queue::default(),
        finished: None,
        moving: HashSet::new(),
        restart_at: None,
        last_save: Instant::now(),
        port_note: String::new(),
        list: ListState::default(),
        rows_model: Rc::new(VecModel::default()),
        chips_model: Rc::new(VecModel::default()),
        files_model: Rc::new(TreeModel::new(file_row)),
        add: AddState::default(),
        last_folder: paths::LastFolder::new(state.as_deref()),
        favorites: paths::FavoriteFolders::new(state.as_deref()),
        favorites_model: Rc::new(VecModel::default()),
        notice_until: None,
        native_dialog_open: false,
        drops: Vec::new(),
        remove_ids: Vec::new(),
        detail: DetailView::default(),
        prompt: None,
        options_for: None,
        create: Default::default(),
        applied: Default::default(),
        global_limits: (None, None),
        last_export: None,
    };
    drop(engine);
    for s in &sources {
        let req = app.prepare(AddRequest {
            paused: !app.settings.settings.downloads.start_now,
            ..match Source::parse(s) {
                Some(src) => AddRequest::new(src),
                None => {
                    app.engine().add(s); // reports the bad source
                    continue;
                }
            }
        });
        app.engine().add_with(req);
    }
    app.after_engine_start();
    app.apply_theme(&ui);
    app.push_settings(&ui);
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

    let _rss_timer = rss_logger(ui.as_weak());

    ui.run()?;
    drop(timer);
    // Save what was counted, then drop the UI state and the engine.
    APP.with(|a| {
        if let Some((app, _)) = a.borrow_mut().as_mut() {
            app.usage.save();
            app.meta.save();
        }
        a.borrow_mut().take()
    });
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
            if let Some(path) = app.engine().local_path(id, None) {
                open::reveal(&path);
            }
        })
    });
    ui.on_open_folder_selected(|| {
        with_app(|app, _| {
            if let Some(path) = app.list.focused().and_then(|r| app.engine().local_path(r.id, None)) {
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
            app.user_resumed();
            app.engine().resume(&app.list.selected_ids());
            after(Duration::from_millis(250), |app, ui| app.refresh(ui));
        })
    });
    ui.on_pause_selected(|| {
        with_app(|app, _| {
            let hashes: Vec<String> = app.list.selected_rows().map(|r| r.info_hash.clone()).collect();
            for h in &hashes {
                app.meta.set_queued(h, false);
                app.meta.set_forced(h, false);
            }
            app.engine().pause(&app.list.selected_ids());
            after(Duration::from_millis(250), |app, ui| app.refresh(ui));
        })
    });
    ui.on_remove_selected(|| with_app(|app, ui| app.ask_remove(ui)));
    ui.on_remove_confirm(|delete| {
        with_app(move |app, ui| {
            let ids = std::mem::take(&mut app.remove_ids);
            let hashes: Vec<String> = app
                .list
                .all()
                .iter()
                .filter(|r| ids.contains(&r.id))
                .map(|r| r.info_hash.clone())
                .collect();
            for h in &hashes {
                app.meta.forget(h);
            }
            app.engine().remove(&ids, delete);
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
            app.files_model.tree.borrow_mut().toggle(i as usize);
            app.files_model.changed();
            app.push_add(ui);
        })
    });
    ui.on_add_expand_file(|i| {
        with_app(move |app, ui| {
            app.files_model.tree.borrow_mut().expand(i as usize);
            app.files_model.reset();
            app.push_add(ui);
        })
    });
    ui.on_add_search_files(|q| {
        with_app(move |app, ui| {
            app.files_model.tree.borrow_mut().search(&q);
            app.files_model.reset();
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
    menus::wire(ui);
    wire_drops(ui);
    wire_settings(ui);
}

fn wire_detail(ui: &AppWindow) {
    let d = ui.global::<DetailData>();
    d.on_tab_changed(|tab| {
        with_app(move |app, ui| {
            app.detail.tab = tab.clamp(0, 4) as usize;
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
            app.engine().add_tracker(id, &url);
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
            let Some(path) = app.engine().local_path(id, Some(file)) else { return };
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
    /// Bumped on every edit so late answers for old text are ignored.
    generation: u64,
}

/// What the engine is started with besides the settings.
struct EngineBase {
    /// `--dir`: overrides the download folder in Settings for this run.
    cli_dir: Option<PathBuf>,
    state: Option<PathBuf>,
    initial_peers: Vec<std::net::SocketAddr>,
    /// `MEMBRANE_DOWN_LIMIT` / `MEMBRANE_UP_LIMIT`, which win over Settings.
    env_limits: (Option<NonZeroU32>, Option<NonZeroU32>),
}

impl EngineBase {
    fn folder(&self, s: &Settings) -> PathBuf {
        self.cli_dir
            .clone()
            .or_else(|| (!s.downloads.folder.as_os_str().is_empty()).then(|| s.downloads.folder.clone()))
            .unwrap_or_else(paths::default_download_dir)
    }

    fn options(&self, s: &Settings) -> EngineOptions {
        let mut o = EngineOptions::new(self.folder(s));
        o.state_dir = self.state.as_ref().map(|d| d.join("session"));
        o.initial_peers = self.initial_peers.clone();
        o.peers_per_torrent = s.connections.per_torrent as usize;
        o.peers_total = s.connections.total as usize;
        o.listen_port = (s.network.port != 0).then_some(s.network.port);
        o.upnp = s.network.upnp;
        o.enable_dht = s.network.discovery;
        o.enable_pex = s.network.discovery;
        o.enable_lsd = s.network.discovery;
        o.preallocate = s.downloads.preallocate;
        // The real limits are set every second from Settings; start with them already.
        let (d, u) = rules::limits(s, false, false);
        o.download_limit = self.env_limits.0.or(d);
        o.upload_limit = self.env_limits.1.or(u);
        o
    }
}

/// What a change in Settings needs a fresh engine for: these are fixed when it starts.
fn engine_key(base: &EngineBase, s: &Settings) -> (PathBuf, u16, bool, bool, bool, u32, u32) {
    (
        base.folder(s),
        s.network.port,
        s.network.upnp,
        s.network.discovery,
        s.downloads.preallocate,
        s.connections.per_torrent,
        s.connections.total,
    )
}

/// How long after the last change to a network setting the engine restarts.
const RESTART_DELAY: Duration = Duration::from_millis(1200);
/// How often usage and per-torrent data are written to disk.
const SAVE_EVERY: Duration = Duration::from_secs(30);

struct App {
    /// Always set, except for the moment the engine is being restarted.
    engine: Option<Rc<Engine>>,
    settings: settings::Store,
    base: EngineBase,
    settings_view: SettingsView,
    usage: usage::Usage,
    meta: rules::Meta,
    queue: rules::Queue,
    /// Torrents seen finished, to notice the moment one finishes. `None` until the first look.
    finished: Option<HashSet<usize>>,
    /// Torrents being moved out of the unfinished folder.
    moving: HashSet<usize>,
    restart_at: Option<Instant>,
    last_save: Instant,
    port_note: String,
    list: ListState,
    rows_model: Rc<VecModel<TorrentItem>>,
    chips_model: Rc<VecModel<FilterChip>>,
    files_model: Rc<TreeModel<FileRow>>,
    add: AddState,
    last_folder: paths::LastFolder,
    favorites: paths::FavoriteFolders,
    favorites_model: Rc<VecModel<SaveFolder>>,
    notice_until: Option<Instant>,
    native_dialog_open: bool,
    drops: Vec<PathBuf>,
    remove_ids: Vec<usize>,
    detail: DetailView,
    prompt: Option<menus::Prompt>,
    options_for: Option<menus::OptionsFor>,
    create: menus::CreateState,
    applied: menus::Applied,
    /// Global speed limits in force this minute (settings, schedule, data cap).
    global_limits: (Option<NonZeroU32>, Option<NonZeroU32>),
    /// Folder the last exported .torrent file went to.
    last_export: Option<PathBuf>,
}

impl App {
    fn engine(&self) -> &Rc<Engine> {
        self.engine.as_ref().expect("engine")
    }

    fn refresh(&mut self, ui: &AppWindow) {
        let rows = self.engine().snapshot();
        let rows = self.tick(ui, rows);
        self.list.set_rows(rows);
        self.detail.record_speeds(self.list.all());
        self.push_list(ui);

        for n in self.engine().take_notices() {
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
            paths::free_space(self.engine().download_dir())
                .map(format::size)
                .unwrap_or_default()
                .into(),
        );
        if ui.get_view() == 1 {
            self.push_live(ui, down, up);
        }
    }

    fn set_priority(&mut self, ui: &AppWindow, line: usize, p: Priority) {
        let Some((id, files)) = self.detail.files_under(line) else {
            return;
        };
        self.engine().set_priority(id, &files, p);
        // librqbit applies the file list in the background; show it once it has.
        after(Duration::from_millis(150), |app, ui| app.push_detail(ui));
        let _ = ui;
    }

    fn notice(&mut self, ui: &AppWindow, text: String) {
        ui.set_notice(text.into());
        self.notice_until = Some(Instant::now() + NOTICE_TIME);
    }

    fn push_detail(&mut self, ui: &AppWindow) {
        self.detail.limits = self.detail_limits();
        let engine = self.engine().clone();
        self.detail.refresh(&engine, self.list.focused(), ui);
    }

    /// Limits of the torrent shown below the list: its own or the global one, whichever
    /// is lower.
    fn detail_limits(&self) -> (Option<f64>, Option<f64>) {
        let Some(r) = self.list.focused() else { return (None, None) };
        let m = self.meta.get(&r.info_hash);
        let own = (
            m.and_then(|m| m.down_limit).and_then(settings::Rate::bytes_per_sec),
            m.and_then(|m| m.up_limit).and_then(settings::Rate::bytes_per_sec),
        );
        let lower = |a: Option<NonZeroU32>, b: Option<NonZeroU32>| match (a, b) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        (
            lower(own.0, self.global_limits.0).map(|v| v.get() as f64),
            lower(own.1, self.global_limits.1).map(|v| v.get() as f64),
        )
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
        self.push_menu_state(ui);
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
            .unwrap_or_else(|| self.engine().download_dir().to_owned())
    }

    /// Resume pressed: waiting torrents leave the queue, and if the queue is full they
    /// run anyway (like qBittorrent's force start).
    fn user_resumed(&mut self) {
        let max = self.settings.settings.connections.active_downloads as usize;
        let running = self
            .list
            .all()
            .iter()
            .filter(|r| matches!(r.status, Status::Downloading | Status::Stalled | Status::Checking))
            .count();
        let picked: Vec<(String, bool)> = self
            .list
            .selected_rows()
            .map(|r| (r.info_hash.clone(), r.done_bytes < r.total_bytes))
            .collect();
        for (h, unfinished) in picked {
            self.meta.set_queued(&h, false);
            if unfinished && max > 0 && running >= max {
                self.meta.set_forced(&h, true);
            }
        }
    }

    /// Settings that apply to every add: the folder for unfinished files.
    fn prepare(&mut self, mut req: AddRequest) -> AddRequest {
        if !self.settings.settings.downloads.separate_unfinished {
            return req;
        }
        let dir = req
            .save_dir
            .clone()
            .unwrap_or_else(|| self.engine().download_dir().to_owned());
        let unfinished = self.settings.settings.downloads.unfinished_folder(&dir);
        match (&req.root_folder, req.source.is_magnet()) {
            (Some(root), _) => self.meta.stage(unfinished.join(root), dir.join(root)),
            // A single file: it goes straight into the folder.
            (None, false) if req.only_files.is_some() || self.add.preview.is_some() => {
                self.meta.stage(unfinished.clone(), dir.clone())
            }
            // Not known whether it has its own folder yet: leave it where it is.
            _ => return req,
        }
        req.save_dir = Some(unfinished);
        req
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
        ui.set_add_start_now(self.settings.settings.downloads.start_now);
        self.push_add(ui);
        ui.set_add_open(true);
    }

    fn close_add(&mut self, ui: &AppWindow) {
        self.add = AddState {
            generation: self.add.generation + 1,
            ..Default::default()
        };
        ui.set_add_open(false);
        self.set_add_tree(ui, FileTree::default());
        ui.invoke_focus_list();
    }

    fn source_edited(&mut self, ui: &AppWindow, text: &str) {
        self.add.generation += 1;
        self.add.task = None;
        self.add.preview = None;
        self.add.error = None;
        self.set_add_tree(ui, FileTree::default());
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
        self.add.task = Some(self.engine().preview(source, move |result| {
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
                self.set_add_tree(
                    ui,
                    FileTree::new(&p.files, p.has_root_folder.then_some(p.name.as_str())),
                );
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

    /// A new file list for the add dialog; any search starts over.
    fn set_add_tree(&self, ui: &AppWindow, t: FileTree) {
        *self.files_model.tree.borrow_mut() = t;
        self.files_model.reset();
        ui.set_add_file_query(SharedString::new());
        ui.set_add_file_matches(SharedString::new());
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

        let tree = self.files_model.tree.borrow();
        ui.set_add_file_matches(match (tree.searching(), tree.match_count()) {
            (false, _) => SharedString::new(),
            (true, 0) => "No files match".into(),
            (true, 1) => "1 file".into(),
            (true, n) => format!("{n} files").into(),
        });
        let (checked, total) = (tree.checked_count(), tree.file_count());
        ui.set_add_selected_size(match a.preview {
            Some(_) => format::size(tree.checked_bytes()).into(),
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
                only_files: self.files_model.tree.borrow().only_files(),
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
            if dir != self.engine().download_dir() {
                req.save_dir = Some(dir);
            }
        }
        let req = self.prepare(req);
        self.engine().add_with(req);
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
                    let req = AddRequest {
                        paused: !self.settings.settings.downloads.start_now,
                        ..AddRequest::new(s.clone())
                    };
                    self.engine().add_with(req);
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

/// The time column: time left while downloading, when it finished once done, ∞ for a
/// download that won't finish by itself (stalled, paused, waiting in the queue).
fn when(r: &TorrentRow) -> String {
    let finished = r.total_bytes > 0 && r.done_bytes >= r.total_bytes;
    if finished {
        return r
            .completed_at
            .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
            .map(|t| format::finished_on(t.with_timezone(&chrono::Local), chrono::Local::now()))
            .unwrap_or_else(|| "–".into());
    }
    match (r.status, r.eta) {
        (Status::Stalled | Status::Paused | Status::Queued | Status::Error, _) => "∞".into(),
        (_, Some(d)) => format::left(d),
        _ => "–".into(),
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
        eta: when(r).into(),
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
fn rss_logger(ui: slint::Weak<AppWindow>) -> Option<slint::Timer> {
    std::env::var_os("MEMBRANE_RSS_LOG")?;
    let start = std::time::Instant::now();
    let t = slint::Timer::default();
    t.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(5),
        move || {
            let Some(engine) = APP.with(|a| a.try_borrow().ok()?.as_ref()?.0.engine.clone()) else {
                return;
            };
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

// ---- Settings, data cap, queue and seeding rules ----

impl App {
    /// Once a second: count data, run the queue, seeding goals and data cap, set the
    /// speed limits for this moment, and fill in what the engine doesn't know.
    fn tick(&mut self, ui: &AppWindow, mut rows: Vec<TorrentRow>) -> Vec<TorrentRow> {
        let now = chrono::Local::now();
        let today = now.date_naive();
        let unix = now.timestamp();
        let engine = self.engine().clone();
        let s = self.settings.settings.clone();

        if let Some(ended) = self.usage.roll(today) {
            let ids = ids_of(&rows, &ended.paused_by_cap);
            if !ids.is_empty() {
                engine.resume(&ids);
                self.notice(ui, "New month: the data cap starts again, paused torrents resumed.".into());
            }
        }
        self.usage.count(today, engine.transferred());

        self.meta.observe(&rows, unix, |r| finished_time(&engine, r));

        // Finished downloads: notify, and move out of the unfinished folder.
        let done: HashSet<usize> = rows
            .iter()
            .filter(|r| !r.pending && r.total_bytes > 0 && r.done_bytes >= r.total_bytes)
            .map(|r| r.id)
            .collect();
        if let Some(before) = &self.finished
            && s.app.notify_finished
        {
            for r in rows.iter().filter(|r| done.contains(&r.id) && !before.contains(&r.id)) {
                notify::send("Download finished", &r.name);
            }
        }
        self.finished = Some(done.clone());
        if !self.meta.staged.is_empty() {
            let candidates: Vec<usize> = done.iter().copied().filter(|id| !self.moving.contains(id)).collect();
            for id in candidates {
                let Some(from) = engine.output_folder(id) else { continue };
                let Some(to) = self.meta.staged.get(&from).cloned() else { continue };
                self.moving.insert(id);
                engine.relocate(id, to, move |result| {
                    with_app_later(move |app, ui| {
                        app.moving.remove(&id);
                        app.applied.remove(&id);
                        // Single files share the unfinished folder itself: keep the entry
                        // while another torrent still downloads there.
                        let engine = app.engine().clone();
                        let shared = engine
                            .snapshot()
                            .iter()
                            .any(|r| r.id != id && engine.output_folder(r.id).as_deref() == Some(from.as_path()));
                        if !shared {
                            app.meta.unstage(&from);
                        }
                        if let Err(e) = result {
                            tracing::warn!("moving finished files: {e:#}");
                            app.notice(
                                ui,
                                format!(
                                    "Could not move the finished files: {}",
                                    membrane_core::friendly_error(&format!("{e:#}"))
                                ),
                            );
                        }
                    })
                });
            }
        }

        // Data cap.
        let used = self.usage.month.used(s.cap.count_uploads);
        let cap = s.cap.bytes();
        let over = s.cap.on && cap > 0 && used >= cap;
        self.check_cap(ui, &rows, used, cap, over);

        // Download queue (held while the cap has paused everything).
        let hold = over && s.cap.action == CapAction::Pause;
        let step = self.queue.step(
            &rows,
            &mut self.meta,
            s.connections.active_downloads,
            hold,
            Instant::now(),
        );
        if !step.pause.is_empty() {
            engine.pause(&step.pause);
        }
        if !step.start.is_empty() {
            engine.resume(&step.start);
        }

        // Seeding goals.
        for r in &rows {
            if rules::seeding_done(r, &self.meta, &s.seeding, unix) {
                let then = rules::seeding_for(r, &self.meta, &s.seeding).then;
                self.meta.set_goal_done(&r.info_hash);
                match then {
                    SeedAction::Pause => engine.pause(&[r.id]),
                    SeedAction::Remove => {
                        engine.remove(&[r.id], false);
                        self.meta.forget(&r.info_hash);
                        self.notice(ui, format!("Seeding goal reached, removed from the list: {}", r.name));
                    }
                }
            }
        }

        // Speed limits for this minute.
        let scheduled = rules::schedule_active(&s.schedule, now.naive_local());
        let slow = over && s.cap.action == CapAction::Slow;
        let (d, u) = rules::limits(&s, scheduled, slow);
        self.global_limits = (self.base.env_limits.0.or(d), self.base.env_limits.1.or(u));
        engine.set_limits(self.global_limits.0, self.global_limits.1);

        for r in &mut rows {
            if r.pending {
                continue;
            }
            if r.status == Status::Paused && self.meta.is_queued(&r.info_hash) {
                r.status = Status::Queued;
            }
            r.uploaded_bytes = self.meta.uploaded(r);
            r.completed_at = self.meta.get(&r.info_hash).and_then(|m| m.completed);
            if let Some(name) = self.meta.get(&r.info_hash).and_then(|m| m.name.clone()) {
                r.name = name;
            }
        }
        self.apply_torrent_limits(&rows);

        if self.last_save.elapsed() >= SAVE_EVERY {
            self.last_save = Instant::now();
            self.usage.save();
            self.meta.save();
        }
        if self.restart_at.is_some_and(|t| Instant::now() >= t) {
            self.restart_at = None;
            self.restart_engine(ui);
        }
        rows
    }

    fn check_cap(&mut self, ui: &AppWindow, rows: &[TorrentRow], used: u64, cap: u64, over: bool) {
        let s = self.settings.settings.cap.clone();
        let month = &mut self.usage.month;
        // Cap raised or switched off after it was reached: carry on.
        if month.capped && !over {
            month.capped = false;
            let ids = ids_of(rows, &std::mem::take(&mut month.paused_by_cap));
            self.usage.mark();
            if !ids.is_empty() {
                self.engine().resume(&ids);
            }
            return;
        }
        if !s.on || cap == 0 {
            return;
        }
        let of = format!("{} of {}", format::size(used), format::size(cap));
        let month = &mut self.usage.month;
        if !month.warned && used as f64 >= cap as f64 * 0.8 && !over {
            month.warned = true;
            self.usage.mark();
            let text = format!("80 % of this month's data cap used: {of}.");
            notify::send("Data cap", &text);
            self.notice(ui, text);
        }
        if over && !self.usage.month.capped {
            let month = &mut self.usage.month;
            month.capped = true;
            month.warned = true;
            let next = next_month_name();
            let text = match s.action {
                CapAction::Pause => {
                    let live: Vec<&TorrentRow> = rows
                        .iter()
                        .filter(|r| !r.pending && !matches!(r.status, Status::Paused | Status::Error))
                        .collect();
                    month.paused_by_cap = live.iter().map(|r| r.info_hash.clone()).collect();
                    let ids: Vec<usize> = live.iter().map(|r| r.id).collect();
                    self.engine().pause(&ids);
                    format!("Data cap reached ({of}). All torrents paused until {next}.")
                }
                CapAction::Slow => format!("Data cap reached ({of}). Speeds held to 1 MB/s until {next}."),
                CapAction::Notify => format!("Data cap reached: {of} this month."),
            };
            self.usage.mark();
            self.usage.save();
            notify::send("Data cap reached", &text);
            self.notice(ui, text);
        }
    }

    /// Things to do once an engine is up: keep the port it picked, note if it moved.
    fn after_engine_start(&mut self) {
        let st = self.engine().port_status();
        self.port_note = if st.moved {
            format!(
                "Port {} was busy or reserved, so this session uses {}",
                self.settings.settings.network.port, st.port
            )
        } else {
            String::new()
        };
        // An automatic port is picked once and then kept, so routers and peers can rely on it.
        if self.settings.settings.network.port == 0 && st.port != 0 {
            self.settings.settings.network.port = st.port;
            self.settings.save();
        }
    }

    /// Network and connection settings are fixed when the engine starts: start a new one.
    /// Torrents come back from the saved session without a full check.
    fn restart_engine(&mut self, ui: &AppWindow) {
        tracing::info!("restarting the engine for new network settings");
        self.usage.count(chrono::Local::now().date_naive(), self.engine().transferred());
        let opts = self.base.options(&self.settings.settings);
        // Make sure nothing else holds the engine, so it shuts down (and frees the port)
        // before the new one starts.
        self.add.task = None;
        let old = self.engine.take();
        drop(old);
        match Engine::start(opts) {
            Ok(e) => self.engine = Some(Rc::new(e)),
            Err(e) => {
                tracing::warn!("restarting the engine: {e:#}");
                self.notice(ui, format!("Could not start with the new network settings: {e:#}"));
                // Fall back to what worked before.
                let mut opts = self.base.options(&self.settings.settings);
                opts.listen_port = None;
                self.engine = Some(Rc::new(Engine::start(opts).expect("engine")));
            }
        }
        self.usage.engine_restarted();
        // A new engine knows no per-torrent caps yet.
        self.applied.clear();
        self.after_engine_start();
        self.push_settings(ui);
        self.refresh(ui);
    }

    fn apply_theme(&self, ui: &AppWindow) {
        let theme = match std::env::var("MEMBRANE_THEME").as_deref() {
            Ok("dark") => 1,
            Ok("light") => 0,
            _ => settings_view::theme_value(self.settings.settings.app.theme),
        };
        ui.global::<Tokens>().set_theme(theme);

    }

    fn push_settings(&self, ui: &AppWindow) {
        let folder = self.base.folder(&self.settings.settings);
        self.settings_view.push(ui, &self.settings.settings, &folder);
        let d = ui.global::<SettingsData>();
        d.set_settings_file(
            self.settings
                .path
                .as_ref()
                .map_or("memory only (--no-state)".into(), |p| p.display().to_string())
                .into(),
        );
    }

    /// The parts of the settings pages that change by themselves.
    fn push_live(&self, ui: &AppWindow, down: f64, up: f64) {
        let now = chrono::Local::now();
        let s = &self.settings.settings;
        self.settings_view.push_usage(ui, s, &self.usage.month, now.date_naive());
        let d = ui.global::<SettingsData>();
        d.set_down_now(format!("now {}", format::speed(down)).into());
        d.set_up_now(format!("now {}", format::speed(up)).into());
        d.set_sched_active(rules::schedule_active(&s.schedule, now.naive_local()));
        let st = self.engine().port_status();
        let (state, label, note) = if st.port == 0 {
            (2, "Not listening", "No free port found: peers can't connect to you".to_owned())
        } else if st.reached {
            (0, "Open", format!("TCP and uTP on {} · peers on the internet reach you", st.port))
        } else if st.moved {
            (2, "Moved", self.port_note.clone())
        } else {
            (1, "Listening", format!("TCP and uTP on {} · open once a peer connects in", st.port))
        };
        d.set_port_state(state);
        d.set_port_label(label.into());
        d.set_port_note(note.into());
        d.set_network_note(if self.restart_at.is_some() {
            "Reconnecting with the new settings…".into()
        } else {
            SharedString::new()
        });
        let mut notes = Vec::new();
        if self.base.env_limits != (None, None) {
            notes.push("MEMBRANE_DOWN_LIMIT / MEMBRANE_UP_LIMIT override these limits.".to_owned());
        }
        d.set_limits_note(notes.join(" ").into());
    }

    /// Something on the settings pages changed. Apply what can be applied at once; a new
    /// engine for the rest, a moment after the last change.
    fn settings_changed(&mut self, ui: &AppWindow) {
        let old = self.settings.settings.clone();
        let mut new = self.settings_view.read(ui, &old);
        new.schedule.days = self.settings_view.sched_days();
        if new == old {
            return;
        }
        if new.app.open_at_login != old.app.open_at_login
            && let Err(e) = autostart::set(new.app.open_at_login)
        {
            self.notice(ui, format!("Could not change opening at login: {e}"));
            new.app.open_at_login = old.app.open_at_login;
        }
        if new.cap.value != old.cap.value || new.cap.unit != old.cap.unit || new.cap.on != old.cap.on {
            // A new cap gets its own 80 % warning.
            self.usage.month.warned = false;
            self.usage.mark();
        }
        let restart = engine_key(&self.base, &new) != engine_key(&self.base, &old);
        self.settings.settings = new;
        self.settings.save();
        self.apply_theme(ui);
        if restart {
            self.restart_at = Some(Instant::now() + RESTART_DELAY);
        }
        let down: f64 = self.list.all().iter().map(|r| r.down_speed).sum();
        let up: f64 = self.list.all().iter().map(|r| r.up_speed).sum();
        self.push_live(ui, down, up);
    }

    /// A field lost focus: apply it, then show every value cleaned up.
    fn settings_commit(&mut self, ui: &AppWindow) {
        self.settings_changed(ui);
        self.push_settings(ui);
    }

    fn change_folder(&mut self, _ui: &AppWindow) {
        if self.native_dialog_open {
            return;
        }
        self.native_dialog_open = true;
        let start = self.base.folder(&self.settings.settings);
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title("Save new torrents to")
                .set_directory(start)
                .pick_folder();
            with_app_later(move |app, ui| {
                app.native_dialog_open = false;
                if let Some(path) = picked {
                    app.settings.settings.downloads.folder = path.clone();
                    app.settings.save();
                    app.last_folder.save(&path);
                    app.push_settings(ui);
                    if app.base.cli_dir.is_none() {
                        app.restart_at = Some(Instant::now() + RESTART_DELAY);
                    }
                }
            });
        });
    }
}

fn wire_settings(ui: &AppWindow) {
    let d = ui.global::<SettingsData>();
    d.on_changed(|| with_app(|app, ui| app.settings_changed(ui)));
    d.on_commit(|| with_app(|app, ui| app.settings_commit(ui)));
    d.on_slider_moved(|which, pos| {
        with_app(move |app, ui| {
            app.settings_view.slider(ui, which, pos);
            app.settings_changed(ui);
        })
    });
    d.on_toggle_day(|i| {
        with_app(move |app, ui| {
            app.settings_view.toggle_day(i.max(0) as usize);
            app.settings_changed(ui);
        })
    });
    d.on_change_folder(|| with_app(|app, ui| app.change_folder(ui)));
    d.on_search_edited(|text| with_app(move |app, ui| app.settings_view.search(ui, &text)));
    ui.on_view_changed(|view| {
        with_app(move |app, ui| {
            if view == 1 {
                let down: f64 = app.list.all().iter().map(|r| r.down_speed).sum();
                let up: f64 = app.list.all().iter().map(|r| r.up_speed).sum();
                app.push_live(ui, down, up);
            } else {
                ui.invoke_focus_list();
            }
        })
    });
}

/// Engine ids of the torrents with these info hashes.
fn ids_of(rows: &[TorrentRow], hashes: &[String]) -> Vec<usize> {
    rows.iter()
        .filter(|r| hashes.contains(&r.info_hash))
        .map(|r| r.id)
        .collect()
}

/// For a torrent that was already finished when Membrane first saw it: when its files
/// were last written.
fn finished_time(engine: &Engine, r: &TorrentRow) -> Option<i64> {
    let path = engine.local_path(r.id, None)?;
    newest_mtime(&path, 3)
}

fn newest_mtime(path: &Path, depth: u32) -> Option<i64> {
    let meta = std::fs::metadata(path).ok()?;
    let own = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs() as i64;
    if !meta.is_dir() || depth == 0 {
        return Some(own);
    }
    let newest = std::fs::read_dir(path)
        .ok()?
        .flatten()
        .take(500)
        .filter_map(|e| newest_mtime(&e.path(), depth - 1))
        .max();
    Some(newest.unwrap_or(own))
}

/// "January 1" for the month after this one.
fn next_month_name() -> String {
    use chrono::Datelike;
    let today = chrono::Local::now().date_naive();
    let first = today
        .with_day(1)
        .and_then(|d| d.checked_add_months(chrono::Months::new(1)))
        .unwrap_or(today);
    format!("{} 1", first.format("%B"))
}

fn file_row(l: &Line) -> FileRow {
    FileRow {
        depth: l.depth as i32,
        name: l.name.as_str().into(),
        size: format::size(l.len).into(),
        checked: l.checked as i32,
        folder: l.folder,
        expanded: l.expanded,
    }
}

/// librqbit keeps every file of a torrent open. Debian allows 1,024 open files by default
/// (soft limit), so a torrent with thousands of files failed to start. Raise the soft limit
/// to the hard one, as other clients do. Windows has no such limit.
fn raise_open_file_limit() {
    #[cfg(unix)]
    // SAFETY: getrlimit/setrlimit with a valid, initialised struct.
    unsafe {
        let mut r = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut r) == 0 && r.rlim_cur < r.rlim_max {
            r.rlim_cur = r.rlim_max;
            if libc::setrlimit(libc::RLIMIT_NOFILE, &r) != 0 {
                tracing::info!("could not raise the open file limit");
            }
        }
    }
}
