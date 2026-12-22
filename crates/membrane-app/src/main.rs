// Release builds on Windows are GUI programs: no console window opens with them.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! Membrane desktop app: the engine behind a Tauri window (see `view`).
//!
//! Usage: `membrane [--dir DOWNLOAD_DIR] [--state STATE_DIR | --no-state] [--background] [MAGNET | URL | FILE.torrent]...`
//! or `membrane [--state STATE_DIR] --quit`.
//!
//! One Membrane runs per state folder: a second start hands its magnet links and files to the
//! running one (see `instance`). `--background` starts in the tray (used when opening at login).
//! `--quit` asks the running one to quit and waits until it has (the installer uses it).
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
//! Hidden: `--record-swarm` (or `MEMBRANE_RECORD=1`) records how the swarm of each
//! downloading torrent behaves, with no addresses or names, into `recordings` in the state
//! folder, to fit the engine bench to real swarms (see `membrane_engine::record`).
//!
//! Settings are kept in `settings.toml` (see `settings::default_path`); with `--state DIR`
//! they are kept in that folder instead, and `--no-state` keeps nothing.

mod autostart;
mod detail_view;
mod feeds;
mod feeds_view;
mod file_icons;
mod format;
mod geo;
mod handlers;
mod icon;
mod import;
mod import_view;
mod instance;
mod list;
mod menus;
mod notify;
mod open;
mod paths;
mod piece_map;
mod remote;
mod rules;
mod save_folders;
mod saved;
mod scale;
mod settings;
mod settings_view;
mod space;
mod stats;
mod tray;
mod tree;
mod tree_model;
mod update;
mod update_view;
mod usage;
mod watch;
mod watch_view;
mod welcome;
mod window_state;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    num::NonZeroU32,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use detail_view::DetailView;
use list::{Added, Chip, FILTERS, Filter, ListState, SortKey};
use membrane_core::{
    AddRequest, Engine, EngineOptions, Preview, PreviewTask, Priority, Source, Status, TorrentRow,
    disk_name,
};
use settings::{CapAction, SeedAction, Settings};
use settings_view::SettingsView;
use tree::{FileTree, Line};
use tree_model::TreeModel;
use view::{Model, ModelRc, SharedString, VecModel};

mod view;
use view::*;

type AppWindow = View;

/// How long a notice stays at the bottom of the list.
const NOTICE_TIME: Duration = Duration::from_secs(8);

fn main() -> anyhow::Result<()> {
    let launched = Instant::now();
    attach_console();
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
    // How long each part of the start takes, in the log (RUST_LOG=membrane=info, the default).
    let step =
        |what: &str| tracing::info!("start: {what} at {} ms", launched.elapsed().as_millis());

    let mut dir: Option<PathBuf> = None;
    let mut state: Option<PathBuf> = paths::state_dir();
    let mut settings_path = settings::default_path();
    let mut sources = Vec::new();
    let mut background = false;
    let mut quit = false;
    let mut after_update = false;
    // Kept for a restart: where this run keeps its things.
    let mut relaunch_args: Vec<String> = Vec::new();
    let mut open_import: Option<import::Client> = None;
    let mut record_swarm = std::env::var("MEMBRANE_RECORD").is_ok_and(|v| v == "1");
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--dir" => {
                dir = args.next().map(PathBuf::from);
                if let Some(d) = &dir {
                    relaunch_args.extend(["--dir".into(), d.display().to_string()]);
                }
            }
            "--state" => {
                state = args.next().map(PathBuf::from);
                if let Some(d) = &state {
                    relaunch_args.extend(["--state".into(), d.display().to_string()]);
                }
                settings_path = state.as_ref().map(|s| s.join("settings.toml"));
            }
            "--no-state" => {
                state = None;
                settings_path = None;
            }
            "--background" => background = true,
            "--record-swarm" => {
                record_swarm = true;
                relaunch_args.push(a.clone());
            }
            "--quit" => quit = true,
            // The updater started this one: wait for the old one to be gone.
            "--after-update" => after_update = true,
            // Restarted from the welcome page, which was asked to bring torrents over.
            "--open-import" => {
                open_import = match args.next().as_deref() {
                    Some("qbittorrent") => Some(import::Client::Qbit),
                    Some("transmission") => Some(import::Client::Transmission),
                    _ => None,
                }
            }
            _ => {
                // From a web page: a quote in the link must not start a switch after it.
                let link = a
                    .get(..7)
                    .is_some_and(|s| s.eq_ignore_ascii_case("magnet:"));
                sources.push(a);
                if link {
                    sources.extend(args.by_ref());
                }
            }
        }
    }
    if quit {
        if let Some(dir) = &state
            && instance::quit_running(dir, Duration::from_secs(30))?
        {
            tracing::info!("the running Membrane has quit");
        }
        return Ok(());
    }
    if after_update && let Some(dir) = &state {
        instance::wait_until_free(dir, Duration::from_secs(30));
    }
    let mut instance = match &state {
        Some(dir) => match instance::claim(dir, &sources, background)? {
            instance::Claim::Handed => {
                tracing::info!("handed over to the running Membrane");
                return Ok(());
            }
            instance::Claim::First(guard) => guard,
        },
        None => instance::Guard::none(),
    };
    step("single instance checked");
    let store = settings::Store::load(settings_path);
    scale::apply(store.settings.app.interface_size);
    step("settings read");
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
        env_limits: (
            env_limit("MEMBRANE_DOWN_LIMIT"),
            env_limit("MEMBRANE_UP_LIMIT"),
        ),
        record_swarm: record_swarm
            .then(|| state.clone().or_else(paths::state_dir))
            .flatten()
            .map(|d| d.join("recordings")),
    };
    if let Some(d) = &base.record_swarm {
        tracing::info!("recording swarms into {}", d.display());
    }
    let engine = Rc::new(Engine::start(base.options(&store.settings))?);
    // Saved torrents come back in the background; the log says when they're all in.
    step("engine up");
    let today = chrono::Local::now().date_naive();

    // The window's runtime. Nothing is shown until `ui.show()`.
    let tauri_app = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            view::view_all,
            view::view_call,
            view::view_set,
            view::window_frame
        ])
        .build(tauri::generate_context!())?;
    view::set_handle(tauri_app.handle().clone());
    step("window runtime up");

    let ui = AppWindow::new()?;
    view::install(&ui);
    ui.set_app_icon(app_icon());
    let icons: file_icons::SharedIcons = Default::default();
    let saved_sorts = store.settings.app.list_sorts.clone();
    let mut app = App {
        engine: Some(engine.clone()),
        settings: store,
        base,
        settings_view: SettingsView::new(&ui),
        stats: stats::StatsView::new(&ui),
        usage: usage::Usage::load(state.as_deref(), today),
        meta: rules::Meta::load(state.as_deref()),
        queue: rules::Queue::default(),
        downloading: HashSet::new(),
        moving: HashSet::new(),
        restart_at: None,
        last_save: Instant::now(),
        port_note: String::new(),
        list: {
            let mut l = ListState::default();
            l.load_sorts(&saved_sorts);
            l
        },
        rows_model: Rc::new(VecModel::default()),
        file_icons: icons.clone(),
        statuses_model: Rc::new(VecModel::default()),
        folders_model: Rc::new(VecModel::default()),
        files_model: Rc::new({
            let icons = icons.clone();
            TreeModel::new(move |l| file_row(l, &icons))
        }),
        add: AddState::default(),
        pending_options: HashMap::new(),
        last_folder: paths::LastFolder::new(state.as_deref()),
        favorites: paths::FavoriteFolders::new(state.as_deref()),
        favorites_model: Rc::new(VecModel::default()),
        notice_until: None,
        native_dialog_open: false,
        remove_ids: Vec::new(),
        detail: DetailView::new(icons),
        import: Default::default(),
        imported_done: HashSet::new(),
        prompt: None,
        options_for: None,
        create: Default::default(),
        applied: Default::default(),
        global_limits: (None, None),
        last_export: None,
        tray: None,
        tray_failed: false,
        hidden: false,
        window: window_state::WindowState::load(state.as_deref()),
        state: state.clone(),
        handler: handlers::Handler::Nobody,
        logo_scale: 0.0,
        remote: None,
        remote_kind: None,
        remote_problem: String::new(),
        remote_retry: None,
        identity: None,
        pairing: None,
        controllers_model: Rc::new(VecModel::default()),
        controller: None,
        viewing: None,
        stash: None,
        remote_view: None,
        view_problem: String::new(),
        remote_seen: Default::default(),
        last_probe: None,
        pairing_busy: false,
        pair_note: String::new(),
        remotes_model: Rc::new(VecModel::default()),
        computers_model: Rc::new(VecModel::default()),
        updater: update_view::Updater::new(state.clone()),
        welcome: None,
        relaunch: None,
        sched_skip: false,
        space_open: false,
        space_at: None,
        feeds: feeds::Feeds::load(state.as_deref(), env!("CARGO_PKG_VERSION")),
        watch: watch::Watch::load(state.as_deref()),
        watch_open: false,
    };
    drop(engine);
    step("app state loaded");
    app.after_engine_start();
    app.sync_remote();
    app.apply_theme(&ui);
    ui.set_inspector_width(app.settings.settings.app.inspector_width.max(400.0));
    app.push_settings(&ui);
    update_view::push_settings(&app, &ui);
    app.detail.span = detail_view::speed_span(app.settings.settings.app.speed_span as i32);
    ui.global::<DetailData>()
        .set_speed_span(app.detail.span as i32);
    ui.global::<DetailData>()
        .set_swarm_folded(app.settings.settings.app.swarm_folded);
    app.detail.attach(&ui);
    app.import.attach(&ui);
    ui.global::<SettingsData>()
        .set_controllers(ModelRc::from(app.controllers_model.clone()));
    ui.global::<SettingsData>()
        .set_remotes(ModelRc::from(app.remotes_model.clone()));
    ui.set_side_computers(ModelRc::from(app.computers_model.clone()));
    ui.set_torrents(ModelRc::from(app.rows_model.clone()));
    ui.set_side_statuses(ModelRc::from(app.statuses_model.clone()));
    ui.set_side_folders(ModelRc::from(app.folders_model.clone()));
    ui.set_add_files(ModelRc::from(app.files_model.clone()));
    ui.set_add_favorites(ModelRc::from(app.favorites_model.clone()));
    app.push_computers(&ui);
    app.window.apply(&ui);
    app.sync_tray();
    if welcome::wanted(&app) {
        app.open_welcome(&ui);
    }
    if app.settings.settings.app.open_at_login {
        // Keep the entry pointing at this program, with --background.
        let _ = autostart::set(true);
    }
    let start_hidden = background && sources.is_empty() && app.tray.is_some();
    APP.with(|a| *a.borrow_mut() = Some((app, ui.as_weak())));
    wire(&ui);
    welcome::wire(&ui);
    feeds_view::wire(&ui);
    watch_view::wire(&ui);
    instance.listen(|args| with_app_later(move |app, ui| app.incoming(ui, args)));
    with_app(|app, ui| {
        app.refresh(ui);
        app.push_feeds(ui);
        app.watch_start();
        app.push_watch(ui);
        app.check_handler(ui);
        update_view::Updater::start(app, ui);
    });
    step("first look at the list");
    if start_hidden {
        with_app(|app, _| app.hidden = true);
    } else {
        ui.show()?;
        step("window made");
    }
    if let Some(client) = open_import {
        with_app(move |app, ui| app.open_import(ui, Some(client)));
    }
    if !sources.is_empty() {
        with_app(move |app, ui| app.open_sources(ui, sources, false));
    }

    let timer = crate::view::Timer::default();
    timer.start(
        crate::view::TimerMode::Repeated,
        Duration::from_secs(1),
        || with_app(|app, ui| app.refresh(ui)),
    );

    let _rss_timer = rss_logger(ui.as_weak());
    // Runs once the event loop is going: the window has had its first paint by then.
    crate::view::Timer::single_shot(Duration::ZERO, move || {
        tracing::info!("start: ready at {} ms", launched.elapsed().as_millis())
    });

    let code = tauri_app.run_return(on_window_event);
    tracing::info!("event loop ended ({code})");
    drop(timer);
    // Save what was counted, then drop the UI state and the engine.
    let mut on_exit = update_view::OnExit::Nothing;
    let mut relaunch = None;
    APP.with(|a| {
        if let Some((app, _)) = a.borrow_mut().as_mut() {
            relaunch = app.relaunch.take();
            app.usage.save();
            app.meta.save();
            app.tray = None;
            on_exit = app.updater.on_exit(app.settings.settings.updates.when);
        }
        a.borrow_mut().take()
    });
    saved::flush();
    drop(instance);
    // An update: once everything is saved and this Membrane has let go of its folder.
    let started = match on_exit {
        update_view::OnExit::Nothing => Ok(()),
        update_view::OnExit::Install {
            path,
            sha256,
            relaunch,
        } => update::run_installer(&path, &sha256, relaunch),
        update_view::OnExit::Relaunch => update::relaunch(),
    };
    if let Err(e) = started {
        tracing::warn!("update: {e:#}");
    }
    if let Some(more) = relaunch
        && let Err(e) = welcome::relaunch(&relaunch_args, &more)
    {
        tracing::warn!("restarting: {e:#}");
    }
    Ok(())
}

/// A Windows release build has no console. Started from a terminal, it writes its log and
/// `MEMBRANE_RSS_LOG` lines to that terminal; redirected (`2> log.txt`), to the file.
fn attach_console() {
    #[cfg(all(windows, not(debug_assertions)))]
    // SAFETY: plain calls without pointers; only when stderr goes nowhere.
    unsafe {
        use windows_sys::Win32::System::Console::{
            ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE,
        };
        let err = GetStdHandle(STD_ERROR_HANDLE);
        if err.is_null() || err == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

fn app_icon() -> crate::view::Image {
    let (size, px) = icon::rgba(icon::Kind::App, 64);
    let buf = crate::view::SharedPixelBuffer::clone_from_slice(&px, size, size);
    crate::view::Image::from_rgba8(buf)
}

thread_local! {
    static APP: RefCell<Option<(App, crate::view::Weak)>> = const { RefCell::new(None) };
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
    crate::view::Timer::single_shot(Duration::ZERO, move || with_app(f));
}

/// Runs `f` on the app now, if it isn't busy: for window actions that answer.
pub(crate) fn try_with_app(f: &mut dyn FnMut(&mut App, &AppWindow)) {
    APP.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut()
            && let Some((app, ui)) = guard.as_mut()
            && let Some(ui) = ui.upgrade()
        {
            f(app, &ui);
        }
    });
}

/// Same, from any thread.
fn with_app_later(f: impl FnOnce(&mut App, &AppWindow) + Send + 'static) {
    let _ = crate::view::invoke_from_event_loop(move || with_app(f));
}

fn after(delay: Duration, f: impl FnOnce(&mut App, &AppWindow) + 'static) {
    crate::view::Timer::single_shot(delay, move || with_app(f));
}

