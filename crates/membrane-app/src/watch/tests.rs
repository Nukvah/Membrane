use super::*;
use std::sync::{Arc, Mutex};

/// A fresh folder under the system's temp folder, removed when dropped.
struct Tmp(PathBuf);

impl Tmp {
    fn new(name: &str) -> Self {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("membrane-watch-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn no_events() -> impl Fn(os::Event) + Clone + Send + 'static {
    |_| {}
}

/// A Watch whose folders are listed by hand (no system watcher).
fn watch_with(state: &Path, folder: &Path) -> (Watch, u32) {
    let mut w = Watch::load(Some(state));
    let id = w.add_folder(folder, false, &no_events());
    w.watcher = None;
    (w, id)
}

fn settle(w: &mut Watch) -> Vec<Take> {
    std::thread::sleep(SETTLE + Duration::from_millis(100));
    w.tick(&no_events())
}

#[test]
fn magnet_files() {
    assert_eq!(
        magnet_in("\u{feff}magnet:?xt=urn:btih:abc\n"),
        Some("magnet:?xt=urn:btih:abc".into())
    );
    assert_eq!(
        magnet_in("[InternetShortcut]\nURL=x\n  MAGNET:?xt=urn:btih:abc  "),
        Some("MAGNET:?xt=urn:btih:abc".into())
    );
    assert_eq!(magnet_in("https://example.org/a.torrent"), None);
    assert!(takes(Path::new("a/b.TORRENT"), false));
    assert!(takes(Path::new("b.magnet"), true));
    assert!(!takes(Path::new("b.magnet"), false));
    assert!(!takes(Path::new("b.torrent.crdownload"), true));
    assert!(!takes(Path::new("b.torrent.added"), true));
}

#[test]
fn files_settle_then_are_taken_once() {
    let state = Tmp::new("state");
    let dir = Tmp::new("dir");
    let (mut w, id) = watch_with(&state.0, &dir.0);
    let f = dir.0.join("one.torrent");
    std::fs::write(&f, b"d4:infod4:name1:aee").unwrap();
    w.noticed(id, f.clone(), false);
    // Not yet: it has to sit still for a second.
    assert!(w.tick(&no_events()).is_empty());
    let t = settle(&mut w);
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].path, f);
    // While it is being read, a second notice doesn't queue it again.
    w.noticed(id, f.clone(), false);
    assert!(settle(&mut w).is_empty());
    w.finish(
        &t[0],
        Done {
            state: EntryState::Added,
            name: "a".into(),
            ..Default::default()
        },
    );
    assert_eq!(w.folder(id).unwrap().added, 1);
    // Taken: the same file isn't taken again, also after a restart.
    w.noticed(id, f.clone(), false);
    assert!(settle(&mut w).is_empty());
    let (mut w2, _) = (Watch::load(Some(&state.0)), ());
    w2.watcher = None;
    w2.scan(id);
    assert!(settle(&mut w2).is_empty());
    assert_eq!(w2.logs[&id][0].state, EntryState::Added);
    // A new file with the same name (another size) is.
    std::fs::write(&f, b"d4:infod4:name2:bbee").unwrap();
    w2.noticed(id, f.clone(), false);
    assert_eq!(settle(&mut w2).len(), 1);
}

#[test]
fn subfolders_only_when_asked() {
    let state = Tmp::new("state");
    let dir = Tmp::new("dir");
    std::fs::create_dir_all(dir.0.join("inner")).unwrap();
    let (mut w, id) = watch_with(&state.0, &dir.0);
    let f = dir.0.join("inner").join("deep.torrent");
    std::fs::write(&f, b"x").unwrap();
    w.noticed(id, f.clone(), false);
    w.scan(id);
    assert!(settle(&mut w).is_empty());
    let mut fo = w.folder(id).unwrap().clone();
    fo.subfolders = true;
    w.set_folder(fo, &no_events());
    w.watcher = None;
    assert_eq!(settle(&mut w).len(), 1);
}

