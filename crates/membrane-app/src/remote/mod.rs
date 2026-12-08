//! Using Membrane from somewhere else.
//!
//! The web interface (`WebServer`): a small page any browser on the network can open, served
//! from a thread of its own while Settings › Remote is on "Web interface" and a password is
//! set. The page signs in with that password and then reads the torrent list and sends
//! commands as JSON. Commands go to the app on the UI thread (`Command`), so the queue,
//! the data cap and the seeding rules apply to them as to the window's own buttons.
//!
//! Requests: `GET /` (the page, `app.css`, `app.js`), `POST /api/login {password}`,
//! `POST /api/logout`, `GET /api/state`, `POST /api/{pause,resume} {ids}`,
//! `POST /api/remove {ids, delete_files}`, `POST /api/add {link}`, `POST /api/add-file`
//! (the .torrent file as the body). Every `POST /api` needs an `X-Membrane: 1` header, which
//! another site's page can't send without asking first (CORS), and the sign-in cookie is
//! `SameSite=Strict` besides.

pub mod auth;

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    body::Bytes,
    extract::{ConnectInfo, DefaultBodyLimit, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use membrane_core::{Source, Status, TorrentRow};
use serde::{Deserialize, Serialize};

use auth::{Guesses, Sessions};

/// What the web page asked for, carried out by the app on the UI thread.
#[derive(Debug)]
pub enum Command {
    Pause(Vec<usize>),
    Resume(Vec<usize>),
    Remove { ids: Vec<usize>, delete_files: bool },
    /// A magnet or http(s) link, or an info hash.
    Add(Source),
}

type Sink = Box<dyn Fn(Command) + Send + Sync>;

struct Shared {
    /// The list and totals as JSON, replaced every second by the app.
    state: Mutex<Arc<str>>,
    password: Mutex<String>,
    local_only: AtomicBool,
    sessions: Mutex<Sessions>,
    guesses: Mutex<Guesses>,
    send: Sink,
}

/// The web interface while it is on. Dropping it stops serving.
pub struct WebServer {
    pub port: u16,
    shared: Arc<Shared>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

const COOKIE: &str = "membrane_session";
/// Largest .torrent file the page may send.
const MAX_TORRENT: usize = 16 << 20;

impl WebServer {
    /// Listens on `port` on every IPv4 address. Fails at once if the port is taken.
    pub fn start(
        port: u16,
        password: String,
        local_only: bool,
        send: impl Fn(Command) + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let listener = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))?;
        listener.set_nonblocking(true)?;
        let shared = Arc::new(Shared {
            state: Mutex::new(Arc::from("{\"torrents\":[]}")),
            password: Mutex::new(password),
            local_only: AtomicBool::new(local_only),
            sessions: Mutex::default(),
            guesses: Mutex::default(),
            send: Box::new(send),
        });
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let app = router(shared.clone());
        std::thread::Builder::new()
            .name("membrane-web".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .max_blocking_threads(1)
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => {
                        tracing::warn!("web interface: {e}");
                        return;
                    }
                };
                rt.block_on(async move {
                    let listener = match tokio::net::TcpListener::from_std(listener) {
                        Ok(l) => l,
                        Err(e) => {
                            tracing::warn!("web interface: {e}");
                            return;
                        }
                    };
                    let served = axum::serve(
                        listener,
                        app.into_make_service_with_connect_info::<SocketAddr>(),
                    )
                    .with_graceful_shutdown(async {
                        let _ = stopped.await;
                    });
                    if let Err(e) = served.await {
                        tracing::warn!("web interface: {e}");
                    }
                });
                // Connections still open (a page left open in a browser) are dropped here.
                rt.shutdown_timeout(Duration::from_millis(200));
            })?;
        tracing::info!("web interface on port {port}");
        Ok(Self {
            port,
            shared,
            stop: Some(stop),
        })
    }

    pub fn set_state(&self, json: String) {
        *self.shared.state.lock().unwrap() = Arc::from(json);
    }

    /// A new password signs every browser out.
    pub fn set_password(&self, hash: &str) {
        let mut p = self.shared.password.lock().unwrap();
        if *p != hash {
            *p = hash.to_owned();
            self.shared.sessions.lock().unwrap().clear();
        }
    }

    pub fn set_local_only(&self, on: bool) {
        self.shared.local_only.store(on, Ordering::Relaxed);
    }
}

