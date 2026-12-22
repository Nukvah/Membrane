//! Watched folders: Membrane adds the `.torrent` and `.magnet` files that land in them.
//!
//! Nothing runs while no folder is watched: no thread, no timer work. With folders, one
//! thread ([`os::Watcher`]) sleeps until the system reports a change. Files wait until they
//! have stopped changing for a second, then are read once (on a short-lived thread) and
//! handed to the app to add. Network shares, whose changes aren't reported reliably, are
//! listed now and then (names and sizes only); a folder that went away is looked for every
//! 30 seconds until it is back.
//!
//! Every file taken is remembered by path, size and time, so a torrent you removed isn't
//! added again even when the file stays. No UI or engine calls here.

pub mod os;
pub mod store;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use store::{After, Config, Entry, EntryState, Folder, Store, WatchSettings};

/// A file must stop changing for this long before it is read.
const SETTLE: Duration = Duration::from_secs(1);
/// A file that can't be read yet (still open for writing) is tried for this long.
const GIVE_UP: Duration = Duration::from_secs(120);
/// How often a missing folder is looked for.
const MISSING_EVERY: Duration = Duration::from_secs(30);
/// The window "many at once" counts in.
const BURST: Duration = Duration::from_secs(10);
/// Largest file read: a .torrent with v2 piece layers can be big, a magnet file is tiny.
pub const MAX_FILE: u64 = 64 << 20;
/// Entries kept per folder in its recent list.
pub const MAX_LOG: usize = 100;
/// Files remembered per folder.
const MAX_SEEN: usize = 20_000;

/// A file ready to be read and added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Take {
    pub folder: u32,
    pub path: PathBuf,
    /// For the seen set: path, size and time as found.
    pub seen_key: u64,
    pub tries: u32,
    pub first: Instant,
}

#[derive(Debug)]
struct Pending {
    folder: u32,
    size: u64,
    mtime: i64,
    changed: Instant,
    first: Instant,
    tries: u32,
    /// Asked for by hand (Add these, Try again, Add held): no "many at once" guard.
    force: bool,
    /// Next attempt after a failed read.
    not_before: Option<Instant>,
}

/// How a file turned out.
#[derive(Debug, Clone, Default)]
pub struct Done {
    pub state: EntryState,
    pub note: String,
    /// The torrent's name.
    pub name: String,
    pub size: Option<u64>,
    pub hash: Option<String>,
    /// What happened to the file afterwards.
    pub after: String,
}

/// How a folder stands right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderState {
    Watching,
    Paused,
    Missing,
    /// A network share: listed now and then.
    Polled,
}

pub struct Watch {
    store: Store,
    pub cfg: Config,
    watcher: Option<os::Watcher>,
    /// Each folder's remembered files.
    seen: HashMap<u32, HashSet<u64>>,
    /// Each folder's recent files, newest first.
    pub logs: HashMap<u32, Vec<Entry>>,
    pending: HashMap<PathBuf, Pending>,
    missing: HashMap<u32, Instant>,
    /// Network folders and when they are next listed.
    polled: HashMap<u32, Instant>,
    /// Files held back by the "many at once" guard, per folder.
    pub held: HashMap<u32, Vec<PathBuf>>,
    recent: HashMap<u32, VecDeque<Instant>>,
    /// Files being read on a worker thread.
    pub reading: HashSet<PathBuf>,
}

/// FNV-1a: the same in every run.
fn fnv(parts: &[&[u8]]) -> u64 {
    let mut h = 0xcbf29ce484222325_u64;
    for p in parts {
        for b in *p {
            h = (h ^ *b as u64).wrapping_mul(0x100000001b3);
        }
        h = (h ^ 0xff).wrapping_mul(0x100000001b3);
    }
    h
}

fn rel_text(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}

/// The recent-list key of a file: its place in the folder.
pub fn log_key(root: &Path, path: &Path) -> u64 {
    let r = rel_text(root, path);
    let r = if cfg!(windows) { r.to_lowercase() } else { r };
    fnv(&[r.as_bytes()])
}

fn seen_key(root: &Path, path: &Path, size: u64, mtime: i64) -> u64 {
    let r = rel_text(root, path);
    let r = if cfg!(windows) { r.to_lowercase() } else { r };
    fnv(&[r.as_bytes(), &size.to_le_bytes(), &mtime.to_le_bytes()])
}

fn stat(path: &Path) -> Option<(u64, i64)> {
    let m = std::fs::metadata(path).ok()?;
    if !m.is_file() {
        return None;
    }
    let t = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Some((m.len(), t))
}

