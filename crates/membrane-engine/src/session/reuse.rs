//! Files a new torrent shares with torrents already in the list (BEP 38): found when the
//! torrent is added, put in place before its first check, and counted only once that
//! check has hashed them like any other file.
//!
//! A file is offered when a finished file of another torrent has its exact size and
//! either the same v2 root (BEP 52: a file's own Merkle root, whatever the piece length or
//! where the file sits in its torrent) or the same piece hashes (both start on a piece
//! boundary with the same piece length). Either way the bytes are known to be the same,
//! so the file is hard linked when it can be. Otherwise a sign that it is the same file
//! will do: the torrents name each other in `similar`,
//! share a `collections` entry, or the files have the same name. Those are copied, so a
//! wrong guess costs a download and never touches the other torrent's file.

use std::{
    collections::{HashMap, HashSet},
    io::ErrorKind,
    path::{Path, PathBuf},
};

use bytes::Bytes;

use super::{Session, TorrentId};
use crate::meta::{AroundInfo, FileInfo, Id20, TorrentInfo};

/// Files under this size are only reused when their pieces match: a guess on a small
/// file saves little and risks many false matches (same-size text files).
const MIN_GUESS_LEN: u64 = 1024 * 1024;

/// A file of the new torrent that another torrent already has on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReuseFile {
    /// The file's index in the new torrent.
    pub file: usize,
    /// The torrent that has it.
    pub from: TorrentId,
    pub from_name: String,
    /// Where it is on disk.
    pub source: PathBuf,
    pub len: u64,
    /// Same piece hashes: the bytes are known to be equal, so it may be hard linked.
    pub exact: bool,
}

/// One torrent already in the list, as the matching sees it.
pub(crate) struct Have<'a> {
    pub id: TorrentId,
    pub info_hash: Id20,
    pub name: String,
    pub info: &'a TorrentInfo,
    pub files: &'a [FileInfo],
    pub collections: Vec<Bytes>,
    pub folder: PathBuf,
    pub renamed: HashMap<usize, PathBuf>,
    /// Verified bytes per file.
    pub progress: Vec<u64>,
}

/// Whether file `a` of torrent `ai` and file `b` of `bi` cover the same pieces with the
/// same hashes.
fn same_pieces(ai: &TorrentInfo, a: &FileInfo, bi: &TorrentInfo, b: &FileInfo) -> bool {
    let pl = ai.lengths().default_piece_length() as u64;
    if pl != bi.lengths().default_piece_length() as u64
        || a.len != b.len
        || !a.offset_in_torrent.is_multiple_of(pl)
        || !b.offset_in_torrent.is_multiple_of(pl)
        || a.piece_range.len() != b.piece_range.len()
        || a.piece_range.is_empty()
    {
        return false;
    }
    a.piece_range
        .clone()
        .zip(b.piece_range.clone())
        .all(|(x, y)| matches!((ai.get_hash(x), bi.get_hash(y)), (Some(p), Some(q)) if p == q))
}

/// What finds the files with the same bytes as file `i` of a torrent: its v2 root, and the
/// hash of its first piece if it starts with one.
fn sure_signs<'a>(info: &'a TorrentInfo, i: usize, f: &FileInfo) -> [Option<&'a [u8]>; 2] {
    let starts = (f.offset_in_torrent).is_multiple_of(info.lengths().default_piece_length().into());
    let first = (starts && !f.piece_range.is_empty()).then_some(f.piece_range.start);
    [
        info.pieces_root_ref(i).map(|r| &r[..]),
        first.and_then(|p| info.get_hash(p)),
    ]
}

fn last_name(f: &FileInfo) -> Option<&std::ffi::OsStr> {
    f.relative_filename.file_name()
}

