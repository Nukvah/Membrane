//! Fills the inspector (the `DetailData` global) for the focused torrent: the speed card
//! and key/values always, and only the tab on screen, at most once a second.

use std::{
    cell::Cell,
    cmp::Ordering,
    collections::{HashMap, VecDeque},
    net::IpAddr,
    path::Path,
    rc::Rc,
    time::Duration,
};

use crate::view::{Color, Image, ModelRc, SharedString, StyledText, VecModel};
use membrane_core::{
    Detail, Engine, PieceMark, Priority, Status, TorrentRow, TorrentVersion, Tracker,
    TrackerStatus, Want,
};

use crate::{
    AppWindow, CountryChip, DetailData, InfoCard, PeerItem, PieceDot, SourceCard, Tokens,
    TrackerItem, TreeItem, WebSeedItem,
    file_icons::SharedIcons,
    format,
    geo::{self, Country},
    piece_map::PieceMap,
    sync_model,
    tree::{FileSort, FileTree, Line},
    tree_model::TreeModel,
};

/// Most cells the pieces grid shows, however big the window.
const MAX_DOTS: usize = 4000;
/// Spans the speed chart can show, in seconds: 1, 5 and 15 minutes.
pub const SPEED_SPANS: [usize; 3] = [60, 300, 900];
/// Seconds of speed history kept per torrent: the longest span.
const HISTORY: usize = 900;
/// Points across the chart, whatever the span: longer spans average more seconds into one.
const CHART_POINTS: usize = 60;

/// A span the chart offers, the nearest to `secs`.
pub fn speed_span(secs: i32) -> usize {
    SPEED_SPANS
        .into_iter()
        .min_by_key(|&s| (s as i64 - i64::from(secs)).abs())
        .unwrap_or(60)
}
/// How long a cell stays "just finished" (bright) before it fades to finished in the UI.
const NEW_TICKS: u8 = 1;
/// Country chips on the line above the peers; the rest go behind "+N more".
const CHIPS: usize = 5;
/// Peers listed under "Fastest peers".
const FASTEST: usize = 5;

pub const OVERVIEW: usize = 0;
pub const TRACKERS: usize = 1;
pub const PEERS: usize = 2;
pub const FILES: usize = 3;
/// The Piece map page: every piece, under its file.
pub const PIECES: usize = 4;

/// A tab's sort button: which key and which way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortBy {
    pub key: usize,
    pub desc: bool,
}

impl SortBy {
    /// A new key starts in its natural order; picking the current one keeps the order.
    fn pick(&mut self, key: usize, starts_desc: impl Fn(usize) -> bool) {
        if key != self.key {
            *self = SortBy {
                key,
                desc: starts_desc(key),
            };
        }
    }

    fn apply(self, o: Ordering) -> Ordering {
        if self.desc { o.reverse() } else { o }
    }
}

/// Trackers page columns: Status, Peers, Seeds, Leeches, Next announce, Address. Numbers
/// start high, the soonest announce and the address A to Z.
const TRACKER_NEXT: usize = 4;
const TRACKER_ADDRESS: usize = 5;
fn tracker_starts_desc(key: usize) -> bool {
    key != TRACKER_NEXT && key != TRACKER_ADDRESS
}

/// Peers page columns that sort, as the window numbers them.
const PEER_DOWN: usize = 0;
const PEER_UP: usize = 1;
const PEER_HAS: usize = 2;
const PEER_CLIENT: usize = 3;
const PEER_COUNTRY: usize = 4;
const PEER_ADDRESS: usize = 5;
const PEER_SOURCE: usize = 6;
const PEER_TOTALS: usize = 7;

/// Numbers start high, names at A.
fn peer_starts_desc(key: usize) -> bool {
    matches!(key, PEER_DOWN | PEER_UP | PEER_HAS | PEER_TOTALS)
}

pub struct DetailView {
    pub tab: usize,
    /// Seconds the speed chart covers, one of [`SPEED_SPANS`].
    pub span: usize,
    id: Option<usize>,
    /// Down/up speed per torrent, newest last. Kept for every torrent so the chart is
    /// full as soon as one is selected.
    history: HashMap<usize, VecDeque<(f32, f32)>>,
    /// Pieces we had per cell last time, and how long each cell stays "new".
    prev_have: Vec<u32>,
    /// Down and up limits of the shown torrent in bytes per second (its own or the
    /// global one, whichever is lower), drawn on the speed chart.
    pub limits: (Option<f64>, Option<f64>),
    /// Pieces of the shown torrent, as last seen: no more cells than pieces.
    total_pieces: Option<usize>,
    new_ticks: Vec<u8>,
    /// The torrent whose files `models.files` shows.
    tree_id: Option<usize>,
    piece_map: PieceMap,
    /// The torrent and its skipped-file count that `piece_map`'s files are of.
    piece_files_of: Option<(usize, usize)>,
    /// What the Files tab search box holds.
    file_query: String,
    flags: HashMap<Country, Option<Image>>,
    country_filter: Option<Country>,
    /// Chips in order, those on the line first, so a click maps back to a country.
    chips: Vec<Country>,
    pub tracker_sort: SortBy,
    pub peer_sort: SortBy,
    pub file_sort: (FileSort, bool),
    models: Models,
}

impl DetailView {
    pub fn new(icons: SharedIcons) -> Self {
        Self {
            tab: OVERVIEW,
            span: SPEED_SPANS[0],
            id: None,
            history: HashMap::new(),
            prev_have: Vec::new(),
            limits: (None, None),
            total_pieces: None,
            new_ticks: Vec::new(),
            tree_id: None,
            piece_map: PieceMap::default(),
            piece_files_of: None,
            file_query: String::new(),
            flags: HashMap::new(),
            country_filter: None,
            chips: Vec::new(),
            tracker_sort: SortBy { key: 0, desc: true },
            peer_sort: SortBy { key: 0, desc: true },
            file_sort: (FileSort::Name, false),
            models: Models::new(icons),
        }
    }
}

struct Models {
    dots: Rc<VecModel<PieceDot>>,
    fastest: Rc<VecModel<PeerItem>>,
    trackers: Rc<VecModel<TrackerItem>>,
    web_seeds: Rc<VecModel<WebSeedItem>>,
    sources: Rc<VecModel<SourceCard>>,
    countries: Rc<VecModel<CountryChip>>,
    more_countries: Rc<VecModel<CountryChip>>,
    peers: Rc<VecModel<PeerItem>>,
    files: Rc<TreeModel<TreeItem>>,
    /// Colour of search matches in file names (the theme's dark orange), read each refresh.
    hit_ink: Rc<Cell<Color>>,
}

impl Models {
    fn new(icons: SharedIcons) -> Self {
        let hit_ink = Rc::new(Cell::new(Color::from_rgb_u8(0x8A, 0x43, 0x13)));
        Self {
            dots: Rc::default(),
            fastest: Rc::default(),
            trackers: Rc::default(),
            web_seeds: Rc::default(),
            sources: Rc::default(),
            countries: Rc::default(),
            more_countries: Rc::default(),
            peers: Rc::default(),
            files: {
                let files = TreeModel::new({
                    let hit_ink = hit_ink.clone();
                    move |l| tree_item(l, &icons, hit_ink.get())
                });
                // A screenful until the Files page says what it shows: never every line.
                files.set_window(0, FIRST_FILES);
                Rc::new(files)
            },
            hit_ink,
        }
    }
}

/// Lines of the Files page sent before it asks for its own (`files_window`).
const FIRST_FILES: usize = 100;

impl DetailView {
    pub fn attach(&self, ui: &AppWindow) {
        let d = ui.global::<DetailData>();
        let m = &self.models;
        d.set_dots(ModelRc::from(m.dots.clone()));
        d.set_fastest(ModelRc::from(m.fastest.clone()));
        d.set_trackers(ModelRc::from(m.trackers.clone()));
        d.set_web_seeds(ModelRc::from(m.web_seeds.clone()));
        d.set_sources(ModelRc::from(m.sources.clone()));
        d.set_countries(ModelRc::from(m.countries.clone()));
        d.set_more_countries(ModelRc::from(m.more_countries.clone()));
        d.set_peers(ModelRc::from(m.peers.clone()));
        d.set_files(ModelRc::from(m.files.clone()));
        self.push_sorts(&d);
    }

