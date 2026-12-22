//! The updater's state, drawn by UpdateCard.svelte and menus/UpdateDialogs.svelte: checks once
//! a day, downloads (Windows), offers the update, installs it and starts Membrane again. The
//! network and install parts are in update.rs.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use crate::view::{ModelRc, SharedString, VecModel};

use crate::{
    App, AppWindow, UpdateData, after,
    settings::UpdateWhen,
    update::{self, Kind, Manifest, Memo, VERSION},
    with_app, with_app_later,
};

/// How often the daily check looks whether a day has passed.
const TICK: Duration = Duration::from_secs(3600);
const DAY: i64 = 24 * 3600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle = 0,
    Available = 1,
    Downloading = 2,
    Ready = 3,
    Installing = 4,
    Updated = 5,
    Failed = 6,
}

/// What `main` does once the window is gone and the engine has saved everything.
pub enum OnExit {
    Nothing,
    /// Run the Windows installer, with this SHA-256.
    Install {
        path: PathBuf,
        sha256: String,
        /// It opens Membrane again.
        relaunch: bool,
    },
    /// apt has put the new version in place: start it.
    Relaunch,
}

pub struct Updater {
    kind: Kind,
    state: Option<PathBuf>,
    memo: Memo,
    phase: Phase,
    manifest: Option<Manifest>,
    /// The downloaded installer and its SHA-256 from the manifest.
    installer: Option<(PathBuf, String)>,
    problem: String,
    checking: bool,
    /// The last check was asked for in Settings: say "up to date" or the error.
    manual: bool,
    check_error: String,
    /// Later was pressed: install when Membrane quits.
    on_quit: bool,
    exit: Option<OnExit>,
    progress: Arc<AtomicU32>,
    apt_busy: bool,
    _timer: Option<crate::view::Timer>,
    progress_timer: Option<crate::view::Timer>,
}

impl Updater {
    pub fn new(state: Option<PathBuf>) -> Self {
        Self {
            kind: update::kind(),
            memo: Memo::load(state.as_deref()),
            state,
            phase: Phase::Idle,
            manifest: None,
            installer: None,
            problem: String::new(),
            checking: false,
            manual: false,
            check_error: String::new(),
            on_quit: false,
            exit: None,
            progress: Arc::new(AtomicU32::new(0)),
            apt_busy: false,
            _timer: None,
            progress_timer: None,
        }
    }

    fn dir(&self) -> PathBuf {
        match &self.state {
            Some(s) => s.join("updates"),
            None => std::env::temp_dir().join("membrane-updates"),
        }
    }

    /// At start: say "Updated to …" once after an update, clear old downloads, and check
    /// soon (once the torrents are up) and then once a day.
    pub fn start(app: &mut App, ui: &AppWindow) {
        let u = &mut app.updater;
        if !u.memo.seen.is_empty() && update::is_newer(VERSION, &u.memo.seen) {
            u.phase = Phase::Updated;
        }
        if u.memo.seen != VERSION {
            u.memo.seen = VERSION.into();
            u.memo.save(u.state.as_deref());
        }
        let dir = u.dir();
        std::thread::spawn(move || update::clean(&dir, None));
        let timer = crate::view::Timer::default();
        timer.start(crate::view::TimerMode::Repeated, TICK, || {
            with_app(|app, ui| app.updater.maybe_check(ui, false))
        });
        u._timer = Some(timer);
        let n = app_torrents(app);
        app.updater.push(n, ui);
        after(Duration::from_secs(20), |app, ui| {
            app.updater.maybe_check(ui, false)
        });
    }

    fn maybe_check(&mut self, ui: &AppWindow, force: bool) {
        let check_on = ui.global::<UpdateData>().get_check_on();
        if self.checking || matches!(self.phase, Phase::Downloading | Phase::Installing) {
            return;
        }
        let due = chrono::Utc::now().timestamp() - self.memo.last_check >= DAY;
        if !force && (!check_on || !due) {
            return;
        }
        self.checking = true;
        self.manual = force;
        self.check_error.clear();
        self.push_status(ui);
        std::thread::spawn(|| {
            let got = update::fetch();
            with_app_later(move |app, ui| {
                let n = app_torrents(app);
                app.updater.checked(n, ui, got)
            });
        });
    }

