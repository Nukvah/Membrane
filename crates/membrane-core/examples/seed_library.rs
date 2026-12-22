//! A library of small complete torrents being seeded, all announcing to one tracker: start-up
//! time, memory and CPU time of the engine while nothing else moves.
//!
//! `cargo run --release -p membrane-core --example seed_library -- OUT_DIR COUNT TRACKER_URL [SECS]`
//!
//! The first run makes OUT_DIR: COUNT made-up torrents ("Starfall …"), each one file of
//! 128 KiB (two pieces), announcing to TRACKER_URL, checked and saved as seeding. It then measures the
//! engine with no torrents, starts it again on the saved library, and prints memory and CPU
//! time every 10 s for SECS (300).

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use membrane_core::{AddRequest, Engine, EngineOptions, Source, process_memory};
use membrane_engine::meta::{CreateTorrentOptions, create_torrent};
use membrane_engine::tasks::Blocking;

fn options(out: &Path, state: &str) -> EngineOptions {
    let mut o = EngineOptions::new(out.join("data"));
    o.state_dir = Some(out.join(state));
    o.enable_dht = false;
    o.enable_lsd = false;
    o.upnp = false;
    o.enable_pex = false;
    o
}

fn mem() -> (f64, f64) {
    process_memory()
        .map(|m| (m.resident as f64 / 1048576.0, m.private as f64 / 1048576.0))
        .unwrap_or_default()
}

/// User + kernel CPU seconds of this process.
#[cfg(windows)]
fn cpu() -> f64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let z = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut a, mut b, mut k, mut u) = (z, z, z, z);
    let ft = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7;
    // SAFETY: four valid places to write to, and a pseudo handle that needs no closing.
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u) };
    ft(k) + ft(u)
}

#[cfg(not(windows))]
fn cpu() -> f64 {
    let s = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let f: Vec<&str> = s
        .rsplit(')')
        .next()
        .unwrap_or("")
        .split_whitespace()
        .collect();
    let t = |i: usize| f.get(i).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    (t(11) + t(12)) / 100.0
}

fn make_library(out: &Path, count: usize, tracker: &str) -> anyhow::Result<Vec<PathBuf>> {
    let data = out.join("data");
    let torrents = out.join("torrents");
    std::fs::create_dir_all(&torrents)?;
    let rt = tokio::runtime::Runtime::new()?;
    let blocking = rt.block_on(async { Blocking::new(4) });
    let mut files = Vec::new();
    for i in 0..count {
        // One file straight in the download folder: a single-file torrent is named after it.
        let file = data.join(format!("Starfall {i:04}.bin"));
        let mut bytes = vec![0u8; 128 * 1024];
        for (n, b) in bytes.iter_mut().enumerate() {
            *b = (n as u32)
                .wrapping_mul(2654435761)
                .wrapping_add(i as u32 * 7919) as u8;
        }
        std::fs::create_dir_all(&data)?;
        std::fs::write(&file, bytes)?;
        let made = rt.block_on(create_torrent(
            &file,
            CreateTorrentOptions {
                name: None,
                trackers: vec![tracker.to_string()],
                piece_length: Some(64 * 1024),
                private: false,
                comment: None,
                progress: None,
                web_seeds: Vec::new(),
                similar: Vec::new(),
                // v1 only: the library as most clients still make it.
                version: membrane_engine::meta::TorrentVersion::V1,
            },
            &blocking,
        ))?;
        let file = torrents.join(format!("{i:04}.torrent"));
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

fn all_seeding(engine: &Engine, total: usize) -> bool {
    let rows = engine.snapshot();
    rows.len() == total
        && rows
            .iter()
            .all(|r| r.total_bytes > 0 && r.done_bytes == r.total_bytes)
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let out: PathBuf = args.next().expect("OUT_DIR").into();
    let count: usize = args.next().expect("COUNT").parse()?;
    let tracker = args.next().expect("TRACKER_URL");
    let secs: u64 = args.next().map(|a| a.parse()).transpose()?.unwrap_or(300);

    if !out.join("state").exists() {
        eprintln!("making {count} torrents in {}", out.display());
        let t = Instant::now();
        let files = make_library(&out, count, &tracker)?;
        let engine = Engine::start(options(&out, "state"))?;
        for f in &files {
            engine.add_with(AddRequest::new(Source::File(f.clone())));
        }
        wait_for("checking", Duration::from_secs(1800), || {
            all_seeding(&engine, count)
        })?;
        drop(engine);
        eprintln!("library made in {:.1} s", t.elapsed().as_secs_f64());
    }

    // The engine alone, for the cost of the library on top.
    let (r0, p0) = mem();
    let empty = Engine::start(options(&out, "state-empty"))?;
    std::thread::sleep(Duration::from_secs(10));
    let (re, pe) = mem();
    drop(empty);
    std::thread::sleep(Duration::from_secs(2));
    println!("process before engine: resident {r0:.1} MB, private {p0:.1} MB");
    println!("engine, no torrents, 10 s: resident {re:.1} MB, private {pe:.1} MB");

    let c0 = cpu();
    let t0 = Instant::now();
    let engine = Engine::start(options(&out, "state"))?;
    let started = t0.elapsed();
    wait_for("listing", Duration::from_secs(600), || {
        engine.snapshot().len() == count
    })?;
    let listed = t0.elapsed();
    wait_for("restore", Duration::from_secs(600), || !engine.restoring())?;
    let restored = t0.elapsed();
    wait_for("seeding", Duration::from_secs(600), || {
        all_seeding(&engine, count)
    })?;
    let seeding = t0.elapsed();
    let (rs, ps) = mem();
    println!(
        "start-up ms: engine {} listed {} restored {} all seeding {} (cpu {:.2} s, resident {rs:.1} MB, private {ps:.1} MB)",
        started.as_millis(),
        listed.as_millis(),
        restored.as_millis(),
        seeding.as_millis(),
        cpu() - c0
    );
    println!("t_s\tresident_mb\tprivate_mb\tcpu_s");
    let mut last = 0.0;
    for i in 1..=secs / 10 {
        std::thread::sleep(Duration::from_secs(10));
        let (r, p) = mem();
        let c = cpu() - c0;
        println!("{}\t{r:.1}\t{p:.1}\t{c:.2}", i * 10);
        last = c;
    }
    let (r, p) = mem();
    println!(
        "per torrent over the empty engine: resident {:.1} KB, private {:.1} KB; cpu {:.3} s per minute",
        (r - re) * 1024.0 / count as f64,
        (p - pe) * 1024.0 / count as f64,
        last / (t0.elapsed().as_secs_f64() / 60.0)
    );
    drop(engine);
    Ok(())
}