/// The files of `info` (with `collections` from outside its info dict) that the torrents
/// in `have` can give it, best match per file.
pub(crate) fn find(
    info: &TorrentInfo,
    files: &[FileInfo],
    collections: &[Bytes],
    have: &[Have<'_>],
) -> Vec<ReuseFile> {
    let hash = info.info_hash();
    let mine: Vec<&[u8]> = info
        .collections()
        .chain(collections.iter().map(|c| c.as_ref()))
        .collect();
    let related: Vec<bool> = have
        .iter()
        .map(|h| {
            info.similar().contains(&h.info_hash)
                || h.info.similar().contains(&hash)
                || h.info
                    .collections()
                    .chain(h.collections.iter().map(|c| c.as_ref()))
                    .any(|c| mine.contains(&c))
        })
        .collect();
    // Finished files (torrent, file) of the lengths asked for: big ones by length, and all by
    // what makes them surely the same. Tens of thousands of small files of one length would
    // otherwise each be compared with all the others.
    let lens: HashSet<u64> = files.iter().map(|f| f.len).collect();
    let mut by_len: HashMap<u64, Vec<(usize, usize)>> = HashMap::new();
    let mut by_bytes: HashMap<&[u8], Vec<(usize, usize)>> = HashMap::new();
    for (t, h) in have.iter().enumerate() {
        if h.info_hash == hash {
            continue;
        }
        for (i, f) in h.files.iter().enumerate() {
            if f.len == 0
                || f.attrs.padding
                || h.progress.get(i) != Some(&f.len)
                || !lens.contains(&f.len)
            {
                continue;
            }
            if f.len >= MIN_GUESS_LEN {
                by_len.entry(f.len).or_default().push((t, i));
            }
            for key in sure_signs(h.info, i, f).into_iter().flatten() {
                by_bytes.entry(key).or_default().push((t, i));
            }
        }
    }
    let mut out = Vec::new();
    for (i, f) in files.iter().enumerate() {
        if f.len == 0 || f.attrs.padding {
            continue;
        }
        // The same root or the same pieces first, then a related torrent's file of the same
        // name, then a related torrent's, then any file of the same name.
        let signs = sure_signs(info, i, f);
        let sure = |&&(t, j): &&(usize, usize)| {
            let g = &have[t].files[j];
            let root = info.pieces_root_of(i);
            g.len == f.len
                && (root.is_some() && root == have[t].info.pieces_root_of(j)
                    || same_pieces(info, f, have[t].info, g))
        };
        let exact = signs
            .into_iter()
            .flatten()
            .filter_map(|key| by_bytes.get(key)?.iter().find(sure))
            .min();
        let guess = |&(t, j): &(usize, usize)| -> Option<u8> {
            let named = last_name(f).is_some() && last_name(f) == last_name(&have[t].files[j]);
            match (related[t], named) {
                (true, true) => Some(1),
                (true, false) => Some(2),
                (false, true) => Some(3),
                (false, false) => None,
            }
        };
        let best = match exact {
            Some(&c) => Some((0, c)),
            None => (by_len.get(&f.len).into_iter().flatten())
                .filter_map(|c| guess(c).map(|s| (s, *c)))
                .min_by_key(|(s, _)| *s),
        };
        if let Some((s, (t, j))) = best {
            let h = &have[t];
            let rel = h.renamed.get(&j).unwrap_or(&h.files[j].relative_filename);
            out.push(ReuseFile {
                file: i,
                from: h.id,
                from_name: h.name.clone(),
                source: h.folder.join(rel),
                len: f.len,
                exact: s == 0,
            });
        }
    }
    out
}

/// Puts the reused files in place in `folder`: hard linked when exact (copied when the
/// link fails, e.g. on another drive), otherwise copied. Only over a file that is missing
/// or empty (just created by the storage), never over data. Returns the files placed.
pub(crate) fn place(
    folder: &Path,
    renamed: &HashMap<usize, PathBuf>,
    files: &[FileInfo],
    wanted: impl Fn(usize) -> bool,
    reuse: &[ReuseFile],
) -> HashSet<usize> {
    let mut placed = HashSet::new();
    for r in reuse {
        let Some(fi) = files.get(r.file) else {
            continue;
        };
        if fi.len != r.len || fi.attrs.padding || !wanted(r.file) {
            continue;
        }
        let target = folder.join(renamed.get(&r.file).unwrap_or(&fi.relative_filename));
        if target == r.source {
            continue;
        }
        match std::fs::metadata(&target) {
            Ok(m) if m.is_file() && m.len() == 0 => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            _ => continue,
        }
        match std::fs::metadata(&r.source) {
            Ok(m) if m.is_file() && m.len() == r.len => {}
            _ => {
                tracing::info!(source = ?r.source, "file to reuse is gone or changed size");
                continue;
            }
        }
        if let Some(parent) = target.parent()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            tracing::warn!(?parent, "can't make the folder for a reused file: {e:#}");
            continue;
        }
        let _ = std::fs::remove_file(&target);
        let linked = r.exact && std::fs::hard_link(&r.source, &target).is_ok();
        if linked {
            tracing::info!(?target, from = r.from, "reused file: linked");
            placed.insert(r.file);
            continue;
        }
        match std::fs::copy(&r.source, &target) {
            Ok(_) => {
                tracing::info!(?target, from = r.from, "reused file: copied");
                placed.insert(r.file);
            }
            Err(e) => {
                tracing::warn!(?target, "can't copy a reused file: {e:#}");
                // Leave an empty file, as the storage made it.
                let _ = std::fs::remove_file(&target);
                let _ = std::fs::File::create(&target);
            }
        }
    }
    placed
}