#[test]
fn files_already_there_wait_for_an_answer() {
    let state = Tmp::new("state");
    let dir = Tmp::new("dir");
    for i in 0..3 {
        std::fs::write(dir.0.join(format!("{i}.torrent")), b"x").unwrap();
    }
    std::fs::write(dir.0.join("notes.txt"), b"x").unwrap();
    let (mut w, id) = watch_with(&state.0, &dir.0);
    assert_eq!(w.folder(id).unwrap().existing.len(), 3);
    w.scan(id);
    assert!(
        settle(&mut w).is_empty(),
        "waits for Add these / Leave them"
    );
    w.existing(id, false);
    w.scan(id);
    assert!(settle(&mut w).is_empty(), "left alone for good");

    let dir2 = Tmp::new("dir2");
    std::fs::write(dir2.0.join("a.torrent"), b"x").unwrap();
    let id2 = w.add_folder(&dir2.0, false, &no_events());
    w.watcher = None;
    w.existing(id2, true);
    assert_eq!(settle(&mut w).len(), 1);
}

#[test]
fn many_at_once_are_held_until_asked() {
    let state = Tmp::new("state");
    let dir = Tmp::new("dir");
    let (mut w, id) = watch_with(&state.0, &dir.0);
    w.cfg.settings.ask_above = 3;
    for i in 0..5 {
        let f = dir.0.join(format!("{i}.torrent"));
        std::fs::write(&f, b"x").unwrap();
        w.noticed(id, f, false);
    }
    assert!(settle(&mut w).is_empty());
    assert_eq!(w.held[&id].len(), 5);
    assert_eq!(w.logs[&id][0].state, EntryState::Held);
    assert_eq!(w.problems(None), 1);
    // More arriving while some are held join them.
    let f = dir.0.join("late.torrent");
    std::fs::write(&f, b"x").unwrap();
    w.noticed(id, f, false);
    assert!(settle(&mut w).is_empty());
    assert_eq!(w.held[&id].len(), 6);
    let key = w.logs[&id][0].key;
    assert!(w.retry(id, key));
    assert_eq!(settle(&mut w).len(), 6);
    assert_eq!(w.problems(None), 0);
}

#[test]
fn unreadable_files_are_tried_again_then_given_up() {
    let state = Tmp::new("state");
    let dir = Tmp::new("dir");
    let (mut w, id) = watch_with(&state.0, &dir.0);
    let f = dir.0.join("busy.torrent");
    std::fs::write(&f, b"x").unwrap();
    w.noticed(id, f, false);
    let t = settle(&mut w).remove(0);
    w.read_failed(t.clone(), "still open in another program");
    assert!(w.tick(&no_events()).is_empty(), "waits before trying again");
    std::thread::sleep(Duration::from_millis(2100));
    let t2 = w.tick(&no_events());
    assert_eq!(t2.len(), 1);
    assert_eq!(t2[0].tries, 1);
    // Past the limit it is listed as failed, and counts as a problem.
    let old = Take {
        first: Instant::now() - GIVE_UP - Duration::from_secs(1),
        ..t2[0].clone()
    };
    w.read_failed(old, "still open in another program");
    assert_eq!(w.logs[&id][0].state, EntryState::Failed);
    assert_eq!(w.problems(Some(id)), 1);
    w.ack();
    assert_eq!(w.problems(None), 0);
}

#[test]
fn a_missing_folder_is_noticed() {
    let state = Tmp::new("state");
    let dir = Tmp::new("dir");
    let (mut w, id) = watch_with(&state.0, &dir.0);
    std::fs::remove_dir_all(&dir.0).unwrap();
    w.sync(&no_events());
    assert_eq!(w.state(w.folder(id).unwrap()), FolderState::Missing);
    assert!(w.busy());
}

#[test]
fn rename_afterwards() {
    let dir = Tmp::new("dir");
    let f = dir.0.join("a.torrent");
    std::fs::write(&f, b"x").unwrap();
    std::fs::write(dir.0.join("a.torrent.added"), b"old").unwrap();
    assert_eq!(afterwards(&f, After::Rename), "Renamed to .added");
    assert!(!f.exists());
    assert!(dir.0.join("a.torrent.2.added").exists());
    assert_eq!(
        afterwards(&dir.0.join("gone.torrent"), After::Leave),
        "File left where it is"
    );
}

/// One entry as `ReadDirectoryChangesW` writes it.
fn entry(next: u32, action: u32, len: u32, name: &str) -> Vec<u8> {
    let mut b: Vec<u8> = [next, action, len]
        .iter()
        .flat_map(|n| n.to_le_bytes())
        .collect();
    b.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
    b
}

