//! File-type icons from the system for the list rows (the one file's icon for single-file
//! torrents, a folder for the rest) and the file trees of the Files tab and the add dialog.
//!
//! Windows asks the shell by extension (`SHGetFileInfoW`, no file needed). Linux follows
//! the freedesktop specs: the extension gives a MIME type (`mime/globs2`), the MIME type an
//! icon name, and the icon theme a PNG or SVG of the nearest size. Lookups are cached per
//! extension and pixel size, so each one runs once.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use crate::view::Image;
use membrane_core::Shape;

/// One cache for the list and both file trees.
pub type SharedIcons = Rc<RefCell<FileIcons>>;

#[derive(Default)]
pub struct FileIcons {
    /// Physical pixels of a 16 px icon at the window's scale; set with every list refresh.
    pub px: u32,
    cache: HashMap<(String, u32), Option<Image>>,
    #[cfg(unix)]
    xdg: Option<xdg::Lookup>,
}

impl FileIcons {
    /// The icon for this torrent's shape, `px` physical pixels square (it may come
    /// bigger; the UI scales it). `None` keeps the drawn stand-in.
    pub fn get(&mut self, shape: &Shape, px: u32) -> Option<Image> {
        let key = match shape {
            Shape::Unknown => return None,
            Shape::Folder => "/".to_string(),
            Shape::File(name) => extension(name),
        };
        if let Some(hit) = self.cache.get(&(key.clone(), px)) {
            return hit.clone();
        }
        let image = self.load(&key, px);
        self.cache.insert((key, px), image.clone());
        image
    }

    /// The icon for a line of a file tree, 16 px at the window's scale.
    pub fn for_line(&mut self, name: &str, folder: bool) -> Option<Image> {
        let shape = if folder {
            Shape::Folder
        } else {
            Shape::File(name.to_owned())
        };
        let px = self.px.max(16);
        self.get(&shape, px)
    }

    #[cfg(windows)]
    fn load(&mut self, key: &str, px: u32) -> Option<Image> {
        let (w, h, rgba) = win::icon(key, px)?;
        let buf = crate::view::SharedPixelBuffer::clone_from_slice(&rgba, w, h);
        Some(Image::from_rgba8(buf))
    }

    #[cfg(unix)]
    fn load(&mut self, key: &str, px: u32) -> Option<Image> {
        let path = self
            .xdg
            .get_or_insert_with(xdg::Lookup::new)
            .icon(key, px)?;
        if path.extension().is_some_and(|e| e == "svg") {
            // SVGs are drawn at the size they are shown at.
            return Image::load_from_path(&path).ok();
        }
        let (w, h, rgba) = crate::icon::decode_png(&std::fs::read(&path).ok()?)?;
        let buf = crate::view::SharedPixelBuffer::clone_from_slice(&rgba, w, h);
        Some(Image::from_rgba8(buf))
    }

    #[cfg(not(any(windows, unix)))]
    fn load(&mut self, _key: &str, _px: u32) -> Option<Image> {
        None
    }
}

/// Lower-case extension without the dot; empty when there is none.
fn extension(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty() && !ext.is_empty() && ext.len() <= 16 && !ext.contains(' ') =>
        {
            ext.to_lowercase()
        }
        _ => String::new(),
    }
}

#[cfg(windows)]
mod win {
    use std::{ffi::OsStr, mem::zeroed, os::windows::ffi::OsStrExt};

