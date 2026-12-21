//! Moves settings between `settings::Settings` and the settings pages (`SettingsData`),
//! and fills in the live parts: data used this month, current speeds, the port check.

use crate::view::{ModelRc, SharedString, VecModel};
use chrono::{Datelike, NaiveDate};
use std::rc::Rc;

use crate::{
    AppWindow, DayBar, LicenseLine, SettingsData, format,
    settings::{
        self, CapAction, CapUnit, Encryption, Rate, RateUnit, RemoteMode, SeedAction, Settings,
        Theme, number, parse_clock, parse_number,
    },
    usage::{self, Month},
};

pub struct SettingsView {
    days: Rc<VecModel<DayBar>>,
    sched_days: Rc<VecModel<bool>>,
    hits: Rc<VecModel<bool>>,
}

/// The settings page a search group is on: 0 Speed & data, 1 General, 2 Remote, 3 Import,
/// 4 About.
fn page_of(group: usize) -> usize {
    match group {
        0..=4 => 0,
        5..=8 => 1,
        9..=10 => 2,
        13 => 3,
        11 => 4,
        _ => 5,
    }
}

/// Words each group answers to in the settings search, by number (a section's `groups` in
/// ui/src/main/settings; the speed limits group answers to both 1 and 2).
const TILE_WORDS: [&str; 15] = [
    "monthly data cap usage month limit pause slow notify count uploads warn",
    "download limit speed cap rate",
    "upload limit speed cap rate",
    "scheduled limits schedule hours days working time night alternative",
    "connections peers per torrent total active downloads queue at once",
    "favourite favorite folders heart default downloads save folder location unfinished incomplete separate start right away paused pre-allocate preallocate disk space hybrid v2 hashes check both sha-1 sha-256 verify",
    "network listening port upnp router dht peer exchange pex local discovery lsd encryption",
    "seeding ratio days stop seed pause remove goal",
    "app open at login startup autostart close to tray notify notification finished theme dark light appearance interface size scale scaling zoom dpi magnet links torrent files default handler association",
    "remote mode how membrane runs standalone linked web interface webui web ui browser server control another computer",
    "linked pair pairing remote control another computer name code password sign in web interface webui browser server address port network",
    "import qbittorrent transmission move migrate switch bring over other app client torrents fastresume resume",
    "about version updates update check release notes source code ko-fi kofi support licenses licence tauri svelte funnel sans roboto mono fonts credits files folder settings data usage",
    "feeds feed rss atom rules automatic auto download check every refresh interval keep items articles per check notify subscriptions",
    "watched folders watch monitor monitored folder automatic auto add incoming drop torrent files magnet files network drives shares ask first many at once notify",
];

impl SettingsView {
    pub fn new(ui: &AppWindow) -> Self {
        let v = Self {
            days: Rc::new(VecModel::default()),
            sched_days: Rc::new(VecModel::default()),
            hits: Rc::new(VecModel::from(vec![true; TILE_WORDS.len()])),
        };
        let d = ui.global::<SettingsData>();
        d.set_days(ModelRc::from(v.days.clone()));
        d.set_sched_days(ModelRc::from(v.sched_days.clone()));
        d.set_hits(ModelRc::from(v.hits.clone()));
        d.set_version(env!("CARGO_PKG_VERSION").into());
        // The engine shows its major.minor version only.
        let version = env!("CARGO_PKG_VERSION");
        let engine = format!(
            "Membrane engine {}",
            version
                .rsplit_once('.')
                .map_or(version, |(major_minor, _)| major_minor)
        );
        let lines = [
            (engine.as_str(), "MIT or Apache-2.0", "The torrent engine"),
            ("Tauri 2", "MIT or Apache-2.0", "The window"),
            ("Svelte 5", "MIT", "The window's interface"),
            ("Funnel Sans", "SIL OFL 1.1", "The font"),
            (
                "Roboto Mono",
                "SIL OFL 1.1",
                "The font for the info hash and pairing codes",
            ),
            ("flag-icons 7.6", "MIT", "Country flags in the Peers tab"),
            ("ip-location-db", "PDDL 1.0", "Which country a peer is in"),
            (
                "Rust crates",
                "MIT / Apache-2.0",
                "Everything else Membrane is built from",
            ),
        ];
        d.set_licenses(ModelRc::new(VecModel::from(
            lines
                .iter()
                .map(|(n, l, note)| LicenseLine {
                    name: (*n).into(),
                    license: (*l).into(),
                    note: (*note).into(),
                })
                .collect::<Vec<_>>(),
        )));
        v
    }

