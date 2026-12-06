//! Fills the detail bubble (the `DetailData` global) for the focused torrent.
//! Only the tab on screen is built, at most once a second.

use std::{
    collections::{HashMap, VecDeque},
    net::IpAddr,
    path::Path,
    rc::Rc,
    time::Duration,
};

use membrane_core::{
    Detail, Engine, Priority, Status, TorrentRow, TrackerStatus, Want,
};
use slint::{ComponentHandle, Image, ModelRc, SharedString, VecModel};

use crate::{
    AppWindow, CountryChip, DetailData, NameSeg, PeerItem, PieceDot, SourceCard,
    TrackerItem, TreeItem, format,
    geo::{self, Country},
    sync_model,
    tree::{FileTree, Line},
    tree_model::TreeModel,
};

/// The pieces grid: 7 dots high, as many columns as fit the tile (42 at the default size).
/// Most dots the pieces grid shows, however big the window.
const MAX_DOTS: usize = 4000;
/// Seconds of speed history in the chart.
const HISTORY: usize = 60;
/// How long a dot stays "just finished".
const NEW_TICKS: u8 = 3;
/// Country chips shown above the peers table.
const MAX_CHIPS: usize = 9;

pub const OVERVIEW: usize = 0;
pub const TRACKERS: usize = 1;
pub const PEERS: usize = 2;
pub const FILES: usize = 3;
pub const SPEED: usize = 4;

#[derive(Default)]
pub struct DetailView {
    pub tab: usize,
    id: Option<usize>,
    /// Down/up speed per torrent, newest last. Kept for every torrent so the chart is
    /// full as soon as one is selected.
    history: HashMap<usize, VecDeque<(f64, f64)>>,
    /// Pieces we had per cell last time, and how long each cell stays "new".
    prev_have: Vec<u32>,
    /// Down and up limits of the shown torrent in bytes per second (its own or the
    /// global one, whichever is lower), drawn on the speed chart.
    pub limits: (Option<f64>, Option<f64>),
    /// Pieces of the shown torrent, as last seen: no more dots than pieces.
    total_pieces: Option<usize>,
    new_ticks: Vec<u8>,
    /// The torrent whose files `models.files` shows.
    tree_id: Option<usize>,
    /// What the Files tab search box holds.
    file_query: String,
    flags: HashMap<Country, Option<Image>>,
    country_filter: Option<Country>,
    /// Chip order, so a click maps back to a country.
    chips: Vec<Country>,
    models: Models,
}

struct Models {
    dots: Rc<VecModel<PieceDot>>,
    trackers: Rc<VecModel<TrackerItem>>,
    sources: Rc<VecModel<SourceCard>>,
    countries: Rc<VecModel<CountryChip>>,
    peers: Rc<VecModel<PeerItem>>,
    files: Rc<TreeModel<TreeItem>>,
}

impl Default for Models {
    fn default() -> Self {
        Self {
            dots: Rc::default(),
            trackers: Rc::default(),
            sources: Rc::default(),
            countries: Rc::default(),
            peers: Rc::default(),
            files: Rc::new(TreeModel::new(tree_item)),
        }
    }
}

impl DetailView {
    pub fn attach(&self, ui: &AppWindow) {
        let d = ui.global::<DetailData>();
        let m = &self.models;
        d.set_dots(ModelRc::from(m.dots.clone()));
        d.set_trackers(ModelRc::from(m.trackers.clone()));
        d.set_sources(ModelRc::from(m.sources.clone()));
        d.set_countries(ModelRc::from(m.countries.clone()));
        d.set_peers(ModelRc::from(m.peers.clone()));
        d.set_files(ModelRc::from(m.files.clone()));
    }

    /// Call once a second with every row, before [`DetailView::refresh`].
    pub fn record_speeds(&mut self, rows: &[TorrentRow]) {
        self.history.retain(|id, _| rows.iter().any(|r| r.id == *id));
        for r in rows {
            let h = self.history.entry(r.id).or_default();
            h.push_back((r.down_speed, r.up_speed));
            while h.len() > HISTORY {
                h.pop_front();
            }
        }
    }