    use windows_sys::Win32::{
        Graphics::Gdi::{
            BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC,
            GetDIBits, GetObjectW, HBITMAP, ReleaseDC,
        },
        Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL},
        UI::{
            Shell::{
                SHDefExtractIconW, SHFILEINFOW, SHGFI_ICON, SHGFI_ICONLOCATION, SHGFI_LARGEICON,
                SHGFI_SMALLICON, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
            },
            WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO},
        },
    };

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    /// The shell's icon for files with this extension ("/" a folder), as straight RGBA:
    /// width, height, pixels.
    pub fn icon(key: &str, px: u32) -> Option<(u32, u32, Vec<u8>)> {
        let (name, attrs) = match key {
            "/" => ("folder".to_string(), FILE_ATTRIBUTE_DIRECTORY),
            "" => ("file".to_string(), FILE_ATTRIBUTE_NORMAL),
            ext => (format!("file.{ext}"), FILE_ATTRIBUTE_NORMAL),
        };
        let name = wide(&name);
        // SAFETY: name is NUL-terminated and the info structs have the size passed. The name
        // Windows writes into szDisplayName is NUL-terminated too. Each icon is checked for
        // null and destroyed once, after its last use.
        unsafe {
            let mut info: SHFILEINFOW = zeroed();
            let size = size_of::<SHFILEINFOW>() as u32;
            // First the icon's file and index, extracted at exactly the size asked for, so
            // it stays sharp at 150 % to 300 %.
            let mut hicon: HICON = std::ptr::null_mut();
            if SHGetFileInfoW(
                name.as_ptr(),
                attrs,
                &mut info,
                size,
                SHGFI_USEFILEATTRIBUTES | SHGFI_ICONLOCATION,
            ) != 0
                && info.szDisplayName[0] != 0
            {
                let mut large: HICON = std::ptr::null_mut();
                let px16 = px.clamp(16, 256);
                if SHDefExtractIconW(
                    info.szDisplayName.as_ptr(),
                    info.iIcon,
                    0,
                    &mut large,
                    std::ptr::null_mut(),
                    px16,
                ) == 0
                {
                    hicon = large;
                }
            }
            // Else the shell's own small (16) or large (32) icon.
            if hicon.is_null() {
                let mut info: SHFILEINFOW = zeroed();
                let which = if px > 16 {
                    SHGFI_LARGEICON
                } else {
                    SHGFI_SMALLICON
                };
                if SHGetFileInfoW(
                    name.as_ptr(),
                    attrs,
                    &mut info,
                    size,
                    SHGFI_USEFILEATTRIBUTES | SHGFI_ICON | which,
                ) == 0
                {
                    return None;
                }
                hicon = info.hIcon;
            }
            if hicon.is_null() {
                return None;
            }
            let out = pixels(hicon);
            DestroyIcon(hicon);
            out
        }
    }

    /// Reads an icon's colour bitmap (32-bit with alpha; old icons get it from the mask).
    ///
    /// # Safety
    /// `hicon` must be an icon that isn't destroyed yet.
    unsafe fn pixels(hicon: HICON) -> Option<(u32, u32, Vec<u8>)> {
        // SAFETY: GetIconInfo makes two bitmaps for us, deleted once below. GetDIBits writes
        // h rows of w 32-bit pixels, which is what buf holds.
        unsafe {
            let mut ii: ICONINFO = zeroed();
            if GetIconInfo(hicon, &mut ii) == 0 {
                return None;
            }
            let read = |bmp: HBITMAP| -> Option<(u32, u32, Vec<u8>)> {
                let mut b: BITMAP = zeroed();
                if bmp.is_null()
                    || GetObjectW(bmp, size_of::<BITMAP>() as i32, &mut b as *mut _ as *mut _) == 0
                {
                    return None;
                }
                // The size comes from another program's icon file: 256 is the largest there is.
                let (w, h) = (b.bmWidth, b.bmHeight);
                if !(1..=1024).contains(&w) || !(1..=2048).contains(&h) {
                    return None;
                }
                let mut bi: BITMAPINFO = zeroed();
                bi.bmiHeader = BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..zeroed()
                };
                let mut buf = vec![0u8; (w * h * 4) as usize];
                let dc = GetDC(std::ptr::null_mut());
                let ok = GetDIBits(
                    dc,
                    bmp,
                    0,
                    h as u32,
                    buf.as_mut_ptr() as *mut _,
                    &mut bi,
                    DIB_RGB_COLORS,
                );
                ReleaseDC(std::ptr::null_mut(), dc);
                (ok != 0).then_some((w as u32, h as u32, buf))
            };
            let colour = read(ii.hbmColor);
            let mask = read(ii.hbmMask);
            DeleteObject(ii.hbmColor);
            DeleteObject(ii.hbmMask);
            let (w, h, mut px) = colour?;
            let has_alpha = px.chunks_exact(4).any(|p| p[3] != 0);
            for (i, p) in px.chunks_exact_mut(4).enumerate() {
                p.swap(0, 2); // BGRA → RGBA
                if !has_alpha {
                    // AND mask: white where transparent.
                    let opaque = mask
                        .as_ref()
                        .is_none_or(|(_, _, m)| m.get(i * 4).is_some_and(|&v| v == 0));
                    p[3] = if opaque { 255 } else { 0 };
                }
            }
            Some((w, h, px))
        }
    }
}