    /// Show every setting as stored.
    pub fn push(&self, ui: &AppWindow, s: &Settings, folder: &std::path::Path) {
        let d = ui.global::<SettingsData>();
        d.set_cap_on(s.cap.on);
        d.set_cap_value(number(s.cap.value));
        d.set_cap_unit(match s.cap.unit {
            CapUnit::Gb => 0,
            CapUnit::Tb => 1,
        });
        d.set_cap_action(match s.cap.action {
            CapAction::Pause => 0,
            CapAction::Slow => 1,
            CapAction::Notify => 2,
        });
        d.set_cap_count_up(s.cap.count_uploads);

        d.set_down_on(s.speed.down_on);
        d.set_down_value(number(s.speed.down.value));
        d.set_down_unit(unit_index(s.speed.down.unit));
        d.set_down_pos(slider_pos(s.speed.down));
        d.set_up_on(s.speed.up_on);
        d.set_up_value(number(s.speed.up.value));
        d.set_up_unit(unit_index(s.speed.up.unit));
        d.set_up_pos(slider_pos(s.speed.up));

        d.set_sched_on(s.schedule.on);
        d.set_sched_from(settings::clock(s.schedule.from));
        d.set_sched_to(settings::clock(s.schedule.to));
        crate::sync_model(&self.sched_days, s.schedule.days.to_vec());
        d.set_sched_down(number(s.schedule.down.value));
        d.set_sched_down_unit(unit_index(s.schedule.down.unit));
        d.set_sched_up(number(s.schedule.up.value));
        d.set_sched_up_unit(unit_index(s.schedule.up.unit));

        d.set_per_torrent(s.connections.per_torrent.to_string());
        d.set_total(s.connections.total.to_string());
        d.set_active(s.connections.active_downloads.to_string());

        d.set_folder(folder.display().to_string());
        d.set_separate(s.downloads.separate_unfinished);
        d.set_separate_note(format!(
            "Kept in {} until complete, then moved",
            s.downloads.unfinished_folder(folder).display()
        ));
        d.set_start_now(s.downloads.start_now);
        d.set_preallocate(s.downloads.preallocate);
        d.set_check_both(s.downloads.check_both_hashes);

        d.set_port(if s.network.port == 0 {
            SharedString::new()
        } else {
            s.network.port.to_string()
        });
        d.set_upnp(s.network.upnp);
        d.set_discovery(s.network.discovery);
        d.set_encryption(match s.network.encryption {
            Encryption::Off => 0,
            Encryption::Allowed => 1,
            Encryption::Required => 2,
        });

        d.set_seed_ratio(if s.seeding.ratio > 0.0 {
            number(s.seeding.ratio)
        } else {
            SharedString::new()
        });
        d.set_seed_days(if s.seeding.days > 0.0 {
            number(s.seeding.days)
        } else {
            SharedString::new()
        });
        d.set_seed_then(match s.seeding.then {
            SeedAction::Pause => 0,
            SeedAction::Remove => 1,
        });

        d.set_open_at_login(s.app.open_at_login);
        d.set_close_to_tray(s.app.close_to_tray);
        d.set_notify_finished(s.app.notify_finished);
        d.set_theme(theme_index(s.app.theme));
        d.set_interface_size(crate::scale::size_index(s.app.interface_size));

        d.set_remote_mode(match s.remote.mode {
            RemoteMode::Standalone => 0,
            RemoteMode::Linked => 1,
            RemoteMode::Web => 2,
        });
        d.set_web_port(s.remote.web_port.to_string());
        d.set_local_only(s.remote.local_only);
        d.set_computer_name(s.remote.computer_name.as_str().into());
        d.set_allow_control(s.remote.allow_control);
        d.set_link_port(s.remote.link_port.to_string());
    }

