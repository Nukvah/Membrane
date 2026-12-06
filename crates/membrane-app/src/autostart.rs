//! "Open at login": a Run entry in the Windows registry, or an XDG autostart file on Linux.
//! Either starts Membrane with `--background`, so it opens in the tray.

const NAME: &str = "Membrane";

/// Turn opening at login on or off. Returns a reason if it could not be changed.
pub fn set(on: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    imp::set(on, &exe)
}

#[cfg(windows)]
mod imp {
    use super::NAME;
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW,
    };

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn set(on: bool, exe: &std::path::Path) -> Result<(), String> {
        let key = wide(RUN);
        let name = wide(NAME);
        // SAFETY: all strings are NUL-terminated UTF-16 buffers that outlive the calls.
        let status = unsafe {
            if on {
                let value = wide(&format!("\"{}\" --background", exe.display()));
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    REG_SZ,
                    value.as_ptr().cast(),
                    (value.len() * 2) as u32,
                )
            } else {
                RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr())
            }
        };
        // 2 = ERROR_FILE_NOT_FOUND: nothing to delete.
        if status == 0 || (!on && status == 2) {
            Ok(())
        } else {
            Err(format!("Windows error {status}"))
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    use std::path::PathBuf;

    fn file() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|h| h.join(".config")))?;
        Some(base.join("autostart").join("membrane.desktop"))
    }

    pub fn set(on: bool, exe: &std::path::Path) -> Result<(), String> {
        let file = file().ok_or("no home folder")?;
        if !on {
            return match std::fs::remove_file(&file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            };
        }
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={NAME}\nComment=BitTorrent client\nExec=\"{}\" --background\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
            exe.display()
        );
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&file, text).map_err(|e| e.to_string())
    }
}
