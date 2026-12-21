//! How long the engine takes to come back with many saved torrents: the time until the
//! window could show (the engine has started) and until every torrent is back.
//!
//! `cargo run --release -p membrane-core --example restore_time -- OUT_DIR [COUNT] [BIG_FILES] [RUNS]`
//!
//! The first run makes OUT_DIR: COUNT small torrents (200 by default) and one of BIG_FILES
//! files (60,000), all complete and seeding, then saves the session. Each run after that
//! starts the engine on OUT_DIR, waits for the restore, and stops it; RUNS runs (3) are
//! timed. The torrents are made up ("Starfall …"), nothing goes on the network.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use membrane_core::{AddRequest, Engine, EngineOptions, Source};
use membrane_engine::meta::{CreateTorrentOptions, create_torrent};
use membrane_engine::tasks::Blocking;

fn options(out: &Path) -> EngineOptions {
    let mut o = EngineOptions::new(out.join("data"));
    o.state_dir = Some(out.join("state"));
    o.enable_dht = false;
    o.enable_lsd = false;
    o.upnp = false;
    o.enable_pex = false;
    o
}

/// Makes the data and the .torrent files of the made-up library.
fn make_library(out: &Path, count: usize, big_files: usize) -> anyhow::Result<Vec<PathBuf>> {
    let data = out.join("data");
    let torrents = out.join("torrents");
    std::fs::create_dir_all(&torrents)?;
    let mut dirs = Vec::new();
    for i in 0..count {
        let dir = data.join(format!("Starfall {i:03}"));
        std::fs::create_dir_all(&dir)?;
        for f in 0..3 {
            std::fs::write(
                dir.join(format!("part {f}.bin")),
                vec![(i + f) as u8; 96 * 1024],
            )?;
        }
        dirs.push(dir);
    }
    let big = data.join("Moonforge Archive");
    for f in 0..big_files {
        let sub = big.join(format!("{:03}", f / 1000));
        if f % 1000 == 0 {
            std::fs::create_dir_all(&sub)?;
        }
        std::fs::write(sub.join(format!("page {f:05}.txt")), format!("page {f}\n"))?;
    }
    dirs.push(big);

    let rt = tokio::runtime::Runtime::new()?;
    let blocking = rt.block_on(async { Blocking::new(4) });
    let mut files = Vec::new();
    for (n, dir) in dirs.iter().enumerate() {
        let made = rt.block_on(create_torrent(
            dir,
            CreateTorrentOptions {
                name: None,
                trackers: Vec::new(),
                piece_length: Some(64 * 1024),
                private: false,
                comment: None,
                progress: None,
                web_seeds: Vec::new(),
                similar: Vec::new(),
                version: Default::default(),
            },
            &blocking,
        ))?;
        let file = torrents.join(format!("{n:03}.torrent"));
        std::fs::write(&file, &made.bytes)?;
        files.push(file);
    }
    Ok(files)
}

fn wait_for(what: &str, limit: Duration, mut done: impl FnMut() -> bool) -> anyhow::Result<()> {
    let start = Instant::now();
    while !done() {
        anyhow::ensure!(start.elapsed() < limit, "{what}: not done after {limit:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let out: PathBuf = args.next().expect("OUT_DIR").into();
    let count: usize = args.next().map(|a| a.parse()).transpose()?.unwrap_or(200);
    let big_files: usize = args
        .next()
        .map(|a| a.parse())
        .transpose()?
        .unwrap_or(60_000);
    let runs: usize = args.next().map(|a| a.parse()).transpose()?.unwrap_or(3);
    let total = count + 1;

    if !out.join("state").exists() {
        eprintln!(
            "making {count} torrents and one of {big_files} files in {}",
            out.display()
        );
        let files = make_library(&out, count, big_files)?;
        let engine = Engine::start(options(&out))?;
        for f in &files {
            engine.add_with(AddRequest::new(Source::File(f.clone())));
        }
        wait_for(
            "checking the new torrents",
            Duration::from_secs(1800),
            || {
                let rows = engine.snapshot();
                rows.len() == total
                    && rows
                        .iter()
                        .all(|r| r.total_bytes > 0 && r.done_bytes == r.total_bytes)
            },
        )?;
        drop(engine);
    }

    println!("run\tstarted_ms\tall_listed_ms\trestored_ms\tall_seeding_ms");
    for run in 1..=runs {
        let t0 = Instant::now();
        let engine = Engine::start(options(&out))?;
        let started = t0.elapsed();
        wait_for("listing", Duration::from_secs(600), || {
            engine.snapshot().len() == total
        })?;
        let listed = t0.elapsed();
        wait_for("restore", Duration::from_secs(600), || !engine.restoring())?;
        let restored = t0.elapsed();
        wait_for("seeding", Duration::from_secs(600), || {
            engine
                .snapshot()
                .iter()
                .all(|r| r.done_bytes == r.total_bytes && r.total_bytes > 0)
        })?;
        let seeding = t0.elapsed();
        println!(
            "{run}\t{}\t{}\t{}\t{}",
            started.as_millis(),
            listed.as_millis(),
            restored.as_millis(),
            seeding.as_millis()
        );
        drop(engine);
    }
    Ok(())
}
