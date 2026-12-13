//! Is the other app still running? Both apps writing the same files at once can
//! damage them, so the import waits until it is closed.

use super::Client;

/// Process names of each app (Linux cuts names to 15 characters).
fn names(client: Client) -> &'static [&'static str] {
    match client {
        Client::Qbit => &[
            "qbittorrent",
            "qbittorrent-nox",
            "qbittorrent.exe",
            "qbittorrent-nox.exe",
        ],
        Client::Transmission => &[
            "transmission-gtk",
            "transmission-qt",
            "transmission-daemon",
            "transmission-da",
            "transmission-qt.exe",
            "transmission-daemon.exe",
        ],
    }
}

/// The running process of `client`, if any (its name, e.g. "transmission-daemon").
pub fn find(client: Client) -> Option<String> {
    let wanted = names(client);
    processes()
        .into_iter()
        .find(|p| wanted.iter().any(|w| p.eq_ignore_ascii_case(w)))
        .map(|p| {
            let p = p.strip_suffix(".exe").unwrap_or(&p).to_owned();
            if p == "transmission-da" {
                "transmission-daemon".into()
            } else {
                p
            }
        })
}

#[cfg(target_os = "linux")]
fn processes() -> Vec<String> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    dir.filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        })
        .filter_map(|e| std::fs::read_to_string(e.path().join("comm")).ok())
        .map(|c| c.trim().to_owned())
        .collect()
}

#[cfg(windows)]
fn processes() -> Vec<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    let mut out = Vec::new();
    // SAFETY: the snapshot handle is checked and closed; the entry is sized as the API asks.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok {
            let len = e
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(e.szExeFile.len());
            out.push(String::from_utf16_lossy(&e.szExeFile[..len]));
            ok = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    out
}

#[cfg(not(any(target_os = "linux", windows)))]
fn processes() -> Vec<String> {
    Vec::new()
}