fn wire(ui: &AppWindow) {
    update_view::wire(ui);
    ui.on_inspector_width_changed(|w| {
        with_app(move |app, _ui| {
            if app.settings.settings.app.inspector_width != w {
                app.settings.settings.app.inspector_width = w;
                app.settings.save();
            }
        })
    });
    ui.on_filter_changed(|i| {
        with_app(move |app, ui| {
            let filter = match usize::try_from(i).unwrap_or(0) {
                k if k >= list::FOLDER_KEY => match app.favorites.list.get(k - list::FOLDER_KEY) {
                    Some(f) => Filter::Folder(f.clone()),
                    None => Filter::default(),
                },
                k => Filter::Status(k),
            };
            app.list.set_filter(filter);
            app.push_list(ui);
        })
    });
    ui.on_search_edited(|text| {
        with_app(move |app, ui| {
            app.list.set_search(&text);
            app.push_list(ui);
        })
    });
    ui.on_sort_pick(|key| {
        with_app(move |app, ui| {
            if let Some(key) = SortKey::from_index(key) {
                app.list.pick_sort(key);
                app.save_sorts();
                app.push_list(ui);
            }
        })
    });
    // "desc" is the other way round from the key's own order (Smallest first, Z to A).
    ui.on_sort_order(|rev| {
        with_app(move |app, ui| {
            app.list.set_sort_rev(rev);
            app.save_sorts();
            app.push_list(ui);
        })
    });
    ui.on_list_filter(|what, value| {
        with_app(move |app, ui| {
            match what.as_str() {
                "chip" => {
                    let (kind, v) = value.split_once(':').unwrap_or((value.as_str(), ""));
                    let chip = match kind {
                        "folder" => Some(Chip::Folder(PathBuf::from(v))),
                        "tracker" => Some(Chip::Tracker(v.to_owned())),
                        "added" => [Added::Today, Added::Week, Added::Month]
                            .get(v.parse::<usize>().unwrap_or(9))
                            .map(|a| Chip::Added(*a)),
                        "name" => Some(Chip::Name(v.trim().to_lowercase())),
                        _ => None,
                    };
                    if let Some(chip) = chip {
                        app.list.toggle_chip(chip);
                    }
                }
                "remove" => app.list.remove_chip(value.parse().unwrap_or(usize::MAX)),
                "clear" => app.list.clear_chips(),
                "favorite" => {
                    if !value.trim().is_empty() {
                        app.favorites.toggle(Path::new(value.trim()));
                    }
                }
                _ => return,
            }
            app.push_list(ui);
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
            if app.viewing.is_some() {
                return;
            }
            if let Some(path) = app.engine().local_path(id, None) {
                open::reveal(&path);
            }
        })
    });
    ui.on_open_folder_selected(|| {
        with_app(|app, _| {
            if app.viewing.is_some() {
                return;
            }
            if let Some(path) = app
                .list
                .focused()
                .and_then(|r| app.engine().local_path(r.id, None))
            {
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
            let ids = app.list.selected_ids();
            if app.viewing.is_some() {
                app.send_viewed("/api/resume", serde_json::json!({ "ids": ids }));
            } else {
                app.resume_ids(&ids);
            }
        })
    });
    ui.on_pause_selected(|| {
        with_app(|app, _| {
            let ids = app.list.selected_ids();
            if app.viewing.is_some() {
                app.send_viewed("/api/pause", serde_json::json!({ "ids": ids }));
            } else {
                app.pause_ids(&ids);
            }
        })
    });
    ui.on_remove_selected(|| with_app(|app, ui| app.ask_remove(ui)));
    ui.on_remove_confirm(|delete| {
        with_app(move |app, ui| {
            let ids = std::mem::take(&mut app.remove_ids);
            if app.viewing.is_some() {
                app.send_viewed(
                    "/api/remove",
                    serde_json::json!({ "ids": ids, "delete_files": delete }),
                );
            } else {
                app.remove_torrents(&ids, delete);
            }
            ui.set_remove_open(false);
            ui.invoke_focus_list();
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
    ui.on_add_file_priority(|line, p| {
        with_app(move |app, ui| {
            let p = priority_from_code(p);
            app.files_model
                .tree
                .borrow_mut()
                .set_priority(line.max(0) as usize, p);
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
            if let Some(r) = app.folder_row(i).filter(|r| !r.make) {
                ui.set_add_save_dir(r.path.display().to_string());
                app.push_add(ui);
            }
        })
    });
    ui.on_add_expand_folder(|i| {
        with_app(move |app, ui| {
            if let Some(r) = app.folder_row(i) {
                app.add.browse.toggle(&r.path);
                app.push_add(ui);
            }
        })
    });
    ui.on_add_make_folder(|i, name| {
        with_app(move |app, ui| {
            let Some(r) = app.folder_row(i) else {
                return;
            };
            match app.add.browse.make(&r.path, &name) {
                Ok(dir) => ui.set_add_save_dir(dir.display().to_string()),
                Err(e) => app.notice(ui, format!("Could not make the folder: {e}")),
            }
            app.push_add(ui);
        })
    });
    ui.on_add_favorite_folder(|i| {
        with_app(move |app, ui| {
            if let Some(r) = app.folder_row(i).filter(|r| !r.make) {
                app.favorites.toggle(&r.path);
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
    ui.on_add_unfavorite(|i| {
        with_app(move |app, ui| {
            if let Some(r) = app.folder_row(i).filter(|r| r.depth == 0 && !r.make) {
                app.favorites.toggle(&r.path);
                app.push_add(ui);
            }
        })
    });
    ui.on_add_show_existing(|| with_app(|app, ui| app.show_existing(ui)));
    ui.on_add_add_trackers(|| with_app(|app, ui| app.add_existing_trackers(ui)));
    ui.on_add_add_web_seeds(|| with_app(|app, ui| app.add_existing_web_seeds(ui)));
    ui.on_add_confirm(|| with_app(|app, ui| app.confirm_add(ui)));
    ui.on_add_cancel(|| with_app(|app, ui| app.close_add(ui)));

    ui.on_close_requested(|| with_app(|app, ui| app.close_requested(ui)));

    wire_detail(ui);
    menus::wire(ui);
    menus::wire_context_menus(ui);
    wire_settings(ui);
}

fn wire_detail(ui: &AppWindow) {
    let d = ui.global::<DetailData>();
    d.on_tab_changed(|tab| {
        with_app(move |app, ui| {
            app.detail.show_tab(tab.clamp(0, 4) as usize);
            app.push_detail(ui);
        })
    });
    // Sort buttons of the Trackers, Peers and Files tabs.
    fn resort(ui: &AppWindow, app: &mut App, f: impl FnOnce(&mut DetailView)) {
        f(&mut app.detail);
        app.detail.push_sorts(&ui.global::<DetailData>());
        app.push_detail(ui);
    }
    d.on_tracker_sort_pick(|k| {
        with_app(move |app, ui| resort(ui, app, |v| v.sort_trackers(k.max(0) as usize)))
    });
    d.on_tracker_sort_order(|desc| {
        with_app(move |app, ui| resort(ui, app, |v| v.tracker_sort.desc = desc))
    });
    d.on_peer_sort_pick(|k| {
        with_app(move |app, ui| resort(ui, app, |v| v.sort_peers(k.max(0) as usize)))
    });
    d.on_peer_sort_order(|desc| {
        with_app(move |app, ui| resort(ui, app, |v| v.peer_sort.desc = desc))
    });
    d.on_file_sort_pick(|k| {
        with_app(move |app, ui| resort(ui, app, |v| v.sort_files(Some(k.max(0) as usize), None)))
    });
    d.on_file_sort_order(|desc| {
        with_app(move |app, ui| resort(ui, app, |v| v.sort_files(None, Some(desc))))
    });
    d.on_speed_span_picked(|secs| {
        with_app(move |app, ui| {
            let secs = detail_view::speed_span(secs);
            app.settings.settings.app.speed_span = secs as u32;
            app.settings.save();
            app.detail.span = secs;
            ui.global::<DetailData>().set_speed_span(secs as i32);
            app.push_detail(ui);
        })
    });
    d.on_swarm_fold_changed(|folded| {
        with_app(move |app, ui| {
            app.settings.settings.app.swarm_folded = folded;
            app.settings.save();
            ui.global::<DetailData>().set_swarm_folded(folded);
        })
    });
    d.on_short_names_changed(|on| {
        with_app(move |app, _ui| {
            app.settings.settings.app.short_file_names = on;
            app.settings.save();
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
            // One address, or a pasted list with one per line.
            let urls: Vec<&str> = url.split_whitespace().collect();
            if urls.is_empty() {
                return;
            }
            let list = urls.len() > 1;
            for u in urls {
                app.engine().add_tracker(id, u, !list);
            }
            let d = ui.global::<DetailData>();
            d.set_adding_tracker(false);
            d.set_new_tracker(SharedString::new());
            after(Duration::from_millis(400), |app, ui| app.refresh(ui));
        })
    });
    d.on_announce_tracker(|url| {
        with_app(move |app, _| {
            if let Some(id) = app.list.focused().map(|r| r.id) {
                app.engine().reannounce_tracker(id, &url);
                after(Duration::from_millis(400), |app, ui| app.refresh(ui));
            }
        })
    });
    d.on_remove_tracker(|url| {
        with_app(move |app, ui| {
            let Some(id) = app.list.focused().map(|r| r.id) else {
                return;
            };
            app.engine().remove_tracker(id, &url);
            after(Duration::from_millis(200), |app, ui| app.refresh(ui));
            let _ = ui;
        })
    });
    d.on_add_web_seed(|url| {
        with_app(move |app, _| {
            let Some(id) = app.list.focused().map(|r| r.id) else {
                return;
            };
            // One address, or a pasted list with one per line.
            let urls: Vec<&str> = url.split_whitespace().collect();
            let list = urls.len() > 1;
            for u in urls {
                app.engine().add_web_seed(id, u, !list);
            }
            after(Duration::from_millis(400), |app, ui| app.refresh(ui));
        })
    });
    d.on_remove_web_seed(|url| {
        with_app(move |app, _| {
            if let Some(id) = app.list.focused().map(|r| r.id) {
                app.engine().remove_web_seed(id, &url);
                after(Duration::from_millis(200), |app, ui| app.refresh(ui));
            }
        })
    });
    d.on_file_expand(|line| {
        with_app(move |app, ui| {
            app.detail
                .expand(line.max(0) as usize, &ui.global::<DetailData>())
        })
    });
    d.on_files_window(|from, span| {
        with_app(move |app, ui| {
            app.detail.files_window(
                from.max(0) as usize,
                span.max(0) as usize,
                &ui.global::<DetailData>(),
            )
        })
    });
    d.on_pieces_window(|from, span, per_row| {
        with_app(move |app, ui| {
            let engine = app.engine().clone();
            app.detail
                .pieces_window(from, span, per_row, &engine, &ui.global::<DetailData>())
        })
    });
    d.on_file_search(|q| {
        with_app(move |app, ui| {
            app.detail
                .search_files(q.as_str(), &ui.global::<DetailData>())
        })
    });
    d.on_file_open(|line| {
        with_app(move |app, ui| {
            let Some((id, file)) = app.detail.file_at(line.max(0) as usize) else {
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
    d.on_file_toggle(|line| {
        with_app(move |app, ui| {
            let line = line.max(0) as usize;
            if let Some(p) = app.detail.toggle_priority(line) {
                app.set_priority(ui, line, p);
            }
        })
    });
    d.on_file_priority(|line, p| {
        let p = priority_from_code(p);
        with_app(move |app, ui| app.set_priority(ui, line.max(0) as usize, p))
    });
}

/// The window's priority numbers: 0 high, 1 normal, 2 skip, 4 max (3 is a mixed folder).
fn priority_from_code(p: i32) -> Priority {
    match p {
        0 => Priority::High,
        2 => Priority::Skip,
        4 => Priority::Max,
        _ => Priority::Normal,
    }
}

/// What the window runtime reports: the window's ✕, files dragged onto it, its size and
/// state. The window is only ever closed by the app (to the tray or to quit).
fn on_window_event(_h: &tauri::AppHandle, event: tauri::RunEvent) {
    use tauri::{DragDropEvent, RunEvent, WindowEvent};
    match event {
        // The last window closed: Membrane keeps running in the tray. `quit` ends it with a code.
        RunEvent::ExitRequested {
            code: None, api, ..
        } => api.prevent_exit(),
        RunEvent::WindowEvent { label, event, .. } if label == view::MAIN => match event {
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                with_app(|app, ui| app.close_requested(ui));
            }
            WindowEvent::Resized(_) | WindowEvent::Moved(_) | WindowEvent::Focused(_) => {
                with_app(|_, ui| ui.set_window_maximized(ui.is_maximized()))
            }
            WindowEvent::DragDrop(DragDropEvent::Enter { .. } | DragDropEvent::Over { .. }) => {
                with_app(|_, ui| ui.set_drop_hover(true))
            }
            WindowEvent::DragDrop(DragDropEvent::Leave) => {
                with_app(|_, ui| ui.set_drop_hover(false))
            }
            WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
                with_app(move |app, ui| {
                    ui.set_drop_hover(false);
                    app.dropped(ui, paths, Vec::new());
                });
            }
            _ => return,
        },
        // The Add torrent window: its ✕ cancels; a .torrent dropped on it is the one to add.
        RunEvent::WindowEvent { label, event, .. } if label == view::ADD => match event {
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                with_app(|app, ui| app.close_add(ui));
            }
            WindowEvent::DragDrop(DragDropEvent::Enter { .. } | DragDropEvent::Over { .. }) => {
                with_app(|_, ui| ui.set_add_drop_hover(true))
            }
            WindowEvent::DragDrop(DragDropEvent::Leave) => {
                with_app(|_, ui| ui.set_add_drop_hover(false))
            }
            WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
                with_app(move |app, ui| {
                    ui.set_add_drop_hover(false);
                    if let Some(p) = paths.into_iter().next() {
                        let text = p.display().to_string();
                        if Source::parse(&text).is_some() {
                            ui.set_add_source(text.as_str().into());
                            app.source_edited(ui, &text);
                        }
                    }
                });
            }
            _ => return,
        },
        _ => return,
    }
    view::flush();
}

/// How full a disk is, 0 to 1, from `paths::disk_space` (free, size).
fn disk_used(disk: Option<(u64, u64)>) -> f32 {
    match disk {
        Some((free, all)) if all > 0 => all.saturating_sub(free) as f32 / all as f32,
        _ => 0.0,
    }
}

#[derive(Default)]
struct AddState {
    source: Option<Source>,
    preview: Option<Preview>,
    task: Option<PreviewTask>,
    error: Option<String>,
    /// Bumped on every edit so late answers for old text are ignored.
    generation: u64,
    /// Subfolders opened under the favourites, and the Save to rows as last shown.
    browse: save_folders::Browse,
    folder_rows: Vec<save_folders::Row>,
}

/// This torrent's own speed caps and seeding goal, from the Add torrent window.
#[derive(Debug, Clone, PartialEq)]
struct AddOptions {
    down_limit: Option<settings::Rate>,
    up_limit: Option<settings::Rate>,
    seeding: Option<settings::Seeding>,
}

impl AddOptions {
    /// Reads the window's fields: a ratio, days, and speeds in MB/s. Empty fields follow
    /// Settings; a seeding goal fills what was left empty from the one in Settings.
    fn read(ratio: &str, days: &str, down: &str, up: &str, global: &settings::Seeding) -> Self {
        let num = |t: &str| settings::parse_number(t).filter(|v| *v > 0.0);
        let rate = |t: &str| num(t).map(settings::Rate::mb);
        let (ratio, days) = (num(ratio), num(days));
        Self {
            down_limit: rate(down),
            up_limit: rate(up),
            seeding: (ratio.is_some() || days.is_some()).then(|| settings::Seeding {
                ratio: ratio.unwrap_or(global.ratio),
                days: days.unwrap_or(global.days),
                then: global.then,
            }),
        }
    }

    fn is_empty(&self) -> bool {
        self.down_limit.is_none() && self.up_limit.is_none() && self.seeding.is_none()
    }
}

/// What the engine is started with besides the settings.
struct EngineBase {
    /// `--dir`: overrides the download folder in Settings for this run.
    cli_dir: Option<PathBuf>,
    state: Option<PathBuf>,
    initial_peers: Vec<std::net::SocketAddr>,
    /// `MEMBRANE_DOWN_LIMIT` / `MEMBRANE_UP_LIMIT`, which win over Settings.
    env_limits: (Option<NonZeroU32>, Option<NonZeroU32>),
    /// `--record-swarm`: where swarm recordings go.
    record_swarm: Option<PathBuf>,
}

impl EngineBase {
    fn folder(&self, s: &Settings) -> PathBuf {
        self.cli_dir
            .clone()
            .or_else(|| {
                (!s.downloads.folder.as_os_str().is_empty()).then(|| s.downloads.folder.clone())
            })
            .unwrap_or_else(paths::default_download_dir)
    }

    fn options(&self, s: &Settings) -> EngineOptions {
        let mut o = EngineOptions::new(self.folder(s));
        o.state_dir = self.state.as_ref().map(|d| d.join("session"));
        o.initial_peers = self.initial_peers.clone();
        o.record_swarm = self.record_swarm.clone();
        o.peers_per_torrent = s.connections.per_torrent as usize;
        o.peers_total = s.connections.total as usize;
        o.listen_port = (s.network.port != 0).then_some(s.network.port);
        o.upnp = s.network.upnp;
        o.enable_dht = s.network.discovery;
        o.enable_pex = s.network.discovery;
        o.enable_lsd = s.network.discovery;
        o.encryption = match s.network.encryption {
            settings::Encryption::Off => membrane_core::Encryption::Off,
            settings::Encryption::Allowed => membrane_core::Encryption::Allowed,
            settings::Encryption::Required => membrane_core::Encryption::Required,
        };
        o.preallocate = s.downloads.preallocate;
        o.check_both_hashes = s.downloads.check_both_hashes;
        // Peers see "Membrane" and this version, which the updater bumps.
        o.client_version = env!("CARGO_PKG_VERSION").to_owned();
        // The real limits are set every second from Settings; start with them already.
        let (d, u) = rules::limits(s, false, false);
        o.download_limit = self.env_limits.0.or(d);
        o.upload_limit = self.env_limits.1.or(u);
        o
    }
}

/// What a change in Settings needs a fresh engine for: these are fixed when it starts.
fn engine_key(
    base: &EngineBase,
    s: &Settings,
) -> (
    PathBuf,
    u16,
    bool,
    bool,
    settings::Encryption,
    bool,
    bool,
    u32,
    u32,
) {
    (
        base.folder(s),
        s.network.port,
        s.network.upnp,
        s.network.discovery,
        s.network.encryption,
        s.downloads.preallocate,
        s.downloads.check_both_hashes,
        s.connections.per_torrent,
        s.connections.total,
    )
}

/// How often the paired Membranes not shown are checked for whether they answer.
const PROBE_EVERY: Duration = Duration::from_secs(30);

/// How long after the last change to a network setting the engine restarts.
const RESTART_DELAY: Duration = Duration::from_millis(1200);
/// How often the sidebar looks at the drives for its Free space warning.
const SPACE_EVERY: Duration = Duration::from_secs(15);
/// Settings › About › Source code.
const SOURCE_URL: &str = "https://github.com/Nukvah/membrane";
/// Settings › About › Support on Ko-fi; the button shows once this is set.
const KOFI_URL: &str = "https://ko-fi.com/xzpy1";
/// How often usage and per-torrent data are written to disk.
const SAVE_EVERY: Duration = Duration::from_secs(30);

struct App {
    /// Always set, except for the moment the engine is being restarted.
    engine: Option<Rc<Engine>>,
    settings: settings::Store,
    base: EngineBase,
    settings_view: SettingsView,
    stats: stats::StatsView,
    usage: usage::Usage,
    meta: rules::Meta,
    queue: rules::Queue,
    /// Torrents seen downloading in this run, to notice the moment one finishes.
    downloading: HashSet<usize>,
    /// Torrents being moved out of the unfinished folder.
    moving: HashSet<usize>,
    restart_at: Option<Instant>,
    last_save: Instant,
    port_note: String,
    list: ListState,
    rows_model: Rc<VecModel<TorrentItem>>,
    file_icons: file_icons::SharedIcons,
    statuses_model: Rc<VecModel<SideItem>>,
    folders_model: Rc<VecModel<SideItem>>,
    files_model: Rc<TreeModel<FileRow>>,
    add: AddState,
    /// Settings picked in the Add torrent window for torrents not in the list yet (by info
    /// hash); kept with the torrent once it shows up.
    pending_options: HashMap<String, AddOptions>,
    last_folder: paths::LastFolder,
    favorites: paths::FavoriteFolders,
    favorites_model: Rc<VecModel<SaveFolder>>,
    notice_until: Option<Instant>,
    native_dialog_open: bool,
    remove_ids: Vec<usize>,
    detail: DetailView,
    /// Settings › Import.
    import: import_view::ImportView,
    /// Torrents brought in complete by Import: not announced as finished.
    imported_done: HashSet<String>,
    prompt: Option<menus::Prompt>,
    options_for: Option<menus::OptionsFor>,
    create: menus::CreateState,
    applied: menus::Applied,
    /// Global speed limits in force this minute (settings, schedule, data cap).
    global_limits: (Option<NonZeroU32>, Option<NonZeroU32>),
    /// Folder the last exported .torrent file went to.
    last_export: Option<PathBuf>,
    /// The tray icon, while "Close to tray" is on and the desktop has a tray.
    tray: Option<tray::Tray>,
    /// The desktop has no tray: closing the window quits.
    tray_failed: bool,
    /// The window is closed to the tray.
    hidden: bool,
    window: window_state::WindowState,
    state: Option<PathBuf>,
    /// Who opens magnet links and .torrent files, as last checked.
    handler: handlers::Handler,
    /// The scale the in-app logo was last made for (0 before the first time).
    logo_scale: f32,
    /// The web interface or the Linked server, while Settings › Remote has one on.
    remote: Option<remote::Server>,
    /// Which one runs, on which port.
    remote_kind: Option<(settings::RemoteMode, u16)>,
    /// Why it isn't running although it is on (port taken…).
    remote_problem: String,
    /// When to try its port again after it was taken.
    remote_retry: Option<Instant>,
    /// This Membrane's certificate for Linked, once needed.
    identity: Option<std::sync::Arc<remote::link::Identity>>,
    /// The pairing code shown on the Remote page, and until when.
    pairing: Option<(String, Instant)>,
    controllers_model: Rc<VecModel<ControllerRow>>,
    // ---- Controlling another Membrane (Linked) ----
    /// Talks to the Membranes this one controls; started when first needed.
    controller: Option<remote::control::Controller>,
    /// The Membrane shown in the window, by certificate (`None`: this computer).
    viewing: Option<remote::link::Fingerprint>,
    /// This computer's list while another Membrane's is shown in `list`.
    stash: Option<ListState>,
    /// The last list and totals read from the Membrane shown.
    remote_view: Option<remote::Remote>,
    /// Why the Membrane shown can't be read right now.
    view_problem: String,
    /// What the last look at each paired Membrane found: (answers, still paired).
    remote_seen: std::collections::HashMap<remote::link::Fingerprint, (bool, bool)>,
    last_probe: Option<Instant>,
    /// Pairing with another Membrane is under way.
    pairing_busy: bool,
    pair_note: String,
    remotes_model: Rc<VecModel<ControllerRow>>,
    computers_model: Rc<VecModel<SideComputer>>,
    updater: update_view::Updater,
    /// The welcome page is open (first start): what it opened with.
    welcome: Option<welcome::Opened>,
    /// Start Membrane again once this one has quit (a new Interface size on the welcome page).
    relaunch: Option<Vec<String>>,
    /// "Use normal limits" was pressed during the scheduled hours shown now.
    sched_skip: bool,
    /// The Free space popover is open: its drives are read every second.
    space_open: bool,
    /// RSS and Atom feeds and their rules.
    feeds: feeds::Feeds,
    /// Watched folders: torrent files dropped in them are added.
    watch: watch::Watch,
    /// The Watched folders page is showing.
    watch_open: bool,
    /// When the drives were last read for the sidebar's Free space warning.
    space_at: Option<Instant>,
}

impl App {
    fn engine(&self) -> &Rc<Engine> {
        self.engine.as_ref().expect("engine")
    }

    fn refresh(&mut self, ui: &AppWindow) {
        self.sync_logo(ui);
        self.feeds_tick();
        self.watch_tick(ui);
        let rows = self.engine().snapshot();
        let rows = self.tick(ui, rows);
        self.local_mut().set_rows(rows);
        self.detail
            .record_speeds(self.stash.as_ref().unwrap_or(&self.list).all());
        self.push_tray();
        if self.remote_retry.is_some_and(|t| Instant::now() >= t) {
            self.sync_remote();
            self.push_remote(ui);
        }
        if self.pairing.is_some() {
            self.push_pairing(ui);
        }
        if self.linked_on()
            && !self.settings.settings.remote.remotes.is_empty()
            && self.last_probe.is_none_or(|t| t.elapsed() >= PROBE_EVERY)
        {
            self.probe_remotes();
        }
        self.publish_remote();
        if self.hidden {
            // Nothing to draw into; everything is pushed again when the window comes back.
            for n in self.engine().take_notices() {
                self.notice(ui, n);
            }
            return;
        }
        self.push_list(ui);

        for n in self.engine().take_notices() {
            self.notice(ui, n);
        }
        if self.notice_until.is_some_and(|t| Instant::now() >= t) {
            self.notice_until = None;
            ui.set_notice(SharedString::new());
        }

        let rows = self.local().all();
        let down: f64 = rows.iter().map(|r| r.down_speed).sum();
        let up: f64 = rows.iter().map(|r| r.up_speed).sum();
        let cap = &self.settings.settings.cap;
        // The sidebar's totals are those of the computer shown.
        let (shown_down, shown_up, used, cap_bytes, free) = match (&self.viewing, &self.remote_view)
        {
            (Some(_), Some(r)) => (r.down, r.up, r.month_used, r.month_cap, r.free_space),
            (Some(_), None) => (0.0, 0.0, 0, 0, None),
            _ => (
                down,
                up,
                self.usage.month.used(cap.count_uploads),
                if cap.on { cap.bytes() } else { 0 },
                paths::free_space(self.engine().download_dir()),
            ),
        };
        ui.set_total_down(format::speed(shown_down));
        ui.set_total_up(format::speed(shown_up));
        ui.set_month_used(format::size(used));
        ui.set_month_cap(if cap_bytes > 0 {
            format!("of {}", format::size(cap_bytes).replace(".0 ", " "))
        } else {
            String::new()
        });
        ui.set_free_space(free.map(format::size).unwrap_or_default());
        if self.viewing.is_some() {
            ui.set_space_low(false);
        } else if self.space_open || self.space_at.is_none_or(|t| t.elapsed() >= SPACE_EVERY) {
            self.push_space(ui);
        }
        if ui.get_view() == 1 {
            self.push_live(ui, down, up);
        }
        if ui.get_view() == 3 {
            self.push_stats(ui);
        }
    }

    fn push_stats(&mut self, ui: &AppWindow) {
        let today = chrono::Local::now().date_naive();
        let rows = self.stash.as_ref().unwrap_or(&self.list).all();
        self.stats.push(
            ui,
            &self.usage,
            &self.settings.settings,
            rows,
            &self.meta,
            today,
        );
    }

    fn set_priority(&mut self, ui: &AppWindow, line: usize, p: Priority) {
        let Some((id, files)) = self.detail.files_under(line) else {
            return;
        };
        self.engine().set_priority(id, &files, p);
        // The engine applies the file list in the background; show it once it has.
        after(Duration::from_millis(150), |app, ui| app.push_detail(ui));
        let _ = ui;
    }

    fn notice(&mut self, ui: &AppWindow, text: String) {
        ui.set_notice(text);
        self.notice_until = Some(Instant::now() + NOTICE_TIME);
    }

    fn push_detail(&mut self, ui: &AppWindow) {
        self.detail.limits = self.detail_limits();
        let engine = self.engine().clone();
        // Details come from this computer's engine: none for another Membrane's torrents.
        let focused = if self.viewing.is_some() {
            None
        } else {
            self.list.focused()
        };
        self.detail.refresh(&engine, focused, ui);
    }

    /// Limits of the torrent shown below the list: its own or the global one, whichever
    /// is lower.
    fn detail_limits(&self) -> (Option<f64>, Option<f64>) {
        let Some(r) = self.list.focused() else {
            return (None, None);
        };
        let m = self.meta.get(&r.info_hash);
        let own = (
            m.and_then(|m| m.down_limit)
                .and_then(settings::Rate::bytes_per_sec),
            m.and_then(|m| m.up_limit)
                .and_then(settings::Rate::bytes_per_sec),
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

    /// Sidebar filters with their counts, starred folders, and the toolbar's title.
    fn push_sidebar(&mut self, ui: &AppWindow) {
        // A folder that is no longer starred can't stay the filter.
        if let Filter::Folder(f) = &self.list.filter
            && !self.favorites.list.contains(f)
        {
            self.list.set_filter(Filter::default());
        }
        // The counts follow the filters and the search, so they show where else they match.
        let count = |f: &Filter| self.list.count(f) as i32;
        let statuses: Vec<SideItem> = FILTERS
            .iter()
            .enumerate()
            .map(|(i, label)| SideItem {
                label: (*label).into(),
                count: count(&Filter::Status(i)),
                key: i as i32,
            })
            // Errors only while there are some (or it is the current filter).
            .filter(|it| {
                it.key != list::ERRORS as i32
                    || it.count > 0
                    || self.list.filter == Filter::Status(list::ERRORS)
            })
            .collect();
        let labels = paths::favorite_labels(&self.favorites.list);
        let folders: Vec<SideItem> = self
            .favorites
            .list
            .iter()
            .zip(labels)
            .enumerate()
            .map(|(i, (f, label))| SideItem {
                label,
                count: count(&Filter::Folder(f.clone())),
                key: (list::FOLDER_KEY + i) as i32,
            })
            .collect();
        let (key, title) = match &self.list.filter {
            Filter::Status(i) => (
                *i,
                FILTERS.get(*i).copied().unwrap_or(FILTERS[0]).to_string(),
            ),
            Filter::Folder(f) => {
                let i = self.favorites.list.iter().position(|x| x == f).unwrap_or(0);
                (
                    list::FOLDER_KEY + i,
                    folders
                        .get(i)
                        .map(|it| it.label.to_string())
                        .unwrap_or_default(),
                )
            }
        };
        sync_model(&self.statuses_model, statuses);
        sync_model(&self.folders_model, folders);
        ui.set_filter(key as i32);
        ui.set_list_title(title);
    }

    fn push_list(&mut self, ui: &AppWindow) {
        self.push_sidebar(ui);
        // The list draws Membrane's own file-type icons (FileIcon.svelte); the file trees'
        // system icons are 16 px, asked for at the window's scale so they stay sharp.
        self.file_icons.borrow_mut().px = (16.0 * ui.scale_factor()).ceil() as u32;
        let sort = self.list.sort().key;
        let now = chrono::Local::now();
        let items: Vec<TorrentItem> = self
            .list
            .visible()
            .map(|r| {
                let mut it = to_item(r, self.list.is_selected(r.id));
                it.context = context(r, sort, now);
                it.group = self.list.group(r).unwrap_or_default();
                it
            })
            .collect();
        let shown = items.len();
        sync_model(&self.rows_model, items);
        ui.set_torrent_count(shown as i32);
        ui.set_list_filters(self.list_filters());
        ui.set_can_resume(self.list.can_resume());
        ui.set_can_pause(self.list.can_pause());
        ui.set_can_remove(self.list.can_remove());
        self.push_menu_state(ui);
        let sort = self.list.sort();
        ui.set_sort_column(sort.key.index());
        ui.set_sort_desc(sort.rev);
        self.push_detail(ui);
    }

    /// Keeps the views' sorts between runs (only the local list's).
    fn save_sorts(&mut self) {
        if self.viewing.is_some() {
            return;
        }
        let sorts = self.list.saved_sorts();
        if self.settings.settings.app.list_sorts != sorts {
            self.settings.settings.app.list_sorts = sorts;
            self.settings.save();
        }
    }

    /// The chips over the list and what the filter menu offers.
    fn list_filters(&self) -> ListFilters {
        let (folders, trackers) = self.list.folders_and_trackers();
        let chips = self.list.chips();
        let on = |c: &Chip| chips.contains(c);
        let folder_label = |f: &Path| {
            f.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| f.display().to_string())
        };
        ListFilters {
            chips: chips
                .iter()
                .map(|c| match c {
                    Chip::Folder(f) => ChipItem {
                        kind: "folder".into(),
                        label: folder_label(f),
                        private: false,
                    },
                    Chip::Tracker(h) => ChipItem {
                        kind: "tracker".into(),
                        label: h.clone(),
                        private: trackers.iter().any(|(x, p)| x == h && *p),
                    },
                    Chip::Added(a) => ChipItem {
                        kind: "added".into(),
                        label: match a {
                            Added::Today => "Added today",
                            Added::Week => "Added this week",
                            Added::Month => "Added this month",
                        }
                        .into(),
                        private: false,
                    },
                    Chip::Name(n) => ChipItem {
                        kind: "name".into(),
                        label: format!("Name has “{n}”"),
                        private: false,
                    },
                })
                .collect(),
            folders: folders
                .iter()
                .map(|f| {
                    let chip = Chip::Folder(f.clone());
                    FilterOption {
                        value: f.display().to_string(),
                        label: folder_label(f),
                        detail: f.display().to_string(),
                        count: self.list.chip_count(&chip) as i32,
                        on: on(&chip),
                        flag: self.favorites.contains(f),
                    }
                })
                .collect(),
            trackers: trackers
                .iter()
                .map(|(h, private)| {
                    let chip = Chip::Tracker(h.clone());
                    FilterOption {
                        value: h.clone(),
                        label: h.clone(),
                        detail: String::new(),
                        count: self.list.chip_count(&chip) as i32,
                        on: on(&chip),
                        flag: *private,
                    }
                })
                .collect(),
            added: chips
                .iter()
                .find_map(|c| match c {
                    Chip::Added(a) => Some(*a as i32),
                    _ => None,
                })
                .unwrap_or(-1),
            view_count: self.list.view_count() as i32,
        }
    }

    fn ask_remove(&mut self, ui: &AppWindow) {
        let rows: Vec<&TorrentRow> = self.list.selected_rows().collect();
        let title = match rows.as_slice() {
            [] => return,
            [one] => format!("Remove “{}”?", one.name),
            many => format!("Remove {} torrents?", many.len()),
        };
        self.remove_ids = rows.iter().map(|r| r.id).collect();
        ui.set_remove_title(title);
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
    fn resume_ids(&mut self, ids: &[usize]) {
        let max = self.settings.settings.connections.active_downloads as usize;
        let running = self
            .list
            .all()
            .iter()
            .filter(|r| {
                matches!(
                    r.status,
                    Status::Downloading | Status::Stalled | Status::Checking
                )
            })
            .count();
        let picked: Vec<(String, bool)> = self
            .list
            .all()
            .iter()
            .filter(|r| ids.contains(&r.id))
            .map(|r| (r.info_hash.clone(), r.done_bytes < r.total_bytes))
            .collect();
        for (h, unfinished) in picked {
            self.meta.set_queued(&h, false);
            if unfinished && max > 0 && running >= max {
                self.meta.set_forced(&h, true);
            }
        }
        self.engine().resume(ids);
        after(Duration::from_millis(250), |app, ui| app.refresh(ui));
    }

    /// Pause pressed: they leave the queue too, and stay paused.
    fn pause_ids(&mut self, ids: &[usize]) {
        let hashes: Vec<String> = self
            .local()
            .all()
            .iter()
            .filter(|r| ids.contains(&r.id))
            .map(|r| r.info_hash.clone())
            .collect();
        for h in &hashes {
            self.meta.set_queued(h, false);
            self.meta.set_forced(h, false);
        }
        self.engine().pause(ids);
        after(Duration::from_millis(250), |app, ui| app.refresh(ui));
    }

    fn remove_torrents(&mut self, ids: &[usize], delete_files: bool) {
        let hashes: Vec<String> = self
            .local()
            .all()
            .iter()
            .filter(|r| ids.contains(&r.id))
            .map(|r| r.info_hash.clone())
            .collect();
        for h in &hashes {
            self.meta.forget(h);
        }
        self.engine().remove(ids, delete_files);
        after(Duration::from_millis(250), |app, ui| app.refresh(ui));
    }

    /// Settings that apply to every add: the folder for unfinished files.
    fn prepare(&mut self, mut req: AddRequest) -> AddRequest {
        // From a torrent or a link: it must not lead out of the save folder.
        req.root_folder = req.root_folder.map(|r| disk_name(&r).into_owned());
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
        ui.set_add_handoff(false);
        ui.set_add_save_dir(self.default_save_dir().display().to_string());
        ui.set_add_start_now(self.settings.settings.downloads.start_now);
        ui.set_add_in_order(false);
        for set in [
            AppWindow::set_add_seed_ratio,
            AppWindow::set_add_seed_days,
            AppWindow::set_add_down_limit,
            AppWindow::set_add_up_limit,
        ] {
            set(ui, SharedString::new());
        }
        let g = &self.settings.settings.seeding;
        let never = |v: f64, f: &dyn Fn(String) -> String| {
            if v > 0.0 {
                format!("Default · {}", f(settings::number(v)))
            } else {
                "Never".to_owned()
            }
        };
        ui.set_add_ratio_hint(never(g.ratio, &|n| n));
        ui.set_add_days_hint(never(g.days, &|n| {
            if n == "1" {
                "1 day".into()
            } else {
                format!("{n} days")
            }
        }));
        ui.set_add_drop_hover(false);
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
                let mut tree = FileTree::new(
                    &p.files,
                    &p.paths,
                    p.has_root_folder.then_some(p.name.as_str()),
                );
                tree.set_from(
                    p.reuse
                        .iter()
                        .map(|r| (r.file, r.from_name.clone()))
                        .collect(),
                );
                self.set_add_tree(ui, tree);
                // Files already on disk are used unless the user says otherwise.
                ui.set_add_reuse_on(true);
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

    fn push_add(&mut self, ui: &AppWindow) {
        self.add.folder_rows = self.add.browse.rows(&self.favorites.list);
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
        // Adding to another Membrane: it uses its own folder and takes every file.
        let (hint, is_error) = match self.viewed() {
            Some((m, _)) if !is_error => (
                format!(
                    "Adds to {}, in its own download folder, with every file.",
                    m.name
                ),
                false,
            ),
            _ => (hint, is_error),
        };
        ui.set_add_hint(hint);
        ui.set_add_hint_is_error(is_error);

        let tree = self.files_model.tree.borrow();
        ui.set_add_file_matches(match (tree.searching(), tree.match_count()) {
            (false, _) => SharedString::new(),
            (true, 0) => "No files match".into(),
            (true, 1) => "1 file".into(),
            (true, n) => format!("{n} files"),
        });
        let (checked, total) = (tree.checked_count(), tree.file_count());
        let selected = tree.checked_bytes();
        ui.set_add_selected_size(match a.preview {
            Some(_) => format::size(selected),
            None => "–".into(),
        });
        ui.set_add_files_picked(format!("{checked} of {total} selected"));
        ui.set_add_summary(match &a.preview {
            Some(p) => {
                let size: u64 = p.files.iter().map(|f| f.len).sum();
                let files = if p.files.len() == 1 {
                    "1 file".to_owned()
                } else {
                    format!("{} files", p.files.len())
                };
                format!("{} · {} · {files}", p.name, format::size(size))
            }
            None => String::new(),
        });
        ui.set_add_source_ok(a.preview.is_some() && a.error.is_none());
        let save_dir = PathBuf::from(ui.get_add_save_dir().trim());
        let labels = paths::favorite_labels(&self.favorites.list);
        let rows = &self.add.folder_rows;
        let favorites: Vec<SaveFolder> = rows
            .iter()
            .map(|r| {
                let name = || {
                    r.path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| r.path.display().to_string())
                };
                let label = if r.depth == 0 && !r.make {
                    let i = self.favorites.list.iter().position(|f| *f == r.path);
                    i.and_then(|i| labels.get(i).cloned()).unwrap_or_else(name)
                } else {
                    name()
                };
                // A subfolder is on its favourite's disk: only favourites show the space.
                let disk = (r.depth == 0 && !r.make)
                    .then(|| paths::disk_space(&r.path))
                    .flatten();
                SaveFolder {
                    label,
                    path: r.path.display().to_string(),
                    current: !r.make && paths::same_folder(&r.path, &save_dir),
                    free: disk
                        .map(|d| format!("{} free", format::size(d.0)))
                        .unwrap_or_default(),
                    used: disk_used(disk),
                    depth: r.depth as i32,
                    kids: r.kids,
                    open: r.open,
                    make: r.make,
                }
            })
            .collect();
        sync_model(&self.favorites_model, favorites);
        ui.set_add_save_dir_starred(self.favorites.contains(&save_dir));
        let disk = paths::disk_space(&save_dir);
        // A subfolder picked from the list isn't "Other folder".
        let listed = self
            .add
            .folder_rows
            .iter()
            .any(|r| !r.make && paths::same_folder(&r.path, &save_dir));
        ui.set_add_other(!save_dir.as_os_str().is_empty() && !listed);
        ui.set_add_other_free(
            disk.map(|d| format!("{} free", format::size(d.0)))
                .unwrap_or_default(),
        );
        ui.set_add_other_used(disk_used(disk));
        ui.set_add_name(match (&a.preview, &a.source) {
            (Some(p), _) => p.name.clone(),
            (None, Some(s)) => s.magnet_name().unwrap_or_else(|| s.label()),
            (None, None) => String::new(),
        });
        ui.set_add_version(
            match a.preview.as_ref().map(|p| p.version) {
                Some(membrane_core::TorrentVersion::V1) => "v1",
                Some(membrane_core::TorrentVersion::V2) => "v2",
                Some(membrane_core::TorrentVersion::Hybrid) => "hybrid",
                None => "",
            }
            .into(),
        );
        ui.set_add_waiting(
            a.preview.is_none()
                && a.error.is_none()
                && a.source.as_ref().is_some_and(Source::is_magnet),
        );
        let dupe = a.preview.as_ref().filter(|p| p.already_added);
        ui.set_add_dupe(dupe.is_some());
        ui.set_add_new_trackers(dupe.map_or(0, |p| p.new_trackers.len() as i32));
        ui.set_add_new_web_seeds(dupe.map_or(0, |p| p.new_web_seeds.len() as i32));
        ui.set_add_tracker_count(a.preview.as_ref().map_or(0, |p| p.tracker_count as i32));
        let seeds: Vec<SharedString> = a
            .preview
            .as_ref()
            .map(|p| {
                p.web_seeds
                    .iter()
                    .map(|u| {
                        // The host only: "mirror.example" of "https://mirror.example/pub/".
                        let rest = u.split_once("://").map_or(u.as_str(), |(_, r)| r);
                        let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
                        SharedString::from(host)
                    })
                    .collect()
            })
            .unwrap_or_default();
        ui.set_add_web_seeds(ModelRc::new(VecModel::from(seeds)));
        let reuse = a
            .preview
            .as_ref()
            .map(|p| p.reuse.as_slice())
            .unwrap_or_default();
        ui.set_add_reuse_count(reuse.len() as i32);
        ui.set_add_reuse_size(format::size(reuse.iter().map(|r| r.len).sum()));
        // One torrent named, or the first of several.
        ui.set_add_reuse_from(match reuse.first() {
            Some(r) if reuse.iter().all(|o| o.from == r.from) => r.from_name.as_str().into(),
            Some(r) => format!("{} and other torrents", r.from_name),
            None => SharedString::new(),
        });
        ui.set_add_dupe_note(dupe.map(|p| self.dupe_note(p)).unwrap_or_default());
        ui.set_add_free_space(
            disk.map(|d| format::size(d.0))
                .unwrap_or_else(|| "–".into()),
        );
        ui.set_add_disk_size(disk.map(|d| format::size(d.1)).unwrap_or_default());
        let (used, picked) = match disk {
            Some((free, all)) if all > 0 => (
                (all.saturating_sub(free)) as f32 / all as f32,
                if a.preview.is_some() {
                    selected as f32 / all as f32
                } else {
                    0.0
                },
            ),
            _ => (0.0, 0.0),
        };
        ui.set_add_disk_used(used);
        ui.set_add_disk_selected(picked);
        ui.set_add_confirm_label("Add torrent".into());
        let can = a.source.is_some()
            && a.error.is_none()
            && match &a.preview {
                Some(p) => !p.already_added && checked > 0,
                None => true,
            };
        ui.set_add_can_confirm(can);
    }

    /// "Added on 12 Dec and 63% done." for a torrent that is already in the list.
    fn dupe_note(&self, p: &Preview) -> String {
        let Some(r) = self
            .local()
            .all()
            .iter()
            .find(|r| r.info_hash == p.info_hash)
        else {
            return String::new();
        };
        let done = if r.total_bytes > 0 && r.done_bytes >= r.total_bytes {
            "finished".to_owned()
        } else {
            format!("{}% done", (r.progress() * 100.0).floor() as u32)
        };
        let added = self
            .meta
            .get(&r.info_hash)
            .and_then(|m| m.added)
            .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
            .map(|t| t.with_timezone(&chrono::Local).format("%-d %b").to_string());
        match added {
            Some(day) => format!("Added on {day} and {done}."),
            None => format!("It is {done}."),
        }
    }

    /// The torrent already in the list: selected in the list, with the main window forward.
    fn show_existing(&mut self, ui: &AppWindow) {
        let Some(hash) = self.add.preview.as_ref().map(|p| p.info_hash.clone()) else {
            return;
        };
        self.close_add(ui);
        if self.viewing.is_none()
            && let Some(id) = self
                .list
                .all()
                .iter()
                .find(|r| r.info_hash == hash)
                .map(|r| r.id)
        {
            self.list.press(id, false, false);
        }
        self.refresh(ui);
        if let Err(e) = ui.show() {
            tracing::warn!("showing the window: {e}");
        }
    }

    /// Gives the torrent already in the list the trackers it was missing.
    /// A row of Save to, by its place in the list the window shows.
    fn folder_row(&self, i: i32) -> Option<save_folders::Row> {
        usize::try_from(i)
            .ok()
            .and_then(|i| self.add.folder_rows.get(i).cloned())
    }

    /// The torrent already in the list that the Add window's preview is.
    fn existing_id(&self) -> Option<usize> {
        let p = self.add.preview.as_ref()?;
        self.local()
            .all()
            .iter()
            .find(|r| r.info_hash == p.info_hash)
            .map(|r| r.id)
    }

    /// Already in the list: the link's new web seeds go to that torrent. The window stays
    /// while the link still has new trackers to add.
    fn add_existing_web_seeds(&mut self, ui: &AppWindow) {
        let Some(id) = self.existing_id() else {
            return;
        };
        let Some(p) = self.add.preview.as_mut() else {
            return;
        };
        let seeds = std::mem::take(&mut p.new_web_seeds);
        let more = !p.new_trackers.is_empty();
        for url in &seeds {
            self.engine().add_web_seed(id, url, false);
        }
        let n = seeds.len();
        let text = if n == 1 {
            "Added 1 web seed.".to_owned()
        } else {
            format!("Added {n} web seeds.")
        };
        if more {
            self.push_add(ui);
        } else {
            self.close_add(ui);
        }
        self.notice(ui, text);
    }

    fn add_existing_trackers(&mut self, ui: &AppWindow) {
        let Some(p) = self.add.preview.clone() else {
            return;
        };
        let Some(id) = self
            .local()
            .all()
            .iter()
            .find(|r| r.info_hash == p.info_hash)
            .map(|r| r.id)
        else {
            return;
        };
        for url in &p.new_trackers {
            self.engine().add_tracker(id, url, false);
        }
        let n = p.new_trackers.len();
        // The link's new web seeds can still be added.
        if let Some(q) = self.add.preview.as_mut()
            && !q.new_web_seeds.is_empty()
        {
            q.new_trackers.clear();
            self.push_add(ui);
        } else {
            self.close_add(ui);
        }
        self.notice(
            ui,
            if n == 1 {
                "Added 1 tracker.".into()
            } else {
                format!("Added {n} trackers.")
            },
        );
    }

    fn confirm_add(&mut self, ui: &AppWindow) {
        let Some(source) = self.add.source.clone() else {
            return;
        };
        if self.viewing.is_some() {
            // The other Membrane picks its own folder and adds every file.
            self.add_to_viewed(ui, source, !ui.get_add_start_now());
            self.close_add(ui);
            return;
        }
        let hash = match &self.add.preview {
            Some(p) => Some(p.info_hash.clone()),
            None => source.magnet_hash(),
        };
        let save_text = ui.get_add_save_dir().trim().to_owned();
        let save_dir = (!save_text.is_empty()).then(|| PathBuf::from(&save_text));
        let mut req = match &self.add.preview {
            Some(p) => AddRequest {
                source: p.source(),
                save_dir: None,
                root_folder: p.has_root_folder.then(|| p.name.clone()),
                only_files: self.files_model.tree.borrow().only_files(),
                high_files: self.files_model.tree.borrow().files_with(Priority::High),
                max_files: self.files_model.tree.borrow().files_with(Priority::Max),
                ..AddRequest::new(p.source())
            },
            None => AddRequest {
                root_folder: source.magnet_name(),
                ..AddRequest::new(source)
            },
        };
        req.paused = !ui.get_add_start_now();
        req.sequential = ui.get_add_in_order();
        if ui.get_add_reuse_on()
            && let Some(p) = &self.add.preview
        {
            req.reuse = p.reuse.clone();
        }
        let options = AddOptions::read(
            &ui.get_add_seed_ratio(),
            &ui.get_add_seed_days(),
            &ui.get_add_down_limit(),
            &ui.get_add_up_limit(),
            &self.settings.settings.seeding,
        );
        if let Some(hash) = hash
            && !options.is_empty()
        {
            self.pending_options.insert(hash, options);
        }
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
                    ui.set_add_save_dir(path.display().to_string());
                    app.push_add(ui);
                }
            });
        });
    }

    fn dropped(&mut self, ui: &AppWindow, files: Vec<PathBuf>, links: Vec<String>) {
        ui.set_drop_hover(false);
        // On the Create torrent page a drop is the file or folder to share.
        if ui.get_view() == 2 {
            if let Some(path) = files.into_iter().next() {
                self.set_create_source(ui, path);
            }
            return;
        }
        let drops: Vec<String> = files
            .iter()
            .map(|p| p.display().to_string())
            .chain(links)
            .collect();
        self.open_sources(ui, drops, true);
    }

    /// Magnet links and .torrent files from a drop, the command line or another start:
    /// one opens the add dialog, so files and folder can be picked; several are added.
    fn open_sources(&mut self, ui: &AppWindow, texts: Vec<String>, dropped: bool) {
        let sources: Vec<(String, Source)> = texts
            .iter()
            .filter_map(|text| Source::parse(text).map(|s| (text.clone(), s)))
            .collect();
        if sources.len() < texts.len() {
            if dropped {
                self.notice(ui, "Only .torrent files can be dropped here.".into());
            } else if let Some(bad) = texts.iter().find(|t| Source::parse(t).is_none()) {
                self.notice(ui, format!("Not a magnet link or .torrent file: {bad}"));
            }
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
                    // Handed over: the link is known, so its row is left out.
                    ui.set_add_handoff(true);
                    ui.set_add_source(text.as_str().into());
                    self.source_edited(ui, text);
                } else if !dropped && self.viewing.is_some() {
                    let paused = !self.settings.settings.downloads.start_now;
                    self.add_to_viewed(ui, sources[0].1.clone(), paused);
                } else if !dropped {
                    // The remove dialog is up: don't lose a link clicked in the browser.
                    let req = self.prepare(AddRequest {
                        paused: !self.settings.settings.downloads.start_now,
                        ..AddRequest::new(sources[0].1.clone())
                    });
                    self.engine().add_with(req);
                    self.notice(ui, "Added 1 torrent.".into());
                }
            }
            many if self.viewing.is_some() => {
                let paused = !self.settings.settings.downloads.start_now;
                for (_, s) in many {
                    self.add_to_viewed(ui, s.clone(), paused);
                }
            }
            many => {
                for (_, s) in many {
                    let req = self.prepare(AddRequest {
                        paused: !self.settings.settings.downloads.start_now,
                        ..AddRequest::new(s.clone())
                    });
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

/// Update rows in place, so only the rows that changed are sent to the window.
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
    if finished(r) {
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

fn finished(r: &TorrentRow) -> bool {
    r.total_bytes > 0 && r.done_bytes >= r.total_bytes
}

/// The value the list is sorted by, as each row shows it: "18 of 42 peers", "↓ 0 B/s",
/// "2.6 GB of 4.2 GB", "done Dec 16, 14:05". Nothing for Activity and Name.
fn context(r: &TorrentRow, key: SortKey, now: chrono::DateTime<chrono::Local>) -> String {
    let local =
        |t: i64| chrono::DateTime::from_timestamp(t, 0).map(|t| t.with_timezone(&chrono::Local));
    match key {
        SortKey::Activity | SortKey::Name => String::new(),
        SortKey::Added => match r.added_at.and_then(local) {
            Some(at) => format!("added {}", format::added_on(at, now)),
            None => "date not known".into(),
        },
        SortKey::Size if r.total_bytes == 0 => "size not known yet".into(),
        SortKey::Size => format::size(r.total_bytes),
        SortKey::Progress if r.total_bytes == 0 => "–".into(),
        SortKey::Progress if finished(r) => format!("{} done", format::size(r.total_bytes)),
        SortKey::Progress => format!(
            "{} of {}",
            format::size(r.done_bytes),
            format::size(r.total_bytes)
        ),
        SortKey::TimeLeft if finished(r) => match r.completed_at.and_then(local) {
            Some(at) => {
                use chrono::Datelike;
                let days = (now.date_naive() - at.date_naive()).num_days();
                let time = at.format("%H:%M");
                match days {
                    ..=0 => format!("done today, {time}"),
                    1 => format!("done yesterday, {time}"),
                    _ if at.year() == now.year() => {
                        format!("done {}, {time}", format::day(at.date_naive()))
                    }
                    _ => format!("done {}, {}", format::day(at.date_naive()), at.year()),
                }
            }
            None => "done".into(),
        },
        SortKey::TimeLeft => match (r.status, r.eta) {
            (Status::Downloading, Some(d)) => format!("{} left", format::eta(d)),
            _ => "no estimate".into(),
        },
        SortKey::Down => format!("↓ {}", format::speed(r.down_speed)),
        SortKey::Up => format!("↑ {}", format::speed(r.up_speed)),
        SortKey::Ratio => format!(
            "ratio {:.2} · {} sent",
            r.ratio(),
            format::size(r.uploaded_bytes)
        ),
        SortKey::Peers => format!(
            "{} of {} {}",
            r.peers_live,
            r.peers_seen.max(r.peers_live),
            if r.peers_seen.max(r.peers_live) == 1 {
                "peer"
            } else {
                "peers"
            }
        ),
    }
}

/// A paused or queued row's status with the swarm's counts from its trackers (last answer
/// or scrape): "Paused · 14 seeds · 52 peers".
fn with_swarm(status: &str, swarm: Option<(u32, u32)>) -> String {
    let n = |n: u32, one: &str, many: &str| {
        format!(
            "{} {}",
            crate::detail_view::thousands(n),
            if n == 1 { one } else { many }
        )
    };
    match swarm {
        Some((seeds, peers)) => format!(
            "{status} · {} · {}",
            n(seeds, "seed", "seeds"),
            n(peers, "peer", "peers")
        ),
        None => status.to_owned(),
    }
}

/// The list row's second line, after the percentage: "8.4 MB/s · 3 min left",
/// "Seeding · ↑ 1.1 MB/s", "Paused", "Completed"...
fn row_line(r: &TorrentRow) -> String {
    if let Some(e) = r.error.as_deref().filter(|e| !e.is_empty()) {
        return e.into();
    }
    match r.status {
        Status::Downloading => match r.eta {
            Some(d) => format!("{} · {} left", format::speed(r.down_speed), format::eta(d)),
            None => format::speed(r.down_speed),
        },
        Status::Seeding => match r.partial {
            // A partial seed: some files skipped, the others shared.
            Some((have, all)) => format!(
                "Seeding {have} of {all} files · ↑ {}",
                format::speed(r.up_speed)
            ),
            None => format!("Seeding · ↑ {}", format::speed(r.up_speed)),
        },
        Status::Paused if finished(r) => "Completed".into(),
        Status::Paused => with_swarm("Paused", r.swarm),
        Status::Queued => with_swarm("Waiting in queue", r.swarm),
        Status::Stalled => "No peers available".into(),
        Status::Checking => "Checking files".into(),
        Status::Fetching => "Fetching file list".into(),
        Status::Error => "Error".into(),
    }
}

/// Row colour (bar, percentage, icon), read by TorrentRow.svelte as `tone`:
/// 0 downloading blue, 1 seeding green, 2 paused grey, 3 queued purple, 4 stalled orange,
/// 5 error, 6 completed (finished, not seeding).
fn row_tone(r: &TorrentRow) -> i32 {
    if r.error.as_deref().is_some_and(|e| !e.is_empty()) {
        return 5;
    }
    match r.status {
        Status::Downloading => 0,
        Status::Seeding => 1,
        // Finished and stopped: darker blue; green only while seeding.
        Status::Paused if finished(r) => 6,
        Status::Paused => 2,
        Status::Queued | Status::Checking | Status::Fetching => 3,
        Status::Stalled => 4,
        Status::Error => 5,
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
            format::size(r.total_bytes)
        },
        progress: r.progress(),
        percent: if r.pending {
            "–".into()
        } else {
            format!("{:.0}%", (r.progress() * 100.0).floor())
        },
        status: status_code(r.status),
        down: if live && r.status != Status::Seeding {
            format::speed(r.down_speed)
        } else {
            "–".into()
        },
        up: if live && r.up_speed >= 1.0 {
            format::speed(r.up_speed)
        } else {
            "–".into()
        },
        eta: when(r),
        peers: if live {
            format!(
                "{} {}",
                r.peers_live,
                if r.peers_live == 1 { "peer" } else { "peers" }
            )
        } else {
            "".into()
        },
        line: row_line(r),
        context: String::new(),
        group: String::new(),
        tone: row_tone(r),
        folder: r.shape == membrane_core::Shape::Folder,
        file: match &r.shape {
            membrane_core::Shape::File(name) => name.as_str().into(),
            _ => "".into(),
        },
        ratio: if r.pending {
            "–".into()
        } else {
            format!("{:.2}", r.ratio())
        },
        error: r.error.as_deref().unwrap_or_default().into(),
        selected,
    }
}

/// Prints memory and peers to stderr every 5 s when MEMBRANE_RSS_LOG is set.
/// Linux: RSS and PSS. Windows: Working Set and Private Bytes.
fn rss_logger(ui: crate::view::Weak) -> Option<crate::view::Timer> {
    std::env::var_os("MEMBRANE_RSS_LOG")?;
    let start = std::time::Instant::now();
    let t = crate::view::Timer::default();
    t.start(
        crate::view::TimerMode::Repeated,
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
                .filter(|u| u.is_open())
                .map(|u| {
                    let ((w, h), _) = u.geometry();
                    format!("{w}x{h}")
                })
                .unwrap_or_else(|| "closed".into());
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
                self.notice(
                    ui,
                    "New month: the data cap starts again, paused torrents resumed.".into(),
                );
            }
        }
        self.usage.count(today, engine.transferred());

        let (added, finished) = self
            .meta
            .observe(&rows, unix, |r| finished_time(&engine, r));
        self.usage.note(added, finished);
        if !self.pending_options.is_empty() {
            for r in rows.iter().filter(|r| !r.pending) {
                if let Some(o) = self.pending_options.remove(&r.info_hash) {
                    self.meta.edit(&r.info_hash, |m| {
                        m.down_limit = o.down_limit;
                        m.up_limit = o.up_limit;
                        m.seeding = o.seeding;
                    });
                    self.meta.save();
                }
            }
        }

        // Finished downloads: notify, and move out of the unfinished folder.
        let done: HashSet<usize> = rows
            .iter()
            .filter(|r| !r.pending && r.total_bytes > 0 && r.done_bytes >= r.total_bytes)
            .map(|r| r.id)
            .collect();
        // Only a torrent seen downloading in this run can finish now. One restored at
        // start shows 0 % while its saved progress is read (and comes into the list a
        // moment after the window opens), so "wasn't done a second ago" isn't enough.
        for r in &rows {
            if done.contains(&r.id) {
                if self.downloading.remove(&r.id)
                    && s.app.notify_finished
                    && !self.imported_done.contains(&r.info_hash)
                {
                    notify::send("Download finished", &r.name);
                }
            } else if matches!(
                r.status,
                Status::Downloading | Status::Stalled | Status::Fetching
            ) {
                self.downloading.insert(r.id);
            }
        }
        self.downloading
            .retain(|id| rows.iter().any(|r| r.id == *id));
        if !self.meta.staged.is_empty() {
            let candidates: Vec<usize> = done
                .iter()
                .copied()
                .filter(|id| !self.moving.contains(id))
                .collect();
            for id in candidates {
                let Some(from) = engine.output_folder(id) else {
                    continue;
                };
                let Some(to) = self.meta.staged.get(&from).cloned() else {
                    continue;
                };
                self.moving.insert(id);
                engine.relocate(id, to, move |result| {
                    with_app_later(move |app, ui| {
                        app.moving.remove(&id);
                        app.applied.remove(&id);
                        // Single files share the unfinished folder itself: keep the entry
                        // while another torrent still downloads there.
                        let engine = app.engine().clone();
                        let shared = engine.snapshot().iter().any(|r| {
                            r.id != id
                                && engine.output_folder(r.id).as_deref() == Some(from.as_path())
                        });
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
        // After Resume anyway the cap holds nothing back until the month ends, unless
        // the cap is raised above what is used: then it counts again.
        if self.usage.month.carry_on && (!s.cap.on || used < cap) {
            self.usage.month.carry_on = false;
            self.usage.mark();
        }
        let over = s.cap.on && cap > 0 && used >= cap && !self.usage.month.carry_on;
        self.check_cap(ui, &rows, used, cap, over);

        // Download queue (held while the cap has paused everything). It waits until every
        // saved torrent is back: with half the list it would start one too many, then
        // pause the newest a moment later.
        let hold = over && s.cap.action == CapAction::Pause;
        let step = if engine.restoring() {
            Default::default()
        } else {
            self.queue.step(
                &rows,
                &mut self.meta,
                s.connections.active_downloads,
                hold,
                Instant::now(),
            )
        };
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
                        self.notice(
                            ui,
                            format!("Seeding goal reached, removed from the list: {}", r.name),
                        );
                    }
                }
            }
        }

        // Speed limits for this minute.
        let mut scheduled = rules::schedule_active(&s.schedule, now.naive_local());
        if !scheduled {
            self.sched_skip = false;
        } else if self.sched_skip {
            scheduled = false;
        }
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
            r.added_at = self.meta.get(&r.info_hash).and_then(|m| m.added);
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
                        .filter(|r| {
                            !r.pending && !matches!(r.status, Status::Paused | Status::Error)
                        })
                        .collect();
                    month.paused_by_cap = live.iter().map(|r| r.info_hash.clone()).collect();
                    let ids: Vec<usize> = live.iter().map(|r| r.id).collect();
                    self.engine().pause(&ids);
                    format!("Data cap reached ({of}). All torrents paused until {next}.")
                }
                CapAction::Slow => {
                    format!("Data cap reached ({of}). Speeds held to 1 MB/s until {next}.")
                }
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
        self.usage.count(
            chrono::Local::now().date_naive(),
            self.engine().transferred(),
        );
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
                self.notice(
                    ui,
                    format!("Could not start with the new network settings: {e:#}"),
                );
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

    // ---- Remote ----

    /// The server the remote settings ask for: its mode and port.
    fn wanted_remote(&self) -> Option<(settings::RemoteMode, u16)> {
        let r = &self.settings.settings.remote;
        match r.mode {
            settings::RemoteMode::Web if !r.web_password.is_empty() => Some((r.mode, r.web_port)),
            settings::RemoteMode::Linked if r.allow_control => Some((r.mode, r.link_port)),
            _ => None,
        }
    }

    /// This Membrane's certificate for Linked, made the first time it is needed.
    fn identity(&mut self) -> anyhow::Result<std::sync::Arc<remote::link::Identity>> {
        if let Some(id) = &self.identity {
            return Ok(id.clone());
        }
        let id = std::sync::Arc::new(remote::link::Identity::load_or_create(
            self.state.as_deref(),
        )?);
        self.identity = Some(id.clone());
        Ok(id)
    }

    fn computer_name(&self) -> String {
        let n = &self.settings.settings.remote.computer_name;
        if n.is_empty() {
            remote::link::system_name()
        } else {
            n.clone()
        }
    }

    fn controller_prints(&self) -> Vec<remote::link::Fingerprint> {
        self.settings
            .settings
            .remote
            .controllers
            .iter()
            .filter_map(|c| remote::link::parse_fingerprint(&c.fingerprint))
            .collect()
    }

    /// Start, stop or update the remote server to match the settings.
    fn sync_remote(&mut self) {
        self.remote_retry = None;
        let Some(wanted) = self.wanted_remote() else {
            self.remote = None;
            self.remote_kind = None;
            self.remote_problem.clear();
            self.pairing = None;
            return;
        };
        let r = self.settings.settings.remote.clone();
        if let Some(server) = &self.remote
            && self.remote_kind == Some(wanted)
        {
            server.set_password(&r.web_password);
            server.set_local_only(r.local_only);
            server.set_paired(self.controller_prints());
            server.set_name(&self.computer_name());
            return;
        }
        // Let go of the old port first, in case the new one is the same after an error.
        self.remote = None;
        self.remote_kind = None;
        self.pairing = None;
        let kind = match wanted.0 {
            settings::RemoteMode::Linked => match self.identity() {
                Ok(identity) => remote::Kind::Linked {
                    identity,
                    paired: self.controller_prints(),
                    name: self.computer_name(),
                },
                Err(e) => {
                    tracing::warn!("linked: {e:#}");
                    self.remote_problem =
                        format!("Could not make this computer's certificate: {e}");
                    return;
                }
            },
            _ => remote::Kind::Web {
                password: r.web_password.clone(),
                local_only: r.local_only,
            },
        };
        let send = |cmd| with_app_later(move |app, ui| app.remote_command(ui, cmd));
        match remote::Server::start(wanted.1, kind, send) {
            Ok(server) => {
                self.remote = Some(server);
                self.remote_kind = Some(wanted);
                self.remote_problem.clear();
                self.publish_remote();
            }
            Err(e) => {
                tracing::warn!("remote on port {}: {e}", wanted.1);
                self.remote_problem = if e.kind() == std::io::ErrorKind::AddrInUse {
                    format!(
                        "Port {} is used by another program: pick another one",
                        wanted.1
                    )
                } else {
                    format!("Could not open port {}: {e}", wanted.1)
                };
                self.remote_retry = Some(Instant::now() + Duration::from_secs(10));
            }
        }
    }

    /// Hand the list to the remote server (every second, while it runs).
    fn publish_remote(&self) {
        let Some(server) = &self.remote else { return };
        let cap = &self.settings.settings.cap;
        let totals = remote::Totals {
            month_used: self.usage.month.used(cap.count_uploads),
            month_cap: if cap.on { cap.bytes() } else { 0 },
            free_space: self
                .engine
                .as_ref()
                .and_then(|e| paths::free_space(e.download_dir())),
        };
        server.set_state(remote::state_json(self.local().all(), totals));
    }

    /// Something asked for from a browser or another Membrane.
    fn remote_command(&mut self, ui: &AppWindow, cmd: remote::Command) {
        if self.engine.is_none() {
            return;
        }
        match cmd {
            remote::Command::Pause(ids) => self.pause_ids(&ids),
            remote::Command::Resume(ids) => self.resume_ids(&ids),
            remote::Command::Remove { ids, delete_files } => {
                self.remove_torrents(&ids, delete_files)
            }
            remote::Command::Add { source, paused } => {
                let req = self.prepare(AddRequest {
                    paused: paused.unwrap_or(!self.settings.settings.downloads.start_now),
                    ..AddRequest::new(source)
                });
                self.engine().add_with(req);
                let from = if self
                    .remote_kind
                    .is_some_and(|k| k.0 == settings::RemoteMode::Linked)
                {
                    "a linked Membrane"
                } else {
                    "the web interface"
                };
                self.notice(ui, format!("Added 1 torrent from {from}."));
                after(Duration::from_millis(250), |app, ui| app.refresh(ui));
            }
            remote::Command::Paired { name, fingerprint } => {
                let fp = remote::link::hex(&fingerprint);
                let list = &mut self.settings.settings.remote.controllers;
                list.retain(|c| c.fingerprint != fp);
                list.push(settings::Controller {
                    name: if name.is_empty() {
                        "Membrane".into()
                    } else {
                        name.clone()
                    },
                    fingerprint: fp,
                    paired: chrono::Utc::now().timestamp(),
                });
                self.settings.save();
                self.pairing = None;
                self.sync_remote();
                self.push_remote(ui);
                self.notice(
                    ui,
                    format!("Paired with {name}. It can control this Membrane now."),
                );
            }
            remote::Command::PairingFailed => {
                self.pairing = None;
                self.push_remote(ui);
                self.notice(
                    ui,
                    "The pairing code was typed wrong too many times. Show a new one to try again."
                        .into(),
                );
            }
        }
    }

    /// The Remote page's live parts: addresses, whether they are served, the pairing code.
    fn push_remote(&mut self, ui: &AppWindow) {
        let r = &self.settings.settings.remote;
        let d = ui.global::<SettingsData>();
        let host = remote::local_address().map_or("localhost".to_owned(), |ip| ip.to_string());
        let running = self.remote.is_some();
        let (state, label, note) = if running {
            (0, "On", String::new())
        } else if !self.remote_problem.is_empty() {
            (2, "Problem", self.remote_problem.clone())
        } else if r.mode == settings::RemoteMode::Web && r.web_password.is_empty() {
            (1, "Off", "Set a password to turn it on".to_owned())
        } else {
            (1, "Off", String::new())
        };
        let web = r.mode == settings::RemoteMode::Web;
        d.set_web_address(format!("http://{host}:{}", r.web_port));
        d.set_web_has_password(!r.web_password.is_empty());
        d.set_web_state(if web { state } else { 1 });
        d.set_web_state_label(if web { label } else { "Off" }.into());
        d.set_web_note(if web && running {
            "Open it in a browser on the same network".to_owned()
        } else if web {
            note.clone()
        } else {
            String::new()
        });

        d.set_system_name(remote::link::system_name());
        d.set_link_address(format!("{host}:{}", r.link_port));
        let linked = r.mode == settings::RemoteMode::Linked;
        d.set_link_state(if linked { state } else { 1 });
        d.set_link_state_label(if linked { label } else { "Off" }.into());
        d.set_link_note(if linked && running {
            "Type it on the other computer when pairing".to_owned()
        } else if linked {
            note
        } else {
            String::new()
        });
        let today = chrono::Local::now().date_naive();
        let rows: Vec<ControllerRow> = r
            .controllers
            .iter()
            .map(|c| ControllerRow {
                name: c.name.as_str().into(),
                note: chrono::DateTime::from_timestamp(c.paired, 0)
                    .map(|t| t.with_timezone(&chrono::Local).date_naive())
                    .map(|day| {
                        if day == today {
                            "Paired today".to_owned()
                        } else {
                            format!("Paired {}", day.format("%-d %b %Y"))
                        }
                    })
                    .unwrap_or_default(),
            })
            .collect();
        sync_model(&self.controllers_model, rows);
        let remotes: Vec<ControllerRow> = r
            .remotes
            .iter()
            .map(|m| {
                let seen = remote::link::parse_fingerprint(&m.fingerprint)
                    .and_then(|fp| self.remote_seen.get(&fp));
                let state = match seen {
                    Some((true, true)) => "online",
                    Some((true, false)) => "no longer lets this one control it",
                    Some((false, _)) => "not reachable now",
                    None => "checking…",
                };
                ControllerRow {
                    name: m.name.as_str().into(),
                    note: format!("{} · {state}", m.address),
                }
            })
            .collect();
        sync_model(&self.remotes_model, remotes);
        d.set_pair_note(self.pair_note.as_str().into());
        d.set_pair_busy(self.pairing_busy);
        self.push_pairing(ui);
    }

    /// The pairing code and how long it lasts; it goes away when it runs out.
    fn push_pairing(&mut self, ui: &AppWindow) {
        let d = ui.global::<SettingsData>();
        if let Some((_, until)) = &self.pairing
            && Instant::now() >= *until
        {
            self.pairing = None;
            if let Some(server) = &self.remote {
                server.close_pairing();
            }
        }
        match &self.pairing {
            Some((code, until)) => {
                let left = until.saturating_duration_since(Instant::now()).as_secs();
                d.set_pairing_code(remote::link::show_code(code));
                d.set_pairing_note(format!(
                    "Type it on the other computer, with this one's address · {}:{:02} left",
                    left / 60,
                    left % 60
                ));
            }
            None => {
                d.set_pairing_code(SharedString::new());
                d.set_pairing_note(SharedString::new());
            }
        }
    }

    fn show_pairing_code(&mut self, ui: &AppWindow) {
        let Some(server) = &self.remote else { return };
        let code = server.open_pairing();
        self.pairing = Some((code, Instant::now() + remote::link::PAIR_TIME));
        self.push_pairing(ui);
    }

    fn cancel_pairing(&mut self, ui: &AppWindow) {
        if let Some(server) = &self.remote {
            server.close_pairing();
        }
        self.pairing = None;
        self.push_pairing(ui);
    }

    fn forget_controller(&mut self, ui: &AppWindow, i: usize) {
        let list = &mut self.settings.settings.remote.controllers;
        if i >= list.len() {
            return;
        }
        let gone = list.remove(i);
        self.settings.save();
        self.sync_remote();
        self.push_remote(ui);
        self.notice(
            ui,
            format!("{} can no longer control this Membrane.", gone.name),
        );
    }

    // ---- Controlling another Membrane ----

    /// Whether a list action can run: only Pause, Resume, Remove and Add reach another
    /// Membrane.
    pub(crate) fn local_only(&mut self, ui: &AppWindow) -> bool {
        if self.viewing.is_some() {
            self.notice(
                ui,
                "Only Pause, Resume, Remove and Add work on another computer for now.".into(),
            );
            return false;
        }
        true
    }

    /// This computer's own list, also while another Membrane's is shown.
    fn local(&self) -> &ListState {
        self.stash.as_ref().unwrap_or(&self.list)
    }

    fn local_mut(&mut self) -> &mut ListState {
        match &mut self.stash {
            Some(l) => l,
            None => &mut self.list,
        }
    }

    fn linked_on(&self) -> bool {
        self.settings.settings.remote.mode == settings::RemoteMode::Linked
    }

    fn target_of(r: &settings::RemoteMembrane) -> Option<remote::control::Target> {
        Some(remote::control::Target {
            address: r.address.clone(),
            fingerprint: remote::link::parse_fingerprint(&r.fingerprint)?,
        })
    }

    fn viewed(&self) -> Option<(&settings::RemoteMembrane, remote::control::Target)> {
        let fp = self.viewing?;
        self.settings
            .settings
            .remote
            .remotes
            .iter()
            .filter_map(|r| Some((r, Self::target_of(r)?)))
            .find(|(_, t)| t.fingerprint == fp)
    }

    fn controller(&mut self) -> Option<&remote::control::Controller> {
        if self.controller.is_none() {
            let id = match self.identity() {
                Ok(id) => id,
                Err(e) => {
                    tracing::warn!("linked: {e:#}");
                    return None;
                }
            };
            let events = |ev| with_app_later(move |app, ui| app.control_event(ui, ev));
            self.controller = remote::control::Controller::start(id, events).ok();
        }
        self.controller.as_ref()
    }

    /// Show this computer (`None`) or a paired Membrane in the window.
    fn view_computer(&mut self, ui: &AppWindow, which: Option<remote::link::Fingerprint>) {
        let which = which.filter(|fp| {
            self.linked_on()
                && self
                    .settings
                    .settings
                    .remote
                    .remotes
                    .iter()
                    .any(|r| remote::link::parse_fingerprint(&r.fingerprint) == Some(*fp))
        });
        if which != self.viewing {
            match (self.viewing.is_some(), which.is_some()) {
                (false, true) => self.stash = Some(std::mem::take(&mut self.list)),
                (true, false) => {
                    if let Some(local) = self.stash.take() {
                        self.list = local;
                    }
                }
                _ => self.list = ListState::default(),
            }
            if which.is_some() {
                self.list.load_sorts(&self.settings.settings.app.list_sorts);
            }
            self.viewing = which;
            self.remote_view = None;
            self.view_problem.clear();
            let target = self.viewed().map(|(_, t)| t);
            if let Some(c) = self.controller() {
                c.watch(target);
            }
        }
        self.push_computers(ui);
        self.refresh(ui);
    }

    fn send_viewed(&mut self, path: &'static str, body: serde_json::Value) {
        let Some((_, target)) = self.viewed() else {
            return;
        };
        if let Some(c) = self.controller() {
            c.send(target, "POST", path, Some(body));
        }
    }

    /// Add to the Membrane shown: a link as it is, a file's contents.
    fn add_to_viewed(&mut self, ui: &AppWindow, source: Source, paused: bool) {
        let Some((r, target)) = self.viewed() else {
            return;
        };
        let name = r.name.clone();
        let bytes = match &source {
            Source::Link(link) => {
                let body = serde_json::json!({ "link": link, "paused": paused });
                if let Some(c) = self.controller() {
                    c.send(target, "POST", "/api/add", Some(body));
                }
                self.notice(ui, format!("Added 1 torrent to {name}."));
                return;
            }
            Source::File(path) => match std::fs::read(path) {
                Ok(b) => bytes::Bytes::from(b),
                Err(e) => {
                    self.notice(ui, format!("Could not read {}: {e}", path.display()));
                    return;
                }
            },
            Source::Bytes(b) => b.clone(),
        };
        if let Some(c) = self.controller() {
            c.send_file(target, bytes, paused);
        }
        self.notice(ui, format!("Added 1 torrent to {name}."));
    }

    fn probe_remotes(&mut self) {
        self.last_probe = Some(Instant::now());
        let targets: Vec<_> = self
            .settings
            .settings
            .remote
            .remotes
            .iter()
            .filter_map(Self::target_of)
            .collect();
        if let Some(c) = self.controller() {
            c.probe(targets);
        }
    }

    /// An answer from another Membrane.
    fn control_event(&mut self, ui: &AppWindow, ev: remote::control::Event) {
        use remote::control::Event;
        match ev {
            Event::State { target, result } => {
                if self.viewing != Some(target.fingerprint) {
                    return;
                }
                let parsed = result.and_then(|json| {
                    remote::Remote::parse(&json).ok_or_else(|| {
                        format!("{} sent a list this Membrane can't read.", target.address)
                    })
                });
                match parsed {
                    Ok(state) => {
                        self.list.set_rows(state.rows());
                        self.remote_view = Some(state);
                        self.view_problem.clear();
                        self.remote_seen.insert(target.fingerprint, (true, true));
                    }
                    Err(problem) => {
                        // An old list would look live: show why it's gone instead.
                        let (_, paired) = self
                            .remote_seen
                            .get(&target.fingerprint)
                            .copied()
                            .unwrap_or((false, true));
                        self.list.set_rows(Vec::new());
                        self.remote_view = None;
                        self.view_problem = problem;
                        self.remote_seen.insert(target.fingerprint, (false, paired));
                    }
                }
                self.push_computers(ui);
                self.refresh(ui);
            }
            Event::Probed {
                target,
                reachable,
                paired,
                name,
            } => {
                self.remote_seen
                    .insert(target.fingerprint, (reachable, paired || !reachable));
                // It may have been renamed there.
                if let Some(name) = name.filter(|n| !n.is_empty()) {
                    let fp = remote::link::hex(&target.fingerprint);
                    if let Some(r) = self
                        .settings
                        .settings
                        .remote
                        .remotes
                        .iter_mut()
                        .find(|r| r.fingerprint == fp)
                        && r.name != name
                    {
                        r.name = name;
                        self.settings.save();
                    }
                }
                self.push_computers(ui);
                self.push_remote(ui);
            }
            Event::Paired { address, result } => {
                self.pairing_busy = false;
                match result {
                    Ok((name, fp)) => {
                        let hex = remote::link::hex(&fp);
                        let list = &mut self.settings.settings.remote.remotes;
                        list.retain(|r| r.fingerprint != hex);
                        list.push(settings::RemoteMembrane {
                            name: name.clone(),
                            address,
                            fingerprint: hex,
                        });
                        self.settings.save();
                        self.remote_seen.insert(fp, (true, true));
                        self.pair_note =
                            format!("Paired with {name}. Pick it in the sidebar to control it.");
                        let d = ui.global::<SettingsData>();
                        d.set_pair_address(SharedString::new());
                        d.set_pair_code(SharedString::new());
                    }
                    Err(e) => self.pair_note = e,
                }
                self.push_remote(ui);
                self.push_computers(ui);
            }
            Event::Failed { target, message } => {
                let name = self
                    .settings
                    .settings
                    .remote
                    .remotes
                    .iter()
                    .find(|r| {
                        remote::link::parse_fingerprint(&r.fingerprint) == Some(target.fingerprint)
                    })
                    .map_or(target.address.clone(), |r| r.name.clone());
                self.notice(ui, format!("{name}: {message}"));
            }
        }
    }

    /// "Pair" pressed under "Membranes you control".
    fn pair_remote(&mut self, ui: &AppWindow) {
        let d = ui.global::<SettingsData>();
        let address = d.get_pair_address().trim().to_owned();
        let code = d.get_pair_code().trim().to_owned();
        if address.is_empty() || code.is_empty() {
            self.pair_note = "Type the other computer's address and the code it shows.".into();
            self.push_remote(ui);
            return;
        }
        let name = self.computer_name();
        let Some(c) = self.controller() else {
            self.pair_note = "Could not make this computer's certificate.".into();
            self.push_remote(ui);
            return;
        };
        c.pair(address, code, name);
        self.pairing_busy = true;
        self.pair_note = "Pairing…".into();
        self.push_remote(ui);
    }

    fn forget_remote(&mut self, ui: &AppWindow, i: usize) {
        let list = &mut self.settings.settings.remote.remotes;
        if i >= list.len() {
            return;
        }
        let gone = list.remove(i);
        self.settings.save();
        if remote::link::parse_fingerprint(&gone.fingerprint) == self.viewing {
            self.view_computer(ui, None);
        }
        // Said on the Remote page, where the row was removed.
        self.pair_note = format!("Removed {}. Pair again to control it.", gone.name);
        self.push_remote(ui);
        self.push_computers(ui);
    }

    /// The sidebar's computers: this one and the paired Membranes, while Linked is on.
    fn push_computers(&mut self, ui: &AppWindow) {
        let r = &self.settings.settings.remote;
        let mut items = Vec::new();
        if self.linked_on() && !r.remotes.is_empty() {
            items.push(SideComputer {
                label: self.computer_name(),
                key: -1,
                state: 0,
            });
            for (i, m) in r.remotes.iter().enumerate() {
                let seen = remote::link::parse_fingerprint(&m.fingerprint)
                    .and_then(|fp| self.remote_seen.get(&fp));
                items.push(SideComputer {
                    label: m.name.as_str().into(),
                    key: i as i32,
                    state: match seen {
                        Some((true, true)) => 0,
                        None => 1,
                        _ => 2,
                    },
                });
            }
        }
        sync_model(&self.computers_model, items);
        let current = self
            .viewing
            .and_then(|fp| {
                r.remotes
                    .iter()
                    .position(|m| remote::link::parse_fingerprint(&m.fingerprint) == Some(fp))
            })
            .map_or(-1, |i| i as i32);
        ui.set_computer(current);
        let (shown, note) = match self.viewed() {
            Some((m, _)) if !self.view_problem.is_empty() => {
                (m.name.clone(), self.view_problem.clone())
            }
            Some((m, _)) if self.remote_view.is_none() => {
                (m.name.clone(), format!("Connecting to {}…", m.name))
            }
            Some((m, _)) => (m.name.clone(), String::new()),
            None => (String::new(), String::new()),
        };
        ui.global::<DetailData>().set_elsewhere(shown.clone());
        ui.set_remote_name(shown);
        ui.set_list_note(note);
    }

    /// A new password typed on the Remote page.
    fn set_web_password(&mut self, ui: &AppWindow, password: &str) {
        let d = ui.global::<SettingsData>();
        d.set_web_password(SharedString::new());
        if password.is_empty() {
            return;
        }
        self.settings.settings.remote.web_password = remote::auth::hash_password(password);
        self.settings.save();
        self.sync_remote();
        self.push_remote(ui);
        self.notice(
            ui,
            "Password set. Browsers signed in before have to sign in again.".into(),
        );
    }

    fn apply_theme(&self, ui: &AppWindow) {
        let theme = match std::env::var("MEMBRANE_THEME").as_deref() {
            Ok("dark") => 1,
            Ok("light") => 0,
            _ => settings_view::theme_value(self.settings.settings.app.theme),
        };
        ui.global::<Tokens>().set_theme(theme);
        ui.set_window_theme(theme);
        ui.global::<DetailData>()
            .set_short_names(self.settings.settings.app.short_file_names);
    }

    fn push_settings(&mut self, ui: &AppWindow) {
        let folder = self.base.folder(&self.settings.settings);
        self.settings_view
            .push(ui, &self.settings.settings, &folder);
        let d = ui.global::<SettingsData>();
        d.set_tray_note(
            if self.tray_failed {
                "This desktop shows no tray icons, so closing the window quits"
            } else {
                "Downloads go on with the window closed"
            }
            .into(),
        );
        d.set_settings_file(
            self.settings
                .path
                .as_ref()
                .map_or("memory only (--no-state)".into(), |p| {
                    p.display().to_string()
                }),
        );
        d.set_state_folder(
            self.state
                .as_ref()
                .map_or(String::new(), |p| p.display().to_string()),
        );
        d.set_licenses_file(
            paths::licenses_file().map_or(String::new(), |p| p.display().to_string()),
        );
        self.push_remote(ui);
        self.push_skip_note(ui);
        self.push_favorites(ui);
    }

    /// The parts of the settings pages that change by themselves.
    fn push_live(&self, ui: &AppWindow, down: f64, up: f64) {
        let now = chrono::Local::now();
        let s = &self.settings.settings;
        self.settings_view
            .push_usage(ui, s, &self.usage.month, now.date_naive());
        let d = ui.global::<SettingsData>();
        d.set_down_now(format::speed(down));
        d.set_up_now(format::speed(up));
        d.set_sched_active(
            rules::schedule_active(&s.schedule, now.naive_local()) && !self.sched_skip,
        );
        d.set_sched_until(settings::clock(s.schedule.to));
        let st = self.engine().port_status();
        let (state, label, note) = if st.port == 0 {
            (
                2,
                "Not listening",
                "No free port found: peers can't connect to you".to_owned(),
            )
        } else if st.reached {
            (
                0,
                "Open",
                format!(
                    "TCP and uTP on {} · peers on the internet reach you",
                    st.port
                ),
            )
        } else if st.moved {
            (2, "Moved", self.port_note.clone())
        } else {
            (
                1,
                "Listening",
                format!("TCP and uTP on {} · open once a peer connects in", st.port),
            )
        };
        d.set_port_state(state);
        d.set_port_label(label.into());
        d.set_port_note(note);
        d.set_network_note(if self.restart_at.is_some() {
            "Reconnecting with the new settings…".into()
        } else {
            SharedString::new()
        });
        let mut notes = Vec::new();
        if self.base.env_limits != (None, None) {
            notes.push("MEMBRANE_DOWN_LIMIT / MEMBRANE_UP_LIMIT override these limits.".to_owned());
        }
        d.set_limits_note(notes.join(" "));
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
        if new.cap.value != old.cap.value
            || new.cap.unit != old.cap.unit
            || new.cap.on != old.cap.on
        {
            // A new cap gets its own 80 % warning.
            self.usage.month.warned = false;
            self.usage.mark();
        }
        let restart = engine_key(&self.base, &new) != engine_key(&self.base, &old);
        let tray_changed = new.app.close_to_tray != old.app.close_to_tray;
        let remote_changed = new.remote != old.remote;
        self.settings.settings = new;
        self.settings.save();
        if remote_changed {
            self.sync_remote();
            if !self.linked_on() && self.viewing.is_some() {
                self.view_computer(ui, None);
            }
            self.push_remote(ui);
            self.push_computers(ui);
        }
        if tray_changed {
            self.sync_tray();
            self.push_settings(ui);
        }
        self.apply_theme(ui);
        if restart {
            self.restart_at = Some(Instant::now() + RESTART_DELAY);
        }
        let down: f64 = self.local().all().iter().map(|r| r.down_speed).sum();
        let up: f64 = self.local().all().iter().map(|r| r.up_speed).sum();
        self.push_live(ui, down, up);
    }

    /// A field lost focus: apply it, then show every value cleaned up.
    fn settings_commit(&mut self, ui: &AppWindow) {
        self.settings_changed(ui);
        self.push_settings(ui);
    }

    /// Favourite folders as Settings › General lists them, the default one marked.
    fn push_favorites(&self, ui: &AppWindow) {
        let default = self.base.folder(&self.settings.settings);
        let labels = paths::favorite_labels(&self.favorites.list);
        let rows: Vec<FavFolder> = self
            .favorites
            .list
            .iter()
            .zip(labels)
            .map(|(p, name)| {
                let (free, used) = match paths::disk_space(p) {
                    Some((free, total)) if total > 0 => (
                        format!("{} free", format::size(free)),
                        1.0 - free as f32 / total as f32,
                    ),
                    _ => (String::new(), 0.0),
                };
                FavFolder {
                    name,
                    path: p.display().to_string(),
                    free,
                    used,
                    default: paths::same_folder(p, &default),
                }
            })
            .collect();
        let d = ui.global::<SettingsData>();
        d.set_favorites(rows.into());
        d.set_has_kofi(!KOFI_URL.is_empty());
        d.set_needs_restart(self.settings.settings.app.interface_size != scale::started_with());
    }

    /// New torrents go to `path` from now on.
    fn set_default_folder(&mut self, ui: &AppWindow, path: PathBuf) {
        self.settings.settings.downloads.folder = path.clone();
        self.settings.save();
        self.last_folder.save(&path);
        self.push_settings(ui);
        if self.base.cli_dir.is_none() {
            self.restart_at = Some(Instant::now() + RESTART_DELAY);
        }
    }

    /// Settings › General › Add a folder: pick one, star it.
    fn add_favorite(&mut self) {
        if self.native_dialog_open {
            return;
        }
        self.native_dialog_open = true;
        let start = self.base.folder(&self.settings.settings);
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title("Add a favourite folder")
                .set_directory(start)
                .pick_folder();
            with_app_later(move |app, ui| {
                app.native_dialog_open = false;
                if let Some(path) = picked
                    && !app.favorites.contains(&path)
                {
                    app.favorites.toggle(&path);
                    app.push_sidebar(ui);
                    app.push_favorites(ui);
                }
            });
        });
    }

    /// The Free space popover: drives, the sidebar's warning, the biggest torrents.
    fn push_space(&mut self, ui: &AppWindow) {
        self.space_at = Some(Instant::now());
        let save_dir = self.engine().download_dir().to_owned();
        let rows = self.local().all();
        let drives = space::drives(&save_dir, rows);
        let low: Vec<&space::Drive> = drives.iter().filter(|d| d.low()).collect();
        ui.set_space_low(!low.is_empty());
        ui.set_space_note(match low.first() {
            Some(d) => format!(
                "{} is almost full: {} unfinished {} still {} {} there",
                d.name(),
                d.unfinished,
                if d.unfinished == 1 {
                    "torrent"
                } else {
                    "torrents"
                },
                if d.unfinished == 1 { "needs" } else { "need" },
                format::size(d.needed),
            ),
            None => SharedString::new(),
        });
        if !self.space_open {
            return;
        }
        let drive_rows: Vec<DriveRow> = drives
            .iter()
            .map(|d| {
                let total = d.total.max(1) as f32;
                let used = d.total.saturating_sub(d.free);
                let membrane = d.membrane.min(used);
                DriveRow {
                    name: d.name(),
                    size: format::size(d.total),
                    free: format::size(d.free),
                    membrane: membrane as f32 / total,
                    other: (used - membrane) as f32 / total,
                    low: d.low(),
                }
            })
            .collect();
        let big = space::biggest(rows, 5);
        let top = big.first().map_or(1, |r| r.done_bytes.max(1)) as f32;
        let big_rows: Vec<BigTorrent> = big
            .iter()
            .map(|r| BigTorrent {
                id: r.id as i32,
                name: r.name.clone(),
                folder: r.folder.parent().unwrap_or(&r.folder).display().to_string(),
                size: format::size(r.done_bytes),
                share: r.done_bytes as f32 / top,
            })
            .collect();
        ui.set_space_drives(drive_rows.into());
        ui.set_space_big(big_rows.into());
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

// ---- Settings › Import ----

impl App {
    /// Info hashes of the torrents Membrane has.
    fn import_hashes(&self) -> HashSet<String> {
        self.engine()
            .snapshot()
            .into_iter()
            .map(|r| r.info_hash)
            .filter(|h| !h.is_empty())
            .collect()
    }

    fn push_import(&mut self, ui: &AppWindow) {
        let starred = self.favorites.list.clone();
        self.import.push(ui, &starred);
    }

    /// The Import page opened (or "Check again"): look for both apps and read the one shown.
    fn import_opened(&mut self, ui: &AppWindow) {
        let todo = self.import.detect();
        self.import_scan(ui, todo);
    }

    /// Reads the places on a thread: thousands of torrents take a moment.
    fn import_scan(&mut self, ui: &AppWindow, places: Vec<import::Place>) {
        if !places.is_empty() {
            let generation = self.import.generation();
            std::thread::spawn(move || {
                let results: Vec<_> = places
                    .into_iter()
                    .map(|p| {
                        let scan = import::scan(&p);
                        (p.dir, scan)
                    })
                    .collect();
                with_app_later(move |app, ui| {
                    let have = app.import_hashes();
                    app.import.scanned(generation, results, &have);
                    app.push_import(ui);
                });
            });
        }
        self.push_import(ui);
    }

    fn import_choose_folder(&mut self, _ui: &AppWindow) {
        if self.native_dialog_open {
            return;
        }
        self.native_dialog_open = true;
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title("Folder with qBittorrent's or Transmission's torrents")
                .pick_folder();
            with_app_later(move |app, ui| {
                app.native_dialog_open = false;
                let Some(dir) = picked else { return };
                match import::place_from_folder(&dir) {
                    Some(place) => {
                        let todo = app.import.choose(place);
                        app.import_scan(ui, todo);
                    }
                    None => app.notice(
                        ui,
                        format!(
                            "No qBittorrent or Transmission torrents in {}",
                            dir.display()
                        ),
                    ),
                }
            });
        });
    }

    /// Adds the picked torrents where the other app keeps their files. The engine adds
    /// them in the background; a card over the window shows how far it is.
    fn run_import(&mut self, ui: &AppWindow) {
        if self.import.job.is_some() {
            return;
        }
        self.import.check_running();
        if self.import.running.is_some() {
            self.push_import(ui);
            return;
        }
        let opts = import_view::ImportView::options(ui);
        let client = self.import.client.unwrap_or(import::Client::Qbit);
        let (picked, skipped) = self.import.take_picked();
        let now = chrono::Local::now().timestamp();
        let then = self.settings.settings.seeding.then;
        let rate = |b: u32| {
            if b >= 1_000_000 {
                settings::Rate::mb(f64::from(b) / 1e6)
            } else {
                settings::Rate::kb(f64::from(b) / 1e3)
            }
        };
        let mut folders: Vec<PathBuf> = Vec::new();
        for it in &picked {
            if !folders.contains(&it.save_dir) {
                folders.push(it.save_dir.clone());
            }
        }
        let mut job = import_view::Job {
            outcome: import_view::Outcome {
                client,
                added: 0,
                paused: 0,
                checked: 0,
                magnets: 0,
                skipped,
            },
            total: 0,
            done: 0,
            waiting: HashMap::new(),
            shown: false,
            hidden: false,
        };
        let mut adds = Vec::new();
        for mut it in picked {
            let source = match (it.torrent.take(), &it.magnet) {
                (Some(b), _) => Source::Bytes(b.into()),
                (None, Some(m)) => Source::Link(m.clone()),
                (None, None) => continue,
            };
            let magnet = source.is_magnet();
            // Already complete in the other app: no "Download finished" when it shows up.
            if it.progress >= 1.0 && !it.missing {
                self.imported_done.insert(it.info_hash.clone());
            }
            // Saved progress only when there is some and the files are there; otherwise
            // the engine reads the files (and finds what is on disk) itself.
            let have = it
                .have
                .clone()
                .filter(|h| opts.trust && !it.missing && h.iter().any(|&b| b != 0));
            let checked = !magnet && have.is_none();
            let keep_paused = opts.keep_paused && it.paused();
            let root_folder = if magnet {
                source.magnet_name()
            } else {
                it.root_folder.clone()
            };
            let req = AddRequest {
                save_dir: Some(it.save_dir.clone()),
                root_folder,
                only_files: it.only_files.clone(),
                paused: keep_paused,
                sequential: it.sequential,
                have_pieces: have,
                renamed: it.renamed.clone(),
                ..AddRequest::new(source)
            };
            self.meta.edit(&it.info_hash, |m| {
                m.added = m.added.or(it.added).or(Some(now));
                m.uploaded = m.uploaded.max(it.uploaded);
                if it.progress >= 1.0 {
                    m.completed = m.completed.or(it.completed);
                }
                if m.name.is_none() {
                    m.name = it.display_name.clone();
                }
                if opts.keep_labels {
                    m.labels = it.labels.clone();
                }
                if opts.keep_limits {
                    m.down_limit = m.down_limit.or(it.down_limit.map(rate));
                    m.up_limit = m.up_limit.or(it.up_limit.map(rate));
                    if m.seeding.is_none()
                        && (it.ratio_limit.is_some() || it.seeding_minutes.is_some())
                    {
                        m.seeding = Some(settings::Seeding {
                            ratio: it.ratio_limit.unwrap_or(0.0),
                            days: it.seeding_minutes.map_or(0.0, |m| m as f64 / 1440.0),
                            then,
                        });
                    }
                }
            });
            let o = &mut job.outcome;
            o.added += 1;
            o.magnets += usize::from(magnet);
            o.checked += usize::from(checked);
            o.paused += usize::from(keep_paused);
            job.total += 1;
            if magnet {
                // Waits for peers to send its file list: shows as a row in the list
                // right away, nothing to wait for here.
                job.done += 1;
                self.engine().add_with(req);
            } else {
                adds.push((it.info_hash.clone(), req));
                job.waiting
                    .insert(it.info_hash.clone(), (it, keep_paused, checked));
            }
        }
        self.meta.save();
        if opts.star_folders {
            for f in folders {
                if !self.favorites.contains(&f) {
                    self.favorites.toggle(&f);
                }
            }
        }
        self.import.job = Some(job);
        // The list under the card stays as it was until the done screen replaces it.
        ui.global::<ImportData>().set_can_import(false);
        for (hash, req) in adds {
            self.engine().add_then(req, move |ok| {
                with_app_later(move |app, ui| app.import_added(ui, &hash, ok));
            });
        }
        self.import_progress(ui);
        after(Duration::from_millis(400), |app, ui| {
            if let Some(job) = app.import.job.as_mut() {
                job.shown = true;
                app.import_progress(ui);
            }
        });
    }

    /// The engine has added one imported torrent (or failed to).
    fn import_added(&mut self, ui: &AppWindow, hash: &str, ok: bool) {
        if let Some(job) = self.import.job.as_mut() {
            job.added(hash, ok);
        }
        self.import_progress(ui);
    }

    /// The card over the window, and the done screen once every torrent is in.
    fn import_progress(&mut self, ui: &AppWindow) {
        let Some(job) = &self.import.job else { return };
        if !job.finished() {
            job.push(ui);
            return;
        }
        let job = self.import.job.take().unwrap();
        let o = job.outcome;
        tracing::info!("imported {} torrents from {}", o.added, o.client.name());
        let d = ui.global::<ImportData>();
        if d.get_busy() {
            d.set_busy(false);
            ui.invoke_focus_list();
        }
        if job.hidden && ui.get_view() != 1 {
            self.notice(
                ui,
                format!(
                    "Imported {} from {}",
                    import_view::plural(o.added, "torrent"),
                    o.client.name()
                ),
            );
        }
        self.import.show_outcome(ui, &o);
        self.push_import(ui);
        self.refresh(ui);
    }
}

// ---- Tray, window and the desktop ----

impl App {
    /// The in-app logo (44 px in the rail, 38 in the About bar) from the stored size that
    /// fits the window's scale, so it stays sharp at 150% and 200%. Redone when the window
    /// moves to a screen with another scale.
    fn sync_logo(&mut self, ui: &AppWindow) {
        let scale = ui.scale_factor();
        if scale == self.logo_scale {
            return;
        }
        self.logo_scale = scale;
        let (size, px) = icon::rgba(icon::Kind::App, (44.0 * scale).ceil() as u32);
        let buf = crate::view::SharedPixelBuffer::clone_from_slice(&px, size, size);
        ui.global::<Tokens>()
            .set_logo(crate::view::Image::from_rgba8(buf));
        let (size, px) = icon::rgba(icon::Kind::TrayBlack, (18.0 * scale).ceil() as u32);
        let buf = crate::view::SharedPixelBuffer::clone_from_slice(&px, size, size);
        ui.global::<Tokens>()
            .set_mark(crate::view::Image::from_rgba8(buf));
        let (size, px) = icon::rgba(icon::Kind::TrayBlack, (64.0 * scale).ceil() as u32);
        let buf = crate::view::SharedPixelBuffer::clone_from_slice(&px, size, size);
        ui.global::<Tokens>()
            .set_mark_large(crate::view::Image::from_rgba8(buf));
        let (size, px) = icon::rgba(icon::Kind::TrayWhite, (18.0 * scale).ceil() as u32);
        let buf = crate::view::SharedPixelBuffer::clone_from_slice(&px, size, size);
        ui.global::<Tokens>()
            .set_mark_white(crate::view::Image::from_rgba8(buf));
        let (size, px) = icon::rgba(icon::Kind::TrayWhite, (64.0 * scale).ceil() as u32);
        let buf = crate::view::SharedPixelBuffer::clone_from_slice(&px, size, size);
        ui.global::<Tokens>()
            .set_mark_large_white(crate::view::Image::from_rgba8(buf));
    }

    /// Tray icon on while "Close to tray" is on, if the desktop has a tray.
    fn sync_tray(&mut self) {
        let want = self.settings.settings.app.close_to_tray;
        if !want {
            self.tray = None;
            return;
        }
        if self.tray.is_some() || self.tray_failed {
            return;
        }
        let on_event: tray::OnEvent =
            std::sync::Arc::new(|ev| with_app_later(move |app, ui| app.tray_event(ui, ev)));
        self.tray = tray::Tray::start(on_event);
        self.tray_failed = self.tray.is_none();
        self.push_tray();
    }

    fn push_tray(&mut self) {
        let Some(tray) = &mut self.tray else { return };
        let rows = self.stash.as_ref().unwrap_or(&self.list).all();
        let down: f64 = rows.iter().map(|r| r.down_speed).sum();
        let up: f64 = rows.iter().map(|r| r.up_speed).sum();
        let count =
            |f: fn(Status) -> bool| rows.iter().filter(|r| !r.pending && f(r.status)).count();
        let downloading = count(|s| {
            matches!(
                s,
                Status::Downloading | Status::Stalled | Status::Fetching | Status::Checking
            )
        });
        let seeding = count(|s| s == Status::Seeding);
        let mut counts = Vec::new();
        if downloading > 0 {
            counts.push(format!("{downloading} downloading"));
        }
        if seeding > 0 {
            counts.push(format!("{seeding} seeding"));
        }
        if counts.is_empty() {
            counts.push(match rows.len() {
                0 => "No torrents".to_owned(),
                1 => "1 torrent, nothing running".to_owned(),
                n => format!("{n} torrents, nothing running"),
            });
        }
        tray.set_status(tray::Status {
            speeds: format!("↓ {}   ↑ {}", format::speed(down), format::speed(up)),
            counts: counts.join(" · "),
        });
    }

    fn tray_event(&mut self, ui: &AppWindow, ev: tray::TrayEvent) {
        match ev {
            tray::TrayEvent::Show => self.show_window(ui),
            tray::TrayEvent::PauseAll => {
                let rows: Vec<(usize, String)> = self
                    .local()
                    .all()
                    .iter()
                    .filter(|r| !r.pending)
                    .map(|r| (r.id, r.info_hash.clone()))
                    .collect();
                for (_, h) in &rows {
                    self.meta.set_queued(h, false);
                    self.meta.set_forced(h, false);
                }
                let ids: Vec<usize> = rows.iter().map(|(id, _)| *id).collect();
                self.engine().pause(&ids);
                after(Duration::from_millis(250), |app, ui| app.refresh(ui));
            }
            tray::TrayEvent::ResumeAll => {
                // Unfinished ones go through the download queue; finished ones seed again.
                let mut ids = Vec::new();
                let limit = self.settings.settings.connections.active_downloads > 0;
                let paused: Vec<(usize, String, bool)> = self
                    .list
                    .all()
                    .iter()
                    .filter(|r| !r.pending && matches!(r.status, Status::Paused | Status::Error))
                    .map(|r| (r.id, r.info_hash.clone(), r.done_bytes < r.total_bytes))
                    .collect();
                for (id, h, unfinished) in paused {
                    if unfinished && limit && self.usage.month.paused_by_cap.is_empty() {
                        self.meta.set_queued(&h, true);
                    } else {
                        ids.push(id);
                    }
                }
                self.engine().resume(&ids);
                after(Duration::from_millis(250), |app, ui| app.refresh(ui));
            }
            tray::TrayEvent::Quit => self.quit(ui),
        }
    }

    fn show_window(&mut self, ui: &AppWindow) {
        let was_hidden = self.hidden;
        self.hidden = false;
        if !ui.is_open() {
            self.window.apply(ui);
        }
        if let Err(e) = ui.show() {
            tracing::warn!("showing the window: {e}");
        }
        if was_hidden {
            self.push_list(ui);
        }
    }

    /// The window's close button: to the tray if there is one, else quit.
    fn close_requested(&mut self, ui: &AppWindow) {
        self.window.remember(ui);
        if self.tray.is_none() {
            self.quit(ui);
            return;
        }
        self.hidden = true;
        if let Err(e) = ui.hide() {
            tracing::warn!("hiding the window: {e}");
        }
        self.detail.window_closed();
        // Once the window and its web view are gone, hand the freed memory back.
        after(Duration::from_millis(500), |_, _| {
            membrane_core::give_back_free_memory()
        });
        self.tell_about_tray();
    }

    /// Once: say that closing the window didn't stop the downloads.
    fn tell_about_tray(&self) {
        let marker = self.state.as_ref().map(|d| d.join("told-about-tray"));
        if marker.as_ref().is_some_and(|m| m.exists()) {
            return;
        }
        notify::send(
            "Membrane is still running",
            "Downloads go on in the tray. To quit, use Quit in the tray icon's menu.",
        );
        if let Some(m) = marker {
            let _ = std::fs::write(m, "");
        }
    }

    fn quit(&mut self, ui: &AppWindow) {
        if !self.hidden {
            self.window.remember(ui);
        }
        let _ = ui.hide();
        crate::view::quit_event_loop();
    }

    /// Another start of Membrane handed over its arguments: show the window, add them.
    fn incoming(&mut self, ui: &AppWindow, args: Vec<String>) {
        if args.len() == 1 && args[0] == instance::QUIT {
            self.quit(ui);
            return;
        }
        self.show_window(ui);
        if ui.get_view() != 0 && !args.is_empty() {
            ui.set_view(0);
        }
        if !args.is_empty() {
            self.open_sources(ui, args, false);
        }
    }

    /// Ask the system who opens magnet links (on Linux that runs `xdg-mime`, so not on
    /// the UI thread).
    fn check_handler(&mut self, _ui: &AppWindow) {
        std::thread::spawn(|| {
            let handler = handlers::current();
            with_app_later(move |app, ui| {
                app.handler = handler;
                app.push_handler(ui);
            });
        });
    }

    fn push_handler(&self, ui: &AppWindow) {
        let d = ui.global::<SettingsData>();
        d.set_handler_is_membrane(self.handler == handlers::Handler::Membrane);
        d.set_handler_note(
            match self.handler {
                handlers::Handler::Membrane => "Membrane opens them",
                handlers::Handler::Other => "Another app opens them now",
                handlers::Handler::Nobody => "No app is set to open them",
            }
            .into(),
        );
    }

    fn use_membrane_for_links(&mut self, ui: &AppWindow) {
        match handlers::register() {
            Ok(true) => self.notice(
                ui,
                "Magnet links and .torrent files now open in Membrane.".into(),
            ),
            Ok(false) => self.notice(
                ui,
                "Pick Membrane for MAGNET and .torrent in the Default apps window that opened."
                    .into(),
            ),
            Err(e) => self.notice(
                ui,
                format!("Could not set Membrane as the app for magnet links: {e}"),
            ),
        }
        self.handler = handlers::current();
        self.push_handler(ui);
        // Windows: the user may still be picking it in Settings.
        after(Duration::from_secs(10), |app, ui| app.check_handler(ui));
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
    d.on_set_web_password(|text| with_app(move |app, ui| app.set_web_password(ui, &text)));
    d.on_show_pairing_code(|| with_app(|app, ui| app.show_pairing_code(ui)));
    d.on_cancel_pairing(|| with_app(|app, ui| app.cancel_pairing(ui)));
    d.on_forget_controller(|i| {
        with_app(move |app, ui| app.forget_controller(ui, i.max(0) as usize))
    });
    d.on_pair_remote(|| with_app(|app, ui| app.pair_remote(ui)));
    d.on_forget_remote(|i| with_app(move |app, ui| app.forget_remote(ui, i.max(0) as usize)));
    ui.on_pick_computer(|key| {
        with_app(move |app, ui| {
            let fp = usize::try_from(key)
                .ok()
                .and_then(|i| app.settings.settings.remote.remotes.get(i))
                .and_then(|m| remote::link::parse_fingerprint(&m.fingerprint));
            app.view_computer(ui, fp);
            ui.set_view(0);
        })
    });
    d.on_use_membrane(|| with_app(|app, ui| app.use_membrane_for_links(ui)));
    d.on_open_settings_folder(|| {
        with_app(|app, _| {
            if let Some(dir) = app.settings.path.as_ref().and_then(|p| p.parent()) {
                open::open(dir);
            }
        })
    });
    d.on_open_state_folder(|| {
        with_app(|app, _| {
            if let Some(dir) = &app.state {
                open::open(dir);
            }
        })
    });
    d.on_open_licenses(|| {
        if let Some(file) = paths::licenses_file() {
            open::open(&file);
        }
    });
    d.on_search_edited(|text| with_app(move |app, ui| app.settings_view.search(ui, &text)));
    d.on_fav_default(|i| {
        with_app(move |app, ui| {
            if let Some(p) = usize::try_from(i)
                .ok()
                .and_then(|i| app.favorites.list.get(i).cloned())
            {
                app.set_default_folder(ui, p);
            }
        })
    });
    d.on_fav_remove(|i| {
        with_app(move |app, ui| {
            if let Some(p) = usize::try_from(i)
                .ok()
                .and_then(|i| app.favorites.list.get(i).cloned())
            {
                app.favorites.toggle(&p);
                app.push_sidebar(ui);
                app.push_favorites(ui);
            }
        })
    });
    d.on_fav_add(|| with_app(|app, _| app.add_favorite()));
    d.on_restart_now(|| {
        with_app(|app, ui| {
            app.updater.relaunch_on_quit();
            app.quit(ui);
        })
    });
    d.on_open_source(|| open::url(SOURCE_URL));
    d.on_open_kofi(|| {
        if !KOFI_URL.is_empty() {
            open::url(KOFI_URL);
        }
    });
    d.on_cap_carry_on(|| {
        with_app(|app, ui| {
            // The next tick (within a second) sees the cap as not reached, so check_cap
            // resumes what it paused and the 1 MB/s hold ends.
            app.usage.month.carry_on = true;
            app.usage.mark();
            app.usage.save();
            app.notice(
                ui,
                "Carrying on past the data cap until the 1st.".to_owned(),
            );
        })
    });
    d.on_open_web(|| {
        with_app(|_, ui| {
            let address = ui.global::<SettingsData>().get_web_address();
            if address.starts_with("http://") || address.starts_with("https://") {
                open::url(&address);
            }
        })
    });
    d.on_skip_schedule(|| {
        with_app(|app, ui| {
            // The limits follow within a second, at the next tick.
            app.sched_skip = true;
            ui.global::<SettingsData>().set_sched_active(false);
        })
    });
    ui.on_space_opened(|open| {
        with_app(move |app, ui| {
            app.space_open = open;
            if open {
                app.push_space(ui);
            }
        })
    });
    ui.on_space_show_all(|| {
        with_app(|app, ui| {
            app.list.set_filter(Filter::default());
            app.list.pick_sort(SortKey::Size);
            app.list.set_sort_rev(false);
            app.save_sorts();
            ui.set_view(0);
            app.push_list(ui);
        })
    });
    ui.on_space_folder(|id| {
        with_app(move |app, _| {
            if app.viewing.is_some() {
                return;
            }
            if let Some(path) = usize::try_from(id)
                .ok()
                .and_then(|id| app.engine().local_path(id, None))
            {
                open::reveal(&path);
            }
        })
    });
    ui.on_space_remove(|id| {
        let Ok(id) = usize::try_from(id) else { return };
        with_app(move |app, ui| {
            app.list.press_for_menu(id);
            app.push_list(ui);
            app.ask_remove(ui);
        })
    });
    wire_import(ui);
    let st = ui.global::<StatsData>();
    st.on_step(|by| {
        with_app(move |app, ui| {
            app.stats.step(&app.usage, by);
            app.push_stats(ui);
        })
    });
    st.on_pick_month(|i| {
        with_app(move |app, ui| {
            app.stats.pick_bar(&app.usage, i as usize);
            app.push_stats(ui);
        })
    });
    st.on_changed(|| with_app(|app, ui| app.push_stats(ui)));
    st.on_cap_settings(|| {
        with_app(|app, ui| {
            ui.global::<SettingsData>().set_page(0);
            ui.set_view(1);
            let down: f64 = app.local().all().iter().map(|r| r.down_speed).sum();
            let up: f64 = app.local().all().iter().map(|r| r.up_speed).sum();
            app.push_live(ui, down, up);
        })
    });
    ui.on_view_changed(|view| {
        with_app(move |app, ui| {
            app.feeds_view_changed(ui, view);
            app.watch_view_changed(ui, view);
            if view == 1 {
                if ui.global::<SettingsData>().get_page() == 4 {
                    app.import_opened(ui);
                }
                let down: f64 = app.local().all().iter().map(|r| r.down_speed).sum();
                let up: f64 = app.local().all().iter().map(|r| r.up_speed).sum();
                app.push_live(ui, down, up);
            } else if view == 3 {
                app.stats.reset();
                app.push_stats(ui);
            } else {
                ui.invoke_focus_list();
            }
        })
    });
}

fn wire_import(ui: &AppWindow) {
    let d = ui.global::<ImportData>();
    d.on_opened(|| with_app(|app, ui| app.import_opened(ui)));
    d.on_check_again(|| with_app(|app, ui| app.import_opened(ui)));
    d.on_pick_source(|i| {
        with_app(move |app, ui| {
            let c = if i == 0 {
                import::Client::Qbit
            } else {
                import::Client::Transmission
            };
            let todo = app.import.pick_client(c);
            app.import_scan(ui, todo);
        })
    });
    d.on_choose_folder(|| with_app(|app, ui| app.import_choose_folder(ui)));
    d.on_toggle_place(|i| {
        with_app(move |app, ui| {
            let have = app.import_hashes();
            let todo = app.import.toggle_place(i.max(0) as usize, &have);
            app.import_scan(ui, todo);
        })
    });
    d.on_set_filter(|i| {
        with_app(move |app, ui| {
            app.import.set_filter(i.max(0) as usize);
            app.push_import(ui);
        })
    });
    d.on_query_edited(|q| {
        with_app(move |app, ui| {
            app.import.set_query(&q);
            app.push_import(ui);
        })
    });
    d.on_toggle_all(|| {
        with_app(|app, ui| {
            app.import.toggle_all();
            app.push_import(ui);
        })
    });
    d.on_toggle_row(|i| {
        with_app(move |app, ui| {
            app.import.toggle_row(i.max(0) as usize);
            app.push_import(ui);
        })
    });
    d.on_show_all(|| {
        with_app(|app, ui| {
            app.import.show_all();
            app.push_import(ui);
        })
    });
    d.on_option_changed(|| {
        with_app(|app, ui| {
            app.import
                .set_include_missing(ui.global::<ImportData>().get_include_missing());
            app.push_import(ui);
        })
    });
    d.on_import(|| with_app(|app, ui| app.run_import(ui)));
    d.on_hide_busy(|| {
        with_app(|app, ui| {
            if let Some(job) = app.import.job.as_mut() {
                job.hidden = true;
            }
            ui.global::<ImportData>().set_busy(false);
            ui.invoke_focus_list();
        })
    });
    d.on_go_to_torrents(|| {
        with_app(|_, ui| {
            ui.set_view(0);
            ui.invoke_view_changed(0);
        })
    });
    d.on_again(|| with_app(|app, ui| app.import_opened(ui)));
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

fn file_row(l: &Line, icons: &file_icons::SharedIcons) -> FileRow {
    let icon = icons
        .try_borrow_mut()
        .ok()
        .and_then(|mut i| i.for_line(&l.name, l.folder));
    FileRow {
        has_icon: icon.is_some(),
        icon: icon.unwrap_or_default(),
        depth: l.depth as i32,
        name: l.name.as_str().into(),
        size: format::size(l.len),
        checked: l.checked as i32,
        priority: detail_view::priority_code(l.priority),
        folder: l.folder,
        expanded: l.expanded,
        reuse: l.from.is_some(),
    }
}

/// A busy torrent can hold many files open at once. Debian allows 1,024 open files by
/// default (soft limit), too few for a torrent with thousands of files. Raise the soft limit
/// to the hard one, as other clients do. Windows has no such limit.
fn raise_open_file_limit() {
    #[cfg(unix)]
    // SAFETY: getrlimit/setrlimit with a valid, initialised struct.
    unsafe {
        let mut r = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut r) == 0 && r.rlim_cur < r.rlim_max {
            r.rlim_cur = r.rlim_max;
            if libc::setrlimit(libc::RLIMIT_NOFILE, &r) != 0 {
                tracing::info!("could not raise the open file limit");
            }
        }
    }
}

#[cfg(test)]
mod row_line_tests {
    use super::with_swarm;

    #[test]
    fn paused_rows_carry_the_swarm_counts() {
        assert_eq!(with_swarm("Paused", None), "Paused");
        assert_eq!(
            with_swarm("Paused", Some((14, 1052))),
            "Paused · 14 seeds · 1,052 peers"
        );
        assert_eq!(
            with_swarm("Waiting in queue", Some((1, 1))),
            "Waiting in queue · 1 seed · 1 peer"
        );
    }
}
