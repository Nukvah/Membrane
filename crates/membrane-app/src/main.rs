//! Membrane prototype: librqbit behind a Slint window showing the torrent list.
//!
//! Usage: `membrane [--dir DOWNLOAD_DIR] [MAGNET | URL | FILE.torrent]...`
//! Set `MEMBRANE_RSS_LOG=1` to print memory, peers and speeds to stderr every 5 seconds.
//! Set `MEMBRANE_PEERS=ip:port,...` to hand extra peers to every torrent (local swarm testing).
//! Set `MEMBRANE_DOWN_LIMIT` / `MEMBRANE_UP_LIMIT` (bytes per second) to cap speeds.

mod format;

use std::{cell::Cell, path::PathBuf, rc::Rc, time::Duration};

use membrane_core::{Engine, EngineOptions, Status, TorrentRow};
use slint::{ModelRc, SharedString, VecModel};

slint::include_modules!();

const FILTERS: [&str; 5] = ["All", "Downloading", "Seeding", "Paused", "Errors"];

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "warn,membrane=info".into()),
        )
        .init();

    let mut dir: Option<PathBuf> = None;
    let mut sources = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--dir" => dir = args.next().map(PathBuf::from),
            _ => sources.push(a),
        }
    }
    let dir = dir.unwrap_or_else(default_download_dir);

    let mut opts = EngineOptions::new(&dir);
    if let Ok(peers) = std::env::var("MEMBRANE_PEERS") {
        opts.initial_peers = peers
            .split(',')
            .filter_map(|p| p.trim().parse().ok())
            .collect();
    }
    opts.download_limit = std::env::var("MEMBRANE_DOWN_LIMIT")
        .ok()
        .and_then(|v| v.parse().ok());
    opts.upload_limit = std::env::var("MEMBRANE_UP_LIMIT")
        .ok()
        .and_then(|v| v.parse().ok());
    let engine = Rc::new(Engine::start(opts)?);
    for s in &sources {
        engine.add(s);
    }

    let ui = AppWindow::new()?;
    let rows_model = Rc::new(VecModel::<TorrentItem>::default());
    let chips_model = Rc::new(VecModel::<FilterChip>::default());
    ui.set_torrents(ModelRc::from(rows_model.clone()));
    ui.set_chips(ModelRc::from(chips_model.clone()));

    let filter = Rc::new(Cell::new(0usize));
    let refresh = {
        let ui = ui.as_weak();
        let engine = engine.clone();
        let filter = filter.clone();
        let dir = dir.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            let rows = engine.snapshot();
            update_chips(&chips_model, &rows);
            let visible: Vec<TorrentItem> = rows
                .iter()
                .filter(|r| matches_filter(r, filter.get()))
                .map(to_item)
                .collect();
            sync_model(&rows_model, visible);

            let down: f64 = rows.iter().map(|r| r.down_speed).sum();
            let up: f64 = rows.iter().map(|r| r.up_speed).sum();
            ui.set_total_down(format::speed(down).into());
            ui.set_total_up(format::speed(up).into());
            ui.set_free_space(
                fs4::available_space(&dir)
                    .map(format::size)
                    .unwrap_or_default()
                    .into(),
            );
        }
    };
    let refresh = Rc::new(refresh);
    refresh();

    {
        let refresh = refresh.clone();
        ui.on_filter_changed(move |i| {
            filter.set(i.max(0) as usize);
            refresh();
        });
    }

    let timer = slint::Timer::default();
    {
        let refresh = refresh.clone();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_secs(1),
            move || refresh(),
        );
    }

    let _rss_timer = rss_logger(engine.clone(), ui.as_weak());

    ui.run()?;
    drop(timer);
    Ok(())
}

fn default_download_dir() -> PathBuf {
    std::env::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Downloads")
        .join("Membrane")
}

fn matches_filter(r: &TorrentRow, filter: usize) -> bool {
    match filter {
        1 => matches!(
            r.status,
            Status::Downloading | Status::Stalled | Status::Queued
        ),
        2 => r.status == Status::Seeding,
        3 => r.status == Status::Paused,
        4 => r.status == Status::Error,
        _ => true,
    }
}