    /// The settings as the pages show them now. Text that doesn't read as a valid value
    /// keeps the old setting (`commit` then puts the old text back).
    pub fn read(&self, ui: &AppWindow, old: &Settings) -> Settings {
        let d = ui.global::<SettingsData>();
        let mut s = old.clone();
        s.cap.on = d.get_cap_on();
        if let Some(v) = parse_number(&d.get_cap_value()).filter(|v| *v > 0.0) {
            s.cap.value = v;
        }
        s.cap.unit = if d.get_cap_unit() == 0 {
            CapUnit::Gb
        } else {
            CapUnit::Tb
        };
        s.cap.action = match d.get_cap_action() {
            1 => CapAction::Slow,
            2 => CapAction::Notify,
            _ => CapAction::Pause,
        };
        s.cap.count_uploads = d.get_cap_count_up();

        s.speed.down_on = d.get_down_on();
        s.speed.down = read_rate(&d.get_down_value(), d.get_down_unit(), s.speed.down);
        s.speed.up_on = d.get_up_on();
        s.speed.up = read_rate(&d.get_up_value(), d.get_up_unit(), s.speed.up);

        s.schedule.on = d.get_sched_on();
        if let Some(m) = parse_clock(&d.get_sched_from()) {
            s.schedule.from = m;
        }
        if let Some(m) = parse_clock(&d.get_sched_to()) {
            s.schedule.to = m;
        }
        s.schedule.down = read_rate(
            &d.get_sched_down(),
            d.get_sched_down_unit(),
            s.schedule.down,
        );
        s.schedule.up = read_rate(&d.get_sched_up(), d.get_sched_up_unit(), s.schedule.up);

        let count = |text: SharedString, min: u32, max: u32, old: u32| {
            text.trim()
                .parse::<u32>()
                .ok()
                .map_or(old, |v| v.clamp(min, max))
        };
        s.connections.per_torrent = count(d.get_per_torrent(), 1, 1000, s.connections.per_torrent);
        s.connections.total = count(d.get_total(), 1, 5000, s.connections.total);
        s.connections.active_downloads =
            count(d.get_active(), 0, 100, s.connections.active_downloads);

        s.downloads.separate_unfinished = d.get_separate();
        s.downloads.start_now = d.get_start_now();
        s.downloads.preallocate = d.get_preallocate();
        s.downloads.check_both_hashes = d.get_check_both();

        let port = d.get_port();
        if port.trim().is_empty() {
            s.network.port = 0;
        } else if let Ok(p) = port.trim().parse::<u16>()
            && p >= 1024
        {
            s.network.port = p;
        }
        s.network.upnp = d.get_upnp();
        s.network.discovery = d.get_discovery();
        s.network.encryption = match d.get_encryption() {
            0 => Encryption::Off,
            2 => Encryption::Required,
            _ => Encryption::Allowed,
        };

        let seed = |text: SharedString, old: f64| {
            if text.trim().is_empty() {
                0.0
            } else {
                parse_number(&text).unwrap_or(old)
            }
        };
        s.seeding.ratio = seed(d.get_seed_ratio(), s.seeding.ratio);
        s.seeding.days = seed(d.get_seed_days(), s.seeding.days);
        s.seeding.then = if d.get_seed_then() == 1 {
            SeedAction::Remove
        } else {
            SeedAction::Pause
        };

        s.app.open_at_login = d.get_open_at_login();
        s.app.close_to_tray = d.get_close_to_tray();
        s.app.notify_finished = d.get_notify_finished();
        s.app.theme = match d.get_theme() {
            0 => Theme::Light,
            1 => Theme::Dark,
            _ => Theme::System,
        };
        s.app.interface_size = crate::scale::size_value(d.get_interface_size());

        s.remote.mode = match d.get_remote_mode() {
            1 => RemoteMode::Linked,
            2 => RemoteMode::Web,
            _ => RemoteMode::Standalone,
        };
        if let Ok(p) = d.get_web_port().trim().parse::<u16>()
            && p >= 1024
        {
            s.remote.web_port = p;
        }
        s.remote.local_only = d.get_local_only();
        s.remote.computer_name = d
            .get_computer_name()
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(64)
            .collect();
        s.remote.allow_control = d.get_allow_control();
        if let Ok(p) = d.get_link_port().trim().parse::<u16>()
            && p >= 1024
        {
            s.remote.link_port = p;
        }
        s
    }

