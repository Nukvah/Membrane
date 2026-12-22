//! Reading and writing a torrent's bytes across its files, and hashing its pieces.
//! Padding files are never touched: they read as zeros and writes to them are dropped.

use anyhow::{Context, bail};
use tracing::warn;

use crate::meta::{ChunkInfo, FileInfo, PieceVerdict, TorrentInfo, ValidPieceIndex};
use crate::storage::TorrentStorage;
use crate::wire::msg::{Piece, Split};

/// The torrent's files seen as one run of bytes.
pub(crate) struct FileOps<'a> {
    info: &'a TorrentInfo,
    files: &'a dyn TorrentStorage,
    file_infos: &'a [FileInfo],
}

/// The parts of `len` bytes at `offset` in the torrent: file index, file, offset in the
/// file and length. A part never starts at a file's end, so a block that begins where a
/// file ends doesn't touch that file.
fn spans(
    file_infos: &[FileInfo],
    mut offset: u64,
    mut len: u64,
) -> impl Iterator<Item = (usize, &FileInfo, u64, usize)> {
    // Straight to the file `offset` is in: this runs for every block, and the torrent may have
    // tens of thousands of files.
    let first = file_infos.partition_point(|f| f.offset_in_torrent + f.len <= offset);
    (file_infos.iter().enumerate().skip(first))
        .filter(|(_, f)| f.len > 0)
        .map_while(move |(i, f)| {
            if len == 0 {
                return None;
            }
            let at = offset - f.offset_in_torrent;
            let n = (f.len - at).min(len);
            offset += n;
            len -= n;
            Some((i, f, at, n as usize))
        })
}

impl<'a> FileOps<'a> {
    pub fn new(
        info: &'a TorrentInfo,
        files: &'a dyn TorrentStorage,
        file_infos: &'a [FileInfo],
    ) -> Self {
        Self {
            info,
            files,
            file_infos,
        }
    }

    fn read(
        &self,
        file: usize,
        info: &FileInfo,
        offset: u64,
        buf: &mut [u8],
    ) -> anyhow::Result<()> {
        if info.attrs.padding {
            buf.fill(0);
            return Ok(());
        }
        self.files.pread_exact(file, offset, buf).with_context(|| {
            format!(
                "error reading {} bytes of {:?}",
                buf.len(),
                info.relative_filename
            )
        })
    }

    /// Hashes the piece on disk: whether it matches the torrent's hash.
    pub fn check_piece(&self, piece: ValidPieceIndex) -> anyhow::Result<bool> {
        let lengths = self.info.lengths();
        let len = lengths.piece_length(piece) as usize;
        let mut buf = vec![0u8; len.min(64 * 1024)];
        let mut hash = self.info.piece_hasher();
        for (i, f, mut offset, mut left) in
            spans(self.file_infos, lengths.piece_offset(piece), len as u64)
        {
            while left > 0 {
                let n = left.min(buf.len());
                self.read(i, f, offset, &mut buf[..n])?;
                hash.update(&buf[..n], f.attrs.padding);
                offset += n as u64;
                left -= n;
            }
        }
        match self.info.piece_verdict(piece.get(), hash) {
            PieceVerdict::Good => Ok(true),
            PieceVerdict::Bad => {
                warn!(%piece, "piece hash does not match");
                Ok(false)
            }
            PieceVerdict::Unknown => bail!("no hash for piece {piece}"),
            // Downloading it again would fail the same way: the torrent stops.
            PieceVerdict::Inconsistent => bail!(
                "piece {piece} matches one of this hybrid torrent's hashes and not the other: \
                 its v1 and v2 halves describe different data"
            ),
        }
    }

    /// Reads a block into the start of `buf`.
    pub fn read_chunk(&self, chunk: &ChunkInfo, buf: &mut [u8]) -> anyhow::Result<()> {
        let Some(mut buf) = buf.get_mut(..chunk.size as usize) else {
            bail!("buffer too small for a {} byte block", chunk.size);
        };
        let offset = self.info.lengths().chunk_absolute_offset(chunk);
        for (i, f, offset, n) in spans(self.file_infos, offset, chunk.size.into()) {
            let (part, rest) = buf.split_at_mut(n);
            self.read(i, f, offset, part)?;
            buf = rest;
        }
        Ok(())
    }

