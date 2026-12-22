//! Desktop notifications (download finished, data cap). Sent from a short-lived thread,
//! so a slow notification service never holds up the window.
//!
//! Windows shows a notification under the app id it is sent with. Without one, notify-rust
//! borrows PowerShell's, so the notifications said "Windows PowerShell". Membrane registers its
//! own id ([`APP_ID`]) under `HKCU\Software\Classes\AppUserModelId`, with its name and icon,
//! before the first notification; that is how unpackaged apps get their own name on toasts,
//! no shortcut needed. The uninstaller removes the key.

/// Membrane's AppUserModelID on Windows (also in packaging/windows/membrane.nsi).
#[cfg(windows)]
pub const APP_ID: &str = "Membrane.Membrane";

pub fn send(title: &str, body: &str) {
    let (title, body) = (title.to_owned(), body.to_owned());
    std::thread::Builder::new()
        .name("notify".into())
        .spawn(move || {
            // Names come from torrents and feeds. Where the text may hold markup, one could
            // show a link or load a picture from the internet.
            #[cfg(not(windows))]
            let body = if notify_rust::get_capabilities()
                .is_ok_and(|c| c.iter().any(|c| c == "body-markup"))
            {
                plain(&body)
            } else {
                body
            };
            let mut n = notify_rust::Notification::new();
            n.summary(&title).body(&body).appname("Membrane");
            #[cfg(windows)]
            {
                static REGISTER: std::sync::Once = std::sync::Once::new();
                REGISTER.call_once(|| {
                    if let Err(e) = windows::register_app_id() {
                        tracing::warn!("notification app id not registered: {e}");
                    }
                });
                n.app_id(APP_ID);
            }
            match n.show() {
                Ok(_) => tracing::info!("notification sent: {title}"),
                Err(e) => tracing::warn!("notification not shown: {e}"),
            }
        })
        .ok();
}

/// `text` for a place that reads markup, shown as it is.
#[cfg(not(windows))]
fn plain(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(all(test, not(windows)))]
#[test]
fn a_name_is_not_markup() {
    assert_eq!(
        plain("Starfall <img src=\"http://x.example/\"> & more"),
        "Starfall &lt;img src=\"http://x.example/\"&gt; &amp; more"
    );
}

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};

    /// The icon on the notifications: a PNG file, since Windows reads it by path.
    static ICON: &[u8] = include_bytes!("../data/icon/app-256.png");

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn set(key: &str, name: &str, value: &str) -> Result<(), String> {
        let (key_w, name_w, value_w) = (wide(key), wide(name), wide(value));
        // SAFETY: NUL-terminated UTF-16 buffers that outlive the call.
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key_w.as_ptr(),
                name_w.as_ptr(),
                REG_SZ,
                value_w.as_ptr().cast(),
                (value_w.len() * 2) as u32,
            )
        };
        if status == 0 {
            Ok(())
        } else {
            Err(format!("Windows error {status} writing {key}"))
        }
    }

    /// Name and icon for [`super::APP_ID`]. Cheap enough to do once per run, so a moved
    /// install or a lost icon file mends itself.
    pub fn register_app_id() -> Result<(), String> {
        let key = format!(r"Software\Classes\AppUserModelId\{}", super::APP_ID);
        set(&key, "DisplayName", "Membrane")?;
        if let Some(dir) = crate::paths::state_dir() {
            let icon = dir.join("notification-icon.png");
            let fresh = std::fs::read(&icon).is_ok_and(|b| b == ICON);
            if fresh
                || std::fs::create_dir_all(&dir)
                    .and_then(|_| std::fs::write(&icon, ICON))
                    .is_ok()
            {
                set(&key, "IconUri", &icon.display().to_string())?;
            }
        }
        Ok(())
    }
}