#[cfg(unix)]
mod xdg {
    use std::{
        collections::HashMap,
        path::{Path, PathBuf},
    };

    pub struct Lookup {
        /// `*.ext` patterns from `mime/globs2`: extension → (weight, MIME type).
        globs: HashMap<String, (u32, String)>,
        /// MIME type → generic icon name (`mime/generic-icons`) and own icon (`mime/icons`).
        generic: HashMap<String, String>,
        named: HashMap<String, String>,
        /// Folders that hold icon themes, most important first.
        bases: Vec<PathBuf>,
        /// Theme names to look in, in order: the user's, what it inherits, then fallbacks.
        themes: Vec<Theme>,
    }

    struct Theme {
        root: Vec<PathBuf>,
        dirs: Vec<Dir>,
    }

    struct Dir {
        path: String,
        size: u32,
        min: u32,
        max: u32,
        scalable: bool,
    }

    impl Dir {
        /// How far the folder's icons are from `px` (0 when they fit).
        fn distance(&self, px: u32) -> u32 {
            self.min.saturating_sub(px) + px.saturating_sub(self.max)
        }
    }

    fn data_dirs() -> Vec<PathBuf> {
        let mut out = Vec::new();
        match std::env::var_os("XDG_DATA_HOME") {
            Some(d) if !d.is_empty() => out.push(PathBuf::from(d)),
            _ => {
                if let Some(h) = std::env::var_os("HOME") {
                    out.push(Path::new(&h).join(".local/share"));
                }
            }
        }
        let dirs = std::env::var("XDG_DATA_DIRS")
            .ok()
            .filter(|d| !d.is_empty());
        let dirs = dirs.as_deref().unwrap_or("/usr/local/share:/usr/share");
        out.extend(dirs.split(':').filter(|d| !d.is_empty()).map(PathBuf::from));
        out
    }

