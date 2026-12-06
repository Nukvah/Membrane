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
    AppWindow, CountryChip, DetailData, NameSeg, PeerItem, PieceDot, RarityBar, Sender, SourceCard,
    TrackerItem, TreeItem, format,
    geo::{self, Country},
    sync_model,
    tree::{FileTree, Line},
    tree_model::TreeModel,
};

/// The pieces grid: 42 columns of 7 dots (docs/design).
pub const COLS: usize = 42;
pub const ROWS: usize = 7;
/// Cells per bar in the ribbon's histogram (COLS * ROWS / 2 = 147 bars).
const RIBBON_GROUP: usize = 2;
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

#[derive(Default)]
pub struct DetailView {
    pub tab: usize,
    id: Option<usize>,
    /// Down/up speed per torrent, newest last. Kept for every torrent so the chart is
    /// full as soon as one is selected.
    history: HashMap<usize, VecDeque<(f64, f64)>>,
    /// Pieces we had per cell last time, and how long each cell stays "new".
    prev_have: Vec<u32>,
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
    bars: Rc<VecModel<RarityBar>>,
    ribbon_bars: Rc<VecModel<RarityBar>>,
    senders: Rc<VecModel<Sender>>,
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
            bars: Rc::default(),
            ribbon_bars: Rc::default(),
            senders: Rc::default(),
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
        d.set_bars(ModelRc::from(m.bars.clone()));
        d.set_ribbon_bars(ModelRc::from(m.ribbon_bars.clone()));
        d.set_senders(ModelRc::from(m.senders.clone()));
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
            cells: if self.tab == OVERVIEW { COLS * ROWS } else { 0 },
            peers: self.tab == OVERVIEW || self.tab == PEERS,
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
            _ => {}
        }
    }

    fn clear(&mut self) {
        self.prev_have.clear();
        self.new_ticks.clear();
        self.tree_id = None;
        *self.models.files.tree.borrow_mut() = FileTree::default();
        self.models.files.reset();
        let m = &self.models;
        m.dots.clear();
        m.bars.clear();
        m.ribbon_bars.clear();
        m.senders.clear();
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
        let empty = VecDeque::new();
        let h = self.history.get(&row.id).unwrap_or(&empty);
        let (down, up) = h.back().copied().unwrap_or_default();
        let down_text = format::speed(down);
        let (value, unit) = down_text.split_once(' ').unwrap_or((&down_text, ""));
        d.set_down_value(value.into());
        d.set_down_unit(unit.into());
        d.set_up_value(format::speed(up).into());
        let (down_line, down_area, up_line) = chart_paths(h);
        d.set_down_line(down_line.into());
        d.set_down_area(down_area.into());
        d.set_up_line(up_line.into());

        self.pieces(detail, d);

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

    fn pieces(&mut self, detail: &Detail, d: &DetailData) {
        let cells = &detail.cells;
        if self.prev_have.len() != cells.len() {
            self.prev_have = cells.iter().map(|c| c.have).collect();
            self.new_ticks = vec![0; cells.len()];
        }
        // Who is sending what: the busiest senders get their own colour.
        let mut senders: Vec<(std::net::SocketAddr, usize)> = Vec::new();
        for c in cells {
            if let Some(a) = c.inflight_from {
                match senders.iter_mut().find(|(s, _)| *s == a) {
                    Some(s) => s.1 += 1,
                    None => senders.push((a, 1)),
                }
            }
        }
        senders.sort_by(|a, b| b.1.cmp(&a.1));
        let slot = |a: std::net::SocketAddr| -> i32 {
            senders
                .iter()
                .take(4)
                .position(|(s, _)| *s == a)
                .map_or(4, |p| p as i32)
        };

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
                let (state, slot) = match (complete, new, c.inflight_from) {
                    (true, true, _) => (2, 0),
                    (true, false, _) => (1, 0),
                    (false, _, Some(a)) => (3, slot(a)),
                    // Mostly there counts as have; the dot is a summary of its pieces.
                    (false, _, None) if c.have * 2 >= c.pieces && c.pieces > 0 => (1, 0),
                    _ => (0, 0),
                };
                PieceDot { state, slot, ribbon }
            })
            .collect();
        sync_model(&self.models.dots, dots);

        // One bar per column of dots: how many peers have that stretch.
        let columns: Vec<(f32, u32)> = cells
            .chunks(ROWS)
            .map(|col| {
                let mean = col.iter().map(|c| c.mean_peers).sum::<f32>() / col.len() as f32;
                let min = col.iter().map(|c| c.min_peers).min().unwrap_or(0);
                (mean, min)
            })
            .collect();
        let max = columns.iter().map(|c| c.0).fold(0.0f32, f32::max);
        let rarest = cells.iter().map(|c| c.min_peers).min();
        let live_peers = detail.live && max > 0.0;
        let rare_below = (max * 0.3).max(1.0);
        let bars: Vec<RarityBar> = if live_peers {
            columns
                .iter()
                .map(|&(mean, min)| RarityBar {
                    level: mean / max,
                    rare: (min as f32) < rare_below || mean < rare_below,
                })
                .collect()
        } else {
            Vec::new()
        };
        sync_model(&self.models.bars, bars);

        // The ribbon's finer histogram: one bar per RIBBON_GROUP cells.
        let groups: Vec<(f32, u32)> = cells
            .chunks(RIBBON_GROUP)
            .map(|g| {
                let mean = g.iter().map(|c| c.mean_peers).sum::<f32>() / g.len() as f32;
                let min = g.iter().map(|c| c.min_peers).min().unwrap_or(0);
                (mean, min)
            })
            .collect();
        let gmax = groups.iter().map(|g| g.0).fold(0.0f32, f32::max);
        let ribbon_bars: Vec<RarityBar> = if live_peers && gmax > 0.0 {
            let rare_below = (gmax * 0.3).max(1.0);
            groups
                .iter()
                .map(|&(mean, min)| RarityBar {
                    level: mean / gmax,
                    rare: (min as f32) < rare_below || mean < rare_below,
                })
                .collect()
        } else {
            Vec::new()
        };
        // Where the rarest part sits, for the marker under the histogram.
        let rarest_at = groups
            .iter()
            .enumerate()
            .min_by_key(|(_, g)| g.1)
            .map_or(-1, |(i, _)| i as i32);
        d.set_rarest_bar(if ribbon_bars.is_empty() { -1 } else { rarest_at });
        sync_model(&self.models.ribbon_bars, ribbon_bars);
        d.set_rarest(
            match (detail.live, rarest) {
                (false, _) => String::new(),
                (true, _) if !live_peers => "No peers yet".into(),
                (true, Some(1)) => "Rarest part: 1 peer".into(),
                (true, Some(n)) => format!("Rarest part: {n} peers"),
                (true, None) => String::new(),
            }
            .into(),
        );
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

        let legend: Vec<Sender> = senders
            .iter()
            .take(4)
            .enumerate()
            .map(|(i, (addr, _))| {
                let peer = detail.peers.iter().find(|p| p.addr == *addr);
                let flag = geo::country(addr.ip()).map(|c| self.flag(c)).unwrap_or_default();
                Sender {
                    flag,
                    label: peer
                        .map(|p| client_name(&p.client))
                        .unwrap_or_else(|| "Peer".into())
                        .into(),
                    slot: i as i32,
                }
            })
            .collect();
        sync_model(&self.models.senders, legend);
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
fn chart_paths(h: &VecDeque<(f64, f64)>) -> (String, String, String) {
    let max = h
        .iter()
        .map(|&(d, u)| d.max(u))
        .fold(0.0f64, f64::max)
        .max(20_000.0)
        * 1.2;
    // Pad on the left so the newest sample is always at the right edge.
    let pad = HISTORY - h.len().min(HISTORY);
    let point = |i: usize, v: f64| {
        let x = (pad + i) as f64 * 600.0 / (HISTORY - 1) as f64;
        let y = 100.0 - (v / max * 100.0).clamp(0.0, 100.0);
        (x, y)
    };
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
    let area = if h.is_empty() {
        String::new()
    } else {
        let (x0, _) = point(0, 0.0);
        format!("{down}L600,100 L{x0:.1},100 Z")
    };
    (down, area, up)
}

fn thousands(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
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
        let (down, area, up) = chart_paths(&h);
        assert!(down.trim_end().ends_with("600.0,16.7"));
        assert!(area.ends_with("Z"));
        assert!(up.starts_with("M589.8,"));
    }
}
