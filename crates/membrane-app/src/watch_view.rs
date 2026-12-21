//! The Watched folders page and its section in Settings › General: what the window is shown
//! of [`crate::watch`], its actions (`WatchData.*`), and adding what the folders find.

use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone};
use membrane_core::{AddRequest, Source, torrent_summary};
use serde_json::{Value, json};

use crate::{
    App, AppWindow, format, notify, open,
    watch::{
        self, Done, FolderState, MAX_FILE, Take,
        os::Event,
        store::{After, EntryState, Folder, WatchSettings},
    },
    with_app, with_app_later,
};

/// The Watched folders view in the window's `view` property.
pub const WATCH_VIEW: i32 = 5;

/// The watcher thread's events come back to the main thread here.
pub fn on_event(e: Event) {
    with_app_later(move |app, ui| {
        app.watch.on_event(e, &on_event);
        app.watch_tick(ui);
        app.push_watch(ui);
    });
}

fn args(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Null => Vec::new(),
        other => vec![other.clone()],
    }
}

fn arg_u32(a: &[Value], i: usize) -> u32 {
    a.get(i).and_then(Value::as_i64).unwrap_or(0).max(0) as u32
}

fn arg_key(a: &[Value], i: usize) -> u64 {
    a.get(i)
        .and_then(Value::as_str)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

fn on(ui: &AppWindow, name: &'static str, f: fn(&mut App, &AppWindow, Vec<Value>)) {
    ui.props().callbacks.register(name, move |v| {
        let a = args(&v);
        with_app(move |app, ui| f(app, ui, a));
        Ok(Value::Null)
    });
}

/// Picks a folder in the system's dialog, then runs `then` with it on the main thread.
fn pick_folder(
    app: &mut App,
    title: &'static str,
    start: PathBuf,
    then: fn(&mut App, &AppWindow, PathBuf),
) {
    if app.native_dialog_open {
        return;
    }
    app.native_dialog_open = true;
    std::thread::spawn(move || {
        let picked = rfd::FileDialog::new()
            .set_title(title)
            .set_directory(start)
            .pick_folder();
        with_app_later(move |app, ui| {
            app.native_dialog_open = false;
            if let Some(p) = picked {
                then(app, ui, p);
            }
        });
    });
}

thread_local! {
    /// The folder a dialog was opened for.
    static PICKING: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

pub fn wire(ui: &AppWindow) {
    on(ui, "WatchData.add-folder", |app, _, _| {
        let start = dirs_start(app);
        pick_folder(
            app,
            "Watch a folder for torrent files",
            start,
            |app, ui, p| {
                let paused = !app.settings.settings.downloads.start_now;
                let id = app.watch.add_folder(&p, paused, &on_event);
                ui.props().watch_data.folder.set(id as i32);
                app.watch_scan_all();
                app.push_watch(ui);
            },
        );
    });
    on(ui, "WatchData.remove", |app, ui, a| {
        app.watch.remove_folder(arg_u32(&a, 0), &on_event);
        ui.props().watch_data.folder.set(-1);
        app.push_watch(ui);
    });
    // set(fields): the folder's switches and choices.
    on(ui, "WatchData.set", |app, ui, a| {
        let Some(edit) = a.first() else { return };
        let id = edit.get("id").and_then(Value::as_u64).unwrap_or(0) as u32;
        let Some(mut f) = app.watch.folder(id).cloned() else {
            return;
        };
        let b = |k: &str, d: bool| edit.get(k).and_then(Value::as_bool).unwrap_or(d);
        f.on = b("on", f.on);
        f.subfolders = b("subfolders", f.subfolders);
        f.magnets = b("magnets", f.magnets);
        f.paused = b("paused", f.paused);
        if let Some(n) = edit.get("after").and_then(Value::as_u64) {
            f.after = match n {
                1 => After::Rename,
                2 => After::Recycle,
                _ => After::Leave,
            };
        }
        app.watch.set_folder(f, &on_event);
        app.watch_tick(ui);
        app.push_watch(ui);
    });
    on(ui, "WatchData.change-path", |app, _, a| {
        let id = arg_u32(&a, 0);
        let start = app
            .watch
            .folder(id)
            .map(|f| PathBuf::from(&f.path))
            .unwrap_or_else(|| dirs_start(app));
        PICKING.with(|c| c.set(id));
        pick_folder(app, "Watch this folder instead", start, |app, ui, p| {
            let id = PICKING.with(|c| c.get());
            if let Some(mut f) = app.watch.folder(id).cloned() {
                f.path = p.display().to_string();
                app.watch.set_folder(f, &on_event);
            }
            app.push_watch(ui);
        });
    });
    // save-to(id, path): a favourite, or "" for the default folder.
    on(ui, "WatchData.save-to", |app, ui, a| {
        let path = a.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        set_save_dir(app, arg_u32(&a, 0), (!path.is_empty()).then_some(path));
        app.push_watch(ui);
    });
    on(ui, "WatchData.save-browse", |app, _, a| {
        PICKING.with(|c| c.set(arg_u32(&a, 0)));
        let start = app.default_save_dir();
        pick_folder(
            app,
            "Save this folder's torrents to",
            start,
            |app, ui, p| {
                set_save_dir(
                    app,
                    PICKING.with(|c| c.get()),
                    Some(p.display().to_string()),
                );
                app.push_watch(ui);
            },
        );
    });
    on(ui, "WatchData.open-folder", |app, _, a| {
        if let Some(f) = app.watch.folder(arg_u32(&a, 0)) {
            open::open(Path::new(&f.path));
        }
    });
    // existing(id, take): "Add these" or "Leave them".
    on(ui, "WatchData.existing", |app, ui, a| {
        let take = a.get(1).and_then(Value::as_bool).unwrap_or(false);
        app.watch.existing(arg_u32(&a, 0), take);
        app.watch_tick(ui);
        app.push_watch(ui);
    });
    // retry(folder, key): Try again, or Add for held files.
    on(ui, "WatchData.retry", |app, ui, a| {
        app.watch.retry(arg_u32(&a, 0), arg_key(&a, 1));
        app.watch_tick(ui);
        app.push_watch(ui);
    });
    on(ui, "WatchData.show-in-list", |app, ui, a| {
        let hash = app
            .watch
            .logs
            .get(&arg_u32(&a, 0))
            .and_then(|l| l.iter().find(|e| e.key == arg_key(&a, 1)))
            .and_then(|e| e.hash.clone());
        ui.set_filter(0);
        ui.invoke_filter_changed(0);
        if let Some(h) = hash
            && let Some(r) = app
                .local()
                .all()
                .iter()
                .find(|r| r.info_hash.eq_ignore_ascii_case(&h))
        {
            let id = r.id;
            app.list.press(id, false, false);
        }
        ui.set_view(0);
        ui.invoke_view_changed(0);
        app.push_list(ui);
    });
    on(ui, "WatchData.settings-set", |app, ui, a| {
        if let Some(s) = a
            .first()
            .and_then(|v| serde_json::from_value::<WatchSettings>(v.clone()).ok())
        {
            app.watch.set_settings(s, &on_event);
        }
        app.watch_tick(ui);
        app.push_watch(ui);
    });
    on(ui, "WatchData.changed", |app, ui, _| app.push_watch(ui));
}

fn dirs_start(app: &App) -> PathBuf {
    app.default_save_dir()
}

fn set_save_dir(app: &mut App, id: u32, path: Option<String>) {
    if let Some(mut f) = app.watch.folder(id).cloned() {
        f.save_dir = path;
        app.watch.set_folder(f, &on_event);
    }
}

/// Reads the files on a short-lived thread: a network share may be slow.
fn read_files(takes: Vec<Take>) {
    let spawned = std::thread::Builder::new()
        .name("watched files".into())
        .spawn(move || {
            let read: Vec<(Take, Result<Vec<u8>, String>)> = takes
                .into_iter()
                .map(|t| {
                    let r = match std::fs::metadata(&t.path) {
                        Ok(m) if m.len() > MAX_FILE => Err("too big for a torrent file".to_owned()),
                        Ok(_) => std::fs::read(&t.path).map_err(|e| watch::short_error(&e)),
                        Err(e) => Err(watch::short_error(&e)),
                    };
                    (t, r)
                })
                .collect();
            with_app_later(move |app, ui| {
                app.watch_read(read);
                app.push_watch(ui);
            });
        });
    if let Err(e) = spawned {
        tracing::warn!("watched folders: no reader thread: {e}");
    }
}

impl App {
    /// The first look: start watching, and take what arrived while Membrane was closed.
    pub(crate) fn watch_start(&mut self) {
        if self.watch.cfg.folders.is_empty() {
            return;
        }
        self.watch.sync(&on_event);
        self.watch_scan_all();
    }

    pub(crate) fn watch_scan_all(&mut self) {
        let ids: Vec<u32> = self.watch.cfg.folders.iter().map(|f| f.id).collect();
        for id in ids {
            self.watch.scan(id);
        }
    }

    /// Every second while files wait or folders need looking at; nothing otherwise.
    pub(crate) fn watch_tick(&mut self, _ui: &AppWindow) {
        if !self.watch.busy() {
            return;
        }
        let takes = self.watch.tick(&on_event);
        if !takes.is_empty() {
            read_files(takes);
        }
    }

    /// The window switched views: problems seen on the page stop counting once it is left.
    pub(crate) fn watch_view_changed(&mut self, ui: &AppWindow, view: i32) {
        if self.watch_open && view != WATCH_VIEW {
            self.watch.ack();
        }
        self.watch_open = view == WATCH_VIEW;
        self.push_watch(ui);
    }

    fn watch_read(&mut self, read: Vec<(Take, Result<Vec<u8>, String>)>) {
        for (t, r) in read {
            let bytes = match r {
                Ok(b) => b,
                Err(why) => {
                    self.watch.read_failed(t, &why);
                    continue;
                }
            };
            let (src, hash, name, size) = if watch::is_magnet(&t.path) {
                let text = String::from_utf8_lossy(&bytes);
                let Some(link) = watch::magnet_in(&text) else {
                    self.watch.finish(
                        &t,
                        Done {
                            state: EntryState::NotTorrent,
                            note: "No magnet link in it".into(),
                            ..Default::default()
                        },
                    );
                    continue;
                };
                let src = Source::Link(link);
                let name = src.magnet_name().unwrap_or_else(|| stem(&t.path));
                let hash = src.magnet_hash();
                (src, hash, name, None)
            } else {
                let b = bytes::Bytes::from(bytes);
                let Ok(sum) = torrent_summary(&b) else {
                    self.watch.finish(
                        &t,
                        Done {
                            state: EntryState::NotTorrent,
                            note: "Not a torrent file".into(),
                            ..Default::default()
                        },
                    );
                    continue;
                };
                (
                    Source::Bytes(b),
                    Some(sum.info_hash),
                    sum.name,
                    Some(sum.total_bytes),
                )
            };
            let listed = hash.as_ref().is_some_and(|h| {
                self.local()
                    .all()
                    .iter()
                    .any(|r| r.info_hash.eq_ignore_ascii_case(h))
            });
            let after = self.watch.after_of(t.folder);
            if listed {
                let after = watch::afterwards(&t.path, after);
                self.watch.finish(
                    &t,
                    Done {
                        state: EntryState::Listed,
                        name,
                        size,
                        hash,
                        after,
                        ..Default::default()
                    },
                );
                continue;
            }
            let Some(f) = self.watch.folder(t.folder).cloned() else {
                continue;
            };
            let mut req = AddRequest::new(src);
            req.paused = f.paused;
            req.save_dir = f.save_dir.as_ref().map(PathBuf::from);
            let req = self.prepare(req);
            let notify_on = self.watch.cfg.settings.notify;
            // A magnet link is only done once peers send its metadata, which may take long:
            // it counts as added once it is in the list (as a placeholder row).
            let magnet = req.source.is_magnet();
            if magnet {
                let after = watch::afterwards(&t.path, after);
                if notify_on {
                    notify::send("Added from a watched folder", &name);
                }
                self.watch.finish(
                    &t,
                    Done {
                        state: EntryState::Added,
                        name: name.clone(),
                        size,
                        hash: hash.clone(),
                        after,
                        ..Default::default()
                    },
                );
            }
            self.engine().add_then(req, move |ok| {
                with_app_later(move |app, ui| {
                    if magnet && ok {
                        return;
                    }
                    if ok {
                        let after = watch::afterwards(&t.path, after);
                        if notify_on {
                            notify::send("Added from a watched folder", &name);
                        }
                        app.watch.finish(
                            &t,
                            Done {
                                state: EntryState::Added,
                                name,
                                size,
                                hash,
                                after,
                                ..Default::default()
                            },
                        );
                    } else {
                        app.watch.finish(
                            &t,
                            Done {
                                state: EntryState::Failed,
                                note: "Couldn't add it".into(),
                                name,
                                size,
                                hash,
                                ..Default::default()
                            },
                        );
                    }
                    app.push_watch(ui);
                })
            });
        }
    }

    /// Sends the window what it shows of watched folders.
    pub(crate) fn push_watch(&mut self, ui: &AppWindow) {
        let d = &ui.props().watch_data;
        let w = &self.watch;
        d.problems.set(w.problems(None) as i32);
        let every = w.cfg.settings.network_secs;
        let every_text = if every.is_multiple_of(60) {
            format!("{} min", every / 60)
        } else {
            format!("{every} s")
        };

        let folders: Vec<Value> = w
            .cfg
            .folders
            .iter()
            .map(|f| {
                let state = w.state(f);
                let sub = match state {
                    FolderState::Paused => "Paused".to_owned(),
                    FolderState::Missing => "Not found · waiting for it".to_owned(),
                    FolderState::Polled => format!("Network drive · every {every_text}"),
                    FolderState::Watching if f.subfolders => {
                        format!("With subfolders · {} added", f.added)
                    }
                    FolderState::Watching => format!("Watching · {} added", f.added),
                };
                json!({
                    "id": f.id,
                    "name": folder_name(Path::new(&f.path)),
                    "path": f.path,
                    "state": state_code(state),
                    "sub": sub,
                    "added": f.added,
                    "problems": w.problems(Some(f.id)),
                })
            })
            .collect();
        d.folders.set(Value::Array(folders));

        let mut all: Vec<(u32, &watch::store::Entry)> = w
            .cfg
            .folders
            .iter()
            .flat_map(|f| {
                w.logs
                    .get(&f.id)
                    .into_iter()
                    .flatten()
                    .map(move |e| (f.id, e))
            })
            .collect();
        all.sort_by_key(|(_, e)| std::cmp::Reverse(e.at));
        let seen: Vec<Value> = all
            .into_iter()
            .map(|(folder, e)| {
                let (day, time) = when(e.at);
                let (state, tag) = match e.state {
                    EntryState::Added => (0, "Added".to_owned()),
                    EntryState::Listed => (1, "Already in the list".to_owned()),
                    EntryState::NotTorrent => (
                        2,
                        if e.note.is_empty() {
                            "Not a torrent file".to_owned()
                        } else {
                            e.note.clone()
                        },
                    ),
                    EntryState::Waiting => (3, "Waiting · still being written".to_owned()),
                    EntryState::Failed => (
                        4,
                        if e.note.is_empty() {
                            "Couldn't add it".to_owned()
                        } else {
                            e.note.clone()
                        },
                    ),
                    EntryState::Held => (5, format!("Held · {}", e.note)),
                };
                json!({
                    "folder": folder,
                    "key": e.key.to_string(),
                    "file": e.file,
                    "name": e.name,
                    "magnet": e.magnet,
                    "size": e.size.map(format::size).unwrap_or_default(),
                    "day": day,
                    "time": time,
                    "state": state,
                    "tag": tag,
                    "after": e.after,
                })
            })
            .collect();
        d.seen.set(Value::Array(seen));

        let pick = d.folder.get();
        let editing = w.cfg.folders.iter().find(|f| f.id as i32 == pick);
        if pick != -1 && editing.is_none() {
            d.folder.set(-1);
        }
        d.editor.set(match editing {
            Some(f) => self.editor(f),
            None => Value::Null,
        });

        let polled = w.polled_count();
        let status = if !w.cfg.settings.on {
            "Watching is off in Settings › General.".to_owned()
        } else if w.cfg.folders.iter().all(|f| !f.on) {
            "Every folder is paused: nothing runs.".to_owned()
        } else if polled == 0 && w.missing_count() > 0 {
            "Listening for new files. A missing folder is looked for every 30 s.".to_owned()
        } else if polled == 0 {
            "Listening for new files; nothing is looked at on a timer.".to_owned()
        } else if polled == 1 {
            format!(
                "Listening for new files. Only the network drive is looked at, every {every_text}."
            )
        } else {
            format!(
                "Listening for new files. Only the {polled} network drives are looked at, every {every_text}."
            )
        };
        d.status.set(json!(status));
        let watching = w
            .cfg
            .folders
            .iter()
            .filter(|f| matches!(w.state(f), FolderState::Watching | FolderState::Polled))
            .count();
        d.summary.set(json!(format!(
            "Watching {watching} of {} folders",
            w.cfg.folders.len()
        )));

        let mut s = serde_json::to_value(&w.cfg.settings).unwrap_or_default();
        if let Some(o) = s.as_object_mut() {
            o.insert("folders".into(), json!(w.cfg.folders.len()));
        }
        d.settings.set(s);
    }

    fn editor(&self, f: &Folder) -> Value {
        let w = &self.watch;
        let state = w.state(f);
        let folder = f
            .save_dir
            .clone()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.default_save_dir());
        let favs: Vec<Value> = self
            .favorites
            .list
            .iter()
            .map(|p| json!({ "label": folder_name(p), "path": p.display().to_string() }))
            .collect();
        let made = Local
            .timestamp_opt(f.created, 0)
            .single()
            .map(|d| format::day(d.date_naive()))
            .unwrap_or_default();
        let since = if f.added == 0 {
            format!("Watched since {made} · nothing added yet")
        } else {
            format!("{} added since {made}", f.added)
        };
        let every = w.cfg.settings.network_secs;
        let how = match state {
            FolderState::Paused if !w.cfg.settings.on => {
                "watching is off in Settings › General".to_owned()
            }
            FolderState::Paused => "paused".to_owned(),
            FolderState::Missing => "waiting for the folder".to_owned(),
            FolderState::Polled if every.is_multiple_of(60) => {
                format!("network drive: looked at every {} min", every / 60)
            }
            FolderState::Polled => format!("network drive: looked at every {every} s"),
            FolderState::Watching if cfg!(windows) => {
                "told by Windows the moment a file lands".to_owned()
            }
            FolderState::Watching => "told by the system the moment a file lands".to_owned(),
        };
        json!({
            "id": f.id,
            "name": folder_name(Path::new(&f.path)),
            "path": f.path,
            "on": f.on,
            "state": state_code(state),
            "since": since,
            "subfolders": f.subfolders,
            "magnets": f.magnets,
            "folderLabel": if f.save_dir.is_none() { "Default folder".to_owned() } else { folder_name(&folder) },
            "folderPath": folder.display().to_string(),
            "folderFav": f.save_dir.is_some() && self.favorites.contains(&folder),
            "folderDefault": f.save_dir.is_none(),
            "favorites": favs,
            "paused": f.paused,
            "after": match f.after { After::Leave => 0, After::Rename => 1, After::Recycle => 2 },
            "existing": f.existing.len(),
            "how": how,
            "held": w.held.get(&f.id).map(Vec::len).unwrap_or(0),
        })
    }
}

fn state_code(s: FolderState) -> i32 {
    match s {
        FolderState::Watching => 0,
        FolderState::Paused => 1,
        FolderState::Missing => 2,
        FolderState::Polled => 3,
    }
}

fn stem(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn folder_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

/// "Today", "Yesterday" or "Dec 19", and the time.
fn when(t: i64) -> (String, String) {
    let Some(d) = Local.timestamp_opt(t, 0).single() else {
        return (String::new(), String::new());
    };
    let today = Local::now().date_naive();
    let day = d.date_naive();
    let label = if day == today {
        "Today".to_owned()
    } else if today.pred_opt() == Some(day) {
        "Yesterday".to_owned()
    } else {
        format::day(day)
    };
    (label, d.format("%H:%M").to_string())
}