    /// A limit slider moved: snap to a round value and show it.
    pub fn slider(&self, ui: &AppWindow, which: i32, pos: f32) {
        let rate = slider_rate(pos);
        let d = ui.global::<SettingsData>();
        if which == 0 {
            d.set_down_value(number(rate.value));
            d.set_down_unit(unit_index(rate.unit));
            d.set_down_pos(slider_pos(rate));
            d.set_down_on(true);
        } else {
            d.set_up_value(number(rate.value));
            d.set_up_unit(unit_index(rate.unit));
            d.set_up_pos(slider_pos(rate));
            d.set_up_on(true);
        }
    }

    pub fn toggle_day(&self, i: usize) {
        if let Some(v) = crate::view::Model::row_data(&*self.sched_days, i) {
            crate::view::Model::set_row_data(&*self.sched_days, i, !v);
        }
    }

    pub fn sched_days(&self) -> [bool; 7] {
        let mut out = [false; 7];
        for (i, v) in out.iter_mut().enumerate() {
            *v = crate::view::Model::row_data(&*self.sched_days, i).unwrap_or(false);
        }
        out
    }

    /// Dim the tiles that don't match; jump to the page that has matches.
    pub fn search(&self, ui: &AppWindow, text: &str) {
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        let hits: Vec<bool> = TILE_WORDS
            .iter()
            .map(|t| words.iter().all(|w| t.contains(w.as_str())))
            .collect();
        let d = ui.global::<SettingsData>();
        let page = d.get_page() as usize;
        let on_page = |p: usize| hits.iter().enumerate().any(|(i, h)| *h && page_of(i) == p);
        if !words.is_empty()
            && !on_page(page)
            && let Some(p) = (0..6).find(|&p| on_page(p))
        {
            d.set_page(p as i32);
        }
        crate::sync_model(&self.hits, hits);
    }

    /// The data cap tile.
    pub fn push_usage(&self, ui: &AppWindow, s: &Settings, month: &Month, today: NaiveDate) {
        let d = ui.global::<SettingsData>();
        let count_up = s.cap.count_uploads;
        let used = month.used(count_up);
        let cap = s.cap.bytes().max(1);
        d.set_cap_used(format::size(used));
        d.set_cap_of(format!(
            "of {} {} used",
            number(s.cap.value),
            match s.cap.unit {
                CapUnit::Gb => "GB",
                CapUnit::Tb => "TB",
            }
        ));
        let days_total = usage::days_in_month(today);
        let first = today.with_day(1).unwrap();
        let last = today.with_day(days_total).unwrap();
        let left = days_total - today.day() + 1;
        d.set_cap_first(format::day(first));
        d.set_cap_last(format::day(last));
        d.set_cap_line(format!(
            "{} – {} · resets in {left} {} · on pace for {}",
            format::day(first),
            format::day(last),
            if left == 1 { "day" } else { "days" },
            format::size(month.projection(today, count_up))
        ));
        let pace = month.projection(today, count_up);
        d.set_cap_pace((pace.saturating_sub(used) as f64 / cap as f64).min(1.0) as f32);
        d.set_cap_pace_label(format!("On pace for {}", format::size(pace)));
        d.set_cap_resets(format!(
            "Resets in {left} {}",
            if left == 1 { "day" } else { "days" }
        ));
        d.set_cap_down_share((month.down() as f64 / cap as f64) as f32);
        d.set_cap_up_share(if count_up {
            (month.up() as f64 / cap as f64) as f32
        } else {
            0.0
        });
        d.set_cap_down_label(format!("Downloaded {}", format::size(month.down())));
        d.set_cap_up_label(format!(
            "Uploaded {}{}",
            format::size(month.up()),
            if count_up { "" } else { " (not counted)" }
        ));
        d.set_cap_state(if used >= cap && month.carry_on {
            3
        } else if used >= cap {
            2
        } else if used as f64 >= cap as f64 * 0.8 {
            1
        } else {
            0
        });
        let busiest = month
            .days
            .iter()
            .map(|x| x[0] + x[1])
            .max()
            .unwrap_or(0)
            .max(1) as f32;
        let bars: Vec<DayBar> = (0..days_total as usize)
            .map(|i| {
                let [down, up] = month.days.get(i).copied().unwrap_or([0, 0]);
                let future = i + 1 > today.day() as usize;
                DayBar {
                    down: down as f32 / busiest,
                    up: up as f32 / busiest,
                    future,
                    today: i + 1 == today.day() as usize,
                    tip: if future {
                        SharedString::new()
                    } else {
                        format!(
                            "{}: ↓ {} ↑ {}",
                            format::day(first.with_day(i as u32 + 1).unwrap()),
                            format::size(down),
                            format::size(up)
                        )
                    },
                }
            })
            .collect();
        crate::sync_model(&self.days, bars);
    }
}