    fn checked(&mut self, torrents: usize, ui: &AppWindow, got: anyhow::Result<Manifest>) {
        self.checking = false;
        match got {
            Ok(m) => {
                self.memo.last_check = chrono::Utc::now().timestamp();
                self.memo.save(self.state.as_deref());
                let newer = update::is_newer(&m.version, VERSION);
                let skipped = !self.manual && self.memo.skipped == m.version;
                let same = self
                    .manifest
                    .as_ref()
                    .is_some_and(|old| old.version == m.version);
                if newer
                    && !skipped
                    && !(same && self.phase != Phase::Idle && self.phase != Phase::Updated)
                {
                    tracing::info!("update: {} is out", m.version);
                    self.manifest = Some(m);
                    self.phase = Phase::Available;
                    self.installer = None;
                    ui.global::<UpdateData>().set_card_hidden(false);
                    let when = when_of(ui);
                    if self.kind == Kind::Windows && when != UpdateWhen::Tell {
                        self.download(ui, false);
                    }
                }
            }
            Err(e) => {
                tracing::info!("update check: {e:#}");
                if self.manual {
                    self.check_error = "Couldn't reach GitHub. Try again later.".into();
                }
            }
        }
        self.push(torrents, ui);
    }

    fn download(&mut self, ui: &AppWindow, then_install: bool) {
        let Some(m) = &self.manifest else { return };
        let asset = m.windows.clone();
        let dir = self.dir();
        self.phase = Phase::Downloading;
        self.progress.store(0, Ordering::Relaxed);
        let progress = self.progress.clone();
        std::thread::spawn(move || {
            let got = update::download(&asset, &dir, |done, total| {
                progress.store(
                    ((done as f64 / total.max(1) as f64) * 1000.0) as u32,
                    Ordering::Relaxed,
                )
            });
            if let Ok(path) = &got {
                update::clean(&dir, Some(path));
            }
            with_app_later(move |app, ui| {
                let n = app_torrents(app);
                app.updater
                    .downloaded(n, ui, got.map(|path| (path, asset.sha256)), then_install)
            });
        });
        // Show the progress while it runs.
        let timer = crate::view::Timer::default();
        timer.start(
            crate::view::TimerMode::Repeated,
            Duration::from_millis(250),
            || {
                with_app(|app, ui| {
                    if app.updater.phase == Phase::Downloading {
                        let p = app.updater.progress.load(Ordering::Relaxed) as f32 / 1000.0;
                        let d = ui.global::<UpdateData>();
                        d.set_progress(p);
                        d.set_card_text(format!("Downloading… {:.0}%", p * 100.0));
                    }
                })
            },
        );
        self.progress_timer = Some(timer);
        self.push(0, ui);
    }

    fn downloaded(
        &mut self,
        torrents: usize,
        ui: &AppWindow,
        got: anyhow::Result<(PathBuf, String)>,
        then_install: bool,
    ) {
        self.progress_timer = None;
        match got {
            Ok(installer) => {
                self.installer = Some(installer);
                self.phase = Phase::Ready;
                self.push(torrents, ui);
                if then_install {
                    with_app(|app, ui| app.updater.go(ui));
                }
            }
            Err(e) => {
                tracing::warn!("update download: {e:#}");
                self.fail(format!(
                    "The download didn't finish ({e}). Try again later."
                ));
                self.push(torrents, ui);
            }
        }
    }

    fn fail(&mut self, problem: String) {
        self.phase = Phase::Failed;
        self.problem = problem;
    }