fn update_chips(model: &VecModel<FilterChip>, rows: &[TorrentRow]) {
    use slint::Model;
    for (i, label) in FILTERS.iter().enumerate() {
        let chip = FilterChip {
            label: SharedString::from(*label),
            count: rows.iter().filter(|r| matches_filter(r, i)).count() as i32,
        };
        if i < model.row_count() {
            if model.row_data(i).as_ref() != Some(&chip) {
                model.set_row_data(i, chip);
            }
        } else {
            model.push(chip);
        }
    }
}

/// Update rows in place so Slint only re-renders what changed.
fn sync_model(model: &VecModel<TorrentItem>, items: Vec<TorrentItem>) {
    use slint::Model;
    let n = items.len();
    for (i, item) in items.into_iter().enumerate() {
        if i < model.row_count() {
            if model.row_data(i).as_ref() != Some(&item) {
                model.set_row_data(i, item);
            }
        } else {
            model.push(item);
        }
    }
    while model.row_count() > n {
        model.remove(model.row_count() - 1);
    }
}

fn status_code(s: Status) -> i32 {
    match s {
        Status::Queued => 0,
        Status::Downloading => 1,
        Status::Seeding => 2,
        Status::Paused => 3,
        Status::Stalled => 4,
        Status::Error => 5,
    }
}

fn to_item(r: &TorrentRow) -> TorrentItem {
    let live = matches!(
        r.status,
        Status::Downloading | Status::Seeding | Status::Stalled
    );
    TorrentItem {
        id: r.id as i32,
        name: r.name.as_str().into(),
        size: if r.total_bytes == 0 {
            "–".into()
        } else {
            format::size(r.total_bytes).into()
        },
        progress: r.progress(),
        percent: format!("{:.0}%", (r.progress() * 100.0).floor()).into(),
        status: status_code(r.status),
        down: if live && r.status != Status::Seeding {
            format::speed(r.down_speed).into()
        } else {
            "–".into()
        },
        up: if live && r.up_speed >= 1.0 {
            format::speed(r.up_speed).into()
        } else {
            "–".into()
        },
        eta: match (r.status, r.eta) {
            (Status::Stalled, _) => "∞".into(),
            (_, Some(d)) => format::eta(d).into(),
            _ => "–".into(),
        },
        peers: if live {
            format!("{} / {}", r.peers_live, r.peers_seen).into()
        } else {
            "–".into()
        },
        ratio: format!("{:.2}", r.ratio()).into(),
    }
}

/// Prints memory and peers to stderr every 5 s when MEMBRANE_RSS_LOG is set.
/// Linux: RSS and PSS. Windows: Working Set and Private Bytes.
fn rss_logger(engine: Rc<Engine>, ui: slint::Weak<AppWindow>) -> Option<slint::Timer> {
    std::env::var_os("MEMBRANE_RSS_LOG")?;
    let start = std::time::Instant::now();
    let t = slint::Timer::default();
    t.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(5),
        move || {
            let rows = engine.snapshot();
            let live: u32 = rows.iter().map(|r| r.peers_live).sum();
            let seen: u32 = rows.iter().map(|r| r.peers_seen).sum();
            let down: f64 = rows.iter().map(|r| r.down_speed).sum();
            let up: f64 = rows.iter().map(|r| r.up_speed).sum();
            let done: Vec<String> = rows
                .iter()
                .map(|r| format!("{:.1}%", r.progress() * 100.0))
                .collect();
            let window = ui
                .upgrade()
                .map(|u| {
                    let s = u.window().size();
                    format!("{}x{}", s.width, s.height)
                })
                .unwrap_or_default();
            let kib = |v: Option<u64>| v.map_or_else(|| "?".into(), |b| (b / 1024).to_string());
            let m = membrane_core::process_memory();
            eprintln!(
                "t={} resident_kib={} private_kib={} torrents={} peers_live={live} peers_seen={seen} \
                 down={} up={} done=[{}] window={window}",
                start.elapsed().as_secs(),
                kib(m.map(|m| m.resident)),
                kib(m.map(|m| m.private)),
                rows.len(),
                format::speed(down),
                format::speed(up),
                done.join(" "),
            );
        },
    );
    Some(t)
}
