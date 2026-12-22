//! What a torrent is: info hashes, .torrent files (v1, v2 and hybrid), magnet links, piece
//! and block lengths, SHA-1, SHA-256, Merkle trees and peer ids.

mod create;
mod disk_name;
mod files;
pub(crate) mod hashes;
mod id;
mod lengths;
mod magnet;
pub mod merkle;
mod piece_hash;
pub mod sha1;
pub mod sha256;
mod torrent;
#[cfg(test)]
mod v2_tests;

pub use create::{CreateTorrentOptions, CreateTorrentResult, TorrentVersion, create_torrent};
pub use disk_name::disk_name;
pub use files::{FileInfo, FileInfos};
pub use hashes::{HashRequest, LayersWanted, MAX_HASHES, with_piece_layers};
pub use id::{Id20, Id32};
pub use lengths::{CHUNK_SIZE, ChunkInfo, Lengths, PieceInfo, ValidPieceIndex};
pub use magnet::Magnet;
pub use piece_hash::{PieceHasher, PieceVerdict};
pub use torrent::{
    AroundInfo, FileDetails, FileDetailsAttrs, FileDetailsExt, FileName, PieceLayers, TorrentFile,
    TorrentInfo, torrent_from_bytes,
};

#[derive(Debug, thiserror::Error)]
pub enum MetaError {
    #[error(transparent)]
    Bencode(#[from] crate::bencode::DecodeError),
    #[error("a torrent's info must be a dictionary")]
    NotADict,
    #[error("torrent has no {0:?}")]
    Missing(&'static str),
    #[error("torrent has a bad {0:?}")]
    BadField(&'static str),
    #[error("torrent can't be both in single and multi-file mode")]
    BothSingleAndMulti,
    #[error("no files in torrent")]
    NoFiles,
    #[error("torrent has a file with no name")]
    FileNoName,
    #[error("path traversal detected, \"..\" in filename")]
    PathTraversal,
    #[error("suspicious separator in filename")]
    SeparatorInName,
    #[error("the paths of the torrent's files are too long")]
    PathsTooLong,
    #[error("duplicate filenames in torrent")]
    DuplicateFilenames,
    #[error("torrent with 0 length is useless")]
    ZeroLength,
    #[error("bad piece length {0}")]
    BadPieceLength(u32),
    #[error("torrent is too large")]
    TooManyPieces,
    #[error("torrent has meta version {0}, which Membrane doesn't know")]
    UnknownVersion(i64),
    #[error("torrent's v1 and v2 parts describe different files")]
    HybridMismatch,
    #[error("torrent's piece layer for {0:?} doesn't match its file")]
    BadPieceLayer(String),
}

/// An Azureus-style peer id: "-", two letters, four version digits, "-", twelve random bytes.
pub fn generate_azureus_style(client: [u8; 2], version: (u8, u8, u8, u8)) -> Id20 {
    const DIGITS: &[u8; 36] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let d = |n: u8| DIGITS[n.min(35) as usize];
    let mut id = [0u8; 20];
    id[..8].copy_from_slice(&[
        b'-',
        client[0],
        client[1],
        d(version.0),
        d(version.1),
        d(version.2),
        d(version.3),
        b'-',
    ]);
    rand::fill(&mut id[8..]);
    Id20(id)
}

/// "XY 1.2.3.0" for an Azureus-style peer id, for logs.
pub fn describe_peer_id(id: &Id20) -> Option<String> {
    let p = &id.0;
    if p[0] != b'-' || p[7] != b'-' || !p[1..7].iter().all(u8::is_ascii_alphanumeric) {
        return None;
    }
    let digit = |c: u8| char::from(c).to_digit(36).unwrap_or(0);
    Some(format!(
        "{} {}.{}.{}.{}",
        String::from_utf8_lossy(&p[1..3]),
        digit(p[3]),
        digit(p[4]),
        digit(p[5]),
        digit(p[6])
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_ids() {
        let id = generate_azureus_style(*b"MB", (0, 1, 1, 0));
        assert_eq!(&id.0[..8], b"-MB0110-");
        assert_eq!(describe_peer_id(&id).as_deref(), Some("MB 0.1.1.0"));
        assert_eq!(describe_peer_id(&Id20([b'x'; 20])), None);
    }
}
