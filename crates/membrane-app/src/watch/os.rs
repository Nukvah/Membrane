//! The system's file notifications for watched folders: inotify on Linux,
//! `ReadDirectoryChangesW` on Windows. One thread for every folder, started with the first
//! folder and stopped with the last; it sleeps in the kernel until something changes.
//!
//! Only names ending in `.torrent` or `.magnet` are passed on. Folders are opened so that
//! other programs can still rename, move or delete them.

use std::path::{Path, PathBuf};

/// What the thread tells the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A torrent or magnet file was written, moved or copied in.
    File { folder: u32, path: PathBuf },
    /// Notifications were lost (a full buffer, a new subfolder): list the folder again.
    Rescan { folder: u32 },
    /// The folder went away (deleted, moved, its drive unplugged).
    Gone { folder: u32 },
}

/// A folder to watch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub id: u32,
    pub path: PathBuf,
    pub subfolders: bool,
}

/// A name the watcher cares about.
pub fn wanted(name: &Path) -> bool {
    name.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("torrent") || e.eq_ignore_ascii_case("magnet"))
}

/// The deepest subfolder looked at, counted from the watched folder.
pub const MAX_DEPTH: usize = 16;

/// The changes in a buffer `ReadDirectoryChangesW` filled: what happened and the name in
/// UTF-16. Every length in it is checked, so an entry that points outside the buffer (a
/// network drive's changes come from the other computer) ends the walk instead of reading
/// memory that isn't ours.
#[cfg(any(windows, test))]
pub fn changes(buf: &[u8]) -> impl Iterator<Item = (u32, Vec<u16>)> {
    // FILE_NOTIFY_INFORMATION: next entry's offset, action, name length in bytes, name.
    const HEAD: usize = 12;
    let mut rest = Some(buf);
    std::iter::from_fn(move || {
        let b = rest.take()?;
        let word = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
        let (next, action, len) = (word(0)? as usize, word(4)?, word(8)? as usize);
        let name = b.get(HEAD..HEAD.checked_add(len)?)?;
        if next != 0 {
            rest = b.get(next..);
        }
        let name = name.chunks_exact(2);
        Some((
            action,
            name.map(|c| u16::from_le_bytes([c[0], c[1]])).collect(),
        ))
    })
}

pub use imp::Watcher;