    pub fn push_sorts(&self, d: &DetailData) {
        d.set_tracker_sort(self.tracker_sort.key as i32);
        d.set_tracker_desc(self.tracker_sort.desc);
        d.set_peer_sort(self.peer_sort.key as i32);
        d.set_peer_desc(self.peer_sort.desc);
        d.set_file_sort(self.file_sort.0 as i32);
        d.set_file_desc(self.file_sort.1);
    }

    /// Call once a second with every row, before [`DetailView::refresh`].
    pub fn record_speeds(&mut self, rows: &[TorrentRow]) {
        self.history
            .retain(|id, _| rows.iter().any(|r| r.id == *id));
        for r in rows {
            let h = self.history.entry(r.id).or_default();
            h.push_back((r.down_speed as f32, r.up_speed as f32));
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
                // One cell per piece while they fit, else as many as fit.
                (d.get_pieces_capacity().max(1) as usize)
                    .min(self.total_pieces.unwrap_or(usize::MAX))
                    .min(MAX_DOTS)
            } else {
                0
            },
            // The Overview lists the fastest peers.
            peers: self.tab == PEERS || self.tab == OVERVIEW,
            trackers: self.tab == TRACKERS,
            files: self.tab == FILES,
            // Paths only to build the tree; after that progress and priorities are enough.
            file_paths: self.tab == FILES && self.tree_id != Some(row.id),
            pieces: self.tab == PIECES,
            // The file list again only when another torrent or other files are picked.
            piece_files: self.tab == PIECES
                && self.piece_files_of.is_none_or(|(id, _)| id != row.id),
        };
        let Some(mut detail) = engine.detail(row.id, want) else {
            d.set_has_selection(false);
            return;
        };
        d.set_has_selection(true);
        d.set_tab(self.tab as i32);
        self.models
            .hit_ink
            .set(ui.global::<Tokens>().get_rare_ink());
        d.set_title(row.name.as_str().into());
        d.set_subtitle(subtitle(row, chrono::Local::now()));
        d.set_live(detail.live);
        self.speed(row, &d);
        self.key_values(row, &detail, &d);

