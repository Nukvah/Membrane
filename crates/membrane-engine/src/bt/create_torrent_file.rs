use std::borrow::Cow;
use std::ffi::OsStr;
use std::io::{BufWriter, Read};
use std::path::{Path, PathBuf};

use anyhow::Context;
use bencode::{WithRawBytes, bencode_serialize_to_writer};
use buffers::ByteBufOwned;
use bytes::Bytes;
use librqbit_core::Id20;
use librqbit_core::magnet::Magnet;
use librqbit_core::torrent_metainfo::{TorrentMetaV1File, TorrentMetaV1Info, TorrentMetaV1Owned};
use librqbit_sha1_wrapper::ISha1;

use crate::bt::spawn_utils::BlockingSpawner;

#[derive(Debug, Clone, Default)]
pub struct CreateTorrentOptions<'a> {
    pub name: Option<&'a str>,
    pub trackers: Vec<String>,
    pub piece_length: Option<u32>,
    /// Membrane: only for the trackers listed (no DHT or peer exchange).
    pub private: bool,
    pub comment: Option<&'a str>,
    /// Membrane: bytes hashed so far, for a progress bar.
    pub progress: Option<&'a std::sync::atomic::AtomicU64>,
}

fn walk_dir_find_paths(dir: &Path, out: &mut Vec<Cow<'_, Path>>) -> anyhow::Result<()> {
    out.extend(
        // Membrane: sorted, so the same folder always makes the same torrent.
        walkdir::WalkDir::new(dir)
            .sort_by_file_name()
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file())
            .map(|e| e.path().to_owned().into()),
    );
    Ok(())
}

fn compute_info_hash(t: &TorrentMetaV1Info<ByteBufOwned>) -> anyhow::Result<(Id20, Bytes)> {
    let mut writer = BufWriter::new(Vec::new());
    bencode_serialize_to_writer(t, &mut writer)?;
    let bytes: Bytes = writer
        .into_inner()
        .map_err(|_| anyhow::anyhow!("into_inner errored"))?
        .into();
    let hash = Id20::new({
        let mut h = librqbit_sha1_wrapper::Sha1::new();
        h.update(&bytes);
        h.finish()
    });
    Ok((hash, bytes))
}

fn choose_piece_length(_input_files: &[Cow<'_, Path>]) -> u32 {
    // TODO: make this smarter or smth
    2 * 1024 * 1024
}

/// Membrane: a name that isn't valid Unicode is an error, not a crash.
fn osstr_to_bytes(o: &OsStr) -> anyhow::Result<Vec<u8>> {
    Ok(o.to_str()
        .with_context(|| format!("{o:?} is not a valid Unicode name"))?
        .as_bytes()
        .to_vec())
}

struct CreateTorrentRawResult {
    info: TorrentMetaV1Info<ByteBufOwned>,
    output_folder: PathBuf,
}

async fn create_torrent_raw<'a>(
    path: &'a Path,
    options: CreateTorrentOptions<'a>,
    spawner: &BlockingSpawner,
) -> anyhow::Result<CreateTorrentRawResult> {
    path.try_exists()
        .with_context(|| format!("path {path:?} doesn't exist"))?;
    let basename = path
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("cannot determine basename of {path:?}"))?;
    let is_dir = path.is_dir();
    let single_file_mode = !is_dir;
    let name: ByteBufOwned = match options.name {
        Some(name) => name.as_bytes().into(),
        None => osstr_to_bytes(basename)?.into(),
    };
    let output_folder: PathBuf;

    let mut input_files: Vec<Cow<'a, Path>> = Default::default();
    if is_dir {
        output_folder = path.to_owned();
        walk_dir_find_paths(path, &mut input_files)
            .with_context(|| format!("error walking {path:?}"))?;
    } else {
        output_folder = path
            .canonicalize()?
            .parent()
            .context("single file has no parent")?
            .to_path_buf();
        input_files.push(Cow::Borrowed(path));
    }

    let piece_length = options
        .piece_length
        .unwrap_or_else(|| choose_piece_length(&input_files));

    // Calculate hashes etc.
    const READ_SIZE: u32 = 256 * 1024;
    let mut read_buf = vec![0; READ_SIZE as usize];

    let _permit = spawner.semaphore().acquire_owned().await?;

    let mut length = 0;
    let mut remaining_piece_length = piece_length;
    let mut piece_checksum = librqbit_sha1_wrapper::Sha1::new();
    let mut piece_hashes = Vec::<u8>::new();
    let mut output_files: Vec<TorrentMetaV1File<ByteBufOwned>> = Vec::new();

    'outer: for file in input_files {
        let filename = &*file;
        length = 0;
        let mut fd = std::io::BufReader::new(
            std::fs::File::open(&file).with_context(|| format!("error opening {filename:?}"))?,
        );

        loop {
            let max_bytes_to_read = remaining_piece_length.min(READ_SIZE) as usize;
            // NOTE: we can't use the semaphore as Sha1 isn't Send at least on OSX.
            let size = spawner
                .block_in_place(|| fd.read(&mut read_buf[..max_bytes_to_read]))
                .with_context(|| format!("error reading {filename:?}"))?;

            // EOF: swap file
            if size == 0 {
                let filename = filename
                    .strip_prefix(path)
                    .context("internal error, can't strip prefix")?;
                let path = filename
                    .components()
                    .map(|c| osstr_to_bytes(c.as_os_str()).map(Into::into))
                    .collect::<anyhow::Result<_>>()?;
                output_files.push(TorrentMetaV1File {
                    length,
                    path,
                    attr: None,
                    sha1: None,
                    symlink_path: None,
                });
                continue 'outer;
            }

            length += size as u64;
            if let Some(p) = options.progress {
                p.fetch_add(size as u64, std::sync::atomic::Ordering::Relaxed);
            }
            piece_checksum.update(&read_buf[..size]);

            remaining_piece_length -= TryInto::<u32>::try_into(size)?;
            if remaining_piece_length == 0 {
                remaining_piece_length = piece_length;
                piece_hashes.extend_from_slice(&piece_checksum.finish());
                piece_checksum = librqbit_sha1_wrapper::Sha1::new();
            }
        }
    }

    // Membrane: the last piece, if it is a part piece. This looked at the last file's
    // length instead, so a torrent of whole pieces got an extra empty hash, and an empty
    // last file dropped the last piece's hash.
    if remaining_piece_length != piece_length {
        piece_hashes.extend_from_slice(&piece_checksum.finish());
    }
    Ok(CreateTorrentRawResult {
        info: TorrentMetaV1Info {
            name: Some(name),
            pieces: piece_hashes.into(),
            piece_length,
            length: if single_file_mode { Some(length) } else { None },
            md5sum: None,
            files: if single_file_mode {
                None
            } else {
                Some(output_files)
            },
            attr: None,
            sha1: None,
            symlink_path: None,
            private: options.private,
        },
        output_folder,
    })
}

