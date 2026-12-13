//! The app icons, built by `tools/icon/make_icons.py` and embedded in the binary.
//! `App` is the M on its dark squircle (window, in-app logo, Linux menu entry); the tray
//! uses the M alone, black on light taskbars and white on dark ones (the black one is also
//! the sidebar's mark). Each comes in a few pre-scaled sizes; only the one asked for is
//! decoded.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    App,
    // Also the sidebar's mark next to the app name.
    TrayBlack,
    TrayWhite,
}

macro_rules! sizes {
    ($prefix:literal: $($s:literal),*) => {
        &[$(($s, include_bytes!(concat!("../data/icon/", $prefix, "-", stringify!($s), ".png")))),*]
    };
}

const APP: &[(u32, &[u8])] = sizes!("app": 16, 20, 24, 32, 40, 48, 56, 64, 80, 96, 128, 256);
const TRAY_BLACK: &[(u32, &[u8])] =
    sizes!("tray-black": 16, 20, 22, 24, 32, 40, 48, 64, 80, 96, 128, 192);
const TRAY_WHITE: &[(u32, &[u8])] =
    sizes!("tray-white": 16, 20, 22, 24, 32, 40, 48, 64, 80, 96, 128, 192);

/// PNG file bytes of the smallest stored size that is at least `size` (else the largest),
/// with that size.
pub fn png(kind: Kind, size: u32) -> (u32, &'static [u8]) {
    let table = match kind {
        Kind::App => APP,
        Kind::TrayBlack => TRAY_BLACK,
        Kind::TrayWhite => TRAY_WHITE,
    };
    *table
        .iter()
        .find(|(s, _)| *s >= size)
        .unwrap_or(&table[table.len() - 1])
}

/// Straight RGBA pixels of the icon closest to `size` (see `png`), and their edge length.
pub fn rgba(kind: Kind, size: u32) -> (u32, Vec<u8>) {
    let (s, bytes) = png(kind, size);
    match decode(bytes) {
        Some(px) => (s, px),
        // Can't happen with the files built in; a blank icon beats a crash.
        None => (s, vec![0; (s * s * 4) as usize]),
    }
}

fn decode(bytes: &[u8]) -> Option<Vec<u8>> {
    decode_png(bytes).map(|(_, _, px)| px)
}

/// Any 8-bit RGB or RGBA PNG as straight RGBA, with its width and height.
pub fn decode_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let px = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        _ => return None,
    };
    Some((info.width, info.height, px))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_decodes_at_its_size() {
        for (kind, table) in [
            (Kind::App, APP),
            (Kind::TrayBlack, TRAY_BLACK),
            (Kind::TrayWhite, TRAY_WHITE),
        ] {
            for &(s, _) in table {
                let (got, px) = rgba(kind, s);
                assert_eq!(got, s);
                assert_eq!(px.len(), (s * s * 4) as usize);
                assert!(px.chunks_exact(4).any(|p| p[3] > 0));
            }
        }
    }

    #[test]
    fn picks_the_next_size_up() {
        assert_eq!(png(Kind::App, 30).0, 32);
        assert_eq!(png(Kind::TrayWhite, 22).0, 22);
        assert_eq!(png(Kind::App, 1000).0, 256);
    }
}
