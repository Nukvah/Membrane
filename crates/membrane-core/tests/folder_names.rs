//! A torrent's name becomes a folder. Whatever the name is, the folder is in the save folder.

use std::time::{Duration, Instant};

use membrane_core::{AddRequest, Engine, EngineOptions, Source};

#[test]
fn a_torrents_name_cannot_lead_out_of_the_save_folder() {
    let base = std::env::temp_dir().join(format!("membrane-folder-names-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let saves = base.join("deep/saves");
    let mut opts = EngineOptions::new(base.join("downloads"));
    opts.enable_dht = false;
    opts.upnp = false;
    opts.enable_pex = false;
    opts.enable_lsd = false;
    let engine = Engine::start(opts).unwrap();
    let outside = base.join("outside").display().to_string();
    for (n, name) in ["../../outside", &outside, ".."].into_iter().enumerate() {
        let mut torrent = format!(
            "d4:infod5:filesld6:lengthi5e4:pathl5:a.bineed6:lengthi{}e4:pathl5:b.bineee4:name{}:{name}12:piece lengthi32768e6:pieces20:",
            n + 1,
            name.len()
        )
        .into_bytes();
        torrent.extend([0; 20]);
        torrent.extend(b"ee");
        engine.add_with(AddRequest {
            save_dir: Some(saves.clone()),
            root_folder: Some(name.to_owned()),
            ..AddRequest::new(Source::Bytes(torrent.into()))
        });
        let end = Instant::now() + Duration::from_secs(20);
        while engine.snapshot().iter().filter(|r| !r.pending).count() <= n {
            assert!(Instant::now() < end, "{name}: {:?}", engine.snapshot());
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    for r in engine.snapshot() {
        assert_eq!(r.folder.parent(), Some(&*saves), "{}", r.name);
        assert!(r.folder.file_name().is_some(), "{}", r.name);
    }
    assert!(!base.join("outside").exists());
    drop(engine);
    let _ = std::fs::remove_dir_all(&base);
}
