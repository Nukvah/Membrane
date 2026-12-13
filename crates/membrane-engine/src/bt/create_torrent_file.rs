// Derived from librqbit 9.1.0 (Apache-2.0, see bt/LICENSE); changed by Membrane.
use std::borrow::Cow;
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::Context;
use bytes::Bytes;

use crate::bencode::Encoder;
use crate::meta::{Id20, TorrentFile};

use crate::bt::spawn_utils::BlockingSpawner;

#[derive(Debug, Clone, Default)]
pub struct CreateTorrentOptions<'a> {
    pub name: Option<&'a str>,
    pub trackers: Vec<String>,
    pub piece_length: Option<u32>,
    /// Only for the trackers listed (no DHT or peer exchange).
    pub private: bool,
    pub comment: Option<&'a str>,
    /// Bytes hashed so far, for a progress bar.
    pub progress: Option<&'a std::sync::atomic::AtomicU64>,
}

fn walk_dir_find_paths(dir: &Path, out: &mut Vec<Cow<'_, Path>>) -> anyhow::Result<()> {
    out.extend(
        // Sorted, so the same folder always makes the same torrent.
        walkdir::WalkDir::new(dir)
            .sort_by_file_name()
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file())
            .map(|e| e.path().to_owned().into()),
    );
    Ok(())
}

fn choose_piece_length(_input_files: &[Cow<'_, Path>]) -> u32 {
    // TODO: make this smarter or smth
    2 * 1024 * 1024
}

/// A name that isn't valid Unicode is an error, not a crash.
fn osstr_to_bytes(o: &OsStr) -> anyhow::Result<Vec<u8>> {
    Ok(o.to_str()
        .with_context(|| format!("{o:?} is not a valid Unicode name"))?
        .as_bytes()
        .to_vec())
}

struct CreateTorrentRawResult {
    /// The bencoded info dict.
    info: Vec<u8>,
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
    let name: Vec<u8> = match options.name {
        Some(name) => name.as_bytes().to_vec(),
        None => osstr_to_bytes(basename)?,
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
    let mut piece_checksum = crate::meta::sha1::Sha1::new();
    let mut piece_hashes = Vec::<u8>::new();
    let mut output_files: Vec<(u64, Vec<Vec<u8>>)> = Vec::new();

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
                    .map(|c| osstr_to_bytes(c.as_os_str()))
                    .collect::<anyhow::Result<_>>()?;
                output_files.push((length, path));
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
                piece_checksum = crate::meta::sha1::Sha1::new();
            }
        }
    }

    // The last piece, if it is a part piece. This looked at the last file's
    // length instead, so a torrent of whole pieces got an extra empty hash, and an empty
    // last file dropped the last piece's hash.
    if remaining_piece_length != piece_length {
        piece_hashes.extend_from_slice(&piece_checksum.finish());
    }
    // Keys in sorted order, as bencode asks.
    let mut info = Vec::new();
    info.dict()?;
    if single_file_mode {
        info.key("length")?;
        info.int(length as i64)?;
    } else {
        info.key("files")?;
        info.list()?;
        for (len, path) in &output_files {
            info.dict()?;
            info.key("length")?;
            info.int(*len as i64)?;
            info.key("path")?;
            info.list()?;
            for part in path {
                info.bytes(part)?;
            }
            info.end()?;
            info.end()?;
        }
        info.end()?;
    }
    info.key("name")?;
    info.bytes(&name)?;
    info.key("piece length")?;
    info.int(piece_length as i64)?;
    info.key("pieces")?;
    info.bytes(&piece_hashes)?;
    if options.private {
        info.key("private")?;
        info.int(1)?;
    }
    info.end()?;
    Ok(CreateTorrentRawResult {
        info,
        output_folder,
    })
}

#[derive(Debug)]
pub struct CreateTorrentResult {
    /// The new torrent, read back from `bytes`.
    pub torrent: TorrentFile,
    /// The .torrent file.
    pub bytes: Bytes,
    pub output_folder: PathBuf,
}

impl CreateTorrentResult {
    pub fn info_hash(&self) -> Id20 {
        self.torrent.info_hash
    }

    pub fn as_bytes(&self) -> anyhow::Result<Bytes> {
        Ok(self.bytes.clone())
    }
}

pub async fn create_torrent<'a>(
    path: &'a Path,
    options: CreateTorrentOptions<'a>,
    spawner: &BlockingSpawner,
) -> anyhow::Result<CreateTorrentResult> {
    let trackers = options.trackers.clone();
    let comment = options.comment.map(str::to_owned);
    let res = create_torrent_raw(path, options, spawner).await?;
    let mut t = Vec::with_capacity(res.info.len() + 256);
    t.dict()?;
    // Old clients read only `announce`; one tracker per tier, like most clients write it.
    if let Some(first) = trackers.first() {
        t.key("announce")?;
        t.bytes(first.as_bytes())?;
        t.key("announce-list")?;
        t.list()?;
        for tr in &trackers {
            t.list()?;
            t.bytes(tr.as_bytes())?;
            t.end()?;
        }
        t.end()?;
    }
    if let Some(c) = &comment {
        t.key("comment")?;
        t.bytes(c.as_bytes())?;
    }
    t.key("created by")?;
    t.bytes(b"Membrane")?;
    if let Ok(secs) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        t.key("creation date")?;
        t.int(secs.as_secs() as i64)?;
    }
    t.key("encoding")?;
    t.bytes(b"utf-8")?;
    t.key("info")?;
    t.raw(&res.info)?;
    t.end()?;
    let bytes = Bytes::from(t);
    let torrent =
        crate::meta::torrent_from_bytes(&bytes).context("the new torrent doesn't read back")?;
    Ok(CreateTorrentResult {
        torrent,
        bytes,
        output_folder: res.output_folder,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{CreateTorrentOptions, create_torrent};
    use crate::bt::spawn_utils::BlockingSpawner;

    const PIECE: u32 = 32 * 1024;

    use crate::meta::sha1::sha1;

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
        let back = crate::meta::torrent_from_bytes(&bytes).unwrap();
        assert_eq!(back.info_hash, t.info_hash());
        let n = back.info.lengths().total_pieces();
        (0..n)
            .flat_map(|i| back.info.get_hash(i).unwrap().to_vec())
            .collect()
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

    // Files are hashed in name order. An empty last file must not cost the last part
    // piece of the files before it its hash.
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