    /// The card's or the dialog's main button.
    fn go(&mut self, ui: &AppWindow) {
        let d = ui.global::<UpdateData>();
        if self.kind == Kind::Manual {
            self.open_page();
            return;
        }
        match (self.kind, self.phase) {
            (Kind::Windows, Phase::Ready) => {
                let Some((path, sha256)) = self.installer.clone() else {
                    return;
                };
                d.set_dialog_open(false);
                self.phase = Phase::Installing;
                self.exit = Some(OnExit::Install {
                    path,
                    sha256,
                    relaunch: true,
                });
                self.push(0, ui);
                // "Saved your torrents" while the engine saves on the way out.
                after(Duration::from_millis(700), |app, ui| {
                    app.updater.step(ui, 1);
                    after(Duration::from_millis(500), |app, ui| app.quit(ui));
                });
            }
            (Kind::Windows, Phase::Available | Phase::Failed) => {
                d.set_dialog_open(false);
                self.download(ui, true);
            }
            (Kind::Apt, Phase::Available | Phase::Failed | Phase::Ready) => {
                d.set_dialog_open(false);
                self.phase = Phase::Installing;
                self.push(0, ui);
                std::thread::spawn(|| {
                    let got = update::apt_upgrade();
                    with_app_later(move |app, ui| app.updater.apt_done(ui, got));
                });
            }
            _ => {}
        }
    }

    fn apt_done(&mut self, ui: &AppWindow, got: Result<(), String>) {
        match got {
            Ok(()) => {
                self.step(ui, 2);
                self.exit = Some(OnExit::Relaunch);
                after(Duration::from_millis(600), |app, ui| app.quit(ui));
            }
            Err(problem) => {
                self.fail(problem);
                self.push(0, ui);
            }
        }
    }

    fn step(&self, ui: &AppWindow, step: i32) {
        ui.global::<UpdateData>().set_step(step);
    }

    fn later(&mut self, ui: &AppWindow) {
        ui.global::<UpdateData>().set_dialog_open(false);
        if self.kind == Kind::Windows {
            self.on_quit = true;
        } else {
            ui.global::<UpdateData>().set_card_hidden(true);
        }
        self.push(0, ui);
    }

    fn skip(&mut self, ui: &AppWindow) {
        if let Some(m) = &self.manifest {
            self.memo.skipped = m.version.clone();
            self.memo.save(self.state.as_deref());
        }
        self.phase = Phase::Idle;
        self.on_quit = false;
        ui.global::<UpdateData>().set_dialog_open(false);
        self.push(0, ui);
    }

    fn open_page(&self) {
        let page = match &self.manifest {
            Some(m) if self.phase != Phase::Updated => m.page.clone(),
            _ if self.phase == Phase::Updated => update::own_page(),
            _ => "https://github.com/Nukvah/membrane/releases".into(),
        };
        crate::open::url(&page);
    }

    fn set_apt_source(&mut self, ui: &AppWindow, on: bool) {
        self.apt_busy = true;
        self.push_status(ui);
        std::thread::spawn(move || {
            let got = update::set_apt_source(on);
            with_app_later(move |app, ui| {
                let u = &mut app.updater;
                u.apt_busy = false;
                if let Err(p) = got {
                    u.check_error = p;
                }
                u.kind = update::kind();
                u.push(0, ui);
            });
        });
    }

    /// Start Membrane again once it has quit (a setting that needs a restart).
    pub fn relaunch_on_quit(&mut self) {
        self.exit = Some(OnExit::Relaunch);
    }

    /// Called by `main` after the event loop: what to do on the way out.
    pub fn on_exit(&mut self, when: UpdateWhen) -> OnExit {
        if let Some(e) = self.exit.take() {
            return e;
        }
        if self.phase == Phase::Ready
            && (self.on_quit || when == UpdateWhen::Quit)
            && let Some((path, sha256)) = self.installer.clone()
        {
            return OnExit::Install {
                path,
                sha256,
                relaunch: false,
            };
        }
        OnExit::Nothing
    }

    fn push_status(&self, ui: &AppWindow) {
        let d = ui.global::<UpdateData>();
        d.set_checking(self.checking);
        d.set_apt_busy(self.apt_busy);
        let version = self
            .manifest
            .as_ref()
            .map(|m| m.version.as_str())
            .unwrap_or("");
        let (title, text) = match self.phase {
            Phase::Available | Phase::Downloading | Phase::Ready | Phase::Failed
                if !version.is_empty() =>
            {
                let title = if self.kind == Kind::Manual {
                    format!("Membrane {version} is out")
                } else {
                    format!("Membrane {version} is ready")
                };
                let text = match (self.phase, self.kind) {
                    (Phase::Failed, _) => self.problem.clone(),
                    (Phase::Downloading, _) => format!("You have {VERSION} · downloading"),
                    (Phase::Ready, _) => format!("You have {VERSION} · downloaded and checked"),
                    (_, Kind::Apt) => {
                        format!("You have {VERSION} · from Membrane's package source")
                    }
                    _ => format!("You have {VERSION}"),
                };
                (title, text)
            }
            _ if self.checking => ("Checking for updates…".into(), format!("Version {VERSION}")),
            _ if !self.check_error.is_empty() => (
                "Couldn't check for updates".into(),
                self.check_error.clone(),
            ),
            _ if self.memo.last_check > 0 => (
                "Membrane is up to date".into(),
                format!(
                    "Version {VERSION} · checked {}",
                    when_text(self.memo.last_check)
                ),
            ),
            _ => (format!("Version {VERSION}"), "Not checked yet".into()),
        };
        d.set_status_title(title);
        d.set_status_text(text);
    }