    pub fn refresh(&mut self, engine: &Engine, row: Option<&TorrentRow>, ui: &AppWindow) {
        let d = ui.global::<DetailData>();
        let row = row.filter(|r| !r.pending);
        let Some(row) = row else {
            if self.id.take().is_some() {
                self.clear();
            }
            d.set_has_selection(false);
            return;
        };
        if self.id != Some(row.id) {
            self.id = Some(row.id);
            self.clear();
            self.country_filter = None;
            d.set_adding_tracker(false);
            // A search belongs to one torrent's files.
            self.file_query.clear();
            d.set_file_query(SharedString::new());
            d.set_file_matches(SharedString::new());
        }
        let want = Want {
            cells: if self.tab == OVERVIEW {
                // One dot per piece while they fit at the smallest size, else as many as fit.
                (d.get_pieces_capacity().max(1) as usize)
                    .min(self.total_pieces.unwrap_or(usize::MAX))
                    .min(MAX_DOTS)
            } else {
                0
            },
            peers: self.tab == PEERS,
            trackers: self.tab == TRACKERS,
            files: self.tab == FILES,
            // Paths only to build the tree; after that progress and priorities are enough.
            file_paths: self.tab == FILES && self.tree_id != Some(row.id),
        };
        let Some(detail) = engine.detail(row.id, want) else {
            d.set_has_selection(false);
            return;
        };
        d.set_has_selection(true);
        d.set_tab(self.tab as i32);
        d.set_title(row.name.as_str().into());
        d.set_subtitle(subtitle(row).into());
        d.set_live(detail.live);
        d.set_tracker_count(count(detail.tracker_count));
        d.set_peer_count(count(if detail.live { row.peers_live as usize } else { 0 }));
        d.set_file_count(count(detail.file_count));

        match self.tab {
            OVERVIEW => self.overview(row, &detail, &d),
            TRACKERS => self.trackers(&detail, &d),
            PEERS => self.peers(&detail, &d),
            FILES => self.files(row, &detail, &d),
            SPEED => self.speed(row, &d),
            _ => {}
        }
    }

    fn clear(&mut self) {
        self.prev_have.clear();
        self.new_ticks.clear();
        self.total_pieces = None;
        self.tree_id = None;
        *self.models.files.tree.borrow_mut() = FileTree::default();
        self.models.files.reset();
        let m = &self.models;
        m.dots.clear();
        m.trackers.clear();
        m.sources.clear();
        m.countries.clear();
        m.peers.clear();
        self.tree_id = None;
        *m.files.tree.borrow_mut() = FileTree::default();
        m.files.reset();
    }

    fn flag(&mut self, c: Country) -> Image {
        self.flags
            .entry(c)
            .or_insert_with(|| geo::flag_image(c))
            .clone()
            .unwrap_or_default()
    }

    // ---- Overview ----

    fn overview(&mut self, row: &TorrentRow, detail: &Detail, d: &DetailData) {
        self.pieces(detail, d);

        // The rail: percent floored, so 100 only shows once it's really done.
        let progress = row.progress();
        d.set_stat_percent(format!("{:.0}", (progress * 100.0).floor()).into());
        d.set_stat_progress(progress);
        let running = matches!(row.status, Status::Downloading | Status::Seeding | Status::Stalled);
        let speed = |v: f64| if running { format::speed(v) } else { "–".to_owned() };
        d.set_stat_down(speed(row.down_speed).into());
        d.set_stat_up(speed(row.up_speed).into());
        d.set_stat_peers(
            if detail.live {
                format!("{} / {}", row.peers_live, row.peers_seen)
            } else {
                "–".to_owned()
            }
            .into(),
        );

        d.set_stat_downloaded(
            format!(
                "{} of {}",
                format::size(row.done_bytes),
                format::size(row.total_bytes)
            )
            .into(),
        );
        d.set_stat_uploaded(
            format!("{} · {:.2}", format::size(row.uploaded_bytes), row.ratio()).into(),
        );
        d.set_stat_left(
            match (row.status, row.eta) {
                (Status::Seeding, _) => "Done".to_owned(),
                (_, Some(eta)) => format::eta(eta),
                (Status::Stalled, _) => "∞".to_owned(),
                _ => "–".to_owned(),
            }
            .into(),
        );
        d.set_stat_availability(
            detail
                .availability
                .map_or_else(|| "–".to_owned(), |a| format!("{a:.2}"))
                .into(),
        );
        d.set_stat_save(short_path(&detail.save_path).into());
        let hash = &detail.info_hash;
        d.set_stat_hash(
            if hash.len() > 8 {
                format!("{}…{}", &hash[..4], &hash[hash.len() - 4..])
            } else {
                hash.clone()
            }
            .into(),
        );
        d.set_info_hash(hash.as_str().into());
    }

