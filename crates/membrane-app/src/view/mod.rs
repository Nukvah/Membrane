//! The window: a Tauri web view that shows the view model kept here.
//!
//! The app reads and writes properties (`ui.set_notice(…)`, `ui.global::<SettingsData>()…`)
//! and sets up actions (`ui.on_pause_selected(…)`). After every action and
//! timer, [`flush`] sends the window only the properties that changed (`view` event); a window
//! that opens asks for all of them (`view_all`). Everything here runs on the main thread.
//!
//! Closing the window to the tray destroys it, so the web view's processes end and their
//! memory is given back; showing it again makes a new one.

pub mod model;
mod props;
pub mod timer;

use std::{cell::RefCell, collections::BTreeMap, rc::Rc, sync::OnceLock, time::Instant};

use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

pub use model::{
    Color, Image, Model, ModelRc, PropSet, SharedPixelBuffer, SharedString, StyledText, VecModel,
};
pub use props::*;
pub use timer::{Timer, TimerMode};

/// The label of the main window.
pub const MAIN: &str = "main";

/// The label of the Add torrent window, a floating window of its own (add.html). It is open
/// while `add-open` is set: [`flush`] opens and closes it.
pub const ADD: &str = "add";

/// The Add torrent window's first size (logical pixels), and the smallest it can be.
const ADD_SIZE: (f64, f64) = (760.0, 640.0);
const ADD_MIN: (f64, f64) = (640.0, 520.0);

/// WebView2's switches (Windows only; ignored elsewhere). Rasterizing on the GPU gives the
/// thin curves of the icons only a few shades of edge, so circles look stair-stepped; drawn on
/// the CPU they get smooth anti-aliasing. The rest is Tauri's default, which setting the
/// switches replaces. Both windows share one WebView2 environment, so they must match.
const BROWSER_ARGS: &str =
    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --disable-gpu-rasterization";

static HANDLE: OnceLock<AppHandle> = OnceLock::new();

/// The Tauri app, once it is running.
pub fn handle() -> Option<&'static AppHandle> {
    HANDLE.get()
}

pub(crate) fn set_handle(h: AppHandle) {
    let _ = HANDLE.set(h);
}

struct Inner {
    props: props::Props,
    /// What the window was last sent, per property.
    sent: RefCell<BTreeMap<String, serde_json::Value>>,
    on_close: RefCell<Option<Rc<dyn Fn()>>>,
    size: RefCell<(f64, f64)>,
    maximized: RefCell<bool>,
    /// Where the window was when it was last closed (physical pixels), so it reopens there.
    /// Not kept between runs: a new run lets the system place it.
    position: RefCell<Option<(i32, i32)>>,
    /// Light or dark for the frame and shadow; None follows the system.
    theme: RefCell<Option<tauri::Theme>>,
    /// The Add torrent window's size as last closed, so it opens at that size again.
    add_size: RefCell<(f64, f64)>,
    /// The Add torrent window is being made or closed (it happens after the current action).
    add_pending: RefCell<bool>,
}

/// The window as the app sees it. Cheap to clone.
#[derive(Clone)]
pub struct View(Rc<Inner>);

/// A handle that doesn't keep the view alive.
#[derive(Clone)]
pub struct Weak(std::rc::Weak<Inner>);

impl Weak {
    pub fn upgrade(&self) -> Option<View> {
        self.0.upgrade().map(View)
    }
}

impl View {
    pub fn new() -> anyhow::Result<Self> {
        Ok(Self(Rc::new(Inner {
            props: Default::default(),
            sent: Default::default(),
            on_close: Default::default(),
            size: RefCell::new((1280.0, 800.0)),
            maximized: RefCell::new(false),
            position: RefCell::new(None),
            theme: RefCell::new(None),
            add_size: RefCell::new(ADD_SIZE),
            add_pending: RefCell::new(false),
        })))
    }

    pub(crate) fn props(&self) -> &props::Props {
        &self.0.props
    }

    pub fn as_weak(&self) -> Weak {
        Weak(Rc::downgrade(&self.0))
    }

    pub fn global<'a, T: model::Global<'a>>(&'a self) -> T {
        T::get(self)
    }

    fn window(&self) -> Option<WebviewWindow> {
        handle()?.get_webview_window(MAIN)
    }

    fn add_window(&self) -> Option<WebviewWindow> {
        handle()?.get_webview_window(ADD)
    }

