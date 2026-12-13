//! Settings › Import: what the page shows (`ImportData`) and what the user picked. Reading
//! the other app's files runs on a thread; adding the torrents is `App::run_import`.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
};

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::{
    AppWindow, ImportChip, ImportData, ImportPlace, ImportRow, ImportSource, ImportTile, format,
    import::{self, Client, Item, Place, State},
};

/// Rows shown before "Show all".
const FIRST_ROWS: usize = 8;

/// One torrent found, and whether it is picked.
pub struct Entry {
    pub item: Item,
    pub on: bool,
    /// Membrane already has it.
    pub dupe: bool,
}

impl Entry {
    fn needs_look(&self) -> bool {
        !self.dupe && (self.item.missing || self.item.torrent.is_none())
    }

    fn ready(&self) -> bool {
        !self.dupe && !self.needs_look()
    }
}

/// What the user chose under "How to bring them over".
#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub trust: bool,
    pub keep_paused: bool,
    pub keep_labels: bool,
    pub star_folders: bool,
    pub keep_limits: bool,
}

/// How an import went, for the done screen.
pub struct Outcome {
    pub client: Client,
    pub added: usize,
    pub paused: usize,
    pub checked: usize,
    /// Magnet links without a file list yet: neither checked nor started from progress.
    pub magnets: usize,
    pub skipped: Vec<(Item, &'static str)>,
}

/// An import the engine is still adding. A torrent with tens of thousands of files takes
/// seconds to set up, so the window shows a card over everything until all are in.
pub struct Job {
    pub outcome: Outcome,
    pub total: usize,
    pub done: usize,
    /// Still being added: info hash → (name, files, kept paused, checked).
    pub waiting: HashMap<String, (Item, bool, bool)>,
    /// The card shows once adding takes longer than a blink, so a quick import doesn't flash it.
    pub shown: bool,
    /// The user hid the card; the page shows the outcome when it is done.
    pub hidden: bool,
}

impl Job {
    /// One torrent is in the list now (`ok`) or could not be added.
    pub fn added(&mut self, hash: &str, ok: bool) {
        let Some((item, paused, checked)) = self.waiting.remove(hash) else {
            return;
        };
        self.done += 1;
        if !ok {
            let o = &mut self.outcome;
            o.added -= 1;
            o.paused -= usize::from(paused);
            o.checked -= usize::from(checked);
            o.skipped.insert(0, (item, "Could not add"));
        }
    }

    pub fn finished(&self) -> bool {
        self.waiting.is_empty()
    }

    pub fn push(&self, ui: &AppWindow) {
        let d = ui.global::<ImportData>();
        d.set_busy(self.shown && !self.hidden);
        d.set_busy_title(format!("Importing from {}", self.outcome.client.name()).into());
        d.set_busy_count(
            format!("{} of {} added", self.done, plural(self.total, "torrent")).into(),
        );
        d.set_busy_progress(if self.total == 0 {
            1.0
        } else {
            self.done as f32 / self.total as f32
        });
        // The biggest one still being set up is what takes the time.
        let big = self
            .waiting
            .values()
            .map(|(it, ..)| it)
            .max_by_key(|it| it.files);
        d.set_busy_detail(
            match big {
                Some(it) if it.files >= 1000 => format!(
                    "Setting up {} files of {}. This takes a moment.",
                    thousands(it.files),
                    it.display_name.as_ref().unwrap_or(&it.name)
                ),
                _ => "Adding them to your list, in the same folders as before.".to_owned(),
            }
            .into(),
        );
    }
}

/// 60000 → "60,000".
fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[derive(Default)]
pub struct ImportView {
    places: Vec<Place>,
    /// Places the user chose with "Choose a folder…".
    chosen: Vec<Place>,
    off: HashSet<PathBuf>,
    pub client: Option<Client>,
    entries: Vec<Entry>,
    scanned: HashMap<PathBuf, Vec<Item>>,
    unreadable: usize,
    generation: u64,
    scanning: bool,
    filter: usize,
    query: String,
    show_all: bool,
    pub running: Option<String>,
    /// Index into `entries` of each row on screen.
    shown: Vec<usize>,
    rows: Rc<VecModel<ImportRow>>,
    skipped_rows: Rc<VecModel<ImportRow>>,
    done: bool,
    include_missing: bool,
    /// Torrents of the last import the engine is still adding.
    pub job: Option<Job>,
}

impl ImportView {
    pub fn attach(&self, ui: &AppWindow) {
        let d = ui.global::<ImportData>();
        d.set_rows(ModelRc::from(self.rows.clone()));
        d.set_skipped(ModelRc::from(self.skipped_rows.clone()));
    }

