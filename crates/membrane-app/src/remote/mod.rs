//! Using Membrane from somewhere else.
//!
//! One server (`Server`) for both remote modes, on a thread of its own:
//! - **Web interface** (`Kind::Web`): plain HTTP, a small page any browser on the network
//!   can open, served while Settings › Remote is on "Web interface" and a password is set.
//! - **Linked** (`Kind::Linked`): TLS between two Membranes, see `link`. A paired
//!   controller is let in by its certificate; `/link/*` pairs a new one.
//!
//! Both answer the same `/api` requests.
//!
//! The web page signs in with the password, then reads the torrent list and sends commands
//! as JSON. Commands go to the app on the UI thread (`Command`), so the queue,
//! the data cap and the seeding rules apply to them as to the window's own buttons.
//!
//! Requests: `GET /` (the page, `app.css`, `app.js`), `POST /api/login {password}`,
//! `POST /api/logout`, `GET /api/state`, `POST /api/{pause,resume} {ids}`,
//! `POST /api/remove {ids, delete_files}`, `POST /api/add {link}`, `POST /api/add-file`
//! (the .torrent file as the body). Every `POST /api` needs an `X-Membrane: 1` header, which
//! another site's page can't send without asking first (CORS), and the sign-in cookie is
//! `SameSite=Strict` besides.

pub mod auth;
pub mod control;
pub mod link;