    /// Writes a block that came in.
    pub fn write_chunk(&self, piece: &Piece<'_>, chunk: &ChunkInfo) -> anyhow::Result<()> {
        let (a, b) = piece.data();
        let mut data = Split::new(a, b);
        let offset = self.info.lengths().chunk_absolute_offset(chunk);
        for (i, f, offset, n) in spans(self.file_infos, offset, data.len() as u64) {
            let [x, y] = data.take(n).context("bug: block shorter than counted")?;
            if f.attrs.padding {
                continue;
            }
            self.files
                .pwrite_all_vectored(
                    i,
                    offset,
                    [std::io::IoSlice::new(x), std::io::IoSlice::new(y)],
                )
                .with_context(|| format!("error writing to {:?}", f.relative_filename))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::meta::{CHUNK_SIZE, FileInfos, TorrentInfo};
    use crate::wire::msg::Piece;
    use parking_lot::Mutex;
    use std::{io::IoSlice, path::Path};

    use super::FileOps;
    use crate::storage::TorrentStorage;
    use crate::torrent::{TorrentMetadata, TorrentShared};

    /// Remembers which files each read and write touched, and how many bytes.
    #[derive(Default)]
    struct Recorder(Mutex<Vec<(usize, usize)>>);

    impl TorrentStorage for Recorder {
        fn init(&mut self, _: &TorrentShared, _: &TorrentMetadata) -> anyhow::Result<()> {
            Ok(())
        }
        fn pread_exact(&self, file_id: usize, _: u64, buf: &mut [u8]) -> anyhow::Result<()> {
            self.0.lock().push((file_id, buf.len()));
            Ok(())
        }
        fn pwrite_all(&self, file_id: usize, _: u64, buf: &[u8]) -> anyhow::Result<()> {
            self.0.lock().push((file_id, buf.len()));
            Ok(())
        }
        fn pwrite_all_vectored(
            &self,
            file_id: usize,
            _: u64,
            bufs: [IoSlice<'_>; 2],
        ) -> anyhow::Result<usize> {
            let len = bufs[0].len() + bufs[1].len();
            self.0.lock().push((file_id, len));
            Ok(len)
        }
        fn remove_file(&self, _: usize, _: &Path) -> anyhow::Result<()> {
            Ok(())
        }
        fn remove_directory_if_empty(&self, _: &Path) -> anyhow::Result<()> {
            Ok(())
        }
        fn prepare_file(
            &self,
            _: usize,
            _: Option<u64>,
            _: crate::storage::FileClaim,
        ) -> anyhow::Result<()> {
            Ok(())
        }
        fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
            anyhow::bail!("not used")
        }
    }

    /// Two files of one piece (two blocks) each: "Starfall/a.bin" ends exactly where the
    /// second piece and "Starfall/b.bin" start.
    fn two_files() -> (TorrentInfo, FileInfos) {
        let piece = CHUNK_SIZE * 2;
        let info = [
            format!(
                "d5:filesld6:lengthi{piece}e4:pathl5:a.bineed6:lengthi{piece}e4:pathl5:b.bineee\
                 4:name8:Starfall12:piece lengthi{piece}e6:pieces40:"
            )
            .into_bytes(),
            vec![0u8; 40],
            b"e".to_vec(),
        ]
        .concat();
        let info = TorrentInfo::from_bytes(info.into()).unwrap();
        let file_infos = info
            .iter_file_details_ext()
            .map(|fd| crate::meta::FileInfo {
                relative_filename: fd.details.filename.to_pathbuf(),
                offset_in_torrent: fd.offset,
                piece_range: fd.pieces,
                len: fd.details.len,
                attrs: fd.details.attrs(),
            })
            .collect();
        (info, file_infos)
    }

    // A block that starts where a file ends must not touch that file: a finished file
    // would be reopened for writing, and a missing one (not selected, deleted by the user)
    // would stop the torrent as "files missing".
    #[test]
    fn a_block_at_a_file_boundary_touches_only_its_own_file() {
        let (info, file_infos) = two_files();
        let storage = Recorder::default();
        let ops = FileOps::new(&info, &storage, &file_infos);
        let p1 = info.lengths().validate_piece_index(1).unwrap();
        let chunk = info.lengths().iter_chunk_infos(p1).next().unwrap();

        let data = vec![7u8; CHUNK_SIZE as usize];
        ops.write_chunk(&Piece::from_data(1, 0, &data[..]), &chunk)
            .unwrap();
        let mut buf = vec![0u8; CHUNK_SIZE as usize];
        ops.read_chunk(&chunk, &mut buf).unwrap();
        ops.check_piece(p1).unwrap();

        let touched = storage.0.lock().clone();
        assert!(!touched.is_empty());
        assert!(
            touched.iter().all(|&(file, _)| file == 1),
            "only b.bin should be touched: {touched:?}"
        );
    }
}