    /// Everything to the UI.
    fn push(&self, torrents: usize, ui: &AppWindow) {
        let d = ui.global::<UpdateData>();
        d.set_phase(self.phase as i32);
        d.set_kind(match self.kind {
            Kind::Windows => 0,
            Kind::Apt => 1,
            Kind::Manual => 2,
        });
        d.set_apt_source(match update::apt_source() {
            None => -1,
            Some(false) => 0,
            Some(true) => 1,
        });
        let m = self.manifest.as_ref();
        let version = m
            .map(|m| m.version.clone())
            .unwrap_or_else(|| VERSION.into());
        d.set_version(version.clone());
        // The sidebar card (UpdateCard.svelte): a short title, then the version or a line.
        let (title, text, button) = match (self.phase, self.kind) {
            (Phase::Updated, _) => (
                format!("Updated to {VERSION}"),
                match torrents {
                    0 => String::new(),
                    1 => "Your torrent picked up where it left off.".into(),
                    n => format!("All {n} torrents picked up where they left off."),
                },
                String::new(),
            ),
            (Phase::Failed, _) => (
                "Update didn't finish".into(),
                self.problem.clone(),
                "Try again".into(),
            ),
            (_, Kind::Manual) => (
                "New version out".into(),
                format!("Membrane {version}"),
                "Download".into(),
            ),
            (Phase::Downloading, _) => (
                "Downloading".into(),
                format!("Membrane {version}"),
                String::new(),
            ),
            (Phase::Ready, _) if self.on_quit => (
                "Update ready".into(),
                format!("Membrane {version} · installs when you quit"),
                "Restart to update".into(),
            ),
            (Phase::Ready, _) => (
                "Update ready".into(),
                format!("Membrane {version}"),
                "Restart to update".into(),
            ),
            (_, Kind::Apt) => (
                "Update ready".into(),
                format!("Membrane {version} · asks for your password"),
                "Update now".into(),
            ),
            _ => (
                "New version out".into(),
                format!("Membrane {version}"),
                "Update now".into(),
            ),
        };
        d.set_card_title(title);
        d.set_card_text(text);
        d.set_card_button(button);

        if let Some(m) = m {
            let date = chrono::NaiveDate::parse_from_str(&m.date, "%Y-%m-%d")
                .map(|d| format!(" · released {}", d.format("%-d %B")))
                .unwrap_or_default();
            d.set_dialog_sub(format!("You have {VERSION}{date}"));
            let notes: Vec<SharedString> = m.notes.iter().map(|n| n.as_str().into()).collect();
            d.set_notes(ModelRc::new(VecModel::from(notes)));
            let size = crate::format::size(m.windows.size);
            let (size, trust, how, later, go) = match self.kind {
                Kind::Windows => (
                    if self.phase == Phase::Ready {
                        format!("{size}, already downloaded")
                    } else {
                        size
                    },
                    if self.phase == Phase::Ready {
                        "Signature checked"
                    } else {
                        "Signed by Membrane"
                    },
                    "Membrane closes, installs the update and opens again by itself, usually in under 10 seconds. \
                     Downloads pause for that moment and resume. Later installs it quietly the next time you quit.",
                    "Later",
                    if self.phase == Phase::Ready {
                        "Restart to update"
                    } else {
                        "Update now"
                    },
                ),
                Kind::Apt => (
                    crate::format::size(m.deb.size),
                    "From Membrane's signed package source",
                    "Debian asks for your password once, then installs the package the normal way. Membrane reopens \
                     by itself and your torrents carry on. The same update also shows in Software updates.",
                    "Later",
                    "Update now",
                ),
                Kind::Manual => (String::new(), "", "", "Later", "Open download page"),
            };
            d.set_size_text(size);
            d.set_trust_text(trust.into());
            d.set_how_text(how.into());
            d.set_later_text(later.into());
            d.set_go_text(go.into());
        }
        // Just updated: What's new is about the version running now, from its own notes.
        if self.phase == Phase::Updated {
            d.set_version(VERSION.into());
            d.set_dialog_sub("Updated just now".into());
            let notes: Vec<SharedString> = update::own_notes()
                .iter()
                .map(|n| n.as_str().into())
                .collect();
            d.set_notes(ModelRc::new(VecModel::from(notes)));
        }
        let steps: Vec<SharedString> = match self.kind {
            Kind::Apt => vec![
                "Waiting for your password".into(),
                "Installing the new version".into(),
                "Opening again".into(),
            ],
            _ => vec![
                "Saving your torrents and their progress".into(),
                "Closing Membrane to install".into(),
                "Opening again".into(),
            ],
        };
        d.set_steps(ModelRc::new(VecModel::from(steps)));
        if self.phase != Phase::Installing {
            d.set_step(0);
        }
        self.push_status(ui);
    }
}

