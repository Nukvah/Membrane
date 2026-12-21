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

pub use imp::Watcher;

#[cfg(target_os = "linux")]
mod imp {
    use super::{Event, Spec, wanted};
    use std::{
        collections::HashMap,
        ffi::{CString, OsStr},
        os::unix::ffi::OsStrExt,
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
        wake: libc::c_int,
        thread: Option<JoinHandle<()>>,
    }

    impl Watcher {
        pub fn start(specs: Vec<Spec>, out: impl Fn(Event) + Send + 'static) -> Option<Self> {
            // SAFETY: plain syscalls; the fds are owned by the thread (inotify, pipe read end)
            // and by Watcher (pipe write end) and closed by them.
            let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
            if fd < 0 {
                tracing::warn!(
                    "watched folders: inotify: {}",
                    std::io::Error::last_os_error()
                );
                return None;
            }
            let mut p = [0; 2];
            if unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } != 0 {
                unsafe { libc::close(fd) };
                return None;
            }
            let shared = Arc::new(Mutex::new(Shared {
                next: Some(specs),
                stop: false,
            }));
            let s = shared.clone();
            let thread = std::thread::Builder::new()
                .name("watched folders".into())
                .stack_size(128 * 1024)
                .spawn(move || run(fd, p[0], s, out))
                .ok()?;
            Some(Self {
                shared,
                wake: p[1],
                thread: Some(thread),
            })
        }

        /// Watches these folders from now on, instead of the ones before.
        pub fn set(&self, specs: Vec<Spec>) {
            self.shared.lock().unwrap().next = Some(specs);
            self.poke();
        }

