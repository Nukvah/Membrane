//! The window's view model: every property the app sets or reads and every action the window
//! can ask for.
//! Property names are the window's (kebab-case); the frontend reads them from `view.*` updates.

#![allow(dead_code, clippy::too_many_arguments)]

use serde::{Deserialize, Serialize};

use super::View;
use super::model::{Callbacks, Color, Image, ModelRc, PropSet, SharedString, Slot, StyledText};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct BigTorrent {
    pub id: i32,
    pub name: SharedString,
    pub folder: SharedString,
    pub size: SharedString,
    /// Its size against the biggest one's, 0 to 1.
    pub share: f32,
}

/// A file of what Create torrent shares, biggest first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct CreateFile {
    /// Path inside the shared folder, "/" between folders.
    pub path: SharedString,
    pub size: SharedString,
    /// Its size against the biggest file's, 0 to 1.
    pub share: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct ControllerRow {
    pub name: SharedString,
    pub note: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct CountryChip {
    pub code: SharedString,
    pub flag: Image,
    pub count: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct DayBar {
    pub down: f32,
    pub up: f32,
    pub future: bool,
    pub today: bool,
    pub tip: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct DriveRow {
    pub name: SharedString,
    pub size: SharedString,
    pub free: SharedString,
    /// Shares of the drive, 0 to 1: Membrane's torrents and everything else.
    pub membrane: f32,
    pub other: f32,
    pub low: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct FavFolder {
    pub name: SharedString,
    pub path: SharedString,
    pub free: SharedString,
    /// How full its drive is, 0 to 1.
    pub used: f32,
    pub default: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct FileRow {
    pub depth: i32,
    pub name: SharedString,
    pub size: SharedString,
    pub checked: i32,
    /// 0 high, 1 normal, 2 skip, 3 mixed (a folder), 4 max, as on the Files page.
    pub priority: i32,
    pub folder: bool,
    pub expanded: bool,
    pub icon: Image,
    pub has_icon: bool,
    /// Already on disk from another torrent (BEP 38).
    pub reuse: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct ImportChip {
    pub label: SharedString,
    pub count: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct ImportPlace {
    pub title: SharedString,
    pub path: SharedString,
    pub count: SharedString,
    pub on: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct ImportRow {
    pub on: bool,
    pub locked: bool,
    pub kind: i32,
    pub name: SharedString,
    pub size: SharedString,
    pub folder: SharedString,
    pub label1: SharedString,
    pub label2: SharedString,
    pub extra: SharedString,
    pub state: SharedString,
    pub tone: i32,
    pub progress: f32,
    pub why: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct ImportSource {
    pub name: SharedString,
    pub mono: SharedString,
    pub sub: SharedString,
    pub path: SharedString,
    pub found: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct ImportTile {
    pub value: SharedString,
    pub label: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct LicenseLine {
    pub name: SharedString,
    pub license: SharedString,
    pub note: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct PeerItem {
    pub flag: Image,
    pub country: SharedString,
    pub address: SharedString,
    /// "uTP · encrypted", "TCP"…
    pub transport: SharedString,
    pub client: SharedString,
    /// How we found the peer: "DHT", "Tracker", "PEX", "Local network", "Incoming".
    pub source: SharedString,
    pub incoming: bool,
    pub progress: f32,
    pub has: SharedString,
    pub seed: bool,
    pub down: SharedString,
    pub up: SharedString,
    pub down_total: SharedString,
    pub up_total: SharedString,
    pub down_idle: bool,
    pub up_idle: bool,
    /// Moving no data either way: listed under "Idle".
    pub idle: bool,
    /// Bytes per second, for the swarm map (star size, streams).
    pub down_rate: f32,
    pub up_rate: f32,
    /// How fast it answers a request, in ms; -1 until it has answered one.
    pub response_ms: i32,
    /// "38 ms", or "–" until it has answered one.
    pub response: SharedString,
    /// A web seed (an HTTP server), shown with a globe in place of a flag.
    pub web: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct PieceDot {
    pub state: i32,
    /// Share of the cell's pieces we have, 0 to 1.
    pub fill: f32,
}

/// What the Info page shows for the selected torrent, ready to read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct InfoCard {
    /// "62%".
    pub percent: SharedString,
    /// "2.6 GB of 4.2 GB".
    pub done: SharedString,
    pub down: SharedString,
    pub up: SharedString,
    pub down_idle: bool,
    pub up_idle: bool,
    /// "3m left", or the state when there is no time to give ("seeding", "paused").
    pub left: SharedString,
    /// "4.2 GB · 11 files, 1 skipped".
    pub size: SharedString,
    pub uploaded: SharedString,
    pub ratio: SharedString,
    pub peers: SharedString,
    /// Connected peers, for "7 of 10 peers have it".
    pub peers_live: i32,
    /// "3.4 copies", "–" when not running.
    pub availability: SharedString,
    /// "1,248 of 2,016 · 2 MB each".
    pub pieces: SharedString,
    pub added: SharedString,
    pub completed: SharedString,
    pub save: SharedString,
    pub private: SharedString,
    /// The v1 info hash (for a v2-only torrent, the truncated v2 one).
    pub hash: SharedString,
    /// The v2 info hash, 64 hex digits; empty for v1 torrents.
    pub hash_v2: SharedString,
    /// "v1", "v2" or "hybrid".
    pub version: SharedString,
    /// Over the piece map card: "1 square = 3 pieces", or "2,016 pieces" when each has one.
    pub map_note: SharedString,
}

/// A file on the Piece map page and the pieces it covers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct PieceFileItem {
    pub name: SharedString,
    pub size: SharedString,
    pub first: i32,
    pub count: i32,
    pub skipped: bool,
    /// Share of its pieces we have, 0 to 100.
    pub percent: i32,
    /// Where its heading starts, in pixels from the map's top.
    pub y: i32,
}

/// The part of the piece map around what is on screen (`PieceMap`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct PieceMapData {
    pub files: ModelRc<PieceFileItem>,
    /// The piece `states` and `peers` start at.
    pub first: i32,
    pub states: SharedString,
    pub peers: SharedString,
    /// Squares in a row; 0 until the page asked for its part.
    pub per_row: i32,
    /// Of the whole map, in pixels.
    pub height: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct SaveFolder {
    pub label: SharedString,
    pub path: SharedString,
    pub current: bool,
    /// "212 GB free", empty when the folder's disk can't be read.
    pub free: SharedString,
    /// How full its disk is, 0 to 1.
    pub used: f32,
    /// 0 for a favourite; a subfolder inside one (not a favourite) is 1 or deeper.
    pub depth: i32,
    /// It has subfolders (a chevron); `open` while they show.
    pub kids: bool,
    pub open: bool,
    /// The "New folder in …" row at the end of an opened folder; `path` is that folder.
    pub make: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct SideComputer {
    pub label: SharedString,
    pub key: i32,
    pub state: i32,
}

/// A filter picked in the search field, shown as a chip over the list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct ChipItem {
    /// "folder", "tracker", "added" or "name".
    pub kind: SharedString,
    pub label: SharedString,
    /// A private tracker (shows a lock).
    pub private: bool,
}

/// A save folder or tracker the filter menu offers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct FilterOption {
    /// What to send back to pick it: the folder or the host.
    pub value: SharedString,
    pub label: SharedString,
    /// The folder's full path; empty for trackers.
    pub detail: SharedString,
    /// Torrents in this view it would leave.
    pub count: i32,
    pub on: bool,
    /// A favourite folder, or a private tracker.
    pub flag: bool,
}

/// The list's filters: the chips, what the filter menu offers, and how many torrents the
/// view has before them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct ListFilters {
    pub chips: Vec<ChipItem>,
    pub folders: Vec<FilterOption>,
    pub trackers: Vec<FilterOption>,
    /// The Added filter on: -1 none, 0 today, 1 this week, 2 this month.
    pub added: i32,
    pub view_count: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct SideItem {
    pub label: SharedString,
    pub count: i32,
    pub key: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct SourceCard {
    pub title: SharedString,
    /// "On", "Stopped", "Off" or "Off for private torrents".
    pub state: SharedString,
    pub on: bool,
    /// Peers it found and how many of them are connected; empty when off.
    pub found: SharedString,
    pub connected: SharedString,
    /// "312 nodes" for DHT.
    pub extra: SharedString,
    /// The DHT's scrape while the torrent is paused or queued: "~16 seeds · ~60 peers".
    pub scrape: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct StatBar {
    pub down: f32,
    pub up: f32,
    pub has_data: bool,
    pub current: bool,
    pub label: SharedString,
    pub tip_title: SharedString,
    pub tip_down: SharedString,
    pub tip_up: SharedString,
    /// "ratio 0.24", or "so far" for today and this month.
    pub tip_note: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct TopRow {
    /// The torrent's id in the list, to select it and open its Info.
    pub id: i32,
    pub name: SharedString,
    pub size: SharedString,
    pub folder: bool,
    pub uploaded: SharedString,
    pub share: f32,
    pub ratio: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct TorrentItem {
    pub id: i32,
    pub name: SharedString,
    pub size: SharedString,
    pub progress: f32,
    pub percent: SharedString,
    pub status: i32,
    pub down: SharedString,
    pub up: SharedString,
    pub eta: SharedString,
    pub peers: SharedString,
    pub ratio: SharedString,
    pub error: SharedString,
    pub line: SharedString,
    /// The value the list is sorted by, as the row shows it ("18 of 42 peers"); empty for
    /// Activity and Name.
    pub context: SharedString,
    /// The quiet label the row sits under for this sort; empty for none.
    pub group: SharedString,
    pub tone: i32,
    pub folder: bool,
    /// The one file's name for single-file torrents (the UI picks its icon by the
    /// extension); empty otherwise.
    pub file: SharedString,
    pub selected: bool,
}

/// A web seed on the Trackers page.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct WebSeedItem {
    pub url: SharedString,
    /// The address in three parts: "https://", the host, and the port and path.
    pub scheme: SharedString,
    pub host: SharedString,
    pub rest: SharedString,
    /// As for trackers: 0 connecting, 1 working, 3 failed, 4 stopped or not needed.
    pub status: i32,
    pub label: SharedString,
    /// What it sent since it connected ("2.4 GB"), and its speed; empty for none.
    pub got: SharedString,
    pub speed: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct TrackerItem {
    pub url: SharedString,
    /// The address in three parts: "udp://", the host, and the port and path.
    pub scheme: SharedString,
    pub host: SharedString,
    pub rest: SharedString,
    /// 0 asking, 1 working, 2 timed out, 3 error, 4 stopped.
    pub status: i32,
    /// "Working", or the reason it failed.
    pub label: SharedString,
    /// What the tracker last said; empty until it answers.
    pub seeds: SharedString,
    pub leeches: SharedString,
    pub peers: SharedString,
    pub next: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct TreeItem {
    pub depth: i32,
    pub name: SharedString,
    pub shown: SharedString,
    pub folder: bool,
    pub expanded: bool,
    pub checked: i32,
    pub line: SharedString,
    pub size: SharedString,
    pub percent: SharedString,
    pub progress: f32,
    pub priority: i32,
    pub complete: bool,
    pub tail: SharedString,
    pub searching: bool,
    pub marked: StyledText,
    pub marked_tail: StyledText,
    pub selected: bool,
    pub icon: Image,
    pub has_icon: bool,
    /// Taken from this torrent when it was added (BEP 38); empty if not.
    pub from: SharedString,
}

#[derive(Default)]
pub struct RootProps {
    pub window_maximized: Slot<bool>,
    pub app_icon: Slot<Image>,
    pub inspector_width: Slot<f32>,
    pub torrents: Slot<ModelRc<TorrentItem>>,
    pub side_statuses: Slot<ModelRc<SideItem>>,
    pub side_folders: Slot<ModelRc<SideItem>>,
    pub list_filters: Slot<ListFilters>,
    pub list_title: Slot<SharedString>,
    pub torrent_count: Slot<i32>,
    pub filter: Slot<i32>,
    pub search: Slot<SharedString>,
    pub sort_column: Slot<i32>,
    pub sort_desc: Slot<bool>,
    pub can_resume: Slot<bool>,
    pub can_pause: Slot<bool>,
    pub can_remove: Slot<bool>,
    pub total_down: Slot<SharedString>,
    pub total_up: Slot<SharedString>,
    pub free_space: Slot<SharedString>,
    pub space_low: Slot<bool>,
    pub space_note: Slot<SharedString>,
    pub space_drives: Slot<ModelRc<DriveRow>>,
    pub space_big: Slot<ModelRc<BigTorrent>>,
    pub month_used: Slot<SharedString>,
    pub month_cap: Slot<SharedString>,
    pub notice: Slot<SharedString>,
    pub drop_hover: Slot<bool>,
    pub side_computers: Slot<ModelRc<SideComputer>>,
    pub computer: Slot<i32>,
    pub remote_name: Slot<SharedString>,
    pub list_note: Slot<SharedString>,
    pub view: Slot<i32>,
    pub one_selected: Slot<bool>,
    pub can_recheck: Slot<bool>,
    pub can_reannounce: Slot<bool>,
    pub options_open: Slot<bool>,
    pub prompt_open: Slot<bool>,
    pub prompt_title: Slot<SharedString>,
    pub prompt_label: Slot<SharedString>,
    pub prompt_text: Slot<SharedString>,
    pub prompt_hint: Slot<SharedString>,
    pub add_open: Slot<bool>,
    pub add_paste: Slot<bool>,
    pub add_handoff: Slot<bool>,
    pub add_summary: Slot<SharedString>,
    pub add_source_ok: Slot<bool>,
    pub add_disk_size: Slot<SharedString>,
    pub add_disk_used: Slot<f32>,
    pub add_disk_selected: Slot<f32>,
    pub add_files_picked: Slot<SharedString>,
    pub add_source: Slot<SharedString>,
    pub add_save_dir: Slot<SharedString>,
    pub add_start_now: Slot<bool>,
    pub add_in_order: Slot<bool>,
    pub add_hint: Slot<SharedString>,
    pub add_hint_is_error: Slot<bool>,
    pub add_selected_size: Slot<SharedString>,
    pub add_free_space: Slot<SharedString>,
    pub add_files: Slot<ModelRc<FileRow>>,
    pub add_file_query: Slot<SharedString>,
    pub add_file_matches: Slot<SharedString>,
    pub add_favorites: Slot<ModelRc<SaveFolder>>,
    pub add_save_dir_starred: Slot<bool>,
    pub add_confirm_label: Slot<SharedString>,
    pub add_can_confirm: Slot<bool>,
    pub add_name: Slot<SharedString>,
    /// "v1", "v2" or "hybrid" once the metadata is in, for the version tag.
    pub add_version: Slot<SharedString>,
    pub add_waiting: Slot<bool>,
    pub add_dupe: Slot<bool>,
    pub add_dupe_note: Slot<SharedString>,
    pub add_new_trackers: Slot<i32>,
    pub add_web_seeds: Slot<ModelRc<SharedString>>,
    pub add_tracker_count: Slot<i32>,
    pub add_new_web_seeds: Slot<i32>,
    /// BEP 38: files of the torrent already on disk from another one.
    pub add_reuse_count: Slot<i32>,
    pub add_reuse_size: Slot<SharedString>,
    pub add_reuse_from: Slot<SharedString>,
    pub add_reuse_on: Slot<bool>,
    pub add_seed_ratio: Slot<SharedString>,
    pub add_seed_days: Slot<SharedString>,
    pub add_down_limit: Slot<SharedString>,
    pub add_up_limit: Slot<SharedString>,
    pub add_ratio_hint: Slot<SharedString>,
    pub add_days_hint: Slot<SharedString>,
    pub add_drop_hover: Slot<bool>,
    pub add_other: Slot<bool>,
    pub add_other_free: Slot<SharedString>,
    pub add_other_used: Slot<f32>,
    pub remove_open: Slot<bool>,
    pub remove_title: Slot<SharedString>,
    pub remove_detail: Slot<SharedString>,
    pub remove_delete_files: Slot<bool>,
}

impl RootProps {
    pub fn collect(&self, out: &mut PropSet) {
        self.window_maximized.collect("window-maximized", out);
        self.app_icon.collect("app-icon", out);
        self.inspector_width.collect("inspector-width", out);
        self.torrents.collect("torrents", out);
        self.side_statuses.collect("side-statuses", out);
        self.side_folders.collect("side-folders", out);
        self.list_filters.collect("list-filters", out);
        self.list_title.collect("list-title", out);
        self.torrent_count.collect("torrent-count", out);
        self.filter.collect("filter", out);
        self.search.collect("search", out);
        self.sort_column.collect("sort-column", out);
        self.sort_desc.collect("sort-desc", out);
        self.can_resume.collect("can-resume", out);
        self.can_pause.collect("can-pause", out);
        self.can_remove.collect("can-remove", out);
        self.total_down.collect("total-down", out);
        self.total_up.collect("total-up", out);
        self.free_space.collect("free-space", out);
        self.space_low.collect("space-low", out);
        self.space_note.collect("space-note", out);
        self.space_drives.collect("space-drives", out);
        self.space_big.collect("space-big", out);
        self.month_used.collect("month-used", out);
        self.month_cap.collect("month-cap", out);
        self.notice.collect("notice", out);
        self.drop_hover.collect("drop-hover", out);
        self.side_computers.collect("side-computers", out);
        self.computer.collect("computer", out);
        self.remote_name.collect("remote-name", out);
        self.list_note.collect("list-note", out);
        self.view.collect("view", out);
        self.one_selected.collect("one-selected", out);
        self.can_recheck.collect("can-recheck", out);
        self.can_reannounce.collect("can-reannounce", out);
        self.options_open.collect("options-open", out);
        self.prompt_open.collect("prompt-open", out);
        self.prompt_title.collect("prompt-title", out);
        self.prompt_label.collect("prompt-label", out);
        self.prompt_text.collect("prompt-text", out);
        self.prompt_hint.collect("prompt-hint", out);
        self.add_open.collect("add-open", out);
        self.add_paste.collect("add-paste", out);
        self.add_handoff.collect("add-handoff", out);
        self.add_summary.collect("add-summary", out);
        self.add_source_ok.collect("add-source-ok", out);
        self.add_disk_size.collect("add-disk-size", out);
        self.add_disk_used.collect("add-disk-used", out);
        self.add_disk_selected.collect("add-disk-selected", out);
        self.add_files_picked.collect("add-files-picked", out);
        self.add_source.collect("add-source", out);
        self.add_save_dir.collect("add-save-dir", out);
        self.add_start_now.collect("add-start-now", out);
        self.add_in_order.collect("add-in-order", out);
        self.add_hint.collect("add-hint", out);
        self.add_hint_is_error.collect("add-hint-is-error", out);
        self.add_selected_size.collect("add-selected-size", out);
        self.add_free_space.collect("add-free-space", out);
        self.add_files.collect("add-files", out);
        self.add_file_query.collect("add-file-query", out);
        self.add_file_matches.collect("add-file-matches", out);
        self.add_favorites.collect("add-favorites", out);
        self.add_save_dir_starred
            .collect("add-save-dir-starred", out);
        self.add_confirm_label.collect("add-confirm-label", out);
        self.add_can_confirm.collect("add-can-confirm", out);
        self.add_name.collect("add-name", out);
        self.add_version.collect("add-version", out);
        self.add_waiting.collect("add-waiting", out);
        self.add_dupe.collect("add-dupe", out);
        self.add_dupe_note.collect("add-dupe-note", out);
        self.add_new_trackers.collect("add-new-trackers", out);
        self.add_web_seeds.collect("add-web-seeds", out);
        self.add_tracker_count.collect("add-tracker-count", out);
        self.add_new_web_seeds.collect("add-new-web-seeds", out);
        self.add_reuse_count.collect("add-reuse-count", out);
        self.add_reuse_size.collect("add-reuse-size", out);
        self.add_reuse_from.collect("add-reuse-from", out);
        self.add_reuse_on.collect("add-reuse-on", out);
        self.add_seed_ratio.collect("add-seed-ratio", out);
        self.add_seed_days.collect("add-seed-days", out);
        self.add_down_limit.collect("add-down-limit", out);
        self.add_up_limit.collect("add-up-limit", out);
        self.add_ratio_hint.collect("add-ratio-hint", out);
        self.add_days_hint.collect("add-days-hint", out);
        self.add_drop_hover.collect("add-drop-hover", out);
        self.add_other.collect("add-other", out);
        self.add_other_free.collect("add-other-free", out);
        self.add_other_used.collect("add-other-used", out);
        self.remove_open.collect("remove-open", out);
        self.remove_title.collect("remove-title", out);
        self.remove_detail.collect("remove-detail", out);
        self.remove_delete_files.collect("remove-delete-files", out);
    }
    /// The window changed a two-way property (a text field, a toggle).
    pub fn apply(&self, key: &str, value: serde_json::Value) -> bool {
        match key {
            "window-maximized" => self.window_maximized.apply(value),
            "app-icon" => self.app_icon.apply(value),
            "inspector-width" => self.inspector_width.apply(value),
            "torrents" => self.torrents.apply(value),
            "side-statuses" => self.side_statuses.apply(value),
            "side-folders" => self.side_folders.apply(value),
            "list-filters" => self.list_filters.apply(value),
            "list-title" => self.list_title.apply(value),
            "torrent-count" => self.torrent_count.apply(value),
            "filter" => self.filter.apply(value),
            "search" => self.search.apply(value),
            "sort-column" => self.sort_column.apply(value),
            "sort-desc" => self.sort_desc.apply(value),
            "can-resume" => self.can_resume.apply(value),
            "can-pause" => self.can_pause.apply(value),
            "can-remove" => self.can_remove.apply(value),
            "total-down" => self.total_down.apply(value),
            "total-up" => self.total_up.apply(value),
            "free-space" => self.free_space.apply(value),
            "space-low" => self.space_low.apply(value),
            "space-note" => self.space_note.apply(value),
            "space-drives" => self.space_drives.apply(value),
            "space-big" => self.space_big.apply(value),
            "month-used" => self.month_used.apply(value),
            "month-cap" => self.month_cap.apply(value),
            "notice" => self.notice.apply(value),
            "drop-hover" => self.drop_hover.apply(value),
            "side-computers" => self.side_computers.apply(value),
            "computer" => self.computer.apply(value),
            "remote-name" => self.remote_name.apply(value),
            "list-note" => self.list_note.apply(value),
            "view" => self.view.apply(value),
            "one-selected" => self.one_selected.apply(value),
            "can-recheck" => self.can_recheck.apply(value),
            "can-reannounce" => self.can_reannounce.apply(value),
            "options-open" => self.options_open.apply(value),
            "prompt-open" => self.prompt_open.apply(value),
            "prompt-title" => self.prompt_title.apply(value),
            "prompt-label" => self.prompt_label.apply(value),
            "prompt-text" => self.prompt_text.apply(value),
            "prompt-hint" => self.prompt_hint.apply(value),
            "add-open" => self.add_open.apply(value),
            "add-paste" => self.add_paste.apply(value),
            "add-handoff" => self.add_handoff.apply(value),
            "add-summary" => self.add_summary.apply(value),
            "add-source-ok" => self.add_source_ok.apply(value),
            "add-disk-size" => self.add_disk_size.apply(value),
            "add-disk-used" => self.add_disk_used.apply(value),
            "add-disk-selected" => self.add_disk_selected.apply(value),
            "add-files-picked" => self.add_files_picked.apply(value),
            "add-source" => self.add_source.apply(value),
            "add-save-dir" => self.add_save_dir.apply(value),
            "add-start-now" => self.add_start_now.apply(value),
            "add-in-order" => self.add_in_order.apply(value),
            "add-hint" => self.add_hint.apply(value),
            "add-hint-is-error" => self.add_hint_is_error.apply(value),
            "add-selected-size" => self.add_selected_size.apply(value),
            "add-free-space" => self.add_free_space.apply(value),
            "add-files" => self.add_files.apply(value),
            "add-file-query" => self.add_file_query.apply(value),
            "add-file-matches" => self.add_file_matches.apply(value),
            "add-favorites" => self.add_favorites.apply(value),
            "add-save-dir-starred" => self.add_save_dir_starred.apply(value),
            "add-confirm-label" => self.add_confirm_label.apply(value),
            "add-can-confirm" => self.add_can_confirm.apply(value),
            "add-name" => self.add_name.apply(value),
            "add-version" => self.add_version.apply(value),
            "add-waiting" => self.add_waiting.apply(value),
            "add-dupe" => self.add_dupe.apply(value),
            "add-dupe-note" => self.add_dupe_note.apply(value),
            "add-new-trackers" => self.add_new_trackers.apply(value),
            "add-web-seeds" => self.add_web_seeds.apply(value),
            "add-tracker-count" => self.add_tracker_count.apply(value),
            "add-new-web-seeds" => self.add_new_web_seeds.apply(value),
            "add-reuse-count" => self.add_reuse_count.apply(value),
            "add-reuse-size" => self.add_reuse_size.apply(value),
            "add-reuse-from" => self.add_reuse_from.apply(value),
            "add-reuse-on" => self.add_reuse_on.apply(value),
            "add-seed-ratio" => self.add_seed_ratio.apply(value),
            "add-seed-days" => self.add_seed_days.apply(value),
            "add-down-limit" => self.add_down_limit.apply(value),
            "add-up-limit" => self.add_up_limit.apply(value),
            "add-ratio-hint" => self.add_ratio_hint.apply(value),
            "add-days-hint" => self.add_days_hint.apply(value),
            "add-drop-hover" => self.add_drop_hover.apply(value),
            "add-other" => self.add_other.apply(value),
            "add-other-free" => self.add_other_free.apply(value),
            "add-other-used" => self.add_other_used.apply(value),
            "remove-open" => self.remove_open.apply(value),
            "remove-title" => self.remove_title.apply(value),
            "remove-detail" => self.remove_detail.apply(value),
            "remove-delete-files" => self.remove_delete_files.apply(value),
            _ => false,
        }
    }
}

#[derive(Default)]
pub struct CreateDataProps {
    pub source: Slot<SharedString>,
    pub is_folder: Slot<bool>,
    pub source_title: Slot<SharedString>,
    pub source_info: Slot<SharedString>,
    pub name: Slot<SharedString>,
    pub trackers: Slot<SharedString>,
    pub web_seeds: Slot<SharedString>,
    pub comment: Slot<SharedString>,
    pub private: Slot<bool>,
    pub piece_size: Slot<i32>,
    pub piece_auto: Slot<SharedString>,
    pub seed: Slot<bool>,
    pub hint: Slot<SharedString>,
    pub hint_is_error: Slot<bool>,
    pub busy: Slot<bool>,
    pub progress: Slot<f32>,
    pub progress_label: Slot<SharedString>,
    pub eta: Slot<SharedString>,
    pub bytes: Slot<f64>,
    pub files: Slot<ModelRc<CreateFile>>,
    pub file_count: Slot<i32>,
    pub save_dir: Slot<SharedString>,
    pub done: Slot<bool>,
    pub done_file: Slot<SharedString>,
    pub done_note: Slot<SharedString>,
    pub magnet: Slot<SharedString>,
    pub done_id: Slot<i32>,
}

impl CreateDataProps {
    pub fn collect(&self, out: &mut PropSet) {
        self.source.collect("CreateData.source", out);
        self.is_folder.collect("CreateData.is-folder", out);
        self.source_title.collect("CreateData.source-title", out);
        self.source_info.collect("CreateData.source-info", out);
        self.name.collect("CreateData.name", out);
        self.trackers.collect("CreateData.trackers", out);
        self.web_seeds.collect("CreateData.web-seeds", out);
        self.comment.collect("CreateData.comment", out);
        self.private.collect("CreateData.private", out);
        self.piece_size.collect("CreateData.piece-size", out);
        self.piece_auto.collect("CreateData.piece-auto", out);
        self.seed.collect("CreateData.seed", out);
        self.hint.collect("CreateData.hint", out);
        self.hint_is_error.collect("CreateData.hint-is-error", out);
        self.busy.collect("CreateData.busy", out);
        self.progress.collect("CreateData.progress", out);
        self.progress_label
            .collect("CreateData.progress-label", out);
        self.eta.collect("CreateData.eta", out);
        self.bytes.collect("CreateData.bytes", out);
        self.files.collect("CreateData.files", out);
        self.file_count.collect("CreateData.file-count", out);
        self.save_dir.collect("CreateData.save-dir", out);
        self.done.collect("CreateData.done", out);
        self.done_file.collect("CreateData.done-file", out);
        self.done_note.collect("CreateData.done-note", out);
        self.magnet.collect("CreateData.magnet", out);
        self.done_id.collect("CreateData.done-id", out);
    }
    /// The window changed a two-way property (a text field, a toggle).
    pub fn apply(&self, key: &str, value: serde_json::Value) -> bool {
        match key {
            "CreateData.source" => self.source.apply(value),
            "CreateData.is-folder" => self.is_folder.apply(value),
            "CreateData.source-title" => self.source_title.apply(value),
            "CreateData.source-info" => self.source_info.apply(value),
            "CreateData.name" => self.name.apply(value),
            "CreateData.trackers" => self.trackers.apply(value),
            "CreateData.web-seeds" => self.web_seeds.apply(value),
            "CreateData.comment" => self.comment.apply(value),
            "CreateData.private" => self.private.apply(value),
            "CreateData.piece-size" => self.piece_size.apply(value),
            "CreateData.piece-auto" => self.piece_auto.apply(value),
            "CreateData.seed" => self.seed.apply(value),
            "CreateData.hint" => self.hint.apply(value),
            "CreateData.hint-is-error" => self.hint_is_error.apply(value),
            "CreateData.busy" => self.busy.apply(value),
            "CreateData.progress" => self.progress.apply(value),
            "CreateData.progress-label" => self.progress_label.apply(value),
            "CreateData.eta" => self.eta.apply(value),
            "CreateData.bytes" => self.bytes.apply(value),
            "CreateData.files" => self.files.apply(value),
            "CreateData.file-count" => self.file_count.apply(value),
            "CreateData.save-dir" => self.save_dir.apply(value),
            "CreateData.done" => self.done.apply(value),
            "CreateData.done-file" => self.done_file.apply(value),
            "CreateData.done-note" => self.done_note.apply(value),
            "CreateData.magnet" => self.magnet.apply(value),
            "CreateData.done-id" => self.done_id.apply(value),
            _ => false,
        }
    }
}

#[derive(Default)]
pub struct DetailDataProps {
    pub tab: Slot<i32>,
    pub has_selection: Slot<bool>,
    pub elsewhere: Slot<SharedString>,
    pub title: Slot<SharedString>,
    pub subtitle: Slot<SharedString>,
    pub down_now: Slot<SharedString>,
    pub up_now: Slot<SharedString>,
    pub down_line: Slot<SharedString>,
    pub down_area: Slot<SharedString>,
    pub up_line: Slot<SharedString>,
    pub chart_width: Slot<i32>,
    pub chart_height: Slot<i32>,
    pub down_limit_line: Slot<SharedString>,
    pub up_limit_line: Slot<SharedString>,
    pub kv_progress: Slot<SharedString>,
    pub kv_peers: Slot<SharedString>,
    pub kv_ratio: Slot<SharedString>,
    pub kv_save: Slot<SharedString>,
    /// The torrent's completion in the pages' top bar: 0 to 1, the list's tone, the big
    /// word ("63%", "Seeding", "Completed") and the quiet line under it.
    pub head_progress: Slot<f32>,
    pub head_tone: Slot<i32>,
    pub head_big: Slot<SharedString>,
    pub head_line: Slot<SharedString>,
    pub dots: Slot<ModelRc<PieceDot>>,
    pub pieces_capacity: Slot<i32>,
    pub pieces_summary: Slot<SharedString>,
    pub info: Slot<InfoCard>,
    pub speed_span: Slot<i32>,
    pub swarm_folded: Slot<bool>,
    pub piece_map: Slot<PieceMapData>,
    pub piece_head: Slot<SharedString>,
    pub piece_note: Slot<SharedString>,
    pub live: Slot<bool>,
    pub fastest: Slot<ModelRc<PeerItem>>,
    pub tracker_head: Slot<SharedString>,
    pub tracker_note: Slot<SharedString>,
    pub tracker_sort: Slot<i32>,
    pub tracker_desc: Slot<bool>,
    pub trackers: Slot<ModelRc<TrackerItem>>,
    pub web_seeds: Slot<ModelRc<WebSeedItem>>,
    pub sources: Slot<ModelRc<SourceCard>>,
    pub adding_tracker: Slot<bool>,
    pub new_tracker: Slot<SharedString>,
    pub peer_head: Slot<SharedString>,
    pub peer_note: Slot<SharedString>,
    pub peer_sort: Slot<i32>,
    pub peer_desc: Slot<bool>,
    pub countries: Slot<ModelRc<CountryChip>>,
    pub more_countries: Slot<ModelRc<CountryChip>>,
    pub more_count: Slot<i32>,
    pub country_filter: Slot<i32>,
    pub all_peers: Slot<i32>,
    pub peers: Slot<ModelRc<PeerItem>>,
    pub file_head: Slot<SharedString>,
    pub file_note: Slot<SharedString>,
    pub file_sort: Slot<i32>,
    pub file_desc: Slot<bool>,
    pub files: Slot<ModelRc<TreeItem>>,
    pub file_query: Slot<SharedString>,
    pub file_matches: Slot<SharedString>,
    pub short_names: Slot<bool>,
    pub files_picked: Slot<i32>,
    /// The Files page shows lines from this one on (`DetailView::files_window`).
    pub files_from: Slot<i32>,
    /// Every line of the Files page, also those off screen.
    pub files_total: Slot<i32>,
    pub file_single: Slot<bool>,
}

impl DetailDataProps {
    pub fn collect(&self, out: &mut PropSet) {
        self.tab.collect("DetailData.tab", out);
        self.has_selection.collect("DetailData.has-selection", out);
        self.elsewhere.collect("DetailData.elsewhere", out);
        self.title.collect("DetailData.title", out);
        self.subtitle.collect("DetailData.subtitle", out);
        self.down_now.collect("DetailData.down-now", out);
        self.up_now.collect("DetailData.up-now", out);
        self.down_line.collect("DetailData.down-line", out);
        self.down_area.collect("DetailData.down-area", out);
        self.up_line.collect("DetailData.up-line", out);
        self.chart_width.collect("DetailData.chart-width", out);
        self.chart_height.collect("DetailData.chart-height", out);
        self.down_limit_line
            .collect("DetailData.down-limit-line", out);
        self.up_limit_line.collect("DetailData.up-limit-line", out);
        self.kv_progress.collect("DetailData.kv-progress", out);
        self.kv_peers.collect("DetailData.kv-peers", out);
        self.kv_ratio.collect("DetailData.kv-ratio", out);
        self.kv_save.collect("DetailData.kv-save", out);
        self.head_progress.collect("DetailData.head-progress", out);
        self.head_tone.collect("DetailData.head-tone", out);
        self.head_big.collect("DetailData.head-big", out);
        self.head_line.collect("DetailData.head-line", out);
        self.dots.collect("DetailData.dots", out);
        self.pieces_capacity
            .collect("DetailData.pieces-capacity", out);
        self.pieces_summary
            .collect("DetailData.pieces-summary", out);
        self.info.collect("DetailData.info", out);
        self.speed_span.collect("DetailData.speed-span", out);
        self.swarm_folded.collect("DetailData.swarm-folded", out);
        self.piece_map.collect("DetailData.piece-map", out);
        self.piece_head.collect("DetailData.piece-head", out);
        self.piece_note.collect("DetailData.piece-note", out);
        self.live.collect("DetailData.live", out);
        self.fastest.collect("DetailData.fastest", out);
        self.tracker_head.collect("DetailData.tracker-head", out);
        self.tracker_note.collect("DetailData.tracker-note", out);
        self.tracker_sort.collect("DetailData.tracker-sort", out);
        self.tracker_desc.collect("DetailData.tracker-desc", out);
        self.trackers.collect("DetailData.trackers", out);
        self.web_seeds.collect("DetailData.web-seeds", out);
        self.sources.collect("DetailData.sources", out);
        self.adding_tracker
            .collect("DetailData.adding-tracker", out);
        self.new_tracker.collect("DetailData.new-tracker", out);
        self.peer_head.collect("DetailData.peer-head", out);
        self.peer_note.collect("DetailData.peer-note", out);
        self.peer_sort.collect("DetailData.peer-sort", out);
        self.peer_desc.collect("DetailData.peer-desc", out);
        self.countries.collect("DetailData.countries", out);
        self.more_countries
            .collect("DetailData.more-countries", out);
        self.more_count.collect("DetailData.more-count", out);
        self.country_filter
            .collect("DetailData.country-filter", out);
        self.all_peers.collect("DetailData.all-peers", out);
        self.peers.collect("DetailData.peers", out);
        self.file_head.collect("DetailData.file-head", out);
        self.file_note.collect("DetailData.file-note", out);
        self.file_sort.collect("DetailData.file-sort", out);
        self.file_desc.collect("DetailData.file-desc", out);
        self.files.collect("DetailData.files", out);
        self.file_query.collect("DetailData.file-query", out);
        self.file_matches.collect("DetailData.file-matches", out);
        self.short_names.collect("DetailData.short-names", out);
        self.files_picked.collect("DetailData.files-picked", out);
        self.files_from.collect("DetailData.files-from", out);
        self.files_total.collect("DetailData.files-total", out);
        self.file_single.collect("DetailData.file-single", out);
    }
    /// The window changed a two-way property (a text field, a toggle).
    pub fn apply(&self, key: &str, value: serde_json::Value) -> bool {
        match key {
            "DetailData.tab" => self.tab.apply(value),
            "DetailData.has-selection" => self.has_selection.apply(value),
            "DetailData.elsewhere" => self.elsewhere.apply(value),
            "DetailData.title" => self.title.apply(value),
            "DetailData.subtitle" => self.subtitle.apply(value),
            "DetailData.down-now" => self.down_now.apply(value),
            "DetailData.up-now" => self.up_now.apply(value),
            "DetailData.down-line" => self.down_line.apply(value),
            "DetailData.down-area" => self.down_area.apply(value),
            "DetailData.up-line" => self.up_line.apply(value),
            "DetailData.chart-width" => self.chart_width.apply(value),
            "DetailData.chart-height" => self.chart_height.apply(value),
            "DetailData.down-limit-line" => self.down_limit_line.apply(value),
            "DetailData.up-limit-line" => self.up_limit_line.apply(value),
            "DetailData.kv-progress" => self.kv_progress.apply(value),
            "DetailData.kv-peers" => self.kv_peers.apply(value),
            "DetailData.kv-ratio" => self.kv_ratio.apply(value),
            "DetailData.kv-save" => self.kv_save.apply(value),
            "DetailData.head-progress" => self.head_progress.apply(value),
            "DetailData.head-tone" => self.head_tone.apply(value),
            "DetailData.head-big" => self.head_big.apply(value),
            "DetailData.head-line" => self.head_line.apply(value),
            "DetailData.dots" => self.dots.apply(value),
            "DetailData.pieces-capacity" => self.pieces_capacity.apply(value),
            "DetailData.pieces-summary" => self.pieces_summary.apply(value),
            "DetailData.info" => self.info.apply(value),
            "DetailData.speed-span" => self.speed_span.apply(value),
            "DetailData.swarm-folded" => self.swarm_folded.apply(value),
            "DetailData.piece-map" => self.piece_map.apply(value),
            "DetailData.piece-head" => self.piece_head.apply(value),
            "DetailData.piece-note" => self.piece_note.apply(value),
            "DetailData.live" => self.live.apply(value),
            "DetailData.fastest" => self.fastest.apply(value),
            "DetailData.tracker-head" => self.tracker_head.apply(value),
            "DetailData.tracker-note" => self.tracker_note.apply(value),
            "DetailData.tracker-sort" => self.tracker_sort.apply(value),
            "DetailData.tracker-desc" => self.tracker_desc.apply(value),
            "DetailData.trackers" => self.trackers.apply(value),
            "DetailData.web-seeds" => self.web_seeds.apply(value),
            "DetailData.sources" => self.sources.apply(value),
            "DetailData.adding-tracker" => self.adding_tracker.apply(value),
            "DetailData.new-tracker" => self.new_tracker.apply(value),
            "DetailData.peer-head" => self.peer_head.apply(value),
            "DetailData.peer-note" => self.peer_note.apply(value),
            "DetailData.peer-sort" => self.peer_sort.apply(value),
            "DetailData.peer-desc" => self.peer_desc.apply(value),
            "DetailData.countries" => self.countries.apply(value),
            "DetailData.more-countries" => self.more_countries.apply(value),
            "DetailData.more-count" => self.more_count.apply(value),
            "DetailData.country-filter" => self.country_filter.apply(value),
            "DetailData.all-peers" => self.all_peers.apply(value),
            "DetailData.peers" => self.peers.apply(value),
            "DetailData.file-head" => self.file_head.apply(value),
            "DetailData.file-note" => self.file_note.apply(value),
            "DetailData.file-sort" => self.file_sort.apply(value),
            "DetailData.file-desc" => self.file_desc.apply(value),
            "DetailData.files" => self.files.apply(value),
            "DetailData.file-query" => self.file_query.apply(value),
            "DetailData.file-matches" => self.file_matches.apply(value),
            "DetailData.short-names" => self.short_names.apply(value),
            "DetailData.files-picked" => self.files_picked.apply(value),
            "DetailData.file-single" => self.file_single.apply(value),
            _ => false,
        }
    }
}

#[derive(Default)]
pub struct ImportDataProps {
    pub sources: Slot<ModelRc<ImportSource>>,
    pub source: Slot<i32>,
    pub source_name: Slot<SharedString>,
    pub places: Slot<ModelRc<ImportPlace>>,
    pub scanning: Slot<bool>,
    pub note: Slot<SharedString>,
    pub running: Slot<SharedString>,
    pub running_hint: Slot<SharedString>,
    pub running_cmd: Slot<SharedString>,
    pub rows: Slot<ModelRc<ImportRow>>,
    pub chips: Slot<ModelRc<ImportChip>>,
    pub filter: Slot<i32>,
    pub query: Slot<SharedString>,
    pub all_state: Slot<i32>,
    pub more: Slot<SharedString>,
    pub trust: Slot<i32>,
    pub keep_paused: Slot<bool>,
    pub keep_labels: Slot<bool>,
    pub star_folders: Slot<bool>,
    pub keep_limits: Slot<bool>,
    pub include_missing: Slot<bool>,
    pub trust_hint: Slot<SharedString>,
    pub labels_title: Slot<SharedString>,
    pub star_hint: Slot<SharedString>,
    pub dupes_hint: Slot<SharedString>,
    pub summary_bold: Slot<SharedString>,
    pub summary: Slot<SharedString>,
    pub blocked: Slot<SharedString>,
    pub can_import: Slot<bool>,
    pub import_label: Slot<SharedString>,
    pub phase: Slot<i32>,
    pub done_title: Slot<SharedString>,
    pub done_hint: Slot<SharedString>,
    pub tiles: Slot<ModelRc<ImportTile>>,
    pub skipped: Slot<ModelRc<ImportRow>>,
    pub busy: Slot<bool>,
    pub busy_title: Slot<SharedString>,
    pub busy_count: Slot<SharedString>,
    pub busy_detail: Slot<SharedString>,
    pub busy_progress: Slot<f32>,
}

impl ImportDataProps {
    pub fn collect(&self, out: &mut PropSet) {
        self.sources.collect("ImportData.sources", out);
        self.source.collect("ImportData.source", out);
        self.source_name.collect("ImportData.source-name", out);
        self.places.collect("ImportData.places", out);
        self.scanning.collect("ImportData.scanning", out);
        self.note.collect("ImportData.note", out);
        self.running.collect("ImportData.running", out);
        self.running_hint.collect("ImportData.running-hint", out);
        self.running_cmd.collect("ImportData.running-cmd", out);
        self.rows.collect("ImportData.rows", out);
        self.chips.collect("ImportData.chips", out);
        self.filter.collect("ImportData.filter", out);
        self.query.collect("ImportData.query", out);
        self.all_state.collect("ImportData.all-state", out);
        self.more.collect("ImportData.more", out);
        self.trust.collect("ImportData.trust", out);
        self.keep_paused.collect("ImportData.keep-paused", out);
        self.keep_labels.collect("ImportData.keep-labels", out);
        self.star_folders.collect("ImportData.star-folders", out);
        self.keep_limits.collect("ImportData.keep-limits", out);
        self.include_missing
            .collect("ImportData.include-missing", out);
        self.trust_hint.collect("ImportData.trust-hint", out);
        self.labels_title.collect("ImportData.labels-title", out);
        self.star_hint.collect("ImportData.star-hint", out);
        self.dupes_hint.collect("ImportData.dupes-hint", out);
        self.summary_bold.collect("ImportData.summary-bold", out);
        self.summary.collect("ImportData.summary", out);
        self.blocked.collect("ImportData.blocked", out);
        self.can_import.collect("ImportData.can-import", out);
        self.import_label.collect("ImportData.import-label", out);
        self.phase.collect("ImportData.phase", out);
        self.done_title.collect("ImportData.done-title", out);
        self.done_hint.collect("ImportData.done-hint", out);
        self.tiles.collect("ImportData.tiles", out);
        self.skipped.collect("ImportData.skipped", out);
        self.busy.collect("ImportData.busy", out);
        self.busy_title.collect("ImportData.busy-title", out);
        self.busy_count.collect("ImportData.busy-count", out);
        self.busy_detail.collect("ImportData.busy-detail", out);
        self.busy_progress.collect("ImportData.busy-progress", out);
    }
    /// The window changed a two-way property (a text field, a toggle).
    pub fn apply(&self, key: &str, value: serde_json::Value) -> bool {
        match key {
            "ImportData.sources" => self.sources.apply(value),
            "ImportData.source" => self.source.apply(value),
            "ImportData.source-name" => self.source_name.apply(value),
            "ImportData.places" => self.places.apply(value),
            "ImportData.scanning" => self.scanning.apply(value),
            "ImportData.note" => self.note.apply(value),
            "ImportData.running" => self.running.apply(value),
            "ImportData.running-hint" => self.running_hint.apply(value),
            "ImportData.running-cmd" => self.running_cmd.apply(value),
            "ImportData.rows" => self.rows.apply(value),
            "ImportData.chips" => self.chips.apply(value),
            "ImportData.filter" => self.filter.apply(value),
            "ImportData.query" => self.query.apply(value),
            "ImportData.all-state" => self.all_state.apply(value),
            "ImportData.more" => self.more.apply(value),
            "ImportData.trust" => self.trust.apply(value),
            "ImportData.keep-paused" => self.keep_paused.apply(value),
            "ImportData.keep-labels" => self.keep_labels.apply(value),
            "ImportData.star-folders" => self.star_folders.apply(value),
            "ImportData.keep-limits" => self.keep_limits.apply(value),
            "ImportData.include-missing" => self.include_missing.apply(value),
            "ImportData.trust-hint" => self.trust_hint.apply(value),
            "ImportData.labels-title" => self.labels_title.apply(value),
            "ImportData.star-hint" => self.star_hint.apply(value),
            "ImportData.dupes-hint" => self.dupes_hint.apply(value),
            "ImportData.summary-bold" => self.summary_bold.apply(value),
            "ImportData.summary" => self.summary.apply(value),
            "ImportData.blocked" => self.blocked.apply(value),
            "ImportData.can-import" => self.can_import.apply(value),
            "ImportData.import-label" => self.import_label.apply(value),
            "ImportData.phase" => self.phase.apply(value),
            "ImportData.done-title" => self.done_title.apply(value),
            "ImportData.done-hint" => self.done_hint.apply(value),
            "ImportData.tiles" => self.tiles.apply(value),
            "ImportData.skipped" => self.skipped.apply(value),
            "ImportData.busy" => self.busy.apply(value),
            "ImportData.busy-title" => self.busy_title.apply(value),
            "ImportData.busy-count" => self.busy_count.apply(value),
            "ImportData.busy-detail" => self.busy_detail.apply(value),
            "ImportData.busy-progress" => self.busy_progress.apply(value),
            _ => false,
        }
    }
}

#[derive(Default)]
pub struct OptionsDataProps {
    pub name: Slot<SharedString>,
    pub save_dir: Slot<SharedString>,
    pub save_note: Slot<SharedString>,
    pub down_on: Slot<bool>,
    pub down_value: Slot<SharedString>,
    pub down_unit: Slot<i32>,
    pub down_pos: Slot<f32>,
    pub up_on: Slot<bool>,
    pub up_value: Slot<SharedString>,
    pub up_unit: Slot<i32>,
    pub up_pos: Slot<f32>,
    pub seed_mode: Slot<i32>,
    pub seed_global: Slot<SharedString>,
    pub seed_ratio: Slot<SharedString>,
    pub seed_days: Slot<SharedString>,
    pub seed_then: Slot<i32>,
    pub in_order: Slot<bool>,
}

impl OptionsDataProps {
    pub fn collect(&self, out: &mut PropSet) {
        self.name.collect("OptionsData.name", out);
        self.save_dir.collect("OptionsData.save-dir", out);
        self.save_note.collect("OptionsData.save-note", out);
        self.down_on.collect("OptionsData.down-on", out);
        self.down_value.collect("OptionsData.down-value", out);
        self.down_unit.collect("OptionsData.down-unit", out);
        self.down_pos.collect("OptionsData.down-pos", out);
        self.up_on.collect("OptionsData.up-on", out);
        self.up_value.collect("OptionsData.up-value", out);
        self.up_unit.collect("OptionsData.up-unit", out);
        self.up_pos.collect("OptionsData.up-pos", out);
        self.seed_mode.collect("OptionsData.seed-mode", out);
        self.seed_global.collect("OptionsData.seed-global", out);
        self.seed_ratio.collect("OptionsData.seed-ratio", out);
        self.seed_days.collect("OptionsData.seed-days", out);
        self.seed_then.collect("OptionsData.seed-then", out);
        self.in_order.collect("OptionsData.in-order", out);
    }
    /// The window changed a two-way property (a text field, a toggle).
    pub fn apply(&self, key: &str, value: serde_json::Value) -> bool {
        match key {
            "OptionsData.name" => self.name.apply(value),
            "OptionsData.save-dir" => self.save_dir.apply(value),
            "OptionsData.save-note" => self.save_note.apply(value),
            "OptionsData.down-on" => self.down_on.apply(value),
            "OptionsData.down-value" => self.down_value.apply(value),
            "OptionsData.down-unit" => self.down_unit.apply(value),
            "OptionsData.down-pos" => self.down_pos.apply(value),
            "OptionsData.up-on" => self.up_on.apply(value),
            "OptionsData.up-value" => self.up_value.apply(value),
            "OptionsData.up-unit" => self.up_unit.apply(value),
            "OptionsData.up-pos" => self.up_pos.apply(value),
            "OptionsData.seed-mode" => self.seed_mode.apply(value),
            "OptionsData.seed-global" => self.seed_global.apply(value),
            "OptionsData.seed-ratio" => self.seed_ratio.apply(value),
            "OptionsData.seed-days" => self.seed_days.apply(value),
            "OptionsData.seed-then" => self.seed_then.apply(value),
            "OptionsData.in-order" => self.in_order.apply(value),
            _ => false,
        }
    }
}

#[derive(Default)]
pub struct SettingsDataProps {
    pub page: Slot<i32>,
    pub search: Slot<SharedString>,
    pub hits: Slot<ModelRc<bool>>,
    pub cap_on: Slot<bool>,
    pub cap_value: Slot<SharedString>,
    pub cap_unit: Slot<i32>,
    pub cap_action: Slot<i32>,
    pub cap_count_up: Slot<bool>,
    pub cap_used: Slot<SharedString>,
    pub cap_of: Slot<SharedString>,
    pub cap_first: Slot<SharedString>,
    pub cap_last: Slot<SharedString>,
    pub cap_line: Slot<SharedString>,
    pub cap_down_share: Slot<f32>,
    pub cap_up_share: Slot<f32>,
    pub cap_down_label: Slot<SharedString>,
    pub cap_up_label: Slot<SharedString>,
    pub cap_state: Slot<i32>,
    pub days: Slot<ModelRc<DayBar>>,
    pub down_on: Slot<bool>,
    pub down_value: Slot<SharedString>,
    pub down_unit: Slot<i32>,
    pub down_pos: Slot<f32>,
    pub down_now: Slot<SharedString>,
    pub up_on: Slot<bool>,
    pub up_value: Slot<SharedString>,
    pub up_unit: Slot<i32>,
    pub up_pos: Slot<f32>,
    pub up_now: Slot<SharedString>,
    pub limits_note: Slot<SharedString>,
    pub sched_on: Slot<bool>,
    pub sched_from: Slot<SharedString>,
    pub sched_to: Slot<SharedString>,
    pub sched_days: Slot<ModelRc<bool>>,
    pub sched_down: Slot<SharedString>,
    pub sched_down_unit: Slot<i32>,
    pub sched_up: Slot<SharedString>,
    pub sched_up_unit: Slot<i32>,
    pub sched_active: Slot<bool>,
    pub per_torrent: Slot<SharedString>,
    pub total: Slot<SharedString>,
    pub active: Slot<SharedString>,
    pub folder: Slot<SharedString>,
    pub separate: Slot<bool>,
    pub separate_note: Slot<SharedString>,
    pub start_now: Slot<bool>,
    pub preallocate: Slot<bool>,
    pub check_both: Slot<bool>,
    pub port: Slot<SharedString>,
    pub port_state: Slot<i32>,
    pub port_label: Slot<SharedString>,
    pub port_note: Slot<SharedString>,
    pub upnp: Slot<bool>,
    pub discovery: Slot<bool>,
    pub encryption: Slot<i32>,
    pub network_note: Slot<SharedString>,
    pub seed_ratio: Slot<SharedString>,
    pub seed_days: Slot<SharedString>,
    pub seed_then: Slot<i32>,
    pub open_at_login: Slot<bool>,
    pub close_to_tray: Slot<bool>,
    pub tray_note: Slot<SharedString>,
    pub handler_is_membrane: Slot<bool>,
    pub handler_note: Slot<SharedString>,
    pub notify_finished: Slot<bool>,
    pub theme: Slot<i32>,
    pub interface_size: Slot<i32>,
    pub remote_mode: Slot<i32>,
    pub web_address: Slot<SharedString>,
    pub web_port: Slot<SharedString>,
    pub web_password: Slot<SharedString>,
    pub web_has_password: Slot<bool>,
    pub local_only: Slot<bool>,
    pub web_state: Slot<i32>,
    pub web_state_label: Slot<SharedString>,
    pub web_note: Slot<SharedString>,
    pub computer_name: Slot<SharedString>,
    pub system_name: Slot<SharedString>,
    pub allow_control: Slot<bool>,
    pub link_port: Slot<SharedString>,
    pub link_address: Slot<SharedString>,
    pub link_state: Slot<i32>,
    pub link_state_label: Slot<SharedString>,
    pub link_note: Slot<SharedString>,
    pub pairing_code: Slot<SharedString>,
    pub pairing_note: Slot<SharedString>,
    pub controllers: Slot<ModelRc<ControllerRow>>,
    pub remotes: Slot<ModelRc<ControllerRow>>,
    pub pair_address: Slot<SharedString>,
    pub pair_code: Slot<SharedString>,
    pub pair_note: Slot<SharedString>,
    pub pair_busy: Slot<bool>,
    pub licenses: Slot<ModelRc<LicenseLine>>,
    pub cap_pace: Slot<f32>,
    pub cap_resets: Slot<SharedString>,
    pub cap_pace_label: Slot<SharedString>,
    pub favorites: Slot<ModelRc<FavFolder>>,
    pub has_kofi: Slot<bool>,
    pub needs_restart: Slot<bool>,
    pub sched_until: Slot<SharedString>,
    pub version: Slot<SharedString>,
    pub settings_file: Slot<SharedString>,
    pub state_folder: Slot<SharedString>,
    pub licenses_file: Slot<SharedString>,
}

impl SettingsDataProps {
    pub fn collect(&self, out: &mut PropSet) {
        self.page.collect("SettingsData.page", out);
        self.search.collect("SettingsData.search", out);
        self.hits.collect("SettingsData.hits", out);
        self.cap_on.collect("SettingsData.cap-on", out);
        self.cap_value.collect("SettingsData.cap-value", out);
        self.cap_unit.collect("SettingsData.cap-unit", out);
        self.cap_action.collect("SettingsData.cap-action", out);
        self.cap_count_up.collect("SettingsData.cap-count-up", out);
        self.cap_used.collect("SettingsData.cap-used", out);
        self.cap_of.collect("SettingsData.cap-of", out);
        self.cap_first.collect("SettingsData.cap-first", out);
        self.cap_last.collect("SettingsData.cap-last", out);
        self.cap_line.collect("SettingsData.cap-line", out);
        self.cap_down_share
            .collect("SettingsData.cap-down-share", out);
        self.cap_up_share.collect("SettingsData.cap-up-share", out);
        self.cap_down_label
            .collect("SettingsData.cap-down-label", out);
        self.cap_up_label.collect("SettingsData.cap-up-label", out);
        self.cap_state.collect("SettingsData.cap-state", out);
        self.days.collect("SettingsData.days", out);
        self.down_on.collect("SettingsData.down-on", out);
        self.down_value.collect("SettingsData.down-value", out);
        self.down_unit.collect("SettingsData.down-unit", out);
        self.down_pos.collect("SettingsData.down-pos", out);
        self.down_now.collect("SettingsData.down-now", out);
        self.up_on.collect("SettingsData.up-on", out);
        self.up_value.collect("SettingsData.up-value", out);
        self.up_unit.collect("SettingsData.up-unit", out);
        self.up_pos.collect("SettingsData.up-pos", out);
        self.up_now.collect("SettingsData.up-now", out);
        self.limits_note.collect("SettingsData.limits-note", out);
        self.sched_on.collect("SettingsData.sched-on", out);
        self.sched_from.collect("SettingsData.sched-from", out);
        self.sched_to.collect("SettingsData.sched-to", out);
        self.sched_days.collect("SettingsData.sched-days", out);
        self.sched_down.collect("SettingsData.sched-down", out);
        self.sched_down_unit
            .collect("SettingsData.sched-down-unit", out);
        self.sched_up.collect("SettingsData.sched-up", out);
        self.sched_up_unit
            .collect("SettingsData.sched-up-unit", out);
        self.sched_active.collect("SettingsData.sched-active", out);
        self.per_torrent.collect("SettingsData.per-torrent", out);
        self.total.collect("SettingsData.total", out);
        self.active.collect("SettingsData.active", out);
        self.folder.collect("SettingsData.folder", out);
        self.separate.collect("SettingsData.separate", out);
        self.separate_note
            .collect("SettingsData.separate-note", out);
        self.start_now.collect("SettingsData.start-now", out);
        self.preallocate.collect("SettingsData.preallocate", out);
        self.check_both.collect("SettingsData.check-both", out);
        self.port.collect("SettingsData.port", out);
        self.port_state.collect("SettingsData.port-state", out);
        self.port_label.collect("SettingsData.port-label", out);
        self.port_note.collect("SettingsData.port-note", out);
        self.upnp.collect("SettingsData.upnp", out);
        self.discovery.collect("SettingsData.discovery", out);
        self.encryption.collect("SettingsData.encryption", out);
        self.network_note.collect("SettingsData.network-note", out);
        self.seed_ratio.collect("SettingsData.seed-ratio", out);
        self.seed_days.collect("SettingsData.seed-days", out);
        self.seed_then.collect("SettingsData.seed-then", out);
        self.open_at_login
            .collect("SettingsData.open-at-login", out);
        self.close_to_tray
            .collect("SettingsData.close-to-tray", out);
        self.tray_note.collect("SettingsData.tray-note", out);
        self.handler_is_membrane
            .collect("SettingsData.handler-is-membrane", out);
        self.handler_note.collect("SettingsData.handler-note", out);
        self.notify_finished
            .collect("SettingsData.notify-finished", out);
        self.theme.collect("SettingsData.theme", out);
        self.interface_size
            .collect("SettingsData.interface-size", out);
        self.remote_mode.collect("SettingsData.remote-mode", out);
        self.web_address.collect("SettingsData.web-address", out);
        self.web_port.collect("SettingsData.web-port", out);
        self.web_password.collect("SettingsData.web-password", out);
        self.web_has_password
            .collect("SettingsData.web-has-password", out);
        self.local_only.collect("SettingsData.local-only", out);
        self.web_state.collect("SettingsData.web-state", out);
        self.web_state_label
            .collect("SettingsData.web-state-label", out);
        self.web_note.collect("SettingsData.web-note", out);
        self.computer_name
            .collect("SettingsData.computer-name", out);
        self.system_name.collect("SettingsData.system-name", out);
        self.allow_control
            .collect("SettingsData.allow-control", out);
        self.link_port.collect("SettingsData.link-port", out);
        self.link_address.collect("SettingsData.link-address", out);
        self.link_state.collect("SettingsData.link-state", out);
        self.link_state_label
            .collect("SettingsData.link-state-label", out);
        self.link_note.collect("SettingsData.link-note", out);
        self.pairing_code.collect("SettingsData.pairing-code", out);
        self.pairing_note.collect("SettingsData.pairing-note", out);
        self.controllers.collect("SettingsData.controllers", out);
        self.remotes.collect("SettingsData.remotes", out);
        self.pair_address.collect("SettingsData.pair-address", out);
        self.pair_code.collect("SettingsData.pair-code", out);
        self.pair_note.collect("SettingsData.pair-note", out);
        self.pair_busy.collect("SettingsData.pair-busy", out);
        self.licenses.collect("SettingsData.licenses", out);
        self.cap_pace.collect("SettingsData.cap-pace", out);
        self.cap_resets.collect("SettingsData.cap-resets", out);
        self.cap_pace_label
            .collect("SettingsData.cap-pace-label", out);
        self.favorites.collect("SettingsData.favorites", out);
        self.has_kofi.collect("SettingsData.has-kofi", out);
        self.needs_restart
            .collect("SettingsData.needs-restart", out);
        self.sched_until.collect("SettingsData.sched-until", out);
        self.version.collect("SettingsData.version", out);
        self.settings_file
            .collect("SettingsData.settings-file", out);
        self.state_folder.collect("SettingsData.state-folder", out);
        self.licenses_file
            .collect("SettingsData.licenses-file", out);
    }
    /// The window changed a two-way property (a text field, a toggle).
    pub fn apply(&self, key: &str, value: serde_json::Value) -> bool {
        match key {
            "SettingsData.page" => self.page.apply(value),
            "SettingsData.search" => self.search.apply(value),
            "SettingsData.hits" => self.hits.apply(value),
            "SettingsData.cap-on" => self.cap_on.apply(value),
            "SettingsData.cap-value" => self.cap_value.apply(value),
            "SettingsData.cap-unit" => self.cap_unit.apply(value),
            "SettingsData.cap-action" => self.cap_action.apply(value),
            "SettingsData.cap-count-up" => self.cap_count_up.apply(value),
            "SettingsData.cap-used" => self.cap_used.apply(value),
            "SettingsData.cap-of" => self.cap_of.apply(value),
            "SettingsData.cap-first" => self.cap_first.apply(value),
            "SettingsData.cap-last" => self.cap_last.apply(value),
            "SettingsData.cap-line" => self.cap_line.apply(value),
            "SettingsData.cap-down-share" => self.cap_down_share.apply(value),
            "SettingsData.cap-up-share" => self.cap_up_share.apply(value),
            "SettingsData.cap-down-label" => self.cap_down_label.apply(value),
            "SettingsData.cap-up-label" => self.cap_up_label.apply(value),
            "SettingsData.cap-state" => self.cap_state.apply(value),
            "SettingsData.days" => self.days.apply(value),
            "SettingsData.down-on" => self.down_on.apply(value),
            "SettingsData.down-value" => self.down_value.apply(value),
            "SettingsData.down-unit" => self.down_unit.apply(value),
            "SettingsData.down-pos" => self.down_pos.apply(value),
            "SettingsData.down-now" => self.down_now.apply(value),
            "SettingsData.up-on" => self.up_on.apply(value),
            "SettingsData.up-value" => self.up_value.apply(value),
            "SettingsData.up-unit" => self.up_unit.apply(value),
            "SettingsData.up-pos" => self.up_pos.apply(value),
            "SettingsData.up-now" => self.up_now.apply(value),
            "SettingsData.limits-note" => self.limits_note.apply(value),
            "SettingsData.sched-on" => self.sched_on.apply(value),
            "SettingsData.sched-from" => self.sched_from.apply(value),
            "SettingsData.sched-to" => self.sched_to.apply(value),
            "SettingsData.sched-days" => self.sched_days.apply(value),
            "SettingsData.sched-down" => self.sched_down.apply(value),
            "SettingsData.sched-down-unit" => self.sched_down_unit.apply(value),
            "SettingsData.sched-up" => self.sched_up.apply(value),
            "SettingsData.sched-up-unit" => self.sched_up_unit.apply(value),
            "SettingsData.sched-active" => self.sched_active.apply(value),
            "SettingsData.per-torrent" => self.per_torrent.apply(value),
            "SettingsData.total" => self.total.apply(value),
            "SettingsData.active" => self.active.apply(value),
            "SettingsData.folder" => self.folder.apply(value),
            "SettingsData.separate" => self.separate.apply(value),
            "SettingsData.separate-note" => self.separate_note.apply(value),
            "SettingsData.start-now" => self.start_now.apply(value),
            "SettingsData.preallocate" => self.preallocate.apply(value),
            "SettingsData.check-both" => self.check_both.apply(value),
            "SettingsData.port" => self.port.apply(value),
            "SettingsData.port-state" => self.port_state.apply(value),
            "SettingsData.port-label" => self.port_label.apply(value),
            "SettingsData.port-note" => self.port_note.apply(value),
            "SettingsData.upnp" => self.upnp.apply(value),
            "SettingsData.discovery" => self.discovery.apply(value),
            "SettingsData.encryption" => self.encryption.apply(value),
            "SettingsData.network-note" => self.network_note.apply(value),
            "SettingsData.seed-ratio" => self.seed_ratio.apply(value),
            "SettingsData.seed-days" => self.seed_days.apply(value),
            "SettingsData.seed-then" => self.seed_then.apply(value),
            "SettingsData.open-at-login" => self.open_at_login.apply(value),
            "SettingsData.close-to-tray" => self.close_to_tray.apply(value),
            "SettingsData.tray-note" => self.tray_note.apply(value),
            "SettingsData.handler-is-membrane" => self.handler_is_membrane.apply(value),
            "SettingsData.handler-note" => self.handler_note.apply(value),
            "SettingsData.notify-finished" => self.notify_finished.apply(value),
            "SettingsData.theme" => self.theme.apply(value),
            "SettingsData.interface-size" => self.interface_size.apply(value),
            "SettingsData.remote-mode" => self.remote_mode.apply(value),
            "SettingsData.web-address" => self.web_address.apply(value),
            "SettingsData.web-port" => self.web_port.apply(value),
            "SettingsData.web-password" => self.web_password.apply(value),
            "SettingsData.web-has-password" => self.web_has_password.apply(value),
            "SettingsData.local-only" => self.local_only.apply(value),
            "SettingsData.web-state" => self.web_state.apply(value),
            "SettingsData.web-state-label" => self.web_state_label.apply(value),
            "SettingsData.web-note" => self.web_note.apply(value),
            "SettingsData.computer-name" => self.computer_name.apply(value),
            "SettingsData.system-name" => self.system_name.apply(value),
            "SettingsData.allow-control" => self.allow_control.apply(value),
            "SettingsData.link-port" => self.link_port.apply(value),
            "SettingsData.link-address" => self.link_address.apply(value),
            "SettingsData.link-state" => self.link_state.apply(value),
            "SettingsData.link-state-label" => self.link_state_label.apply(value),
            "SettingsData.link-note" => self.link_note.apply(value),
            "SettingsData.pairing-code" => self.pairing_code.apply(value),
            "SettingsData.pairing-note" => self.pairing_note.apply(value),
            "SettingsData.controllers" => self.controllers.apply(value),
            "SettingsData.remotes" => self.remotes.apply(value),
            "SettingsData.pair-address" => self.pair_address.apply(value),
            "SettingsData.pair-code" => self.pair_code.apply(value),
            "SettingsData.pair-note" => self.pair_note.apply(value),
            "SettingsData.pair-busy" => self.pair_busy.apply(value),
            "SettingsData.licenses" => self.licenses.apply(value),
            "SettingsData.cap-pace" => self.cap_pace.apply(value),
            "SettingsData.cap-resets" => self.cap_resets.apply(value),
            "SettingsData.cap-pace-label" => self.cap_pace_label.apply(value),
            "SettingsData.favorites" => self.favorites.apply(value),
            "SettingsData.has-kofi" => self.has_kofi.apply(value),
            "SettingsData.needs-restart" => self.needs_restart.apply(value),
            "SettingsData.sched-until" => self.sched_until.apply(value),
            "SettingsData.version" => self.version.apply(value),
            "SettingsData.settings-file" => self.settings_file.apply(value),
            "SettingsData.state-folder" => self.state_folder.apply(value),
            "SettingsData.licenses-file" => self.licenses_file.apply(value),
            _ => false,
        }
    }
}

#[derive(Default)]
pub struct StatsDataProps {
    pub month_title: Slot<SharedString>,
    pub can_prev: Slot<bool>,
    pub can_next: Slot<bool>,
    pub current: Slot<bool>,
    pub down: Slot<SharedString>,
    pub down_sub: Slot<SharedString>,
    pub up: Slot<SharedString>,
    pub up_sub: Slot<SharedString>,
    pub ratio: Slot<SharedString>,
    pub busiest: Slot<SharedString>,
    pub busiest_sub: Slot<SharedString>,
    pub days: Slot<ModelRc<StatBar>>,
    pub day_ticks: Slot<ModelRc<SharedString>>,
    pub cap_line: Slot<SharedString>,
    pub cap_on: Slot<bool>,
    pub total: Slot<SharedString>,
    pub total_note: Slot<SharedString>,
    pub cap_down: Slot<f32>,
    pub cap_up: Slot<f32>,
    pub cap_pace: Slot<f32>,
    pub cap_counts_up: Slot<bool>,
    pub pace: Slot<SharedString>,
    pub cap_note: Slot<SharedString>,
    pub range: Slot<i32>,
    pub months: Slot<ModelRc<StatBar>>,
    pub month_ticks: Slot<ModelRc<SharedString>>,
    pub month_cap: Slot<f32>,
    pub month_cap_label: Slot<SharedString>,
    pub not_counted: Slot<i32>,
    pub has_past: Slot<bool>,
    pub past_note: Slot<SharedString>,
    pub since_note: Slot<SharedString>,
    pub all_down: Slot<SharedString>,
    pub all_up: Slot<SharedString>,
    pub all_ratio: Slot<SharedString>,
    pub all_added: Slot<SharedString>,
    pub all_finished: Slot<SharedString>,
    pub all_since: Slot<SharedString>,
    pub top_by: Slot<i32>,
    pub top: Slot<ModelRc<TopRow>>,
}

impl StatsDataProps {
    pub fn collect(&self, out: &mut PropSet) {
        self.month_title.collect("StatsData.month-title", out);
        self.can_prev.collect("StatsData.can-prev", out);
        self.can_next.collect("StatsData.can-next", out);
        self.current.collect("StatsData.current", out);
        self.down.collect("StatsData.down", out);
        self.down_sub.collect("StatsData.down-sub", out);
        self.up.collect("StatsData.up", out);
        self.up_sub.collect("StatsData.up-sub", out);
        self.ratio.collect("StatsData.ratio", out);
        self.busiest.collect("StatsData.busiest", out);
        self.busiest_sub.collect("StatsData.busiest-sub", out);
        self.days.collect("StatsData.days", out);
        self.day_ticks.collect("StatsData.day-ticks", out);
        self.cap_line.collect("StatsData.cap-line", out);
        self.cap_on.collect("StatsData.cap-on", out);
        self.total.collect("StatsData.total", out);
        self.total_note.collect("StatsData.total-note", out);
        self.cap_down.collect("StatsData.cap-down", out);
        self.cap_up.collect("StatsData.cap-up", out);
        self.cap_pace.collect("StatsData.cap-pace", out);
        self.cap_counts_up.collect("StatsData.cap-counts-up", out);
        self.pace.collect("StatsData.pace", out);
        self.cap_note.collect("StatsData.cap-note", out);
        self.range.collect("StatsData.range", out);
        self.months.collect("StatsData.months", out);
        self.month_ticks.collect("StatsData.month-ticks", out);
        self.month_cap.collect("StatsData.month-cap", out);
        self.month_cap_label
            .collect("StatsData.month-cap-label", out);
        self.not_counted.collect("StatsData.not-counted", out);
        self.has_past.collect("StatsData.has-past", out);
        self.past_note.collect("StatsData.past-note", out);
        self.since_note.collect("StatsData.since-note", out);
        self.all_down.collect("StatsData.all-down", out);
        self.all_up.collect("StatsData.all-up", out);
        self.all_ratio.collect("StatsData.all-ratio", out);
        self.all_added.collect("StatsData.all-added", out);
        self.all_finished.collect("StatsData.all-finished", out);
        self.all_since.collect("StatsData.all-since", out);
        self.top_by.collect("StatsData.top-by", out);
        self.top.collect("StatsData.top", out);
    }
    /// The window changed a two-way property (a text field, a toggle).
    pub fn apply(&self, key: &str, value: serde_json::Value) -> bool {
        match key {
            "StatsData.month-title" => self.month_title.apply(value),
            "StatsData.can-prev" => self.can_prev.apply(value),
            "StatsData.can-next" => self.can_next.apply(value),
            "StatsData.current" => self.current.apply(value),
            "StatsData.down" => self.down.apply(value),
            "StatsData.down-sub" => self.down_sub.apply(value),
            "StatsData.up" => self.up.apply(value),
            "StatsData.up-sub" => self.up_sub.apply(value),
            "StatsData.ratio" => self.ratio.apply(value),
            "StatsData.busiest" => self.busiest.apply(value),
            "StatsData.busiest-sub" => self.busiest_sub.apply(value),
            "StatsData.days" => self.days.apply(value),
            "StatsData.day-ticks" => self.day_ticks.apply(value),
            "StatsData.cap-line" => self.cap_line.apply(value),
            "StatsData.cap-on" => self.cap_on.apply(value),
            "StatsData.total" => self.total.apply(value),
            "StatsData.total-note" => self.total_note.apply(value),
            "StatsData.cap-down" => self.cap_down.apply(value),
            "StatsData.cap-up" => self.cap_up.apply(value),
            "StatsData.cap-pace" => self.cap_pace.apply(value),
            "StatsData.cap-counts-up" => self.cap_counts_up.apply(value),
            "StatsData.pace" => self.pace.apply(value),
            "StatsData.cap-note" => self.cap_note.apply(value),
            "StatsData.range" => self.range.apply(value),
            "StatsData.months" => self.months.apply(value),
            "StatsData.month-ticks" => self.month_ticks.apply(value),
            "StatsData.month-cap" => self.month_cap.apply(value),
            "StatsData.month-cap-label" => self.month_cap_label.apply(value),
            "StatsData.not-counted" => self.not_counted.apply(value),
            "StatsData.has-past" => self.has_past.apply(value),
            "StatsData.past-note" => self.past_note.apply(value),
            "StatsData.since-note" => self.since_note.apply(value),
            "StatsData.all-down" => self.all_down.apply(value),
            "StatsData.all-up" => self.all_up.apply(value),
            "StatsData.all-ratio" => self.all_ratio.apply(value),
            "StatsData.all-added" => self.all_added.apply(value),
            "StatsData.all-finished" => self.all_finished.apply(value),
            "StatsData.all-since" => self.all_since.apply(value),
            "StatsData.top-by" => self.top_by.apply(value),
            "StatsData.top" => self.top.apply(value),
            _ => false,
        }
    }
}

#[derive(Default)]
pub struct TokensProps {
    pub logo: Slot<Image>,
    pub mark: Slot<Image>,
    pub mark_large: Slot<Image>,
    pub mark_white: Slot<Image>,
    pub mark_large_white: Slot<Image>,
    pub theme: Slot<i32>,
    pub down: Slot<Color>,
    pub up: Slot<Color>,
    pub rare_ink: Slot<Color>,
}

impl TokensProps {
    pub fn collect(&self, out: &mut PropSet) {
        self.logo.collect("Tokens.logo", out);
        self.mark.collect("Tokens.mark", out);
        self.mark_large.collect("Tokens.mark-large", out);
        self.mark_white.collect("Tokens.mark-white", out);
        self.mark_large_white
            .collect("Tokens.mark-large-white", out);
        self.theme.collect("Tokens.theme", out);
        self.down.collect("Tokens.down", out);
        self.up.collect("Tokens.up", out);
        self.rare_ink.collect("Tokens.rare-ink", out);
    }
    /// The window changed a two-way property (a text field, a toggle).
    pub fn apply(&self, key: &str, value: serde_json::Value) -> bool {
        match key {
            "Tokens.logo" => self.logo.apply(value),
            "Tokens.mark" => self.mark.apply(value),
            "Tokens.mark-large" => self.mark_large.apply(value),
            "Tokens.mark-white" => self.mark_white.apply(value),
            "Tokens.mark-large-white" => self.mark_large_white.apply(value),
            "Tokens.theme" => self.theme.apply(value),
            "Tokens.down" => self.down.apply(value),
            "Tokens.up" => self.up.apply(value),
            "Tokens.rare-ink" => self.rare_ink.apply(value),
            _ => false,
        }
    }
}

#[derive(Default)]
pub struct UpdateDataProps {
    pub phase: Slot<i32>,
    pub kind: Slot<i32>,
    pub version: Slot<SharedString>,
    pub progress: Slot<f32>,
    pub checking: Slot<bool>,
    pub card_hidden: Slot<bool>,
    pub card_title: Slot<SharedString>,
    pub card_text: Slot<SharedString>,
    pub card_button: Slot<SharedString>,
    pub dialog_open: Slot<bool>,
    pub dialog_sub: Slot<SharedString>,
    pub notes: Slot<ModelRc<SharedString>>,
    pub size_text: Slot<SharedString>,
    pub trust_text: Slot<SharedString>,
    pub how_text: Slot<SharedString>,
    pub later_text: Slot<SharedString>,
    pub go_text: Slot<SharedString>,
    pub steps: Slot<ModelRc<SharedString>>,
    pub step: Slot<i32>,
    pub status_title: Slot<SharedString>,
    pub status_text: Slot<SharedString>,
    pub check_on: Slot<bool>,
    pub when: Slot<i32>,
    pub apt_source: Slot<i32>,
    pub apt_busy: Slot<bool>,
}

impl UpdateDataProps {
    pub fn collect(&self, out: &mut PropSet) {
        self.phase.collect("UpdateData.phase", out);
        self.kind.collect("UpdateData.kind", out);
        self.version.collect("UpdateData.version", out);
        self.progress.collect("UpdateData.progress", out);
        self.checking.collect("UpdateData.checking", out);
        self.card_hidden.collect("UpdateData.card-hidden", out);
        self.card_title.collect("UpdateData.card-title", out);
        self.card_text.collect("UpdateData.card-text", out);
        self.card_button.collect("UpdateData.card-button", out);
        self.dialog_open.collect("UpdateData.dialog-open", out);
        self.dialog_sub.collect("UpdateData.dialog-sub", out);
        self.notes.collect("UpdateData.notes", out);
        self.size_text.collect("UpdateData.size-text", out);
        self.trust_text.collect("UpdateData.trust-text", out);
        self.how_text.collect("UpdateData.how-text", out);
        self.later_text.collect("UpdateData.later-text", out);
        self.go_text.collect("UpdateData.go-text", out);
        self.steps.collect("UpdateData.steps", out);
        self.step.collect("UpdateData.step", out);
        self.status_title.collect("UpdateData.status-title", out);
        self.status_text.collect("UpdateData.status-text", out);
        self.check_on.collect("UpdateData.check-on", out);
        self.when.collect("UpdateData.when", out);
        self.apt_source.collect("UpdateData.apt-source", out);
        self.apt_busy.collect("UpdateData.apt-busy", out);
    }
    /// The window changed a two-way property (a text field, a toggle).
    pub fn apply(&self, key: &str, value: serde_json::Value) -> bool {
        match key {
            "UpdateData.phase" => self.phase.apply(value),
            "UpdateData.kind" => self.kind.apply(value),
            "UpdateData.version" => self.version.apply(value),
            "UpdateData.progress" => self.progress.apply(value),
            "UpdateData.checking" => self.checking.apply(value),
            "UpdateData.card-hidden" => self.card_hidden.apply(value),
            "UpdateData.card-title" => self.card_title.apply(value),
            "UpdateData.card-text" => self.card_text.apply(value),
            "UpdateData.card-button" => self.card_button.apply(value),
            "UpdateData.dialog-open" => self.dialog_open.apply(value),
            "UpdateData.dialog-sub" => self.dialog_sub.apply(value),
            "UpdateData.notes" => self.notes.apply(value),
            "UpdateData.size-text" => self.size_text.apply(value),
            "UpdateData.trust-text" => self.trust_text.apply(value),
            "UpdateData.how-text" => self.how_text.apply(value),
            "UpdateData.later-text" => self.later_text.apply(value),
            "UpdateData.go-text" => self.go_text.apply(value),
            "UpdateData.steps" => self.steps.apply(value),
            "UpdateData.step" => self.step.apply(value),
            "UpdateData.status-title" => self.status_title.apply(value),
            "UpdateData.status-text" => self.status_text.apply(value),
            "UpdateData.check-on" => self.check_on.apply(value),
            "UpdateData.when" => self.when.apply(value),
            "UpdateData.apt-source" => self.apt_source.apply(value),
            "UpdateData.apt-busy" => self.apt_busy.apply(value),
            _ => false,
        }
    }
}

#[derive(Default)]
pub struct WelcomeDataProps {
    pub open: Slot<bool>,
    pub folder: Slot<SharedString>,
    pub found: Slot<bool>,
    pub client: Slot<i32>,
    pub found_title: Slot<SharedString>,
    pub found_hint: Slot<SharedString>,
    pub bring: Slot<i32>,
    pub handler_on: Slot<bool>,
    pub handler_hint: Slot<SharedString>,
    pub down: Slot<SharedString>,
    pub up: Slot<SharedString>,
    pub scale_hint: Slot<SharedString>,
    pub size_at_start: Slot<i32>,
    pub skip_note: Slot<SharedString>,
}

impl WelcomeDataProps {
    pub fn collect(&self, out: &mut PropSet) {
        self.open.collect("WelcomeData.open", out);
        self.folder.collect("WelcomeData.folder", out);
        self.found.collect("WelcomeData.found", out);
        self.client.collect("WelcomeData.client", out);
        self.found_title.collect("WelcomeData.found-title", out);
        self.found_hint.collect("WelcomeData.found-hint", out);
        self.bring.collect("WelcomeData.bring", out);
        self.handler_on.collect("WelcomeData.handler-on", out);
        self.handler_hint.collect("WelcomeData.handler-hint", out);
        self.down.collect("WelcomeData.down", out);
        self.up.collect("WelcomeData.up", out);
        self.scale_hint.collect("WelcomeData.scale-hint", out);
        self.size_at_start.collect("WelcomeData.size-at-start", out);
        self.skip_note.collect("WelcomeData.skip-note", out);
    }
    /// The window changed a two-way property (a text field, a toggle).
    pub fn apply(&self, key: &str, value: serde_json::Value) -> bool {
        match key {
            "WelcomeData.open" => self.open.apply(value),
            "WelcomeData.folder" => self.folder.apply(value),
            "WelcomeData.found" => self.found.apply(value),
            "WelcomeData.client" => self.client.apply(value),
            "WelcomeData.found-title" => self.found_title.apply(value),
            "WelcomeData.found-hint" => self.found_hint.apply(value),
            "WelcomeData.bring" => self.bring.apply(value),
            "WelcomeData.handler-on" => self.handler_on.apply(value),
            "WelcomeData.handler-hint" => self.handler_hint.apply(value),
            "WelcomeData.down" => self.down.apply(value),
            "WelcomeData.up" => self.up.apply(value),
            "WelcomeData.scale-hint" => self.scale_hint.apply(value),
            "WelcomeData.size-at-start" => self.size_at_start.apply(value),
            "WelcomeData.skip-note" => self.skip_note.apply(value),
            _ => false,
        }
    }
}

/// Feeds (RSS / Atom): the Feeds page and Settings › Feeds (feeds_view.rs fills them). The
/// lists go over as plain JSON, shaped in feeds_view.rs.
#[derive(Default)]
pub struct FeedsDataProps {
    /// Unseen items, for the sidebar.
    pub fresh: Slot<i32>,
    /// The page's tab: 0 items, 1 rules.
    pub tab: Slot<i32>,
    /// The feed picked in the rail, by id; -1 for all.
    pub feed: Slot<i32>,
    /// Items filter: 0 all, 1 new, 2 added, 3 skipped.
    pub show: Slot<i32>,
    /// The rule picked, by id; 0 for none.
    pub rule: Slot<i32>,
    pub feeds: Slot<serde_json::Value>,
    pub items: Slot<serde_json::Value>,
    pub rules: Slot<serde_json::Value>,
    pub editor: Slot<serde_json::Value>,
    pub preview: Slot<serde_json::Value>,
    pub status: Slot<serde_json::Value>,
    pub settings: Slot<serde_json::Value>,
    pub probe: Slot<serde_json::Value>,
}

impl FeedsDataProps {
    pub fn collect(&self, out: &mut PropSet) {
        self.fresh.collect("FeedsData.fresh", out);
        self.tab.collect("FeedsData.tab", out);
        self.feed.collect("FeedsData.feed", out);
        self.show.collect("FeedsData.show", out);
        self.rule.collect("FeedsData.rule", out);
        self.feeds.collect("FeedsData.feeds", out);
        self.items.collect("FeedsData.items", out);
        self.rules.collect("FeedsData.rules", out);
        self.editor.collect("FeedsData.editor", out);
        self.preview.collect("FeedsData.preview", out);
        self.status.collect("FeedsData.status", out);
        self.settings.collect("FeedsData.settings", out);
        self.probe.collect("FeedsData.probe", out);
    }
    /// The window changed a two-way property.
    pub fn apply(&self, key: &str, value: serde_json::Value) -> bool {
        match key {
            "FeedsData.tab" => self.tab.apply(value),
            "FeedsData.feed" => self.feed.apply(value),
            "FeedsData.show" => self.show.apply(value),
            "FeedsData.rule" => self.rule.apply(value),
            _ => false,
        }
    }
}

/// Watched folders: the page and its section in Settings › General (watch_view.rs fills them).
#[derive(Default)]
pub struct WatchDataProps {
    /// Problems not looked at yet, for the sidebar.
    pub problems: Slot<i32>,
    /// The folder picked in the rail, by id; -1 for all.
    pub folder: Slot<i32>,
    /// Recent files filter: 0 all, 1 added, 2 needs a look.
    pub show: Slot<i32>,
    pub folders: Slot<serde_json::Value>,
    pub seen: Slot<serde_json::Value>,
    pub editor: Slot<serde_json::Value>,
    pub status: Slot<serde_json::Value>,
    pub summary: Slot<serde_json::Value>,
    pub settings: Slot<serde_json::Value>,
}

impl WatchDataProps {
    pub fn collect(&self, out: &mut PropSet) {
        self.problems.collect("WatchData.problems", out);
        self.folder.collect("WatchData.folder", out);
        self.show.collect("WatchData.show", out);
        self.folders.collect("WatchData.folders", out);
        self.seen.collect("WatchData.seen", out);
        self.editor.collect("WatchData.editor", out);
        self.status.collect("WatchData.status", out);
        self.summary.collect("WatchData.summary", out);
        self.settings.collect("WatchData.settings", out);
    }
    /// The window changed a two-way property.
    pub fn apply(&self, key: &str, value: serde_json::Value) -> bool {
        match key {
            "WatchData.folder" => self.folder.apply(value),
            "WatchData.show" => self.show.apply(value),
            _ => false,
        }
    }
}

/// Everything the window shows, kept on the app's side.
#[derive(Default)]
pub struct Props {
    pub root: RootProps,
    pub create_data: CreateDataProps,
    pub detail_data: DetailDataProps,
    pub feeds_data: FeedsDataProps,
    pub import_data: ImportDataProps,
    pub options_data: OptionsDataProps,
    pub settings_data: SettingsDataProps,
    pub stats_data: StatsDataProps,
    pub tokens: TokensProps,
    pub update_data: UpdateDataProps,
    pub welcome_data: WelcomeDataProps,
    pub watch_data: WatchDataProps,
    pub callbacks: Callbacks,
}

impl Props {
    pub fn collect(&self, out: &mut PropSet) {
        self.root.collect(out);
        self.create_data.collect(out);
        self.detail_data.collect(out);
        self.feeds_data.collect(out);
        self.import_data.collect(out);
        self.options_data.collect(out);
        self.settings_data.collect(out);
        self.stats_data.collect(out);
        self.tokens.collect(out);
        self.update_data.collect(out);
        self.welcome_data.collect(out);
        self.watch_data.collect(out);
    }
    pub fn apply(&self, key: &str, value: serde_json::Value) -> bool {
        self.root.apply(key, value.clone())
            || self.create_data.apply(key, value.clone())
            || self.detail_data.apply(key, value.clone())
            || self.feeds_data.apply(key, value.clone())
            || self.import_data.apply(key, value.clone())
            || self.options_data.apply(key, value.clone())
            || self.settings_data.apply(key, value.clone())
            || self.stats_data.apply(key, value.clone())
            || self.tokens.apply(key, value.clone())
            || self.update_data.apply(key, value.clone())
            || self.welcome_data.apply(key, value.clone())
            || self.watch_data.apply(key, value.clone())
    }
}

impl View {
    pub fn on_space_opened(&self, f: impl Fn(bool) + 'static) {
        self.props().callbacks.register("space-opened", move |v| {
            let (a0,): (bool,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    /// Free space's "Show all, biggest first": All torrents, sorted by size.
    pub fn on_space_show_all(&self, f: impl Fn() + 'static) {
        self.props().callbacks.register("space-show-all", move |_| {
            f();
            serde_json::to_value(()).map_err(|e| e.to_string())
        });
    }
    pub fn on_space_folder(&self, f: impl Fn(i32) + 'static) {
        self.props().callbacks.register("space-folder", move |v| {
            let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn on_space_remove(&self, f: impl Fn(i32) + 'static) {
        self.props().callbacks.register("space-remove", move |v| {
            let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn set_space_low(&self, v: bool) {
        self.props().root.space_low.set(v)
    }
    pub fn get_space_low(&self) -> bool {
        self.props().root.space_low.get()
    }
    pub fn set_space_note(&self, v: SharedString) {
        self.props().root.space_note.set(v)
    }
    pub fn get_space_note(&self) -> SharedString {
        self.props().root.space_note.get()
    }
    pub fn set_space_drives(&self, v: ModelRc<DriveRow>) {
        self.props().root.space_drives.set(v)
    }
    pub fn get_space_drives(&self) -> ModelRc<DriveRow> {
        self.props().root.space_drives.get()
    }
    pub fn set_space_big(&self, v: ModelRc<BigTorrent>) {
        self.props().root.space_big.set(v)
    }
    pub fn get_space_big(&self) -> ModelRc<BigTorrent> {
        self.props().root.space_big.get()
    }
    pub fn set_window_maximized(&self, v: bool) {
        self.props().root.window_maximized.set(v)
    }
    pub fn get_window_maximized(&self) -> bool {
        self.props().root.window_maximized.get()
    }
    pub fn set_app_icon(&self, v: Image) {
        self.props().root.app_icon.set(v)
    }
    pub fn get_app_icon(&self) -> Image {
        self.props().root.app_icon.get()
    }
    pub fn set_inspector_width(&self, v: f32) {
        self.props().root.inspector_width.set(v)
    }
    pub fn get_inspector_width(&self) -> f32 {
        self.props().root.inspector_width.get()
    }
    pub fn set_torrents(&self, v: ModelRc<TorrentItem>) {
        self.props().root.torrents.set(v)
    }
    pub fn get_torrents(&self) -> ModelRc<TorrentItem> {
        self.props().root.torrents.get()
    }
    pub fn set_side_statuses(&self, v: ModelRc<SideItem>) {
        self.props().root.side_statuses.set(v)
    }
    pub fn get_side_statuses(&self) -> ModelRc<SideItem> {
        self.props().root.side_statuses.get()
    }
    pub fn set_list_filters(&self, v: ListFilters) {
        self.props().root.list_filters.set(v)
    }
    pub fn set_side_folders(&self, v: ModelRc<SideItem>) {
        self.props().root.side_folders.set(v)
    }
    pub fn get_side_folders(&self) -> ModelRc<SideItem> {
        self.props().root.side_folders.get()
    }
    pub fn set_list_title(&self, v: SharedString) {
        self.props().root.list_title.set(v)
    }
    pub fn get_list_title(&self) -> SharedString {
        self.props().root.list_title.get()
    }
    pub fn set_torrent_count(&self, v: i32) {
        self.props().root.torrent_count.set(v)
    }
    pub fn get_torrent_count(&self) -> i32 {
        self.props().root.torrent_count.get()
    }
    pub fn set_filter(&self, v: i32) {
        self.props().root.filter.set(v)
    }
    pub fn get_filter(&self) -> i32 {
        self.props().root.filter.get()
    }
    pub fn set_search(&self, v: SharedString) {
        self.props().root.search.set(v)
    }
    pub fn get_search(&self) -> SharedString {
        self.props().root.search.get()
    }
    pub fn set_sort_column(&self, v: i32) {
        self.props().root.sort_column.set(v)
    }
    pub fn get_sort_column(&self) -> i32 {
        self.props().root.sort_column.get()
    }
    pub fn set_sort_desc(&self, v: bool) {
        self.props().root.sort_desc.set(v)
    }
    pub fn get_sort_desc(&self) -> bool {
        self.props().root.sort_desc.get()
    }
    pub fn set_can_resume(&self, v: bool) {
        self.props().root.can_resume.set(v)
    }
    pub fn get_can_resume(&self) -> bool {
        self.props().root.can_resume.get()
    }
    pub fn set_can_pause(&self, v: bool) {
        self.props().root.can_pause.set(v)
    }
    pub fn get_can_pause(&self) -> bool {
        self.props().root.can_pause.get()
    }
    pub fn set_can_remove(&self, v: bool) {
        self.props().root.can_remove.set(v)
    }
    pub fn get_can_remove(&self) -> bool {
        self.props().root.can_remove.get()
    }
    pub fn set_total_down(&self, v: SharedString) {
        self.props().root.total_down.set(v)
    }
    pub fn get_total_down(&self) -> SharedString {
        self.props().root.total_down.get()
    }
    pub fn set_total_up(&self, v: SharedString) {
        self.props().root.total_up.set(v)
    }
    pub fn get_total_up(&self) -> SharedString {
        self.props().root.total_up.get()
    }
    pub fn set_free_space(&self, v: SharedString) {
        self.props().root.free_space.set(v)
    }
    pub fn get_free_space(&self) -> SharedString {
        self.props().root.free_space.get()
    }
    pub fn set_month_used(&self, v: SharedString) {
        self.props().root.month_used.set(v)
    }
    pub fn get_month_used(&self) -> SharedString {
        self.props().root.month_used.get()
    }
    pub fn set_month_cap(&self, v: SharedString) {
        self.props().root.month_cap.set(v)
    }
    pub fn get_month_cap(&self) -> SharedString {
        self.props().root.month_cap.get()
    }
    pub fn set_notice(&self, v: SharedString) {
        self.props().root.notice.set(v)
    }
    pub fn get_notice(&self) -> SharedString {
        self.props().root.notice.get()
    }
    pub fn set_drop_hover(&self, v: bool) {
        self.props().root.drop_hover.set(v)
    }
    pub fn get_drop_hover(&self) -> bool {
        self.props().root.drop_hover.get()
    }
    pub fn set_side_computers(&self, v: ModelRc<SideComputer>) {
        self.props().root.side_computers.set(v)
    }
    pub fn get_side_computers(&self) -> ModelRc<SideComputer> {
        self.props().root.side_computers.get()
    }
    pub fn set_computer(&self, v: i32) {
        self.props().root.computer.set(v)
    }
    pub fn get_computer(&self) -> i32 {
        self.props().root.computer.get()
    }
    pub fn set_remote_name(&self, v: SharedString) {
        self.props().root.remote_name.set(v)
    }
    pub fn get_remote_name(&self) -> SharedString {
        self.props().root.remote_name.get()
    }
    pub fn set_list_note(&self, v: SharedString) {
        self.props().root.list_note.set(v)
    }
    pub fn get_list_note(&self) -> SharedString {
        self.props().root.list_note.get()
    }
    pub fn set_view(&self, v: i32) {
        self.props().root.view.set(v)
    }
    pub fn get_view(&self) -> i32 {
        self.props().root.view.get()
    }
    pub fn set_one_selected(&self, v: bool) {
        self.props().root.one_selected.set(v)
    }
    pub fn get_one_selected(&self) -> bool {
        self.props().root.one_selected.get()
    }
    pub fn set_can_recheck(&self, v: bool) {
        self.props().root.can_recheck.set(v)
    }
    pub fn get_can_recheck(&self) -> bool {
        self.props().root.can_recheck.get()
    }
    pub fn set_can_reannounce(&self, v: bool) {
        self.props().root.can_reannounce.set(v)
    }
    pub fn get_can_reannounce(&self) -> bool {
        self.props().root.can_reannounce.get()
    }
    pub fn set_options_open(&self, v: bool) {
        self.props().root.options_open.set(v)
    }
    pub fn get_options_open(&self) -> bool {
        self.props().root.options_open.get()
    }
    pub fn set_prompt_open(&self, v: bool) {
        self.props().root.prompt_open.set(v)
    }
    pub fn get_prompt_open(&self) -> bool {
        self.props().root.prompt_open.get()
    }
    pub fn set_prompt_title(&self, v: SharedString) {
        self.props().root.prompt_title.set(v)
    }
    pub fn get_prompt_title(&self) -> SharedString {
        self.props().root.prompt_title.get()
    }
    pub fn set_prompt_label(&self, v: SharedString) {
        self.props().root.prompt_label.set(v)
    }
    pub fn get_prompt_label(&self) -> SharedString {
        self.props().root.prompt_label.get()
    }
    pub fn set_prompt_text(&self, v: SharedString) {
        self.props().root.prompt_text.set(v)
    }
    pub fn get_prompt_text(&self) -> SharedString {
        self.props().root.prompt_text.get()
    }
    pub fn set_prompt_hint(&self, v: SharedString) {
        self.props().root.prompt_hint.set(v)
    }
    pub fn get_prompt_hint(&self) -> SharedString {
        self.props().root.prompt_hint.get()
    }
    pub fn set_add_open(&self, v: bool) {
        self.props().root.add_open.set(v)
    }
    pub fn get_add_open(&self) -> bool {
        self.props().root.add_open.get()
    }
    pub fn set_add_paste(&self, v: bool) {
        self.props().root.add_paste.set(v)
    }
    pub fn get_add_paste(&self) -> bool {
        self.props().root.add_paste.get()
    }
    pub fn set_add_handoff(&self, v: bool) {
        self.props().root.add_handoff.set(v)
    }
    pub fn get_add_handoff(&self) -> bool {
        self.props().root.add_handoff.get()
    }
    pub fn set_add_summary(&self, v: SharedString) {
        self.props().root.add_summary.set(v)
    }
    pub fn get_add_summary(&self) -> SharedString {
        self.props().root.add_summary.get()
    }
    pub fn set_add_source_ok(&self, v: bool) {
        self.props().root.add_source_ok.set(v)
    }
    pub fn get_add_source_ok(&self) -> bool {
        self.props().root.add_source_ok.get()
    }
    pub fn set_add_disk_size(&self, v: SharedString) {
        self.props().root.add_disk_size.set(v)
    }
    pub fn get_add_disk_size(&self) -> SharedString {
        self.props().root.add_disk_size.get()
    }
    pub fn set_add_disk_used(&self, v: f32) {
        self.props().root.add_disk_used.set(v)
    }
    pub fn get_add_disk_used(&self) -> f32 {
        self.props().root.add_disk_used.get()
    }
    pub fn set_add_disk_selected(&self, v: f32) {
        self.props().root.add_disk_selected.set(v)
    }
    pub fn get_add_disk_selected(&self) -> f32 {
        self.props().root.add_disk_selected.get()
    }
    pub fn set_add_files_picked(&self, v: SharedString) {
        self.props().root.add_files_picked.set(v)
    }
    pub fn get_add_files_picked(&self) -> SharedString {
        self.props().root.add_files_picked.get()
    }
    pub fn set_add_source(&self, v: SharedString) {
        self.props().root.add_source.set(v)
    }
    pub fn get_add_source(&self) -> SharedString {
        self.props().root.add_source.get()
    }
    pub fn set_add_save_dir(&self, v: SharedString) {
        self.props().root.add_save_dir.set(v)
    }
    pub fn get_add_save_dir(&self) -> SharedString {
        self.props().root.add_save_dir.get()
    }
    pub fn set_add_start_now(&self, v: bool) {
        self.props().root.add_start_now.set(v)
    }
    pub fn get_add_start_now(&self) -> bool {
        self.props().root.add_start_now.get()
    }
    pub fn set_add_in_order(&self, v: bool) {
        self.props().root.add_in_order.set(v)
    }
    pub fn get_add_in_order(&self) -> bool {
        self.props().root.add_in_order.get()
    }
    pub fn set_add_hint(&self, v: SharedString) {
        self.props().root.add_hint.set(v)
    }
    pub fn get_add_hint(&self) -> SharedString {
        self.props().root.add_hint.get()
    }
    pub fn set_add_hint_is_error(&self, v: bool) {
        self.props().root.add_hint_is_error.set(v)
    }
    pub fn get_add_hint_is_error(&self) -> bool {
        self.props().root.add_hint_is_error.get()
    }
    pub fn set_add_selected_size(&self, v: SharedString) {
        self.props().root.add_selected_size.set(v)
    }
    pub fn get_add_selected_size(&self) -> SharedString {
        self.props().root.add_selected_size.get()
    }
    pub fn set_add_free_space(&self, v: SharedString) {
        self.props().root.add_free_space.set(v)
    }
    pub fn get_add_free_space(&self) -> SharedString {
        self.props().root.add_free_space.get()
    }
    pub fn set_add_files(&self, v: ModelRc<FileRow>) {
        self.props().root.add_files.set(v)
    }
    pub fn get_add_files(&self) -> ModelRc<FileRow> {
        self.props().root.add_files.get()
    }
    pub fn set_add_file_query(&self, v: SharedString) {
        self.props().root.add_file_query.set(v)
    }
    pub fn get_add_file_query(&self) -> SharedString {
        self.props().root.add_file_query.get()
    }
    pub fn set_add_file_matches(&self, v: SharedString) {
        self.props().root.add_file_matches.set(v)
    }
    pub fn get_add_file_matches(&self) -> SharedString {
        self.props().root.add_file_matches.get()
    }
    pub fn set_add_favorites(&self, v: ModelRc<SaveFolder>) {
        self.props().root.add_favorites.set(v)
    }
    pub fn get_add_favorites(&self) -> ModelRc<SaveFolder> {
        self.props().root.add_favorites.get()
    }
    pub fn set_add_save_dir_starred(&self, v: bool) {
        self.props().root.add_save_dir_starred.set(v)
    }
    pub fn get_add_save_dir_starred(&self) -> bool {
        self.props().root.add_save_dir_starred.get()
    }
    pub fn set_add_confirm_label(&self, v: SharedString) {
        self.props().root.add_confirm_label.set(v)
    }
    pub fn get_add_confirm_label(&self) -> SharedString {
        self.props().root.add_confirm_label.get()
    }
    pub fn set_add_can_confirm(&self, v: bool) {
        self.props().root.add_can_confirm.set(v)
    }
    pub fn get_add_can_confirm(&self) -> bool {
        self.props().root.add_can_confirm.get()
    }
    pub fn set_add_name(&self, v: SharedString) {
        self.props().root.add_name.set(v)
    }
    pub fn get_add_name(&self) -> SharedString {
        self.props().root.add_name.get()
    }
    pub fn set_add_version(&self, v: SharedString) {
        self.props().root.add_version.set(v)
    }
    pub fn set_add_waiting(&self, v: bool) {
        self.props().root.add_waiting.set(v)
    }
    pub fn get_add_waiting(&self) -> bool {
        self.props().root.add_waiting.get()
    }
    pub fn set_add_dupe(&self, v: bool) {
        self.props().root.add_dupe.set(v)
    }
    pub fn get_add_dupe(&self) -> bool {
        self.props().root.add_dupe.get()
    }
    pub fn set_add_dupe_note(&self, v: SharedString) {
        self.props().root.add_dupe_note.set(v)
    }
    pub fn get_add_dupe_note(&self) -> SharedString {
        self.props().root.add_dupe_note.get()
    }
    pub fn set_add_new_trackers(&self, v: i32) {
        self.props().root.add_new_trackers.set(v)
    }
    pub fn get_add_new_trackers(&self) -> i32 {
        self.props().root.add_new_trackers.get()
    }
    pub fn set_add_web_seeds(&self, v: ModelRc<SharedString>) {
        self.props().root.add_web_seeds.set(v)
    }
    pub fn get_add_web_seeds(&self) -> ModelRc<SharedString> {
        self.props().root.add_web_seeds.get()
    }
    pub fn set_add_reuse_count(&self, v: i32) {
        self.props().root.add_reuse_count.set(v)
    }
    pub fn set_add_reuse_size(&self, v: SharedString) {
        self.props().root.add_reuse_size.set(v)
    }
    pub fn set_add_reuse_from(&self, v: SharedString) {
        self.props().root.add_reuse_from.set(v)
    }
    pub fn set_add_reuse_on(&self, v: bool) {
        self.props().root.add_reuse_on.set(v)
    }
    pub fn get_add_reuse_on(&self) -> bool {
        self.props().root.add_reuse_on.get()
    }
    pub fn set_add_tracker_count(&self, v: i32) {
        self.props().root.add_tracker_count.set(v)
    }
    pub fn get_add_tracker_count(&self) -> i32 {
        self.props().root.add_tracker_count.get()
    }
    pub fn set_add_new_web_seeds(&self, v: i32) {
        self.props().root.add_new_web_seeds.set(v)
    }
    pub fn get_add_new_web_seeds(&self) -> i32 {
        self.props().root.add_new_web_seeds.get()
    }
    pub fn set_add_seed_ratio(&self, v: SharedString) {
        self.props().root.add_seed_ratio.set(v)
    }
    pub fn get_add_seed_ratio(&self) -> SharedString {
        self.props().root.add_seed_ratio.get()
    }
    pub fn set_add_seed_days(&self, v: SharedString) {
        self.props().root.add_seed_days.set(v)
    }
    pub fn get_add_seed_days(&self) -> SharedString {
        self.props().root.add_seed_days.get()
    }
    pub fn set_add_down_limit(&self, v: SharedString) {
        self.props().root.add_down_limit.set(v)
    }
    pub fn get_add_down_limit(&self) -> SharedString {
        self.props().root.add_down_limit.get()
    }
    pub fn set_add_up_limit(&self, v: SharedString) {
        self.props().root.add_up_limit.set(v)
    }
    pub fn get_add_up_limit(&self) -> SharedString {
        self.props().root.add_up_limit.get()
    }
    pub fn set_add_ratio_hint(&self, v: SharedString) {
        self.props().root.add_ratio_hint.set(v)
    }
    pub fn get_add_ratio_hint(&self) -> SharedString {
        self.props().root.add_ratio_hint.get()
    }
    pub fn set_add_days_hint(&self, v: SharedString) {
        self.props().root.add_days_hint.set(v)
    }
    pub fn get_add_days_hint(&self) -> SharedString {
        self.props().root.add_days_hint.get()
    }
    pub fn set_add_drop_hover(&self, v: bool) {
        self.props().root.add_drop_hover.set(v)
    }
    pub fn get_add_drop_hover(&self) -> bool {
        self.props().root.add_drop_hover.get()
    }
    pub fn set_add_other(&self, v: bool) {
        self.props().root.add_other.set(v)
    }
    pub fn get_add_other(&self) -> bool {
        self.props().root.add_other.get()
    }
    pub fn set_add_other_free(&self, v: SharedString) {
        self.props().root.add_other_free.set(v)
    }
    pub fn get_add_other_free(&self) -> SharedString {
        self.props().root.add_other_free.get()
    }
    pub fn set_add_other_used(&self, v: f32) {
        self.props().root.add_other_used.set(v)
    }
    pub fn get_add_other_used(&self) -> f32 {
        self.props().root.add_other_used.get()
    }
    pub fn set_remove_open(&self, v: bool) {
        self.props().root.remove_open.set(v)
    }
    pub fn get_remove_open(&self) -> bool {
        self.props().root.remove_open.get()
    }
    pub fn set_remove_title(&self, v: SharedString) {
        self.props().root.remove_title.set(v)
    }
    pub fn get_remove_title(&self) -> SharedString {
        self.props().root.remove_title.get()
    }
    pub fn set_remove_detail(&self, v: SharedString) {
        self.props().root.remove_detail.set(v)
    }
    pub fn get_remove_detail(&self) -> SharedString {
        self.props().root.remove_detail.get()
    }
    pub fn set_remove_delete_files(&self, v: bool) {
        self.props().root.remove_delete_files.set(v)
    }
    pub fn get_remove_delete_files(&self) -> bool {
        self.props().root.remove_delete_files.get()
    }
    pub fn on_window_drag(&self, f: impl Fn() + 'static) {
        self.props().callbacks.register("window-drag", move |v| {
            let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f();
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_window_drag(&self) {
        self.props().callbacks.call_typed("window-drag", ())
    }
    pub fn on_window_resize(&self, f: impl Fn(i32) + 'static) {
        self.props().callbacks.register("window-resize", move |v| {
            let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_window_resize(&self, a0: i32) {
        self.props().callbacks.call_typed("window-resize", (a0,))
    }
    pub fn on_window_toggle_maximized(&self, f: impl Fn() + 'static) {
        self.props()
            .callbacks
            .register("window-toggle-maximized", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_window_toggle_maximized(&self) {
        self.props()
            .callbacks
            .call_typed("window-toggle-maximized", ())
    }
    pub fn on_window_minimize(&self, f: impl Fn() + 'static) {
        self.props()
            .callbacks
            .register("window-minimize", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_window_minimize(&self) {
        self.props().callbacks.call_typed("window-minimize", ())
    }
    pub fn on_window_close(&self, f: impl Fn() + 'static) {
        self.props().callbacks.register("window-close", move |v| {
            let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f();
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_window_close(&self) {
        self.props().callbacks.call_typed("window-close", ())
    }
    pub fn on_inspector_width_changed(&self, f: impl Fn(f32) + 'static) {
        self.props()
            .callbacks
            .register("inspector-width-changed", move |v| {
                let (a0,): (f32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_inspector_width_changed(&self, a0: f32) {
        self.props()
            .callbacks
            .call_typed("inspector-width-changed", (a0,))
    }
    pub fn on_pick_computer(&self, f: impl Fn(i32) + 'static) {
        self.props().callbacks.register("pick-computer", move |v| {
            let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_pick_computer(&self, a0: i32) {
        self.props().callbacks.call_typed("pick-computer", (a0,))
    }
    pub fn on_view_changed(&self, f: impl Fn(i32) + 'static) {
        self.props().callbacks.register("view-changed", move |v| {
            let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_view_changed(&self, a0: i32) {
        self.props().callbacks.call_typed("view-changed", (a0,))
    }
    /// The list's filters: ("chip", "folder:<path>" / "tracker:<host>" / "added:0..2" /
    /// "name:<text>") toggles one, ("remove", index), ("clear", ""), ("favorite", folder).
    pub fn on_list_filter(&self, f: impl Fn(SharedString, SharedString) + 'static) {
        self.props().callbacks.register("list-filter", move |v| {
            let (a0, a1): (SharedString, SharedString) =
                serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0, a1);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn on_filter_changed(&self, f: impl Fn(i32) + 'static) {
        self.props().callbacks.register("filter-changed", move |v| {
            let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_filter_changed(&self, a0: i32) {
        self.props().callbacks.call_typed("filter-changed", (a0,))
    }
    pub fn on_search_edited(&self, f: impl Fn(SharedString) + 'static) {
        self.props().callbacks.register("search-edited", move |v| {
            let (a0,): (SharedString,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_search_edited(&self, a0: SharedString) {
        self.props().callbacks.call_typed("search-edited", (a0,))
    }
    pub fn on_sort_pick(&self, f: impl Fn(i32) + 'static) {
        self.props().callbacks.register("sort-pick", move |v| {
            let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_sort_pick(&self, a0: i32) {
        self.props().callbacks.call_typed("sort-pick", (a0,))
    }
    pub fn on_sort_order(&self, f: impl Fn(bool) + 'static) {
        self.props().callbacks.register("sort-order", move |v| {
            let (a0,): (bool,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_sort_order(&self, a0: bool) {
        self.props().callbacks.call_typed("sort-order", (a0,))
    }
    pub fn on_row_pressed(
        &self,
        f: impl Fn(i32 /* id */, bool /* ctrl */, bool /* shift */) + 'static,
    ) {
        self.props().callbacks.register("row-pressed", move |v| {
            let (a0, a1, a2): (
                i32,  /* id */
                bool, /* ctrl */
                bool, /* shift */
            ) = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0, a1, a2);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_row_pressed(
        &self,
        a0: i32,  /* id */
        a1: bool, /* ctrl */
        a2: bool, /* shift */
    ) {
        self.props()
            .callbacks
            .call_typed("row-pressed", (a0, a1, a2))
    }
    pub fn on_row_menu(&self, f: impl Fn(i32 /* id */) + 'static) {
        self.props().callbacks.register("row-menu", move |v| {
            let (a0,): (i32 /* id */,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_row_menu(&self, a0: i32 /* id */) {
        self.props().callbacks.call_typed("row-menu", (a0,))
    }
    pub fn on_row_opened(&self, f: impl Fn(i32) + 'static) {
        self.props().callbacks.register("row-opened", move |v| {
            let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_row_opened(&self, a0: i32) {
        self.props().callbacks.call_typed("row-opened", (a0,))
    }
    pub fn on_open_folder_selected(&self, f: impl Fn() + 'static) {
        self.props()
            .callbacks
            .register("open-folder-selected", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_open_folder_selected(&self) {
        self.props()
            .callbacks
            .call_typed("open-folder-selected", ())
    }
    pub fn on_select_all(&self, f: impl Fn() + 'static) {
        self.props().callbacks.register("select-all", move |v| {
            let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f();
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_select_all(&self) {
        self.props().callbacks.call_typed("select-all", ())
    }
    pub fn on_resume_selected(&self, f: impl Fn() + 'static) {
        self.props()
            .callbacks
            .register("resume-selected", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_resume_selected(&self) {
        self.props().callbacks.call_typed("resume-selected", ())
    }
    pub fn on_pause_selected(&self, f: impl Fn() + 'static) {
        self.props().callbacks.register("pause-selected", move |v| {
            let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f();
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_pause_selected(&self) {
        self.props().callbacks.call_typed("pause-selected", ())
    }
    pub fn on_remove_selected(&self, f: impl Fn() + 'static) {
        self.props()
            .callbacks
            .register("remove-selected", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_remove_selected(&self) {
        self.props().callbacks.call_typed("remove-selected", ())
    }
    pub fn on_remove_selected_with_files(&self, f: impl Fn() + 'static) {
        self.props()
            .callbacks
            .register("remove-selected-with-files", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_remove_selected_with_files(&self) {
        self.props()
            .callbacks
            .call_typed("remove-selected-with-files", ())
    }
    pub fn on_dismiss_notice(&self, f: impl Fn() + 'static) {
        self.props().callbacks.register("dismiss-notice", move |v| {
            let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f();
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_dismiss_notice(&self) {
        self.props().callbacks.call_typed("dismiss-notice", ())
    }
    pub fn on_move_selected(&self, f: impl Fn() + 'static) {
        self.props().callbacks.register("move-selected", move |v| {
            let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f();
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_move_selected(&self) {
        self.props().callbacks.call_typed("move-selected", ())
    }
    pub fn on_rename_selected(&self, f: impl Fn() + 'static) {
        self.props()
            .callbacks
            .register("rename-selected", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_rename_selected(&self) {
        self.props().callbacks.call_typed("rename-selected", ())
    }
    pub fn on_options_selected(&self, f: impl Fn() + 'static) {
        self.props()
            .callbacks
            .register("options-selected", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_options_selected(&self) {
        self.props().callbacks.call_typed("options-selected", ())
    }
    pub fn on_recheck_selected(&self, f: impl Fn() + 'static) {
        self.props()
            .callbacks
            .register("recheck-selected", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_recheck_selected(&self) {
        self.props().callbacks.call_typed("recheck-selected", ())
    }
    pub fn on_reannounce_selected(&self, f: impl Fn() + 'static) {
        self.props()
            .callbacks
            .register("reannounce-selected", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_reannounce_selected(&self) {
        self.props().callbacks.call_typed("reannounce-selected", ())
    }
    pub fn on_create_torrent(&self, f: impl Fn() + 'static) {
        self.props().callbacks.register("create-torrent", move |v| {
            let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f();
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_create_torrent(&self) {
        self.props().callbacks.call_typed("create-torrent", ())
    }
    pub fn on_open_import(&self, f: impl Fn() + 'static) {
        self.props().callbacks.register("open-import", move |v| {
            let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f();
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_open_import(&self) {
        self.props().callbacks.call_typed("open-import", ())
    }
    pub fn on_export_selected(&self, f: impl Fn() + 'static) {
        self.props()
            .callbacks
            .register("export-selected", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_export_selected(&self) {
        self.props().callbacks.call_typed("export-selected", ())
    }
    pub fn on_prompt_confirm(&self, f: impl Fn(SharedString) + 'static) {
        self.props().callbacks.register("prompt-confirm", move |v| {
            let (a0,): (SharedString,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_prompt_confirm(&self, a0: SharedString) {
        self.props().callbacks.call_typed("prompt-confirm", (a0,))
    }
    pub fn on_prompt_cancel(&self, f: impl Fn() + 'static) {
        self.props().callbacks.register("prompt-cancel", move |v| {
            let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f();
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_prompt_cancel(&self) {
        self.props().callbacks.call_typed("prompt-cancel", ())
    }
    pub fn on_add_search_files(&self, f: impl Fn(SharedString) + 'static) {
        self.props()
            .callbacks
            .register("add-search-files", move |v| {
                let (a0,): (SharedString,) =
                    serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_add_search_files(&self, a0: SharedString) {
        self.props().callbacks.call_typed("add-search-files", (a0,))
    }
    pub fn on_add_expand_folder(&self, f: impl Fn(i32) + 'static) {
        self.props()
            .callbacks
            .register("add-expand-folder", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_add_make_folder(&self, f: impl Fn(i32, SharedString) + 'static) {
        self.props()
            .callbacks
            .register("add-make-folder", move |v| {
                let (a0, a1): (i32, SharedString) =
                    serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0, a1);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_add_favorite_folder(&self, f: impl Fn(i32) + 'static) {
        self.props()
            .callbacks
            .register("add-favorite-folder", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_add_pick_favorite(&self, f: impl Fn(i32) + 'static) {
        self.props()
            .callbacks
            .register("add-pick-favorite", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_add_pick_favorite(&self, a0: i32) {
        self.props()
            .callbacks
            .call_typed("add-pick-favorite", (a0,))
    }
    pub fn on_add_star_save_dir(&self, f: impl Fn() + 'static) {
        self.props()
            .callbacks
            .register("add-star-save-dir", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_add_star_save_dir(&self) {
        self.props().callbacks.call_typed("add-star-save-dir", ())
    }
    pub fn on_open_add(&self, f: impl Fn(bool /* paste clipboard */) + 'static) {
        self.props().callbacks.register("open-add", move |v| {
            let (a0,): (bool /* paste clipboard */,) =
                serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_open_add(&self, a0: bool /* paste clipboard */) {
        self.props().callbacks.call_typed("open-add", (a0,))
    }
    pub fn on_add_source_edited(&self, f: impl Fn(SharedString) + 'static) {
        self.props()
            .callbacks
            .register("add-source-edited", move |v| {
                let (a0,): (SharedString,) =
                    serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_add_source_edited(&self, a0: SharedString) {
        self.props()
            .callbacks
            .call_typed("add-source-edited", (a0,))
    }
    pub fn on_add_save_dir_edited(&self, f: impl Fn(SharedString) + 'static) {
        self.props()
            .callbacks
            .register("add-save-dir-edited", move |v| {
                let (a0,): (SharedString,) =
                    serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_add_save_dir_edited(&self, a0: SharedString) {
        self.props()
            .callbacks
            .call_typed("add-save-dir-edited", (a0,))
    }
    pub fn on_add_browse_file(&self, f: impl Fn() + 'static) {
        self.props()
            .callbacks
            .register("add-browse-file", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_add_browse_file(&self) {
        self.props().callbacks.call_typed("add-browse-file", ())
    }
    pub fn on_add_browse_folder(&self, f: impl Fn() + 'static) {
        self.props()
            .callbacks
            .register("add-browse-folder", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_add_browse_folder(&self) {
        self.props().callbacks.call_typed("add-browse-folder", ())
    }
    pub fn on_add_toggle_file(&self, f: impl Fn(i32) + 'static) {
        self.props()
            .callbacks
            .register("add-toggle-file", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_add_toggle_file(&self, a0: i32) {
        self.props().callbacks.call_typed("add-toggle-file", (a0,))
    }
    pub fn on_add_file_priority(&self, f: impl Fn(i32 /* line */, i32 /* priority */) + 'static) {
        self.props()
            .callbacks
            .register("add-file-priority", move |v| {
                let (a0, a1): (i32, i32) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0, a1);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_add_expand_file(&self, f: impl Fn(i32) + 'static) {
        self.props()
            .callbacks
            .register("add-expand-file", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_add_expand_file(&self, a0: i32) {
        self.props().callbacks.call_typed("add-expand-file", (a0,))
    }
    pub fn on_add_confirm(&self, f: impl Fn() + 'static) {
        self.props().callbacks.register("add-confirm", move |v| {
            let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f();
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_add_confirm(&self) {
        self.props().callbacks.call_typed("add-confirm", ())
    }
    pub fn on_add_cancel(&self, f: impl Fn() + 'static) {
        self.props().callbacks.register("add-cancel", move |v| {
            let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f();
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_add_cancel(&self) {
        self.props().callbacks.call_typed("add-cancel", ())
    }
    pub fn on_add_show_existing(&self, f: impl Fn() + 'static) {
        self.props()
            .callbacks
            .register("add-show-existing", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_add_add_web_seeds(&self, f: impl Fn() + 'static) {
        self.props()
            .callbacks
            .register("add-add-web-seeds", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_add_add_trackers(&self, f: impl Fn() + 'static) {
        self.props()
            .callbacks
            .register("add-add-trackers", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_add_unfavorite(&self, f: impl Fn(i32) + 'static) {
        self.props().callbacks.register("add-unfavorite", move |v| {
            let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn on_remove_confirm(&self, f: impl Fn(bool /* delete files */) + 'static) {
        self.props().callbacks.register("remove-confirm", move |v| {
            let (a0,): (bool /* delete files */,) =
                serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f(a0);
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_remove_confirm(&self, a0: bool /* delete files */) {
        self.props().callbacks.call_typed("remove-confirm", (a0,))
    }
    pub fn on_remove_cancel(&self, f: impl Fn() + 'static) {
        self.props().callbacks.register("remove-cancel", move |v| {
            let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
            {
                f();
                serde_json::to_value(())
            }
            .map_err(|e| e.to_string())
        });
    }
    pub fn invoke_remove_cancel(&self) {
        self.props().callbacks.call_typed("remove-cancel", ())
    }
}

/// `ui.global::<CreateData>()`.
pub struct CreateData<'a>(&'a View);

impl<'a> super::model::Global<'a> for CreateData<'a> {
    fn get(view: &'a View) -> Self {
        CreateData(view)
    }
}

impl CreateData<'_> {
    pub fn set_source(&self, v: SharedString) {
        self.0.props().create_data.source.set(v)
    }
    pub fn get_source(&self) -> SharedString {
        self.0.props().create_data.source.get()
    }
    pub fn set_is_folder(&self, v: bool) {
        self.0.props().create_data.is_folder.set(v)
    }
    pub fn get_is_folder(&self) -> bool {
        self.0.props().create_data.is_folder.get()
    }
    pub fn set_source_title(&self, v: SharedString) {
        self.0.props().create_data.source_title.set(v)
    }
    pub fn get_source_title(&self) -> SharedString {
        self.0.props().create_data.source_title.get()
    }
    pub fn set_source_info(&self, v: SharedString) {
        self.0.props().create_data.source_info.set(v)
    }
    pub fn get_source_info(&self) -> SharedString {
        self.0.props().create_data.source_info.get()
    }
    pub fn set_name(&self, v: SharedString) {
        self.0.props().create_data.name.set(v)
    }
    pub fn get_name(&self) -> SharedString {
        self.0.props().create_data.name.get()
    }
    pub fn set_trackers(&self, v: SharedString) {
        self.0.props().create_data.trackers.set(v)
    }
    pub fn get_trackers(&self) -> SharedString {
        self.0.props().create_data.trackers.get()
    }
    pub fn set_web_seeds(&self, v: SharedString) {
        self.0.props().create_data.web_seeds.set(v)
    }
    pub fn get_web_seeds(&self) -> SharedString {
        self.0.props().create_data.web_seeds.get()
    }
    pub fn set_comment(&self, v: SharedString) {
        self.0.props().create_data.comment.set(v)
    }
    pub fn get_comment(&self) -> SharedString {
        self.0.props().create_data.comment.get()
    }
    pub fn set_private(&self, v: bool) {
        self.0.props().create_data.private.set(v)
    }
    pub fn get_private(&self) -> bool {
        self.0.props().create_data.private.get()
    }
    pub fn set_piece_size(&self, v: i32) {
        self.0.props().create_data.piece_size.set(v)
    }
    pub fn get_piece_size(&self) -> i32 {
        self.0.props().create_data.piece_size.get()
    }
    pub fn set_piece_auto(&self, v: SharedString) {
        self.0.props().create_data.piece_auto.set(v)
    }
    pub fn get_piece_auto(&self) -> SharedString {
        self.0.props().create_data.piece_auto.get()
    }
    pub fn set_seed(&self, v: bool) {
        self.0.props().create_data.seed.set(v)
    }
    pub fn get_seed(&self) -> bool {
        self.0.props().create_data.seed.get()
    }
    pub fn set_hint(&self, v: SharedString) {
        self.0.props().create_data.hint.set(v)
    }
    pub fn get_hint(&self) -> SharedString {
        self.0.props().create_data.hint.get()
    }
    pub fn set_hint_is_error(&self, v: bool) {
        self.0.props().create_data.hint_is_error.set(v)
    }
    pub fn get_hint_is_error(&self) -> bool {
        self.0.props().create_data.hint_is_error.get()
    }
    pub fn set_busy(&self, v: bool) {
        self.0.props().create_data.busy.set(v)
    }
    pub fn get_busy(&self) -> bool {
        self.0.props().create_data.busy.get()
    }
    pub fn set_progress(&self, v: f32) {
        self.0.props().create_data.progress.set(v)
    }
    pub fn get_progress(&self) -> f32 {
        self.0.props().create_data.progress.get()
    }
    pub fn set_progress_label(&self, v: SharedString) {
        self.0.props().create_data.progress_label.set(v)
    }
    pub fn get_progress_label(&self) -> SharedString {
        self.0.props().create_data.progress_label.get()
    }
    pub fn set_eta(&self, v: SharedString) {
        self.0.props().create_data.eta.set(v)
    }
    pub fn get_eta(&self) -> SharedString {
        self.0.props().create_data.eta.get()
    }
    pub fn on_browse_file(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("CreateData.browse-file", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_browse_file(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("CreateData.browse-file", ())
    }
    pub fn on_browse_folder(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("CreateData.browse-folder", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_browse_folder(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("CreateData.browse-folder", ())
    }
    pub fn on_create(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("CreateData.create", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_create(&self) {
        self.0.props().callbacks.call_typed("CreateData.create", ())
    }
    pub fn on_stop(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("CreateData.stop", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_stop(&self) {
        self.0.props().callbacks.call_typed("CreateData.stop", ())
    }
    pub fn set_bytes(&self, v: f64) {
        self.0.props().create_data.bytes.set(v)
    }
    pub fn get_bytes(&self) -> f64 {
        self.0.props().create_data.bytes.get()
    }
    pub fn set_files(&self, v: ModelRc<CreateFile>) {
        self.0.props().create_data.files.set(v)
    }
    pub fn get_files(&self) -> ModelRc<CreateFile> {
        self.0.props().create_data.files.get()
    }
    pub fn set_file_count(&self, v: i32) {
        self.0.props().create_data.file_count.set(v)
    }
    pub fn get_file_count(&self) -> i32 {
        self.0.props().create_data.file_count.get()
    }
    pub fn set_save_dir(&self, v: SharedString) {
        self.0.props().create_data.save_dir.set(v)
    }
    pub fn get_save_dir(&self) -> SharedString {
        self.0.props().create_data.save_dir.get()
    }
    pub fn set_done(&self, v: bool) {
        self.0.props().create_data.done.set(v)
    }
    pub fn get_done(&self) -> bool {
        self.0.props().create_data.done.get()
    }
    pub fn set_done_file(&self, v: SharedString) {
        self.0.props().create_data.done_file.set(v)
    }
    pub fn get_done_file(&self) -> SharedString {
        self.0.props().create_data.done_file.get()
    }
    pub fn set_done_note(&self, v: SharedString) {
        self.0.props().create_data.done_note.set(v)
    }
    pub fn get_done_note(&self) -> SharedString {
        self.0.props().create_data.done_note.get()
    }
    pub fn set_magnet(&self, v: SharedString) {
        self.0.props().create_data.magnet.set(v)
    }
    pub fn get_magnet(&self) -> SharedString {
        self.0.props().create_data.magnet.get()
    }
    pub fn set_done_id(&self, v: i32) {
        self.0.props().create_data.done_id.set(v)
    }
    pub fn get_done_id(&self) -> i32 {
        self.0.props().create_data.done_id.get()
    }
    pub fn on_browse_save(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("CreateData.browse-save", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_clear(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("CreateData.clear", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_show_in_folder(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("CreateData.show-in-folder", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
}

/// `ui.global::<DetailData>()`.
pub struct DetailData<'a>(&'a View);

impl<'a> super::model::Global<'a> for DetailData<'a> {
    fn get(view: &'a View) -> Self {
        DetailData(view)
    }
}

impl DetailData<'_> {
    pub fn set_tab(&self, v: i32) {
        self.0.props().detail_data.tab.set(v)
    }
    pub fn get_tab(&self) -> i32 {
        self.0.props().detail_data.tab.get()
    }
    pub fn set_has_selection(&self, v: bool) {
        self.0.props().detail_data.has_selection.set(v)
    }
    pub fn get_has_selection(&self) -> bool {
        self.0.props().detail_data.has_selection.get()
    }
    pub fn set_elsewhere(&self, v: SharedString) {
        self.0.props().detail_data.elsewhere.set(v)
    }
    pub fn get_elsewhere(&self) -> SharedString {
        self.0.props().detail_data.elsewhere.get()
    }
    pub fn set_title(&self, v: SharedString) {
        self.0.props().detail_data.title.set(v)
    }
    pub fn get_title(&self) -> SharedString {
        self.0.props().detail_data.title.get()
    }
    pub fn set_subtitle(&self, v: SharedString) {
        self.0.props().detail_data.subtitle.set(v)
    }
    pub fn get_subtitle(&self) -> SharedString {
        self.0.props().detail_data.subtitle.get()
    }
    pub fn set_down_now(&self, v: SharedString) {
        self.0.props().detail_data.down_now.set(v)
    }
    pub fn get_down_now(&self) -> SharedString {
        self.0.props().detail_data.down_now.get()
    }
    pub fn set_up_now(&self, v: SharedString) {
        self.0.props().detail_data.up_now.set(v)
    }
    pub fn get_up_now(&self) -> SharedString {
        self.0.props().detail_data.up_now.get()
    }
    pub fn set_down_line(&self, v: SharedString) {
        self.0.props().detail_data.down_line.set(v)
    }
    pub fn get_down_line(&self) -> SharedString {
        self.0.props().detail_data.down_line.get()
    }
    pub fn set_down_area(&self, v: SharedString) {
        self.0.props().detail_data.down_area.set(v)
    }
    pub fn get_down_area(&self) -> SharedString {
        self.0.props().detail_data.down_area.get()
    }
    pub fn set_up_line(&self, v: SharedString) {
        self.0.props().detail_data.up_line.set(v)
    }
    pub fn get_up_line(&self) -> SharedString {
        self.0.props().detail_data.up_line.get()
    }
    pub fn set_chart_width(&self, v: i32) {
        self.0.props().detail_data.chart_width.set(v)
    }
    pub fn get_chart_width(&self) -> i32 {
        self.0.props().detail_data.chart_width.get()
    }
    pub fn set_chart_height(&self, v: i32) {
        self.0.props().detail_data.chart_height.set(v)
    }
    pub fn get_chart_height(&self) -> i32 {
        self.0.props().detail_data.chart_height.get()
    }
    pub fn set_down_limit_line(&self, v: SharedString) {
        self.0.props().detail_data.down_limit_line.set(v)
    }
    pub fn get_down_limit_line(&self) -> SharedString {
        self.0.props().detail_data.down_limit_line.get()
    }
    pub fn set_up_limit_line(&self, v: SharedString) {
        self.0.props().detail_data.up_limit_line.set(v)
    }
    pub fn get_up_limit_line(&self) -> SharedString {
        self.0.props().detail_data.up_limit_line.get()
    }
    pub fn set_kv_progress(&self, v: SharedString) {
        self.0.props().detail_data.kv_progress.set(v)
    }
    pub fn get_kv_progress(&self) -> SharedString {
        self.0.props().detail_data.kv_progress.get()
    }
    pub fn set_kv_peers(&self, v: SharedString) {
        self.0.props().detail_data.kv_peers.set(v)
    }
    pub fn get_kv_peers(&self) -> SharedString {
        self.0.props().detail_data.kv_peers.get()
    }
    pub fn set_kv_ratio(&self, v: SharedString) {
        self.0.props().detail_data.kv_ratio.set(v)
    }
    pub fn get_kv_ratio(&self) -> SharedString {
        self.0.props().detail_data.kv_ratio.get()
    }
    pub fn set_kv_save(&self, v: SharedString) {
        self.0.props().detail_data.kv_save.set(v)
    }
    pub fn get_kv_save(&self) -> SharedString {
        self.0.props().detail_data.kv_save.get()
    }
    pub fn set_head_progress(&self, v: f32) {
        self.0.props().detail_data.head_progress.set(v)
    }
    pub fn get_head_progress(&self) -> f32 {
        self.0.props().detail_data.head_progress.get()
    }
    pub fn set_head_tone(&self, v: i32) {
        self.0.props().detail_data.head_tone.set(v)
    }
    pub fn get_head_tone(&self) -> i32 {
        self.0.props().detail_data.head_tone.get()
    }
    pub fn set_head_big(&self, v: SharedString) {
        self.0.props().detail_data.head_big.set(v)
    }
    pub fn get_head_big(&self) -> SharedString {
        self.0.props().detail_data.head_big.get()
    }
    pub fn set_head_line(&self, v: SharedString) {
        self.0.props().detail_data.head_line.set(v)
    }
    pub fn get_head_line(&self) -> SharedString {
        self.0.props().detail_data.head_line.get()
    }
    pub fn set_info(&self, v: InfoCard) {
        self.0.props().detail_data.info.set(v)
    }
    pub fn get_info(&self) -> InfoCard {
        self.0.props().detail_data.info.get()
    }
    pub fn set_piece_map(&self, v: PieceMapData) {
        self.0.props().detail_data.piece_map.set(v)
    }
    pub fn set_piece_head(&self, v: SharedString) {
        self.0.props().detail_data.piece_head.set(v)
    }
    pub fn get_piece_head(&self) -> SharedString {
        self.0.props().detail_data.piece_head.get()
    }
    pub fn set_piece_note(&self, v: SharedString) {
        self.0.props().detail_data.piece_note.set(v)
    }
    pub fn get_piece_note(&self) -> SharedString {
        self.0.props().detail_data.piece_note.get()
    }
    pub fn set_dots(&self, v: ModelRc<PieceDot>) {
        self.0.props().detail_data.dots.set(v)
    }
    pub fn get_dots(&self) -> ModelRc<PieceDot> {
        self.0.props().detail_data.dots.get()
    }
    pub fn set_pieces_capacity(&self, v: i32) {
        self.0.props().detail_data.pieces_capacity.set(v)
    }
    pub fn get_pieces_capacity(&self) -> i32 {
        self.0.props().detail_data.pieces_capacity.get()
    }
    pub fn set_pieces_summary(&self, v: SharedString) {
        self.0.props().detail_data.pieces_summary.set(v)
    }
    pub fn get_pieces_summary(&self) -> SharedString {
        self.0.props().detail_data.pieces_summary.get()
    }
    pub fn set_live(&self, v: bool) {
        self.0.props().detail_data.live.set(v)
    }
    pub fn get_live(&self) -> bool {
        self.0.props().detail_data.live.get()
    }
    pub fn set_fastest(&self, v: ModelRc<PeerItem>) {
        self.0.props().detail_data.fastest.set(v)
    }
    pub fn get_fastest(&self) -> ModelRc<PeerItem> {
        self.0.props().detail_data.fastest.get()
    }
    pub fn set_tracker_note(&self, v: SharedString) {
        self.0.props().detail_data.tracker_note.set(v)
    }
    pub fn set_tracker_head(&self, v: SharedString) {
        self.0.props().detail_data.tracker_head.set(v)
    }
    pub fn get_tracker_head(&self) -> SharedString {
        self.0.props().detail_data.tracker_head.get()
    }
    pub fn set_tracker_sort(&self, v: i32) {
        self.0.props().detail_data.tracker_sort.set(v)
    }
    pub fn get_tracker_sort(&self) -> i32 {
        self.0.props().detail_data.tracker_sort.get()
    }
    pub fn set_tracker_desc(&self, v: bool) {
        self.0.props().detail_data.tracker_desc.set(v)
    }
    pub fn get_tracker_desc(&self) -> bool {
        self.0.props().detail_data.tracker_desc.get()
    }
    pub fn set_trackers(&self, v: ModelRc<TrackerItem>) {
        self.0.props().detail_data.trackers.set(v)
    }
    pub fn get_trackers(&self) -> ModelRc<TrackerItem> {
        self.0.props().detail_data.trackers.get()
    }
    pub fn set_web_seeds(&self, v: ModelRc<WebSeedItem>) {
        self.0.props().detail_data.web_seeds.set(v)
    }
    pub fn get_web_seeds(&self) -> ModelRc<WebSeedItem> {
        self.0.props().detail_data.web_seeds.get()
    }
    pub fn set_sources(&self, v: ModelRc<SourceCard>) {
        self.0.props().detail_data.sources.set(v)
    }
    pub fn get_sources(&self) -> ModelRc<SourceCard> {
        self.0.props().detail_data.sources.get()
    }
    pub fn set_adding_tracker(&self, v: bool) {
        self.0.props().detail_data.adding_tracker.set(v)
    }
    pub fn get_adding_tracker(&self) -> bool {
        self.0.props().detail_data.adding_tracker.get()
    }
    pub fn set_new_tracker(&self, v: SharedString) {
        self.0.props().detail_data.new_tracker.set(v)
    }
    pub fn get_new_tracker(&self) -> SharedString {
        self.0.props().detail_data.new_tracker.get()
    }
    pub fn set_peer_head(&self, v: SharedString) {
        self.0.props().detail_data.peer_head.set(v)
    }
    pub fn get_peer_head(&self) -> SharedString {
        self.0.props().detail_data.peer_head.get()
    }
    pub fn set_peer_note(&self, v: SharedString) {
        self.0.props().detail_data.peer_note.set(v)
    }
    pub fn set_peer_sort(&self, v: i32) {
        self.0.props().detail_data.peer_sort.set(v)
    }
    pub fn get_peer_sort(&self) -> i32 {
        self.0.props().detail_data.peer_sort.get()
    }
    pub fn set_peer_desc(&self, v: bool) {
        self.0.props().detail_data.peer_desc.set(v)
    }
    pub fn get_peer_desc(&self) -> bool {
        self.0.props().detail_data.peer_desc.get()
    }
    pub fn set_countries(&self, v: ModelRc<CountryChip>) {
        self.0.props().detail_data.countries.set(v)
    }
    pub fn get_countries(&self) -> ModelRc<CountryChip> {
        self.0.props().detail_data.countries.get()
    }
    pub fn set_more_countries(&self, v: ModelRc<CountryChip>) {
        self.0.props().detail_data.more_countries.set(v)
    }
    pub fn get_more_countries(&self) -> ModelRc<CountryChip> {
        self.0.props().detail_data.more_countries.get()
    }
    pub fn set_more_count(&self, v: i32) {
        self.0.props().detail_data.more_count.set(v)
    }
    pub fn get_more_count(&self) -> i32 {
        self.0.props().detail_data.more_count.get()
    }
    pub fn set_country_filter(&self, v: i32) {
        self.0.props().detail_data.country_filter.set(v)
    }
    pub fn get_country_filter(&self) -> i32 {
        self.0.props().detail_data.country_filter.get()
    }
    pub fn set_all_peers(&self, v: i32) {
        self.0.props().detail_data.all_peers.set(v)
    }
    pub fn get_all_peers(&self) -> i32 {
        self.0.props().detail_data.all_peers.get()
    }
    pub fn set_peers(&self, v: ModelRc<PeerItem>) {
        self.0.props().detail_data.peers.set(v)
    }
    pub fn get_peers(&self) -> ModelRc<PeerItem> {
        self.0.props().detail_data.peers.get()
    }
    pub fn set_file_head(&self, v: SharedString) {
        self.0.props().detail_data.file_head.set(v)
    }
    pub fn set_file_note(&self, v: SharedString) {
        self.0.props().detail_data.file_note.set(v)
    }
    pub fn get_file_head(&self) -> SharedString {
        self.0.props().detail_data.file_head.get()
    }
    pub fn set_file_sort(&self, v: i32) {
        self.0.props().detail_data.file_sort.set(v)
    }
    pub fn get_file_sort(&self) -> i32 {
        self.0.props().detail_data.file_sort.get()
    }
    pub fn set_file_desc(&self, v: bool) {
        self.0.props().detail_data.file_desc.set(v)
    }
    pub fn get_file_desc(&self) -> bool {
        self.0.props().detail_data.file_desc.get()
    }
    pub fn set_files(&self, v: ModelRc<TreeItem>) {
        self.0.props().detail_data.files.set(v)
    }
    pub fn get_files(&self) -> ModelRc<TreeItem> {
        self.0.props().detail_data.files.get()
    }
    pub fn set_file_query(&self, v: SharedString) {
        self.0.props().detail_data.file_query.set(v)
    }
    pub fn get_file_query(&self) -> SharedString {
        self.0.props().detail_data.file_query.get()
    }
    pub fn set_file_matches(&self, v: SharedString) {
        self.0.props().detail_data.file_matches.set(v)
    }
    pub fn get_file_matches(&self) -> SharedString {
        self.0.props().detail_data.file_matches.get()
    }
    pub fn set_short_names(&self, v: bool) {
        self.0.props().detail_data.short_names.set(v)
    }
    pub fn get_short_names(&self) -> bool {
        self.0.props().detail_data.short_names.get()
    }
    pub fn set_files_from(&self, v: i32) {
        self.0.props().detail_data.files_from.set(v)
    }
    pub fn set_files_total(&self, v: i32) {
        self.0.props().detail_data.files_total.set(v)
    }
    pub fn set_files_picked(&self, v: i32) {
        self.0.props().detail_data.files_picked.set(v)
    }
    pub fn get_files_picked(&self) -> i32 {
        self.0.props().detail_data.files_picked.get()
    }
    pub fn set_file_single(&self, v: bool) {
        self.0.props().detail_data.file_single.set(v)
    }
    pub fn get_file_single(&self) -> bool {
        self.0.props().detail_data.file_single.get()
    }
    pub fn on_short_names_changed(&self, f: impl Fn(bool) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.short-names-changed", move |v| {
                let (a0,): (bool,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn set_speed_span(&self, v: i32) {
        self.0.props().detail_data.speed_span.set(v)
    }
    pub fn get_speed_span(&self) -> i32 {
        self.0.props().detail_data.speed_span.get()
    }
    pub fn set_swarm_folded(&self, v: bool) {
        self.0.props().detail_data.swarm_folded.set(v)
    }
    pub fn on_swarm_fold_changed(&self, f: impl Fn(bool) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.swarm-fold-changed", move |v| {
                let (a0,): (bool,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_speed_span_picked(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.speed-span-picked", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_short_names_changed(&self, a0: bool) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.short-names-changed", (a0,))
    }
    pub fn on_tab_changed(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.tab-changed", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_tab_changed(&self, a0: i32) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.tab-changed", (a0,))
    }
    pub fn on_announce_tracker(&self, f: impl Fn(SharedString) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.announce-tracker", move |v| {
                let (a0,): (SharedString,) =
                    serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_add_web_seed(&self, f: impl Fn(SharedString) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.add-web-seed", move |v| {
                let (a0,): (SharedString,) =
                    serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_remove_web_seed(&self, f: impl Fn(SharedString) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.remove-web-seed", move |v| {
                let (a0,): (SharedString,) =
                    serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_remove_tracker(&self, f: impl Fn(SharedString) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.remove-tracker", move |v| {
                let (a0,): (SharedString,) =
                    serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_add_tracker(&self, f: impl Fn(SharedString) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.add-tracker", move |v| {
                let (a0,): (SharedString,) =
                    serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_add_tracker(&self, a0: SharedString) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.add-tracker", (a0,))
    }
    pub fn on_tracker_sort_pick(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.tracker-sort-pick", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_tracker_sort_pick(&self, a0: i32) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.tracker-sort-pick", (a0,))
    }
    pub fn on_tracker_sort_order(&self, f: impl Fn(bool) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.tracker-sort-order", move |v| {
                let (a0,): (bool,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_tracker_sort_order(&self, a0: bool) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.tracker-sort-order", (a0,))
    }
    pub fn on_peer_sort_pick(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.peer-sort-pick", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_peer_sort_pick(&self, a0: i32) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.peer-sort-pick", (a0,))
    }
    pub fn on_peer_sort_order(&self, f: impl Fn(bool) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.peer-sort-order", move |v| {
                let (a0,): (bool,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_peer_sort_order(&self, a0: bool) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.peer-sort-order", (a0,))
    }
    pub fn on_file_sort_pick(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.file-sort-pick", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_file_sort_pick(&self, a0: i32) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.file-sort-pick", (a0,))
    }
    pub fn on_file_sort_order(&self, f: impl Fn(bool) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.file-sort-order", move |v| {
                let (a0,): (bool,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_file_sort_order(&self, a0: bool) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.file-sort-order", (a0,))
    }
    pub fn on_country_picked(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.country-picked", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_country_picked(&self, a0: i32) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.country-picked", (a0,))
    }
    pub fn on_file_toggle(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.file-toggle", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_file_toggle(&self, a0: i32) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.file-toggle", (a0,))
    }
    pub fn on_file_expand(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.file-expand", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_file_expand(&self, a0: i32) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.file-expand", (a0,))
    }
    pub fn on_file_priority(&self, f: impl Fn(i32 /* line */, i32 /* priority */) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.file-priority", move |v| {
                let (a0, a1): (i32 /* line */, i32 /* priority */) =
                    serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0, a1);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_file_priority(&self, a0: i32 /* line */, a1: i32 /* priority */) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.file-priority", (a0, a1))
    }
    pub fn on_files_window(&self, f: impl Fn(i32 /* from */, i32 /* span */) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.files-window", move |v| {
                let (a0, a1): (i32, i32) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0, a1);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_pieces_window(
        &self,
        f: impl Fn(i32 /* from */, i32 /* span */, i32 /* per row */) + 'static,
    ) {
        self.0
            .props()
            .callbacks
            .register("DetailData.pieces-window", move |v| {
                let (a0, a1, a2): (i32, i32, i32) =
                    serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0, a1, a2);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_file_search(&self, f: impl Fn(SharedString) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.file-search", move |v| {
                let (a0,): (SharedString,) =
                    serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_file_search(&self, a0: SharedString) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.file-search", (a0,))
    }
    pub fn on_file_open(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.file-open", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_file_open(&self, a0: i32) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.file-open", (a0,))
    }
    pub fn on_file_pressed(
        &self,
        f: impl Fn(i32 /* line */, bool /* ctrl */, bool /* shift */) + 'static,
    ) {
        self.0
            .props()
            .callbacks
            .register("DetailData.file-pressed", move |v| {
                let (a0, a1, a2): (
                    i32,  /* line */
                    bool, /* ctrl */
                    bool, /* shift */
                ) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0, a1, a2);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_file_pressed(
        &self,
        a0: i32,  /* line */
        a1: bool, /* ctrl */
        a2: bool, /* shift */
    ) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.file-pressed", (a0, a1, a2))
    }
    pub fn on_file_menu(&self, f: impl Fn(i32 /* line */) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.file-menu", move |v| {
                let (a0,): (i32 /* line */,) =
                    serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_file_menu(&self, a0: i32 /* line */) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.file-menu", (a0,))
    }
    pub fn on_files_open(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.files-open", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_files_open(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.files-open", ())
    }
    pub fn on_files_reveal(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.files-reveal", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_files_reveal(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.files-reveal", ())
    }
    pub fn on_files_rename(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.files-rename", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_files_rename(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.files-rename", ())
    }
    pub fn on_files_priority(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("DetailData.files-priority", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_files_priority(&self, a0: i32) {
        self.0
            .props()
            .callbacks
            .call_typed("DetailData.files-priority", (a0,))
    }
}

/// `ui.global::<ImportData>()`.
pub struct ImportData<'a>(&'a View);

impl<'a> super::model::Global<'a> for ImportData<'a> {
    fn get(view: &'a View) -> Self {
        ImportData(view)
    }
}

impl ImportData<'_> {
    pub fn set_sources(&self, v: ModelRc<ImportSource>) {
        self.0.props().import_data.sources.set(v)
    }
    pub fn get_sources(&self) -> ModelRc<ImportSource> {
        self.0.props().import_data.sources.get()
    }
    pub fn set_source(&self, v: i32) {
        self.0.props().import_data.source.set(v)
    }
    pub fn get_source(&self) -> i32 {
        self.0.props().import_data.source.get()
    }
    pub fn set_source_name(&self, v: SharedString) {
        self.0.props().import_data.source_name.set(v)
    }
    pub fn get_source_name(&self) -> SharedString {
        self.0.props().import_data.source_name.get()
    }
    pub fn set_places(&self, v: ModelRc<ImportPlace>) {
        self.0.props().import_data.places.set(v)
    }
    pub fn get_places(&self) -> ModelRc<ImportPlace> {
        self.0.props().import_data.places.get()
    }
    pub fn set_scanning(&self, v: bool) {
        self.0.props().import_data.scanning.set(v)
    }
    pub fn get_scanning(&self) -> bool {
        self.0.props().import_data.scanning.get()
    }
    pub fn set_note(&self, v: SharedString) {
        self.0.props().import_data.note.set(v)
    }
    pub fn get_note(&self) -> SharedString {
        self.0.props().import_data.note.get()
    }
    pub fn set_running(&self, v: SharedString) {
        self.0.props().import_data.running.set(v)
    }
    pub fn get_running(&self) -> SharedString {
        self.0.props().import_data.running.get()
    }
    pub fn set_running_hint(&self, v: SharedString) {
        self.0.props().import_data.running_hint.set(v)
    }
    pub fn get_running_hint(&self) -> SharedString {
        self.0.props().import_data.running_hint.get()
    }
    pub fn set_running_cmd(&self, v: SharedString) {
        self.0.props().import_data.running_cmd.set(v)
    }
    pub fn get_running_cmd(&self) -> SharedString {
        self.0.props().import_data.running_cmd.get()
    }
    pub fn set_rows(&self, v: ModelRc<ImportRow>) {
        self.0.props().import_data.rows.set(v)
    }
    pub fn get_rows(&self) -> ModelRc<ImportRow> {
        self.0.props().import_data.rows.get()
    }
    pub fn set_chips(&self, v: ModelRc<ImportChip>) {
        self.0.props().import_data.chips.set(v)
    }
    pub fn get_chips(&self) -> ModelRc<ImportChip> {
        self.0.props().import_data.chips.get()
    }
    pub fn set_filter(&self, v: i32) {
        self.0.props().import_data.filter.set(v)
    }
    pub fn get_filter(&self) -> i32 {
        self.0.props().import_data.filter.get()
    }
    pub fn set_query(&self, v: SharedString) {
        self.0.props().import_data.query.set(v)
    }
    pub fn get_query(&self) -> SharedString {
        self.0.props().import_data.query.get()
    }
    pub fn set_all_state(&self, v: i32) {
        self.0.props().import_data.all_state.set(v)
    }
    pub fn get_all_state(&self) -> i32 {
        self.0.props().import_data.all_state.get()
    }
    pub fn set_more(&self, v: SharedString) {
        self.0.props().import_data.more.set(v)
    }
    pub fn get_more(&self) -> SharedString {
        self.0.props().import_data.more.get()
    }
    pub fn set_trust(&self, v: i32) {
        self.0.props().import_data.trust.set(v)
    }
    pub fn get_trust(&self) -> i32 {
        self.0.props().import_data.trust.get()
    }
    pub fn set_keep_paused(&self, v: bool) {
        self.0.props().import_data.keep_paused.set(v)
    }
    pub fn get_keep_paused(&self) -> bool {
        self.0.props().import_data.keep_paused.get()
    }
    pub fn set_keep_labels(&self, v: bool) {
        self.0.props().import_data.keep_labels.set(v)
    }
    pub fn get_keep_labels(&self) -> bool {
        self.0.props().import_data.keep_labels.get()
    }
    pub fn set_star_folders(&self, v: bool) {
        self.0.props().import_data.star_folders.set(v)
    }
    pub fn get_star_folders(&self) -> bool {
        self.0.props().import_data.star_folders.get()
    }
    pub fn set_keep_limits(&self, v: bool) {
        self.0.props().import_data.keep_limits.set(v)
    }
    pub fn get_keep_limits(&self) -> bool {
        self.0.props().import_data.keep_limits.get()
    }
    pub fn set_include_missing(&self, v: bool) {
        self.0.props().import_data.include_missing.set(v)
    }
    pub fn get_include_missing(&self) -> bool {
        self.0.props().import_data.include_missing.get()
    }
    pub fn set_trust_hint(&self, v: SharedString) {
        self.0.props().import_data.trust_hint.set(v)
    }
    pub fn get_trust_hint(&self) -> SharedString {
        self.0.props().import_data.trust_hint.get()
    }
    pub fn set_labels_title(&self, v: SharedString) {
        self.0.props().import_data.labels_title.set(v)
    }
    pub fn get_labels_title(&self) -> SharedString {
        self.0.props().import_data.labels_title.get()
    }
    pub fn set_star_hint(&self, v: SharedString) {
        self.0.props().import_data.star_hint.set(v)
    }
    pub fn get_star_hint(&self) -> SharedString {
        self.0.props().import_data.star_hint.get()
    }
    pub fn set_dupes_hint(&self, v: SharedString) {
        self.0.props().import_data.dupes_hint.set(v)
    }
    pub fn get_dupes_hint(&self) -> SharedString {
        self.0.props().import_data.dupes_hint.get()
    }
    pub fn set_summary_bold(&self, v: SharedString) {
        self.0.props().import_data.summary_bold.set(v)
    }
    pub fn get_summary_bold(&self) -> SharedString {
        self.0.props().import_data.summary_bold.get()
    }
    pub fn set_summary(&self, v: SharedString) {
        self.0.props().import_data.summary.set(v)
    }
    pub fn get_summary(&self) -> SharedString {
        self.0.props().import_data.summary.get()
    }
    pub fn set_blocked(&self, v: SharedString) {
        self.0.props().import_data.blocked.set(v)
    }
    pub fn get_blocked(&self) -> SharedString {
        self.0.props().import_data.blocked.get()
    }
    pub fn set_can_import(&self, v: bool) {
        self.0.props().import_data.can_import.set(v)
    }
    pub fn get_can_import(&self) -> bool {
        self.0.props().import_data.can_import.get()
    }
    pub fn set_import_label(&self, v: SharedString) {
        self.0.props().import_data.import_label.set(v)
    }
    pub fn get_import_label(&self) -> SharedString {
        self.0.props().import_data.import_label.get()
    }
    pub fn set_phase(&self, v: i32) {
        self.0.props().import_data.phase.set(v)
    }
    pub fn get_phase(&self) -> i32 {
        self.0.props().import_data.phase.get()
    }
    pub fn set_done_title(&self, v: SharedString) {
        self.0.props().import_data.done_title.set(v)
    }
    pub fn get_done_title(&self) -> SharedString {
        self.0.props().import_data.done_title.get()
    }
    pub fn set_done_hint(&self, v: SharedString) {
        self.0.props().import_data.done_hint.set(v)
    }
    pub fn get_done_hint(&self) -> SharedString {
        self.0.props().import_data.done_hint.get()
    }
    pub fn set_tiles(&self, v: ModelRc<ImportTile>) {
        self.0.props().import_data.tiles.set(v)
    }
    pub fn get_tiles(&self) -> ModelRc<ImportTile> {
        self.0.props().import_data.tiles.get()
    }
    pub fn set_skipped(&self, v: ModelRc<ImportRow>) {
        self.0.props().import_data.skipped.set(v)
    }
    pub fn get_skipped(&self) -> ModelRc<ImportRow> {
        self.0.props().import_data.skipped.get()
    }
    pub fn set_busy(&self, v: bool) {
        self.0.props().import_data.busy.set(v)
    }
    pub fn get_busy(&self) -> bool {
        self.0.props().import_data.busy.get()
    }
    pub fn set_busy_title(&self, v: SharedString) {
        self.0.props().import_data.busy_title.set(v)
    }
    pub fn get_busy_title(&self) -> SharedString {
        self.0.props().import_data.busy_title.get()
    }
    pub fn set_busy_count(&self, v: SharedString) {
        self.0.props().import_data.busy_count.set(v)
    }
    pub fn get_busy_count(&self) -> SharedString {
        self.0.props().import_data.busy_count.get()
    }
    pub fn set_busy_detail(&self, v: SharedString) {
        self.0.props().import_data.busy_detail.set(v)
    }
    pub fn get_busy_detail(&self) -> SharedString {
        self.0.props().import_data.busy_detail.get()
    }
    pub fn set_busy_progress(&self, v: f32) {
        self.0.props().import_data.busy_progress.set(v)
    }
    pub fn get_busy_progress(&self) -> f32 {
        self.0.props().import_data.busy_progress.get()
    }
    pub fn on_opened(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("ImportData.opened", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_opened(&self) {
        self.0.props().callbacks.call_typed("ImportData.opened", ())
    }
    pub fn on_pick_source(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("ImportData.pick-source", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_pick_source(&self, a0: i32) {
        self.0
            .props()
            .callbacks
            .call_typed("ImportData.pick-source", (a0,))
    }
    pub fn on_choose_folder(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("ImportData.choose-folder", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_choose_folder(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("ImportData.choose-folder", ())
    }
    pub fn on_toggle_place(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("ImportData.toggle-place", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_toggle_place(&self, a0: i32) {
        self.0
            .props()
            .callbacks
            .call_typed("ImportData.toggle-place", (a0,))
    }
    pub fn on_check_again(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("ImportData.check-again", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_check_again(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("ImportData.check-again", ())
    }
    pub fn on_set_filter(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("ImportData.set-filter", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_set_filter(&self, a0: i32) {
        self.0
            .props()
            .callbacks
            .call_typed("ImportData.set-filter", (a0,))
    }
    pub fn on_query_edited(&self, f: impl Fn(SharedString) + 'static) {
        self.0
            .props()
            .callbacks
            .register("ImportData.query-edited", move |v| {
                let (a0,): (SharedString,) =
                    serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_query_edited(&self, a0: SharedString) {
        self.0
            .props()
            .callbacks
            .call_typed("ImportData.query-edited", (a0,))
    }
    pub fn on_toggle_all(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("ImportData.toggle-all", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_toggle_all(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("ImportData.toggle-all", ())
    }
    pub fn on_toggle_row(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("ImportData.toggle-row", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_toggle_row(&self, a0: i32) {
        self.0
            .props()
            .callbacks
            .call_typed("ImportData.toggle-row", (a0,))
    }
    pub fn on_show_all(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("ImportData.show-all", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_show_all(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("ImportData.show-all", ())
    }
    pub fn on_option_changed(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("ImportData.option-changed", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_option_changed(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("ImportData.option-changed", ())
    }
    pub fn on_import(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("ImportData.import", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_import(&self) {
        self.0.props().callbacks.call_typed("ImportData.import", ())
    }
    pub fn on_go_to_torrents(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("ImportData.go-to-torrents", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_go_to_torrents(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("ImportData.go-to-torrents", ())
    }
    pub fn on_again(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("ImportData.again", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_again(&self) {
        self.0.props().callbacks.call_typed("ImportData.again", ())
    }
    pub fn on_hide_busy(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("ImportData.hide-busy", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_hide_busy(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("ImportData.hide-busy", ())
    }
}

/// `ui.global::<OptionsData>()`.
pub struct OptionsData<'a>(&'a View);

impl<'a> super::model::Global<'a> for OptionsData<'a> {
    fn get(view: &'a View) -> Self {
        OptionsData(view)
    }
}

impl OptionsData<'_> {
    pub fn set_name(&self, v: SharedString) {
        self.0.props().options_data.name.set(v)
    }
    pub fn get_name(&self) -> SharedString {
        self.0.props().options_data.name.get()
    }
    pub fn set_save_dir(&self, v: SharedString) {
        self.0.props().options_data.save_dir.set(v)
    }
    pub fn get_save_dir(&self) -> SharedString {
        self.0.props().options_data.save_dir.get()
    }
    pub fn set_save_note(&self, v: SharedString) {
        self.0.props().options_data.save_note.set(v)
    }
    pub fn get_save_note(&self) -> SharedString {
        self.0.props().options_data.save_note.get()
    }
    pub fn set_down_on(&self, v: bool) {
        self.0.props().options_data.down_on.set(v)
    }
    pub fn get_down_on(&self) -> bool {
        self.0.props().options_data.down_on.get()
    }
    pub fn set_down_value(&self, v: SharedString) {
        self.0.props().options_data.down_value.set(v)
    }
    pub fn get_down_value(&self) -> SharedString {
        self.0.props().options_data.down_value.get()
    }
    pub fn set_down_unit(&self, v: i32) {
        self.0.props().options_data.down_unit.set(v)
    }
    pub fn get_down_unit(&self) -> i32 {
        self.0.props().options_data.down_unit.get()
    }
    pub fn set_down_pos(&self, v: f32) {
        self.0.props().options_data.down_pos.set(v)
    }
    pub fn get_down_pos(&self) -> f32 {
        self.0.props().options_data.down_pos.get()
    }
    pub fn set_up_on(&self, v: bool) {
        self.0.props().options_data.up_on.set(v)
    }
    pub fn get_up_on(&self) -> bool {
        self.0.props().options_data.up_on.get()
    }
    pub fn set_up_value(&self, v: SharedString) {
        self.0.props().options_data.up_value.set(v)
    }
    pub fn get_up_value(&self) -> SharedString {
        self.0.props().options_data.up_value.get()
    }
    pub fn set_up_unit(&self, v: i32) {
        self.0.props().options_data.up_unit.set(v)
    }
    pub fn get_up_unit(&self) -> i32 {
        self.0.props().options_data.up_unit.get()
    }
    pub fn set_up_pos(&self, v: f32) {
        self.0.props().options_data.up_pos.set(v)
    }
    pub fn get_up_pos(&self) -> f32 {
        self.0.props().options_data.up_pos.get()
    }
    pub fn set_seed_mode(&self, v: i32) {
        self.0.props().options_data.seed_mode.set(v)
    }
    pub fn get_seed_mode(&self) -> i32 {
        self.0.props().options_data.seed_mode.get()
    }
    pub fn set_seed_global(&self, v: SharedString) {
        self.0.props().options_data.seed_global.set(v)
    }
    pub fn get_seed_global(&self) -> SharedString {
        self.0.props().options_data.seed_global.get()
    }
    pub fn set_seed_ratio(&self, v: SharedString) {
        self.0.props().options_data.seed_ratio.set(v)
    }
    pub fn get_seed_ratio(&self) -> SharedString {
        self.0.props().options_data.seed_ratio.get()
    }
    pub fn set_seed_days(&self, v: SharedString) {
        self.0.props().options_data.seed_days.set(v)
    }
    pub fn get_seed_days(&self) -> SharedString {
        self.0.props().options_data.seed_days.get()
    }
    pub fn set_seed_then(&self, v: i32) {
        self.0.props().options_data.seed_then.set(v)
    }
    pub fn get_seed_then(&self) -> i32 {
        self.0.props().options_data.seed_then.get()
    }
    pub fn set_in_order(&self, v: bool) {
        self.0.props().options_data.in_order.set(v)
    }
    pub fn get_in_order(&self) -> bool {
        self.0.props().options_data.in_order.get()
    }
    pub fn on_browse_save_dir(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("OptionsData.browse-save-dir", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_browse_save_dir(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("OptionsData.browse-save-dir", ())
    }
    pub fn on_slider_moved(&self, f: impl Fn(i32, f32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("OptionsData.slider-moved", move |v| {
                let (a0, a1): (i32, f32) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0, a1);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_slider_moved(&self, a0: i32, a1: f32) {
        self.0
            .props()
            .callbacks
            .call_typed("OptionsData.slider-moved", (a0, a1))
    }
    pub fn on_save(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("OptionsData.save", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_save(&self) {
        self.0.props().callbacks.call_typed("OptionsData.save", ())
    }
    pub fn on_cancel(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("OptionsData.cancel", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_cancel(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("OptionsData.cancel", ())
    }
}

/// `ui.global::<SettingsData>()`.
pub struct SettingsData<'a>(&'a View);

impl<'a> super::model::Global<'a> for SettingsData<'a> {
    fn get(view: &'a View) -> Self {
        SettingsData(view)
    }
}

impl SettingsData<'_> {
    pub fn set_cap_pace(&self, v: f32) {
        self.0.props().settings_data.cap_pace.set(v)
    }
    pub fn get_cap_pace(&self) -> f32 {
        self.0.props().settings_data.cap_pace.get()
    }
    pub fn set_cap_resets(&self, v: SharedString) {
        self.0.props().settings_data.cap_resets.set(v)
    }
    pub fn get_cap_resets(&self) -> SharedString {
        self.0.props().settings_data.cap_resets.get()
    }
    pub fn set_cap_pace_label(&self, v: SharedString) {
        self.0.props().settings_data.cap_pace_label.set(v)
    }
    pub fn get_cap_pace_label(&self) -> SharedString {
        self.0.props().settings_data.cap_pace_label.get()
    }
    pub fn on_fav_default(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.fav-default", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_fav_remove(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.fav-remove", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_fav_add(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.fav-add", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_restart_now(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.restart-now", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_open_source(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.open-source", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_open_kofi(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.open-kofi", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_cap_carry_on(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.cap-carry-on", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_open_web(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.open-web", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_skip_schedule(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.skip-schedule", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn set_favorites(&self, v: ModelRc<FavFolder>) {
        self.0.props().settings_data.favorites.set(v)
    }
    pub fn get_favorites(&self) -> ModelRc<FavFolder> {
        self.0.props().settings_data.favorites.get()
    }
    pub fn set_has_kofi(&self, v: bool) {
        self.0.props().settings_data.has_kofi.set(v)
    }
    pub fn get_has_kofi(&self) -> bool {
        self.0.props().settings_data.has_kofi.get()
    }
    pub fn set_needs_restart(&self, v: bool) {
        self.0.props().settings_data.needs_restart.set(v)
    }
    pub fn get_needs_restart(&self) -> bool {
        self.0.props().settings_data.needs_restart.get()
    }
    pub fn set_sched_until(&self, v: SharedString) {
        self.0.props().settings_data.sched_until.set(v)
    }
    pub fn get_sched_until(&self) -> SharedString {
        self.0.props().settings_data.sched_until.get()
    }
    pub fn set_page(&self, v: i32) {
        self.0.props().settings_data.page.set(v)
    }
    pub fn get_page(&self) -> i32 {
        self.0.props().settings_data.page.get()
    }
    pub fn set_search(&self, v: SharedString) {
        self.0.props().settings_data.search.set(v)
    }
    pub fn get_search(&self) -> SharedString {
        self.0.props().settings_data.search.get()
    }
    pub fn set_hits(&self, v: ModelRc<bool>) {
        self.0.props().settings_data.hits.set(v)
    }
    pub fn get_hits(&self) -> ModelRc<bool> {
        self.0.props().settings_data.hits.get()
    }
    pub fn set_cap_on(&self, v: bool) {
        self.0.props().settings_data.cap_on.set(v)
    }
    pub fn get_cap_on(&self) -> bool {
        self.0.props().settings_data.cap_on.get()
    }
    pub fn set_cap_value(&self, v: SharedString) {
        self.0.props().settings_data.cap_value.set(v)
    }
    pub fn get_cap_value(&self) -> SharedString {
        self.0.props().settings_data.cap_value.get()
    }
    pub fn set_cap_unit(&self, v: i32) {
        self.0.props().settings_data.cap_unit.set(v)
    }
    pub fn get_cap_unit(&self) -> i32 {
        self.0.props().settings_data.cap_unit.get()
    }
    pub fn set_cap_action(&self, v: i32) {
        self.0.props().settings_data.cap_action.set(v)
    }
    pub fn get_cap_action(&self) -> i32 {
        self.0.props().settings_data.cap_action.get()
    }
    pub fn set_cap_count_up(&self, v: bool) {
        self.0.props().settings_data.cap_count_up.set(v)
    }
    pub fn get_cap_count_up(&self) -> bool {
        self.0.props().settings_data.cap_count_up.get()
    }
    pub fn set_cap_used(&self, v: SharedString) {
        self.0.props().settings_data.cap_used.set(v)
    }
    pub fn get_cap_used(&self) -> SharedString {
        self.0.props().settings_data.cap_used.get()
    }
    pub fn set_cap_of(&self, v: SharedString) {
        self.0.props().settings_data.cap_of.set(v)
    }
    pub fn get_cap_of(&self) -> SharedString {
        self.0.props().settings_data.cap_of.get()
    }
    pub fn set_cap_first(&self, v: SharedString) {
        self.0.props().settings_data.cap_first.set(v)
    }
    pub fn get_cap_first(&self) -> SharedString {
        self.0.props().settings_data.cap_first.get()
    }
    pub fn set_cap_last(&self, v: SharedString) {
        self.0.props().settings_data.cap_last.set(v)
    }
    pub fn get_cap_last(&self) -> SharedString {
        self.0.props().settings_data.cap_last.get()
    }
    pub fn set_cap_line(&self, v: SharedString) {
        self.0.props().settings_data.cap_line.set(v)
    }
    pub fn get_cap_line(&self) -> SharedString {
        self.0.props().settings_data.cap_line.get()
    }
    pub fn set_cap_down_share(&self, v: f32) {
        self.0.props().settings_data.cap_down_share.set(v)
    }
    pub fn get_cap_down_share(&self) -> f32 {
        self.0.props().settings_data.cap_down_share.get()
    }
    pub fn set_cap_up_share(&self, v: f32) {
        self.0.props().settings_data.cap_up_share.set(v)
    }
    pub fn get_cap_up_share(&self) -> f32 {
        self.0.props().settings_data.cap_up_share.get()
    }
    pub fn set_cap_down_label(&self, v: SharedString) {
        self.0.props().settings_data.cap_down_label.set(v)
    }
    pub fn get_cap_down_label(&self) -> SharedString {
        self.0.props().settings_data.cap_down_label.get()
    }
    pub fn set_cap_up_label(&self, v: SharedString) {
        self.0.props().settings_data.cap_up_label.set(v)
    }
    pub fn get_cap_up_label(&self) -> SharedString {
        self.0.props().settings_data.cap_up_label.get()
    }
    pub fn set_cap_state(&self, v: i32) {
        self.0.props().settings_data.cap_state.set(v)
    }
    pub fn get_cap_state(&self) -> i32 {
        self.0.props().settings_data.cap_state.get()
    }
    pub fn set_days(&self, v: ModelRc<DayBar>) {
        self.0.props().settings_data.days.set(v)
    }
    pub fn get_days(&self) -> ModelRc<DayBar> {
        self.0.props().settings_data.days.get()
    }
    pub fn set_down_on(&self, v: bool) {
        self.0.props().settings_data.down_on.set(v)
    }
    pub fn get_down_on(&self) -> bool {
        self.0.props().settings_data.down_on.get()
    }
    pub fn set_down_value(&self, v: SharedString) {
        self.0.props().settings_data.down_value.set(v)
    }
    pub fn get_down_value(&self) -> SharedString {
        self.0.props().settings_data.down_value.get()
    }
    pub fn set_down_unit(&self, v: i32) {
        self.0.props().settings_data.down_unit.set(v)
    }
    pub fn get_down_unit(&self) -> i32 {
        self.0.props().settings_data.down_unit.get()
    }
    pub fn set_down_pos(&self, v: f32) {
        self.0.props().settings_data.down_pos.set(v)
    }
    pub fn get_down_pos(&self) -> f32 {
        self.0.props().settings_data.down_pos.get()
    }
    pub fn set_down_now(&self, v: SharedString) {
        self.0.props().settings_data.down_now.set(v)
    }
    pub fn get_down_now(&self) -> SharedString {
        self.0.props().settings_data.down_now.get()
    }
    pub fn set_up_on(&self, v: bool) {
        self.0.props().settings_data.up_on.set(v)
    }
    pub fn get_up_on(&self) -> bool {
        self.0.props().settings_data.up_on.get()
    }
    pub fn set_up_value(&self, v: SharedString) {
        self.0.props().settings_data.up_value.set(v)
    }
    pub fn get_up_value(&self) -> SharedString {
        self.0.props().settings_data.up_value.get()
    }
    pub fn set_up_unit(&self, v: i32) {
        self.0.props().settings_data.up_unit.set(v)
    }
    pub fn get_up_unit(&self) -> i32 {
        self.0.props().settings_data.up_unit.get()
    }
    pub fn set_up_pos(&self, v: f32) {
        self.0.props().settings_data.up_pos.set(v)
    }
    pub fn get_up_pos(&self) -> f32 {
        self.0.props().settings_data.up_pos.get()
    }
    pub fn set_up_now(&self, v: SharedString) {
        self.0.props().settings_data.up_now.set(v)
    }
    pub fn get_up_now(&self) -> SharedString {
        self.0.props().settings_data.up_now.get()
    }
    pub fn set_limits_note(&self, v: SharedString) {
        self.0.props().settings_data.limits_note.set(v)
    }
    pub fn get_limits_note(&self) -> SharedString {
        self.0.props().settings_data.limits_note.get()
    }
    pub fn set_sched_on(&self, v: bool) {
        self.0.props().settings_data.sched_on.set(v)
    }
    pub fn get_sched_on(&self) -> bool {
        self.0.props().settings_data.sched_on.get()
    }
    pub fn set_sched_from(&self, v: SharedString) {
        self.0.props().settings_data.sched_from.set(v)
    }
    pub fn get_sched_from(&self) -> SharedString {
        self.0.props().settings_data.sched_from.get()
    }
    pub fn set_sched_to(&self, v: SharedString) {
        self.0.props().settings_data.sched_to.set(v)
    }
    pub fn get_sched_to(&self) -> SharedString {
        self.0.props().settings_data.sched_to.get()
    }
    pub fn set_sched_days(&self, v: ModelRc<bool>) {
        self.0.props().settings_data.sched_days.set(v)
    }
    pub fn get_sched_days(&self) -> ModelRc<bool> {
        self.0.props().settings_data.sched_days.get()
    }
    pub fn set_sched_down(&self, v: SharedString) {
        self.0.props().settings_data.sched_down.set(v)
    }
    pub fn get_sched_down(&self) -> SharedString {
        self.0.props().settings_data.sched_down.get()
    }
    pub fn set_sched_down_unit(&self, v: i32) {
        self.0.props().settings_data.sched_down_unit.set(v)
    }
    pub fn get_sched_down_unit(&self) -> i32 {
        self.0.props().settings_data.sched_down_unit.get()
    }
    pub fn set_sched_up(&self, v: SharedString) {
        self.0.props().settings_data.sched_up.set(v)
    }
    pub fn get_sched_up(&self) -> SharedString {
        self.0.props().settings_data.sched_up.get()
    }
    pub fn set_sched_up_unit(&self, v: i32) {
        self.0.props().settings_data.sched_up_unit.set(v)
    }
    pub fn get_sched_up_unit(&self) -> i32 {
        self.0.props().settings_data.sched_up_unit.get()
    }
    pub fn set_sched_active(&self, v: bool) {
        self.0.props().settings_data.sched_active.set(v)
    }
    pub fn get_sched_active(&self) -> bool {
        self.0.props().settings_data.sched_active.get()
    }
    pub fn set_per_torrent(&self, v: SharedString) {
        self.0.props().settings_data.per_torrent.set(v)
    }
    pub fn get_per_torrent(&self) -> SharedString {
        self.0.props().settings_data.per_torrent.get()
    }
    pub fn set_total(&self, v: SharedString) {
        self.0.props().settings_data.total.set(v)
    }
    pub fn get_total(&self) -> SharedString {
        self.0.props().settings_data.total.get()
    }
    pub fn set_active(&self, v: SharedString) {
        self.0.props().settings_data.active.set(v)
    }
    pub fn get_active(&self) -> SharedString {
        self.0.props().settings_data.active.get()
    }
    pub fn set_folder(&self, v: SharedString) {
        self.0.props().settings_data.folder.set(v)
    }
    pub fn get_folder(&self) -> SharedString {
        self.0.props().settings_data.folder.get()
    }
    pub fn set_separate(&self, v: bool) {
        self.0.props().settings_data.separate.set(v)
    }
    pub fn get_separate(&self) -> bool {
        self.0.props().settings_data.separate.get()
    }
    pub fn set_separate_note(&self, v: SharedString) {
        self.0.props().settings_data.separate_note.set(v)
    }
    pub fn get_separate_note(&self) -> SharedString {
        self.0.props().settings_data.separate_note.get()
    }
    pub fn set_start_now(&self, v: bool) {
        self.0.props().settings_data.start_now.set(v)
    }
    pub fn get_start_now(&self) -> bool {
        self.0.props().settings_data.start_now.get()
    }
    pub fn set_preallocate(&self, v: bool) {
        self.0.props().settings_data.preallocate.set(v)
    }
    pub fn get_preallocate(&self) -> bool {
        self.0.props().settings_data.preallocate.get()
    }
    pub fn set_check_both(&self, v: bool) {
        self.0.props().settings_data.check_both.set(v)
    }
    pub fn get_check_both(&self) -> bool {
        self.0.props().settings_data.check_both.get()
    }
    pub fn set_port(&self, v: SharedString) {
        self.0.props().settings_data.port.set(v)
    }
    pub fn get_port(&self) -> SharedString {
        self.0.props().settings_data.port.get()
    }
    pub fn set_port_state(&self, v: i32) {
        self.0.props().settings_data.port_state.set(v)
    }
    pub fn get_port_state(&self) -> i32 {
        self.0.props().settings_data.port_state.get()
    }
    pub fn set_port_label(&self, v: SharedString) {
        self.0.props().settings_data.port_label.set(v)
    }
    pub fn get_port_label(&self) -> SharedString {
        self.0.props().settings_data.port_label.get()
    }
    pub fn set_port_note(&self, v: SharedString) {
        self.0.props().settings_data.port_note.set(v)
    }
    pub fn get_port_note(&self) -> SharedString {
        self.0.props().settings_data.port_note.get()
    }
    pub fn set_upnp(&self, v: bool) {
        self.0.props().settings_data.upnp.set(v)
    }
    pub fn get_upnp(&self) -> bool {
        self.0.props().settings_data.upnp.get()
    }
    pub fn set_discovery(&self, v: bool) {
        self.0.props().settings_data.discovery.set(v)
    }
    pub fn get_discovery(&self) -> bool {
        self.0.props().settings_data.discovery.get()
    }
    pub fn set_encryption(&self, v: i32) {
        self.0.props().settings_data.encryption.set(v)
    }
    pub fn get_encryption(&self) -> i32 {
        self.0.props().settings_data.encryption.get()
    }
    pub fn set_network_note(&self, v: SharedString) {
        self.0.props().settings_data.network_note.set(v)
    }
    pub fn get_network_note(&self) -> SharedString {
        self.0.props().settings_data.network_note.get()
    }
    pub fn set_seed_ratio(&self, v: SharedString) {
        self.0.props().settings_data.seed_ratio.set(v)
    }
    pub fn get_seed_ratio(&self) -> SharedString {
        self.0.props().settings_data.seed_ratio.get()
    }
    pub fn set_seed_days(&self, v: SharedString) {
        self.0.props().settings_data.seed_days.set(v)
    }
    pub fn get_seed_days(&self) -> SharedString {
        self.0.props().settings_data.seed_days.get()
    }
    pub fn set_seed_then(&self, v: i32) {
        self.0.props().settings_data.seed_then.set(v)
    }
    pub fn get_seed_then(&self) -> i32 {
        self.0.props().settings_data.seed_then.get()
    }
    pub fn set_open_at_login(&self, v: bool) {
        self.0.props().settings_data.open_at_login.set(v)
    }
    pub fn get_open_at_login(&self) -> bool {
        self.0.props().settings_data.open_at_login.get()
    }
    pub fn set_close_to_tray(&self, v: bool) {
        self.0.props().settings_data.close_to_tray.set(v)
    }
    pub fn get_close_to_tray(&self) -> bool {
        self.0.props().settings_data.close_to_tray.get()
    }
    pub fn set_tray_note(&self, v: SharedString) {
        self.0.props().settings_data.tray_note.set(v)
    }
    pub fn get_tray_note(&self) -> SharedString {
        self.0.props().settings_data.tray_note.get()
    }
    pub fn set_handler_is_membrane(&self, v: bool) {
        self.0.props().settings_data.handler_is_membrane.set(v)
    }
    pub fn get_handler_is_membrane(&self) -> bool {
        self.0.props().settings_data.handler_is_membrane.get()
    }
    pub fn set_handler_note(&self, v: SharedString) {
        self.0.props().settings_data.handler_note.set(v)
    }
    pub fn get_handler_note(&self) -> SharedString {
        self.0.props().settings_data.handler_note.get()
    }
    pub fn set_notify_finished(&self, v: bool) {
        self.0.props().settings_data.notify_finished.set(v)
    }
    pub fn get_notify_finished(&self) -> bool {
        self.0.props().settings_data.notify_finished.get()
    }
    pub fn set_theme(&self, v: i32) {
        self.0.props().settings_data.theme.set(v)
    }
    pub fn get_theme(&self) -> i32 {
        self.0.props().settings_data.theme.get()
    }
    pub fn set_interface_size(&self, v: i32) {
        self.0.props().settings_data.interface_size.set(v)
    }
    pub fn get_interface_size(&self) -> i32 {
        self.0.props().settings_data.interface_size.get()
    }
    pub fn set_remote_mode(&self, v: i32) {
        self.0.props().settings_data.remote_mode.set(v)
    }
    pub fn get_remote_mode(&self) -> i32 {
        self.0.props().settings_data.remote_mode.get()
    }
    pub fn set_web_address(&self, v: SharedString) {
        self.0.props().settings_data.web_address.set(v)
    }
    pub fn get_web_address(&self) -> SharedString {
        self.0.props().settings_data.web_address.get()
    }
    pub fn set_web_port(&self, v: SharedString) {
        self.0.props().settings_data.web_port.set(v)
    }
    pub fn get_web_port(&self) -> SharedString {
        self.0.props().settings_data.web_port.get()
    }
    pub fn set_web_password(&self, v: SharedString) {
        self.0.props().settings_data.web_password.set(v)
    }
    pub fn get_web_password(&self) -> SharedString {
        self.0.props().settings_data.web_password.get()
    }
    pub fn set_web_has_password(&self, v: bool) {
        self.0.props().settings_data.web_has_password.set(v)
    }
    pub fn get_web_has_password(&self) -> bool {
        self.0.props().settings_data.web_has_password.get()
    }
    pub fn set_local_only(&self, v: bool) {
        self.0.props().settings_data.local_only.set(v)
    }
    pub fn get_local_only(&self) -> bool {
        self.0.props().settings_data.local_only.get()
    }
    pub fn set_web_state(&self, v: i32) {
        self.0.props().settings_data.web_state.set(v)
    }
    pub fn get_web_state(&self) -> i32 {
        self.0.props().settings_data.web_state.get()
    }
    pub fn set_web_state_label(&self, v: SharedString) {
        self.0.props().settings_data.web_state_label.set(v)
    }
    pub fn get_web_state_label(&self) -> SharedString {
        self.0.props().settings_data.web_state_label.get()
    }
    pub fn set_web_note(&self, v: SharedString) {
        self.0.props().settings_data.web_note.set(v)
    }
    pub fn get_web_note(&self) -> SharedString {
        self.0.props().settings_data.web_note.get()
    }
    pub fn set_computer_name(&self, v: SharedString) {
        self.0.props().settings_data.computer_name.set(v)
    }
    pub fn get_computer_name(&self) -> SharedString {
        self.0.props().settings_data.computer_name.get()
    }
    pub fn set_system_name(&self, v: SharedString) {
        self.0.props().settings_data.system_name.set(v)
    }
    pub fn get_system_name(&self) -> SharedString {
        self.0.props().settings_data.system_name.get()
    }
    pub fn set_allow_control(&self, v: bool) {
        self.0.props().settings_data.allow_control.set(v)
    }
    pub fn get_allow_control(&self) -> bool {
        self.0.props().settings_data.allow_control.get()
    }
    pub fn set_link_port(&self, v: SharedString) {
        self.0.props().settings_data.link_port.set(v)
    }
    pub fn get_link_port(&self) -> SharedString {
        self.0.props().settings_data.link_port.get()
    }
    pub fn set_link_address(&self, v: SharedString) {
        self.0.props().settings_data.link_address.set(v)
    }
    pub fn get_link_address(&self) -> SharedString {
        self.0.props().settings_data.link_address.get()
    }
    pub fn set_link_state(&self, v: i32) {
        self.0.props().settings_data.link_state.set(v)
    }
    pub fn get_link_state(&self) -> i32 {
        self.0.props().settings_data.link_state.get()
    }
    pub fn set_link_state_label(&self, v: SharedString) {
        self.0.props().settings_data.link_state_label.set(v)
    }
    pub fn get_link_state_label(&self) -> SharedString {
        self.0.props().settings_data.link_state_label.get()
    }
    pub fn set_link_note(&self, v: SharedString) {
        self.0.props().settings_data.link_note.set(v)
    }
    pub fn get_link_note(&self) -> SharedString {
        self.0.props().settings_data.link_note.get()
    }
    pub fn set_pairing_code(&self, v: SharedString) {
        self.0.props().settings_data.pairing_code.set(v)
    }
    pub fn get_pairing_code(&self) -> SharedString {
        self.0.props().settings_data.pairing_code.get()
    }
    pub fn set_pairing_note(&self, v: SharedString) {
        self.0.props().settings_data.pairing_note.set(v)
    }
    pub fn get_pairing_note(&self) -> SharedString {
        self.0.props().settings_data.pairing_note.get()
    }
    pub fn set_controllers(&self, v: ModelRc<ControllerRow>) {
        self.0.props().settings_data.controllers.set(v)
    }
    pub fn get_controllers(&self) -> ModelRc<ControllerRow> {
        self.0.props().settings_data.controllers.get()
    }
    pub fn set_remotes(&self, v: ModelRc<ControllerRow>) {
        self.0.props().settings_data.remotes.set(v)
    }
    pub fn get_remotes(&self) -> ModelRc<ControllerRow> {
        self.0.props().settings_data.remotes.get()
    }
    pub fn set_pair_address(&self, v: SharedString) {
        self.0.props().settings_data.pair_address.set(v)
    }
    pub fn get_pair_address(&self) -> SharedString {
        self.0.props().settings_data.pair_address.get()
    }
    pub fn set_pair_code(&self, v: SharedString) {
        self.0.props().settings_data.pair_code.set(v)
    }
    pub fn get_pair_code(&self) -> SharedString {
        self.0.props().settings_data.pair_code.get()
    }
    pub fn set_pair_note(&self, v: SharedString) {
        self.0.props().settings_data.pair_note.set(v)
    }
    pub fn get_pair_note(&self) -> SharedString {
        self.0.props().settings_data.pair_note.get()
    }
    pub fn set_pair_busy(&self, v: bool) {
        self.0.props().settings_data.pair_busy.set(v)
    }
    pub fn get_pair_busy(&self) -> bool {
        self.0.props().settings_data.pair_busy.get()
    }
    pub fn set_licenses(&self, v: ModelRc<LicenseLine>) {
        self.0.props().settings_data.licenses.set(v)
    }
    pub fn get_licenses(&self) -> ModelRc<LicenseLine> {
        self.0.props().settings_data.licenses.get()
    }
    pub fn set_version(&self, v: SharedString) {
        self.0.props().settings_data.version.set(v)
    }
    pub fn get_version(&self) -> SharedString {
        self.0.props().settings_data.version.get()
    }
    pub fn set_settings_file(&self, v: SharedString) {
        self.0.props().settings_data.settings_file.set(v)
    }
    pub fn get_settings_file(&self) -> SharedString {
        self.0.props().settings_data.settings_file.get()
    }
    pub fn set_state_folder(&self, v: SharedString) {
        self.0.props().settings_data.state_folder.set(v)
    }
    pub fn get_state_folder(&self) -> SharedString {
        self.0.props().settings_data.state_folder.get()
    }
    pub fn set_licenses_file(&self, v: SharedString) {
        self.0.props().settings_data.licenses_file.set(v)
    }
    pub fn get_licenses_file(&self) -> SharedString {
        self.0.props().settings_data.licenses_file.get()
    }
    pub fn on_search_edited(&self, f: impl Fn(SharedString) + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.search-edited", move |v| {
                let (a0,): (SharedString,) =
                    serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_search_edited(&self, a0: SharedString) {
        self.0
            .props()
            .callbacks
            .call_typed("SettingsData.search-edited", (a0,))
    }
    pub fn on_toggle_day(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.toggle-day", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_toggle_day(&self, a0: i32) {
        self.0
            .props()
            .callbacks
            .call_typed("SettingsData.toggle-day", (a0,))
    }
    pub fn on_change_folder(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.change-folder", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_change_folder(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("SettingsData.change-folder", ())
    }
    pub fn on_use_membrane(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.use-membrane", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_use_membrane(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("SettingsData.use-membrane", ())
    }
    pub fn on_set_web_password(&self, f: impl Fn(SharedString) + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.set-web-password", move |v| {
                let (a0,): (SharedString,) =
                    serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_set_web_password(&self, a0: SharedString) {
        self.0
            .props()
            .callbacks
            .call_typed("SettingsData.set-web-password", (a0,))
    }
    pub fn on_show_pairing_code(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.show-pairing-code", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_show_pairing_code(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("SettingsData.show-pairing-code", ())
    }
    pub fn on_cancel_pairing(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.cancel-pairing", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_cancel_pairing(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("SettingsData.cancel-pairing", ())
    }
    pub fn on_forget_controller(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.forget-controller", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_forget_controller(&self, a0: i32) {
        self.0
            .props()
            .callbacks
            .call_typed("SettingsData.forget-controller", (a0,))
    }
    pub fn on_pair_remote(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.pair-remote", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_pair_remote(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("SettingsData.pair-remote", ())
    }
    pub fn on_forget_remote(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.forget-remote", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_forget_remote(&self, a0: i32) {
        self.0
            .props()
            .callbacks
            .call_typed("SettingsData.forget-remote", (a0,))
    }
    pub fn on_open_settings_folder(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.open-settings-folder", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_open_settings_folder(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("SettingsData.open-settings-folder", ())
    }
    pub fn on_open_state_folder(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.open-state-folder", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_open_state_folder(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("SettingsData.open-state-folder", ())
    }
    pub fn on_open_licenses(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.open-licenses", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn on_changed(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.changed", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_changed(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("SettingsData.changed", ())
    }
    pub fn on_commit(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.commit", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_commit(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("SettingsData.commit", ())
    }
    pub fn on_slider_moved(&self, f: impl Fn(i32, f32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("SettingsData.slider-moved", move |v| {
                let (a0, a1): (i32, f32) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0, a1);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_slider_moved(&self, a0: i32, a1: f32) {
        self.0
            .props()
            .callbacks
            .call_typed("SettingsData.slider-moved", (a0, a1))
    }
}

/// `ui.global::<StatsData>()`.
pub struct StatsData<'a>(&'a View);

impl<'a> super::model::Global<'a> for StatsData<'a> {
    fn get(view: &'a View) -> Self {
        StatsData(view)
    }
}

impl StatsData<'_> {
    pub fn set_month_title(&self, v: SharedString) {
        self.0.props().stats_data.month_title.set(v)
    }
    pub fn get_month_title(&self) -> SharedString {
        self.0.props().stats_data.month_title.get()
    }
    pub fn set_can_prev(&self, v: bool) {
        self.0.props().stats_data.can_prev.set(v)
    }
    pub fn get_can_prev(&self) -> bool {
        self.0.props().stats_data.can_prev.get()
    }
    pub fn set_can_next(&self, v: bool) {
        self.0.props().stats_data.can_next.set(v)
    }
    pub fn get_can_next(&self) -> bool {
        self.0.props().stats_data.can_next.get()
    }
    pub fn set_current(&self, v: bool) {
        self.0.props().stats_data.current.set(v)
    }
    pub fn get_current(&self) -> bool {
        self.0.props().stats_data.current.get()
    }
    pub fn set_down(&self, v: SharedString) {
        self.0.props().stats_data.down.set(v)
    }
    pub fn get_down(&self) -> SharedString {
        self.0.props().stats_data.down.get()
    }
    pub fn set_down_sub(&self, v: SharedString) {
        self.0.props().stats_data.down_sub.set(v)
    }
    pub fn get_down_sub(&self) -> SharedString {
        self.0.props().stats_data.down_sub.get()
    }
    pub fn set_up(&self, v: SharedString) {
        self.0.props().stats_data.up.set(v)
    }
    pub fn get_up(&self) -> SharedString {
        self.0.props().stats_data.up.get()
    }
    pub fn set_up_sub(&self, v: SharedString) {
        self.0.props().stats_data.up_sub.set(v)
    }
    pub fn get_up_sub(&self) -> SharedString {
        self.0.props().stats_data.up_sub.get()
    }
    pub fn set_ratio(&self, v: SharedString) {
        self.0.props().stats_data.ratio.set(v)
    }
    pub fn get_ratio(&self) -> SharedString {
        self.0.props().stats_data.ratio.get()
    }
    pub fn set_busiest(&self, v: SharedString) {
        self.0.props().stats_data.busiest.set(v)
    }
    pub fn get_busiest(&self) -> SharedString {
        self.0.props().stats_data.busiest.get()
    }
    pub fn set_busiest_sub(&self, v: SharedString) {
        self.0.props().stats_data.busiest_sub.set(v)
    }
    pub fn get_busiest_sub(&self) -> SharedString {
        self.0.props().stats_data.busiest_sub.get()
    }
    pub fn set_days(&self, v: ModelRc<StatBar>) {
        self.0.props().stats_data.days.set(v)
    }
    pub fn get_days(&self) -> ModelRc<StatBar> {
        self.0.props().stats_data.days.get()
    }
    pub fn set_day_ticks(&self, v: ModelRc<SharedString>) {
        self.0.props().stats_data.day_ticks.set(v)
    }
    pub fn get_day_ticks(&self) -> ModelRc<SharedString> {
        self.0.props().stats_data.day_ticks.get()
    }
    pub fn set_cap_line(&self, v: SharedString) {
        self.0.props().stats_data.cap_line.set(v)
    }
    pub fn get_cap_line(&self) -> SharedString {
        self.0.props().stats_data.cap_line.get()
    }
    pub fn set_cap_on(&self, v: bool) {
        self.0.props().stats_data.cap_on.set(v)
    }
    pub fn get_cap_on(&self) -> bool {
        self.0.props().stats_data.cap_on.get()
    }
    pub fn set_total(&self, v: impl Into<SharedString>) {
        self.0.props().stats_data.total.set(v.into())
    }
    pub fn set_total_note(&self, v: impl Into<SharedString>) {
        self.0.props().stats_data.total_note.set(v.into())
    }
    pub fn set_cap_down(&self, v: f32) {
        self.0.props().stats_data.cap_down.set(v)
    }
    pub fn set_cap_up(&self, v: f32) {
        self.0.props().stats_data.cap_up.set(v)
    }
    pub fn set_cap_pace(&self, v: f32) {
        self.0.props().stats_data.cap_pace.set(v)
    }
    pub fn set_cap_counts_up(&self, v: bool) {
        self.0.props().stats_data.cap_counts_up.set(v)
    }
    pub fn set_pace(&self, v: impl Into<SharedString>) {
        self.0.props().stats_data.pace.set(v.into())
    }
    pub fn set_cap_note(&self, v: impl Into<SharedString>) {
        self.0.props().stats_data.cap_note.set(v.into())
    }
    pub fn set_range(&self, v: i32) {
        self.0.props().stats_data.range.set(v)
    }
    pub fn get_range(&self) -> i32 {
        self.0.props().stats_data.range.get()
    }
    pub fn set_months(&self, v: ModelRc<StatBar>) {
        self.0.props().stats_data.months.set(v)
    }
    pub fn get_months(&self) -> ModelRc<StatBar> {
        self.0.props().stats_data.months.get()
    }
    pub fn set_month_ticks(&self, v: ModelRc<SharedString>) {
        self.0.props().stats_data.month_ticks.set(v)
    }
    pub fn get_month_ticks(&self) -> ModelRc<SharedString> {
        self.0.props().stats_data.month_ticks.get()
    }
    pub fn set_month_cap(&self, v: f32) {
        self.0.props().stats_data.month_cap.set(v)
    }
    pub fn get_month_cap(&self) -> f32 {
        self.0.props().stats_data.month_cap.get()
    }
    pub fn set_month_cap_label(&self, v: SharedString) {
        self.0.props().stats_data.month_cap_label.set(v)
    }
    pub fn get_month_cap_label(&self) -> SharedString {
        self.0.props().stats_data.month_cap_label.get()
    }
    pub fn set_not_counted(&self, v: i32) {
        self.0.props().stats_data.not_counted.set(v)
    }
    pub fn get_not_counted(&self) -> i32 {
        self.0.props().stats_data.not_counted.get()
    }
    pub fn set_has_past(&self, v: bool) {
        self.0.props().stats_data.has_past.set(v)
    }
    pub fn get_has_past(&self) -> bool {
        self.0.props().stats_data.has_past.get()
    }
    pub fn set_past_note(&self, v: SharedString) {
        self.0.props().stats_data.past_note.set(v)
    }
    pub fn get_past_note(&self) -> SharedString {
        self.0.props().stats_data.past_note.get()
    }
    pub fn set_since_note(&self, v: SharedString) {
        self.0.props().stats_data.since_note.set(v)
    }
    pub fn get_since_note(&self) -> SharedString {
        self.0.props().stats_data.since_note.get()
    }
    pub fn set_all_down(&self, v: SharedString) {
        self.0.props().stats_data.all_down.set(v)
    }
    pub fn get_all_down(&self) -> SharedString {
        self.0.props().stats_data.all_down.get()
    }
    pub fn set_all_up(&self, v: SharedString) {
        self.0.props().stats_data.all_up.set(v)
    }
    pub fn get_all_up(&self) -> SharedString {
        self.0.props().stats_data.all_up.get()
    }
    pub fn set_all_ratio(&self, v: SharedString) {
        self.0.props().stats_data.all_ratio.set(v)
    }
    pub fn get_all_ratio(&self) -> SharedString {
        self.0.props().stats_data.all_ratio.get()
    }
    pub fn set_all_added(&self, v: SharedString) {
        self.0.props().stats_data.all_added.set(v)
    }
    pub fn get_all_added(&self) -> SharedString {
        self.0.props().stats_data.all_added.get()
    }
    pub fn set_all_finished(&self, v: SharedString) {
        self.0.props().stats_data.all_finished.set(v)
    }
    pub fn get_all_finished(&self) -> SharedString {
        self.0.props().stats_data.all_finished.get()
    }
    pub fn set_all_since(&self, v: SharedString) {
        self.0.props().stats_data.all_since.set(v)
    }
    pub fn get_all_since(&self) -> SharedString {
        self.0.props().stats_data.all_since.get()
    }
    pub fn set_top_by(&self, v: i32) {
        self.0.props().stats_data.top_by.set(v)
    }
    pub fn get_top_by(&self) -> i32 {
        self.0.props().stats_data.top_by.get()
    }
    pub fn set_top(&self, v: ModelRc<TopRow>) {
        self.0.props().stats_data.top.set(v)
    }
    pub fn get_top(&self) -> ModelRc<TopRow> {
        self.0.props().stats_data.top.get()
    }
    pub fn on_step(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("StatsData.step", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_step(&self, a0: i32) {
        self.0.props().callbacks.call_typed("StatsData.step", (a0,))
    }
    pub fn on_pick_month(&self, f: impl Fn(i32) + 'static) {
        self.0
            .props()
            .callbacks
            .register("StatsData.pick-month", move |v| {
                let (a0,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_pick_month(&self, a0: i32) {
        self.0
            .props()
            .callbacks
            .call_typed("StatsData.pick-month", (a0,))
    }
    pub fn on_changed(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("StatsData.changed", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_changed(&self) {
        self.0.props().callbacks.call_typed("StatsData.changed", ())
    }
    pub fn on_cap_settings(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("StatsData.cap-settings", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_cap_settings(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("StatsData.cap-settings", ())
    }
}

/// `ui.global::<Tokens>()`.
pub struct Tokens<'a>(&'a View);

impl<'a> super::model::Global<'a> for Tokens<'a> {
    fn get(view: &'a View) -> Self {
        Tokens(view)
    }
}

impl Tokens<'_> {
    pub fn set_logo(&self, v: Image) {
        self.0.props().tokens.logo.set(v)
    }
    pub fn get_logo(&self) -> Image {
        self.0.props().tokens.logo.get()
    }
    pub fn set_mark(&self, v: Image) {
        self.0.props().tokens.mark.set(v)
    }
    pub fn get_mark(&self) -> Image {
        self.0.props().tokens.mark.get()
    }
    pub fn set_mark_large(&self, v: Image) {
        self.0.props().tokens.mark_large.set(v)
    }
    pub fn get_mark_large(&self) -> Image {
        self.0.props().tokens.mark_large.get()
    }
    pub fn set_mark_white(&self, v: Image) {
        self.0.props().tokens.mark_white.set(v)
    }
    pub fn get_mark_white(&self) -> Image {
        self.0.props().tokens.mark_white.get()
    }
    pub fn set_mark_large_white(&self, v: Image) {
        self.0.props().tokens.mark_large_white.set(v)
    }
    pub fn get_mark_large_white(&self) -> Image {
        self.0.props().tokens.mark_large_white.get()
    }
    pub fn set_theme(&self, v: i32) {
        self.0.props().tokens.theme.set(v)
    }
    pub fn get_theme(&self) -> i32 {
        self.0.props().tokens.theme.get()
    }
    pub fn set_down(&self, v: Color) {
        self.0.props().tokens.down.set(v)
    }
    pub fn get_down(&self) -> Color {
        self.0.props().tokens.down.get()
    }
    pub fn set_up(&self, v: Color) {
        self.0.props().tokens.up.set(v)
    }
    pub fn get_up(&self) -> Color {
        self.0.props().tokens.up.get()
    }
    pub fn set_rare_ink(&self, v: Color) {
        self.0.props().tokens.rare_ink.set(v)
    }
    pub fn get_rare_ink(&self) -> Color {
        self.0.props().tokens.rare_ink.get()
    }
}

/// `ui.global::<UpdateData>()`.
pub struct UpdateData<'a>(&'a View);

impl<'a> super::model::Global<'a> for UpdateData<'a> {
    fn get(view: &'a View) -> Self {
        UpdateData(view)
    }
}

impl UpdateData<'_> {
    pub fn set_phase(&self, v: i32) {
        self.0.props().update_data.phase.set(v)
    }
    pub fn get_phase(&self) -> i32 {
        self.0.props().update_data.phase.get()
    }
    pub fn set_kind(&self, v: i32) {
        self.0.props().update_data.kind.set(v)
    }
    pub fn get_kind(&self) -> i32 {
        self.0.props().update_data.kind.get()
    }
    pub fn set_version(&self, v: SharedString) {
        self.0.props().update_data.version.set(v)
    }
    pub fn get_version(&self) -> SharedString {
        self.0.props().update_data.version.get()
    }
    pub fn set_progress(&self, v: f32) {
        self.0.props().update_data.progress.set(v)
    }
    pub fn get_progress(&self) -> f32 {
        self.0.props().update_data.progress.get()
    }
    pub fn set_checking(&self, v: bool) {
        self.0.props().update_data.checking.set(v)
    }
    pub fn get_checking(&self) -> bool {
        self.0.props().update_data.checking.get()
    }
    pub fn set_card_hidden(&self, v: bool) {
        self.0.props().update_data.card_hidden.set(v)
    }
    pub fn get_card_hidden(&self) -> bool {
        self.0.props().update_data.card_hidden.get()
    }
    pub fn set_card_title(&self, v: SharedString) {
        self.0.props().update_data.card_title.set(v)
    }
    pub fn get_card_title(&self) -> SharedString {
        self.0.props().update_data.card_title.get()
    }
    pub fn set_card_text(&self, v: SharedString) {
        self.0.props().update_data.card_text.set(v)
    }
    pub fn get_card_text(&self) -> SharedString {
        self.0.props().update_data.card_text.get()
    }
    pub fn set_card_button(&self, v: SharedString) {
        self.0.props().update_data.card_button.set(v)
    }
    pub fn get_card_button(&self) -> SharedString {
        self.0.props().update_data.card_button.get()
    }
    pub fn set_dialog_open(&self, v: bool) {
        self.0.props().update_data.dialog_open.set(v)
    }
    pub fn get_dialog_open(&self) -> bool {
        self.0.props().update_data.dialog_open.get()
    }
    pub fn set_dialog_sub(&self, v: SharedString) {
        self.0.props().update_data.dialog_sub.set(v)
    }
    pub fn get_dialog_sub(&self) -> SharedString {
        self.0.props().update_data.dialog_sub.get()
    }
    pub fn set_notes(&self, v: ModelRc<SharedString>) {
        self.0.props().update_data.notes.set(v)
    }
    pub fn get_notes(&self) -> ModelRc<SharedString> {
        self.0.props().update_data.notes.get()
    }
    pub fn set_size_text(&self, v: SharedString) {
        self.0.props().update_data.size_text.set(v)
    }
    pub fn get_size_text(&self) -> SharedString {
        self.0.props().update_data.size_text.get()
    }
    pub fn set_trust_text(&self, v: SharedString) {
        self.0.props().update_data.trust_text.set(v)
    }
    pub fn get_trust_text(&self) -> SharedString {
        self.0.props().update_data.trust_text.get()
    }
    pub fn set_how_text(&self, v: SharedString) {
        self.0.props().update_data.how_text.set(v)
    }
    pub fn get_how_text(&self) -> SharedString {
        self.0.props().update_data.how_text.get()
    }
    pub fn set_later_text(&self, v: SharedString) {
        self.0.props().update_data.later_text.set(v)
    }
    pub fn get_later_text(&self) -> SharedString {
        self.0.props().update_data.later_text.get()
    }
    pub fn set_go_text(&self, v: SharedString) {
        self.0.props().update_data.go_text.set(v)
    }
    pub fn get_go_text(&self) -> SharedString {
        self.0.props().update_data.go_text.get()
    }
    pub fn set_steps(&self, v: ModelRc<SharedString>) {
        self.0.props().update_data.steps.set(v)
    }
    pub fn get_steps(&self) -> ModelRc<SharedString> {
        self.0.props().update_data.steps.get()
    }
    pub fn set_step(&self, v: i32) {
        self.0.props().update_data.step.set(v)
    }
    pub fn get_step(&self) -> i32 {
        self.0.props().update_data.step.get()
    }
    pub fn set_status_title(&self, v: SharedString) {
        self.0.props().update_data.status_title.set(v)
    }
    pub fn get_status_title(&self) -> SharedString {
        self.0.props().update_data.status_title.get()
    }
    pub fn set_status_text(&self, v: SharedString) {
        self.0.props().update_data.status_text.set(v)
    }
    pub fn get_status_text(&self) -> SharedString {
        self.0.props().update_data.status_text.get()
    }
    pub fn set_check_on(&self, v: bool) {
        self.0.props().update_data.check_on.set(v)
    }
    pub fn get_check_on(&self) -> bool {
        self.0.props().update_data.check_on.get()
    }
    pub fn set_when(&self, v: i32) {
        self.0.props().update_data.when.set(v)
    }
    pub fn get_when(&self) -> i32 {
        self.0.props().update_data.when.get()
    }
    pub fn set_apt_source(&self, v: i32) {
        self.0.props().update_data.apt_source.set(v)
    }
    pub fn get_apt_source(&self) -> i32 {
        self.0.props().update_data.apt_source.get()
    }
    pub fn set_apt_busy(&self, v: bool) {
        self.0.props().update_data.apt_busy.set(v)
    }
    pub fn get_apt_busy(&self) -> bool {
        self.0.props().update_data.apt_busy.get()
    }
    pub fn on_go(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("UpdateData.go", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_go(&self) {
        self.0.props().callbacks.call_typed("UpdateData.go", ())
    }
    pub fn on_later(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("UpdateData.later", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_later(&self) {
        self.0.props().callbacks.call_typed("UpdateData.later", ())
    }
    pub fn on_skip(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("UpdateData.skip", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_skip(&self) {
        self.0.props().callbacks.call_typed("UpdateData.skip", ())
    }
    pub fn on_check_now(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("UpdateData.check-now", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_check_now(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("UpdateData.check-now", ())
    }
    pub fn on_open_page(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("UpdateData.open-page", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_open_page(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("UpdateData.open-page", ())
    }
    pub fn on_dismiss(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("UpdateData.dismiss", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_dismiss(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("UpdateData.dismiss", ())
    }
    pub fn on_settings_changed(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("UpdateData.settings-changed", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_settings_changed(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("UpdateData.settings-changed", ())
    }
    pub fn on_set_apt_source(&self, f: impl Fn(bool) + 'static) {
        self.0
            .props()
            .callbacks
            .register("UpdateData.set-apt-source", move |v| {
                let (a0,): (bool,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f(a0);
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_set_apt_source(&self, a0: bool) {
        self.0
            .props()
            .callbacks
            .call_typed("UpdateData.set-apt-source", (a0,))
    }
}

/// `ui.global::<WelcomeData>()`.
pub struct WelcomeData<'a>(&'a View);

impl<'a> super::model::Global<'a> for WelcomeData<'a> {
    fn get(view: &'a View) -> Self {
        WelcomeData(view)
    }
}

impl WelcomeData<'_> {
    pub fn set_open(&self, v: bool) {
        self.0.props().welcome_data.open.set(v)
    }
    pub fn get_open(&self) -> bool {
        self.0.props().welcome_data.open.get()
    }
    pub fn set_folder(&self, v: SharedString) {
        self.0.props().welcome_data.folder.set(v)
    }
    pub fn get_folder(&self) -> SharedString {
        self.0.props().welcome_data.folder.get()
    }
    pub fn set_found(&self, v: bool) {
        self.0.props().welcome_data.found.set(v)
    }
    pub fn get_found(&self) -> bool {
        self.0.props().welcome_data.found.get()
    }
    pub fn set_client(&self, v: i32) {
        self.0.props().welcome_data.client.set(v)
    }
    pub fn get_client(&self) -> i32 {
        self.0.props().welcome_data.client.get()
    }
    pub fn set_found_title(&self, v: SharedString) {
        self.0.props().welcome_data.found_title.set(v)
    }
    pub fn get_found_title(&self) -> SharedString {
        self.0.props().welcome_data.found_title.get()
    }
    pub fn set_found_hint(&self, v: SharedString) {
        self.0.props().welcome_data.found_hint.set(v)
    }
    pub fn get_found_hint(&self) -> SharedString {
        self.0.props().welcome_data.found_hint.get()
    }
    pub fn set_bring(&self, v: i32) {
        self.0.props().welcome_data.bring.set(v)
    }
    pub fn get_bring(&self) -> i32 {
        self.0.props().welcome_data.bring.get()
    }
    pub fn set_handler_on(&self, v: bool) {
        self.0.props().welcome_data.handler_on.set(v)
    }
    pub fn get_handler_on(&self) -> bool {
        self.0.props().welcome_data.handler_on.get()
    }
    pub fn set_handler_hint(&self, v: SharedString) {
        self.0.props().welcome_data.handler_hint.set(v)
    }
    pub fn get_handler_hint(&self) -> SharedString {
        self.0.props().welcome_data.handler_hint.get()
    }
    pub fn set_down(&self, v: SharedString) {
        self.0.props().welcome_data.down.set(v)
    }
    pub fn get_down(&self) -> SharedString {
        self.0.props().welcome_data.down.get()
    }
    pub fn set_up(&self, v: SharedString) {
        self.0.props().welcome_data.up.set(v)
    }
    pub fn get_up(&self) -> SharedString {
        self.0.props().welcome_data.up.get()
    }
    pub fn set_scale_hint(&self, v: SharedString) {
        self.0.props().welcome_data.scale_hint.set(v)
    }
    pub fn get_scale_hint(&self) -> SharedString {
        self.0.props().welcome_data.scale_hint.get()
    }
    pub fn set_size_at_start(&self, v: i32) {
        self.0.props().welcome_data.size_at_start.set(v)
    }
    pub fn get_size_at_start(&self) -> i32 {
        self.0.props().welcome_data.size_at_start.get()
    }
    pub fn set_skip_note(&self, v: SharedString) {
        self.0.props().welcome_data.skip_note.set(v)
    }
    pub fn get_skip_note(&self) -> SharedString {
        self.0.props().welcome_data.skip_note.get()
    }
    pub fn on_limits_edited(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("WelcomeData.limits-edited", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_limits_edited(&self) {
        self.0
            .props()
            .callbacks
            .call_typed("WelcomeData.limits-edited", ())
    }
    pub fn on_start(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("WelcomeData.start", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_start(&self) {
        self.0.props().callbacks.call_typed("WelcomeData.start", ())
    }
    pub fn on_skip(&self, f: impl Fn() + 'static) {
        self.0
            .props()
            .callbacks
            .register("WelcomeData.skip", move |v| {
                let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
                {
                    f();
                    serde_json::to_value(())
                }
                .map_err(|e| e.to_string())
            });
    }
    pub fn invoke_skip(&self) {
        self.0.props().callbacks.call_typed("WelcomeData.skip", ())
    }
}