use std::{
    collections::{HashMap, HashSet},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    Extension, Json, Router,
    body::Bytes,
    extract::{ConnectInfo, DefaultBodyLimit, FromRequestParts, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use membrane_core::{Shape, Source, Status, TorrentRow};
use serde::{Deserialize, Serialize};

use auth::{Guesses, Sessions};
use link::{Fingerprint, PairingCode};

/// What the web page asked for, carried out by the app on the UI thread.
#[derive(Debug)]
pub enum Command {
    Pause(Vec<usize>),
    Resume(Vec<usize>),
    Remove {
        ids: Vec<usize>,
        delete_files: bool,
    },
    /// A magnet or http(s) link, an info hash, or a .torrent file's contents; `paused`:
    /// start paused or not (`None`: as Settings › General says).
    Add {
        source: Source,
        paused: Option<bool>,
    },
    /// A controller paired with the code shown here: remember it.
    Paired {
        name: String,
        fingerprint: Fingerprint,
    },
    /// The pairing code was used up by wrong tries.
    PairingFailed,
}

/// Which mode the server is for.
pub enum Kind {
    Web {
        password: String,
        local_only: bool,
    },
    Linked {
        identity: Arc<link::Identity>,
        /// Controllers let in.
        paired: Vec<Fingerprint>,
        /// This computer's name, as controllers see it.
        name: String,
    },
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
    /// Linked: our own certificate's fingerprint, the controllers let in, our name, and the
    /// pairing code while one is shown.
    host: Option<Fingerprint>,
    paired: Mutex<HashSet<Fingerprint>>,
    name: Mutex<String>,
    pairing: Mutex<Option<PairingCode>>,
}

/// A remote mode's server while it runs. Dropping it stops serving.
pub struct Server {
    shared: Arc<Shared>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

/// Who is calling over Linked: the fingerprint of the certificate it showed.
#[derive(Clone, Copy)]
struct Caller(Fingerprint);

const COOKIE: &str = "membrane_session";
/// Largest .torrent file the page may send.
const MAX_TORRENT: usize = 16 << 20;

impl Server {
    /// Listens on `port` on every IPv4 address. Fails at once if the port is taken.
    pub fn start(
        port: u16,
        kind: Kind,
        send: impl Fn(Command) + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let listener = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))?;
        listener.set_nonblocking(true)?;
        let (password, local_only, host, paired, name, tls) = match kind {
            Kind::Web {
                password,
                local_only,
            } => (password, local_only, None, Vec::new(), String::new(), None),
            Kind::Linked {
                identity,
                paired,
                name,
            } => {
                let config = identity.server_config().map_err(std::io::Error::other)?;
                (
                    String::new(),
                    false,
                    Some(identity.fingerprint),
                    paired,
                    name,
                    Some(Arc::new(config)),
                )
            }
        };
        let shared = Arc::new(Shared {
            state: Mutex::new(Arc::from("{\"torrents\":[]}")),
            password: Mutex::new(password),
            local_only: AtomicBool::new(local_only),
            sessions: Mutex::default(),
            guesses: Mutex::default(),
            send: Box::new(send),
            host,
            paired: Mutex::new(paired.into_iter().collect()),
            name: Mutex::new(name),
            pairing: Mutex::default(),
        });
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let app = router(shared.clone());
        let what = if tls.is_some() {
            "linked"
        } else {
            "web interface"
        };
        std::thread::Builder::new()
            .name("membrane-remote".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .max_blocking_threads(1)
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => {
                        tracing::warn!("{what}: {e}");
                        return;
                    }
                };
                rt.block_on(async move {
                    let listener = match tokio::net::TcpListener::from_std(listener) {
                        Ok(l) => l,
                        Err(e) => {
                            tracing::warn!("{what}: {e}");
                            return;
                        }
                    };
                    tokio::select! {
                        _ = serve(listener, tls, app) => {}
                        _ = stopped => {}
                    }
                });
                // Connections still open (a page left open in a browser) are dropped here.
                rt.shutdown_timeout(Duration::from_millis(200));
            })?;
        tracing::info!("{what} on port {port}");
        Ok(Self {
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

    /// Linked: the controllers let in (one removed is refused from its next request).
    pub fn set_paired(&self, paired: impl IntoIterator<Item = Fingerprint>) {
        *self.shared.paired.lock().unwrap() = paired.into_iter().collect();
    }

    pub fn set_name(&self, name: &str) {
        name.clone_into(&mut self.shared.name.lock().unwrap());
    }

    /// Linked: show a new pairing code (replacing any other), and give it.
    pub fn open_pairing(&self) -> String {
        let p = PairingCode::new(Instant::now());
        let code = p.code.clone();
        *self.shared.pairing.lock().unwrap() = Some(p);
        code
    }

    pub fn close_pairing(&self) {
        *self.shared.pairing.lock().unwrap() = None;
    }
}

/// Connections open at once, and from one address. More are closed right away: each takes one
/// of the files the system lets Membrane have open, which the torrents need.
const MAX_OPEN: usize = 64;
const MAX_OPEN_EACH: usize = 16;
/// How long a connection may take to send a request's first lines, or sit unused.
const HEAD_TIME: Duration = Duration::from_secs(20);
/// How long one request may take, with its body (a large .torrent file on a slow link).
const REQUEST_TIME: Duration = Duration::from_secs(120);

/// The connections open now, by address.
#[derive(Clone, Default)]
struct Open(Arc<Mutex<HashMap<IpAddr, usize>>>);

/// One open connection; dropping it makes room for another.
struct Slot(Open, IpAddr);

impl Open {
    fn take(&self, ip: IpAddr) -> Option<Slot> {
        let mut open = self.0.lock().unwrap();
        let all: usize = open.values().sum();
        if all >= MAX_OPEN || open.get(&ip).is_some_and(|n| *n >= MAX_OPEN_EACH) {
            return None;
        }
        *open.entry(ip).or_default() += 1;
        Some(Slot(self.clone(), ip))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut open = self.0.0.lock().unwrap();
        if let Some(n) = open.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                open.remove(&self.1);
            }
        }
    }
}