    // ---- Speed ----

    fn speed(&mut self, row: &TorrentRow, d: &DetailData) {
        let empty = VecDeque::new();
        let h = self.history.get(&row.id).unwrap_or(&empty);
        let (down, up) = h.back().copied().unwrap_or_default();
        let down_text = format::speed(down);
        let (value, unit) = down_text.split_once(' ').unwrap_or((&down_text, ""));
        d.set_down_value(value.into());
        d.set_down_unit(unit.into());
        d.set_up_value(format::speed(up).into());
        let size = (d.get_chart_width() as f64, d.get_chart_height() as f64);
        let c = chart(h, self.limits, size);
        d.set_down_line(c.down.into());
        d.set_down_area(c.down_area.into());
        d.set_up_line(c.up.into());
        let labels: Vec<SharedString> = c.labels.into_iter().map(Into::into).collect();
        d.set_speed_labels(ModelRc::from(labels.as_slice()));
        d.set_down_limit_line(c.down_limit.into());
        d.set_up_limit_line(c.up_limit.into());
        d.set_down_limit_y(c.down_limit_y.unwrap_or(-1.0));
        d.set_up_limit_y(c.up_limit_y.unwrap_or(-1.0));
        let limit = |v: Option<f64>| v.map(|v| format!("limit {}", format::speed(v))).unwrap_or_default();
        d.set_down_limit_text(limit(self.limits.0).into());
        d.set_up_limit_text(limit(self.limits.1).into());
    }