/// The torrent and magnet files in a folder (and its subfolders if asked), names only.
pub fn list(root: &Path, subfolders: bool, magnets: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![(root.to_path_buf(), 0)];
    while let Some((d, depth)) = dirs.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(t) = e.file_type() else { continue };
            let p = e.path();
            if t.is_dir() {
                if subfolders && depth < os::MAX_DEPTH {
                    dirs.push((p, depth + 1));
                }
            } else if takes(&p, magnets) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Whether a folder with these settings takes this file.
pub fn takes(p: &Path, magnets: bool) -> bool {
    match p.extension().and_then(|e| e.to_str()) {
        Some(e) if e.eq_ignore_ascii_case("torrent") => true,
        Some(e) if e.eq_ignore_ascii_case("magnet") => magnets,
        _ => false,
    }
}

pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Watch {
    pub fn load(state: Option<&Path>) -> Self {
        let store = Store::new(state);
        let cfg = store.load_config();
        let mut w = Self {
            store,
            cfg,
            watcher: None,
            seen: HashMap::new(),
            logs: HashMap::new(),
            pending: HashMap::new(),
            missing: HashMap::new(),
            polled: HashMap::new(),
            held: HashMap::new(),
            recent: HashMap::new(),
            reading: HashSet::new(),
        };
        for f in &w.cfg.folders {
            let (seen, log) = w.store.load_data(f.id);
            w.seen.insert(f.id, seen.into_iter().collect());
            w.logs.insert(f.id, log);
        }
        w
    }

    fn save(&self) {
        self.store.save_config(&self.cfg);
    }

    fn save_data(&self, id: u32) {
        let seen: Vec<u64> = self
            .seen
            .get(&id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default();
        let log = self.logs.get(&id).map(Vec::as_slice).unwrap_or(&[]);
        self.store.save_data(id, &seen, log);
    }

    pub fn folder(&self, id: u32) -> Option<&Folder> {
        self.cfg.folders.iter().find(|f| f.id == id)
    }

    pub fn state(&self, f: &Folder) -> FolderState {
        if !f.on || !self.cfg.settings.on {
            FolderState::Paused
        } else if self.missing.contains_key(&f.id) {
            FolderState::Missing
        } else if self.polled.contains_key(&f.id) {
            FolderState::Polled
        } else {
            FolderState::Watching
        }
    }

    /// Starts, changes or stops the system watcher to match the folders, and looks through
    /// each folder once for what arrived while it wasn't watched. `sink` gets the watcher's
    /// events (on its thread).
    pub fn sync(&mut self, sink: &(impl Fn(os::Event) + Clone + Send + 'static)) {
        let active: Vec<&Folder> = if self.cfg.settings.on {
            self.cfg.folders.iter().filter(|f| f.on).collect()
        } else {
            Vec::new()
        };
        let ids: HashSet<u32> = active.iter().map(|f| f.id).collect();
        self.missing.retain(|id, _| ids.contains(id));
        self.pending.retain(|_, p| ids.contains(&p.folder));
        self.held.retain(|id, _| ids.contains(id));

        let mut specs = Vec::new();
        let mut polled = HashMap::new();
        let now = Instant::now();
        for f in &active {
            let path = PathBuf::from(&f.path);
            if !path.is_dir() {
                self.missing.entry(f.id).or_insert(now);
                continue;
            }
            self.missing.remove(&f.id);
            let network = os::is_network(&path);
            if network || specs.len() >= os::MAX_NOTIFIED {
                polled.insert(
                    f.id,
                    self.polled
                        .get(&f.id)
                        .copied()
                        .unwrap_or(now + self.network_every()),
                );
            }
            if !network && specs.len() < os::MAX_NOTIFIED {
                specs.push(os::Spec {
                    id: f.id,
                    path,
                    subfolders: f.subfolders,
                });
            }
        }
        self.polled = polled;
        if specs.is_empty() {
            self.watcher = None;
        } else if let Some(w) = &self.watcher {
            w.set(specs);
        } else {
            let s = sink.clone();
            self.watcher = os::Watcher::start(specs.clone(), s);
            if self.watcher.is_none() {
                // No notifications to be had: look now and then instead.
                for s in specs {
                    self.polled.insert(s.id, now + self.network_every());
                }
            }
        }
    }

    fn network_every(&self) -> Duration {
        Duration::from_secs(self.cfg.settings.network_secs.clamp(10, 3600) as u64)
    }

    /// Looks through a folder for files not taken yet.
    pub fn scan(&mut self, id: u32) {
        let Some(f) = self.folder(id).cloned() else {
            return;
        };
        if !f.on || !self.cfg.settings.on {
            return;
        }
        let root = PathBuf::from(&f.path);
        let waiting: HashSet<&str> = f.existing.iter().map(String::as_str).collect();
        for p in list(&root, f.subfolders, f.magnets) {
            if waiting.contains(rel_text(&root, &p).as_str()) {
                continue;
            }
            self.noticed(id, p, false);
        }
    }

    /// The system (or a listing) saw this file.
    pub fn noticed(&mut self, id: u32, path: PathBuf, force: bool) {
        let Some(f) = self.folder(id) else { return };
        if !f.on || !self.cfg.settings.on || !takes(&path, f.magnets) {
            return;
        }
        let root = PathBuf::from(&f.path);
        if !f.subfolders && path.parent() != Some(root.as_path()) {
            return;
        }
        let Some((size, mtime)) = stat(&path) else {
            return;
        };
        if !force
            && self
                .seen
                .get(&id)
                .is_some_and(|s| s.contains(&seen_key(&root, &path, size, mtime)))
        {
            return;
        }
        if self.reading.contains(&path) {
            return;
        }
        let now = Instant::now();
        match self.pending.get_mut(&path) {
            Some(p) => {
                if p.size != size || p.mtime != mtime {
                    p.size = size;
                    p.mtime = mtime;
                    p.changed = now;
                }
                p.force |= force;
            }
            None => {
                self.pending.insert(
                    path,
                    Pending {
                        folder: id,
                        size,
                        mtime,
                        changed: now,
                        first: now,
                        tries: 0,
                        force,
                        not_before: None,
                    },
                );
            }
        }
    }

    pub fn on_event(&mut self, e: os::Event, sink: &(impl Fn(os::Event) + Clone + Send + 'static)) {
        match e {
            os::Event::File { folder, path } => self.noticed(folder, path, false),
            os::Event::Rescan { folder } => self.scan(folder),
            os::Event::Gone { folder } => {
                if self.folder(folder).is_some_and(|f| f.on) {
                    self.missing.insert(folder, Instant::now());
                    self.pending.retain(|_, p| p.folder != folder);
                    self.sync(sink);
                }
            }
        }
    }

    /// Whether the app's one-second tick has anything to do here.
    pub fn busy(&self) -> bool {
        !self.pending.is_empty() || !self.missing.is_empty() || !self.polled.is_empty()
    }

    /// Every second while [`Self::busy`]: settled files come back to be read; missing folders
    /// and network shares are looked at when due.
    pub fn tick(&mut self, sink: &(impl Fn(os::Event) + Clone + Send + 'static)) -> Vec<Take> {
        let now = Instant::now();
        let mut back = false;
        for at in self.missing.values_mut() {
            if now >= *at + MISSING_EVERY {
                *at = now;
                back = true;
            }
        }
        if back {
            let found: Vec<u32> = self
                .missing
                .keys()
                .copied()
                .filter(|id| {
                    self.folder(*id)
                        .is_some_and(|f| Path::new(&f.path).is_dir())
                })
                .collect();
            if !found.is_empty() {
                for id in &found {
                    self.missing.remove(id);
                }
                self.sync(sink);
                for id in found {
                    self.scan(id);
                }
            }
        }
        let due: Vec<u32> = self
            .polled
            .iter()
            .filter(|(_, t)| now >= **t)
            .map(|(id, _)| *id)
            .collect();
        let every = self.network_every();
        for id in due {
            self.polled.insert(id, now + every);
            self.scan(id);
        }

        let mut ready: Vec<(PathBuf, Pending)> = Vec::new();
        let paths: Vec<PathBuf> = self.pending.keys().cloned().collect();
        for path in paths {
            let p = self.pending.get_mut(&path).expect("pending");
            if p.not_before.is_some_and(|t| now < t) {
                continue;
            }
            match stat(&path) {
                None => {
                    self.pending.remove(&path);
                }
                Some((size, mtime)) if size != p.size || mtime != p.mtime => {
                    p.size = size;
                    p.mtime = mtime;
                    p.changed = now;
                }
                Some(_) if now.duration_since(p.changed) >= SETTLE || p.not_before.is_some() => {
                    let p = self.pending.remove(&path).expect("pending");
                    ready.push((path, p));
                }
                Some(_) => {}
            }
        }

        // Many at once (a folder full of old files, a copied archive): held until asked.
        let mut by_folder: HashMap<u32, Vec<(PathBuf, Pending)>> = HashMap::new();
        for (path, p) in ready {
            by_folder.entry(p.folder).or_default().push((path, p));
        }
        let mut out = Vec::new();
        let limit = self.cfg.settings.ask_above as usize;
        for (id, files) in by_folder {
            let recent = self.recent.entry(id).or_default();
            while recent
                .front()
                .is_some_and(|t| now.duration_since(*t) > BURST)
            {
                recent.pop_front();
            }
            let (forced, normal): (Vec<_>, Vec<_>) =
                files.into_iter().partition(|(_, p)| p.force || p.tries > 0);
            let held = self.held.get(&id).map(Vec::len).unwrap_or(0);
            let hold = limit > 0 && (held > 0 || recent.len() + normal.len() > limit);
            let mut take = forced;
            if hold {
                let list = self.held.entry(id).or_default();
                for (path, _) in normal {
                    if !list.contains(&path) {
                        list.push(path);
                    }
                }
                let n = list.len();
                self.log_held(id, n);
            } else {
                take.extend(normal);
            }
            let recent = self.recent.entry(id).or_default();
            for _ in &take {
                recent.push_back(now);
            }
            let Some(root) = self.folder(id).map(|f| PathBuf::from(&f.path)) else {
                continue;
            };
            for (path, p) in take {
                self.reading.insert(path.clone());
                out.push(Take {
                    folder: id,
                    seen_key: seen_key(&root, &path, p.size, p.mtime),
                    path,
                    tries: p.tries,
                    first: p.first,
                });
            }
        }
        out
    }

    /// Reading failed (most likely still open in the program writing it): try again soon,
    /// or give up after two minutes.
    pub fn read_failed(&mut self, t: Take, why: &str) {
        self.reading.remove(&t.path);
        let now = Instant::now();
        if now.duration_since(t.first) >= GIVE_UP {
            self.finish(
                &t,
                Done {
                    state: EntryState::Failed,
                    note: format!("Couldn't read it · {why}"),
                    ..Default::default()
                },
            );
            return;
        }
        let Some((size, mtime)) = stat(&t.path) else {
            return;
        };
        let tries = t.tries + 1;
        let delay = Duration::from_secs((1u64 << tries.min(5)).min(30));
        if tries == 2 {
            self.log_waiting(&t);
        }
        self.pending.insert(
            t.path,
            Pending {
                folder: t.folder,
                size,
                mtime,
                changed: now,
                first: t.first,
                tries,
                force: true,
                not_before: Some(now + delay),
            },
        );
    }

    fn log_waiting(&mut self, t: &Take) {
        let Some(root) = self.folder(t.folder).map(|f| PathBuf::from(&f.path)) else {
            return;
        };
        let e = Entry {
            key: log_key(&root, &t.path),
            file: rel_text(&root, &t.path),
            magnet: is_magnet(&t.path),
            at: unix_now(),
            state: EntryState::Waiting,
            ..Default::default()
        };
        self.log(t.folder, e);
    }

    fn log_held(&mut self, id: u32, n: usize) {
        let e = Entry {
            key: fnv(&[b"held"]),
            file: String::new(),
            name: format!("{n} torrent files at once"),
            at: unix_now(),
            state: EntryState::Held,
            note: format!("{n} at once, asks above {}", self.cfg.settings.ask_above),
            ..Default::default()
        };
        self.log(id, e);
    }

    /// Adds or replaces an entry in a folder's recent list, and saves it.
    fn log(&mut self, id: u32, e: Entry) {
        let log = self.logs.entry(id).or_default();
        log.retain(|x| x.key != e.key);
        log.insert(0, e);
        log.truncate(MAX_LOG);
        self.save_data(id);
    }

    /// A file is done with: remembered so it isn't taken again, and listed.
    pub fn finish(&mut self, t: &Take, d: Done) {
        self.reading.remove(&t.path);
        let Some(f) = self.cfg.folders.iter_mut().find(|f| f.id == t.folder) else {
            return;
        };
        let counted = d.state == EntryState::Added;
        if counted {
            f.added += 1;
        }
        let root = PathBuf::from(&f.path);
        let seen = self.seen.entry(t.folder).or_default();
        seen.insert(t.seen_key);
        if seen.len() > MAX_SEEN {
            // Rare: forget an arbitrary half rather than grow without end.
            let keep: HashSet<u64> = seen.iter().copied().take(MAX_SEEN / 2).collect();
            *seen = keep;
            seen.insert(t.seen_key);
        }
        let e = Entry {
            key: log_key(&root, &t.path),
            file: rel_text(&root, &t.path),
            name: d.name,
            magnet: is_magnet(&t.path),
            size: d.size,
            at: unix_now(),
            state: d.state,
            note: d.note,
            after: d.after,
            hash: d.hash,
            ack: false,
        };
        if counted {
            self.save();
        }
        self.log(t.folder, e);
    }

    /// What a folder does with a file once taken.
    pub fn after_of(&self, id: u32) -> After {
        self.folder(id).map(|f| f.after).unwrap_or_default()
    }

    // ---- Changes from the page ----

    /// Adds a folder; the torrent files already in it wait for "Add these" or "Leave them".
    pub fn add_folder(
        &mut self,
        path: &Path,
        paused: bool,
        sink: &(impl Fn(os::Event) + Clone + Send + 'static),
    ) -> u32 {
        let text = path.display().to_string();
        if let Some(f) = self.cfg.folders.iter().find(|f| Path::new(&f.path) == path) {
            return f.id;
        }
        let id = self.cfg.folders.iter().map(|f| f.id).max().unwrap_or(0) + 1;
        let existing = list(path, false, true)
            .iter()
            .map(|p| rel_text(path, p))
            .collect();
        self.cfg.folders.push(Folder {
            id,
            path: text,
            on: true,
            subfolders: false,
            magnets: true,
            save_dir: None,
            paused,
            after: After::Leave,
            added: 0,
            created: unix_now(),
            existing,
        });
        self.seen.insert(id, HashSet::new());
        self.logs.insert(id, Vec::new());
        self.save();
        self.sync(sink);
        id
    }

    pub fn remove_folder(&mut self, id: u32, sink: &(impl Fn(os::Event) + Clone + Send + 'static)) {
        self.cfg.folders.retain(|f| f.id != id);
        self.seen.remove(&id);
        self.logs.remove(&id);
        self.held.remove(&id);
        self.recent.remove(&id);
        self.store.remove_data(id);
        self.save();
        self.sync(sink);
    }

    /// Replaces a folder's settings; a new path starts it afresh.
    pub fn set_folder(&mut self, f: Folder, sink: &(impl Fn(os::Event) + Clone + Send + 'static)) {
        let Some(old) = self.cfg.folders.iter_mut().find(|x| x.id == f.id) else {
            return;
        };
        let moved = old.path != f.path;
        let rewatch =
            moved || old.on != f.on || old.subfolders != f.subfolders || old.magnets != f.magnets;
        let id = f.id;
        *old = f;
        if moved {
            let root = PathBuf::from(&old.path);
            old.existing = list(&root, old.subfolders, old.magnets)
                .iter()
                .map(|p| rel_text(&root, p))
                .collect();
            old.added = 0;
            old.created = unix_now();
            self.seen.insert(id, HashSet::new());
            self.logs.insert(id, Vec::new());
            self.held.remove(&id);
            self.save_data(id);
        }
        self.save();
        if rewatch {
            self.missing.remove(&id);
            self.pending.retain(|_, p| p.folder != id);
            self.sync(sink);
            self.scan(id);
        }
    }

    /// The answer to "N torrent files are already in this folder".
    pub fn existing(&mut self, id: u32, take: bool) {
        let Some(f) = self.cfg.folders.iter_mut().find(|f| f.id == id) else {
            return;
        };
        let root = PathBuf::from(&f.path);
        let files: Vec<PathBuf> = std::mem::take(&mut f.existing)
            .into_iter()
            .map(|r| root.join(r))
            .collect();
        self.save();
        if take {
            for p in files {
                self.noticed(id, p, true);
            }
        } else {
            let seen = self.seen.entry(id).or_default();
            for p in files {
                if let Some((size, mtime)) = stat(&p) {
                    seen.insert(seen_key(&root, &p, size, mtime));
                }
            }
            self.save_data(id);
        }
    }

    /// "Add" on held files.
    pub fn take_held(&mut self, id: u32) {
        let files = self.held.remove(&id).unwrap_or_default();
        if let Some(log) = self.logs.get_mut(&id) {
            log.retain(|e| e.state != EntryState::Held);
        }
        self.save_data(id);
        for p in files {
            self.noticed(id, p, true);
        }
    }

    /// "Try again" on a file in the recent list.
    pub fn retry(&mut self, id: u32, key: u64) -> bool {
        let Some(f) = self.folder(id) else {
            return false;
        };
        let root = PathBuf::from(&f.path);
        let Some(e) = self
            .logs
            .get(&id)
            .and_then(|l| l.iter().find(|e| e.key == key))
        else {
            return false;
        };
        if e.state == EntryState::Held {
            self.take_held(id);
            return true;
        }
        let path = root.join(&e.file);
        if !path.is_file() {
            if let Some(e) = self
                .logs
                .get_mut(&id)
                .and_then(|l| l.iter_mut().find(|e| e.key == key))
            {
                e.note = "The file is gone".into();
            }
            self.save_data(id);
            return false;
        }
        if let Some((size, mtime)) = stat(&path)
            && let Some(s) = self.seen.get_mut(&id)
        {
            s.remove(&seen_key(&root, &path, size, mtime));
        }
        self.noticed(id, path, true);
        true
    }

    pub fn set_settings(
        &mut self,
        s: WatchSettings,
        sink: &(impl Fn(os::Event) + Clone + Send + 'static),
    ) {
        let rewatch = s.on != self.cfg.settings.on;
        let every = s.network_secs != self.cfg.settings.network_secs;
        self.cfg.settings = s;
        self.save();
        if every {
            let next = Instant::now() + self.network_every();
            for t in self.polled.values_mut() {
                *t = next;
            }
        }
        if rewatch {
            self.sync(sink);
            if self.cfg.settings.on {
                let ids: Vec<u32> = self.cfg.folders.iter().map(|f| f.id).collect();
                for id in ids {
                    self.scan(id);
                }
            }
        }
    }

    /// Problems not looked at yet (for the sidebar), and per folder.
    pub fn problems(&self, id: Option<u32>) -> usize {
        self.logs
            .iter()
            .filter(|(f, _)| id.is_none_or(|i| i == **f))
            .flat_map(|(_, l)| l.iter())
            .filter(|e| e.state.is_problem() && !e.ack)
            .count()
    }

    /// The page was left: its problems count as seen.
    pub fn ack(&mut self) {
        let ids: Vec<u32> = self
            .logs
            .iter()
            .filter(|(_, l)| l.iter().any(|e| e.state.is_problem() && !e.ack))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            if let Some(l) = self.logs.get_mut(&id) {
                for e in l.iter_mut() {
                    e.ack = true;
                }
            }
            self.save_data(id);
        }
    }

    pub fn missing_count(&self) -> usize {
        self.missing.len()
    }

    /// The system watcher's thread is running.
    pub fn watching(&self) -> bool {
        self.watcher.is_some()
    }

    pub fn polled_count(&self) -> usize {
        self.polled.len()
    }
}

pub fn is_magnet(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("magnet"))
}

/// The magnet link in a `.magnet` file: the first line that is one.
pub fn magnet_in(text: &str) -> Option<String> {
    text.lines()
        .map(|l| l.trim().trim_start_matches('\u{feff}'))
        .find(|l| l.len() > 8 && l[..8].eq_ignore_ascii_case("magnet:?"))
        .map(str::to_owned)
}

/// What to do with a file once taken. Returns the line shown beside it.
pub fn afterwards(path: &Path, after: After) -> String {
    match after {
        After::Leave => "File left where it is".into(),
        After::Rename => {
            let mut to = PathBuf::from(format!("{}.added", path.display()));
            let mut n = 2;
            while to.exists() && n < 100 {
                to = PathBuf::from(format!("{}.{n}.added", path.display()));
                n += 1;
            }
            match std::fs::rename(path, &to) {
                Ok(()) => "Renamed to .added".into(),
                Err(e) => format!("Couldn't rename it · {}", short_error(&e)),
            }
        }
        After::Recycle => match store::recycle(path) {
            Ok(()) if cfg!(windows) => "Moved to the Recycle Bin".into(),
            Ok(()) => "Moved to the Trash".into(),
            Err(e) => format!(
                "Couldn't move it to the {} · {e}",
                if cfg!(windows) {
                    "Recycle Bin"
                } else {
                    "Trash"
                }
            ),
        },
    }
}

pub fn short_error(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => "no permission".into(),
        std::io::ErrorKind::NotFound => "the file is gone".into(),
        _ => {
            #[cfg(windows)]
            if e.raw_os_error() == Some(32) {
                return "still open in another program".into();
            }
            e.to_string()
        }
    }
}

#[cfg(test)]
mod tests;
