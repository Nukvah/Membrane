//! Making a .torrent from a file or a folder (Create torrent, and the tests' swarms).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::Context;
use bytes::Bytes;

use crate::bencode::Encoder;
use crate::meta::sha1::Sha1;
use crate::meta::{Id20, TorrentFile};
use crate::tasks::BlockingSpawner;

/// Piece length when none is given.
const DEFAULT_PIECE_LENGTH: u32 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
pub struct CreateTorrentOptions<'a> {
    /// The torrent's name; the file's or folder's name if not given.
    pub name: Option<&'a str>,
    pub trackers: Vec<String>,
    pub piece_length: Option<u32>,
    /// Only for the trackers listed (no DHT or peer exchange).
    pub private: bool,
    pub comment: Option<&'a str>,
    /// Web seeds (BEP 19), written as `url-list`.
    pub web_seeds: Vec<String>,
    /// Torrents that share files with this one (BEP 38 `similar`), so a client that has
    /// one of them can reuse its files.
    pub similar: Vec<Id20>,
    /// Bytes hashed so far, for a progress bar.
    pub progress: Option<&'a AtomicU64>,
}

#[derive(Debug)]
pub struct CreateTorrentResult {
    /// The new torrent, read back from `bytes`.
    pub torrent: TorrentFile,
    /// The .torrent file.
    pub bytes: Bytes,
    /// The folder the torrent's files are in, to seed it from.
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

/// A name as torrent bytes; a name that isn't valid Unicode is an error.
fn name_bytes(name: &std::ffi::OsStr) -> anyhow::Result<Vec<u8>> {
    Ok(name
        .to_str()
        .with_context(|| format!("{name:?} is not a valid Unicode name"))?
        .as_bytes()
        .to_vec())
}

/// The files of the torrent: the file itself, or every file under the folder in name
/// order (so the same folder always makes the same torrent).
fn input_files(path: &Path) -> Vec<PathBuf> {
    if !path.is_dir() {
        return vec![path.to_owned()];
    }
    walkdir::WalkDir::new(path)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(walkdir::DirEntry::into_path)
        .collect()
}

/// Hashes the files as one run of bytes cut into pieces. Returns each file's length and
/// the piece hashes; the last piece may be short.
fn hash_files(
    files: &[PathBuf],
    piece_length: u32,
    progress: Option<&AtomicU64>,
) -> anyhow::Result<(Vec<u64>, Vec<u8>)> {
    let mut buf = vec![0u8; 256 * 1024];
    let mut hashes = Vec::new();
    let mut lengths = Vec::with_capacity(files.len());
    let mut piece = Sha1::new();
    let mut in_piece = 0u32;
    for file in files {
        let mut f = std::fs::File::open(file).with_context(|| format!("error opening {file:?}"))?;
        let mut len = 0u64;
        loop {
            let want = ((piece_length - in_piece) as usize).min(buf.len());
            let n = f
                .read(&mut buf[..want])
                .with_context(|| format!("error reading {file:?}"))?;
            if n == 0 {
                break;
            }
            piece.update(&buf[..n]);
            len += n as u64;
            in_piece += n as u32;
            if let Some(p) = progress {
                p.fetch_add(n as u64, Ordering::Relaxed);
            }
            if in_piece == piece_length {
                hashes.extend_from_slice(&std::mem::replace(&mut piece, Sha1::new()).finish());
                in_piece = 0;
            }
        }
        lengths.push(len);
    }
    if in_piece > 0 {
        hashes.extend_from_slice(&piece.finish());
    }
    Ok((lengths, hashes))
}

/// Makes a torrent of `path` (a file or a folder).
pub async fn create_torrent<'a>(
    path: &'a Path,
    options: CreateTorrentOptions<'a>,
    spawner: &BlockingSpawner,
) -> anyhow::Result<CreateTorrentResult> {
    let base = path
        .file_name()
        .with_context(|| format!("{path:?} has no name"))?;
    let name = match options.name {
        Some(n) => n.as_bytes().to_vec(),
        None => name_bytes(base)?,
    };
    let folder = path.is_dir();
    let output_folder = if folder {
        path.to_owned()
    } else {
        path.canonicalize()
            .with_context(|| format!("{path:?} doesn't exist"))?
            .parent()
            .context("the file has no folder")?
            .to_owned()
    };
    let files = input_files(path);
    let piece_length = options.piece_length.unwrap_or(DEFAULT_PIECE_LENGTH);
    let (lengths, hashes) = {
        let _slot = spawner.semaphore().acquire_owned().await?;
        spawner.block_in_place(|| hash_files(&files, piece_length, options.progress))?
    };

    // The info dictionary, keys in sorted order as bencode asks.
    let mut info = Vec::new();
    info.dict()?;
    if folder {
        info.key("files")?;
        info.list()?;
        for (file, len) in files.iter().zip(&lengths) {
            info.dict()?;
            info.key("length")?;
            info.int(*len as i64)?;
            info.key("path")?;
            info.list()?;
            for part in file
                .strip_prefix(path)
                .context("a file outside the folder")?
                .components()
            {
                info.bytes(&name_bytes(part.as_os_str())?)?;
            }
            info.end()?;
            info.end()?;
        }
        info.end()?;
    } else {
        info.key("length")?;
        info.int(lengths.first().copied().unwrap_or(0) as i64)?;
    }
    info.key("name")?;
    info.bytes(&name)?;
    info.key("piece length")?;
    info.int(piece_length.into())?;
    info.key("pieces")?;
    info.bytes(&hashes)?;
    if options.private {
        info.key("private")?;
        info.int(1)?;
    }
    if !options.similar.is_empty() {
        info.key("similar")?;
        info.list()?;
        for h in &options.similar {
            info.bytes(&h.0)?;
        }
        info.end()?;
    }
    info.end()?;

    let mut t = Vec::with_capacity(info.len() + 256);
    t.dict()?;
    // Old clients read only "announce"; one tracker per tier, as most clients write it.
    if let Some(first) = options.trackers.first() {
        t.key("announce")?;
        t.bytes(first.as_bytes())?;
        t.key("announce-list")?;
        t.list()?;
        for tracker in &options.trackers {
            t.list()?;
            t.bytes(tracker.as_bytes())?;
            t.end()?;
        }
        t.end()?;
    }
    if let Some(c) = options.comment {
        t.key("comment")?;
        t.bytes(c.as_bytes())?;
    }
    t.key("created by")?;
    t.bytes(b"Membrane")?;
    if let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        t.key("creation date")?;
        t.int(now.as_secs() as i64)?;
    }
    t.key("encoding")?;
    t.bytes(b"utf-8")?;
    t.key("info")?;
    t.raw(&info)?;
    if !options.web_seeds.is_empty() {
        t.key("url-list")?;
        t.list()?;
        for w in &options.web_seeds {
            t.bytes(w.as_bytes())?;
        }
        t.end()?;
    }
    t.end()?;

    let bytes = Bytes::from(t);
    let torrent =
        crate::meta::torrent_from_bytes(&bytes).context("the new torrent doesn't read back")?;
    Ok(CreateTorrentResult {
        torrent,
        bytes,
        output_folder,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{CreateTorrentOptions, create_torrent};
    use crate::tasks::BlockingSpawner;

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

    #[tokio::test(flavor = "multi_thread")]
    async fn web_seeds_are_written_as_url_list() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Mirelle.bin");
        std::fs::write(&file, data(PIECE, 3)).unwrap();
        let t = create_torrent(
            &file,
            CreateTorrentOptions {
                piece_length: Some(PIECE),
                web_seeds: vec!["https://mirror.example/Mirelle.bin".into()],
                ..Default::default()
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let back = crate::meta::torrent_from_bytes(&t.as_bytes().unwrap()).unwrap();
        assert_eq!(back.url_list.len(), 1);
        assert_eq!(&back.url_list[0][..], b"https://mirror.example/Mirelle.bin");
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
