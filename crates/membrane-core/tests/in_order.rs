//! "Download pieces in order": a torrent added with it fills its file from the start,
//! without fetching the last piece early, and the setting can be read back.

use std::{
    net::{Ipv4Addr, SocketAddr},
    num::NonZeroU32,
    path::PathBuf,
    sync::{Arc, atomic::AtomicU64, mpsc},
    time::{Duration, Instant},
};

use membrane_core::{AddRequest, CreateRequest, Engine, EngineOptions, Source, Status, Want};

fn quiet(dir: PathBuf) -> EngineOptions {
    let mut opts = EngineOptions::new(dir);
    opts.enable_dht = false;
    opts.upnp = false;
    opts.enable_pex = false;
    opts.enable_lsd = false;
    opts
}

#[test]
fn pieces_arrive_in_order() {
    let base: PathBuf =
        std::env::temp_dir().join(format!("membrane-in-order-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let shared = base.join("seed");
    std::fs::create_dir_all(&shared).unwrap();
    let file = shared.join("Starfall.mkv");
    // 64 pieces of 64 KiB.
    let data: Vec<u8> = (0..4 * 1024 * 1024u32)
        .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
        .collect();
    std::fs::write(&file, &data).unwrap();

    let seeder = Engine::start(quiet(base.join("seeder"))).unwrap();
    let (tx, rx) = mpsc::channel();
    let torrent = base.join("Starfall.torrent");
    let _task = seeder.create_torrent(
        CreateRequest {
            version: membrane_core::TorrentVersion::Hybrid,
            path: file.clone(),
            trackers: vec![],
            web_seeds: Vec::new(),
            private: false,
            comment: None,
            piece_length: Some(64 * 1024),
            name: None,
            save_to: torrent.clone(),
            seed: true,
        },
        Arc::new(AtomicU64::new(0)),
        move |r| {
            let _ = tx.send(r.map_err(|e| format!("{e:#}")));
        },
    );
    rx.recv_timeout(Duration::from_secs(60)).unwrap().unwrap();
    let port = seeder.port_status().port;

    // Slow enough to look at it half way.
    let mut opts = quiet(base.join("leecher"));
    opts.initial_peers = vec![SocketAddr::from((Ipv4Addr::LOCALHOST, port))];
    opts.download_limit = NonZeroU32::new(512 * 1024);
    let leecher = Engine::start(opts).unwrap();
    leecher.add_with(AddRequest {
        sequential: true,
        ..AddRequest::new(Source::parse(torrent.to_str().unwrap()).unwrap())
    });

    let end = Instant::now() + Duration::from_secs(60);
    let detail = loop {
        assert!(
            Instant::now() < end,
            "no progress: {:?}",
            leecher.snapshot()
        );
        if let Some(r) = leecher.snapshot().into_iter().find(|r| !r.pending)
            && let Some(d) = leecher.detail(
                r.id,
                Want {
                    cells: 64,
                    pieces: true,
                    piece_files: true,
                    ..Default::default()
                },
            )
            && d.have_pieces >= 16
        {
            assert!(leecher.sequential(r.id));
            assert_ne!(
                r.status,
                Status::Seeding,
                "finished before it could be looked at"
            );
            break d;
        }
        std::thread::sleep(Duration::from_millis(50));
    };

    assert_eq!(detail.cells.len(), 64);
    let have: Vec<bool> = detail.cells.iter().map(|c| c.have == c.pieces).collect();
    // Without the setting the last piece comes second.
    assert!(!have[63], "the last piece came early: {have:?}");
    // Everything done is at the front, give or take the pieces still on their way.
    let done = have.iter().filter(|h| **h).count();
    let first_gap = have.iter().position(|h| !h).unwrap();
    assert!(first_gap + 8 >= done, "pieces out of order: {have:?}");

    // The piece map: every piece, in files that cover them all, each one the seeder has.
    assert_eq!(detail.pieces.len(), detail.total_pieces as usize);
    let mut next = 0;
    for f in &detail.piece_files {
        assert!(
            f.first_piece <= next && !f.skipped,
            "{:?}",
            detail.piece_files
        );
        next = next.max(f.first_piece + f.pieces);
    }
    assert_eq!(next, detail.total_pieces);
    // The names of some of them.
    let index: Vec<u32> = detail.piece_files.iter().map(|f| f.index).collect();
    let names = leecher.file_paths(leecher.snapshot()[0].id, &index);
    assert_eq!(names.len(), index.len());
    assert!(names.iter().all(|n| !n.is_empty()), "{names:?}");
    assert_eq!(
        leecher.file_paths(leecher.snapshot()[0].id, &index[index.len() - 1..]),
        names[names.len() - 1..]
    );
    // Every piece we have came from the one seeder, so it has them (it may still be
    // checking the rest of its own).
    let have: Vec<_> = detail
        .pieces
        .iter()
        .filter(|p| p.state == membrane_core::PieceMark::Have)
        .collect();
    assert!(!have.is_empty());
    assert!(have.iter().all(|p| p.peers == 1), "{:?}", detail.pieces);
    assert!(detail.pieces.iter().all(|p| p.peers <= 1));

    drop(leecher);
    drop(seeder);
    let _ = std::fs::remove_dir_all(&base);
}
