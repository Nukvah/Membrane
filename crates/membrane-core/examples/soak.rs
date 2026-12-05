//! Runs the engine without a window and logs memory, for long measurements.
//!
//! `cargo run --release -p membrane-core --example soak -- DOWNLOAD_DIR MINUTES SOURCE...`
//!
//! Reads the same `MEMBRANE_PEERS`, `MEMBRANE_DOWN_LIMIT` and `MEMBRANE_UP_LIMIT` variables
//! as the app, plus `MEMBRANE_PEERS_PER_TORRENT` and `MEMBRANE_PEERS_TOTAL`. Every 10 s prints elapsed time, live peers, speeds and memory
//! (RSS and PSS from /proc on Linux).

use std::{num::NonZeroU32, time::Instant};

use membrane_core::{Engine, EngineOptions};

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let dir = args.next().expect("DOWNLOAD_DIR");
    let minutes: f64 = args.next().expect("MINUTES").parse()?;
    let sources: Vec<String> = args.collect();

    let mut opts = EngineOptions::new(dir);
    let env_limit = |k: &str| {
        std::env::var(k)
            .ok()
            .and_then(|v| v.parse().ok())
            .and_then(NonZeroU32::new)
    };
    opts.download_limit = env_limit("MEMBRANE_DOWN_LIMIT");
    opts.upload_limit = env_limit("MEMBRANE_UP_LIMIT");
    if let Ok(p) = std::env::var("MEMBRANE_PEERS") {
        opts.initial_peers = p.split(',').filter_map(|a| a.trim().parse().ok()).collect();
        opts.enable_dht = false;
    }
    let env_usize = |k: &str| std::env::var(k).ok().and_then(|v| v.parse().ok());
    if let Some(n) = env_usize("MEMBRANE_PEERS_PER_TORRENT") {
        opts.peers_per_torrent = n;
    }
    if let Some(n) = env_usize("MEMBRANE_PEERS_TOTAL") {
        opts.peers_total = n;
    }

    let engine = Engine::start(opts)?;
    for s in &sources {
        engine.add(s);
    }

    let start = Instant::now();
    println!("secs\tpeers\tdown_kBps\tup_kBps\tdone_MB\trss_MB\tpss_MB");
    while start.elapsed().as_secs_f64() < minutes * 60.0 {
        std::thread::sleep(std::time::Duration::from_secs(10));
        let rows = engine.snapshot();
        let peers: u32 = rows.iter().map(|r| r.peers_live).sum();
        let down: f64 = rows.iter().map(|r| r.down_speed).sum();
        let up: f64 = rows.iter().map(|r| r.up_speed).sum();
        let done: u64 = rows.iter().map(|r| r.done_bytes).sum();
        let (rss, pss) = mem();
        println!(
            "{}\t{peers}\t{:.0}\t{:.0}\t{:.0}\t{rss:.1}\t{pss:.1}",
            start.elapsed().as_secs(),
            down / 1024.0,
            up / 1024.0,
            done as f64 / 1e6,
        );
    }
    Ok(())
}

/// RSS and PSS in MB, from /proc/self/smaps_rollup (Linux only; zeros elsewhere).
fn mem() -> (f64, f64) {
    let text = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    let field = |name: &str| {
        text.lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<f64>().ok())
            .map_or(0.0, |kb| kb / 1024.0)
    };
    (field("Rss:"), field("Pss:"))
}
