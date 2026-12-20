//! Memory of the engine holding a library of paused torrents, with nothing moving.
//!
//! `cargo run --release -p membrane-core --example idle_memory -- STATE_DIR FILE.torrent...`
//!
//! Adds the torrents paused (only the first run; later runs restore them from STATE_DIR),
//! waits, then prints the process memory every 10 s for IDLE_SECS (60).

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use membrane_core::{AddRequest, Engine, EngineOptions, Source, process_memory};

fn mem() -> String {
    process_memory()
        .map(|m| {
            format!(
                "resident {:.1} MB, private {:.1} MB",
                m.resident as f64 / 1048576.0,
                m.private as f64 / 1048576.0
            )
        })
        .unwrap_or_default()
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let state: PathBuf = args.next().expect("STATE_DIR").into();
    let files: Vec<PathBuf> = args.map(PathBuf::from).collect();
    let secs: u64 = std::env::var("IDLE_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(60);
    println!("before engine: {}", mem());
    let mut opts = EngineOptions::new(state.join("downloads"));
    opts.state_dir = Some(state.join("session"));
    opts.upnp = false;
    let engine = Engine::start(opts)?;
    println!("engine up: {}", mem());
    for f in &files {
        engine.add_with(AddRequest {
            paused: true,
            ..AddRequest::new(Source::File(f.clone()))
        });
    }
    let t0 = Instant::now();
    while engine.restoring() || engine.snapshot().len() < files.len() {
        std::thread::sleep(Duration::from_millis(50));
        if t0.elapsed() > Duration::from_secs(300) {
            break;
        }
    }
    println!(
        "{} torrents listed after {:?}: {}",
        engine.snapshot().len(),
        t0.elapsed(),
        mem()
    );
    for i in 0..secs / 10 {
        std::thread::sleep(Duration::from_secs(10));
        println!("idle {:>4} s: {}", (i + 1) * 10, mem());
    }
    drop(engine);
    Ok(())
}