    /// Opens or closes the Add torrent window to match `add-open`. Windows are made after
    /// the action that asked for them: making one inside a command hangs on Windows (WebView2
    /// waits for the message loop the command is holding). `run_on_main_thread` called on the
    /// main thread runs the closure there and then, so it is called from another thread, which
    /// queues it for the event loop's next turn.
    fn sync_add_window(&self) {
        let want = self.0.props.root.add_open.get();
        let open = self.add_window().is_some();
        if want == open || *self.0.add_pending.borrow() {
            return;
        }
        let Some(h) = handle() else { return };
        *self.0.add_pending.borrow_mut() = true;
        std::thread::spawn(move || {
            h.run_on_main_thread(move || {
                let Some(view) = current() else { return };
                *view.0.add_pending.borrow_mut() = false;
                let want = view.0.props.root.add_open.get();
                match (want, view.add_window()) {
                    (true, None) => {
                        if let Err(e) = view.make_add_window() {
                            tracing::warn!("add window: {e}");
                        }
                    }
                    (false, Some(w)) => {
                        view.remember_add_size(&w);
                        let _ = w.destroy();
                        // Back to the list, if the main window is up.
                        if let Some(m) = view.window()
                            && m.is_visible().unwrap_or(false)
                        {
                            let _ = m.set_focus();
                        }
                    }
                    _ => {}
                }
            })
        });
    }

    fn make_add_window(&self) -> anyhow::Result<()> {
        let Some(h) = handle() else {
            anyhow::bail!("the app isn't running yet")
        };
        let (width, height) = *self.0.add_size.borrow();
        let mut b = WebviewWindowBuilder::new(h, ADD, WebviewUrl::App("add.html".into()))
            .title("Add torrent")
            .inner_size(width, height)
            .min_inner_size(ADD_MIN.0, ADD_MIN.1)
            .decorations(false)
            .theme(*self.0.theme.borrow())
            .additional_browser_args(BROWSER_ARGS)
            .visible(false);
        let main = self
            .window()
            .filter(|m| m.is_visible().unwrap_or(false) && !m.is_minimized().unwrap_or(false));
        if main.is_none() {
            b = b.center();
        }
        let w = b.build()?;
        // Centred on the main window when it is up.
        if let Some(m) = main
            && let (Ok(p), Ok(s), Ok(scale)) =
                (m.outer_position(), m.outer_size(), m.scale_factor())
        {
            let (aw, ah) = ((width * scale) as i32, (height * scale) as i32);
            let x = p.x + (s.width as i32 - aw) / 2;
            let y = p.y + (s.height as i32 - ah) / 2;
            let _ = w.set_position(PhysicalPosition::new(x.max(p.x), y.max(p.y)));
        }
        if let Some(z) = w.scale_factor().ok().and_then(crate::scale::zoom) {
            let _ = w.set_zoom(z);
        }
        Ok(())
    }

    /// Puts the Add torrent window back in front of the main one, which was just shown. Both
    /// can be opened by the same magnet link, and whichever page loads last comes out on top;
    /// one left open earlier is where the next link goes. Not shown yet: it comes by itself.
    fn raise_add_window(&self) {
        if let Some(w) = self.add_window()
            && w.is_visible().unwrap_or(false)
        {
            let _ = w.unminimize();
            let _ = w.set_focus();
        }
    }

    fn remember_add_size(&self, w: &WebviewWindow) {
        if let (Ok(size), Ok(scale)) = (w.inner_size(), w.scale_factor()) {
            let l = size.to_logical::<f64>(scale);
            if l.width >= ADD_MIN.0 && l.height >= ADD_MIN.1 {
                *self.0.add_size.borrow_mut() = (l.width, l.height);
            }
        }
    }

    /// The Add torrent window's size, for `window_state`.
    pub fn add_geometry(&self) -> (f64, f64) {
        if let Some(w) = self.add_window() {
            self.remember_add_size(&w);
        }
        *self.0.add_size.borrow()
    }

    pub fn set_add_geometry(&self, size: (f64, f64)) {
        if size.0 >= ADD_MIN.0 && size.1 >= ADD_MIN.1 {
            *self.0.add_size.borrow_mut() = size;
        }
    }