impl Drop for WebServer {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

fn router(shared: Arc<Shared>) -> Router {
    Router::new()
        .route("/", get(|| page("text/html; charset=utf-8", include_str!("web/index.html"))))
        .route("/app.css", get(|| page("text/css; charset=utf-8", include_str!("web/app.css"))))
        .route("/app.js", get(|| page("text/javascript; charset=utf-8", include_str!("web/app.js"))))
        .route("/icon.png", get(|| async {
            ([(header::CONTENT_TYPE, "image/png")], include_bytes!("../../data/icon/app-64.png").as_slice())
        }))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/state", get(state))
        .route("/api/pause", post(pause))
        .route("/api/resume", post(resume))
        .route("/api/remove", post(remove))
        .route("/api/add", post(add))
        .route("/api/add-file", post(add_file).layer(DefaultBodyLimit::max(MAX_TORRENT)))
        .layer(middleware::from_fn_with_state(shared.clone(), guard))
        .with_state(shared)
}

/// Turns away browsers from outside the local network (when asked to), and requests that
/// change something but don't carry the `X-Membrane` header. Adds the security headers.
async fn guard(
    State(shared): State<Arc<Shared>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    let mut res = if shared.local_only.load(Ordering::Relaxed) && !auth::is_local(peer.ip()) {
        (StatusCode::FORBIDDEN, "This Membrane only answers on its local network.").into_response()
    } else if req.method() == axum::http::Method::POST
        && req.headers().get("x-membrane").is_none_or(|v| v != "1")
    {
        (StatusCode::FORBIDDEN, "Missing X-Membrane header.").into_response()
    } else {
        next.run(req).await
    };
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'self'; img-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"),
    );
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    if !h.contains_key(header::CACHE_CONTROL) {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    res
}

async fn page(kind: &'static str, body: &'static str) -> Response {
    ([(header::CONTENT_TYPE, kind)], body).into_response()
}

fn token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|kv| kv.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}

/// `Ok` for a signed-in browser.
fn signed_in(shared: &Shared, headers: &HeaderMap) -> Result<(), Response> {
    match token(headers) {
        Some(t) if shared.sessions.lock().unwrap().check(t, Instant::now()) => Ok(()),
        _ => Err((StatusCode::UNAUTHORIZED, "Sign in first.").into_response()),
    }
}

#[derive(Deserialize)]
struct Login {
    password: String,
}

async fn login(State(shared): State<Arc<Shared>>, Json(body): Json<Login>) -> Response {
    if let Some(wait) = shared.guesses.lock().unwrap().wait(Instant::now()) {
        let secs = wait.as_secs() + 1;
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, secs.to_string())],
            format!("Too many wrong passwords. Try again in {secs} seconds."),
        )
            .into_response();
    }
    let stored = shared.password.lock().unwrap().clone();
    let ok = tokio::task::spawn_blocking(move || auth::check_password(&stored, &body.password))
        .await
        .unwrap_or(false);
    if !ok {
        shared.guesses.lock().unwrap().wrong(Instant::now());
        tokio::time::sleep(Duration::from_millis(500)).await;
        return (StatusCode::UNAUTHORIZED, "Wrong password.").into_response();
    }
    let token = shared.sessions.lock().unwrap().add(Instant::now());
    let cookie = format!(
        "{COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}",
        auth::SESSION_IDLE.as_secs()
    );
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()
}

async fn logout(State(shared): State<Arc<Shared>>, headers: HeaderMap) -> Response {
    if let Some(t) = token(&headers) {
        shared.sessions.lock().unwrap().remove(t);
    }
    let cookie = format!("{COOKIE}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0");
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()
}