        if self.tab != PIECES {
            d.set_piece_map(Default::default());
        }
        if self.tab == OVERVIEW || self.tab == PIECES {
            self.info_card(row, &detail, &d);
        }
        match self.tab {
            OVERVIEW => self.overview(&detail, &d),
            PIECES => self.piece_map(engine, row, &mut detail, &d),
            TRACKERS => self.trackers(row, &detail, &d),
            PEERS => self.peers(row, &detail, &d),
            FILES => self.files(row, &detail, &d),
            _ => {}
        }
    }

    /// The window closed: forget what only it showed. The files of a big torrent are megabytes
    /// that would otherwise sit in the tray until another torrent is picked. A new window
    /// starts on the list (Overview's data), and its pages are filled again when opened.
    pub fn window_closed(&mut self) {
        self.show_tab(OVERVIEW);
        self.clear();
    }

    /// The window shows another page. A search ends with the Files page: its box is empty the
    /// next time, so the files must not still be filtered.
    pub fn show_tab(&mut self, tab: usize) {
        if self.tab == FILES && tab != FILES && !self.file_query.is_empty() {
            self.file_query.clear();
            self.models.files.tree.borrow_mut().search("");
            self.models.files.reset();
        }
        if self.tab == PIECES && tab != PIECES {
            self.piece_map = PieceMap::default();
            self.piece_files_of = None;
        }
        self.tab = tab;
    }

    fn clear(&mut self) {
        self.prev_have.clear();
        self.new_ticks.clear();
        self.total_pieces = None;
        let m = &self.models;
        m.dots.clear();
        m.fastest.clear();
        m.trackers.clear();
        m.web_seeds.clear();
        m.sources.clear();
        m.countries.clear();
        m.more_countries.clear();
        m.peers.clear();
        self.piece_map.clear();
        self.piece_files_of = None;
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

    // ---- Speed card and key/values ----

    fn speed(&mut self, row: &TorrentRow, d: &DetailData) {
        let empty = VecDeque::new();
        let h = self.history.get(&row.id).unwrap_or(&empty);
        let (down, up) = h.back().copied().unwrap_or_default();
        d.set_down_now(format::speed(f64::from(down)));
        d.set_up_now(format!("↑ {}", format::speed(f64::from(up))));
        let size = (d.get_chart_width() as f64, d.get_chart_height() as f64);
        let c = chart(&chart_points(h, self.span), self.limits, size);
        d.set_down_line(c.down);
        d.set_down_area(c.down_area);
        d.set_up_line(c.up);
        d.set_down_limit_line(c.down_limit);
        d.set_up_limit_line(c.up_limit);
    }

    fn key_values(&self, row: &TorrentRow, detail: &Detail, d: &DetailData) {
        d.set_kv_progress(progress_text(row));
        d.set_kv_peers(if detail.live {
            format!("{} connected of {}", row.peers_live, row.peers_seen)
        } else {
            "–".to_owned()
        });
        d.set_kv_ratio(format!("{:.2}", row.ratio()));
        d.set_kv_save(save_text(row, detail));
        let (big, line) = head_text(row, chrono::Local::now());
        d.set_head_progress(row.progress());
        d.set_head_tone(crate::row_tone(row));
        d.set_head_big(big);
        d.set_head_line(line);
    }

    // ---- Info page ----

    fn info_card(&self, row: &TorrentRow, detail: &Detail, d: &DetailData) {
        let files = detail.file_count;
        let size = match (files, detail.skipped_files) {
            (0 | 1, _) => format::size(row.total_bytes),
            (n, 0) => format!("{} · {n} files", format::size(row.total_bytes)),
            (n, k) => format!("{} · {n} files, {k} skipped", format::size(row.total_bytes)),
        };
        let when = |t: Option<i64>| {
            t.and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                .map_or_else(
                    || "–".to_owned(),
                    |t| format::stamp(t.with_timezone(&chrono::Local)),
                )
        };
        let cells = detail.cells.len();
        let total = detail.total_pieces as usize;
        let map_note = if cells == 0 || cells >= total {
            format!("{} pieces", thousands(detail.total_pieces))
        } else {
            let per = total as f64 / cells as f64;
            if (per - per.round()).abs() < 0.05 {
                format!("1 square = {} pieces", per.round())
            } else {
                format!("1 square ≈ {} pieces", per.round().max(1.0))
            }
        };
        let pieces = if detail.piece_len > 0 {
            format!(
                "{} of {} · {} each",
                thousands(detail.have_pieces),
                thousands(detail.total_pieces),
                format::size(detail.piece_len)
            )
        } else {
            "–".to_owned()
        };
        d.set_info(InfoCard {
            percent: format!("{:.0}%", (row.progress() * 100.0).floor()),
            done: format!(
                "{} of {}",
                format::size(row.done_bytes),
                format::size(row.total_bytes)
            ),
            down: format::speed(row.down_speed),
            up: format::speed(row.up_speed),
            down_idle: row.down_speed < 1.0,
            up_idle: row.up_speed < 1.0,
            left: match (row.status, row.eta) {
                (Status::Downloading, Some(eta)) => format::left(eta),
                _ => state_word(row),
            },
            size,
            uploaded: format::size(row.uploaded_bytes),
            ratio: format!("{:.2}", row.ratio()),
            peers: d.get_kv_peers(),
            peers_live: if detail.live {
                row.peers_live as i32
            } else {
                0
            },
            availability: detail
                .availability
                .map_or_else(|| "–".to_owned(), |a| format!("{a:.1} copies")),
            pieces,
            added: when(row.added_at),
            completed: when(row.completed_at),
            save: save_text(row, detail),
            private: if detail.private { "Yes" } else { "No" }.to_owned(),
            hash: detail.info_hash.clone(),
            hash_v2: detail.info_hash_v2.clone(),
            version: match detail.version {
                TorrentVersion::V1 => "v1",
                TorrentVersion::V2 => "v2",
                TorrentVersion::Hybrid => "hybrid",
            }
            .into(),
            map_note,
        });
    }

    /// The Piece map page: every piece as one character ('1' have, '2' arriving, '3' rare,
    /// '0' missing, '4' skipped), how many connected peers have each, and the files.
    fn piece_map(
        &mut self,
        engine: &Engine,
        row: &TorrentRow,
        detail: &mut Detail,
        d: &DetailData,
    ) {
        let (states, peers, c) = piece_strings(&detail.pieces, detail.live);
        self.piece_map.set_pieces(states, peers);
        d.set_piece_head(format!(
            "{} of {} pieces",
            thousands(c.have),
            thousands(c.wanted)
        ));
        let mut note = Vec::new();
        if detail.piece_len > 0 {
            note.push(format!("{} each", format::size(detail.piece_len)));
        }
        if c.arriving > 0 {
            note.push(format!("{} arriving now", thousands(c.arriving)));
        }
        if c.rare > 0 {
            note.push(format!("{} rare", thousands(c.rare)));
        }
        match detail.skipped_files {
            0 => {}
            1 => note.push("1 file skipped".to_owned()),
            k => note.push(format!("{k} files skipped")),
        }
        d.set_piece_note(note.join(" · "));

        let key = (row.id, detail.skipped_files);
        if self.piece_files_of.is_some_and(|k| k != key) {
            // Other files picked: the next refresh asks for the file list again.
            self.piece_files_of = None;
        }
        if !detail.piece_files.is_empty() {
            self.piece_map
                .set_files(std::mem::take(&mut detail.piece_files));
            self.piece_files_of = Some(key);
        }
        let shown = self
            .piece_map
            .shown(|files| engine.file_paths(row.id, files));
        d.set_piece_map(shown);
    }

    // ---- Overview ----

    fn overview(&mut self, detail: &Detail, d: &DetailData) {
        self.pieces(detail, d);
        let mut fast: Vec<&membrane_core::Peer> = detail
            .peers
            .iter()
            .filter(|p| p.down_speed >= 1.0)
            .collect();
        fast.sort_by(|a, b| {
            b.down_speed
                .total_cmp(&a.down_speed)
                .then(a.addr.cmp(&b.addr))
        });
        fast.truncate(FASTEST);
        let items: Vec<PeerItem> = fast
            .into_iter()
            .map(|p| {
                let c = geo::country(p.addr.ip());
                let w = detail.web_seeds.iter().find(|w| w.addr == Some(p.addr));
                self.peer_item(p, c, w)
            })
            .collect();
        sync_model(&self.models.fastest, items);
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
                let state = match (complete, new, c.inflight_from) {
                    (true, true, _) => 2,
                    (true, false, _) => 1,
                    (false, _, Some(_)) => 3,
                    _ if c.have > 0 => 4,
                    _ => 0,
                };
                let fill = if c.pieces == 0 {
                    0.0
                } else {
                    c.have as f32 / c.pieces as f32
                };
                PieceDot { state, fill }
            })
            .collect();
        sync_model(&self.models.dots, dots);
        d.set_pieces_summary(format!(
            "{} of {}",
            thousands(detail.have_pieces),
            thousands(detail.total_pieces)
        ));
    }

    // ---- Trackers ----

    fn trackers(&mut self, row: &TorrentRow, detail: &Detail, d: &DetailData) {
        let n = detail.trackers.len();
        d.set_tracker_head(format!("{n} tracker{}", if n == 1 { "" } else { "s" }));
        let mut note = tracker_note(&detail.trackers, detail.live);
        let w = detail.web_seeds.len();
        if w > 0 {
            let seeds = format!("{w} web seed{}", if w == 1 { "" } else { "s" });
            note = if note.is_empty() {
                seeds
            } else {
                format!("{note} · {seeds}")
            };
        }
        d.set_tracker_note(note);
        // Not needed once every wanted piece is in: a finished torrent doesn't dial them.
        let done = matches!(row.status, Status::Seeding)
            || (row.total_bytes > 0 && row.done_bytes >= row.total_bytes);
        let seeds: Vec<WebSeedItem> = detail
            .web_seeds
            .iter()
            .map(|w| web_seed_item(w, detail.live, done))
            .collect();
        sync_model(&self.models.web_seeds, seeds);
        let mut list: Vec<&Tracker> = detail.trackers.iter().collect();
        let by = self.tracker_sort;
        list.sort_by(|a, b| {
            by.apply(tracker_cmp(a, b, by.key))
                .then_with(|| a.url.cmp(&b.url))
        });
        let items: Vec<TrackerItem> = list.into_iter().map(tracker_item).collect();
        sync_model(&self.models.trackers, items);

        let s = &detail.sources;
        let card = |title: &str, src: Option<membrane_core::SourceCount>, extra: String| {
            let mut c = SourceCard {
                title: title.into(),
                ..Default::default()
            };
            match src {
                Some(_) if !detail.live => c.state = "Stopped".into(),
                Some(n) => {
                    c.state = "On".into();
                    c.on = true;
                    c.found = n.known.to_string();
                    c.connected = n.connected.to_string();
                    c.extra = extra;
                }
                // Local network still works for private torrents; DHT and PEX don't.
                None if detail.private && title != "Local network" => {
                    c.state = "Off for private torrents".into()
                }
                None => c.state = "Off".into(),
            }
            c
        };
        let nodes = s
            .dht_nodes
            .map(|n| format!("{} nodes", thousands(n.min(u32::MAX as usize) as u32)))
            .unwrap_or_default();
        let mut dht = card("DHT", s.dht, nodes);
        if let Some((seeds, peers)) = s.dht_scrape {
            dht.scrape = dht_scrape_line(seeds, peers);
        }
        let cards = vec![
            dht,
            card("Peer exchange", s.pex, String::new()),
            card("Local network", s.lsd, String::new()),
        ];
        sync_model(&self.models.sources, cards);
    }

    pub fn sort_trackers(&mut self, key: usize) {
        self.tracker_sort
            .pick(key.min(TRACKER_ADDRESS), tracker_starts_desc);
    }

    // ---- Peers ----

    fn peer_item(
        &mut self,
        p: &membrane_core::Peer,
        c: Option<Country>,
        web: Option<&membrane_core::WebSeed>,
    ) -> PeerItem {
        let seed = p.progress >= 1.0;
        // Under 1 B/s reads as nothing.
        let down_idle = p.down_speed < 1.0;
        let up_idle = p.up_speed < 1.0;
        let mut item = PeerItem {
            flag: c.map(|c| self.flag(c)).unwrap_or_default(),
            country: c.map(geo::code_str).unwrap_or_default(),
            address: address(p.addr.ip()),
            transport: transport(p.utp, p.crypto),
            client: client_name(&p.client),
            source: source_name(p.source).to_owned(),
            incoming: p.source == membrane_core::PeerSource::Incoming,
            progress: p.progress,
            has: if seed {
                "Seed".to_owned()
            } else {
                format!("{:.0}%", (p.progress * 100.0).floor())
            },
            seed,
            down: format::speed(p.down_speed),
            up: format::speed(p.up_speed),
            down_total: format::size(p.fetched),
            up_total: format::size(p.uploaded),
            down_idle,
            up_idle,
            idle: down_idle && up_idle,
            down_rate: p.down_speed as f32,
            up_rate: p.up_speed as f32,
            response_ms: p
                .response_ms
                .map_or(-1, |ms| i32::try_from(ms).unwrap_or(i32::MAX)),
            response: p
                .response_ms
                .map_or_else(|| "–".to_owned(), |ms| format!("{ms} ms")),
            web: false,
        };
        // A web seed's address is made up: show its server instead.
        if let Some(w) = web {
            let (scheme, host, _) = split_url(&w.url);
            item.flag = Default::default();
            item.country = String::new();
            item.address = host.to_owned();
            item.transport = scheme.trim_end_matches("://").to_uppercase();
            item.client = "Web seed".to_owned();
            item.source = if w.script {
                "Seed script"
            } else {
                "Web seed list"
            }
            .to_owned();
            item.web = true;
        }
        item
    }

    fn peers(&mut self, row: &TorrentRow, detail: &Detail, d: &DetailData) {
        let mut peers: Vec<(&membrane_core::Peer, Option<Country>)> = detail
            .peers
            .iter()
            .map(|p| (p, geo::country(p.addr.ip())))
            .collect();
        let by = self.peer_sort;
        let idle = |p: &membrane_core::Peer| p.down_speed < 1.0 && p.up_speed < 1.0;
        peers.sort_by(|a, b| {
            let o = match by.key {
                PEER_UP => a.0.up_speed.total_cmp(&b.0.up_speed),
                PEER_HAS => a.0.progress.total_cmp(&b.0.progress),
                PEER_CLIENT => client_name(&a.0.client)
                    .to_lowercase()
                    .cmp(&client_name(&b.0.client).to_lowercase()),
                PEER_COUNTRY => a.1.map(geo::code_str).cmp(&b.1.map(geo::code_str)),
                PEER_ADDRESS => address_key(a.0.addr.ip()).cmp(&address_key(b.0.addr.ip())),
                PEER_SOURCE => source_name(a.0.source).cmp(source_name(b.0.source)),
                PEER_TOTALS => {
                    a.0.fetched
                        .cmp(&b.0.fetched)
                        .then(a.0.uploaded.cmp(&b.0.uploaded))
                }
                _ => a.0.down_speed.total_cmp(&b.0.down_speed),
            };
            // Peers moving data first, the idle ones under their own label. Ties: fastest
            // first, then by address, so rows don't swap every second.
            idle(a.0)
                .cmp(&idle(b.0))
                .then(by.apply(o))
                .then(b.0.down_speed.total_cmp(&a.0.down_speed))
                .then(a.0.addr.cmp(&b.0.addr))
        });
        let n = peers.len();
        d.set_peer_head(format!("{n} {}", if n == 1 { "peer" } else { "peers" }));
        d.set_peer_note(if detail.live {
            peer_note(
                row.peers_seen.max(n as u32),
                peers.iter().filter(|(p, _)| p.down_speed >= 1.0).count(),
                peers.iter().filter(|(p, _)| p.progress >= 1.0).count(),
            )
        } else {
            "Not running".to_owned()
        });

        let mut by_country: Vec<(Country, usize)> = Vec::new();
        for c in peers.iter().filter_map(|(_, c)| *c) {
            match by_country.iter_mut().find(|(x, _)| *x == c) {
                Some(e) => e.1 += 1,
                None => by_country.push((c, 1)),
            }
        }
        if let Some(f) = self.country_filter
            && !by_country.iter().any(|(c, _)| *c == f)
        {
            // Its peers left.
            self.country_filter = None;
        }
        by_country.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        // The chosen country stays on the line even when it isn't among the biggest.
        if let Some(f) = self.country_filter
            && let Some(at) = by_country.iter().position(|(c, _)| *c == f)
            && at >= CHIPS
        {
            let e = by_country.remove(at);
            by_country.insert(CHIPS - 1, e);
        }
        self.chips = by_country.iter().map(|(c, _)| *c).collect();
        let chip = |s: &mut Self, &(c, n): &(Country, usize)| CountryChip {
            code: geo::code_str(c),
            flag: s.flag(c),
            count: n as i32,
        };
        let split = by_country.len().min(CHIPS);
        let line: Vec<CountryChip> = by_country[..split].iter().map(|e| chip(self, e)).collect();
        let more: Vec<CountryChip> = by_country[split..].iter().map(|e| chip(self, e)).collect();
        d.set_more_count(by_country[split..].iter().map(|(_, n)| *n as i32).sum());
        sync_model(&self.models.countries, line);
        sync_model(&self.models.more_countries, more);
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
            .map(|(p, c)| {
                let w = detail.web_seeds.iter().find(|w| w.addr == Some(p.addr));
                self.peer_item(p, *c, w)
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

    pub fn sort_peers(&mut self, key: usize) {
        self.peer_sort.pick(key.min(PEER_TOTALS), peer_starts_desc);
    }

    // ---- Files ----

    fn files(&mut self, row: &TorrentRow, detail: &Detail, d: &DetailData) {
        let model = &self.models.files;
        let rebuild =
            self.tree_id != Some(row.id) || !model.tree.borrow().same_files(&detail.files);
        let (by, desc) = self.file_sort;
        if rebuild {
            if detail.paths.len() != detail.files.len() {
                // A different file list arrived without paths: fetch them next time.
                self.tree_id = None;
                return;
            }
            // The old tree goes first: two of a big torrent need twice the room.
            *model.tree.borrow_mut() = FileTree::default();
            let root = (detail.files.len() > 1).then_some(row.name.as_str());
            let mut t = FileTree::from_files(&detail.files, &detail.paths, root);
            t.sort(by, desc);
            t.search(&self.file_query);
            *model.tree.borrow_mut() = t;
            self.tree_id = Some(row.id);
            model.reset();
        } else {
            let moved = {
                let mut t = model.tree.borrow_mut();
                t.update(&detail.files);
                by.is_live() && t.sort(by, desc)
            };
            if moved {
                model.reset();
            } else {
                model.changed();
            }
        }
        {
            let t = model.tree.borrow();
            let files = t.file_count();
            d.set_file_head(format!(
                "{} {}",
                thousands(files as u32),
                if files == 1 { "file" } else { "files" }
            ));
            d.set_file_note(file_note(
                t.total_bytes(),
                files - t.checked_count(),
                t.checked_done(),
                t.checked_bytes(),
                t.max_unfinished(),
            ));
        }
        self.push_matches(d);
        self.push_selection(d);
    }

    /// Sort button of the Files tab: a key (`None` keeps it) and an order.
    pub fn sort_files(&mut self, key: Option<usize>, desc: Option<bool>) {
        let (by, cur) = self.file_sort;
        self.file_sort = match (key.map(|k| FileSort::from_index(k as i32)), desc) {
            (Some(k), _) if k != by => (k, k.starts_descending()),
            (_, Some(d)) => (by, d),
            _ => (by, cur),
        };
        let (by, desc) = self.file_sort;
        if self.models.files.tree.borrow_mut().sort(by, desc) {
            self.models.files.reset();
        }
    }

    /// The file list changed on disk (a file was renamed): build the tree again.
    pub fn reload_files(&mut self) {
        self.tree_id = None;
    }

    // ---- Selection and the right-click menu ----

    pub fn select(&mut self, line: usize, ctrl: bool, shift: bool, d: &DetailData) {
        self.models
            .files
            .tree
            .borrow_mut()
            .select(line, ctrl, shift);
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

    /// The Files page scrolled or resized: send it only these lines.
    pub fn files_window(&mut self, from: usize, span: usize, d: &DetailData) {
        self.models.files.set_window(from, span);
        self.push_matches(d);
    }

    /// The Piece map page scrolled or resized: send it only the part from pixel `from` on,
    /// `span` pixels of it, with `per_row` squares in a row. All 0 when it closes.
    pub fn pieces_window(
        &mut self,
        from: i32,
        span: i32,
        per_row: i32,
        engine: &Engine,
        d: &DetailData,
    ) {
        let [from, span, per_row] = [from, span, per_row].map(|v| v.max(0) as u32);
        self.piece_map.set_window(from.into(), span.into(), per_row);
        let id = self.id;
        let names = |files: &[u32]| id.map_or(Vec::new(), |id| engine.file_paths(id, files));
        d.set_piece_map(self.piece_map.shown(names));
    }

    pub fn search_files(&mut self, query: &str, d: &DetailData) {
        self.file_query = query.to_owned();
        self.models.files.tree.borrow_mut().search(query);
        self.models.files.reset();
        self.push_matches(d);
    }

    /// The torrent and file index of a Files tab line, `None` for folders.
    pub fn file_at(&self, line: usize) -> Option<(usize, usize)> {
        Some((
            self.tree_id?,
            self.models.files.tree.borrow().file_at(line)?,
        ))
    }

    /// The search's count, and where the lines the Files page gets sit among all of them.
    fn push_matches(&self, d: &DetailData) {
        let model = &self.models.files;
        d.set_files_total(i32::try_from(model.total()).unwrap_or(i32::MAX));
        d.set_files_from(i32::try_from(model.first()).unwrap_or(i32::MAX));
        let tree = model.tree.borrow();
        d.set_file_matches(if !tree.searching() {
            SharedString::new()
        } else {
            match tree.match_count() {
                0 => "none".into(),
                1 => "1 file".into(),
                n => format!("{} files", thousands(n as u32)),
            }
        });
    }

    pub fn expand(&mut self, line: usize, d: &DetailData) {
        self.models.files.tree.borrow_mut().expand(line);
        self.models.files.reset();
        self.push_matches(d);
    }

    /// Open or fold every folder under a folder line ("Expand all inside").
    pub fn expand_all(&mut self, line: usize, open: bool, d: &DetailData) {
        self.models.files.tree.borrow_mut().expand_all(line, open);
        self.models.files.reset();
        self.push_matches(d);
        self.push_selection(d);
    }

    /// The picked lines for the right-click menu: files under them, bytes, bytes done and
    /// their one priority.
    pub fn selection_summary(&self) -> (usize, u64, u64, Option<Priority>) {
        self.models.files.tree.borrow().selected_summary()
    }

    /// The torrent, and for each picked line a file at or under it with how many folders
    /// up the line is.
    pub fn selected_anchors(&self) -> Option<(usize, Vec<(usize, usize)>)> {
        Some((
            self.tree_id?,
            self.models.files.tree.borrow().selected_anchors(),
        ))
    }

    /// Files a click on a line acts on, and the torrent they belong to.
    pub fn files_under(&self, line: usize) -> Option<(usize, Vec<usize>)> {
        Some((
            self.tree_id?,
            self.models.files.tree.borrow().files_under(line),
        ))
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

/// Working first, then still asking, timed out, failing, not running.
fn tracker_rank(s: TrackerStatus) -> u8 {
    match s {
        TrackerStatus::Working => 4,
        TrackerStatus::Updating => 3,
        TrackerStatus::TimedOut => 2,
        TrackerStatus::Error => 1,
        TrackerStatus::Stopped => 0,
    }
}

fn tracker_cmp(a: &Tracker, b: &Tracker, key: usize) -> Ordering {
    match key {
        1 => a.peers.cmp(&b.peers),
        2 => a.seeds.cmp(&b.seeds),
        3 => a.leeches.cmp(&b.leeches),
        TRACKER_ADDRESS => split_url(&a.url).1.cmp(split_url(&b.url).1),
        // Soonest first; trackers that won't be asked go last.
        TRACKER_NEXT => match (a.next_announce, b.next_announce) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        },
        _ => tracker_rank(a.status).cmp(&tracker_rank(b.status)),
    }
}

fn tracker_item(t: &Tracker) -> TrackerItem {
    let (status, label) = match t.status {
        TrackerStatus::Updating => (0, "Asking now…".to_owned()),
        TrackerStatus::Working => (1, "Working".to_owned()),
        TrackerStatus::TimedOut => (2, "Timed out".to_owned()),
        TrackerStatus::Error => (3, t.message.clone().unwrap_or_else(|| "Error".to_owned())),
        TrackerStatus::Stopped => match t.scraped {
            // Its counts come from a scrape, as the torrent isn't running.
            Some(ago) if ago.as_secs() < 60 => (4, "Paused · scraped just now".to_owned()),
            Some(ago) => (4, format!("Paused · scraped {} ago", short_duration(ago))),
            None => (4, "Stopped".to_owned()),
        },
    };
    let next = match (t.status, t.next_announce) {
        (TrackerStatus::Updating, _) => "now".to_owned(),
        (TrackerStatus::Working, Some(n)) => format!("in {}", short_duration(n)),
        (TrackerStatus::TimedOut | TrackerStatus::Error, Some(n)) if n.as_secs() == 0 => {
            "retrying".to_owned()
        }
        (TrackerStatus::TimedOut | TrackerStatus::Error, Some(n)) => {
            format!("retry in {}", short_duration(n))
        }
        _ => String::new(),
    };
    // Numbers only from a tracker that answers now, or a scrape of a paused torrent; older
    // ones would mislead.
    let scraped = t.status == TrackerStatus::Stopped && t.scraped.is_some();
    let num = |n: Option<u32>| match (t.status, n) {
        (TrackerStatus::Working, Some(n)) => thousands(n),
        (TrackerStatus::Stopped, Some(n)) if scraped => thousands(n),
        _ => String::new(),
    };
    let (scheme, host, rest) = split_url(&t.url);
    TrackerItem {
        url: t.url.as_str().into(),
        scheme: scheme.into(),
        host: host.into(),
        rest: rest.into(),
        status,
        label,
        seeds: num(t.seeds),
        leeches: num(t.leeches),
        // A scrape hands out no peers.
        peers: if scraped { String::new() } else { num(t.peers) },
        next,
    }
}

/// The DHT line's scrape counts (BEP 33), estimates: "~16 seeds · ~60 peers".
fn dht_scrape_line(seeds: u32, peers: u32) -> String {
    let n = |n: u32, one: &str, many: &str| {
        format!("~{} {}", thousands(n), if n == 1 { one } else { many })
    };
    format!(
        "{} · {}",
        n(seeds, "seed", "seeds"),
        n(peers, "peer", "peers")
    )
}

/// A web seed's row on the Trackers page.
fn web_seed_item(w: &membrane_core::WebSeed, live: bool, done: bool) -> WebSeedItem {
    let (status, label) = if !live {
        (4, "Paused".to_owned())
    } else if w.connected && w.down_speed >= 1.0 {
        (1, "Downloading".to_owned())
    } else if w.connected {
        (1, "Connected, idle".to_owned())
    } else if done {
        (4, "Not needed, download done".to_owned())
    } else if let Some(e) = &w.error {
        (3, e.clone())
    } else {
        (0, "Connecting…".to_owned())
    };
    let (scheme, host, rest) = split_url(&w.url);
    WebSeedItem {
        url: w.url.as_str().into(),
        scheme: scheme.into(),
        host: host.into(),
        rest: rest.into(),
        status,
        label,
        got: if w.fetched > 0 {
            format::size(w.fetched)
        } else {
            String::new()
        },
        speed: if w.connected && w.down_speed >= 1.0 {
            format::speed(w.down_speed)
        } else {
            String::new()
        },
    }
}

/// "udp://tracker.example:6969/announce" as ("udp://", "tracker.example", ":6969/announce").
fn split_url(url: &str) -> (&str, &str, &str) {
    let (scheme, after) = match url.find("://") {
        Some(i) => url.split_at(i + 3),
        None => ("", url),
    };
    let end = after.find([':', '/', '?']).unwrap_or(after.len());
    let (host, rest) = after.split_at(end);
    (scheme, host, rest)
}

/// "3 working · 2 failing · 113 peers handed out", or why nothing is asked.
fn tracker_note(list: &[Tracker], live: bool) -> String {
    if list.is_empty() {
        return String::new();
    }
    if !live {
        return "Torrent paused, asked again when it starts".to_owned();
    }
    let count = |f: fn(TrackerStatus) -> bool| list.iter().filter(|t| f(t.status)).count();
    let working = count(|s| s == TrackerStatus::Working);
    let failing = count(|s| matches!(s, TrackerStatus::TimedOut | TrackerStatus::Error));
    let peers: u32 = list
        .iter()
        .filter(|t| t.status == TrackerStatus::Working)
        .filter_map(|t| t.peers)
        .sum();
    let mut parts = vec![format!("{working} working")];
    if failing > 0 {
        parts.push(format!("{failing} failing"));
    }
    if working > 0 {
        parts.push(format!("{} peers handed out", thousands(peers)));
    }
    parts.join(" · ")
}

fn tree_item(l: &Line, icons: &SharedIcons, hit_ink: Color) -> TreeItem {
    let icon = icons
        .try_borrow_mut()
        .ok()
        .and_then(|mut i| i.for_line(&l.name, l.folder));
    let progress = if l.len == 0 {
        1.0
    } else {
        (l.done as f64 / l.len as f64) as f32
    };
    let size = format::size(l.len);
    let percent = format!("{:.0}%", (progress * 100.0).floor());
    // The short name: what is left after the start its folder says once.
    let skip = if l.cut > 0 && l.cut < l.name.len() {
        l.cut + (l.name.len() - l.cut - l.name[l.cut..].trim_start().len())
    } else {
        0
    };
    let searching = !l.hits.is_empty();
    let (marked, marked_tail) = if searching {
        (
            marked(&l.name, &l.hits, 0, hit_ink),
            if skip > 0 {
                marked(&l.name, &l.hits, skip, hit_ink)
            } else {
                StyledText::default()
            },
        )
    } else {
        (StyledText::default(), StyledText::default())
    };
    TreeItem {
        depth: l.depth as i32,
        name: l.name.as_str().into(),
        shown: breakable(&l.name),
        folder: l.folder,
        expanded: l.expanded,
        checked: l.checked as i32,
        line: format!("{size} · {percent}"),
        size,
        percent,
        progress,
        priority: priority_code(l.priority),
        complete: l.done >= l.len,
        tail: if skip > 0 {
            breakable(&l.name[skip..])
        } else {
            SharedString::new()
        },
        searching,
        marked,
        marked_tail,
        selected: l.selected,
        has_icon: icon.is_some(),
        icon: icon.unwrap_or_default(),
        from: l.from.as_deref().unwrap_or_default().into(),
    }
}

/// `name[from..]` as styled text with the search matches underlined in `ink`; a shortened
/// name starts with "…". Matches inside the part left out are dropped, cut ones kept in part.
fn marked(name: &str, hits: &[(usize, usize)], from: usize, ink: Color) -> StyledText {
    let mut md = String::with_capacity(name.len() * 2);
    if from > 0 {
        md.push('…');
    }
    let mut at = from;
    for &(a, b) in hits {
        let (a, b) = (a.max(from), b);
        if b <= a {
            continue;
        }
        escape_md(&name[at..a], &mut md);
        md.push_str(&format!(
            "<u><font color=\"#{:02x}{:02x}{:02x}\">",
            ink.red(),
            ink.green(),
            ink.blue()
        ));
        escape_md(&name[a..b], &mut md);
        md.push_str("</font></u>");
        at = b;
    }
    escape_md(&name[at..], &mut md);
    StyledText::from_markdown(&md).unwrap_or_else(|_| StyledText::from_plain_text(&name[from..]))
}

/// Markdown escaping for a file name: every ASCII punctuation mark taken literally, and
/// places to wrap added as in [`breakable`].
fn escape_md(s: &str, out: &mut String) {
    for c in breakable(s).chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
}

/// Zero-width space: lets a line wrap there without showing anything.
const ZWSP: char = '\u{200B}';
/// A run of letters longer than this gets a place to wrap anyway.
const LONG_RUN: usize = 24;

/// A name with places to wrap added where a reader expects them: after dots and
/// underscores ("Starfall.Chronicles.S02E01…" has no spaces), and inside very long runs
/// (hashes), so a name never runs past the edge of its column.
fn breakable(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + s.len() / 8);
    let mut run = 0;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c.is_whitespace() || c == '-' {
            run = 0;
            continue;
        }
        run += 1;
        let more = chars.peek().is_some_and(|n| !n.is_whitespace());
        if more && (matches!(c, '.' | '_') || run >= LONG_RUN) {
            out.push(ZWSP);
            run = 0;
        }
    }
    out
}

/// "63% · 3 min left", "100% · seeding", "41% · paused".
fn progress_text(r: &TorrentRow) -> String {
    let pct = (r.progress() * 100.0).floor();
    format!("{pct:.0}% · {}", state_word(r))
}

/// The completion in the pages' top bar: the big word and the quiet line under it.
/// "63%" over "2.1 GB of 3.4 GB · 4 min left", "Seeding" over "ratio 1.42 · ↑ 1.2 MB/s",
/// "Completed" over "3.4 GB · finished Dec 15".
fn head_text(r: &TorrentRow, now: chrono::DateTime<chrono::Local>) -> (String, String) {
    let pct = format!("{:.0}%", (r.progress() * 100.0).floor());
    let of = format!(
        "{} of {}",
        format::size(r.done_bytes),
        format::size(r.total_bytes)
    );
    if let Some(e) = r.error.as_deref().filter(|e| !e.is_empty()) {
        return (pct, format!("{e} · {of}"));
    }
    let done = r.total_bytes > 0 && r.done_bytes >= r.total_bytes;
    match r.status {
        Status::Seeding => (
            "Seeding".into(),
            format!("ratio {:.2} · ↑ {}", r.ratio(), format::speed(r.up_speed)),
        ),
        Status::Paused if done => {
            let at = r
                .completed_at
                .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                .map(|t| format::finished_on(t.with_timezone(&chrono::Local), now));
            let size = format::size(r.total_bytes);
            (
                "Completed".into(),
                match at {
                    Some(at) => format!("{size} · finished {at}"),
                    None => size,
                },
            )
        }
        Status::Downloading => (
            pct,
            match r.eta {
                Some(eta) => format!("{of} · {} left", format::eta(eta)),
                None => of,
            },
        ),
        Status::Paused => (pct, format!("Paused · {of}")),
        Status::Queued => ("Queued".into(), format!("Waiting in queue · {of}")),
        Status::Stalled => (pct, format!("No peers available · {of}")),
        Status::Checking => (pct, format!("Checking files · {of}")),
        Status::Fetching => (pct, "Fetching file list".into()),
        Status::Error => (pct, format!("Error · {of}")),
    }
}

/// "24 min left", "seeding", "paused"…
fn state_word(r: &TorrentRow) -> String {
    match (r.status, r.eta) {
        (Status::Downloading, Some(eta)) => format!("{} left", format::eta(eta)),
        (Status::Downloading, None) => "downloading".to_owned(),
        (Status::Seeding, _) => "seeding".to_owned(),
        (Status::Paused, _) if r.total_bytes > 0 && r.done_bytes >= r.total_bytes => {
            "completed".to_owned()
        }
        (Status::Paused, _) => "paused".to_owned(),
        (Status::Stalled, _) => "no peers".to_owned(),
        (Status::Queued, _) => "queued".to_owned(),
        (Status::Checking, _) => "checking".to_owned(),
        (Status::Fetching, _) => "fetching file list".to_owned(),
        (Status::Error, _) => "error".to_owned(),
    }
}

/// The save folder, not the torrent's own folder inside it (multi-file torrents get one;
/// the name can't tell, as the list name may have been renamed).
fn save_text(row: &TorrentRow, detail: &Detail) -> String {
    let own_folder = detail.file_count > 1
        || detail
            .save_path
            .file_name()
            .is_some_and(|n| n.to_string_lossy() == row.name);
    let save = match detail.save_path.parent() {
        Some(parent) if own_folder => parent,
        _ => &detail.save_path,
    };
    short_path(save)
}

/// Piece counts for the Piece map page's summary.
#[derive(Debug, Default, PartialEq)]
struct PieceCounts {
    have: u32,
    wanted: u32,
    arriving: u32,
    rare: u32,
}

/// Every piece as one character, and how many connected peers have it as another
/// ('0' + the count, at most 74, so 'z' means 74 or more). A missing piece only one
/// connected peer has is rare.
fn piece_strings(pieces: &[membrane_core::Piece], live: bool) -> (String, String, PieceCounts) {
    let mut states = String::with_capacity(pieces.len());
    let mut peers = String::with_capacity(pieces.len());
    let mut c = PieceCounts::default();
    for p in pieces {
        let ch = match p.state {
            PieceMark::Have => {
                c.have += 1;
                '1'
            }
            PieceMark::Arriving => {
                c.arriving += 1;
                '2'
            }
            PieceMark::Missing if live && p.peers == 1 => {
                c.rare += 1;
                '3'
            }
            PieceMark::Missing => '0',
            PieceMark::Skipped => '4',
        };
        if p.state != PieceMark::Skipped {
            c.wanted += 1;
        }
        states.push(ch);
        peers.push(char::from(b'0' + p.peers.min(74) as u8));
    }
    (states, peers, c)
}

/// The last `span` seconds as [`CHART_POINTS`] chart points, each the mean of its share of
/// seconds; the newest point holds the newest seconds.
fn chart_points(h: &VecDeque<(f32, f32)>, span: usize) -> VecDeque<(f64, f64)> {
    let step = (span / CHART_POINTS).max(1);
    let skip = h.len().saturating_sub(span);
    let v: Vec<(f32, f32)> = h.iter().skip(skip).copied().collect();
    let mut out: VecDeque<(f64, f64)> = v
        .rchunks(step)
        .map(|c| {
            let n = c.len() as f64;
            let (d, u) = c.iter().fold((0.0, 0.0), |a, x| {
                (a.0 + f64::from(x.0), a.1 + f64::from(x.1))
            });
            (d / n, u / n)
        })
        .collect();
    out.make_contiguous().reverse();
    out
}

/// "4.2 GB · added today 18:02". Torrents added before Membrane kept the time show the
/// size alone.
fn subtitle(r: &TorrentRow, now: chrono::DateTime<chrono::Local>) -> String {
    let size = format::size(r.total_bytes);
    let Some(at) = r
        .added_at
        .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        .map(|t| t.with_timezone(&chrono::Local))
    else {
        return size;
    };
    format!("{size} · added {}", format::added_on(at, now))
}

/// The speed chart's paths, in a box of the chart's size in px.
#[derive(Debug, Default, PartialEq)]
struct Chart {
    down: String,
    down_area: String,
    up: String,
    /// Limits in force, as dashed lines; empty for none.
    down_limit: String,
    up_limit: String,
}

fn chart(h: &VecDeque<(f64, f64)>, limits: (Option<f64>, Option<f64>), size: (f64, f64)) -> Chart {
    let (w, ht) = (size.0.max(1.0), size.1.max(1.0));
    // The top is the peak (a limit counts once something gets near it) plus a little room,
    // and never under 20 KB/s, so a trickle doesn't fill the card.
    let peak = h.iter().map(|&(d, u)| d.max(u)).fold(0.0f64, f64::max);
    let near = |l: Option<f64>| l.filter(|&l| peak >= l * 0.5).unwrap_or(0.0);
    let max = peak.max(near(limits.0)).max(near(limits.1)).max(20_000.0) * 1.15;

    // Pad on the left so the newest sample is always at the right edge.
    let pad = CHART_POINTS - h.len().min(CHART_POINTS);
    let y_of = |v: f64| ht - (v / max * ht).clamp(0.0, ht);
    let point = |i: usize, v: f64| ((pad + i) as f64 * w / (CHART_POINTS - 1) as f64, y_of(v));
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
        // Only a limit inside the chart is drawn.
        Some(v) if v < max => {
            let y = y_of(v);
            // Dashes of 4 px, 4 px apart.
            (0..(w / 8.0).ceil() as usize)
                .map(|i| {
                    let x = i as f64 * 8.0;
                    format!("M{x:.0},{y:.1} L{:.0},{y:.1} ", (x + 4.0).min(w))
                })
                .collect()
        }
        _ => String::new(),
    };
    Chart {
        down,
        down_area,
        up,
        down_limit: dashed(limits.0),
        up_limit: dashed(limits.1),
    }
}

pub(crate) fn thousands(n: u32) -> String {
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

/// The peer's address in full. IPv4 peers reached over IPv6 show as
/// plain IPv4.
fn address(ip: IpAddr) -> String {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    }
    .to_string()
}

/// Sorts addresses by number, IPv4 before IPv6.
fn address_key(ip: IpAddr) -> (u8, u128) {
    match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => (4, u32::from(v4) as u128),
            None => (6, u128::from(v6)),
        },
        IpAddr::V4(v4) => (4, u32::from(v4) as u128),
    }
}

