// Derived from librqbit 9.1.0 (Apache-2.0, see bt/LICENSE); changed by Membrane.
use std::marker::PhantomData;

use anyhow::Context;
use buffers::{ByteBuf, ByteBufOwned};
use librqbit_core::{
    lengths::{ChunkInfo, ValidPieceIndex},
    torrent_metainfo::ValidatedTorrentMetaV1Info,
};
use librqbit_sha1_wrapper::{ISha1, Sha1};
use peer_binary_protocol::{DoubleBufHelper, Piece};
use tracing::{trace, warn};

use crate::bt::{
    file_info::FileInfo,
    storage::TorrentStorage,
    type_aliases::{FileInfos, PeerHandle},
};

pub fn update_hash_from_file<Sha1: ISha1>(
    file_id: usize,
    file_info: &FileInfo,
    mut pos: u64,
    files: &dyn TorrentStorage,
    hash: &mut Sha1,
    buf: &mut [u8],
    mut bytes_to_read: usize,
) -> anyhow::Result<()> {
    let mut read = 0;
    while bytes_to_read > 0 {
        let chunk = std::cmp::min(buf.len(), bytes_to_read);
        if file_info.attrs.padding {
            buf[..chunk].fill(0);
        } else {
            files
                .pread_exact(file_id, pos, &mut buf[..chunk])
                .with_context(|| {
                    format!("failed reading chunk of size {chunk}, read so far {read}")
                })?;
        }
        bytes_to_read -= chunk;
        read += chunk;
        pos += chunk as u64;
        hash.update(&buf[..chunk]);
    }
    Ok(())
}

pub(crate) struct FileOps<'a> {
    torrent: &'a ValidatedTorrentMetaV1Info<ByteBufOwned>,
    files: &'a dyn TorrentStorage,
    file_infos: &'a FileInfos,
    phantom_data: PhantomData<Sha1>,
}

impl<'a> FileOps<'a> {
    pub fn new(
        torrent: &'a ValidatedTorrentMetaV1Info<ByteBufOwned>,
        files: &'a dyn TorrentStorage,
        file_infos: &'a FileInfos,
    ) -> Self {
        Self {
            torrent,
            files,
            file_infos,
            phantom_data: PhantomData,
        }
    }

    pub fn check_piece(&self, piece_index: ValidPieceIndex) -> anyhow::Result<bool> {
        let mut h = Sha1::new();
        let piece_length = self.torrent.lengths().piece_length(piece_index);
        let mut absolute_offset = self.torrent.lengths().piece_offset(piece_index);
        let mut buf = vec![0u8; std::cmp::min(65536, piece_length as usize)];

        let mut piece_remaining_bytes = piece_length as usize;

        for (file_idx, fi) in self.file_infos.iter().enumerate() {
            let file_len = fi.len;
            if absolute_offset >= file_len {
                absolute_offset -= file_len;
                continue;
            }
            let file_remaining_len = file_len - absolute_offset;

            let to_read_in_file: usize =
                std::cmp::min(file_remaining_len, piece_remaining_bytes as u64).try_into()?;
            trace!(
                "piece={}, file_idx={}, seeking to {}",
                piece_index, file_idx, absolute_offset,
            );
            update_hash_from_file(
                file_idx,
                fi,
                absolute_offset,
                self.files,
                &mut h,
                &mut buf,
                to_read_in_file,
            )
            .with_context(|| {
                format!(
                    "error reading {to_read_in_file} bytes, file_id: {file_idx} (\"{:?}\")",
                    fi.relative_filename
                )
            })?;

            piece_remaining_bytes -= to_read_in_file;

            if piece_remaining_bytes == 0 {
                break;
            }

            absolute_offset = 0;
        }

        match self
            .torrent
            .info()
            .compare_hash(piece_index.get(), h.finish())
        {
            Some(true) => {
                trace!("piece={} hash matches", piece_index);
                Ok(true)
            }
            Some(false) => {
                let piece_length = self.torrent.lengths().piece_length(piece_index);
                let absolute_offset = self.torrent.lengths().piece_offset(piece_index);
                warn!(
                    piece_length,
                    absolute_offset, "the piece={} hash does not match", piece_index
                );
                Ok(false)
            }
            None => {
                // this is probably a bug?
                warn!("compare_hash() did not find the piece");
                anyhow::bail!("compare_hash() did not find the piece");
            }
        }
    }

