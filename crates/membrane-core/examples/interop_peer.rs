//! Membrane's side of the interop swarm (`tools/interop/interop.py`): the engine without a
//! window, on a fixed port, with DHT, peer exchange, local discovery and UPnP off, so peers
//! come only from the torrents' tracker.
//!
//! `cargo run --release -p membrane-core --example interop_peer -- DIR PORT SOURCE...`
//!
//! Torrents whose data is already in DIR are checked and seeded; the rest download into DIR.
//! Reads `MEMBRANE_DOWN_LIMIT` and `MEMBRANE_UP_LIMIT` (bytes per second) like the app.
//! Every second prints one line for the engine and one per torrent, tab-separated:
//!
//! ```text
//! engine  SECS  RECEIVED_BYTES  SENT_BYTES  RESIDENT_BYTES  PRIVATE_BYTES
//! torrent INFO_HASH  DONE_BYTES  TOTAL_BYTES  UPLOADED_BYTES  STATUS  LIVE_PEERS  ERROR
//! ```
//!
//! and runs until stdin closes.

use std::{
    io::{Read, Write},
    num::NonZeroU32,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use membrane_core::{Engine, EngineOptions, process_memory};

fn main() -> anyhow::Result<()> {
    // Errors go to stderr, where the bench counts the engine's "self-check failed" lines.
    // MEMBRANE_TRACE=<filter> logs more, for debugging a bench run.
    let filter = std::env::var("MEMBRANE_TRACE").unwrap_or_else(|_| "error".into());
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new(filter))
        .with_writer(std::io::stderr)
        .init();
    let mut args = std::env::args().skip(1);
    let dir = args.next().expect("DIR");
    let port: u16 = args.next().expect("PORT").parse()?;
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
    opts.encryption = membrane_core::encryption_from_env().unwrap_or(opts.encryption);
    opts.listen_port = Some(port);
    // MEMBRANE_PUBLIC=1: DHT, peer exchange and local discovery on, for a real swarm
    // (tools/swarmbench/realswarm.py). Port mapping stays off.
    let public = std::env::var("MEMBRANE_PUBLIC").is_ok_and(|v| v == "1");
    opts.enable_dht = public;
    // MEMBRANE_PEX=1: peer exchange (and with it hole punching) on alone, for the NAT test
    // (tools/interop/holepunch.py).
    opts.enable_pex = public || std::env::var("MEMBRANE_PEX").is_ok_and(|v| v == "1");
    opts.enable_lsd = public;
    // MEMBRANE_UTP_ONLY=1: peers over uTP only, no TCP either way (tools/interop's --utp-only).
    opts.utp_only = std::env::var("MEMBRANE_UTP_ONLY").is_ok_and(|v| v == "1");
    // MEMBRANE_DHT_BOOTSTRAP=<ip:port,...>: DHT on, starting from these nodes only (the
    // bench's made-up DHT, tools/swarmbench/src/dht.rs).
    if let Ok(nodes) = std::env::var("MEMBRANE_DHT_BOOTSTRAP") {
        opts.enable_dht = true;
        opts.dht_bootstrap = Some(nodes.split(',').map(str::to_owned).collect());
    }
    opts.upnp = false;
    // MEMBRANE_RECORD=<dir>: record the swarm there (swarmbench dump reads it).
    opts.record_swarm = std::env::var_os("MEMBRANE_RECORD").map(Into::into);
    // MEMBRANE_SLOW_WRITES=<ms>: each block write waits this long, like a busy disk.
    opts.slow_writes = std::env::var("MEMBRANE_SLOW_WRITES")
        .ok()
        .and_then(|v| v.parse().ok())
        .map(Duration::from_millis);

    let engine = Engine::start(opts)?;
    for s in &sources {
        engine.add(s);
    }

    // The script closes stdin to stop us; also stops if it dies.
    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let _ = std::io::stdin().read_to_end(&mut Vec::new());
            stop.store(true, Ordering::Relaxed);
        });
    }

    let start = Instant::now();
    let mut out = std::io::stdout().lock();
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_secs(1));
        let (got, sent) = engine.transferred();
        let m = process_memory().unwrap_or_default();
        writeln!(
            out,
            "engine\t{:.1}\t{got}\t{sent}\t{}\t{}",
            start.elapsed().as_secs_f64(),
            m.resident,
            m.private
        )?;
        for r in engine.snapshot() {
            writeln!(
                out,
                "torrent\t{}\t{}\t{}\t{}\t{:?}\t{}\t{}",
                r.info_hash,
                r.done_bytes,
                r.total_bytes,
                r.uploaded_bytes,
                r.status,
                r.peers_live,
                r.error.unwrap_or_default().replace(['\t', '\n'], " "),
            )?;
        }
        out.flush()?;
    }
    Ok(())
}
