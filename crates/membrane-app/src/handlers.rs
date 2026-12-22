//! Open `magnet:` links and `.torrent` files with Membrane.
//!
//! Windows: ProgIDs and app capabilities under `HKCU\Software\Classes`, so Membrane shows up
//! in Default apps and "Open with". Windows doesn't let an app make itself the default when
//! another app already is, so then the Default apps page is opened for the user to pick it.
//!
//! Linux: a menu entry in `~/.local/share/applications` (unless the .deb installed one for
//! this program) and the defaults in `~/.config/mimeapps.list`, which browsers and file
//! managers follow.

/// Who opens magnet links and .torrent files now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handler {
    /// Membrane opens both.
    Membrane,
    /// Another app opens at least one of them.
    Other,
    /// Nothing is set up for them.
    Nobody,
}

/// Make Membrane the app for both. `Ok(true)`: done. `Ok(false)`: registered, but the user
/// has to pick Membrane in the system settings, which were opened.
pub fn register() -> Result<bool, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    imp::register(&exe)
}

pub fn current() -> Handler {
    imp::current()
}

#[cfg(windows)]
mod imp {
    use super::Handler;
    use std::path::Path;
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW,
    };

    const MAGNET_PROGID: &str = "Membrane.Magnet";
    const TORRENT_PROGID: &str = "Membrane.Torrent";
    const CAPABILITIES: &str = r"Software\Membrane\Capabilities";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn set(key: &str, name: Option<&str>, value: &str) -> Result<(), String> {
        let key_w = wide(key);
        let name_w = name.map(wide);
        let value_w = wide(value);
        // SAFETY: NUL-terminated UTF-16 buffers that outlive the call.
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key_w.as_ptr(),
                name_w.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()),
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

    fn get(root: HKEY, key: &str, name: Option<&str>) -> Option<String> {
        let key_w = wide(key);
        let name_w = name.map(wide);
        let mut buf = vec![0u16; 512];
        let mut len = (buf.len() * 2) as u32;
        // SAFETY: buffers are valid for the sizes given.
        let status = unsafe {
            RegGetValueW(
                root,
                key_w.as_ptr(),
                name_w.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut len,
            )
        };
        if status != 0 {
            return None;
        }
        let n = (len as usize / 2).saturating_sub(1);
        Some(String::from_utf16_lossy(&buf[..n.min(buf.len())]))
    }

    pub fn register(exe: &Path) -> Result<bool, String> {
        let exe = exe.display().to_string();
        let open = format!("\"{exe}\" \"%1\"");
        let icon = format!("\"{exe}\",0");
        let classes = r"Software\Classes";
        for (progid, label) in [
            (MAGNET_PROGID, "Magnet link"),
            (TORRENT_PROGID, "Torrent file"),
        ] {
            set(&format!(r"{classes}\{progid}"), None, label)?;
            set(&format!(r"{classes}\{progid}\DefaultIcon"), None, &icon)?;
            set(
                &format!(r"{classes}\{progid}\shell\open\command"),
                None,
                &open,
            )?;
        }
        set(
            &format!(r"{classes}\{MAGNET_PROGID}"),
            Some("URL Protocol"),
            "",
        )?;
        // The class Windows falls back to when the user picked no app.
        set(&format!(r"{classes}\magnet"), None, "URL:Magnet link")?;
        set(&format!(r"{classes}\magnet"), Some("URL Protocol"), "")?;
        set(&format!(r"{classes}\magnet\DefaultIcon"), None, &icon)?;
        set(
            &format!(r"{classes}\magnet\shell\open\command"),
            None,
            &open,
        )?;
        set(&format!(r"{classes}\.torrent"), None, TORRENT_PROGID)?;
        set(
            &format!(r"{classes}\.torrent"),
            Some("Content Type"),
            "application/x-bittorrent",
        )?;
        set(
            &format!(r"{classes}\.torrent\OpenWithProgids"),
            Some(TORRENT_PROGID),
            "",
        )?;
        // Capabilities: lists Membrane under Settings > Apps > Default apps.
        set(CAPABILITIES, Some("ApplicationName"), "Membrane")?;
        set(
            CAPABILITIES,
            Some("ApplicationDescription"),
            "BitTorrent client",
        )?;
        set(
            &format!(r"{CAPABILITIES}\FileAssociations"),
            Some(".torrent"),
            TORRENT_PROGID,
        )?;
        set(
            &format!(r"{CAPABILITIES}\URLAssociations"),
            Some("magnet"),
            MAGNET_PROGID,
        )?;
        set(
            r"Software\RegisteredApplications",
            Some("Membrane"),
            CAPABILITIES,
        )?;
        notify_shell();
        if current() == Handler::Membrane {
            return Ok(true);
        }
        // Another app is the user's choice; only the user can change that. Open Default apps
        // on Membrane's page, or the general page on Windows versions without that link.
        if !open_uri("ms-settings:defaultapps?registeredAppUser=Membrane") {
            open_uri("ms-settings:defaultapps");
        }
        Ok(false)
    }

    /// Open a URI with the shell, like Win+R does. (Handing an ms-settings URI with a query to
    /// explorer.exe opens the Documents folder instead.)
    fn open_uri(uri: &str) -> bool {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let verb = wide("open");
        let file = wide(uri);
        // SAFETY: NUL-terminated UTF-16 buffers that outlive the call; no window handle.
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        // Values above 32 mean success.
        result as isize > 32
    }

    /// The app the user picked (`UserChoice`), else the class the system falls back to.
    fn chosen(user_choice: &str, fallback: &str) -> Option<String> {
        get(HKEY_CURRENT_USER, user_choice, Some("ProgId")).or_else(|| {
            get(
                HKEY_CURRENT_USER,
                &format!(r"Software\Classes\{fallback}"),
                None,
            )
            .map(|v| {
                if fallback == "magnet" {
                    // The class itself handles links; who runs it is in its command.
                    match get(
                        HKEY_CURRENT_USER,
                        r"Software\Classes\magnet\shell\open\command",
                        None,
                    ) {
                        Some(cmd) if cmd.to_lowercase().contains("membrane") => {
                            MAGNET_PROGID.to_owned()
                        }
                        _ => v,
                    }
                } else {
                    v
                }
            })
        })
    }

    pub fn current() -> Handler {
        let magnet = chosen(
            r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\magnet\UserChoice",
            "magnet",
        );
        let torrent = chosen(
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.torrent\UserChoice",
            ".torrent",
        );
        match (magnet.as_deref(), torrent.as_deref()) {
            (Some(MAGNET_PROGID), Some(TORRENT_PROGID)) => Handler::Membrane,
            (None, None) => Handler::Nobody,
            _ => Handler::Other,
        }
    }

    fn notify_shell() {
        use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
        // SAFETY: documented way to say file associations changed; no pointers needed.
        unsafe {
            SHChangeNotify(
                SHCNE_ASSOCCHANGED as i32,
                SHCNF_IDLIST,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Handler;
    use std::path::{Path, PathBuf};

    /// Named after the AppStream id, as GNOME expects: Software and the app grid's App Details
    /// find the app by its menu entry's name.
    const DESKTOP: &str = "io.github.nukvah.membrane.desktop";
    /// What the entry was called before; a home-folder copy by that name is removed.
    const OLD_DESKTOP: &str = "membrane.desktop";
    const TYPES: [&str; 2] = ["x-scheme-handler/magnet", "application/x-bittorrent"];

    fn data_home() -> Option<PathBuf> {
        std::env::var_os("XDG_DATA_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|h| h.join(".local").join("share")))
    }

    fn config_home() -> Option<PathBuf> {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|h| h.join(".config")))
    }

    /// Quoting for the Exec key of a desktop entry.
    fn quote(path: &Path) -> String {
        let mut s = String::from("\"");
        for c in path.display().to_string().chars() {
            if matches!(c, '"' | '`' | '$' | '\\') {
                s.push('\\');
            }
            s.push(c);
        }
        s.push('"');
        s
    }

    /// The menu entry and icons the .deb installs, if they are for this program. Then no
    /// copy goes in the home folder, which would outlive an uninstall.
    fn installed_entry(exe: &Path) -> bool {
        let system = Path::new("/usr/share/applications").join(DESKTOP);
        exe == Path::new("/usr/bin/membrane") && system.exists()
    }

    pub fn register(exe: &Path) -> Result<bool, String> {
        let data = data_home().ok_or("no home folder")?;
        if !installed_entry(exe) {
            write_entry(&data, exe)?;
        }
        let list = config_home().ok_or("no home folder")?.join("mimeapps.list");
        // The user's choices for every app are in it: one that can't be read stays as it is.
        let old = match std::fs::read_to_string(&list) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("reading {}: {e}", list.display()));
            }
            old => old.unwrap_or_default(),
        };
        crate::saved::replace(&list, set_defaults(&old).as_bytes(), false)
            .map_err(|e| e.to_string())?;
        Ok(true)
    }

    /// A menu entry and icons in the home folder, for a Membrane run from where it was built.
    fn write_entry(data: &Path, exe: &Path) -> Result<(), String> {
        let apps = data.join("applications");
        std::fs::create_dir_all(&apps).map_err(|e| e.to_string())?;
        for size in [16, 24, 32, 48, 64, 128, 256] {
            let (size, png) = crate::icon::png(crate::icon::Kind::App, size);
            let icon_dir = data.join(format!("icons/hicolor/{size}x{size}/apps"));
            if std::fs::create_dir_all(&icon_dir).is_ok() {
                let _ = std::fs::write(icon_dir.join("membrane.png"), png);
            }
        }
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=Membrane\nGenericName=BitTorrent client\n\
             Comment=Download and share files over BitTorrent\nExec={} %U\nIcon=membrane\n\
             Terminal=false\nCategories=Network;FileTransfer;P2P;\nMimeType={};\n\
             StartupWMClass=membrane\n",
            quote(exe),
            TYPES.join(";")
        );
        std::fs::write(apps.join(DESKTOP), entry).map_err(|e| e.to_string())?;
        // An entry written under the old name would show Membrane twice in the menu.
        let _ = std::fs::remove_file(apps.join(OLD_DESKTOP));
        // Refresh the desktop's cache of which app opens which type; not there everywhere.
        let _ = std::process::Command::new("update-desktop-database")
            .arg(&apps)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        Ok(())
    }

    /// `mimeapps.list` with Membrane as default for both types, everything else kept.
    pub(super) fn set_defaults(old: &str) -> String {
        let mut out = Vec::new();
        let mut in_defaults = false;
        let mut seen_defaults = false;
        for line in old.lines() {
            let t = line.trim();
            if t.starts_with('[') {
                if in_defaults {
                    // Before the blank lines that end the section.
                    let blanks = out
                        .iter()
                        .rev()
                        .take_while(|l: &&String| l.trim().is_empty())
                        .count();
                    let tail = out.split_off(out.len() - blanks);
                    for ty in TYPES {
                        out.push(format!("{ty}={DESKTOP};"));
                    }
                    out.extend(tail);
                }
                in_defaults = t == "[Default Applications]";
                seen_defaults |= in_defaults;
                out.push(line.to_owned());
                continue;
            }
            if in_defaults
                && TYPES
                    .iter()
                    .any(|ty| t.split('=').next().map(str::trim) == Some(ty))
            {
                continue;
            }
            out.push(line.to_owned());
        }
        if in_defaults {
            for ty in TYPES {
                out.push(format!("{ty}={DESKTOP};"));
            }
        }
        if !seen_defaults {
            if out.last().is_some_and(|l| !l.trim().is_empty()) {
                out.push(String::new());
            }
            out.push("[Default Applications]".into());
            for ty in TYPES {
                out.push(format!("{ty}={DESKTOP};"));
            }
        }
        let mut text = out.join("\n");
        text.push('\n');
        text
    }

    /// The default app for a type, as browsers and file managers find it.
    fn default_for(ty: &str) -> Option<String> {
        if let Ok(out) = std::process::Command::new("xdg-mime")
            .args(["query", "default", ty])
            .stderr(std::process::Stdio::null())
            .output()
            && out.status.success()
        {
            let v = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            return (!v.is_empty()).then_some(v);
        }
        // No xdg-utils: read the user's list.
        let text = std::fs::read_to_string(config_home()?.join("mimeapps.list")).ok()?;
        let mut in_defaults = false;
        for line in text.lines() {
            let t = line.trim();
            if t.starts_with('[') {
                in_defaults = t == "[Default Applications]";
            } else if in_defaults
                && let Some((k, v)) = t.split_once('=')
                && k.trim() == ty
            {
                return v
                    .split(';')
                    .map(str::trim)
                    .find(|v| !v.is_empty())
                    .map(str::to_owned);
            }
        }
        None
    }

    pub fn current() -> Handler {
        let found: Vec<Option<String>> = TYPES.iter().map(|t| default_for(t)).collect();
        if found.iter().all(|f| f.as_deref() == Some(DESKTOP)) {
            Handler::Membrane
        } else if found.iter().all(Option::is_none) {
            Handler::Nobody
        } else {
            Handler::Other
        }
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::imp::set_defaults;

    #[test]
    fn mimeapps_keeps_other_entries() {
        let old = "[Added Associations]\napplication/pdf=reader.desktop;\n\n[Default Applications]\n\
                   x-scheme-handler/magnet=other-client.desktop;\ntext/html=browser.desktop;\n";
        let new = set_defaults(old);
        assert!(new.contains("application/pdf=reader.desktop;"));
        assert!(new.contains("text/html=browser.desktop;"));
        assert!(new.contains("x-scheme-handler/magnet=io.github.nukvah.membrane.desktop;"));
        assert!(new.contains("application/x-bittorrent=io.github.nukvah.membrane.desktop;"));
        assert!(!new.contains("other-client"));
        assert_eq!(new.matches("[Default Applications]").count(), 1);

        let fresh = set_defaults("");
        assert!(fresh.starts_with("[Default Applications]\n"));
        assert_eq!(set_defaults(&new), new);
    }
}