async fn state(State(shared): State<Arc<Shared>>, headers: HeaderMap) -> Response {
    if let Err(r) = signed_in(&shared, &headers) {
        return r;
    }
    let json = shared.state.lock().unwrap().clone();
    ([(header::CONTENT_TYPE, "application/json")], json.to_string()).into_response()
}

#[derive(Deserialize)]
struct Ids {
    ids: Vec<usize>,
}

#[derive(Deserialize)]
struct Removal {
    ids: Vec<usize>,
    #[serde(default)]
    delete_files: bool,
}

#[derive(Deserialize)]
struct Link {
    link: String,
}

fn done(shared: &Shared, cmd: Command) -> Response {
    (shared.send)(cmd);
    StatusCode::NO_CONTENT.into_response()
}

async fn pause(State(shared): State<Arc<Shared>>, headers: HeaderMap, Json(b): Json<Ids>) -> Response {
    signed_in(&shared, &headers).map_or_else(|r| r, |()| done(&shared, Command::Pause(b.ids)))
}

async fn resume(State(shared): State<Arc<Shared>>, headers: HeaderMap, Json(b): Json<Ids>) -> Response {
    signed_in(&shared, &headers).map_or_else(|r| r, |()| done(&shared, Command::Resume(b.ids)))
}

async fn remove(State(shared): State<Arc<Shared>>, headers: HeaderMap, Json(b): Json<Removal>) -> Response {
    signed_in(&shared, &headers).map_or_else(
        |r| r,
        |()| done(&shared, Command::Remove { ids: b.ids, delete_files: b.delete_files }),
    )
}

async fn add(State(shared): State<Arc<Shared>>, headers: HeaderMap, Json(b): Json<Link>) -> Response {
    if let Err(r) = signed_in(&shared, &headers) {
        return r;
    }
    match Source::parse(&b.link) {
        // Paths name files on this computer: not for a browser to pick.
        Some(s @ Source::Link(_)) => done(&shared, Command::Add(s)),
        _ => (StatusCode::BAD_REQUEST, "Not a magnet link, torrent link or info hash.").into_response(),
    }
}

async fn add_file(State(shared): State<Arc<Shared>>, headers: HeaderMap, body: Bytes) -> Response {
    if let Err(r) = signed_in(&shared, &headers) {
        return r;
    }
    // Every .torrent file is a bencoded dictionary.
    if !body.starts_with(b"d") {
        return (StatusCode::BAD_REQUEST, "Not a .torrent file.").into_response();
    }
    done(&shared, Command::Add(Source::Bytes(body)))
}

// ---- What the page shows ----

#[derive(Serialize)]
struct PageState<'a> {
    torrents: Vec<PageRow<'a>>,
    down: f64,
    up: f64,
    month_used: u64,
    /// 0: no cap.
    month_cap: u64,
    free_space: Option<u64>,
    version: &'static str,
}

#[derive(Serialize)]
struct PageRow<'a> {
    id: usize,
    name: &'a str,
    status: &'static str,
    size: u64,
    done: u64,
    uploaded: u64,
    down: f64,
    up: f64,
    /// Seconds left.
    eta: Option<u64>,
    peers: u32,
    error: Option<&'a str>,
    added: Option<i64>,
}

/// Everything else the page shows besides the list.
pub struct Totals {
    pub month_used: u64,
    pub month_cap: u64,
    pub free_space: Option<u64>,
}