/// Accepts connections and serves each with `app`, which then knows the caller's address
/// and, over TLS, its certificate (`Caller`).
async fn serve(
    listener: tokio::net::TcpListener,
    tls: Option<Arc<rustls::ServerConfig>>,
    app: Router,
) {
    let acceptor = tls.map(tokio_rustls::TlsAcceptor::from);
    let open = Open::default();
    loop {
        let (tcp, peer) = match listener.accept().await {
            Ok(c) => c,
            Err(e) => {
                tracing::debug!("remote: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let Some(slot) = open.take(peer.ip()) else {
            continue;
        };
        let acceptor = acceptor.clone();
        let app = app.clone().layer(Extension(ConnectInfo(peer)));
        tokio::spawn(async move {
            let _slot = slot;
            let Some(acceptor) = acceptor else {
                return serve_one(tcp, app).await;
            };
            let Ok(Ok(tls)) =
                tokio::time::timeout(Duration::from_secs(10), acceptor.accept(tcp)).await
            else {
                return;
            };
            let Some(fp) = tls
                .get_ref()
                .1
                .peer_certificates()
                .and_then(|c| c.first())
                .map(|c| link::fingerprint(c))
            else {
                return;
            };
            serve_one(tls, app.layer(Extension(Caller(fp)))).await;
        });
    }
}

async fn serve_one(
    io: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + 'static,
    app: Router,
) {
    let svc = hyper_util::service::TowerToHyperService::new(app);
    let _ = hyper::server::conn::http1::Builder::new()
        .timer(hyper_util::rt::TokioTimer::new())
        .header_read_timeout(HEAD_TIME)
        .serve_connection(hyper_util::rt::TokioIo::new(io), svc)
        .await;
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

fn router(shared: Arc<Shared>) -> Router {
    Router::new()
        .route(
            "/",
            get(|| page("text/html; charset=utf-8", include_str!("web/index.html"))),
        )
        .route(
            "/app.css",
            get(|| page("text/css; charset=utf-8", include_str!("web/app.css"))),
        )
        .route(
            "/app.js",
            get(|| page("text/javascript; charset=utf-8", include_str!("web/app.js"))),
        )
        .route(
            "/icon.png",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/png")],
                    include_bytes!("../../data/icon/app-64.png").as_slice(),
                )
            }),
        )
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/state", get(state))
        .route("/api/pause", post(pause))
        .route("/api/resume", post(resume))
        .route("/api/remove", post(remove))
        .route("/api/add", post(add))
        .route(
            "/api/add-file",
            post(add_file).layer(DefaultBodyLimit::max(MAX_TORRENT)),
        )
        .route("/link/hello", get(hello))
        .route("/link/pair", post(pair))
        .route("/link/confirm", post(confirm))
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
        (
            StatusCode::FORBIDDEN,
            "This Membrane only answers on its local network.",
        )
            .into_response()
    } else if req.method() == axum::http::Method::POST
        && req.headers().get("x-membrane").is_none_or(|v| v != "1")
    {
        (StatusCode::FORBIDDEN, "Missing X-Membrane header.").into_response()
    } else {
        tokio::time::timeout(REQUEST_TIME, next.run(req))
            .await
            .unwrap_or_else(|_| StatusCode::REQUEST_TIMEOUT.into_response())
    };
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'self'; img-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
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

/// A signed-in browser, or a paired Membrane. Anyone else gets 401.
struct Auth;

impl FromRequestParts<Arc<Shared>> for Auth {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, shared: &Arc<Shared>) -> Result<Self, Response> {
        if let Some(Caller(fp)) = parts.extensions.get::<Caller>() {
            return if shared.paired.lock().unwrap().contains(fp) {
                Ok(Auth)
            } else {
                Err((StatusCode::UNAUTHORIZED, "Not paired with this Membrane.").into_response())
            };
        }
        match token(&parts.headers) {
            Some(t) if shared.sessions.lock().unwrap().check(t, Instant::now()) => Ok(Auth),
            _ => Err((StatusCode::UNAUTHORIZED, "Sign in first.").into_response()),
        }
    }
}

#[derive(Deserialize)]
struct Login {
    password: String,
}