    fn pieces(&mut self, detail: &Detail, d: &DetailData) {
        let cells = &detail.cells;
        if detail.total_pieces > 0 {
            self.total_pieces = Some(detail.total_pieces as usize);
        }
        if self.prev_have.len() != cells.len() {
            self.prev_have = cells.iter().map(|c| c.have).collect();
            self.new_ticks = vec![0; cells.len()];
        }
        let dots: Vec<PieceDot> = cells
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let complete = c.pieces > 0 && c.have >= c.pieces;
                if complete && self.prev_have[i] < c.pieces {
                    self.new_ticks[i] = NEW_TICKS;
                }
                self.prev_have[i] = c.have;
                let new = self.new_ticks[i] > 0;
                self.new_ticks[i] = self.new_ticks[i].saturating_sub(1);
                // The ribbon tells partly done apart from have and missing.
                let ribbon = match (complete, c.inflight_from) {
                    (true, _) => 1,
                    (false, Some(_)) => 3,
                    _ if c.have > 0 => 2,
                    _ => 0,
                };
                let state = match (complete, new, c.inflight_from) {
                    (true, true, _) => 2,
                    (true, false, _) => 1,
                    (false, _, Some(_)) => 3,
                    // Mostly there counts as have; the dot is a summary of its pieces.
                    (false, _, None) if c.have * 2 >= c.pieces && c.pieces > 0 => 1,
                    _ => 0,
                };
                PieceDot { state, ribbon }
            })
            .collect();
        sync_model(&self.models.dots, dots);

        d.set_pieces_summary(
            if detail.live {
                format!(
                    "{} of {} · {} in flight",
                    thousands(detail.have_pieces),
                    thousands(detail.total_pieces),
                    detail.inflight_pieces
                )
            } else {
                format!(
                    "{} of {}",
                    thousands(detail.have_pieces),
                    thousands(detail.total_pieces)
                )
            }
            .into(),
        );

    }

    // ---- Trackers ----

    fn trackers(&mut self, detail: &Detail, d: &DetailData) {
        let items: Vec<TrackerItem> = detail
            .trackers
            .iter()
            .map(|t| {
                let (status, label) = match t.status {
                    TrackerStatus::Updating => (0, "Updating".to_owned()),
                    TrackerStatus::Working => (1, "Working".to_owned()),
                    TrackerStatus::TimedOut => (2, "Timed out".to_owned()),
                    TrackerStatus::Error => (3, t.message.clone().unwrap_or_else(|| "Error".into())),
                    TrackerStatus::Stopped => (4, "Stopped".to_owned()),
                };
                let next = match (t.status, t.next_announce) {
                    (TrackerStatus::Stopped, _) => "–".to_owned(),
                    (TrackerStatus::Updating, _) => "now".to_owned(),
                    (TrackerStatus::Working, Some(n)) => format!("in {}", short_duration(n)),
                    (_, Some(n)) => format!("retry in {}", short_duration(n)),
                    (_, None) => "–".to_owned(),
                };
                let num = |v: Option<u32>| match (t.status, v) {
                    (TrackerStatus::Working, Some(n)) => n.to_string(),
                    _ => "–".to_owned(),
                };
                TrackerItem {
                    url: t.url.as_str().into(),
                    status,
                    label: label.into(),
                    seeds: num(t.seeds).into(),
                    peers: num(t.peers).into(),
                    next: next.into(),
                }
            })
            .collect();
        sync_model(&self.models.trackers, items);

        let s = &detail.sources;
        let peers = |n: u32| if n == 1 { "1 peer".to_owned() } else { format!("{n} peers") };
        let off = if detail.private { "Private torrent" } else { "Turned off" };
        let card = |title: &str, src: Option<membrane_core::SourceCount>, detail_text: String| {
            match src {
                Some(c) if !detail.live => SourceCard {
                    title: title.into(),
                    value: peers(c.known).into(),
                    detail: "Not running".into(),
                    on: false,
                },
                Some(c) => SourceCard {
                    title: title.into(),
                    value: peers(c.known).into(),
                    detail: detail_text.into(),
                    on: true,
                },
                None => SourceCard {
                    title: title.into(),
                    value: "Off".into(),
                    detail: off.into(),
                    on: false,
                },
            }
        };
        let connected = |c: Option<membrane_core::SourceCount>| {
            let n = c.map_or(0, |c| c.connected);
            format!("{n} connected now")
        };
        let cards = vec![
            card(
                "DHT",
                s.dht,
                match s.dht_nodes {
                    Some(n) => format!("{n} nodes in routing table"),
                    None => connected(s.dht),
                },
            ),
            card("PEER EXCHANGE", s.pex, format!("from connected peers · {}", connected(s.pex))),
            card("LOCAL DISCOVERY", s.lsd, "on this network".into()),
        ];
        sync_model(&self.models.sources, cards);
        let _ = d;
    }

    // ---- Peers ----

    fn peers(&mut self, detail: &Detail, d: &DetailData) {
        let mut peers: Vec<(&membrane_core::Peer, Option<Country>)> = detail
            .peers
            .iter()
            .map(|p| (p, geo::country(p.addr.ip())))
            .collect();
        peers.sort_by(|a, b| {
            b.0.down_speed
                .total_cmp(&a.0.down_speed)
                .then(b.0.up_speed.total_cmp(&a.0.up_speed))
                .then(a.0.addr.cmp(&b.0.addr))
        });

        let mut by_country: Vec<(Country, usize)> = Vec::new();
        for (_, c) in &peers {
            if let Some(c) = c {
                match by_country.iter_mut().find(|(x, _)| x == c) {
                    Some(e) => e.1 += 1,
                    None => by_country.push((*c, 1)),
                }
            }
        }
        by_country.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        by_country.truncate(MAX_CHIPS);
        // Keep the chosen country as a chip even when it falls out of the top ones.
        if let Some(f) = self.country_filter
            && !by_country.iter().any(|(c, _)| *c == f)
        {
            let n = peers.iter().filter(|(_, c)| *c == Some(f)).count();
            if n == 0 {
                self.country_filter = None;
            } else {
                by_country.push((f, n));
            }
        }
        self.chips = by_country.iter().map(|(c, _)| *c).collect();
        let chips: Vec<CountryChip> = by_country
            .iter()
            .map(|&(c, n)| CountryChip {
                code: geo::code_str(c).into(),
                flag: self.flag(c),
                count: n as i32,
            })
            .collect();
        sync_model(&self.models.countries, chips);
        d.set_all_peers(peers.len() as i32);
        d.set_country_filter(
            self.country_filter
                .and_then(|f| self.chips.iter().position(|c| *c == f))
                .map_or(-1, |i| i as i32),
        );

        let filter = self.country_filter;
        let items: Vec<PeerItem> = peers
            .iter()
            .filter(|(_, c)| filter.is_none() || *c == filter)
            .map(|(p, c)| PeerItem {
                flag: c.map(|c| self.flag(c)).unwrap_or_default(),
                country: c.map(geo::code_str).unwrap_or_default().into(),
                address: masked(p.addr.ip()).into(),
                client: client_name(&p.client).into(),
                progress: p.progress,
                percent: format!("{:.0}%", (p.progress * 100.0).floor()).into(),
                down: format::speed(p.down_speed).into(),
                up: format::speed(p.up_speed).into(),
                utp: p.utp,
            })
            .collect();
        sync_model(&self.models.peers, items);
    }

    pub fn pick_country(&mut self, index: i32) {
        self.country_filter = usize::try_from(index)
            .ok()
            .and_then(|i| self.chips.get(i).copied())
            .filter(|c| Some(*c) != self.country_filter);
    }

    // ---- Files ----

    fn files(&mut self, row: &TorrentRow, detail: &Detail, d: &DetailData) {
        let model = &self.models.files;
        let rebuild = self.tree_id != Some(row.id) || !model.tree.borrow().same_files(&detail.files);
        if rebuild {
            if detail.files.first().is_some_and(|f| f.path.is_empty()) {
                // A different file list arrived without paths: fetch them next time.
                self.tree_id = None;
                return;
            }
            let root = (detail.files.len() > 1).then_some(row.name.as_str());
            let mut t = FileTree::from_files(&detail.files, root);
            t.search(&self.file_query);
            *model.tree.borrow_mut() = t;
            self.tree_id = Some(row.id);
            model.reset();
        } else {
            model.tree.borrow_mut().update(&detail.files);
            model.changed();
        }
        self.push_matches(d);
        self.push_selection(d);
    }

    /// The file list changed on disk (a file was renamed): build the tree again.
    pub fn reload_files(&mut self) {
        self.tree_id = None;
    }

    // ---- Selection and the right-click menu ----

    pub fn select(&mut self, line: usize, ctrl: bool, shift: bool, d: &DetailData) {
        self.models.files.tree.borrow_mut().select(line, ctrl, shift);
        self.models.files.changed();
        self.push_selection(d);
    }

    pub fn select_for_menu(&mut self, line: usize, d: &DetailData) {
        self.models.files.tree.borrow_mut().select_for_menu(line);
        self.models.files.changed();
        self.push_selection(d);
    }

    fn push_selection(&self, d: &DetailData) {
        let tree = self.models.files.tree.borrow();
        d.set_files_picked(tree.selected_count() as i32);
        d.set_file_single(tree.single_selected_file().is_some());
    }

    /// The torrent and the files under every selected line.
    pub fn selected_files(&self) -> Option<(usize, Vec<usize>)> {
        let files = self.models.files.tree.borrow().selected_files();
        (!files.is_empty()).then_some((self.tree_id?, files))
    }

    /// The torrent, file index and name of the one selected file.
    pub fn single_file(&self) -> Option<(usize, usize, String)> {
        let tree = self.models.files.tree.borrow();
        Some((
            self.tree_id?,
            tree.single_selected_file()?,
            tree.single_selected_name()?.to_owned(),
        ))
    }

    /// What "Open containing folder" shows for the one selected line: a file of the
    /// torrent and how many folders up from it (0 for a file, more for a folder).
    pub fn reveal_target(&self) -> Option<(usize, usize, usize)> {
        let (file, hops) = self.models.files.tree.borrow().selected_anchor_file()?;
        Some((self.tree_id?, file, hops))
    }

    pub fn search_files(&mut self, query: &str, d: &DetailData) {
        self.file_query = query.to_owned();
        self.models.files.tree.borrow_mut().search(query);
        self.models.files.reset();
        self.push_matches(d);
    }

    /// The torrent and file index of a Files tab line, `None` for folders.
    pub fn file_at(&self, line: usize) -> Option<(usize, usize)> {
        Some((self.tree_id?, self.models.files.tree.borrow().file_at(line)?))
    }

    fn push_matches(&self, d: &DetailData) {
        let tree = self.models.files.tree.borrow();
        d.set_file_matches(if !tree.searching() {
            SharedString::new()
        } else {
            match tree.match_count() {
                0 => "No files match".into(),
                1 => "1 file".into(),
                n => format!("{} files", thousands(n as u32)).into(),
            }
        });
    }

    pub fn expand(&mut self, line: usize, _d: &DetailData) {
        self.models.files.tree.borrow_mut().expand(line);
        self.models.files.reset();
    }

    /// Files a click on a line acts on, and the torrent they belong to.
    pub fn files_under(&self, line: usize) -> Option<(usize, Vec<usize>)> {
        Some((self.tree_id?, self.models.files.tree.borrow().files_under(line)))
    }

    /// Checkbox click: on if anything under it was off, else off (Skip).
    pub fn toggle_priority(&self, line: usize) -> Option<Priority> {
        let l = self.models.files.tree.borrow().line(line)?;
        Some(if l.checked == 2 {
            Priority::Skip
        } else {
            Priority::Normal
        })
    }
}

