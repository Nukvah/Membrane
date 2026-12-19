//! Moving the torrents of an older Membrane over: librqbit's `session.json` plus the three
//! files Membrane kept beside it (`renames.txt`, `priorities.txt`, `sequential.txt`). Read
//! once, on the first start without a `torrents.json`; the `.torrent` and `.bitv` files
//! keep their names, so they need no moving.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
};

use serde::Deserialize;
use tracing::{info, warn};

use super::Entry;

const SESSION: &str = "session.json";
const RENAMES: &str = "renames.txt";
const PRIORITIES: &str = "priorities.txt";
const SEQUENTIAL: &str = "sequential.txt";

#[derive(Deserialize)]
struct OldSession {
    #[serde(default)]
    torrents: HashMap<String, OldTorrent>,
}

#[derive(Deserialize)]
struct OldTorrent {
    info_hash: String,
    #[serde(default)]
    trackers: Vec<String>,
    output_folder: PathBuf,
    #[serde(default)]
    only_files: Option<Vec<usize>>,
    #[serde(default)]
    is_paused: bool,
}

/// The torrents of an older Membrane in `folder`, or `None` if there is no `session.json`.
/// A damaged one is put aside as `session.json.damaged`, as the old store did, and counts
/// as an empty list.
pub(super) fn read_old(folder: &Path) -> Option<Vec<Entry>> {
    let file = folder.join(SESSION);
    let bytes = std::fs::read(&file).ok()?;
    let old: OldSession = match serde_json::from_slice(&bytes) {
        Ok(s) => s,
        Err(e) => {
            let aside = folder.join(format!("{SESSION}.damaged"));
            warn!(error = %e, ?aside, "the old session file is damaged; starting with no torrents");
            if let Err(e) = std::fs::rename(&file, &aside) {
                warn!(error = %e, "error moving the old session file aside");
            }
            return Some(Vec::new());
        }
    };
    let renames = read_renames(folder);
    let priorities = read_priorities(folder);
    let sequential = read_sequential(folder);

    let mut entries: Vec<Entry> = old
        .torrents
        .into_iter()
        .filter_map(|(id, t)| {
            let Ok(id) = id.parse::<usize>() else {
                warn!(id, "skipping an old saved torrent with a bad id");
                return None;
            };
            let hash = t.info_hash.to_ascii_lowercase();
            let mut trackers = t.trackers;
            trackers.sort();
            trackers.dedup();
            Some(Entry {
                id,
                folder: t.output_folder,
                files: t.only_files,
                paused: t.is_paused,
                trackers,
                web_seeds: None,
                http_seeds: Vec::new(),
                sequential: sequential.contains(&hash),
                high_priority: priorities.get(&hash).cloned().unwrap_or_default(),
                max_priority: Vec::new(),
                renamed: renames.get(&hash).cloned().unwrap_or_default(),
                reused: Default::default(),
                info_hash: hash,
            })
        })
        .collect();
    entries.sort_by_key(|e| e.id);
    info!(
        torrents = entries.len(),
        "moved the old session over to {}",
        super::LIST_FILE
    );
    Some(entries)
}

/// Delete the old files once `torrents.json` holds what they did.
pub(super) fn delete_old(folder: &Path) {
    for name in [SESSION, RENAMES, PRIORITIES, SEQUENTIAL] {
        let file = folder.join(name);
        if let Err(e) = std::fs::remove_file(&file)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            warn!(error = %e, ?file, "error removing an old file");
        }
    }
}

/// `renames.txt`: `<info hash>\t<index>\t<path inside the torrent>` per line.
fn read_renames(folder: &Path) -> HashMap<String, BTreeMap<usize, String>> {
    let mut map: HashMap<String, BTreeMap<usize, String>> = HashMap::new();
    for line in read_lines(folder, RENAMES) {
        let mut parts = line.splitn(3, '\t');
        let (Some(hash), Some(index), Some(rel)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Ok(index) = index.parse::<usize>() else {
            continue;
        };
        if !rel.is_empty() {
            map.entry(hash.to_ascii_lowercase())
                .or_default()
                .insert(index, rel.to_owned());
        }
    }
    map
}

/// `priorities.txt`: `<info hash> <index>,<index>…` per line.
fn read_priorities(folder: &Path) -> HashMap<String, Vec<usize>> {
    read_lines(folder, PRIORITIES)
        .iter()
        .filter_map(|line| {
            let (hash, list) = line.split_once(' ')?;
            let files: Vec<usize> = list
                .split(',')
                .filter_map(|s| s.trim().parse().ok())
                .collect();
            (!files.is_empty()).then(|| (hash.to_ascii_lowercase(), files))
        })
        .collect()
}

/// `sequential.txt`: an info hash per line.
fn read_sequential(folder: &Path) -> BTreeSet<String> {
    read_lines(folder, SEQUENTIAL)
        .iter()
        .map(|l| l.trim().to_ascii_lowercase())
        .filter(|l| !l.is_empty())
        .collect()
}

fn read_lines(folder: &Path, name: &str) -> Vec<String> {
    std::fs::read_to_string(folder.join(name))
        .map(|t| t.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}
