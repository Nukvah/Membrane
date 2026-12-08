//! The window's own frame: Membrane draws its title bar (drag, double-click to maximize,
//! minimize / maximize / close) and resize edges, since the system frame is turned off.

use slint::ComponentHandle;
use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::window::ResizeDirection;

use crate::AppWindow;

/// Chooses the winit backend before the first window, with the attributes a window without
/// a system frame needs. Windows: keep the drop shadow (and the rounded corners on
/// Windows 11), which a frameless window loses otherwise. `gpu` draws with OpenGL
/// (FemtoVG) instead of the software renderer; Slint falls back to software when it can't
/// make the renderer.
pub fn select_backend(gpu: bool) {
    let renderer = if gpu { "femtovg" } else { "software" };
    tracing::info!("renderer: {renderer}");
    let selector = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name(renderer.into())
        .with_winit_window_attributes_hook(|attrs| {
            #[cfg(windows)]
            let attrs = {
                use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
                attrs.with_undecorated_shadow(true)
            };
            attrs.with_decorations(false)
        });
    if let Err(e) = selector.select() {
        tracing::warn!("choosing the window backend: {e}");
    }
}

pub fn wire(ui: &AppWindow) {
    let weak = ui.as_weak();
    ui.on_window_drag(move || {
        let Some(ui) = weak.upgrade() else { return };
        let started = ui.window().with_winit_window(|w| match w.drag_window() {
            Ok(()) => true,
            Err(e) => {
                tracing::debug!("moving the window: {e}");
                false
            }
        });
        if started == Some(true) {
            release_pointer(&ui);
        }
    });
    let weak = ui.as_weak();
    ui.on_window_resize(move |edge| {
        let Some(ui) = weak.upgrade() else { return };
        let Some(direction) = direction(edge) else {
            return;
        };
        let started = ui
            .window()
            .with_winit_window(|w| match w.drag_resize_window(direction) {
                Ok(()) => true,
                Err(e) => {
                    tracing::debug!("resizing the window: {e}");
                    false
                }
            });
        if started == Some(true) {
            release_pointer(&ui);
        }
    });
    let weak = ui.as_weak();
    ui.on_window_toggle_maximized(move || {
        if let Some(ui) = weak.upgrade() {
            let w = ui.window();
            w.set_maximized(!w.is_maximized());
            sync(&ui);
        }
    });
    let weak = ui.as_weak();
    ui.on_window_minimize(move || {
        if let Some(ui) = weak.upgrade() {
            ui.window().set_minimized(true);
        }
    });
    let weak = ui.as_weak();
    ui.on_window_close(move || {
        if let Some(ui) = weak.upgrade() {
            // The same path as the system's close button (close to tray or quit).
            ui.window()
                .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        }
    });
}

/// Once the system moves or resizes the window it keeps the mouse button release, so the
/// press that started it would stay grabbed in the UI and catch every later click. Hand the
/// UI the release itself, after the current event is done.
fn release_pointer(ui: &AppWindow) {
    let weak = ui.as_weak();
    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
        if let Some(ui) = weak.upgrade() {
            let window = ui.window();
            window.dispatch_event(slint::platform::WindowEvent::PointerReleased {
                position: slint::LogicalPosition::new(-1.0, -1.0),
                button: slint::platform::PointerEventButton::Left,
            });
            window.dispatch_event(slint::platform::WindowEvent::PointerExited);
        }
    });
}

thread_local! {
    /// Set when the window was shown and not yet checked against its screen.
    static FIT_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A window bigger than its screen (the default size on a TV at 300 %, or a size saved on a
/// bigger screen) would hide its own title bar buttons: it fills the screen instead. The
/// system window appears a moment after show(), so the check runs at its first resize.
pub fn fit_to_screen() {
    FIT_PENDING.with(|p| p.set(true));
}

fn fit_if_pending(ui: &AppWindow) {
    if !FIT_PENDING.with(|p| p.get()) {
        return;
    }
    let window = ui.window();
    let too_big = window
        .with_winit_window(|w| {
            let screen = w.current_monitor()?.size();
            let size = w.outer_size();
            Some(size.width > screen.width || size.height > screen.height)
        })
        .flatten();
    let Some(too_big) = too_big else { return };
    FIT_PENDING.with(|p| p.set(false));
    if too_big && !window.is_maximized() {
        window.set_maximized(true);
    }
}

/// Keeps the maximize button's icon and the resize edges in step with the window.
pub fn sync(ui: &AppWindow) {
    fit_if_pending(ui);
    let maximized = ui.window().is_maximized();
    if ui.get_window_maximized() != maximized {
        ui.set_window_maximized(maximized);
    }
    #[cfg(windows)]
    round_corners(ui);
}

/// The edges as the UI numbers them, clockwise from the top: 0 top, 1 top right, 2 right,
/// 3 bottom right, 4 bottom, 5 bottom left, 6 left, 7 top left.
fn direction(edge: i32) -> Option<ResizeDirection> {
    Some(match edge {
        0 => ResizeDirection::North,
        1 => ResizeDirection::NorthEast,
        2 => ResizeDirection::East,
        3 => ResizeDirection::SouthEast,
        4 => ResizeDirection::South,
        5 => ResizeDirection::SouthWest,
        6 => ResizeDirection::West,
        7 => ResizeDirection::NorthWest,
        _ => return None,
    })
}

/// Windows 11 rounds framed windows only; ask for it explicitly. Older Windows ignore it.
#[cfg(windows)]
fn round_corners(ui: &AppWindow) {
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
    };
    ui.window().with_winit_window(|w| {
        let Ok(handle) = w.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(h) = handle.as_raw() else {
            return;
        };
        let pref: i32 = DWMWCP_ROUND;
        // SAFETY: a live window handle and a 4-byte value of the documented type.
        unsafe {
            DwmSetWindowAttribute(
                h.hwnd.get() as _,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&pref as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_edge_has_a_direction() {
        for e in 0..8 {
            assert!(direction(e).is_some());
        }
        assert!(direction(8).is_none());
        assert!(direction(-1).is_none());
    }
}
