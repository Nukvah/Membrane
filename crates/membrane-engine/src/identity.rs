//! How Membrane introduces itself: "Membrane x.y.z" to peers (extension handshake "v")
//! and trackers (HTTP User-Agent), and a "-MBxyz0-" peer id.

use crate::meta::{Id20, generate_azureus_style};

/// The two letters of Membrane's Azureus-style peer id ("-MB0100-…" for 0.1.0). No other
/// known client uses them (checked against the libtorrent, Transmission and WebTorrent lists).
pub const PEER_ID_CODE: [u8; 2] = *b"MB";

/// What the client calls itself when the app doesn't say: the engine crate's version.
pub const fn client_name_and_version() -> &'static str {
    concat!("Membrane ", env!("CARGO_PKG_VERSION"))
}

/// What the client calls itself to peers (extension handshake "v") and trackers (HTTP
/// User-Agent) for an app version like "0.1.0".
pub fn client_name_for(version: &str) -> String {
    format!("Membrane {version}")
}

/// The version in a name made by [`client_name_for`] ("Membrane 0.1.0" → "0.1.0").
pub fn version_of(name: &str) -> String {
    name.strip_prefix("Membrane ").unwrap_or(name).to_owned()
}

/// A fresh peer id for an app version like "0.1.0": "-MB0100-" and twelve random bytes.
/// Each part above 35 shows as 35 (Z), the highest one version digit can hold.
pub fn peer_id_for(version: &str) -> Id20 {
    let mut parts = version
        .split(['.', '-', '+'])
        .map(|p| p.parse::<u8>().map_or(0, |n| n.min(35)));
    let mut next = || parts.next().unwrap_or(0);
    let v = (next(), next(), next(), next());
    generate_azureus_style(PEER_ID_CODE, v)
}

#[cfg(test)]
mod identity_tests {
    use super::*;

    #[test]
    fn peer_id_carries_membrane_and_its_version() {
        assert_eq!(&peer_id_for("0.1.0").0[..8], b"-MB0100-");
        assert_eq!(&peer_id_for("1.12.3").0[..8], b"-MB1C30-");
        assert_eq!(&peer_id_for("2.0.0-beta").0[..8], b"-MB2000-");
        assert_eq!(&peer_id_for("200.0.0").0[..8], b"-MBZ000-");
        assert_ne!(peer_id_for("0.1.0"), peer_id_for("0.1.0"));
        assert_eq!(client_name_for("0.1.0"), "Membrane 0.1.0");
        assert!(client_name_and_version().starts_with("Membrane "));
    }
}