pub fn state_json(rows: &[TorrentRow], t: Totals) -> String {
    let torrents = rows
        .iter()
        .map(|r| PageRow {
            id: r.id,
            name: &r.name,
            status: match r.status {
                Status::Queued => "queued",
                Status::Checking => "checking",
                Status::Fetching => "fetching",
                Status::Downloading => "downloading",
                Status::Seeding => "seeding",
                Status::Paused => "paused",
                Status::Stalled => "stalled",
                Status::Error => "error",
            },
            size: r.total_bytes,
            done: r.done_bytes,
            uploaded: r.uploaded_bytes,
            down: r.down_speed.round(),
            up: r.up_speed.round(),
            eta: r.eta.map(|d| d.as_secs()),
            peers: r.peers_live,
            error: r.error.as_deref(),
            added: r.added_at,
        })
        .collect();
    let state = PageState {
        torrents,
        down: rows.iter().map(|r| r.down_speed).sum::<f64>().round(),
        up: rows.iter().map(|r| r.up_speed).sum::<f64>().round(),
        month_used: t.month_used,
        month_cap: t.month_cap,
        free_space: t.free_space,
        version: env!("CARGO_PKG_VERSION"),
    };
    serde_json::to_string(&state).unwrap_or_default()
}

/// This computer's address on the local network, as a browser there would reach it: the
/// one the system would send from towards the internet. Nothing is sent.
pub fn local_address() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_unspecified()).then_some(ip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_token() {
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, HeaderValue::from_static("a=1; membrane_session=abc; b=2"));
        assert_eq!(token(&h), Some("abc"));
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, HeaderValue::from_static("membrane_sessionx=abc"));
        assert_eq!(token(&h), None);
    }

    /// The whole flow over a real socket: refused before signing in, a wrong password,
    /// signing in, reading the list, a command reaching the app.
    #[test]
    fn serves_and_signs_in() {
        use std::io::{Read, Write};
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let port = {
            let l = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            l.local_addr().unwrap().port()
        };
        let server = WebServer::start(port, auth::hash_password("starfall"), true, move |c| {
            let _ = tx.lock().unwrap().send(c);
        })
        .unwrap();
        server.set_state("{\"torrents\":[{\"id\":7}]}".into());
        let ask = |req: String| -> String {
            let mut s = std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            s.write_all(req.as_bytes()).unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        };
        let post = |path: &str, body: &str, extra: &str| {
            ask(format!(
                "POST {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\n\r\n{body}",
                body.len()
            ))
        };
        let get = |path: &str, extra: &str| {
            ask(format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n{extra}\r\n"))
        };

        assert!(get("/", "").starts_with("HTTP/1.1 200"));
        assert!(get("/api/state", "").starts_with("HTTP/1.1 401"));
        // No X-Membrane header: refused before the password is even looked at.
        assert!(post("/api/login", "{\"password\":\"starfall\"}", "").starts_with("HTTP/1.1 403"));
        assert!(post("/api/login", "{\"password\":\"nope\"}", "X-Membrane: 1\r\n").starts_with("HTTP/1.1 401"));
        let res = post("/api/login", "{\"password\":\"starfall\"}", "X-Membrane: 1\r\n");
        assert!(res.starts_with("HTTP/1.1 204"), "{res}");
        let cookie = res
            .lines()
            .find_map(|l| l.strip_prefix("set-cookie: "))
            .and_then(|c| c.split(';').next())
            .unwrap()
            .to_owned();
        let with = format!("Cookie: {cookie}\r\n");
        let res = get("/api/state", &with);
        assert!(res.starts_with("HTTP/1.1 200") && res.ends_with("{\"torrents\":[{\"id\":7}]}"), "{res}");
        let res = post("/api/pause", "{\"ids\":[7]}", &format!("X-Membrane: 1\r\n{with}"));
        assert!(res.starts_with("HTTP/1.1 204"), "{res}");
        assert!(matches!(rx.recv_timeout(Duration::from_secs(2)), Ok(Command::Pause(ids)) if ids == [7]));
        // A file path is not something the page may add.
        let res = post("/api/add", "{\"link\":\"/tmp/x.torrent\"}", &format!("X-Membrane: 1\r\n{with}"));
        assert!(res.starts_with("HTTP/1.1 400"), "{res}");
        // A new password signs everyone out.
        server.set_password(&auth::hash_password("moonforge"));
        assert!(get("/api/state", &with).starts_with("HTTP/1.1 401"));
    }
}