        fn poke(&self) {
            let b = 1u8;
            // SAFETY: writing one byte to our own pipe.
            unsafe { libc::write(self.wake, (&b as *const u8).cast(), 1) };
        }
    }

    impl Drop for Watcher {
        fn drop(&mut self) {
            self.shared.lock().unwrap().stop = true;
            self.poke();
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
            unsafe { libc::close(self.wake) };
        }
    }

    struct Watch {
        folder: u32,
        dir: PathBuf,
        root: bool,
        subfolders: bool,
    }

    fn add(fd: libc::c_int, dir: &Path, root: bool) -> Option<i32> {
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
        let wd = unsafe { libc::inotify_add_watch(fd, c.as_ptr(), mask) };
        (wd >= 0).then_some(wd)
    }

    fn watch_tree(
        fd: libc::c_int,
        wds: &mut HashMap<i32, Watch>,
        s: &Spec,
        dir: &Path,
        count: &mut usize,
    ) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            if *count >= MAX_DIRS {
                return;
            }
            if e.file_type().is_ok_and(|t| t.is_dir()) {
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
                    watch_tree(fd, wds, s, &p, count);
                }
            }
        }
    }

    fn run(fd: libc::c_int, wake: libc::c_int, shared: Arc<Mutex<Shared>>, out: impl Fn(Event)) {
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
                    unsafe { libc::inotify_rm_watch(fd, *wd) };
                }
                wds.clear();
                for s in &specs {
                    match add(fd, &s.path, true) {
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
                                watch_tree(fd, &mut wds, s, &s.path, &mut n);
                            }
                        }
                        None => out(Event::Gone { folder: s.id }),
                    }
                }
            }
            let mut fds = [
                libc::pollfd {
                    fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: wake,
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
                let mut drain = [0u8; 64];
                while unsafe { libc::read(wake, drain.as_mut_ptr().cast(), drain.len()) } > 0 {}
            }
            if fds[0].revents == 0 {
                continue;
            }
            loop {
                let len = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
                if len <= 0 {
                    break;
                }
                read_events(fd, &buf[..len as usize], &mut wds, &out);
            }
        }
        for wd in wds.keys() {
            unsafe { libc::inotify_rm_watch(fd, *wd) };
        }
        unsafe {
            libc::close(fd);
            libc::close(wake);
        }
    }

    fn read_events(
        fd: libc::c_int,
        mut b: &[u8],
        wds: &mut HashMap<i32, Watch>,
        out: &impl Fn(Event),
    ) {
        const HEAD: usize = std::mem::size_of::<libc::inotify_event>();
        while b.len() >= HEAD {
            // SAFETY: the kernel writes whole events; read_unaligned copes with the byte buffer.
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
                            unsafe { libc::inotify_rm_watch(fd, k) };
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
    use super::{Event, Spec, wanted};
    use std::{
        ffi::OsString,
        os::windows::ffi::{OsStrExt, OsStringExt},
        path::PathBuf,
        sync::{Arc, Mutex},
        thread::JoinHandle,
    };
    use windows_sys::Win32::{
        Foundation::{
            CloseHandle, ERROR_NOTIFY_ENUM_DIR, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
            WAIT_OBJECT_0,
        },
        Storage::FileSystem::{
            CreateFileW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED, FILE_ACTION_RENAMED_NEW_NAME,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
            FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
            FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
            OPEN_EXISTING, ReadDirectoryChangesW,
        },
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects},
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
        wake: Handle,
        thread: Option<JoinHandle<()>>,
    }

    /// A handle that may cross threads (the event is only set, the thread owns the rest).
    struct Handle(HANDLE);
    unsafe impl Send for Handle {}
    unsafe impl Sync for Handle {}

    impl Watcher {
        pub fn start(specs: Vec<Spec>, out: impl Fn(Event) + Send + 'static) -> Option<Self> {
            // SAFETY: an auto-reset event, closed in drop.
            let ev = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
            if ev.is_null() {
                return None;
            }
            let shared = Arc::new(Mutex::new(Shared {
                next: Some(specs),
                stop: false,
            }));
            let s = shared.clone();
            let wake = Handle(ev);
            let w2 = Handle(ev);
            let thread = std::thread::Builder::new()
                .name("watched folders".into())
                .stack_size(128 * 1024)
                .spawn(move || run(w2, s, out))
                .ok()?;
            Some(Self {
                shared,
                wake,
                thread: Some(thread),
            })
        }

        pub fn set(&self, specs: Vec<Spec>) {
            self.shared.lock().unwrap().next = Some(specs);
            unsafe { SetEvent(self.wake.0) };
        }
    }

    impl Drop for Watcher {
        fn drop(&mut self) {
            self.shared.lock().unwrap().stop = true;
            unsafe { SetEvent(self.wake.0) };
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
            unsafe { CloseHandle(self.wake.0) };
        }
    }

    struct Dir {
        folder: u32,
        path: PathBuf,
        subfolders: bool,
        handle: HANDLE,
        event: HANDLE,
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
            let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
            if event.is_null() {
                unsafe { CloseHandle(handle) };
                return None;
            }
            let mut ov: Box<OVERLAPPED> = Box::new(unsafe { std::mem::zeroed() });
            ov.hEvent = event;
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
                    self.handle,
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
            unsafe {
                if self.armed {
                    CancelIoEx(self.handle, &*self.ov);
                    let mut n = 0;
                    GetOverlappedResult(self.handle, &*self.ov, &mut n, 1);
                }
                CloseHandle(self.handle);
                CloseHandle(self.event);
            }
        }
    }

    fn run(wake: Handle, shared: Arc<Mutex<Shared>>, out: impl Fn(Event)) {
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
            let mut handles: Vec<HANDLE> = vec![wake.0];
            handles.extend(dirs.iter().map(|d| d.event));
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
            let ok = unsafe { GetOverlappedResult(d.handle, &*d.ov, &mut n, 0) } != 0;
            // The read is over either way.
            d.armed = false;
            let folder = d.folder;
            if !ok {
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
                let bytes: &[u8] =
                    unsafe { std::slice::from_raw_parts(d.buf.as_ptr().cast(), n as usize) };
                let mut at = 0usize;
                loop {
                    if at + std::mem::size_of::<FILE_NOTIFY_INFORMATION>() > bytes.len() {
                        break;
                    }
                    // SAFETY: entries are DWORD-aligned inside the buffer the call filled.
                    let info: &FILE_NOTIFY_INFORMATION =
                        unsafe { &*(bytes.as_ptr().add(at).cast()) };
                    let len = info.FileNameLength as usize / 2;
                    let name: &[u16] =
                        unsafe { std::slice::from_raw_parts(info.FileName.as_ptr(), len) };
                    let path = d.path.join(OsString::from_wide(name));
                    if matches!(
                        info.Action,
                        FILE_ACTION_ADDED | FILE_ACTION_MODIFIED | FILE_ACTION_RENAMED_NEW_NAME
                    ) && wanted(&path)
                    {
                        out(Event::File { folder, path });
                    }
                    if info.NextEntryOffset == 0 {
                        break;
                    }
                    at += info.NextEntryOffset as usize;
                }
            }
            unsafe { windows_sys::Win32::System::Threading::ResetEvent(d.event) };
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

#[cfg(windows)]
pub fn is_network(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Component, Prefix};
    let root = match path.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::UNC(..) | Prefix::VerbatimUNC(..) => return true,
            Prefix::Disk(l) | Prefix::VerbatimDisk(l) => format!("{}:\\", l as char),
            _ => return false,
        },
        _ => return false,
    };
    let wide: Vec<u16> = std::ffi::OsStr::new(&root)
        .encode_wide()
        .chain(Some(0))
        .collect();
    // DRIVE_REMOTE = 4
    unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(wide.as_ptr()) == 4 }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn is_network(_: &Path) -> bool {
    true
}