async fn login(State(shared): State<Arc<Shared>>, Json(body): Json<Login>) -> Response {
    let started = Instant::now();
    let allowed = shared.guesses.lock().unwrap().start(started);
    if let Err(wait) = allowed {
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
        tokio::time::sleep(Duration::from_millis(500)).await;
        return (StatusCode::UNAUTHORIZED, "Wrong password.").into_response();
    }
    shared.guesses.lock().unwrap().right(started);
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

async fn state(State(shared): State<Arc<Shared>>, _: Auth) -> Response {
    let json = shared.state.lock().unwrap().clone();
    (
        [(header::CONTENT_TYPE, "application/json")],
        json.to_string(),
    )
        .into_response()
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
    #[serde(default)]
    paused: Option<bool>,
}

fn done(shared: &Shared, cmd: Command) -> Response {
    (shared.send)(cmd);
    StatusCode::NO_CONTENT.into_response()
}

async fn pause(State(shared): State<Arc<Shared>>, _: Auth, Json(b): Json<Ids>) -> Response {
    done(&shared, Command::Pause(b.ids))
}

async fn resume(State(shared): State<Arc<Shared>>, _: Auth, Json(b): Json<Ids>) -> Response {
    done(&shared, Command::Resume(b.ids))
}

async fn remove(State(shared): State<Arc<Shared>>, _: Auth, Json(b): Json<Removal>) -> Response {
    done(
        &shared,
        Command::Remove {
            ids: b.ids,
            delete_files: b.delete_files,
        },
    )
}

async fn add(State(shared): State<Arc<Shared>>, _: Auth, Json(b): Json<Link>) -> Response {
    match Source::parse(&b.link) {
        // Paths name files on this computer: not for a browser to pick.
        Some(s @ Source::Link(_)) => done(
            &shared,
            Command::Add {
                source: s,
                paused: b.paused,
            },
        ),
        _ => (
            StatusCode::BAD_REQUEST,
            "Not a magnet link, torrent link or info hash.",
        )
            .into_response(),
    }
}

async fn add_file(
    State(shared): State<Arc<Shared>>,
    _: Auth,
    uri: axum::http::Uri,
    body: Bytes,
) -> Response {
    // Every .torrent file is a bencoded dictionary.
    if !body.starts_with(b"d") {
        return (StatusCode::BAD_REQUEST, "Not a .torrent file.").into_response();
    }
    let paused = uri
        .query()
        .is_some_and(|q| q.split('&').any(|kv| kv == "paused=1"))
        .then_some(true);
    done(
        &shared,
        Command::Add {
            source: Source::Bytes(body),
            paused,
        },
    )
}

// ---- Pairing (Linked) ----

#[derive(Serialize)]
struct Hello {
    name: String,
    version: &'static str,
    paired: bool,
}

/// Who this is, and whether the caller is paired with it.
async fn hello(State(shared): State<Arc<Shared>>, caller: Option<Extension<Caller>>) -> Response {
    let Some(Extension(Caller(fp))) = caller else {
        return StatusCode::NOT_FOUND.into_response();
    };
    Json(Hello {
        name: shared.name.lock().unwrap().clone(),
        version: env!("CARGO_PKG_VERSION"),
        paired: shared.paired.lock().unwrap().contains(&fp),
    })
    .into_response()
}

#[derive(Deserialize)]
struct PairAsk {
    name: String,
    /// SPAKE2 message, hex.
    a: String,
}

#[derive(Serialize)]
struct PairAnswer {
    name: String,
    b: String,
    mac: String,
}

#[derive(Deserialize)]
struct PairConfirm {
    mac: String,
}

fn no_code(shared: &Shared) -> Response {
    let name = shared.name.lock().unwrap().clone();
    (
        StatusCode::GONE,
        format!("No pairing code is shown on {name}. Show one in Settings › Remote there."),
    )
        .into_response()
}

async fn pair(
    State(shared): State<Arc<Shared>>,
    caller: Option<Extension<Caller>>,
    Json(b): Json<PairAsk>,
) -> Response {
    let (Some(Extension(Caller(fp))), Some(host)) = (caller, shared.host) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(a) = link::unhex(&b.a) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let name: String = b
        .name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect();
    let mut pairing = shared.pairing.lock().unwrap();
    if pairing.as_ref().is_some_and(|p| p.attempts_left == 0) {
        *pairing = None;
        (shared.send)(Command::PairingFailed);
    }
    let Some(p) = pairing.as_mut().filter(|p| p.usable(Instant::now())) else {
        drop(pairing);
        return no_code(&shared);
    };
    match p.answer(host, fp, name, &a) {
        Some((b, mac)) => Json(PairAnswer {
            name: shared.name.lock().unwrap().clone(),
            b: link::hex(&b),
            mac: link::hex(&mac),
        })
        .into_response(),
        None => StatusCode::BAD_REQUEST.into_response(),
    }
}

async fn confirm(
    State(shared): State<Arc<Shared>>,
    caller: Option<Extension<Caller>>,
    Json(b): Json<PairConfirm>,
) -> Response {
    let (Some(Extension(Caller(fp))), Some(host)) = (caller, shared.host) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mac = link::unhex(&b.mac).unwrap_or_default();
    let mut pairing = shared.pairing.lock().unwrap();
    // The answer already used up the attempt, so this one may have been the last.
    let Some(p) = pairing.as_mut().filter(|p| Instant::now() < p.until) else {
        drop(pairing);
        return no_code(&shared);
    };
    match p.confirm(host, fp, &mac) {
        Some((name, fingerprint)) => {
            *pairing = None;
            drop(pairing);
            shared.paired.lock().unwrap().insert(fingerprint);
            (shared.send)(Command::Paired { name, fingerprint });
            StatusCode::NO_CONTENT.into_response()
        }
        None => {
            if p.attempts_left == 0 {
                *pairing = None;
                (shared.send)(Command::PairingFailed);
            }
            (StatusCode::FORBIDDEN, "Wrong pairing code.").into_response()
        }
    }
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
    hash: &'a str,
    name: &'a str,
    /// "file" (with `file`, its name, for the icon), "folder", or nothing while unknown.
    kind: Option<&'static str>,
    file: Option<&'a str>,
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
            hash: &r.info_hash,
            name: &r.name,
            kind: match &r.shape {
                Shape::File(_) => Some("file"),
                Shape::Folder => Some("folder"),
                Shape::Unknown => None,
            },
            file: match &r.shape {
                Shape::File(f) => Some(f),
                _ => None,
            },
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
        // `abs`: an empty sum is -0.0.
        down: rows.iter().map(|r| r.down_speed).sum::<f64>().round().abs(),
        up: rows.iter().map(|r| r.up_speed).sum::<f64>().round().abs(),
        month_used: t.month_used,
        month_cap: t.month_cap,
        free_space: t.free_space,
        version: env!("CARGO_PKG_VERSION"),
    };
    serde_json::to_string(&state).unwrap_or_default()
}