fn tree_item(l: &Line) -> TreeItem {
    let progress = if l.len == 0 {
        1.0
    } else {
        (l.done as f64 / l.len as f64) as f32
    };
    TreeItem {
        depth: l.depth as i32,
        name: l.name.as_str().into(),
        folder: l.folder,
        expanded: l.expanded,
        checked: l.checked as i32,
        size: format::size(l.len).into(),
        progress,
        percent: format!("{:.0}%", (progress * 100.0).floor()).into(),
        priority: match l.priority {
            Some(Priority::High) => 0,
            Some(Priority::Normal) => 1,
            Some(Priority::Skip) => 2,
            None => 3,
        },
        complete: l.done >= l.len,
        segs: ModelRc::new(VecModel::from(segments(&l.name, &l.hits))),
        selected: l.selected,
    }
}

/// The name cut into plain and matching parts, for the search highlight. Empty when
/// nothing matches, so the row shows the plain name.
fn segments(name: &str, hits: &[(usize, usize)]) -> Vec<NameSeg> {
    if hits.is_empty() {
        return Vec::new();
    }
    let mut v = Vec::new();
    let mut at = 0;
    for &(a, b) in hits {
        if a > at {
            v.push(NameSeg { text: name[at..a].into(), hit: false });
        }
        v.push(NameSeg { text: name[a..b].into(), hit: true });
        at = b;
    }
    if at < name.len() {
        v.push(NameSeg { text: name[at..].into(), hit: false });
    }
    v
}

