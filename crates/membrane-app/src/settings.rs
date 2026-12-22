//! Everything on the settings pages, kept in `settings.toml`.
//!
//! Windows: `%APPDATA%\Membrane\settings.toml`. Linux: `$XDG_CONFIG_HOME/membrane/settings.toml`,
//! else `~/.config/membrane/settings.toml`. Unknown or missing keys fall back to the defaults,
//! so an old file keeps working when settings are added.

use std::{
    num::NonZeroU32,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub speed: Speed,
    pub schedule: Schedule,
    pub cap: DataCap,
    pub connections: Connections,
    pub downloads: Downloads,
    pub network: Network,
    pub seeding: Seeding,
    pub app: AppOptions,
    pub remote: Remote,
    pub updates: Updates,
}

/// KB/s or MB/s, decimal like the rest of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RateUnit {
    #[serde(rename = "KB/s")]
    Kb,
    #[default]
    #[serde(rename = "MB/s")]
    Mb,
}

impl RateUnit {
    pub fn bytes(self) -> f64 {
        match self {
            RateUnit::Kb => 1e3,
            RateUnit::Mb => 1e6,
        }
    }
}

/// A speed as the user typed it: a number and a unit.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rate {
    pub value: f64,
    pub unit: RateUnit,
}

impl Rate {
    pub const fn mb(value: f64) -> Self {
        Self {
            value,
            unit: RateUnit::Mb,
        }
    }

    pub const fn kb(value: f64) -> Self {
        Self {
            value,
            unit: RateUnit::Kb,
        }
    }

