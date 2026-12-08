//! Drag and drop under Wayland.
//!
//! winit reports dropped files on Windows, macOS and X11, but not under Wayland. There the
//! clipboard Slint uses (smithay-clipboard, vendored) takes drops on its data device and hands
//! them over here: see `vendor/README.md`. Without a Wayland window nothing arrives.
//!
//! Accepted: `text/uri-list` (file managers drop files as `file://` lines, browsers drop links
//! the same way, so a magnet link dragged from a page works too), else plain text.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

/// Best first.
const MIME_TYPES: &[&str] = &[
    "text/uri-list",
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
];

/// What the window is told.
pub enum Event {
    /// Something we can take is over the window (true), or it left (false).
    Hover(bool),
    /// Dropped: local files, and other lines such as magnet or http links.
    Dropped {
        files: Vec<PathBuf>,
        links: Vec<String>,
    },
}

/// Hands drops to `on_drop`, from another thread.
pub fn listen(on_drop: impl Fn(Event) + Send + Sync + 'static) {
    use smithay_clipboard::dnd::{DropEvent, set_drop_handler};
    set_drop_handler(MIME_TYPES, move |event| match event {
        DropEvent::Hover(on) => on_drop(Event::Hover(on)),
        DropEvent::Dropped { mime_type, data } => {
            let (files, links) = parse(&mime_type, &data);
            on_drop(Event::Dropped { files, links });
        }
    });
}

/// Splits what was dropped into local files and other lines (magnet or http links).
fn parse(mime: &str, data: &[u8]) -> (Vec<PathBuf>, Vec<String>) {
    let text = String::from_utf8_lossy(data);
    let uri_list = mime == "text/uri-list";
    let mut files = Vec::new();
    let mut links = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || (uri_list && line.starts_with('#')) {
            continue;
        }
        if let Some(path) = file_uri_path(line) {
            files.push(path);
        } else if !uri_list && line.starts_with('/') {
            files.push(PathBuf::from(line));
        } else {
            links.push(line.to_owned());
        }
    }
    (files, links)
}

/// `file:///home/a%20b.torrent` (or `file://host/…`, `file:/…`) as a path.
fn file_uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri
        .get(..5)
        .filter(|s| s.eq_ignore_ascii_case("file:"))
        .map(|_| &uri[5..])?;
    let path = match rest.strip_prefix("//") {
        Some(host_and_path) => &host_and_path[host_and_path.find('/')?..],
        None if rest.starts_with('/') => rest,
        None => return None,
    };
    Some(PathBuf::from(OsString::from_vec(percent_decode(path))))
}

fn percent_decode(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && let (Some(h), Some(l)) = (
                bytes.get(i + 1).and_then(|&b| hex(b)),
                bytes.get(i + 2).and_then(|&b| hex(b)),
            )
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_list_files_and_links() {
        let data = b"# from the file manager\r\nfile:///home/mirelle/Starfall%20Vol.%201.torrent\r\nfile://localhost/tmp/Moonforge.torrent\r\nmagnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567\r\n";
        let (files, links) = parse("text/uri-list", data);
        assert_eq!(
            files,
            [
                PathBuf::from("/home/mirelle/Starfall Vol. 1.torrent"),
                PathBuf::from("/tmp/Moonforge.torrent")
            ]
        );
        assert_eq!(
            links,
            ["magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567"]
        );
    }

    #[test]
    fn plain_text_paths_and_links() {
        let (files, links) = parse(
            "text/plain",
            b"/tmp/a.torrent\nhttps://example.org/b.torrent\n",
        );
        assert_eq!(files, [PathBuf::from("/tmp/a.torrent")]);
        assert_eq!(links, ["https://example.org/b.torrent"]);
    }

    #[test]
    fn file_uris() {
        assert_eq!(file_uri_path("FILE:/x/y"), Some(PathBuf::from("/x/y")));
        assert_eq!(file_uri_path("file:relative"), None);
        assert_eq!(file_uri_path("magnet:?xt"), None);
        // Bytes that are not UTF-8 stay as they are; a stray % is kept.
        assert_eq!(
            file_uri_path("file:///t/%E9t%C3%A9%zz"),
            Some(PathBuf::from(OsString::from_vec(
                b"/t/\xe9t\xc3\xa9%zz".to_vec()
            )))
        );
    }
}
