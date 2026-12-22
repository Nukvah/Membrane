//! One Membrane per state folder. A second start (a magnet link clicked in the browser, a
//! .torrent opened from the file manager) hands its arguments to the running app and quits.
//!
//! The first instance holds a lock on `<state>/instance.lock` and listens on a loopback TCP
//! port. Port and a random token are in `<state>/instance`, readable only by this user on
//! Linux; a message without the right token is ignored.

use std::{
    fs::File,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// The message `--quit` sends: quit, as Quit in the tray menu does.
pub const QUIT: &str = "--quit";

/// Largest message accepted from another start.
const MAX_MESSAGE: usize = 1 << 20;
/// How long another start may take to say what it wants.
const MESSAGE_TIME: Duration = Duration::from_secs(2);

pub enum Claim {
    /// This is the only instance; keep the guard for as long as the app runs.
    First(Guard),
    /// Another instance runs and has the arguments now.
    Handed,
}

/// Holds the lock. Dropping it lets the next start become the first instance.
pub struct Guard {
    _lock: Option<File>,
    listener: Option<TcpListener>,
    token: String,
}

impl Guard {
    /// A guard that keeps nothing (`--no-state`): every start is on its own.
    pub fn none() -> Self {
        Self {
            _lock: None,
            listener: None,
            token: String::new(),
        }
    }

    /// Call `on_message` (on a background thread) with the arguments of every later start.
    /// No arguments means "show the window".
    pub fn listen(&mut self, on_message: impl Fn(Vec<String>) + Send + 'static) {
        let Some(listener) = self.listener.take() else {
            return;
        };
        let token = self.token.clone();
        let spawned = std::thread::Builder::new()
            .name("instance".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else {
                        std::thread::sleep(Duration::from_millis(100));
                        continue;
                    };
                    match read_message(stream, &token) {
                        Some(args) => on_message(args),
                        None => tracing::info!("ignored a message on the instance port"),
                    }
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("instance listener: {e}");
        }
    }
}

/// Become the first instance for `state`, or hand `args` to the one already running.
/// With `quiet` and no arguments (a start at login while Membrane already runs), the running
/// one is left alone instead of showing its window.
pub fn claim(state: &Path, args: &[String], quiet: bool) -> anyhow::Result<Claim> {
    std::fs::create_dir_all(state)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(state.join("instance.lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            if !(quiet && args.is_empty()) {
                send(state, args)?;
            }
            return Ok(Claim::Handed);
        }
        Err(std::fs::TryLockError::Error(e)) => {
            // A file system without locks: run without the single-instance check.
            tracing::warn!("instance lock: {e}");
            return Ok(Claim::First(Guard::none()));
        }
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    let token = crate::remote::auth::new_token();
    write_private(&state.join("instance"), &format!("{port} {token}\n"))?;
    Ok(Claim::First(Guard {
        _lock: Some(lock),
        listener: Some(listener),
        token,
    }))
}

/// Ask the Membrane running for `state` to quit and wait until it has let go of the folder
/// (an installer replacing the program needs it gone). `Ok(false)`: none was running.
pub fn quit_running(state: &Path, wait: Duration) -> anyhow::Result<bool> {
    let Ok(lock) = File::options()
        .write(true)
        .open(state.join("instance.lock"))
    else {
        return Ok(false);
    };
    if lock.try_lock().is_ok() {
        return Ok(false);
    }
    send(state, &[QUIT.to_owned()])?;
    let deadline = Instant::now() + wait;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(true),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100))
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                anyhow::bail!("Membrane did not quit within {} s", wait.as_secs())
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
        }
    }
}

/// Started by the updater (`--after-update`): wait, up to `wait`, for the old Membrane to let
/// go of `state`, so this start becomes the first instance instead of handing over to it.
pub fn wait_until_free(state: &Path, wait: Duration) {
    let Ok(lock) = File::options()
        .write(true)
        .open(state.join("instance.lock"))
    else {
        return;
    };
    let deadline = Instant::now() + wait;
    while Instant::now() < deadline {
        if lock.try_lock().is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Send `args` to the running instance. It may still be starting up, so try for a few seconds.
fn send(state: &Path, args: &[String]) -> anyhow::Result<()> {
    let args = absolute(args);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match try_send(state, &args) {
            Ok(()) => return Ok(()),
            Err(e) if Instant::now() >= deadline => {
                anyhow::bail!("Membrane is already running but did not answer: {e:#}")
            }
            Err(_) => std::thread::sleep(Duration::from_millis(150)),
        }
    }
}

fn try_send(state: &Path, args: &[String]) -> anyhow::Result<()> {
    let info = std::fs::read_to_string(state.join("instance"))?;
    let mut parts = info.split_whitespace();
    let port: u16 = parts.next().unwrap_or_default().parse()?;
    let token = parts.next().unwrap_or_default();
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(1))?;
    s.set_read_timeout(Some(Duration::from_secs(3)))?;
    allow_foreground();
    let mut text = format!("{token}\n");
    for a in args {
        text.push_str(a);
        text.push('\n');
    }
    s.write_all(text.as_bytes())?;
    s.shutdown(std::net::Shutdown::Write)?;
    let mut reply = String::new();
    s.read_to_string(&mut reply)?;
    anyhow::ensure!(reply.trim() == "ok", "unexpected answer");
    Ok(())
}

