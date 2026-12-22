//! Names from torrents and magnet links as names on disk. Anyone can put anything in those:
//! a folder called `..\..\Startup`, a file called `C:evil.exe`.

use std::borrow::Cow;

/// `name` as the name of one file or folder: never a path, and one Windows takes when
/// running there. A good name comes back unchanged.
pub fn disk_name(name: &str) -> Cow<'_, str> {
    disk_name_on(name, cfg!(windows))
}

fn disk_name_on(name: &str, windows: bool) -> Cow<'_, str> {
    let bad = |c: char| {
        matches!(c, '/' | '\0')
            // `a:b` is a drive or a hidden stream of the file `a`.
            || windows
                && (matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c < ' ')
    };
    let mut out = Cow::Borrowed(name);
    if name.contains(bad) {
        out = name.replace(bad, "_").into();
    }
    if windows {
        // Windows drops these itself, so `.. ` would be `..`.
        let kept = out.trim_end_matches(['.', ' ']).len();
        if kept < out.len() {
            out = out[..kept].to_owned().into();
        }
        if is_device(&out) {
            out = format!("_{out}").into();
        }
    }
    if matches!(&*out, "" | "." | "..") {
        out = "_".into();
    }
    out
}

/// Names Windows keeps for devices, in any folder and with any extension.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_ascii_uppercase();
    if matches!(&*stem, "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    let Some(n) = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
    else {
        return false;
    };
    let mut n = n.chars();
    matches!(
        (n.next(), n.next()),
        (Some('0'..='9' | '¹' | '²' | '³'), None)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_never_leads_anywhere() {
        for windows in [false, true] {
            let d = |n| disk_name_on(n, windows).into_owned();
            assert_eq!(d("../../Startup"), ".._.._Startup");
            assert_eq!(d("/etc/cron.d"), "_etc_cron.d");
            assert_eq!(d(".."), "_");
            assert_eq!(d("."), "_");
            assert_eq!(d(""), "_");
            assert_eq!(d("a\0b"), "a_b");
        }
        let d = |n| disk_name_on(n, true).into_owned();
        assert_eq!(d(r"..\..\Startup"), ".._.._Startup");
        assert_eq!(d(r"C:\Windows"), "C__Windows");
        assert_eq!(d("C:evil.exe"), "C_evil.exe");
        assert_eq!(d(".. "), "_");
        assert_eq!(d("..."), "_");
        assert_eq!(d("Starfall. ."), "Starfall");
        assert_eq!(d("Moonforge: Atlas?"), "Moonforge_ Atlas_");
        for n in ["NUL", "con.txt", "Com1", "LPT9.a.b", "aux .txt"] {
            assert_eq!(d(n), format!("_{n}"));
        }
    }

    #[test]
    fn good_names_stay() {
        for n in [
            "Starfall (2026) [1080p].mkv",
            "ミレル",
            ".hidden",
            "Console",
            "COM10",
            "a..b",
        ] {
            for windows in [false, true] {
                assert!(matches!(disk_name_on(n, windows), Cow::Borrowed(b) if b == n));
            }
        }
        // Linux takes nearly everything.
        for n in ["Moonforge: Atlas?", "Vol. 1.", r"a\b", "NUL"] {
            assert_eq!(disk_name_on(n, false), n);
        }
    }
}
