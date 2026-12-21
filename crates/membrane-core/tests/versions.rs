//! Which BitTorrent version a torrent is, its info hashes and the magnet links Membrane
//! hands out for each: v1, v2 only and hybrid torrents made from the same folder.

use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicU64, mpsc},
    time::{Duration, Instant},
};

use membrane_core::{CreateRequest, Engine, EngineOptions, TorrentVersion, Want};

#[test]
fn each_version_shows_its_hashes_and_magnet_links() {
    let base: PathBuf =
        std::env::temp_dir().join(format!("membrane-versions-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let folder = base.join("Starfall");
    std::fs::create_dir_all(&folder).unwrap();
    let data: Vec<u8> = (0..300_000u32)
        .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
        .collect();
    std::fs::write(folder.join("Moonforge.bin"), &data).unwrap();

    let mut opts = EngineOptions::new(base.join("downloads"));
    opts.enable_dht = false;
    opts.upnp = false;
    opts.enable_pex = false;
    opts.enable_lsd = false;
    let engine = Engine::start(opts).unwrap();

    for (n, version) in [
        TorrentVersion::V1,
        TorrentVersion::V2,
        TorrentVersion::Hybrid,
    ]
    .into_iter()
    .enumerate()
    {
        let (tx, rx) = mpsc::channel();
        let _task = engine.create_torrent(
            CreateRequest {
                version,
                path: folder.clone(),
                trackers: vec![],
                web_seeds: Vec::new(),
                private: false,
                comment: None,
                piece_length: Some(64 * 1024),
                name: None,
                save_to: base.join(format!("Starfall-{n}.torrent")),
                seed: true,
            },
            Arc::new(AtomicU64::new(0)),
            move |r| {
                let _ = tx.send(r.map_err(|e| format!("{e:#}")));
            },
        );
        rx.recv_timeout(Duration::from_secs(60)).unwrap().unwrap();
    }

    // Each new torrent shows up in the list; find them by version.
    let end = Instant::now() + Duration::from_secs(30);
    let details = loop {
        let ds: Vec<_> = engine
            .snapshot()
            .iter()
            .filter_map(|r| engine.detail(r.id, Want::default()).map(|d| (r.id, d)))
            .collect();
        if ds.len() == 3 {
            break ds;
        }
        assert!(Instant::now() < end, "three torrents never showed up");
        std::thread::sleep(Duration::from_millis(100));
    };
    let find = |v: TorrentVersion| {
        details
            .iter()
            .find(|(_, d)| d.version == v)
            .unwrap_or_else(|| panic!("no {v:?} torrent"))
    };
    let btih = |h: &str| format!("xt=urn:btih:{h}");
    let btmh = |h: &str| format!("xt=urn:btmh:1220{h}");
    let link = |id: usize, v: TorrentVersion| engine.magnet_link(id, v).unwrap();

    // v1: one hash, a btih link whatever is asked for.
    let (id, d) = find(TorrentVersion::V1);
    assert_eq!(d.info_hash.len(), 40);
    assert!(d.info_hash_v2.is_empty());
    for v in [TorrentVersion::Hybrid, TorrentVersion::V2] {
        let l = link(*id, v);
        assert!(
            l.starts_with(&format!("magnet:?{}", btih(&d.info_hash))),
            "{l}"
        );
        assert!(!l.contains("btmh"), "{l}");
    }

    // v2 only: the full v2 hash, a btmh link (never the truncated hash as a btih).
    let (id, d) = find(TorrentVersion::V2);
    assert_eq!(d.info_hash_v2.len(), 64);
    assert_eq!(
        d.info_hash,
        d.info_hash_v2[..40],
        "the wire hash is the truncated v2"
    );
    for v in [TorrentVersion::Hybrid, TorrentVersion::V1] {
        let l = link(*id, v);
        assert!(
            l.starts_with(&format!("magnet:?{}", btmh(&d.info_hash_v2))),
            "{l}"
        );
        assert!(!l.contains("btih"), "{l}");
    }

    // Hybrid: both hashes; the link carries both, or just the one asked for.
    let (id, d) = find(TorrentVersion::Hybrid);
    assert_eq!(d.info_hash.len(), 40);
    assert_eq!(d.info_hash_v2.len(), 64);
    assert_ne!(d.info_hash, d.info_hash_v2[..40]);
    let both = link(*id, TorrentVersion::Hybrid);
    assert!(
        both.starts_with(&format!(
            "magnet:?{}&{}",
            btih(&d.info_hash),
            btmh(&d.info_hash_v2)
        )),
        "{both}"
    );
    let v1 = link(*id, TorrentVersion::V1);
    assert!(
        v1.contains(&btih(&d.info_hash)) && !v1.contains("btmh"),
        "{v1}"
    );
    let v2 = link(*id, TorrentVersion::V2);
    assert!(
        v2.contains(&btmh(&d.info_hash_v2)) && !v2.contains("btih"),
        "{v2}"
    );
    // Every link names the torrent.
    for l in [&both, &v1, &v2] {
        assert!(l.contains("&dn=Starfall"), "{l}");
    }

    drop(engine);
    let _ = std::fs::remove_dir_all(&base);
}
