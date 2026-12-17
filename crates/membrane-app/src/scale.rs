//! The interface scale, picked before the window opens.
//!
//! The web view takes the system's scale. Under X11, GNOME (and Cinnamon) scale windows with a
//! separate setting and can leave `Xft.dpi` at 96, so a TV at 300 % could show the app at
//! 100 %; there the desktop's window scale is read here. The Interface size setting
//! (Settings › General › App) wins over both. Either way the window is zoomed to match.

/// The Interface size choices, in percent; 0 follows the system.
pub const SIZES: [u32; 5] = [0, 100, 150, 200, 300];

/// The choice's place in Settings for a stored value (an unknown value shows as Auto).
pub fn size_index(value: u32) -> i32 {
    SIZES.iter().position(|&s| s == value).unwrap_or(0) as i32
}

/// The stored value for the choice at `index`.
pub fn size_value(index: i32) -> u32 {
    usize::try_from(index)
        .ok()
        .and_then(|i| SIZES.get(i).copied())
        .unwrap_or(0)
}

static FACTOR: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
static STARTED: std::sync::OnceLock<u32> = std::sync::OnceLock::new();

/// The Interface size setting this run started with: another one shows after a restart.
pub fn started_with() -> u32 {
    STARTED.get().copied().unwrap_or(0)
}

/// Picks this run's interface scale: the setting when it asks for a size, else the desktop's
/// scale where the web view would miss it. `None` follows the system.
pub fn apply(setting: u32) {
    let _ = STARTED.set(setting);
    let factor = if (50..=400).contains(&setting) {
        Some(setting as f32 / 100.0)
    } else {
        desktop_scale()
    };
    match factor {
        Some(f) => tracing::info!("interface scale {f}"),
        None => tracing::info!("interface scale from the system"),
    }
    let _ = FACTOR.set(factor);
}

/// The zoom for a window on a screen at `system` scale, if it shouldn't be 1.
pub fn zoom(system: f64) -> Option<f64> {
    let f = (*FACTOR.get()?)? as f64;
    let z = f / system.max(0.1);
    ((z - 1.0).abs() > 0.01).then_some(z)
}

#[cfg(target_os = "linux")]
fn desktop_scale() -> Option<f32> {
    // Wayland compositors tell winit the scale themselves.
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return None;
    }
    let window_scale = window_scale()?;
    // Text scaling on top (Xft.dpi above 96 × the window scale) is kept.
    let text = xft_dpi().map(|dpi| dpi / 96.0).unwrap_or(1.0);
    let f = window_scale.max(text);
    (f > 1.0).then_some(f)
}

#[cfg(not(target_os = "linux"))]
fn desktop_scale() -> Option<f32> {
    None
}

/// The desktop's whole-window scale under X11: `GDK_SCALE`, else GNOME's or Cinnamon's
/// `scaling-factor` (0 there means "automatic", which only the desktop itself knows).
#[cfg(target_os = "linux")]
fn window_scale() -> Option<f32> {
    if let Some(s) = std::env::var("GDK_SCALE")
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
    {
        return (s >= 1.0).then_some(s);
    }
    [
        "org.gnome.desktop.interface",
        "org.cinnamon.desktop.interface",
    ]
    .into_iter()
    .find_map(|schema| {
        let out = std::process::Command::new("gsettings")
            .args(["get", schema, "scaling-factor"])
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        parse_gsettings_uint(&String::from_utf8_lossy(&out.stdout))
    })
    .filter(|&s| s >= 2)
    .map(|s| s as f32)
}

/// "uint32 3" → 3.
#[cfg(target_os = "linux")]
fn parse_gsettings_uint(text: &str) -> Option<u32> {
    text.split_whitespace().last()?.parse().ok()
}

/// `Xft.dpi` from the X resource database, as winit sees it.
#[cfg(target_os = "linux")]
fn xft_dpi() -> Option<f32> {
    let out = std::process::Command::new("xrdb")
        .arg("-query")
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        (k.trim() == "Xft.dpi")
            .then(|| v.trim().parse().ok())
            .flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_round_trip() {
        for (i, v) in SIZES.iter().enumerate() {
            assert_eq!(size_index(*v), i as i32);
            assert_eq!(size_value(i as i32), *v);
        }
        assert_eq!(size_index(125), 0);
        assert_eq!(size_value(-1), 0);
        assert_eq!(size_value(9), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gsettings_output() {
        assert_eq!(parse_gsettings_uint("uint32 3\n"), Some(3));
        assert_eq!(parse_gsettings_uint("uint32 0"), Some(0));
        assert_eq!(parse_gsettings_uint(""), None);
    }
}