    /// Opens the window (a new one if it was closed), or brings it forward.
    pub fn show(&self) -> anyhow::Result<()> {
        if let Some(w) = self.window() {
            let _ = w.unminimize();
            w.show()?;
            w.set_focus()?;
            self.raise_add_window();
            return Ok(());
        }
        let Some(h) = handle() else {
            anyhow::bail!("the app isn't running yet")
        };
        let started = Instant::now();
        // Everything goes to the new window on its first `view_all`.
        self.0.sent.borrow_mut().clear();
        let (width, height) = *self.0.size.borrow();
        let w = WebviewWindowBuilder::new(h, MAIN, WebviewUrl::App("index.html".into()))
            .title("Membrane")
            .inner_size(width, height)
            .min_inner_size(1180.0, 640.0)
            .decorations(false)
            .maximized(*self.0.maximized.borrow())
            .theme(*self.0.theme.borrow())
            .additional_browser_args(BROWSER_ARGS)
            .visible(false)
            .build()?;
        if !*self.0.maximized.borrow()
            && let Some((x, y)) = *self.0.position.borrow()
            && on_a_monitor(&w, x, y)
        {
            let _ = w.set_position(PhysicalPosition::new(x, y));
        }
        if let Some(z) = w.scale_factor().ok().and_then(crate::scale::zoom) {
            let _ = w.set_zoom(z);
        }
        tracing::info!("window made in {} ms", started.elapsed().as_millis());
        Ok(())
    }

    /// Closes the window. It is destroyed, not hidden: see the module notes.
    pub fn hide(&self) -> anyhow::Result<()> {
        if let Some(w) = self.window() {
            self.remember_geometry(&w);
            w.destroy()?;
        }
        // Of no use without a window; the next one is sent everything.
        self.0.sent.borrow_mut().clear();
        Ok(())
    }

    /// The app's theme (0 light, 1 dark, 2 the system's), for the window's frame and the
    /// web view's `prefers-color-scheme`; the page itself follows `Tokens.theme`.
    pub fn set_window_theme(&self, theme: i32) {
        let t = match theme {
            0 => Some(tauri::Theme::Light),
            1 => Some(tauri::Theme::Dark),
            _ => None,
        };
        *self.0.theme.borrow_mut() = t;
        if let Some(w) = self.window() {
            let _ = w.set_theme(t);
        }
        if let Some(w) = self.add_window() {
            let _ = w.set_theme(t);
        }
    }

    pub fn is_maximized(&self) -> bool {
        self.window()
            .is_some_and(|w| w.is_maximized().unwrap_or(false))
    }

    pub fn is_open(&self) -> bool {
        self.window().is_some()
    }

    /// The window's ✕ (or Alt+F4): the app decides whether to close to the tray or quit.
    pub fn on_close_requested(&self, f: impl Fn() + 'static) {
        *self.0.on_close.borrow_mut() = Some(Rc::new(f));
    }

    pub(crate) fn close_requested(&self) {
        let f = self.0.on_close.borrow().clone();
        match f {
            Some(f) => f(),
            None => {
                let _ = self.hide();
            }
        }
    }

    /// Size (logical) and maximized, for `window_state`.
    pub fn geometry(&self) -> ((f64, f64), bool) {
        if let Some(w) = self.window() {
            self.remember_geometry(&w);
        }
        (*self.0.size.borrow(), *self.0.maximized.borrow())
    }

    pub fn set_geometry(&self, size: Option<(f64, f64)>, maximized: bool) {
        if let Some(s) = size {
            *self.0.size.borrow_mut() = s;
        }
        *self.0.maximized.borrow_mut() = maximized;
    }

    fn remember_geometry(&self, w: &WebviewWindow) {
        let maximized = w.is_maximized().unwrap_or(false);
        let minimized = w.is_minimized().unwrap_or(false);
        *self.0.maximized.borrow_mut() = maximized;
        if !maximized
            && !minimized
            && let (Ok(size), Ok(scale)) = (w.inner_size(), w.scale_factor())
        {
            let l = size.to_logical::<f64>(scale);
            if l.width >= 1.0 && l.height >= 1.0 {
                *self.0.size.borrow_mut() = (l.width, l.height);
            }
            if let Ok(p) = w.outer_position() {
                *self.0.position.borrow_mut() = Some((p.x, p.y));
            }
        }
    }

    pub fn scale_factor(&self) -> f32 {
        self.window()
            .and_then(|w| w.scale_factor().ok())
            .unwrap_or(1.0) as f32
    }

    /// Asks the window to do something only it can (move the keyboard focus…): a `view-do` event.
    fn ask(&self, what: &str) {
        if let Some(w) = self.window() {
            flush();
            let _ = w.emit_to(MAIN, "view-do", what);
        }
    }

    /// The keyboard goes back to the torrent list.
    pub fn invoke_focus_list(&self) {
        self.ask("focus-list")
    }

    /// Every property, for a window that just opened.
    fn all(&self) -> PropSet {
        let mut out = PropSet::new();
        self.0.props.collect(&mut out);
        *self.0.sent.borrow_mut() = out.clone();
        out
    }