    /// The desktop's icon theme: GNOME and its relatives through gsettings, KDE in kdeglobals.
    fn user_theme() -> Option<String> {
        let gs = std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "icon-theme"])
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .trim()
                    .trim_matches('\'')
                    .to_string()
            })
            .filter(|t| !t.is_empty());
        if gs.is_some() {
            return gs;
        }
        let home = std::env::var_os("HOME")?;
        let text = std::fs::read_to_string(Path::new(&home).join(".config/kdeglobals")).ok()?;
        let mut in_icons = false;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                in_icons = line == "[Icons]";
            } else if in_icons && let Some(v) = line.strip_prefix("Theme=") {
                return Some(v.trim().to_string());
            }
        }
        None
    }

    impl Lookup {
        pub fn new() -> Self {
            let data = data_dirs();
            let mut globs: HashMap<String, (u32, String)> = HashMap::new();
            let mut generic = HashMap::new();
            let mut named = HashMap::new();
            // Earlier folders win, so read them last.
            for d in data.iter().rev() {
                if let Ok(text) = std::fs::read_to_string(d.join("mime/globs2")) {
                    for line in text.lines().filter(|l| !l.starts_with('#')) {
                        let mut parts = line.split(':');
                        let (Some(w), Some(mime), Some(pat)) =
                            (parts.next(), parts.next(), parts.next())
                        else {
                            continue;
                        };
                        let Some(ext) = pat.strip_prefix("*.") else {
                            continue;
                        };
                        if ext.contains(['*', '?', '[']) {
                            continue;
                        }
                        let w: u32 = w.parse().unwrap_or(50);
                        let ext = ext.to_lowercase();
                        if globs.get(&ext).is_none_or(|(old, _)| w > *old) {
                            globs.insert(ext, (w, mime.to_string()));
                        }
                    }
                }
                for (file, map) in [
                    ("mime/generic-icons", &mut generic),
                    ("mime/icons", &mut named),
                ] {
                    if let Ok(text) = std::fs::read_to_string(d.join(file)) {
                        for (mime, icon) in text.lines().filter_map(|l| l.split_once(':')) {
                            map.insert(mime.to_string(), icon.to_string());
                        }
                    }
                }
            }

            let mut bases = Vec::new();
            if let Some(h) = std::env::var_os("HOME") {
                bases.push(Path::new(&h).join(".icons"));
            }
            bases.extend(data.iter().map(|d| d.join("icons")));
            bases.push(PathBuf::from("/usr/share/pixmaps"));

            let mut lookup = Self {
                globs,
                generic,
                named,
                bases,
                themes: Vec::new(),
            };
            let mut names = Vec::new();
            if let Some(t) = user_theme() {
                lookup.collect_themes(&t, &mut names);
            }
            // hicolor is the spec's last stop; it has few MIME icons, so Adwaita comes first.
            for t in ["Adwaita", "hicolor"] {
                lookup.collect_themes(t, &mut names);
            }
            lookup
        }

        /// Adds a theme and, depth first, the themes it inherits.
        fn collect_themes(&mut self, name: &str, seen: &mut Vec<String>) {
            if seen.iter().any(|s| s == name) || seen.len() > 12 {
                return;
            }
            seen.push(name.to_string());
            let roots: Vec<PathBuf> = self
                .bases
                .iter()
                .map(|b| b.join(name))
                .filter(|p| p.is_dir())
                .collect();
            let Some(index) = roots
                .iter()
                .find_map(|r| std::fs::read_to_string(r.join("index.theme")).ok())
            else {
                return;
            };
            let (dirs, inherits) = parse_index(&index);
            self.themes.push(Theme { root: roots, dirs });
            for parent in inherits {
                self.collect_themes(&parent, seen);
            }
        }

        /// Icon names to try for a cache key (see `FileIcons::get`), best first.
        fn names(&self, key: &str) -> Vec<String> {
            if key == "/" {
                return vec!["folder".into(), "inode-directory".into()];
            }
            let mut out = Vec::new();
            if let Some((_, mime)) = self.globs.get(key) {
                if let Some(n) = self.named.get(mime) {
                    out.push(n.clone());
                }
                out.push(mime.replace('/', "-"));
                if let Some(g) = self.generic.get(mime) {
                    out.push(g.clone());
                }
                if let Some((media, _)) = mime.split_once('/') {
                    out.push(format!("{media}-x-generic"));
                }
            }
            out.extend([
                "text-x-generic".into(),
                "application-x-generic".into(),
                "unknown".into(),
            ]);
            out
        }

        pub fn icon(&self, key: &str, px: u32) -> Option<PathBuf> {
            let names = self.names(key);
            // Each name through every theme before the next, more generic name.
            for name in &names {
                for theme in &self.themes {
                    if let Some(p) = find_in(theme, name, px) {
                        return Some(p);
                    }
                }
            }
            None
        }
    }

    /// The theme's file for `name` at the size nearest `px` (an exact fit first).
    fn find_in(theme: &Theme, name: &str, px: u32) -> Option<PathBuf> {
        let mut best: Option<(u32, bool, PathBuf)> = None;
        for dir in &theme.dirs {
            let d = dir.distance(px);
            if best.as_ref().is_some_and(|(bd, _, _)| *bd < d) {
                continue;
            }
            for root in &theme.root {
                for ext in ["svg", "png"] {
                    let p = root.join(&dir.path).join(format!("{name}.{ext}"));
                    if p.is_file() {
                        // Same distance: prefer a bitmap drawn for that size over scaling.
                        let better = match &best {
                            None => true,
                            Some((bd, bs, _)) => d < *bd || (d == *bd && *bs && !dir.scalable),
                        };
                        if better {
                            best = Some((d, dir.scalable, p));
                        }
                    }
                }
            }
        }
        best.map(|(_, _, p)| p)
    }

    /// Folders (with their sizes) and inherited themes from an `index.theme`.
    fn parse_index(text: &str) -> (Vec<Dir>, Vec<String>) {
        let mut listed: Vec<String> = Vec::new();
        let mut inherits = Vec::new();
        let mut sections: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut current = String::new();
        for line in text.lines().map(str::trim) {
            if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                current = s.to_string();
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            if current == "Icon Theme" {
                match k {
                    "Directories" | "ScaledDirectories" => listed.extend(
                        v.split(',')
                            .map(str::trim)
                            .filter(|d| !d.is_empty())
                            .map(String::from),
                    ),
                    "Inherits" => inherits.extend(
                        v.split(',')
                            .map(str::trim)
                            .filter(|d| !d.is_empty())
                            .map(String::from),
                    ),
                    _ => {}
                }
            } else {
                sections
                    .entry(current.clone())
                    .or_default()
                    .insert(k.to_string(), v.to_string());
            }
        }
        let dirs = listed
            .into_iter()
            .filter_map(|path| {
                let s = sections.get(&path)?;
                let num = |k: &str| s.get(k).and_then(|v| v.parse::<u32>().ok());
                let size = num("Size")?;
                let scale = num("Scale").unwrap_or(1).max(1);
                let kind = s.get("Type").map(String::as_str).unwrap_or("Threshold");
                let threshold = num("Threshold").unwrap_or(2);
                let (min, max) = match kind {
                    "Fixed" => (size, size),
                    "Scalable" => (
                        num("MinSize").unwrap_or(size),
                        num("MaxSize").unwrap_or(size),
                    ),
                    _ => (size.saturating_sub(threshold), size + threshold),
                };
                Some(Dir {
                    path,
                    size: size * scale,
                    min: min * scale,
                    max: max * scale,
                    scalable: kind == "Scalable",
                })
            })
            .filter(|d| d.size > 0)
            .collect();
        (dirs, inherits)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn index_sizes_and_inherits() {
            let (dirs, inherits) = parse_index(
                "[Icon Theme]\nName=Moonforge\nInherits=hicolor\nDirectories=16x16/mimetypes,scalable/mimetypes,48x48/places\n\n\
                 [16x16/mimetypes]\nSize=16\nType=Fixed\n\n[scalable/mimetypes]\nSize=128\nMinSize=8\nMaxSize=512\nType=Scalable\n\n\
                 [48x48/places]\nSize=48\n",
            );
            assert_eq!(inherits, ["hicolor"]);
            assert_eq!(dirs.len(), 3);
            assert_eq!(dirs[0].distance(16), 0);
            assert_eq!(dirs[0].distance(32), 16);
            assert_eq!(dirs[1].distance(32), 0);
            assert_eq!((dirs[2].min, dirs[2].max), (46, 50));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions() {
        assert_eq!(extension("Moonforge OS 25.04 desktop amd64.iso"), "iso");
        assert_eq!(extension("Starfall.FLAC"), "flac");
        assert_eq!(extension("Kestrel"), "");
        assert_eq!(extension(".hidden"), "");
        assert_eq!(extension("Mirelle v3. final draft"), "");
    }
}