fn count(n: usize) -> SharedString {
    n.to_string().into()
}

fn subtitle(r: &TorrentRow) -> String {
    let status = match r.status {
        Status::Queued => "Queued",
        Status::Checking => "Checking",
        Status::Fetching => "Fetching file list",
        Status::Downloading => "Downloading",
        Status::Seeding => "Seeding",
        Status::Paused => "Paused",
        Status::Stalled => "Stalled",
        Status::Error => "Error",
    };
    let pct = (r.progress() * 100.0).floor();
    match r.status {
        Status::Paused | Status::Error | Status::Queued => format!("{status} · {pct:.0}%"),
        _ => format!(
            "{status} · {pct:.0}% · {} {}",
            r.peers_live,
            if r.peers_live == 1 { "peer" } else { "peers" }
        ),
    }
}

/// SVG path commands for the chart, on a 600×100 box: down line, down area, up line.
/// The speed chart: paths in a box of the chart's size in px, the scale's labels (top
/// to bottom) and the limits as dashed lines.
#[derive(Debug, Default, PartialEq)]
struct Chart {
    down: String,
    down_area: String,
    up: String,
    /// Label of each grid line, from the top line down to 0.
    labels: Vec<String>,
    down_limit: String,
    up_limit: String,
    /// Where the limit lines are, 0 at the top to 1 at the bottom; none for no limit.
    down_limit_y: Option<f32>,
    up_limit_y: Option<f32>,
}