    fn client(&self) -> Client {
        self.client.unwrap_or(Client::Qbit)
    }

    /// Places of the app on show, chosen folders first.
    fn places_of(&self, c: Client) -> Vec<&Place> {
        self.chosen
            .iter()
            .chain(&self.places)
            .filter(|p| p.client == c)
            .collect()
    }

    /// Opened (or "Check again"): look for both apps again. Returns the places to read.
    pub fn detect(&mut self) -> Vec<Place> {
        self.places = import::detect();
        self.done = false;
        if self.client.is_none() {
            // The app that has torrents; qBittorrent first.
            self.client = Some(
                [Client::Qbit, Client::Transmission]
                    .into_iter()
                    .find(|&c| {
                        self.places_of(c)
                            .iter()
                            .any(|p| !p.database && import::count(p) > 0)
                    })
                    .unwrap_or(Client::Qbit),
            );
        }
        self.check_running();
        self.scanned.clear();
        self.unread_places()
    }

    pub fn check_running(&mut self) {
        self.running = import::running::find(self.client());
    }

    /// Places of the app on show that are ticked and not read yet.
    pub fn unread_places(&mut self) -> Vec<Place> {
        let todo: Vec<Place> = self
            .places_of(self.client())
            .into_iter()
            .filter(|p| {
                !p.database && !self.off.contains(&p.dir) && !self.scanned.contains_key(&p.dir)
            })
            .cloned()
            .collect();
        if !todo.is_empty() {
            self.generation += 1;
            self.scanning = true;
        }
        todo
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The reading thread is back.
    pub fn scanned(
        &mut self,
        generation: u64,
        results: Vec<(PathBuf, import::Scan)>,
        have: &HashSet<String>,
    ) {
        if generation != self.generation {
            return;
        }
        self.scanning = false;
        self.unreadable = 0;
        for (dir, scan) in results {
            self.unreadable += scan.unreadable;
            self.scanned.insert(dir, scan.items);
        }
        self.rebuild(have);
    }

    /// Entries from the ticked places, without the same torrent twice.
    fn rebuild(&mut self, have: &HashSet<String>) {
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for p in self.places_of(self.client()) {
            if self.off.contains(&p.dir) {
                continue;
            }
            for item in self.scanned.get(&p.dir).into_iter().flatten() {
                if seen.insert(item.info_hash.clone()) {
                    let dupe = have.contains(&item.info_hash);
                    entries.push(Entry {
                        on: !dupe && (!item.missing || self.include_missing),
                        dupe,
                        item: item.clone(),
                    });
                }
            }
        }
        entries.sort_by_key(|e| (e.dupe, e.needs_look(), e.item.name.to_lowercase()));
        self.entries = entries;
        self.show_all = false;
    }

    pub fn pick_client(&mut self, c: Client) -> Vec<Place> {
        if self.client != Some(c) {
            self.client = Some(c);
            self.filter = 0;
            self.query.clear();
            self.entries.clear();
            self.done = false;
            self.check_running();
        }
        let todo = self.unread_places();
        if todo.is_empty() {
            self.scanning = false;
        }
        todo
    }

    /// A folder from "Choose a folder…". `None` when it holds neither app's torrents.
    pub fn choose(&mut self, place: Place) -> Vec<Place> {
        self.chosen.retain(|p| p.dir != place.dir);
        self.scanned.remove(&place.dir);
        self.off.remove(&place.dir);
        let c = place.client;
        self.chosen.insert(0, place);
        self.client = None;
        self.pick_client(c)
    }

    pub fn toggle_place(&mut self, i: usize, have: &HashSet<String>) -> Vec<Place> {
        let Some(dir) = self.places_of(self.client()).get(i).map(|p| p.dir.clone()) else {
            return Vec::new();
        };
        if !self.off.remove(&dir) {
            self.off.insert(dir);
        }
        let todo = self.unread_places();
        if todo.is_empty() {
            self.rebuild(have);
        }
        todo
    }

    pub fn set_filter(&mut self, f: usize) {
        self.filter = f;
        self.show_all = false;
    }

    pub fn set_query(&mut self, q: &str) {
        self.query = q.trim().to_lowercase();
    }

    pub fn show_all(&mut self) {
        self.show_all = true;
    }

    fn matches(&self, e: &Entry) -> bool {
        let kind = match self.filter {
            1 => e.ready(),
            2 => e.dupe,
            3 => e.needs_look(),
            _ => true,
        };
        kind && (self.query.is_empty()
            || e.item.name.to_lowercase().contains(&self.query)
            || e.item
                .folder()
                .to_string_lossy()
                .to_lowercase()
                .contains(&self.query))
    }

    pub fn toggle_row(&mut self, i: usize) {
        if let Some(e) = self.shown.get(i).and_then(|&k| self.entries.get_mut(k))
            && !e.dupe
        {
            e.on = !e.on;
        }
    }

    /// Ticks or clears every row the filter shows (not only the first few).
    pub fn toggle_all(&mut self) {
        let idx: Vec<usize> = (0..self.entries.len())
            .filter(|&k| self.matches(&self.entries[k]))
            .collect();
        let all_on = idx
            .iter()
            .all(|&k| self.entries[k].on || self.entries[k].dupe);
        for k in idx {
            let e = &mut self.entries[k];
            if !e.dupe {
                e.on = !all_on;
            }
        }
    }

    /// "Include torrents whose files are missing" changed: tick or clear those.
    pub fn set_include_missing(&mut self, on: bool) {
        if self.include_missing == on {
            return;
        }
        self.include_missing = on;
        for e in self
            .entries
            .iter_mut()
            .filter(|e| !e.dupe && e.item.missing)
        {
            e.on = on;
        }
    }

    pub fn options(ui: &AppWindow) -> Options {
        let d = ui.global::<ImportData>();
        Options {
            trust: d.get_trust() == 0,
            keep_paused: d.get_keep_paused(),
            keep_labels: d.get_keep_labels(),
            star_folders: d.get_star_folders(),
            keep_limits: d.get_keep_limits(),
        }
    }

    /// The picked torrents, taken out for adding; the rest stay as "skipped".
    pub fn take_picked(&mut self) -> (Vec<Item>, Vec<(Item, &'static str)>) {
        let mut picked = Vec::new();
        let mut skipped = Vec::new();
        for e in std::mem::take(&mut self.entries) {
            if e.on {
                picked.push(e.item);
            } else {
                let why = if e.dupe {
                    "Already in Membrane"
                } else if e.item.missing {
                    "Files missing"
                } else {
                    "Not picked"
                };
                skipped.push((e.item, why));
            }
        }
        // Read again next time: what was imported is a duplicate now.
        self.scanned.clear();
        (picked, skipped)
    }

    pub fn push(&mut self, ui: &AppWindow, existing_folders: &[PathBuf]) {
        let d = ui.global::<ImportData>();
        let client = self.client();
        d.set_source(if client == Client::Qbit { 0 } else { 1 });
        d.set_source_name(client.name().into());
        let sources: Vec<ImportSource> = [(Client::Qbit, "qB"), (Client::Transmission, "Tr")]
            .into_iter()
            .map(|(c, mono)| {
                let places = self.places_of(c);
                let count: usize = places.iter().map(|p| import::count(p)).sum();
                let sub = if places.is_empty() {
                    "Not found on this computer".to_owned()
                } else if places.iter().all(|p| p.database) {
                    "Keeps its torrents in a database".to_owned()
                } else {
                    plural(count, "torrent")
                };
                let path = match places.len() {
                    0 => String::new(),
                    1 => places[0].dir.display().to_string(),
                    n => format!(
                        "{n} places: {}",
                        places
                            .iter()
                            .map(|p| p.label.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                };
                ImportSource {
                    name: c.name().into(),
                    mono: mono.into(),
                    sub: sub.into(),
                    path: path.into(),
                    found: !places.is_empty(),
                }
            })
            .collect();
        d.set_sources(ModelRc::new(VecModel::from(sources)));

        let mine = self.places_of(client);
        let places: Vec<ImportPlace> = mine
            .iter()
            .map(|p| ImportPlace {
                title: p.label.clone().into(),
                path: p.dir.display().to_string().into(),
                count: if p.database {
                    "database".into()
                } else {
                    plural(import::count(p), "torrent").into()
                },
                on: !self.off.contains(&p.dir),
            })
            .collect();
        d.set_places(ModelRc::new(VecModel::from(places)));
        d.set_scanning(self.scanning);
        let note = if self.scanning {
            String::new()
        } else if mine.is_empty() {
            format!(
                "{} isn't on this computer, or keeps its torrents somewhere else. If you have its folder (a portable install or a backup), use Choose a folder.",
                client.name()
            )
        } else if mine.iter().all(|p| p.database) {
            "qBittorrent keeps its torrents in a database (torrents.db), which Membrane can't read yet. In qBittorrent, open Preferences › Advanced, set Resume data storage type to Fastresume files, restart it once, then close it and come back here.".to_owned()
        } else if self.entries.is_empty() && !self.done {
            let mut n = format!("No torrents found in {}.", client.name());
            if self.unreadable > 0 {
                n += &format!(" {} could not be read.", plural(self.unreadable, "file"));
            }
            n
        } else {
            String::new()
        };
        d.set_note(note.into());
        d.set_running(
            self.running
                .as_ref()
                .map(|r| format!("{r} is still open."))
                .unwrap_or_default()
                .into(),
        );
        let (hint, cmd) = match self.running.as_deref() {
            Some("transmission-daemon") if cfg!(unix) => (
                "Stop it first, so the two apps don't write to the same files at once:",
                "sudo systemctl stop transmission-daemon",
            ),
            Some(_) => (
                "Close it before you import, so the two apps don't write to the same files at once.",
                "",
            ),
            None => ("", ""),
        };
        d.set_running_hint(hint.into());
        d.set_running_cmd(cmd.into());

        let count =
            |f: &dyn Fn(&Entry) -> bool| self.entries.iter().filter(|e| f(e)).count() as i32;
        let chips = vec![
            ImportChip {
                label: "All".into(),
                count: self.entries.len() as i32,
            },
            ImportChip {
                label: "Ready".into(),
                count: count(&|e| e.ready()),
            },
            ImportChip {
                label: "Already in Membrane".into(),
                count: count(&|e| e.dupe),
            },
            ImportChip {
                label: "Need a look".into(),
                count: count(&|e| e.needs_look()),
            },
        ];
        d.set_chips(ModelRc::new(VecModel::from(chips)));
        d.set_filter(self.filter as i32);

        let matching: Vec<usize> = (0..self.entries.len())
            .filter(|&k| self.matches(&self.entries[k]))
            .collect();
        let shown: Vec<usize> = if self.show_all {
            matching.clone()
        } else {
            matching.iter().copied().take(FIRST_ROWS).collect()
        };
        let rows: Vec<ImportRow> = shown
            .iter()
            .map(|&k| row(&self.entries[k], client))
            .collect();
        crate::sync_model(&self.rows, rows);
        d.set_more(if shown.len() < matching.len() {
            format!("Show all {}", matching.len()).into()
        } else {
            SharedString::new()
        });
        let pickable: Vec<&Entry> = matching
            .iter()
            .map(|&k| &self.entries[k])
            .filter(|e| !e.dupe)
            .collect();
        d.set_all_state(match pickable.iter().filter(|e| e.on).count() {
            0 => 0,
            n if n == pickable.len() => 2,
            _ => 1,
        });
        self.shown = shown;

        let picked: Vec<&Entry> = self.entries.iter().filter(|e| e.on).collect();
        let bytes: u64 = picked.iter().map(|e| e.item.total_bytes).sum();
        let again: u64 = picked
            .iter()
            .filter(|e| e.item.missing)
            .map(|e| e.item.total_bytes)
            .sum();
        let pickable = self.entries.iter().filter(|e| !e.dupe).count();
        if self.entries.is_empty() {
            d.set_summary_bold(SharedString::new());
        } else {
            d.set_summary_bold(format!("{} of {}", picked.len(), pickable).into());
            let mut s = format!("selected · {}", format::size(bytes));
            s += &if again > 0 {
                format!(" · {} downloads again", format::size(again))
            } else {
                " · nothing to download again".to_owned()
            };
            d.set_summary(s.into());
        }
        d.set_blocked(
            self.running
                .as_ref()
                .map(|r| format!("Close {r} to import"))
                .unwrap_or_default()
                .into(),
        );
        d.set_can_import(
            !picked.is_empty() && self.running.is_none() && !self.scanning && self.job.is_none(),
        );
        d.set_import_label(format!("Import {}", plural(picked.len(), "torrent")).into());

        let label_word = if client == Client::Qbit {
            "Keep categories and tags"
        } else {
            "Keep labels"
        };
        d.set_labels_title(label_word.into());
        let checked_bytes: u64 = picked
            .iter()
            .filter(|e| e.item.have.is_some())
            .map(|e| e.item.total_bytes)
            .sum();
        d.set_trust_hint(
            format!(
                "Trust starts right away from {}'s saved progress. Recheck reads all {} first.",
                client.name(),
                format::size(checked_bytes)
            )
            .into(),
        );
        let mut folders: Vec<PathBuf> = Vec::new();
        for e in &picked {
            if !folders.contains(&e.item.save_dir) && !existing_folders.contains(&e.item.save_dir) {
                folders.push(e.item.save_dir.clone());
            }
        }
        d.set_star_hint(
            match folders.len() {
                0 => "Their folders are starred already".to_owned(),
                1 => format!("{} shows in the left menu", folders[0].display()),
                2 => format!(
                    "{} and {} show in the left menu",
                    folders[0].display(),
                    folders[1].display()
                ),
                n => format!(
                    "{}, {} and {} more show in the left menu",
                    folders[0].display(),
                    folders[1].display(),
                    n - 2
                ),
            }
            .into(),
        );
        let dupes = self.entries.iter().filter(|e| e.dupe).count();
        d.set_dupes_hint(format!("Matched by info hash · {dupes} found").into());
        if !self.done {
            d.set_phase(0);
        }
    }

    pub fn show_outcome(&mut self, ui: &AppWindow, o: &Outcome) {
        self.done = true;
        let d = ui.global::<ImportData>();
        d.set_phase(1);
        d.set_done_title(
            format!(
                "{} imported from {}",
                plural(o.added, "torrent"),
                o.client.name()
            )
            .into(),
        );
        d.set_done_hint(
            "They are in your list now, in the same folders as before. The other app was not changed: remove them there once you're happy, so they aren't seeded twice."
                .into(),
        );
        let tiles = vec![
            ImportTile {
                value: o.added.to_string().into(),
                label: "Imported".into(),
            },
            ImportTile {
                value: o
                    .added
                    .saturating_sub(o.checked + o.magnets)
                    .to_string()
                    .into(),
                label: "Started from saved progress".into(),
            },
            ImportTile {
                value: o.checked.to_string().into(),
                label: "Checking their files".into(),
            },
            ImportTile {
                value: o.paused.to_string().into(),
                label: "Kept paused".into(),
            },
        ];
        d.set_tiles(ModelRc::new(VecModel::from(tiles)));
        let skipped: Vec<ImportRow> = o
            .skipped
            .iter()
            .take(FIRST_ROWS)
            .map(|(item, why)| {
                let mut r = row(
                    &Entry {
                        item: item.clone(),
                        on: false,
                        dupe: false,
                    },
                    o.client,
                );
                r.state = (*why).into();
                r.tone = if matches!(*why, "Files missing" | "Could not add") {
                    3
                } else {
                    4
                };
                r.why = match *why {
                    "Files missing" => "Would download again",
                    "Could not add" => "See the message in your list",
                    "Already in Membrane" => "Same torrent",
                    _ => "Left out",
                }
                .into();
                r
            })
            .collect();
        crate::sync_model(&self.skipped_rows, skipped);
    }
}

pub fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

fn row(e: &Entry, client: Client) -> ImportRow {
    let it = &e.item;
    let kind = if it.torrent.is_none() {
        2
    } else if it.single_file.is_some() {
        0
    } else {
        1
    };
    let mut extra = Vec::new();
    if !it.renamed.is_empty() {
        extra.push(plural(it.renamed.len(), "renamed file"));
    }
    if it.skipped_files > 0 {
        extra.push(format!("{} skipped", plural(it.skipped_files, "file")));
    }
    let (state, tone, why) = if e.dupe {
        ("Already in Membrane".to_owned(), 4, "Same torrent, skipped")
    } else if it.missing {
        ("Files missing".to_owned(), 3, "Would download again")
    } else if it.torrent.is_none() {
        ("No file list yet".to_owned(), 4, "Added as a magnet link")
    } else {
        let s = match it.state {
            State::Downloading => "Downloading",
            State::Seeding => "Seeding",
            State::Paused => {
                if client == Client::Transmission {
                    "Stopped"
                } else {
                    "Paused"
                }
            }
            State::Completed => "Completed",
        };
        let tone = match it.state {
            State::Seeding => 0,
            State::Completed => 5,
            State::Downloading => 1,
            State::Paused => 2,
        };
        (s.to_owned(), tone, "")
    };
    ImportRow {
        on: e.on,
        locked: e.dupe,
        kind,
        name: it
            .display_name
            .clone()
            .unwrap_or_else(|| it.name.clone())
            .into(),
        size: if it.total_bytes > 0 {
            format::size(it.total_bytes).into()
        } else {
            "size unknown".into()
        },
        folder: it.save_dir.display().to_string().into(),
        label1: it.labels.first().cloned().unwrap_or_default().into(),
        label2: it.labels.get(1).cloned().unwrap_or_default().into(),
        extra: extra.join(" · ").into(),
        state: state.into(),
        tone,
        progress: it.progress,
        why: why.into(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn thousands() {
        assert_eq!(super::thousands(7), "7");
        assert_eq!(super::thousands(1000), "1,000");
        assert_eq!(super::thousands(60000), "60,000");
        assert_eq!(super::thousands(1234567), "1,234,567");
    }
}