/// How we found a peer, as the Found via column says it.
fn source_name(s: membrane_core::PeerSource) -> &'static str {
    use membrane_core::PeerSource as S;
    match s {
        S::Tracker => "Tracker",
        S::Dht => "DHT",
        S::Pex => "PEX",
        S::Lsd => "Local network",
        S::Incoming => "Incoming",
        S::Other => "Other",
    }
}

/// The faint half of the Files page summary: "10.4 GB · 1 skipped · 48% done", and
/// "1 on Max, the rest wait" while a Max file downloads.
fn file_note(total: u64, skipped: usize, done: u64, wanted: u64, max: usize) -> String {
    let mut parts = vec![format::size(total)];
    if skipped > 0 {
        parts.push(format!("{} skipped", thousands(skipped as u32)));
    }
    let pct = if wanted == 0 {
        100
    } else {
        (done as u128 * 100 / wanted as u128) as u64
    };
    parts.push(format!("{pct}% done"));
    if max > 0 {
        parts.push(format!("{max} on Max, the rest wait"));
    }
    parts.join(" · ")
}

/// The faint half of the Peers page summary: "of 42 seen · 6 sending to you · 4 seeds".
fn peer_note(seen: u32, sending: usize, seeds: usize) -> String {
    let mut parts = vec![format!("of {seen} seen")];
    if sending > 0 {
        parts.push(format!("{sending} sending to you"));
    }
    if seeds > 0 {
        parts.push(format!(
            "{seeds} {}",
            if seeds == 1 { "seed" } else { "seeds" }
        ));
    }
    parts.join(" · ")
}