#[derive(Debug)]
pub struct CreateTorrentResult {
    pub meta: TorrentMetaV1Owned,
    pub output_folder: PathBuf,
}

impl CreateTorrentResult {
    pub fn as_info(&self) -> &TorrentMetaV1Owned {
        &self.meta
    }

    pub fn info_hash(&self) -> Id20 {
        self.meta.info_hash
    }

    pub fn as_magnet(&self) -> Magnet {
        let trackers = self
            .meta
            .iter_announce()
            .map(|i| std::str::from_utf8(i.as_ref()).unwrap().to_owned())
            .collect();
        Magnet::from_id20(self.info_hash(), trackers, None)
    }

    pub fn as_bytes(&self) -> anyhow::Result<Bytes> {
        let mut b = Vec::new();
        bencode_serialize_to_writer(&self.meta, &mut b).context("error serializing torrent")?;
        Ok(b.into())
    }
}

pub async fn create_torrent<'a>(
    path: &'a Path,
    options: CreateTorrentOptions<'a>,
    spawner: &BlockingSpawner,
) -> anyhow::Result<CreateTorrentResult> {
    let trackers: Vec<ByteBufOwned> = options
        .trackers
        .iter()
        .map(|t| ByteBufOwned::from(t.as_bytes()))
        .collect();
    let comment = options.comment.map(|c| ByteBufOwned::from(c.as_bytes()));
    let res = create_torrent_raw(path, options, spawner).await?;
    let (info_hash, bytes) = compute_info_hash(&res.info).context("error computing info hash")?;
    Ok(CreateTorrentResult {
        meta: TorrentMetaV1Owned {
            // Membrane: old clients read only `announce`; one tracker per tier, like
            // most clients write it.
            announce: trackers.first().cloned(),
            announce_list: trackers.into_iter().map(|t| vec![t]).collect(),
            info: WithRawBytes {
                data: res.info,
                raw_bytes: ByteBufOwned(bytes),
            },
            comment,
            created_by: Some(b"Membrane"[..].into()),
            encoding: Some(b"utf-8"[..].into()),
            publisher: None,
            publisher_url: None,
            creation_date: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
                .and_then(|d| usize::try_from(d.as_secs()).ok()),
            info_hash,
        },
        output_folder: res.output_folder,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use librqbit_sha1_wrapper::ISha1;

    use super::{CreateTorrentOptions, create_torrent};
    use crate::bt::spawn_utils::BlockingSpawner;

    const PIECE: u32 = 32 * 1024;

    fn sha1(data: &[u8]) -> [u8; 20] {
        let mut h = librqbit_sha1_wrapper::Sha1::new();
        h.update(data);
        h.finish()
    }

    fn data(len: u32, seed: u32) -> Vec<u8> {
        (0..len)
            .map(|i| i.wrapping_add(seed).wrapping_mul(2654435761).to_be_bytes()[1])
            .collect()
    }

    async fn pieces(path: &Path) -> Vec<u8> {
        let t = create_torrent(
            path,
            CreateTorrentOptions {
                piece_length: Some(PIECE),
                ..Default::default()
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        // It reads back as a valid torrent.
        let bytes = t.as_bytes().unwrap();
        let back = librqbit_core::torrent_metainfo::torrent_from_bytes(&bytes).unwrap();
        assert_eq!(back.info_hash, t.info_hash());
        t.as_info().info.data.pieces.0.to_vec()
    }

    // A file that ends exactly on a piece boundary got the hash of an empty extra piece:
    // one hash more than the torrent has pieces.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_of_whole_pieces_has_one_hash_per_piece() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Starfall.bin");
        let content = data(2 * PIECE, 1);
        std::fs::write(&file, &content).unwrap();

        let hashes = pieces(&file).await;
        let want: Vec<u8> = content.chunks(PIECE as usize).flat_map(sha1).collect();
        assert_eq!(hashes, want);
    }

    // Files are hashed in name order. When the last one was empty, the last part piece
    // of the files before it lost its hash, and nobody could download that piece.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_empty_last_file_keeps_the_last_piece() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Moonforge");
        std::fs::create_dir_all(&folder).unwrap();
        let a = data(PIECE + PIECE / 2, 2);
        std::fs::write(folder.join("a.flac"), &a).unwrap();
        std::fs::write(folder.join("z.txt"), b"").unwrap();

        let hashes = pieces(&folder).await;
        let want: Vec<u8> = a.chunks(PIECE as usize).flat_map(sha1).collect();
        assert_eq!(hashes, want);
    }
}