/// Anyone on this computer can connect, and one caller is served at a time: without the
/// token it is let go at once, and a slow one after `MESSAGE_TIME`.
fn read_message(mut stream: TcpStream, token: &str) -> Option<Vec<String>> {
    let deadline = Instant::now() + MESSAGE_TIME;
    let mut text = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        stream
            .set_read_timeout(Some(left.max(Duration::from_millis(1))))
            .ok()?;
        let n = stream.read(&mut buf).ok()?;
        text.extend_from_slice(&buf[..n]);
        let known = text.len().min(token.len());
        if text[..known] != token.as_bytes()[..known] || text.len() > MAX_MESSAGE {
            return None;
        }
        if n == 0 {
            break;
        }
    }
    let text = String::from_utf8(text).ok()?;
    let mut lines = text.lines();
    if lines.next()? != token {
        return None;
    }
    let args: Vec<String> = lines.filter(|l| !l.is_empty()).map(str::to_owned).collect();
    let _ = stream.write_all(b"ok\n");
    Some(args)
}

/// File paths as full paths: the running app has its own working folder.
fn absolute(args: &[String]) -> Vec<String> {
    args.iter()
        .filter(|a| !a.contains('\n'))
        .map(|a| {
            let p = PathBuf::from(a);
            if !a.contains("://") && !a.starts_with("magnet:") && p.exists() {
                std::path::absolute(&p)
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| a.clone())
            } else {
                a.clone()
            }
        })
        .collect()
}

fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let mut o = File::options();
    o.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)?.write_all(text.as_bytes())
}

/// Let the running instance bring its window to the front: Windows only lets the app
/// the user just started do that, so this start passes the right on.
fn allow_foreground() {
    #[cfg(windows)]
    // SAFETY: plain call without pointers.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
            windows_sys::Win32::UI::WindowsAndMessaging::ASFW_ANY,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn second_start_hands_over_its_arguments() {
        let dir = std::env::temp_dir().join(format!("membrane-instance-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let Claim::First(mut guard) = claim(&dir, &[], false).unwrap() else {
            panic!("first")
        };
        let (tx, rx) = mpsc::channel();
        guard.listen(move |args| tx.send(args).unwrap());

        let magnet =
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Starfall".to_owned();
        assert!(matches!(
            claim(&dir, std::slice::from_ref(&magnet), false).unwrap(),
            Claim::Handed
        ));
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            vec![magnet]
        );
        assert!(matches!(claim(&dir, &[], false).unwrap(), Claim::Handed));
        assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap().is_empty());

        // A wrong token is ignored.
        let info = std::fs::read_to_string(dir.join("instance")).unwrap();
        let port: u16 = info.split_whitespace().next().unwrap().parse().unwrap();
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        s.write_all(b"nope\nmagnet:?xt=x\n").unwrap();
        s.shutdown(std::net::Shutdown::Write).unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(500)).is_err());

        // Someone who connects and trickles bytes doesn't keep other starts out.
        let trickle = std::thread::spawn(move || {
            let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            for _ in 0..40 {
                if s.write_all(b"n").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        });
        let _silent = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert!(matches!(claim(&dir, &[], false).unwrap(), Claim::Handed));
        assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap().is_empty());
        trickle.join().unwrap();

        // --quit hands over the quit message and waits for the lock.
        let dir2 = dir.clone();
        let quitter =
            std::thread::spawn(move || quit_running(&dir2, Duration::from_secs(5)).unwrap());
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            vec![QUIT.to_owned()]
        );
        drop(guard);
        assert!(quitter.join().unwrap());
        assert!(!quit_running(&dir, Duration::from_secs(1)).unwrap());

        // Gone: the next start is the first again.
        assert!(matches!(claim(&dir, &[], false).unwrap(), Claim::First(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