pub fn unit_index(u: RateUnit) -> i32 {
    match u {
        RateUnit::Kb => 0,
        RateUnit::Mb => 1,
    }
}

fn theme_index(t: Theme) -> i32 {
    match t {
        Theme::Light => 0,
        Theme::Dark => 1,
        Theme::System => 2,
    }
}

pub fn theme_value(t: Theme) -> i32 {
    theme_index(t)
}

pub fn read_rate(text: &str, unit: i32, old: Rate) -> Rate {
    match parse_number(text).filter(|v| *v > 0.0) {
        Some(value) => Rate {
            value,
            unit: if unit == 0 {
                RateUnit::Kb
            } else {
                RateUnit::Mb
            },
        },
        None => old,
    }
}

/// The sliders run from 10 KB/s to 100 MB/s on a log scale.
const SLIDER_MIN: f64 = 1e4;
const SLIDER_DECADES: f64 = 4.0;

pub fn slider_pos(r: Rate) -> f32 {
    let b = (r.value * r.unit.bytes()).max(SLIDER_MIN);
    ((b / SLIDER_MIN).log10() / SLIDER_DECADES).clamp(0.0, 1.0) as f32
}

/// A round speed near a slider position: two significant digits, in KB/s below 1 MB/s.
pub fn slider_rate(pos: f32) -> Rate {
    let b = SLIDER_MIN * 10f64.powf(f64::from(pos.clamp(0.0, 1.0)) * SLIDER_DECADES);
    let round2 = |v: f64| {
        let mag = 10f64.powf(v.log10().floor() - 1.0);
        (v / mag).round() * mag
    };
    if b < 1e6 {
        Rate::kb(round2(b / 1e3))
    } else {
        let mb = round2(b / 1e6);
        Rate::mb(if mb < 10.0 {
            (mb * 10.0).round() / 10.0
        } else {
            mb.round()
        })
    }
}

#[cfg(test)]
impl Rate {
    /// 1000 KB/s reads as 1 MB/s.
    fn min_unit(self) -> Rate {
        if self.unit == RateUnit::Kb && self.value >= 1000.0 {
            Rate::mb(self.value / 1000.0)
        } else {
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_snaps_to_round_speeds() {
        assert_eq!(slider_rate(0.0), Rate::kb(10.0));
        assert_eq!(slider_rate(1.0), Rate::mb(100.0));
        assert_eq!(slider_rate(0.5), Rate::kb(1000.0).min_unit());
        let r = slider_rate(0.6);
        assert!(
            r.unit == RateUnit::Mb && (r.value - 2.5).abs() < 0.01,
            "{r:?}"
        );
        let back = slider_pos(Rate::mb(25.0));
        assert!((back - 0.85).abs() < 0.01, "{back}");
    }
}