fn when_of(ui: &AppWindow) -> UpdateWhen {
    match ui.global::<UpdateData>().get_when() {
        1 => UpdateWhen::Quit,
        2 => UpdateWhen::Tell,
        _ => UpdateWhen::Ask,
    }
}

/// "today at 14:02", "yesterday at 9:15", "3 December".
fn when_text(unix: i64) -> String {
    use chrono::TimeZone;
    let Some(t) = chrono::Local.timestamp_opt(unix, 0).single() else {
        return String::new();
    };
    let today = chrono::Local::now().date_naive();
    let day = t.date_naive();
    if day == today {
        format!("today at {}", t.format("%-H:%M"))
    } else if today.pred_opt() == Some(day) {
        format!("yesterday at {}", t.format("%-H:%M"))
    } else {
        t.format("%-d %B").to_string()
    }
}

fn app_torrents(app: &App) -> usize {
    app.engine.as_ref().map_or(0, |e| e.snapshot().len())
}

/// Settings into the UI.
pub fn push_settings(app: &App, ui: &AppWindow) {
    let d = ui.global::<UpdateData>();
    let s = &app.settings.settings.updates;
    d.set_check_on(s.check);
    d.set_when(match s.when {
        UpdateWhen::Ask => 0,
        UpdateWhen::Quit => 1,
        UpdateWhen::Tell => 2,
    });
}

pub fn wire(ui: &AppWindow) {
    let d = ui.global::<UpdateData>();
    d.on_go(|| with_app(|app, ui| app.updater.go(ui)));
    d.on_later(|| with_app(|app, ui| app.updater.later(ui)));
    d.on_skip(|| with_app(|app, ui| app.updater.skip(ui)));
    d.on_check_now(|| with_app(|app, ui| app.updater.maybe_check(ui, true)));
    d.on_open_page(|| with_app(|app, _| app.updater.open_page()));
    d.on_dismiss(|| {
        with_app(|app, ui| {
            ui.global::<UpdateData>().set_card_hidden(true);
            if app.updater.phase == Phase::Updated {
                app.updater.phase = Phase::Idle;
                app.updater.push(0, ui);
            }
        })
    });
    d.on_set_apt_source(|on| with_app(move |app, ui| app.updater.set_apt_source(ui, on)));
    d.on_settings_changed(|| {
        with_app(|app, ui| {
            let d = ui.global::<UpdateData>();
            let s = &mut app.settings.settings.updates;
            s.check = d.get_check_on();
            s.when = when_of(ui);
            let when = s.when;
            app.settings.save();
            // "Download, then ask" or "Install when I quit" picked while only told: fetch it now.
            let u = &mut app.updater;
            if u.kind == Kind::Windows && u.phase == Phase::Available && when != UpdateWhen::Tell {
                u.download(ui, false);
            }
            u.push_status(ui);
        })
    });
}