/// Another Membrane's list as its `state_json` gave it.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Remote {
    torrents: Vec<RemoteRow>,
    pub down: f64,
    pub up: f64,
    pub month_used: u64,
    pub month_cap: u64,
    pub free_space: Option<u64>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RemoteRow {
    id: usize,
    hash: String,
    name: String,
    kind: Option<String>,
    file: Option<String>,
    status: String,
    size: u64,
    done: u64,
    uploaded: u64,
    down: f64,
    up: f64,
    eta: Option<u64>,
    peers: u32,
    error: Option<String>,
    added: Option<i64>,
}

impl Remote {
    pub fn parse(json: &str) -> Option<Self> {
        serde_json::from_str(json).ok()
    }

    /// The list as rows like this Membrane's own. What isn't sent (folders, peers seen,
    /// when it finished) is left empty.
    pub fn rows(&self) -> Vec<TorrentRow> {
        self.torrents
            .iter()
            .map(|r| TorrentRow {
                id: r.id,
                info_hash: r.hash.clone(),
                name: r.name.clone(),
                total_bytes: r.size,
                done_bytes: r.done,
                uploaded_bytes: r.uploaded,
                status: match r.status.as_str() {
                    "queued" => Status::Queued,
                    "checking" => Status::Checking,
                    "fetching" => Status::Fetching,
                    "downloading" => Status::Downloading,
                    "seeding" => Status::Seeding,
                    "stalled" => Status::Stalled,
                    "error" => Status::Error,
                    _ => Status::Paused,
                },
                down_speed: r.down,
                up_speed: r.up,
                eta: r.eta.map(Duration::from_secs),
                peers_live: r.peers,
                peers_seen: r.peers,
                error: r.error.clone(),
                pending: r.status == "fetching" && r.hash.is_empty(),
                completed_at: None,
                added_at: r.added,
                folder: Default::default(),
                shape: match (r.kind.as_deref(), &r.file) {
                    (Some("file"), Some(f)) => Shape::File(f.clone()),
                    (Some("folder"), _) => Shape::Folder,
                    _ => Shape::Unknown,
                },
                trackers: Vec::new(),
                private: false,
                partial: None,
                swarm: None,
            })
            .collect()
    }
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
        h.insert(
            header::COOKIE,
            HeaderValue::from_static("a=1; membrane_session=abc; b=2"),
        );
        assert_eq!(token(&h), Some("abc"));
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            HeaderValue::from_static("membrane_sessionx=abc"),
        );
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
        let kind = Kind::Web {
            password: auth::hash_password("starfall"),
            local_only: true,
        };
        let server = Server::start(port, kind, move |c| {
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
            ask(format!(
                "GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n{extra}\r\n"
            ))
        };

        assert!(get("/", "").starts_with("HTTP/1.1 200"));
        assert!(get("/api/state", "").starts_with("HTTP/1.1 401"));
        // No X-Membrane header: refused before the password is even looked at.
        assert!(post("/api/login", "{\"password\":\"starfall\"}", "").starts_with("HTTP/1.1 403"));
        assert!(
            post("/api/login", "{\"password\":\"nope\"}", "X-Membrane: 1\r\n")
                .starts_with("HTTP/1.1 401")
        );
        let res = post(
            "/api/login",
            "{\"password\":\"starfall\"}",
            "X-Membrane: 1\r\n",
        );
        assert!(res.starts_with("HTTP/1.1 204"), "{res}");
        let cookie = res
            .lines()
            .find_map(|l| l.strip_prefix("set-cookie: "))
            .and_then(|c| c.split(';').next())
            .unwrap()
            .to_owned();
        let with = format!("Cookie: {cookie}\r\n");
        let res = get("/api/state", &with);
        assert!(
            res.starts_with("HTTP/1.1 200") && res.ends_with("{\"torrents\":[{\"id\":7}]}"),
            "{res}"
        );
        let res = post(
            "/api/pause",
            "{\"ids\":[7]}",
            &format!("X-Membrane: 1\r\n{with}"),
        );
        assert!(res.starts_with("HTTP/1.1 204"), "{res}");
        assert!(
            matches!(rx.recv_timeout(Duration::from_secs(2)), Ok(Command::Pause(ids)) if ids == [7])
        );
        // A file path is not something the page may add.
        let res = post(
            "/api/add",
            "{\"link\":\"/tmp/x.torrent\"}",
            &format!("X-Membrane: 1\r\n{with}"),
        );
        assert!(res.starts_with("HTTP/1.1 400"), "{res}");
        // A new password signs everyone out.
        server.set_password(&auth::hash_password("moonforge"));
        assert!(get("/api/state", &with).starts_with("HTTP/1.1 401"));
    }

    /// A password typed wrong is slow to try again, also when many are sent at once.
    #[test]
    fn many_passwords_at_once_are_limited() {
        use std::io::{Read, Write};
        let port = {
            let l = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            l.local_addr().unwrap().port()
        };
        let kind = Kind::Web {
            password: auth::hash_password("starfall"),
            local_only: true,
        };
        let _server = Server::start(port, kind, |_| {}).unwrap();
        let body = "{\"password\":\"nope\"}";
        let mut all: Vec<_> = (0..MAX_OPEN_EACH - 1)
            .map(|_| {
                let mut s = std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
                write!(
                    s,
                    "POST /api/login HTTP/1.1\r\nHost: x\r\nConnection: close\r\nX-Membrane: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                s
            })
            .collect();
        let looked_at = all
            .iter_mut()
            .filter_map(|s| {
                let mut out = String::new();
                s.read_to_string(&mut out).unwrap();
                out.starts_with("HTTP/1.1 401").then_some(())
            })
            .count();
        assert_eq!(looked_at, 5);
    }

    #[test]
    fn open_connections_are_limited() {
        let open = Open::default();
        let ip = |n: u8| IpAddr::from([192, 168, 1, n]);
        let mut held: Vec<Slot> = (0..MAX_OPEN_EACH)
            .map(|_| open.take(ip(1)).unwrap())
            .collect();
        assert!(open.take(ip(1)).is_none());
        held.extend((MAX_OPEN_EACH..MAX_OPEN).map(|n| open.take(ip(n as u8)).unwrap()));
        assert!(open.take(ip(200)).is_none());
        drop(held);
        assert!(open.take(ip(1)).is_some());
        assert!(open.0.lock().unwrap().is_empty());
    }

    /// Pairing over a real TLS connection, then controlling; strangers and a wrong
    /// certificate are turned away.
    #[test]
    fn linked_pairs_and_controls() {
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let port = {
            let l = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            l.local_addr().unwrap().port()
        };
        let host = Arc::new(link::Identity::load_or_create(None).unwrap());
        let kind = Kind::Linked {
            identity: host.clone(),
            paired: vec![],
            name: "Moonforge desktop".into(),
        };
        let server = Server::start(port, kind, move |c| {
            let _ = tx.lock().unwrap().send(c);
        })
        .unwrap();
        server.set_state("{\"torrents\":[]}".into());
        let me = link::Identity::load_or_create(None).unwrap();
        let stranger = link::Identity::load_or_create(None).unwrap();
        let addr: SocketAddr = (Ipv4Addr::LOCALHOST, port).into();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            use link::request;
            // Not paired yet.
            let r = request(&me, addr, None, "GET", "/api/state", None).await.unwrap();
            assert_eq!(r.status, 401);
            assert_eq!(r.peer, host.fingerprint);
            // No code shown.
            let c = link::PairingClient::start("AAAAAAAA");
            let ask = serde_json::json!({"name": "Starfall laptop", "a": link::hex(&c.a)});
            let r = request(&me, addr, None, "POST", "/link/pair", Some(ask)).await.unwrap();
            assert_eq!(r.status, 410);

            let code = server.open_pairing();
            // Two wrong tries: the third and last one still counts.
            for _ in 1..link::PAIR_ATTEMPTS {
                let c = link::PairingClient::start("AAAAAAAA");
                let ask = serde_json::json!({"name": "Starfall laptop", "a": link::hex(&c.a)});
                let r = request(&me, addr, None, "POST", "/link/pair", Some(ask)).await.unwrap();
                assert_eq!(r.status, 200);
            }
            let c = link::PairingClient::start(&link::show_code(&code));
            let ask = serde_json::json!({"name": "Starfall laptop", "a": link::hex(&c.a)});
            let r = request(&me, addr, None, "POST", "/link/pair", Some(ask)).await.unwrap();
            assert_eq!(r.status, 200, "{:?}", r.body);
            let ans: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
            assert_eq!(ans["name"], "Moonforge desktop");
            let b = link::unhex(ans["b"].as_str().unwrap()).unwrap();
            let mac = link::unhex(ans["mac"].as_str().unwrap()).unwrap();
            let mine = c.finish(r.peer, me.fingerprint, &b, &mac).expect("host knew the code");
            let r = request(&me, addr, Some(host.fingerprint), "POST", "/link/confirm", Some(serde_json::json!({"mac": link::hex(&mine)})))
                .await
                .unwrap();
            assert_eq!(r.status, 204);
            assert!(matches!(rx.recv_timeout(Duration::from_secs(2)), Ok(Command::Paired { name, fingerprint }) if name == "Starfall laptop" && fingerprint == me.fingerprint));

            // Paired: the list and commands.
            let r = request(&me, addr, Some(host.fingerprint), "GET", "/api/state", None).await.unwrap();
            assert_eq!(r.status, 200);
            let r = request(&me, addr, Some(host.fingerprint), "POST", "/api/pause", Some(serde_json::json!({"ids": [3]}))).await.unwrap();
            assert_eq!(r.status, 204);
            assert!(matches!(rx.recv_timeout(Duration::from_secs(2)), Ok(Command::Pause(ids)) if ids == [3]));
            let r = request(&me, addr, Some(host.fingerprint), "GET", "/link/hello", None).await.unwrap();
            assert_eq!(serde_json::from_slice::<serde_json::Value>(&r.body).unwrap()["paired"], true);

            // Someone else is still a stranger, and the code is gone.
            let r = request(&stranger, addr, None, "GET", "/api/state", None).await.unwrap();
            assert_eq!(r.status, 401);
            // A host with another certificate is refused by the controller.
            assert!(request(&me, addr, Some([7u8; 32]), "GET", "/api/state", None).await.is_err());

            // Removed: refused from the next request.
            server.set_paired([]);
            let r = request(&me, addr, Some(host.fingerprint), "GET", "/api/state", None).await.unwrap();
            assert_eq!(r.status, 401);
        });
    }
}
