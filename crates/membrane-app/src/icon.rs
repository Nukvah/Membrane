//! The app icons, built by `tools/icon/make_icons.py` and embedded in the binary.
//! `App` is the M on its dark square (window, About bar, Linux menu entry); `Tray` is the
//! glass M alone, for the tray. Each comes in a few pre-scaled sizes; only the one asked
//! for is decoded.

#[derive(Clone, Copy)]
pub enum Kind {
    App,
    Tray,
}

const APP: &[(u32, &[u8])] = &[
    (16, include_bytes!("../data/icon/app-16.png")),
    (20, include_bytes!("../data/icon/app-20.png")),
    (24, include_bytes!("../data/icon/app-24.png")),
    (32, include_bytes!("../data/icon/app-32.png")),
    (40, include_bytes!("../data/icon/app-40.png")),
    (48, include_bytes!("../data/icon/app-48.png")),
    (64, include_bytes!("../data/icon/app-64.png")),
    (128, include_bytes!("../data/icon/app-128.png")),
    (256, include_bytes!("../data/icon/app-256.png")),
];

const TRAY: &[(u32, &[u8])] = &[
    (16, include_bytes!("../data/icon/tray-16.png")),
    (20, include_bytes!("../data/icon/tray-20.png")),
    (22, include_bytes!("../data/icon/tray-22.png")),
    (24, include_bytes!("../data/icon/tray-24.png")),
    (32, include_bytes!("../data/icon/tray-32.png")),
    (40, include_bytes!("../data/icon/tray-40.png")),
    (48, include_bytes!("../data/icon/tray-48.png")),
    (64, include_bytes!("../data/icon/tray-64.png")),
];

/// PNG file bytes of the smallest stored size that is at least `size` (else the largest),
/// with that size.
pub fn png(kind: Kind, size: u32) -> (u32, &'static [u8]) {
    let table = match kind {
        Kind::App => APP,
        Kind::Tray => TRAY,
    };
    *table.iter().find(|(s, _)| *s >= size).unwrap_or(&table[table.len() - 1])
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
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    match info.color_type {
        png::ColorType::Rgba => Some(buf),
        png::ColorType::Rgb => Some(buf.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_decodes_at_its_size() {
        for (kind, table) in [(Kind::App, APP), (Kind::Tray, TRAY)] {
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
        assert_eq!(png(Kind::Tray, 22).0, 22);
        assert_eq!(png(Kind::App, 1000).0, 256);
    }
}