#[cfg(target_os = "linux")]
mod imp {
    use super::{Event, MAX_DEPTH, Spec, wanted};
    use std::{
        collections::HashMap,
        ffi::{CString, OsStr},
        fs::File,
        io::{PipeReader, PipeWriter, Read, Write},
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::ffi::OsStrExt,
        },
        path::{Path, PathBuf},
        sync::{Arc, Mutex},
        thread::JoinHandle,
    };

    /// Subfolders watched per folder at most (each costs the kernel ~1 KB).
    const MAX_DIRS: usize = 4000;

    struct Shared {
        /// Set by the app; the thread takes it when woken.
        next: Option<Vec<Spec>>,
        stop: bool,
    }

    pub struct Watcher {
        shared: Arc<Mutex<Shared>>,
        wake: PipeWriter,
        thread: Option<JoinHandle<()>>,
    }

    impl Watcher {
        pub fn start(specs: Vec<Spec>, out: impl Fn(Event) + Send + 'static) -> Option<Self> {
            // SAFETY: plain call without pointers.
            let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
            if fd < 0 {
                tracing::warn!(
                    "watched folders: inotify: {}",
                    std::io::Error::last_os_error()
                );
                return None;
            }
            // SAFETY: a descriptor just opened, owned by nothing else.
            let events = unsafe { File::from_raw_fd(fd) };
            let (asleep, wake) = std::io::pipe().ok()?;
            let shared = Arc::new(Mutex::new(Shared {
                next: Some(specs),
                stop: false,
            }));
            let s = shared.clone();
            let thread = std::thread::Builder::new()
                .name("watched folders".into())
                .stack_size(128 * 1024)
                .spawn(move || run(events, asleep, s, out))
                .ok()?;
            Some(Self {
                shared,
                wake,
                thread: Some(thread),
            })
        }

        /// Watches these folders from now on, instead of the ones before.
        pub fn set(&self, specs: Vec<Spec>) {
            self.shared.lock().unwrap().next = Some(specs);
            self.poke();
        }

        fn poke(&self) {
            let _ = (&self.wake).write(&[1]);
        }
    }

    impl Drop for Watcher {
        fn drop(&mut self) {
            self.shared.lock().unwrap().stop = true;
            self.poke();
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    struct Watch {
        folder: u32,
        dir: PathBuf,
        root: bool,
        subfolders: bool,
    }

    fn add(fd: &File, dir: &Path, root: bool) -> Option<i32> {
        let c = CString::new(dir.as_os_str().as_bytes()).ok()?;
        let mut mask = libc::IN_CLOSE_WRITE
            | libc::IN_MOVED_TO
            | libc::IN_CREATE
            | libc::IN_ONLYDIR
            | libc::IN_EXCL_UNLINK;
        if root {
            mask |= libc::IN_DELETE_SELF | libc::IN_MOVE_SELF;
        }
        // SAFETY: c is a valid C string.
        let wd = unsafe { libc::inotify_add_watch(fd.as_raw_fd(), c.as_ptr(), mask) };
        (wd >= 0).then_some(wd)
    }

    fn remove(fd: &File, wd: i32) {
        // SAFETY: plain call without pointers; an unknown number is only refused.
        unsafe { libc::inotify_rm_watch(fd.as_raw_fd(), wd) };
    }

    /// Watches the folders under `dir`. A list instead of a call per level: folders nested
    /// deep enough would run this thread's small stack out.
    fn watch_tree(
        fd: &File,
        wds: &mut HashMap<i32, Watch>,
        s: &Spec,
        dir: &Path,
        count: &mut usize,
    ) {
        let depth = dir.strip_prefix(&s.path).map_or(0, |p| p.iter().count());
        let mut dirs = vec![(dir.to_path_buf(), depth)];
        while let Some((dir, depth)) = dirs.pop() {
            if depth >= MAX_DEPTH {
                continue;
            }
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in rd.flatten() {
                if *count >= MAX_DIRS {
                    return;
                }
                if !e.file_type().is_ok_and(|t| t.is_dir()) {
                    continue;
                }
                let p = e.path();
                if let Some(wd) = add(fd, &p, false) {
                    *count += 1;
                    wds.insert(
                        wd,
                        Watch {
                            folder: s.id,
                            dir: p.clone(),
                            root: false,
                            subfolders: true,
                        },
                    );
                    dirs.push((p, depth + 1));
                }
            }
        }
    }

    fn run(mut fd: File, mut wake: PipeReader, shared: Arc<Mutex<Shared>>, out: impl Fn(Event)) {
        let mut wds: HashMap<i32, Watch> = HashMap::new();
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            let (next, stop) = {
                let mut s = shared.lock().unwrap();
                (s.next.take(), s.stop)
            };
            if stop {
                break;
            }
            if let Some(specs) = next {
                for wd in wds.keys() {
                    remove(&fd, *wd);
                }
                wds.clear();
                for s in &specs {
                    match add(&fd, &s.path, true) {
                        Some(wd) => {
                            wds.insert(
                                wd,
                                Watch {
                                    folder: s.id,
                                    dir: s.path.clone(),
                                    root: true,
                                    subfolders: s.subfolders,
                                },
                            );
                            if s.subfolders {
                                let mut n = 0;
                                watch_tree(&fd, &mut wds, s, &s.path, &mut n);
                            }
                        }
                        None => out(Event::Gone { folder: s.id }),
                    }
                }
            }
            let mut fds = [
                libc::pollfd {
                    fd: fd.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: wake.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            // SAFETY: two valid pollfds; sleeps until a notification or a poke.
            let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
            if n < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if fds[1].revents != 0 {
                // Something is there, so this doesn't wait; more than 64 wakes only wake again.
                let _ = wake.read(&mut [0; 64]);
            }
            if fds[0].revents == 0 {
                continue;
            }
            // Until it has nothing more (it never waits).
            while let Ok(len @ 1..) = fd.read(&mut buf) {
                read_events(&fd, &buf[..len], &mut wds, &out);
            }
        }
    }

    fn read_events(fd: &File, mut b: &[u8], wds: &mut HashMap<i32, Watch>, out: &impl Fn(Event)) {
        const HEAD: usize = std::mem::size_of::<libc::inotify_event>();
        while b.len() >= HEAD {
            // SAFETY: b holds at least HEAD bytes, any bytes make a valid inotify_event (plain
            // numbers), and read_unaligned copes with the byte buffer.
            let ev: libc::inotify_event = unsafe { std::ptr::read_unaligned(b.as_ptr().cast()) };
            let name_len = ev.len as usize;
            let raw = &b[HEAD..(HEAD + name_len).min(b.len())];
            let name = &raw[..raw.iter().position(|c| *c == 0).unwrap_or(raw.len())];
            b = &b[(HEAD + name_len).min(b.len())..];

            if ev.mask & libc::IN_Q_OVERFLOW != 0 {
                let mut folders: Vec<u32> = wds.values().map(|w| w.folder).collect();
                folders.sort_unstable();
                folders.dedup();
                for f in folders {
                    out(Event::Rescan { folder: f });
                }
                continue;
            }
            let Some(w) = wds.get(&ev.wd) else { continue };
            let folder = w.folder;
            if ev.mask & (libc::IN_DELETE_SELF | libc::IN_MOVE_SELF | libc::IN_UNMOUNT) != 0
                || (ev.mask & libc::IN_IGNORED != 0 && w.root)
            {
                if w.root {
                    // The kernel drops the watch; the subfolders' go with the folder.
                    let gone: Vec<i32> = wds
                        .iter()
                        .filter(|(_, x)| x.folder == folder)
                        .map(|(k, _)| *k)
                        .collect();
                    for k in gone {
                        if k != ev.wd {
                            remove(fd, k);
                        }
                        wds.remove(&k);
                    }
                    out(Event::Gone { folder });
                } else {
                    wds.remove(&ev.wd);
                }
                continue;
            }
            if ev.mask & libc::IN_IGNORED != 0 {
                wds.remove(&ev.wd);
                continue;
            }
            if name.is_empty() {
                continue;
            }
            let path = w.dir.join(OsStr::from_bytes(name));
            if ev.mask & libc::IN_ISDIR != 0 {
                if w.subfolders && ev.mask & (libc::IN_CREATE | libc::IN_MOVED_TO) != 0 {
                    let spec = Spec {
                        id: folder,
                        path: path.clone(),
                        subfolders: true,
                    };
                    if let Some(wd) = add(fd, &path, false) {
                        wds.insert(
                            wd,
                            Watch {
                                folder,
                                dir: path.clone(),
                                root: false,
                                subfolders: true,
                            },
                        );
                        let mut n = wds.values().filter(|x| x.folder == folder).count();
                        watch_tree(fd, wds, &spec, &path, &mut n);
                    }
                    // Files may have landed before the watch was in place.
                    out(Event::Rescan { folder });
                }
                continue;
            }
            // A file made by create() is only ready once closed; IN_CREATE alone is skipped.
            if ev.mask & (libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO) != 0 && wanted(&path) {
                out(Event::File { folder, path });
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{Event, Spec, changes, wanted};
    use std::{
        ffi::OsString,
        os::windows::{
            ffi::{OsStrExt, OsStringExt},
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
        path::PathBuf,
        sync::{Arc, Mutex},
        thread::JoinHandle,
    };
    use windows_sys::Win32::{
        Foundation::{
            ERROR_NOTIFY_ENUM_DIR, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
        },
        Storage::FileSystem::{
            CreateFileW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED, FILE_ACTION_RENAMED_NEW_NAME,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
            FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
            ReadDirectoryChangesW,
        },
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Threading::{CreateEventW, INFINITE, ResetEvent, SetEvent, WaitForMultipleObjects},
        },
    };

    /// WaitForMultipleObjects takes 64 handles; one is the wake event.
    pub const MAX_FOLDERS: usize = 63;
    const BUF: usize = 16 * 1024;

    struct Shared {
        next: Option<Vec<Spec>>,
        stop: bool,
    }

    pub struct Watcher {
        shared: Arc<Mutex<Shared>>,
        wake: Arc<OwnedHandle>,
        thread: Option<JoinHandle<()>>,
    }

    /// A new event: `manual` ones stay set until reset.
    fn event(manual: bool) -> Option<OwnedHandle> {
        // SAFETY: null for "no attributes" and "no name"; the handle is new and only ours.
        unsafe {
            let e = CreateEventW(std::ptr::null(), manual as i32, 0, std::ptr::null());
            (!e.is_null()).then(|| OwnedHandle::from_raw_handle(e))
        }
    }

    impl Watcher {
        pub fn start(specs: Vec<Spec>, out: impl Fn(Event) + Send + 'static) -> Option<Self> {
            let wake = Arc::new(event(false)?);
            let shared = Arc::new(Mutex::new(Shared {
                next: Some(specs),
                stop: false,
            }));
            let s = shared.clone();
            let w = wake.clone();
            let thread = std::thread::Builder::new()
                .name("watched folders".into())
                .stack_size(128 * 1024)
                .spawn(move || run(w, s, out))
                .ok()?;
            Some(Self {
                shared,
                wake,
                thread: Some(thread),
            })
        }

        pub fn set(&self, specs: Vec<Spec>) {
            self.shared.lock().unwrap().next = Some(specs);
            self.poke();
        }

        fn poke(&self) {
            // SAFETY: an event handle that lives as long as self.
            unsafe { SetEvent(self.wake.as_raw_handle()) };
        }
    }

    impl Drop for Watcher {
        fn drop(&mut self) {
            self.shared.lock().unwrap().stop = true;
            self.poke();
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    struct Dir {
        folder: u32,
        path: PathBuf,
        subfolders: bool,
        handle: OwnedHandle,
        event: OwnedHandle,
        ov: Box<OVERLAPPED>,
        /// DWORD-aligned, as the call needs.
        buf: Vec<u32>,
        /// A read is outstanding: it must be cancelled before the buffer goes.
        armed: bool,
    }

    impl Dir {
        fn open(s: &Spec) -> Option<Self> {
            let wide: Vec<u16> = s.path.as_os_str().encode_wide().chain(Some(0)).collect();
            // SAFETY: wide is NUL-terminated; every share flag, so the folder can still be
            // renamed, moved or deleted by others.
            let handle = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    FILE_LIST_DIRECTORY,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                    std::ptr::null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                return None;
            }
            // SAFETY: just opened, owned by nothing else.
            let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
            let event = event(true)?;
            // SAFETY: plain numbers and pointers, for which zero is the documented start value.
            let mut ov: Box<OVERLAPPED> = Box::new(unsafe { std::mem::zeroed() });
            ov.hEvent = event.as_raw_handle();
            let mut d = Self {
                folder: s.id,
                path: s.path.clone(),
                subfolders: s.subfolders,
                handle,
                event,
                ov,
                buf: vec![0; BUF / 4],
                armed: false,
            };
            d.arm().then_some(d)
        }

        fn arm(&mut self) -> bool {
            // SAFETY: buf and ov live as long as the Dir, which cancels the call before freeing them.
            self.armed = unsafe {
                ReadDirectoryChangesW(
                    self.handle.as_raw_handle(),
                    self.buf.as_mut_ptr().cast(),
                    BUF as u32,
                    self.subfolders as i32,
                    FILE_NOTIFY_CHANGE_FILE_NAME
                        | FILE_NOTIFY_CHANGE_SIZE
                        | FILE_NOTIFY_CHANGE_LAST_WRITE,
                    std::ptr::null_mut(),
                    &mut *self.ov,
                    None,
                ) != 0
            };
            self.armed
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            if !self.armed {
                return;
            }
            let h = self.handle.as_raw_handle();
            // SAFETY: the handle is open and ov is the outstanding read's. Waiting for its end
            // (done or cancelled) means Windows no longer writes to ov or buf after this.
            unsafe {
                CancelIoEx(h, &*self.ov);
                let mut n = 0;
                GetOverlappedResult(h, &*self.ov, &mut n, 1);
            }
        }
    }

    fn run(wake: Arc<OwnedHandle>, shared: Arc<Mutex<Shared>>, out: impl Fn(Event)) {
        let mut dirs: Vec<Dir> = Vec::new();
        loop {
            let (next, stop) = {
                let mut s = shared.lock().unwrap();
                (s.next.take(), s.stop)
            };
            if stop {
                break;
            }
            if let Some(specs) = next {
                dirs.clear();
                for s in specs.iter().take(MAX_FOLDERS) {
                    match Dir::open(s) {
                        Some(d) => dirs.push(d),
                        None => out(Event::Gone { folder: s.id }),
                    }
                }
            }
            let mut handles: Vec<HANDLE> = vec![wake.as_raw_handle()];
            handles.extend(dirs.iter().map(|d| d.event.as_raw_handle()));
            // SAFETY: valid handles; sleeps until a change or a wake.
            let r = unsafe {
                WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, INFINITE)
            };
            let i = r.wrapping_sub(WAIT_OBJECT_0) as usize;
            if i == 0 || i >= handles.len() {
                continue;
            }
            let d = &mut dirs[i - 1];
            let mut n = 0u32;
            // SAFETY: the read behind d's event, which has ended; ov is still its own.
            let ok =
                unsafe { GetOverlappedResult(d.handle.as_raw_handle(), &*d.ov, &mut n, 0) } != 0;
            // The read is over either way.
            d.armed = false;
            let folder = d.folder;
            if !ok {
                // SAFETY: plain call.
                let e = unsafe { GetLastError() };
                if e == ERROR_NOTIFY_ENUM_DIR && d.arm() {
                    out(Event::Rescan { folder });
                } else {
                    dirs.remove(i - 1);
                    out(Event::Gone { folder });
                }
                continue;
            }
            if n == 0 {
                // The buffer overflowed: the changes are lost, list the folder instead.
                out(Event::Rescan { folder });
            } else {
                let n = (n as usize).min(BUF);
                // SAFETY: buf is BUF bytes, all initialised, and no read writes to it until arm().
                let bytes = unsafe { std::slice::from_raw_parts(d.buf.as_ptr().cast::<u8>(), n) };
                for (action, name) in changes(bytes) {
                    let path = d.path.join(OsString::from_wide(&name));
                    if matches!(
                        action,
                        FILE_ACTION_ADDED | FILE_ACTION_MODIFIED | FILE_ACTION_RENAMED_NEW_NAME
                    ) && wanted(&path)
                    {
                        out(Event::File { folder, path });
                    }
                }
            }
            // SAFETY: d's own event.
            unsafe { ResetEvent(d.event.as_raw_handle()) };
            if !d.arm() {
                dirs.remove(i - 1);
                out(Event::Gone { folder });
            }
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    use super::{Event, Spec};
    /// No notifications here: every folder is looked at now and then instead.
    pub struct Watcher;
    impl Watcher {
        pub fn start(_: Vec<Spec>, _: impl Fn(Event) + Send + 'static) -> Option<Self> {
            None
        }
        pub fn set(&self, _: Vec<Spec>) {}
    }
}

/// How many folders the system watcher takes; the rest are looked at now and then.
#[cfg(windows)]
pub const MAX_NOTIFIED: usize = imp::MAX_FOLDERS;
#[cfg(not(windows))]
pub const MAX_NOTIFIED: usize = 4096;

/// A network share: its changes aren't reported reliably, so it is listed now and then.
#[cfg(target_os = "linux")]
pub fn is_network(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: plain numbers, for which zero is valid.
    let mut s: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: c is a valid path, s a buffer of the right type.
    if unsafe { libc::statfs(c.as_ptr(), &mut s) } != 0 {
        return false;
    }
    // NFS, SMB, CIFS, SMB2, Coda, AFS, 9P, Ceph.
    matches!(
        s.f_type as u32,
        0x6969
            | 0x517B
            | 0xFF534D42
            | 0xFE534D42
            | 0x73757245
            | 0x5346414F
            | 0x01021997
            | 0x00C36400
    )
}

/// What kind of drive a path is on (`GetDriveTypeW`); None for paths without a drive letter.
#[cfg(windows)]
fn drive_type(path: &Path) -> Option<u32> {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(p)) = path.components().next() else {
        return None;
    };
    let (Prefix::Disk(l) | Prefix::VerbatimDisk(l)) = p.kind() else {
        return None;
    };
    let root = [l as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: root is NUL-terminated.
    Some(unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) })
}

#[cfg(windows)]
pub fn is_network(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    const DRIVE_REMOTE: u32 = 4;
    let share = matches!(path.components().next(), Some(Component::Prefix(p))
        if matches!(p.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..)));
    share || drive_type(path) == Some(DRIVE_REMOTE)
}

/// Whether files deleted here can go to the Recycle Bin: only built-in drives have one.
#[cfg(windows)]
pub fn has_recycle_bin(path: &Path) -> bool {
    const DRIVE_FIXED: u32 = 3;
    drive_type(path) == Some(DRIVE_FIXED)
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn is_network(_: &Path) -> bool {
    true
}