impl Session {
    /// Files of a torrent about to be added that torrents in the list already have
    /// finished on disk (BEP 38). `collections` are the ones named outside the info dict
    /// (`TorrentFile::collections`).
    pub fn find_reusable(&self, info: &TorrentInfo, collections: &[Bytes]) -> Vec<ReuseFile> {
        let files: Vec<FileInfo> = info
            .iter_file_details_ext()
            .map(|fd| FileInfo {
                relative_filename: fd.details.filename.to_pathbuf(),
                offset_in_torrent: fd.offset,
                piece_range: fd.pieces,
                len: fd.details.len,
                attrs: fd.details.attrs(),
            })
            .collect();
        let torrents = self.list();
        let metas: Vec<_> = torrents
            .iter()
            .filter_map(|t| t.metadata.load_full().map(|m| (t, m)))
            .collect();
        let have: Vec<Have<'_>> = metas
            .iter()
            .map(|(t, m)| Have {
                id: t.id(),
                info_hash: t.info_hash(),
                name: t.name().unwrap_or_default(),
                info: &m.info,
                files: &m.file_infos,
                collections: AroundInfo::from_bytes(&m.torrent_bytes)
                    .map(|f| f.collections)
                    .unwrap_or_default(),
                folder: t.output_folder(),
                renamed: t.shared().renamed_files(),
                progress: t.file_progress(),
            })
            .collect();
        find(info, &files, collections, &have)
    }
}

/// The info hashes of torrents in the list whose files are inside `path` or hold it (a
/// folder being made into a torrent), for the new torrent's `similar` (BEP 38).
impl Session {
    pub fn similar_for(&self, path: &Path) -> Vec<Id20> {
        let torrents = self.list();
        let mut out = Vec::new();
        for t in torrents {
            let Some(m) = t.metadata.load_full() else {
                continue;
            };
            // A multi-file torrent's folder is its output folder; one file sits in it.
            let root = if m.info.is_multi_file() {
                Some(t.output_folder())
            } else {
                m.file_infos
                    .first()
                    .map(|f| t.output_folder().join(&f.relative_filename))
            };
            if root.is_some_and(|r| r.starts_with(path) || path.starts_with(&r)) {
                out.push(t.info_hash());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