fn read_changes(b: &[u8]) -> Vec<(u32, String)> {
    os::changes(b)
        .map(|(a, n)| (a, String::from_utf16_lossy(&n)))
        .collect()
}

#[test]
fn windows_changes_are_read() {
    let mut b = entry(24, 1, 10, "a.txt");
    b.resize(24, 0);
    b.extend(entry(0, 5, 4, "é.xyz"));
    let both = [(1, "a.txt".to_owned()), (5, "é.".to_owned())];
    assert_eq!(read_changes(&b), both);
    assert!(read_changes(&[]).is_empty());
}

#[test]
fn windows_changes_never_point_outside_the_buffer() {
    // A name longer than the buffer, even one whose end overflows.
    assert!(read_changes(&entry(0, 1, 12, "a.txt")).is_empty());
    assert!(read_changes(&entry(0, 1, u32::MAX, "a.txt")).is_empty());
    // The next entry past the end, and one cut short.
    let ok = [(1, "a.txt".to_owned())];
    assert_eq!(read_changes(&entry(4000, 1, 10, "a.txt")), ok);
    assert_eq!(read_changes(&entry(20, 1, 10, "a.txt")), ok);
    // Every start of a good buffer.
    let whole = entry(0, 1, 10, "a.txt");
    for n in 0..whole.len() {
        assert!(read_changes(&whole[..n]).is_empty());
    }
}

/// Runs on Windows, where the shell and the system's notifications are the real ones.
#[cfg(windows)]
mod on_windows {
    use super::*;