/// Grid lines of the chart, 0 included.
const GRID: usize = 5;

fn chart(h: &VecDeque<(f64, f64)>, limits: (Option<f64>, Option<f64>), size: (f64, f64)) -> Chart {
    let (w, ht) = (size.0.max(1.0), size.1.max(1.0));
    let peak = h
        .iter()
        .map(|&(d, u)| d.max(u))
        .fold(0.0f64, f64::max)
        .max(limits.0.unwrap_or(0.0))
        .max(limits.1.unwrap_or(0.0))
        .max(20_000.0)
        * 1.1;
    // A round step so the labels read well, and the chart isn't mostly empty.
    let rough = peak / (GRID - 1) as f64;
    let pow = 10f64.powf(rough.log10().floor());
    let step = [1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0]
        .into_iter()
        .map(|m| m * pow)
        .find(|&s| s >= rough)
        .unwrap_or(10.0 * pow);
    let max = step * (GRID - 1) as f64;
    let labels = (0..GRID)
        .rev()
        .map(|k| axis_speed(step * k as f64))
        .collect();

    // Pad on the left so the newest sample is always at the right edge.
    let pad = HISTORY - h.len().min(HISTORY);
    let y_of = |v: f64| ht - (v / max * ht).clamp(0.0, ht);
    let point = |i: usize, v: f64| ((pad + i) as f64 * w / (HISTORY - 1) as f64, y_of(v));
    let line = |pick: fn(&(f64, f64)) -> f64| {
        let mut s = String::with_capacity(h.len() * 14);
        for (i, v) in h.iter().enumerate() {
            let (x, y) = point(i, pick(v));
            s.push_str(&format!("{}{x:.1},{y:.1} ", if i == 0 { "M" } else { "L" }));
        }
        s
    };
    let down = line(|v| v.0);
    let up = line(|v| v.1);
    let down_area = if h.is_empty() {
        String::new()
    } else {
        let (x0, _) = point(0, 0.0);
        format!("{down}L{w:.1},{ht:.1} L{x0:.1},{ht:.1} Z")
    };
    let dashed = |v: Option<f64>| match v {
        Some(v) => {
            let y = y_of(v);
            // Dashes of 6 px, 5 px apart.
            let s = (0..(w / 11.0).ceil() as usize)
                .map(|i| {
                    let x = i as f64 * 11.0;
                    format!("M{x:.0},{y:.1} L{:.0},{y:.1} ", (x + 6.0).min(w))
                })
                .collect();
            (s, Some((y / ht) as f32))
        }
        None => (String::new(), None),
    };
    let (down_limit, down_limit_y) = dashed(limits.0);
    let (up_limit, up_limit_y) = dashed(limits.1);
    Chart { down, down_area, up, labels, down_limit, up_limit, down_limit_y, up_limit_y }
}

/// A speed on the chart's scale: "0", "250 KB/s", "1 MB/s", "2.5 MB/s".
fn axis_speed(v: f64) -> String {
    if v <= 0.0 {
        return "0".into();
    }
    format::speed(v).replace(".0 ", " ")
}