    /// The properties that changed since the window was last sent them.
    fn changes(&self) -> PropSet {
        let mut now = PropSet::new();
        self.0.props.collect(&mut now);
        let mut sent = self.0.sent.borrow_mut();
        let mut out = PropSet::new();
        for (k, v) in now {
            if sent.get(&k) != Some(&v) {
                sent.insert(k.clone(), v.clone());
                out.insert(k, v);
            }
        }
        out
    }
}

thread_local! {
    static VIEW: RefCell<Option<Weak>> = const { RefCell::new(None) };
}

/// The view the commands and [`flush`] work on.
pub(crate) fn install(view: &View) {
    VIEW.with(|v| *v.borrow_mut() = Some(view.as_weak()));
}

fn current() -> Option<View> {
    VIEW.with(|v| v.borrow().as_ref().and_then(Weak::upgrade))
}

/// Sends the window what changed. Called after every action and timer.
pub fn flush() {
    let Some(view) = current() else { return };
    view.sync_add_window();
    let windows: Vec<WebviewWindow> = [view.window(), view.add_window()]
        .into_iter()
        .flatten()
        .collect();
    if windows.is_empty() {
        return;
    }
    let changes = view.changes();
    if changes.is_empty() {
        return;
    }
    for w in windows {
        if let Err(e) = w.emit_to(w.label(), "view", &changes) {
            tracing::warn!("window update: {e}");
        }
    }
}

/// Runs `f` on the main thread, from any thread.
pub fn invoke_from_event_loop(f: impl FnOnce() + Send + 'static) -> Result<(), String> {
    let Some(h) = handle() else {
        return Err("the app isn't running".into());
    };
    h.run_on_main_thread(move || {
        f();
        flush();
    })
    .map_err(|e| e.to_string())
}

/// Ends the app (after the app has saved what it keeps).
pub fn quit_event_loop() {
    if let Some(h) = handle() {
        h.exit(0);
    }
}

// The window's side: Tauri commands. They run on the main thread (no `async`).

/// All properties, when the window opens. The window shows itself once it has drawn them.
#[tauri::command]
pub fn view_all() -> PropSet {
    // A window that is already open gets what is pending first: `all` marks everything sent.
    flush();
    current().map(|v| v.all()).unwrap_or_default()
}

/// The window asked for an action, with its arguments as a JSON array.
#[tauri::command]
pub fn view_call(name: String, args: serde_json::Value) -> Result<serde_json::Value, String> {
    let view = current().ok_or("no window")?;
    let r = view.0.props.callbacks.call(&name, args);
    flush();
    r
}

/// The window changed a two-way property (text typed, a toggle).
#[tauri::command]
pub fn view_set(key: String, value: serde_json::Value) -> Result<(), String> {
    let view = current().ok_or("no window")?;
    if !view.0.props.apply(&key, value.clone()) {
        return Err(format!("no property {key}"));
    }
    // The window already shows it.
    view.0.sent.borrow_mut().insert(key, value);
    Ok(())
}

/// Window frame buttons and edges (the window draws its own title bar).
#[tauri::command]
pub fn window_frame(window: WebviewWindow, action: String) -> Result<(), String> {
    let r = match action.as_str() {
        "minimize" => window.minimize(),
        "toggle-maximize" => {
            if window.is_maximized().unwrap_or(false) {
                window.unmaximize()
            } else {
                window.maximize()
            }
        }
        "close" if window.label() == ADD => {
            if let Some(v) = current() {
                let _ =
                    v.0.props
                        .callbacks
                        .call("add-cancel", serde_json::json!([]));
            }
            flush();
            Ok(())
        }
        "close" => {
            if let Some(v) = current() {
                v.close_requested();
            }
            flush();
            Ok(())
        }
        "drag" => window.start_dragging(),
        "shown" => {
            let r = window.show().and_then(|_| window.set_focus());
            if window.label() == MAIN
                && let Some(v) = current()
            {
                v.raise_add_window();
            }
            r
        }
        // Undecorated windows keep their resize edges (the window runtime handles them).
        other => return Err(format!("unknown frame action {other}")),
    };
    r.map_err(|e| e.to_string())
}

/// Whether the top-left corner (plus a bit, so the title bar can still be grabbed) is on a monitor
/// that is there now: a monitor may have been unplugged since the window was closed.
fn on_a_monitor(w: &WebviewWindow, x: i32, y: i32) -> bool {
    let (x, y) = (x + 100, y + 20);
    w.available_monitors().is_ok_and(|ms| {
        ms.iter().any(|m| {
            let (p, s) = (m.position(), m.size());
            x >= p.x && y >= p.y && x < p.x + s.width as i32 && y < p.y + s.height as i32
        })
    })
}