    #[test]
    fn notifications() {
        let dir = Tmp::new("dir");
        let other = Tmp::new("other");
        let got: Arc<Mutex<Vec<os::Event>>> = Arc::default();
        let g = got.clone();
        let spec = |id, path: &Path| os::Spec {
            id,
            path: path.to_owned(),
            subfolders: true,
        };
        let w = os::Watcher::start(vec![spec(7, &dir.0)], move |e| g.lock().unwrap().push(e))
            .expect("started");
        let wait = |pred: &dyn Fn(&os::Event) -> bool| {
            for _ in 0..100 {
                if got.lock().unwrap().iter().any(pred) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            false
        };
        let file = |id: u32, end: &'static str| move |e: &os::Event| matches!(e, os::Event::File { folder, path } if *folder == id && path.ends_with(end));
        std::thread::sleep(Duration::from_millis(300));
        std::fs::create_dir(dir.0.join("sub")).unwrap();
        std::fs::write(dir.0.join("b.txt"), b"x").unwrap();
        std::fs::write(dir.0.join("sub").join("Mirelle é.torrent"), b"x").unwrap();
        assert!(wait(&file(7, "sub/Mirelle é.torrent")));
        assert!(!got.lock().unwrap().iter().any(file(7, "b.txt")));
        // Folders changed again and again with a read outstanding on each.
        for _ in 0..50 {
            w.set(vec![spec(7, &dir.0), spec(8, &other.0)]);
            std::fs::write(dir.0.join("c.torrent"), b"x").unwrap();
        }
        std::thread::sleep(Duration::from_millis(300));
        std::fs::write(other.0.join("d.torrent"), b"x").unwrap();
        assert!(wait(&file(8, "d.torrent")));
        // More changes than the buffer holds: every file is named, or a new look is asked for.
        got.lock().unwrap().clear();
        for i in 0..2000 {
            std::fs::write(other.0.join(format!("Starfall {i}.torrent")), b"x").unwrap();
        }
        assert!(
            wait(&|e| *e == os::Event::Rescan { folder: 8 })
                || wait(&file(8, "Starfall 1999.torrent"))
        );
        std::fs::remove_dir_all(&other.0).unwrap();
        assert!(wait(&|e| *e == os::Event::Gone { folder: 8 }));
        drop(w);
    }

    #[test]
    fn recycle_bin() {
        let dir = Tmp::new("dir");
        let f = dir.0.join("Starfall.torrent");
        std::fs::write(&f, b"x").unwrap();
        // The same file as a network drive's: no Recycle Bin there, so it must stay.
        let text = f.display().to_string();
        let share = PathBuf::from(format!(r"\\localhost\{}$\{}", &text[..1], &text[3..]));
        assert!(store::recycle(&share).is_err());
        assert!(f.exists());
        assert!(store::recycle(Path::new("Starfall.torrent")).is_err());
        if os::has_recycle_bin(&f) {
            store::recycle(&f).unwrap();
            assert!(!f.exists());
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn folders_nested_very_deep_are_fine() {
    let dir = Tmp::new("deep");
    // About as deep as a path may be.
    let mut p = dir.0.clone();
    while p.as_os_str().len() < 4000 {
        p.push("d");
    }
    std::fs::create_dir_all(&p).unwrap();
    let w = os::Watcher::start(
        vec![os::Spec {
            id: 1,
            path: dir.0.clone(),
            subfolders: true,
        }],
        |_| {},
    )
    .expect("inotify");
    std::thread::sleep(Duration::from_millis(500));
    drop(w);
}

#[cfg(target_os = "linux")]
#[test]
fn system_notifications() {
    let dir = Tmp::new("dir");
    let got: Arc<Mutex<Vec<os::Event>>> = Arc::default();
    let g = got.clone();
    let w = os::Watcher::start(
        vec![os::Spec {
            id: 7,
            path: dir.0.clone(),
            subfolders: true,
        }],
        move |e| g.lock().unwrap().push(e),
    )
    .expect("inotify");
    let wait = |pred: &dyn Fn(&[os::Event]) -> bool| {
        for _ in 0..50 {
            if pred(&got.lock().unwrap()) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        false
    };
    std::thread::sleep(Duration::from_millis(100));
    // Written in place: reported once closed.
    std::fs::write(dir.0.join("a.torrent"), b"x").unwrap();
    // Not ours.
    std::fs::write(dir.0.join("b.txt"), b"x").unwrap();
    // Downloaded under a temporary name, then renamed (as browsers do).
    std::fs::write(dir.0.join("c.torrent.part"), b"x").unwrap();
    std::fs::rename(dir.0.join("c.torrent.part"), dir.0.join("c.torrent")).unwrap();
    assert!(wait(&|e| e
        .iter()
        .filter(|e| matches!(e, os::Event::File { .. }))
        .count()
        == 2));
    let names: Vec<String> = got
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            os::Event::File { folder: 7, path } => {
                Some(path.file_name().unwrap().to_string_lossy().into_owned())
            }
            _ => None,
        })
        .collect();
    assert_eq!(names, ["a.torrent", "c.torrent"]);
    // A new subfolder is watched too.
    std::fs::create_dir(dir.0.join("sub")).unwrap();
    assert!(wait(&|e| e.contains(&os::Event::Rescan { folder: 7 })));
    std::thread::sleep(Duration::from_millis(100));
    std::fs::write(dir.0.join("sub").join("d.torrent"), b"x").unwrap();
    assert!(wait(&|e| e.iter().any(
        |e| matches!(e, os::Event::File { path, .. } if path.ends_with("sub/d.torrent"))
    )));
    // The folder goes away.
    std::fs::remove_dir_all(&dir.0).unwrap();
    assert!(wait(&|e| e.contains(&os::Event::Gone { folder: 7 })));
    drop(w);
}

#[cfg(target_os = "linux")]
#[test]
fn nothing_runs_without_folders() {
    let state = Tmp::new("state");
    let dir = Tmp::new("dir");
    let mut w = Watch::load(Some(&state.0));
    w.sync(&no_events());
    assert!(!w.watching() && !w.busy());
    let id = w.add_folder(&dir.0, false, &no_events());
    assert!(w.watching());
    let off = WatchSettings {
        on: false,
        ..w.cfg.settings.clone()
    };
    w.set_settings(off, &no_events());
    assert!(!w.watching() && !w.busy());
    let on = WatchSettings {
        on: true,
        ..w.cfg.settings.clone()
    };
    w.set_settings(on, &no_events());
    assert!(w.watching());
    w.remove_folder(id, &no_events());
    assert!(!w.watching() && !w.busy());
}

#[cfg(target_os = "linux")]
#[test]
fn trash() {
    let home = Tmp::new("home");
    let dir = Tmp::new("dir");
    let f = dir.0.join("x y.torrent");
    std::fs::write(&f, b"x").unwrap();
    store::recycle_to(&f, &home.0).unwrap();
    assert!(!f.exists());
    assert!(home.0.join("Trash/files/x y.torrent").exists());
    let info = std::fs::read_to_string(home.0.join("Trash/info/x y.torrent.trashinfo")).unwrap();
    assert!(info.contains("x%20y.torrent"), "{info}");
}