    pub fn read_chunk(
        &self,
        who_sent: PeerHandle,
        chunk_info: &ChunkInfo,
        result_buf: &mut [u8],
    ) -> anyhow::Result<()> {
        if result_buf.len() < chunk_info.size as usize {
            anyhow::bail!("read_chunk(): not enough capacity in the provided buffer")
        }
        let mut absolute_offset = self.torrent.lengths().chunk_absolute_offset(chunk_info);
        let mut buf = result_buf;

        for (file_idx, file_info) in self.file_infos.iter().enumerate() {
            let file_len = file_info.len;
            if absolute_offset >= file_len {
                absolute_offset -= file_len;
                continue;
            }
            let file_remaining_len = file_len - absolute_offset;
            let to_read_in_file = std::cmp::min(file_remaining_len, buf.len() as u64).try_into()?;

            trace!(
                "piece={}, handle={}, file_idx={}, seeking to {}. To read chunk: {:?}",
                chunk_info.piece_index, who_sent, file_idx, absolute_offset, &chunk_info
            );
            if file_info.attrs.padding {
                buf[..to_read_in_file].fill(0);
            } else {
                self.files
                    .pread_exact(file_idx, absolute_offset, &mut buf[..to_read_in_file])
                    .with_context(|| {
                        format!("error reading {file_idx} bytes, file_id: {to_read_in_file}")
                    })?;
            }

            buf = &mut buf[to_read_in_file..];

            if buf.is_empty() {
                break;
            }

            absolute_offset = 0;
        }

        Ok(())
    }

    pub fn write_chunk(
        &self,
        who_sent: PeerHandle,
        data: &Piece<ByteBuf<'a>>,
        chunk_info: &ChunkInfo,
    ) -> anyhow::Result<()> {
        let mut absolute_offset = self.torrent.lengths().chunk_absolute_offset(chunk_info);
        let mut data = DoubleBufHelper::new(data.data().0, data.data().1);

        for (file_idx, file_info) in self.file_infos.iter().enumerate() {
            let file_len = file_info.len;
            if absolute_offset >= file_len {
                absolute_offset -= file_len;
                continue;
            }

            let remaining_len = file_len - absolute_offset;
            let to_write = std::cmp::min(data.len() as u64, remaining_len).try_into()?;

            trace!(
                "piece={}, chunk={:?}, handle={}, begin={}, file={}, writing {} bytes at {}",
                chunk_info.piece_index,
                chunk_info,
                who_sent,
                chunk_info.offset,
                file_idx,
                to_write,
                absolute_offset
            );
            let slices = data.as_ioslices(to_write);
            debug_assert_eq!(slices[0].len() + slices[1].len(), to_write);
            if !file_info.attrs.padding {
                let written = self
                    .files
                    .pwrite_all_vectored(file_idx, absolute_offset, slices)
                    .with_context(|| {
                        format!(
                            "error writing to file {file_idx} (\"{:?}\")",
                            file_info.relative_filename
                        )
                    })?;
                debug_assert_eq!(written, to_write);
            }
            data.advance(to_write);
            if data.is_empty() {
                break;
            }

            absolute_offset = 0;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{io::IoSlice, path::Path};

    use buffers::{ByteBuf, ByteBufOwned};
    use librqbit_core::{constants::CHUNK_SIZE, torrent_metainfo::TorrentMetaV1Info};
    use parking_lot::Mutex;
    use peer_binary_protocol::Piece;

    use super::FileOps;
    use crate::bt::{
        ManagedTorrentShared, TorrentMetadata, storage::TorrentStorage, type_aliases::FileInfos,
    };

    /// Remembers which files each read and write touched, and how many bytes.
    #[derive(Default)]
    struct Recorder(Mutex<Vec<(usize, usize)>>);

    impl TorrentStorage for Recorder {
        fn init(&mut self, _: &ManagedTorrentShared, _: &TorrentMetadata) -> anyhow::Result<()> {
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
        fn ensure_file_length(&self, _: usize, _: u64) -> anyhow::Result<()> {
            Ok(())
        }
        fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
            anyhow::bail!("not used")
        }
    }

    /// Two files of one piece (two blocks) each: "Starfall/a.bin" ends exactly where the
    /// second piece and "Starfall/b.bin" start.
    fn two_files() -> (
        librqbit_core::torrent_metainfo::ValidatedTorrentMetaV1Info<ByteBufOwned>,
        FileInfos,
    ) {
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
        let info = bencode::from_bytes::<TorrentMetaV1Info<ByteBuf>>(&info).unwrap();
        let info = clone_to_owned::CloneToOwned::clone_to_owned(&info, None)
            .validate()
            .unwrap();
        let file_infos = info
            .iter_file_details_ext()
            .map(|fd| crate::bt::file_info::FileInfo {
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
        let addr = "127.0.0.1:1".parse().unwrap();

        let data = vec![7u8; CHUNK_SIZE as usize];
        ops.write_chunk(addr, &Piece::from_data(1, 0, &data[..]), &chunk)
            .unwrap();
        let mut buf = vec![0u8; CHUNK_SIZE as usize];
        ops.read_chunk(addr, &chunk, &mut buf).unwrap();
        ops.check_piece(p1).unwrap();

        let touched = storage.0.lock().clone();
        assert!(!touched.is_empty());
        assert!(
            touched.iter().all(|&(file, _)| file == 1),
            "only b.bin should be touched: {touched:?}"
        );
    }
}
