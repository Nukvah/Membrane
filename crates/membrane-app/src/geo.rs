//! Country of an IP address and its flag, from tables bundled in the binary
//! (see data/README.md). Both are read in place: nothing is unpacked up front, and
//! a lookup touches a few pages of the table.

use std::net::IpAddr;

static IP_TABLE: &[u8] = include_bytes!("../data/ip-country.bin");
static FLAGS: &[u8] = include_bytes!("../data/flags.bin");

/// Two-letter country code, upper case.
pub type Country = [u8; 2];

struct Table {
    starts: &'static [u8],
    codes: &'static [u8],
}

impl Table {
    fn len(&self) -> usize {
        self.codes.len()
    }

    fn start(&self, i: usize) -> u32 {
        u32::from_le_bytes(self.starts[i * 4..i * 4 + 4].try_into().unwrap())
    }

    fn find(&self, key: u32) -> Option<u8> {
        // Last range whose start is <= key.
        let (mut lo, mut hi) = (0, self.len());
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.start(mid) <= key {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let i = lo.checked_sub(1)?;
        Some(self.codes[i]).filter(|&c| c != 255)
    }
}

struct IpTable {
    countries: &'static [u8],
    v4: Table,
    v6: Table,
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn ip_table() -> &'static IpTable {
    static T: std::sync::OnceLock<IpTable> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let b = IP_TABLE;
        assert_eq!(&b[..5], b"MBIP1", "bad ip-country.bin");
        let n = u16::from_le_bytes([b[5], b[6]]) as usize;
        let mut at = 7;
        let countries = &b[at..at + n * 2];
        at += n * 2;
        let mut table = || {
            let len = u32_at(b, at) as usize;
            at += 4;
            let starts = &b[at..at + len * 4];
            at += len * 4;
            let codes = &b[at..at + len];
            at += len;
            Table { starts, codes }
        };
        let v4 = table();
        let v6 = table();
        IpTable { countries, v4, v6 }
    })
}

pub fn country(ip: IpAddr) -> Option<Country> {
    let t = ip_table();
    let ip = match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
        v4 => v4,
    };
    let idx = match ip {
        IpAddr::V4(v4) => t.v4.find(u32::from(v4))?,
        IpAddr::V6(v6) => t.v6.find((u128::from(v6) >> 96) as u32)?,
    } as usize;
    t.countries
        .get(idx * 2..idx * 2 + 2)
        .map(|c| [c[0], c[1]])
}

/// The flag as a 42×28 PNG (21×14 at 2x), if there is one.
pub fn flag_png(code: Country) -> Option<&'static [u8]> {
    let b = FLAGS;
    if b.get(..5)? != b"MBFL1" {
        return None;
    }
    let n = u16::from_le_bytes([b[5], b[6]]) as usize;
    // Entries are sorted by code.
    let entry = |i: usize| &b[7 + i * 10..7 + i * 10 + 10];
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let e = entry(mid);
        match [e[0], e[1]].cmp(&code) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => {
                let off = u32_at(e, 2) as usize;
                let len = u32_at(e, 6) as usize;
                return b.get(off..off + len);
            }
        }
    }
    None
}

/// Decodes a flag into a Slint image.
pub fn flag_image(code: Country) -> Option<slint::Image> {
    let data = flag_png(code)?;
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &buf[..info.buffer_size()],
        info.width,
        info.height,
    );
    Some(slint::Image::from_rgba8(pixels))
}

pub fn code_str(code: Country) -> String {
    String::from_utf8_lossy(&code).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_up_countries() {
        // Documentation and private ranges belong to no country.
        assert_eq!(country("192.168.1.10".parse().unwrap()), None);
        assert_eq!(country("10.1.2.3".parse().unwrap()), None);
        // 1.0.0.0/24 is APNIC's (Australia), a long-standing assignment.
        assert_eq!(country("1.0.0.1".parse().unwrap()), Some(*b"AU"));
        // Mapped IPv4 in IPv6 resolves like IPv4.
        assert_eq!(country("::ffff:1.0.0.1".parse().unwrap()), Some(*b"AU"));
        // 2001:200::/32 is WIDE, Japan.
        assert_eq!(country("2001:200::1".parse().unwrap()), Some(*b"JP"));
    }

    #[test]
    fn decodes_flags() {
        let img = flag_image(*b"HU").expect("flag");
        assert_eq!((img.size().width, img.size().height), (42, 28));
        assert!(flag_png(*b"ZZ").is_none());
    }
}