fn thousands(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn short_duration(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", (s + 30) / 60),
        _ => format!("{} h {} min", s / 3600, (s % 3600) / 60),
    }
}

/// The last part of an address is hidden, as in the design: enough to tell peers apart.
fn masked(ip: IpAddr) -> String {
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    };
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            format!("{}.{}.{}.•••", o[0], o[1], o[2])
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            format!("{:x}:{:x}:•••", s[0], s[1])
        }
    }
}

/// Peer id client strings come as "rqbit 9.1.0" or "-TR4000-": keep them short.
fn client_name(c: &str) -> String {
    let c = c.trim();
    if c.is_empty() {
        return "Unknown".into();
    }
    // Drop a trailing ".0" patch level: "Transmission 4.0.0" -> "Transmission 4.0".
    let mut parts: Vec<&str> = c.split(' ').collect();
    if let Some(v) = parts.last_mut()
        && v.matches('.').count() >= 2
        && let Some(stripped) = v.strip_suffix(".0")
    {
        *v = stripped;
    }
    parts.join(" ")
}

/// Home folder shown as `~`.
fn short_path(p: &Path) -> String {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    if let Some(home) = home
        && let Ok(rest) = p.strip_prefix(&home)
    {
        let sep = std::path::MAIN_SEPARATOR;
        return format!("~{sep}{}", rest.display());
    }
    p.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_chart_scale_and_limits() {
        let h: VecDeque<(f64, f64)> = [(400_000.0, 50_000.0), (900_000.0, 80_000.0)].into();
        let c = chart(&h, (Some(1_000_000.0), None), (600.0, 120.0));
        // Peak 1 MB/s (the limit) plus room: steps of 300 KB/s up to 1.2 MB/s.
        assert_eq!(c.labels, ["1.2 MB/s", "900 KB/s", "600 KB/s", "300 KB/s", "0"]);
        assert!(c.down_limit.starts_with("M0,20.0 L6,20.0 M11,20.0"));
        assert!((c.down_limit_y.unwrap() - 1.0 / 6.0).abs() < 1e-6);
        assert_eq!(c.up_limit_y, None);
        assert!(c.up_limit.is_empty());
        // Nothing yet: a small default scale.
        let c = chart(&VecDeque::new(), (None, None), (600.0, 120.0));
        assert_eq!(c.labels.last().map(String::as_str), Some("0"));
        assert!(c.down.is_empty() && c.down_area.is_empty());
    }

    #[test]
    fn numbers() {
        assert_eq!(thousands(4268), "4,268");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(thousands(42), "42");
        assert_eq!(short_duration(Duration::from_secs(1440)), "24 min");
        assert_eq!(short_duration(Duration::from_secs(42)), "42 s");
    }

    #[test]
    fn addresses_are_masked() {
        assert_eq!(masked("81.2.69.160".parse().unwrap()), "81.2.69.•••");
        assert_eq!(masked("2a01:4f8::1".parse().unwrap()), "2a01:4f8:•••");
        assert_eq!(masked("::ffff:10.0.0.7".parse().unwrap()), "10.0.0.•••");
    }

    #[test]
    fn clients() {
        assert_eq!(client_name("Transmission 4.0.0"), "Transmission 4.0");
        assert_eq!(client_name("rqbit 9.1"), "rqbit 9.1");
        assert_eq!(client_name(""), "Unknown");
    }

    #[test]
    fn chart_has_newest_sample_on_the_right() {
        let h: VecDeque<(f64, f64)> = [(100_000.0, 0.0), (200_000.0, 50_000.0)].into();
        let c = chart(&h, (None, None), (600.0, 120.0));
        // Scale up to 240 KB/s, so 200 KB/s is a sixth from the top.
        assert!(c.down.trim_end().ends_with("600.0,20.0"));
        assert!(c.down_area.ends_with("Z"));
        assert!(c.up.starts_with("M589.8,"));
    }
}
