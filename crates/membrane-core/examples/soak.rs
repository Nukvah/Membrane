//! Runs the engine without a window and logs memory, for long measurements.
//! `MEMBRANE_SOAK_EVERY=1` logs every second instead of every 10 (to see rate caps hold).
//!
//! `cargo run --release -p membrane-core --example soak -- DOWNLOAD_DIR MINUTES SOURCE...`
//!
//! Reads the same `MEMBRANE_PEERS`, `MEMBRANE_DOWN_LIMIT` and `MEMBRANE_UP_LIMIT` variables
//! as the app, plus `MEMBRANE_PEERS_PER_TORRENT`, `MEMBRANE_PEERS_TOTAL` and `MEMBRANE_PORT`. Every 10 s prints elapsed time, live peers, speeds and memory
//! (RSS and PSS from /proc on Linux). With `RUST_LOG` set, the engine's log goes to stderr.

use std::{num::NonZeroU32, time::Instant};

use membrane_core::{Engine, EngineOptions, process_memory};

fn main() -> anyhow::Result<()> {
    if let Ok(filter) = tracing_subscriber::EnvFilter::try_from_default_env() {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(std::io::stderr)
            .init();
    }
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
    // A fixed listening port (one the router forwards), instead of a free one.
    opts.listen_port = std::env::var("MEMBRANE_PORT")
        .ok()
        .and_then(|v| v.parse().ok());
    opts.encryption = membrane_core::encryption_from_env().unwrap_or(opts.encryption);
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

    let every: u64 = env_usize("MEMBRANE_SOAK_EVERY").unwrap_or(10) as u64;
    let start = Instant::now();
    let mut last = (start, engine.transferred());
    println!(
        "secs\tpeers\tseen\tdown_kBps\tup_kBps\tgot_kBps\tsent_kBps\tdone_MB\tresident_MB\tprivate_MB"
    );
    while start.elapsed().as_secs_f64() < minutes * 60.0 {
        std::thread::sleep(std::time::Duration::from_secs(every));
        // Bytes actually moved since the last line, as opposed to the smoothed speeds.
        let now = (Instant::now(), engine.transferred());
        let secs = now.0.duration_since(last.0).as_secs_f64();
        let got = (now.1.0 - last.1.0) as f64 / secs / 1024.0;
        let sent = (now.1.1 - last.1.1) as f64 / secs / 1024.0;
        last = now;
        let rows = engine.snapshot();
        let peers: u32 = rows.iter().map(|r| r.peers_live).sum();
        let seen: u32 = rows.iter().map(|r| r.peers_seen).sum();
        let down: f64 = rows.iter().map(|r| r.down_speed).sum();
        let up: f64 = rows.iter().map(|r| r.up_speed).sum();
        let done: u64 = rows.iter().map(|r| r.done_bytes).sum();
        let m = process_memory().unwrap_or_default();
        println!(
            "{}\t{peers}\t{seen}\t{:.0}\t{:.0}\t{got:.0}\t{sent:.0}\t{:.0}\t{:.1}\t{:.1}",
            start.elapsed().as_secs(),
            down / 1024.0,
            up / 1024.0,
            done as f64 / 1e6,
            m.resident as f64 / 1048576.0,
            m.private as f64 / 1048576.0,
        );
    }
    Ok(())
}