    pub fn bytes_per_sec(self) -> Option<NonZeroU32> {
        let b = (self.value * self.unit.bytes()).round();
        NonZeroU32::new(b.clamp(0.0, u32::MAX as f64) as u32)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Speed {
    pub down_on: bool,
    pub down: Rate,
    pub up_on: bool,
    pub up: Rate,
}

impl Default for Speed {
    fn default() -> Self {
        Self {
            down_on: false,
            down: Rate::mb(25.0),
            up_on: false,
            up: Rate::mb(5.0),
        }
    }
}

/// Other limits for some hours of some days (working hours, by default).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    pub on: bool,
    /// Minutes after midnight. `from` after `to` runs over midnight.
    pub from: u16,
    pub to: u16,
    /// Monday first.
    pub days: [bool; 7],
    pub down: Rate,
    pub up: Rate,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            on: false,
            from: 8 * 60,
            to: 18 * 60,
            days: [true, true, true, true, true, false, false],
            down: Rate::mb(2.0),
            up: Rate::kb(256.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CapUnit {
    #[serde(rename = "GB")]
    Gb,
    #[default]
    #[serde(rename = "TB")]
    Tb,
}

impl CapUnit {
    pub fn bytes(self) -> f64 {
        match self {
            CapUnit::Gb => 1e9,
            CapUnit::Tb => 1e12,
        }
    }
}

/// What happens once the month's data reaches the cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CapAction {
    #[default]
    Pause,
    /// Down and up at most 1 MB/s each.
    Slow,
    Notify,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DataCap {
    pub on: bool,
    pub value: f64,
    pub unit: CapUnit,
    pub action: CapAction,
    /// Uploads count towards the cap (most home plans count both ways).
    pub count_uploads: bool,
}

impl Default for DataCap {
    fn default() -> Self {
        Self {
            on: false,
            value: 2.0,
            unit: CapUnit::Tb,
            action: CapAction::Pause,
            count_uploads: true,
        }
    }
}

impl DataCap {
    pub fn bytes(&self) -> u64 {
        (self.value.max(0.0) * self.unit.bytes()) as u64
    }
}

/// The speed "Slow to 1 MB/s" holds both directions to.
pub const SLOW_CAP: u32 = 1_000_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Connections {
    pub per_torrent: u32,
    pub total: u32,
    /// Downloads running at once; the rest wait in the queue. 0 runs them all.
    pub active_downloads: u32,
}

impl Default for Connections {
    fn default() -> Self {
        // Same as qBittorrent.
        Self {
            per_torrent: 100,
            total: 500,
            active_downloads: 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Downloads {
    /// Where new torrents go. Empty: the default (`~/Downloads/Membrane`).
    pub folder: PathBuf,
    /// Download into `<folder>/Unfinished` and move to `folder` once complete.
    pub separate_unfinished: bool,
    pub start_now: bool,
    pub preallocate: bool,
    /// Hybrid torrents are checked against their v2 hashes too, not SHA-1 alone.
    pub check_both_hashes: bool,
}

impl Default for Downloads {
    fn default() -> Self {
        Self {
            folder: PathBuf::new(),
            separate_unfinished: false,
            start_now: true,
            preallocate: false,
            check_both_hashes: false,
        }
    }
}

impl Downloads {
    pub fn unfinished_folder(&self, folder: &Path) -> PathBuf {
        folder.join("Unfinished")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Network {
    /// Listening port for TCP and uTP. 0: pick a free one on the next start and keep it.
    pub port: u16,
    pub upnp: bool,
    /// DHT, peer exchange and local discovery together.
    pub discovery: bool,
    /// Encrypted peer connections.
    pub encryption: Encryption,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Encryption {
    /// Never encrypt; encrypted peers are turned away.
    Off,
    /// Encrypt whenever the peer can, plaintext otherwise.
    #[default]
    Allowed,
    /// Only peers that encrypt.
    Required,
}

impl Default for Network {
    fn default() -> Self {
        Self {
            port: 0,
            upnp: true,
            discovery: true,
            encryption: Encryption::Allowed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SeedAction {
    #[default]
    Pause,
    /// Take it off the list; the files stay.
    Remove,
}

/// When a finished torrent stops seeding. 0 means no limit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seeding {
    pub ratio: f64,
    pub days: f64,
    pub then: SeedAction,
}

impl Default for Seeding {
    fn default() -> Self {
        Self {
            ratio: 0.0,
            days: 0.0,
            then: SeedAction::Pause,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Light,
    Dark,
    #[default]
    System,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppOptions {
    pub open_at_login: bool,
    pub close_to_tray: bool,
    pub notify_finished: bool,
    pub theme: Theme,
    /// Interface size in percent; 0 follows the system's scale. Read at start.
    pub interface_size: u32,
    /// Files tab: leave out the start every file of a folder shares (its "Short names").
    pub short_file_names: bool,
    /// Width of the details panel on the right, in logical px (scales with the interface).
    pub inspector_width: f32,
    /// How far back the Info page's speed chart goes, in seconds (60, 300 or 900).
    pub speed_span: u32,
    /// Peers page: the swarm map dock folded down to its header strip.
    pub swarm_folded: bool,
    /// The list's sort for each sidebar view that doesn't use its default: "status-2" or
    /// "folder:D:\\Video" to "size" or "size:rev".
    pub list_sorts: std::collections::BTreeMap<String, String>,
}

impl Default for AppOptions {
    fn default() -> Self {
        Self {
            open_at_login: false,
            close_to_tray: true,
            notify_finished: true,
            theme: Theme::System,
            interface_size: 0,
            short_file_names: true,
            inspector_width: 400.0,
            speed_span: 60,
            swarm_folded: false,
            list_sorts: Default::default(),
        }
    }
}

/// What happens once a new version is downloaded (Windows; apt always asks).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum UpdateWhen {
    /// Download it, then offer to restart.
    #[default]
    Ask,
    /// Download it and install it when Membrane quits.
    Quit,
    /// Only say a new version is out; download when asked.
    Tell,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Updates {
    /// Once a day, fetch the newest release's manifest from GitHub (src/update.rs).
    pub check: bool,
    pub when: UpdateWhen,
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            check: true,
            when: UpdateWhen::Ask,
        }
    }
}

/// How Membrane runs: on its own, linked to another Membrane, or serving a web page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RemoteMode {
    #[default]
    Standalone,
    Linked,
    Web,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Remote {
    pub mode: RemoteMode,
    /// Port of the web interface.
    pub web_port: u16,
    /// The web interface's password as a salted hash (`remote::password`); empty: none set,
    /// and the page isn't served.
    pub web_password: String,
    /// Refuse browsers that aren't on this computer or the local network.
    pub local_only: bool,
    /// Linked: this computer's name as other Membranes see it; empty: the system's name.
    pub computer_name: String,
    /// Linked: let paired Membranes control this one.
    pub allow_control: bool,
    /// Linked: the port other Membranes connect to.
    pub link_port: u16,
    /// Linked: the Membranes allowed to control this one.
    pub controllers: Vec<Controller>,
    /// Linked: the Membranes this one controls.
    pub remotes: Vec<RemoteMembrane>,
}

/// A Membrane this one is paired to control.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RemoteMembrane {
    /// Its name, as it gave it when pairing.
    pub name: String,
    /// "host:port", as typed when pairing.
    pub address: String,
    /// SHA-256 of its certificate, hex.
    pub fingerprint: String,
}

/// A Membrane paired to control this one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Controller {
    pub name: String,
    /// SHA-256 of its certificate, hex.
    pub fingerprint: String,
    /// When it was paired (Unix seconds).
    pub paired: i64,
}

impl Default for Remote {
    fn default() -> Self {
        Self {
            mode: RemoteMode::Standalone,
            web_port: 8080,
            web_password: String::new(),
            local_only: true,
            computer_name: String::new(),
            allow_control: false,
            link_port: 8081,
            controllers: Vec::new(),
            remotes: Vec::new(),
        }
    }
}

/// Where the settings file lives on this system.
pub fn default_path() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("APPDATA")
            .map(|d| PathBuf::from(d).join("Membrane").join("settings.toml"));
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".config")))?;
    Some(base.join("membrane").join("settings.toml"))
}

/// The settings and the file they are saved in (`None`: nothing is saved).
pub struct Store {
    pub path: Option<PathBuf>,
    pub settings: Settings,
    /// There was no settings file yet: Membrane's first start (the welcome page shows).
    pub fresh: bool,
}

impl Store {
    pub fn load(path: Option<PathBuf>) -> Self {
        let fresh = path.as_ref().is_some_and(|p| !p.exists());
        let settings = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| match toml::from_str::<Settings>(&text) {
                Ok(s) => Some(s),
                Err(e) => {
                    tracing::warn!("settings.toml is not valid, using defaults: {e}");
                    None
                }
            })
            .unwrap_or_default();
        Self {
            path,
            settings,
            fresh,
        }
    }

    /// Write the file if anything changed. Written to a temporary file first, so a crash
    /// mid-write never leaves half a file.
    pub fn save(&self) {
        let Some(path) = &self.path else { return };
        let text = match toml::to_string(&self.settings) {
            Ok(t) => {
                format!("# Membrane settings. Changes in the app are saved here right away.\n\n{t}")
            }
            Err(e) => {
                tracing::warn!("settings: {e}");
                return;
            }
        };
        if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
            return;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = path.with_extension("toml.tmp");
        if let Err(e) = write_private(&tmp, &text).and_then(|_| std::fs::rename(&tmp, path)) {
            tracing::warn!("saving {}: {e}", path.display());
        }
    }
}

/// Only this user may read the settings: the web interface's password hash is in them.
fn write_private(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let _ = std::fs::remove_file(path);
    let mut o = std::fs::File::options();
    o.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)?.write_all(text.as_bytes())
}

/// "08:00" for 480.
pub fn clock(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60)
}

/// Reads "8", "8:30", "08.30" or "0830" as minutes after midnight.
pub fn parse_clock(text: &str) -> Option<u16> {
    let t = text.trim();
    let (h, m) = match t.split_once([':', '.', 'h']) {
        Some((h, m)) => (
            h.trim().parse::<u16>().ok()?,
            if m.trim().is_empty() {
                0
            } else {
                m.trim().parse::<u16>().ok()?
            },
        ),
        None if t.len() == 4 => (t[..2].parse().ok()?, t[2..].parse().ok()?),
        None => (t.parse().ok()?, 0),
    };
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// Reads a number typed with a comma or a dot.
pub fn parse_number(text: &str) -> Option<f64> {
    let v: f64 = text.trim().replace(',', ".").parse().ok()?;
    (v.is_finite() && v >= 0.0).then_some(v)
}

/// A number without trailing zeros: 2, 2.5, 0.25.
pub fn number(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_toml() {
        let mut s = Settings::default();
        s.speed.down_on = true;
        s.speed.down = Rate::kb(600.0);
        s.cap.on = true;
        s.cap.value = 200.0;
        s.cap.unit = CapUnit::Gb;
        s.cap.action = CapAction::Slow;
        s.schedule.days = [false, true, false, true, false, true, false];
        s.downloads.folder = PathBuf::from("/data/Starfall");
        s.network.port = 41000;
        s.seeding.ratio = 2.0;
        s.app.theme = Theme::Dark;
        let text = toml::to_string(&s).unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), s);
        assert!(text.contains("unit = \"KB/s\""), "{text}");
    }

    #[test]
    fn missing_keys_use_defaults() {
        let s: Settings = toml::from_str("[speed]\ndown_on = true\n").unwrap();
        assert!(s.speed.down_on);
        assert_eq!(s.speed.down, Rate::mb(25.0));
        assert_eq!(s.connections, Connections::default());
    }

    #[test]
    fn saves_and_loads() {
        let dir = std::env::temp_dir().join(format!("membrane-settings-{}", std::process::id()));
        let path = dir.join("settings.toml");
        let mut store = Store::load(Some(path.clone()));
        store.settings.connections.total = 321;
        store.save();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(Store::load(Some(path)).settings.connections.total, 321);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rates_and_clocks() {
        assert_eq!(Rate::kb(600.0).bytes_per_sec().unwrap().get(), 600_000);
        assert_eq!(Rate::mb(2.5).bytes_per_sec().unwrap().get(), 2_500_000);
        assert_eq!(Rate::mb(0.0).bytes_per_sec(), None);
        assert_eq!(parse_clock("8"), Some(480));
        assert_eq!(parse_clock("08:30"), Some(510));
        assert_eq!(parse_clock("1830"), Some(1110));
        assert_eq!(parse_clock("24:00"), None);
        assert_eq!(clock(1110), "18:30");
        assert_eq!(parse_number("2,5"), Some(2.5));
        assert_eq!(number(2.0), "2");
        assert_eq!(number(0.25), "0.25");
    }
}
