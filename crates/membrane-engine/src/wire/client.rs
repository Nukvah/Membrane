//! The peer's client name for the Peers tab: what the peer calls itself in
//! the extension handshake, or else what its peer id says.

/// Cleans up the name from the extension handshake ("v"): printable text, at most 64
/// characters. None if nothing is left.
pub(super) fn from_handshake(v: &[u8]) -> Option<String> {
    let s: String = String::from_utf8_lossy(v)
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect();
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

/// Azureus-style codes ("-qB5120-") of the clients met most often.
const AZUREUS: &[(&[u8; 2], &str)] = &[
    (b"qB", "qBittorrent"),
    (b"TR", "Transmission"),
    (b"UT", "µTorrent"),
    (b"UM", "µTorrent Mac"),
    (b"UW", "µTorrent Web"),
    (b"LT", "libtorrent"),
    (b"lt", "rTorrent"),
    (b"DE", "Deluge"),
    (b"BI", "BiglyBT"),
    (b"AZ", "Vuze"),
    (b"BT", "BitTorrent"),
    (b"BC", "BitComet"),
    (b"KT", "KTorrent"),
    (b"FD", "Free Download Manager"),
    (b"XL", "Xunlei"),
    (b"SD", "Thunder"),
    (b"TL", "Tribler"),
    (b"WW", "WebTorrent"),
    (b"WD", "WebTorrent Desktop"),
    (b"PI", "PicoTorrent"),
    (b"FW", "FrostWire"),
    (b"rQ", "rqbit"),
    (b"MB", "Membrane"),
];

/// One version character: 0–9, then A–Z for 10–35.
fn digit(c: u8) -> Option<u32> {
    match c {
        b'0'..=b'9' => Some(u32::from(c - b'0')),
        b'A'..=b'Z' => Some(u32::from(c - b'A') + 10),
        _ => None,
    }
}

/// The client from its peer id: Azureus style ("-qB5120-…" is "qBittorrent 5.1.2") or
/// Mainline style ("M7-4-3--…" is "BitTorrent 7.4.3"). An unknown Azureus code shows as
/// itself ("ZZ 1.0.0"). None for anything else.
pub(super) fn from_peer_id(id: &[u8; 20]) -> Option<String> {
    if id[0] == b'-' && id[7] == b'-' && id[1..3].iter().all(u8::is_ascii_alphanumeric) {
        let code = [id[1], id[2]];
        let v: Vec<u32> = id[3..6].iter().map(|&c| digit(c)).collect::<Option<_>>()?;
        let name = AZUREUS.iter().find(|(c, _)| **c == code).map_or_else(
            || String::from_utf8_lossy(&code).into_owned(),
            |(_, n)| (*n).to_owned(),
        );
        return Some(format!("{name} {}.{}.{}", v[0], v[1], v[2]));
    }
    // Mainline: a letter, then up to three numbers between dashes.
    if id[0] == b'M' {
        let rest = std::str::from_utf8(&id[1..8]).ok()?;
        let parts: Vec<&str> = rest.split('-').filter(|p| !p.is_empty()).collect();
        if (1..=3).contains(&parts.len())
            && parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit()))
        {
            return Some(format!("BitTorrent {}", parts.join(".")));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(prefix: &[u8]) -> [u8; 20] {
        let mut id = *b"xxxxxxxxxxxxxxxxxxxx";
        id[..prefix.len()].copy_from_slice(prefix);
        id
    }

    #[test]
    fn known_clients_by_peer_id() {
        assert_eq!(
            from_peer_id(&id(b"-qB5120-")).as_deref(),
            Some("qBittorrent 5.1.2")
        );
        assert_eq!(
            from_peer_id(&id(b"-TR4140-")).as_deref(),
            Some("Transmission 4.1.4")
        );
        assert_eq!(
            from_peer_id(&id(b"-UT355W-")).as_deref(),
            Some("µTorrent 3.5.5")
        );
        assert_eq!(
            from_peer_id(&id(b"-LT2090-")).as_deref(),
            Some("libtorrent 2.0.9")
        );
        assert_eq!(
            from_peer_id(&id(b"-DE2A00-")).as_deref(),
            Some("Deluge 2.10.0")
        );
        assert_eq!(
            from_peer_id(&id(b"M7-4-3--")).as_deref(),
            Some("BitTorrent 7.4.3")
        );
        assert_eq!(
            from_peer_id(&id(b"-MB0100-")).as_deref(),
            Some("Membrane 0.1.0")
        );
    }

    #[test]
    fn unknown_or_odd_peer_ids() {
        assert_eq!(from_peer_id(&id(b"-ZZ1000-")).as_deref(), Some("ZZ 1.0.0"));
        assert_eq!(from_peer_id(&id(b"-qB5!20-")), None);
        assert_eq!(from_peer_id(&id(b"Starfall-peer-id")), None);
        assert_eq!(from_peer_id(&[0u8; 20]), None);
        assert_eq!(from_peer_id(&id(b"Mx-4-3--")), None);
    }

    #[test]
    fn handshake_names_are_cleaned() {
        assert_eq!(
            from_handshake(b"  Moonforge 2.1 ").as_deref(),
            Some("Moonforge 2.1")
        );
        assert_eq!(
            from_handshake(b"Moon\nforge\x07").as_deref(),
            Some("Moonforge")
        );
        assert_eq!(from_handshake(b"   "), None);
        assert_eq!(from_handshake(&[b'a'; 200]).map(|s| s.len()), Some(64));
    }
}