/// "uTP", "TCP · encrypted" (all data) or "uTP · hidden" (only the handshake encrypted,
/// as the Encryption setting's "Hides connections from traffic filters").
fn transport(utp: bool, crypto: membrane_core::PeerCrypto) -> String {
    use membrane_core::PeerCrypto as C;
    let t = if utp { "uTP" } else { "TCP" };
    match crypto {
        C::Plain => t.to_owned(),
        C::Handshake => format!("{t} · hidden"),
        C::Rc4 => format!("{t} · encrypted"),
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

/// The window's priority numbers: 0 high, 1 normal, 2 skip, 3 mixed (a folder), 4 max.
pub(crate) fn priority_code(p: Option<Priority>) -> i32 {
    match p {
        Some(Priority::High) => 0,
        Some(Priority::Normal) => 1,
        Some(Priority::Skip) => 2,
        None => 3,
        Some(Priority::Max) => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_window_leaves_no_file_tree() {
        let mut v = DetailView::new(SharedIcons::default());
        let mut paths = membrane_core::Paths::default();
        paths.push(["Volume 1", "page 1.png"]);
        let files = [membrane_core::PreviewFile { index: 0, len: 9 }];
        *v.models.files.tree.borrow_mut() = FileTree::new(&files, &paths, Some("Starfall"));
        (v.tab, v.id, v.tree_id) = (FILES, Some(7), Some(7));
        v.file_query = "page".into();
        assert_eq!(v.models.files.total(), 3);
        v.window_closed();
        assert_eq!(v.models.files.total(), 0);
        // Nor does a search outlive it.
        assert!(v.file_query.is_empty());
        // Showing the window again doesn't build it before the Files page is opened.
        assert_eq!((v.tab, v.tree_id), (OVERVIEW, None));
    }

    #[test]
    fn a_search_ends_with_the_files_page() {
        let mut v = DetailView::new(SharedIcons::default());
        let mut paths = membrane_core::Paths::default();
        paths.push(["page 1.png"]);
        paths.push(["notes.txt"]);
        let files = [0, 1].map(|index| membrane_core::PreviewFile { index, len: 9 });
        *v.models.files.tree.borrow_mut() = FileTree::new(&files, &paths, Some("Starfall"));
        v.tab = FILES;
        v.file_query = "page".into();
        v.models.files.tree.borrow_mut().search("page");
        assert_eq!(v.models.files.total(), 2);
        v.show_tab(FILES);
        assert_eq!(v.models.files.total(), 2);
        v.show_tab(OVERVIEW);
        assert_eq!(v.models.files.total(), 3);
        assert!(v.file_query.is_empty());
    }

    #[test]
    fn names_get_places_to_wrap() {
        let z = |s: &str| s.replace(ZWSP, "|");
        assert_eq!(
            z(&breakable("Starfall.S02E01.mkv")),
            "Starfall.|S02E01.|mkv"
        );
        assert_eq!(z(&breakable("a_b c.")), "a_|b c.");
        assert_eq!(
            z(&breakable("Moonforge - 01 (1080p).mkv")),
            "Moonforge - 01 (1080p).|mkv"
        );
        let hash = "0123456789ABCDEF0123456789ABCDEF";
        assert_eq!(z(&breakable(hash)), "0123456789ABCDEF01234567|89ABCDEF");
    }

    #[test]
    fn speed_chart_scale_and_limits() {
        let h: VecDeque<(f64, f64)> = [(400_000.0, 50_000.0), (900_000.0, 80_000.0)].into();
        // A limit the speed comes near is drawn inside the chart.
        let c = chart(&h, (Some(1_000_000.0), None), (330.0, 84.0));
        assert!(c.down_limit.starts_with("M0,"));
        assert!(c.up_limit.is_empty());
        // One far above it is left out, so the line keeps the card's height.
        let c = chart(&h, (Some(50_000_000.0), None), (330.0, 84.0));
        assert!(c.down_limit.is_empty());
        // Nothing yet: no lines.
        let c = chart(&VecDeque::new(), (None, None), (330.0, 84.0));
        assert!(c.down.is_empty() && c.down_area.is_empty());
    }

    #[test]
    fn chart_has_newest_sample_on_the_right() {
        let h: VecDeque<(f64, f64)> = [(100_000.0, 0.0), (200_000.0, 50_000.0)].into();
        let c = chart(&h, (None, None), (590.0, 115.0));
        // Top at 230 KB/s, so 200 KB/s sits 15 px under it.
        assert!(c.down.trim_end().ends_with("590.0,15.0"), "{}", c.down);
        assert!(c.down_area.ends_with("Z"));
        assert!(c.up.starts_with("M580.0,"), "{}", c.up);
    }

    #[test]
    fn chart_points_average_from_the_newest() {
        let h: VecDeque<(f32, f32)> = (0..12).map(|i| (i as f32, 0.0)).collect();
        // One minute: a point a second.
        assert_eq!(chart_points(&h, 60).len(), 12);
        // Five minutes: 0–1, then 2–6 and 7–11; the newest five seconds make the last point.
        let p = chart_points(&h, 300);
        assert_eq!(p.len(), 3);
        assert_eq!(p[0].0, 0.5);
        assert_eq!(p[2].0, 9.0);
        // Only the span's seconds count.
        let h: VecDeque<(f32, f32)> = (0..900).map(|i| (i as f32, 0.0)).collect();
        let p = chart_points(&h, 60);
        assert_eq!((p.len(), p[0].0), (60, 840.0));
        assert_eq!(chart_points(&h, 900).len(), 60);
        assert_eq!(speed_span(250), 300);
        assert_eq!(speed_span(0), 60);
    }

    #[test]
    fn piece_letters_and_counts() {
        use membrane_core::Piece;
        let p = |state, peers| Piece { state, peers };
        let pieces = [
            p(PieceMark::Have, 4),
            p(PieceMark::Arriving, 2),
            p(PieceMark::Missing, 1),
            p(PieceMark::Missing, 3),
            p(PieceMark::Skipped, 1),
            p(PieceMark::Missing, 200),
        ];
        let (states, peers, c) = piece_strings(&pieces, true);
        assert_eq!(states, "123040");
        assert_eq!(peers, "42131z");
        assert_eq!(
            c,
            PieceCounts {
                have: 1,
                wanted: 5,
                arriving: 1,
                rare: 1
            }
        );
        // Not running: nothing is rare, nobody is counted.
        let (states, _, c) = piece_strings(&pieces, false);
        assert_eq!(states, "120040");
        assert_eq!(c.rare, 0);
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
    fn transport_and_encryption() {
        use membrane_core::PeerCrypto as C;
        assert_eq!(transport(true, C::Plain), "uTP");
        assert_eq!(transport(false, C::Handshake), "TCP · hidden");
        assert_eq!(transport(false, C::Rc4), "TCP · encrypted");
    }

    #[test]
    fn addresses_in_full() {
        assert_eq!(address("81.2.69.160".parse().unwrap()), "81.2.69.160");
        assert_eq!(address("2a01:4f8::1".parse().unwrap()), "2a01:4f8::1");
        assert_eq!(address("::ffff:10.0.0.7".parse().unwrap()), "10.0.0.7");
    }

    #[test]
    fn addresses_sort_by_number() {
        let k = |s: &str| address_key(s.parse().unwrap());
        assert!(k("9.0.0.1") < k("10.0.0.1"));
        assert_eq!(k("::ffff:10.0.0.7"), k("10.0.0.7"));
        assert!(k("203.0.113.9") < k("2001:db8::1"));
    }

    #[test]
    fn file_summary() {
        assert_eq!(file_note(0, 0, 0, 0, 0), "0 B · 100% done");
        assert!(file_note(10_000, 1, 480, 1000, 0).ends_with(" · 1 skipped · 48% done"));
        assert!(
            file_note(10_000, 0, 480, 1000, 1).ends_with(" · 48% done · 1 on Max, the rest wait")
        );
    }

    #[test]
    fn peer_summary() {
        assert_eq!(
            peer_note(42, 6, 4),
            "of 42 seen · 6 sending to you · 4 seeds"
        );
        assert_eq!(peer_note(3, 0, 1), "of 3 seen · 1 seed");
        assert_eq!(peer_note(0, 0, 0), "of 0 seen");
    }

    #[test]
    fn peer_columns_start_the_natural_way() {
        let mut s = SortBy {
            key: PEER_DOWN,
            desc: true,
        };
        s.pick(PEER_ADDRESS, peer_starts_desc);
        assert!(!s.desc);
        s.pick(PEER_TOTALS, peer_starts_desc);
        assert!(s.desc);
    }

    #[test]
    fn clients() {
        assert_eq!(client_name("Transmission 4.0.0"), "Transmission 4.0");
        assert_eq!(client_name("rqbit 9.1"), "rqbit 9.1");
        assert_eq!(client_name(""), "Unknown");
    }

    fn tracker(url: &str, status: TrackerStatus, seeds: Option<u32>, next: Option<u64>) -> Tracker {
        Tracker {
            url: url.into(),
            status,
            message: None,
            seeds,
            leeches: seeds.map(|s| s + 1),
            peers: seeds.map(|s| s * 2),
            next_announce: next.map(Duration::from_secs),
            scraped: None,
        }
    }

    #[test]
    fn dht_scrape_lines() {
        assert_eq!(dht_scrape_line(16, 60), "~16 seeds · ~60 peers");
        assert_eq!(dht_scrape_line(1, 1200), "~1 seed · ~1,200 peers");
    }

    #[test]
    fn a_paused_torrents_scraped_tracker() {
        let mut t = tracker(
            "udp://t.test:1/announce",
            TrackerStatus::Stopped,
            Some(14),
            None,
        );
        assert_eq!(tracker_item(&t).label.as_str(), "Stopped");
        assert_eq!(tracker_item(&t).seeds.as_str(), "");
        t.scraped = Some(Duration::from_secs(12 * 60));
        let item = tracker_item(&t);
        assert_eq!(item.label.as_str(), "Paused · scraped 12 min ago");
        assert_eq!((item.seeds.as_str(), item.leeches.as_str()), ("14", "15"));
        assert_eq!(item.peers.as_str(), "");
        t.scraped = Some(Duration::from_secs(5));
        assert_eq!(tracker_item(&t).label.as_str(), "Paused · scraped just now");
    }

    #[test]
    fn tracker_lines_and_order() {
        let a = tracker(
            "udp://a.example:1",
            TrackerStatus::Working,
            Some(31),
            Some(720),
        );
        let b = tracker("udp://b.example:1", TrackerStatus::Error, None, Some(240));
        let c = tracker("udp://c.example:1", TrackerStatus::Updating, None, None);
        let i = tracker_item(&a);
        assert_eq!(
            (i.scheme.as_str(), i.host.as_str(), i.rest.as_str()),
            ("udp://", "a.example", ":1")
        );
        assert_eq!(
            (i.seeds.as_str(), i.leeches.as_str(), i.peers.as_str()),
            ("31", "32", "62")
        );
        assert_eq!(i.next.as_str(), "in 12 min");
        let i = tracker_item(&b);
        assert_eq!(
            (i.label.as_str(), i.seeds.as_str(), i.next.as_str()),
            ("Error", "", "retry in 4 min")
        );
        assert_eq!(tracker_item(&c).label.as_str(), "Asking now…");
        assert_eq!(
            tracker_note(&[a.clone(), b.clone(), c.clone()], true),
            "1 working · 1 failing · 62 peers handed out"
        );
        assert_eq!(
            tracker_note(std::slice::from_ref(&a), false),
            "Torrent paused, asked again when it starts"
        );
        assert_eq!(
            split_url("https://t.example/announce?k=1"),
            ("https://", "t.example", "/announce?k=1")
        );
        // Status, high first: working, updating, error.
        let mut v = [&b, &c, &a];
        let by = SortBy { key: 0, desc: true };
        v.sort_by(|x, y| by.apply(tracker_cmp(x, y, by.key)));
        assert_eq!(
            v.map(|t| t.url.as_str()),
            [
                "udp://a.example:1",
                "udp://c.example:1",
                "udp://b.example:1"
            ]
        );
        // Next announce, soonest first; none last.
        let by = SortBy {
            key: 4,
            desc: false,
        };
        v.sort_by(|x, y| by.apply(tracker_cmp(x, y, by.key)));
        assert_eq!(
            v.map(|t| t.url.as_str()),
            [
                "udp://b.example:1",
                "udp://a.example:1",
                "udp://c.example:1"
            ]
        );
    }

    #[test]
    fn sort_picks_keep_or_start_their_order() {
        let mut s = SortBy { key: 0, desc: true };
        s.pick(3, peer_starts_desc);
        assert_eq!(
            s,
            SortBy {
                key: 3,
                desc: false
            }
        );
        s.desc = true;
        s.pick(3, peer_starts_desc);
        assert_eq!(s, SortBy { key: 3, desc: true });
        s.pick(4, tracker_starts_desc);
        assert_eq!(
            s,
            SortBy {
                key: 4,
                desc: false
            }
        );
    }
}
