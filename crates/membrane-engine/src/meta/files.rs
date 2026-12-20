//! A torrent's files as the engine uses them: where each sits in the torrent's bytes and
//! which pieces it spans.

use std::ops::Range;
use std::path::PathBuf;

use super::FileDetailsAttrs;

#[derive(Debug, Clone)]
pub struct FileInfo {
    /// The path inside the torrent's folder.
    pub relative_filename: PathBuf,
    /// Where the file starts in the torrent's bytes.
    pub offset_in_torrent: u64,
    /// The pieces holding any of its bytes.
    pub piece_range: Range<u32>,
    pub attrs: FileDetailsAttrs,
    pub len: u64,
}

/// Shared between the metadata and the storage, so the list is kept once.
pub type FileInfos = std::sync::Arc<[FileInfo]>;

impl FileInfo {
    pub fn piece_range_usize(&self) -> Range<usize> {
        self.piece_range.start as usize..self.piece_range.end as usize
    }
}
