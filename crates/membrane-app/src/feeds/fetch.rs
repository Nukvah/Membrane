//! Reading feeds over HTTP, on one thread of its own that sleeps while it has nothing to do.
//! Started with the first feed, so a Membrane without feeds never has it.
//!
//! Each request asks whether the feed changed since last time (ETag / Last-Modified): an
//! unchanged feed answers 304 with no body. Requests to the same site are at least
//! [`SAME_HOST_GAP`] apart, answers are read up to [`MAX_BODY`], and a site that asks to
//! wait (429, 503 with Retry-After) is left alone that long.

use std::{
    collections::HashMap,
    sync::mpsc::{Receiver, Sender, channel},
    time::{Duration, Instant},
};

use membrane_core::fetch;

use super::parse::{Parsed, parse};

/// Like qBittorrent's "same host request delay".
pub const SAME_HOST_GAP: Duration = Duration::from_secs(2);
pub const MAX_BODY: usize = 4 << 20;
const TIMEOUT: Duration = Duration::from_secs(20);

pub struct Job {
    /// The feed's id; 0 for a look at an address being added.
    pub feed: u32,
    pub url: String,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

pub enum Outcome {
    Unchanged,
    Read {
        parsed: Parsed,
        etag: Option<String>,
        last_modified: Option<String>,
    },
    Failed {
        why: String,
        retry_after: Option<Duration>,
    },
}

pub struct Done {
    pub feed: u32,
    pub url: String,
    pub outcome: Outcome,
}

/// Sends jobs to the fetch thread; `done` gets each answer on that thread.
pub struct Fetcher {
    tx: Sender<Job>,
}

impl Fetcher {
    pub fn start(version: &str, done: impl Fn(Done) + Send + 'static) -> Option<Self> {
        let (tx, rx) = channel();
        let agent = format!("Membrane/{version}");
        std::thread::Builder::new()
            .name("feeds".into())
            .spawn(move || run(rx, &agent, done))
            .map_err(|e| tracing::warn!("feeds thread: {e}"))
            .ok()?;
        Some(Self { tx })
    }

    pub fn send(&self, job: Job) -> bool {
        self.tx.send(job).is_ok()
    }
}

fn run(rx: Receiver<Job>, agent: &str, done: impl Fn(Done)) {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => return tracing::warn!("feeds runtime: {e}"),
    };
    let client = match membrane_core::fetch::client()
        .user_agent(agent)
        .connect_timeout(TIMEOUT)
        .timeout(TIMEOUT)
        .build()
    {
        Ok(c) => c,
        Err(e) => return tracing::warn!("feeds client: {e}"),
    };
    let mut last: HashMap<String, Instant> = HashMap::new();
    // Blocks while there's nothing to do; ends when the app drops its Fetcher.
    while let Ok(job) = rx.recv() {
        let host = reqwest::Url::parse(&job.url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_default();
        if let Some(t) = last.get(&host) {
            let wait = SAME_HOST_GAP.saturating_sub(t.elapsed());
            if !wait.is_zero() {
                std::thread::sleep(wait);
            }
        }
        let outcome = rt.block_on(get(&client, &job));
        last.insert(host, Instant::now());
        last.retain(|_, t| t.elapsed() < SAME_HOST_GAP);
        done(Done {
            feed: job.feed,
            url: job.url,
            outcome,
        });
    }
}

async fn get(client: &reqwest::Client, job: &Job) -> Outcome {
    let failed = |why: String| Outcome::Failed {
        why,
        retry_after: None,
    };
    let url = match reqwest::Url::parse(&job.url) {
        Ok(u) if matches!(u.scheme(), "http" | "https") => u,
        _ => return failed("Not a web address".into()),
    };
    let conditions = |mut req: reqwest::RequestBuilder| {
        if let Some(e) = &job.etag {
            req = req.header(reqwest::header::IF_NONE_MATCH, e);
        }
        if let Some(m) = &job.last_modified {
            req = req.header(reqwest::header::IF_MODIFIED_SINCE, m);
        }
        req
    };
    let sent = fetch::get(client, fetch::Origin::User, &url, url.clone(), conditions).await;
    let mut resp = match sent {
        Ok(r) => r,
        Err(e)
            if e.downcast_ref::<reqwest::Error>()
                .is_some_and(|e| e.is_timeout()) =>
        {
            return failed("No answer".into());
        }
        Err(_) => return failed("Not reachable".into()),
    };
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_MODIFIED {
        return Outcome::Unchanged;
    }
    if !status.is_success() {
        let retry_after = resp
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(Duration::from_secs);
        let why = match status.as_u16() {
            401 | 403 => "The site refused (sign-in or passkey?)".to_owned(),
            404 | 410 => "The feed isn't there any more".to_owned(),
            429 => "The site asks to slow down".to_owned(),
            s => format!("The site answered {s}"),
        };
        return Outcome::Failed { why, retry_after };
    }
    let header = |h| {
        resp.headers()
            .get(h)
            .and_then(|v: &reqwest::header::HeaderValue| v.to_str().ok())
            .map(str::to_owned)
    };
    let etag = header(reqwest::header::ETAG);
    let last_modified = header(reqwest::header::LAST_MODIFIED);
    let mut body = Vec::new();
    loop {
        match resp.chunk().await {
            Ok(Some(c)) => {
                if body.len() + c.len() > MAX_BODY {
                    return failed("The feed is too big (over 4 MB)".into());
                }
                body.extend_from_slice(&c);
            }
            Ok(None) => break,
            Err(_) => return failed("The answer was cut off".into()),
        }
    }
    match parse(&String::from_utf8_lossy(&body)) {
        Ok(mut parsed) => {
            // Rules download these unasked: a feed on the internet has no business naming
            // addresses on the local network.
            if !fetch::names_local(&url) {
                let local = |l: &str| reqwest::Url::parse(l).is_ok_and(|u| fetch::names_local(&u));
                parsed.items.retain(|i| !local(&i.link));
            }
            Outcome::Read {
                parsed,
                etag,
                last_modified,
            }
        }
        Err(_) => failed("Not an RSS or Atom feed".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// A one-feed web server: 200 with an ETag, then 304 for a request that sends it back.
    fn serve() -> (String, std::thread::JoinHandle<Vec<String>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/rss", l.local_addr().unwrap());
        let h = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..2 {
                let (mut s, _) = l.accept().unwrap();
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                seen.push(req.clone());
                let resp = if req.contains("if-none-match: \"v1\"") {
                    "HTTP/1.1 304 Not Modified\r\nconnection: close\r\n\r\n".to_owned()
                } else {
                    let body = "<rss><channel><title>T</title><item><title>A</title><link>magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567</link></item></channel></rss>";
                    format!(
                        "HTTP/1.1 200 OK\r\netag: \"v1\"\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    )
                };
                s.write_all(resp.as_bytes()).unwrap();
            }
            seen
        });
        (url, h)
    }

    #[test]
    fn asks_whether_the_feed_changed() {
        let (url, server) = serve();
        let (tx, rx) = channel();
        let f = Fetcher::start("0.0.0", move |d| tx.send(d).unwrap()).unwrap();
        f.send(Job {
            feed: 1,
            url: url.clone(),
            etag: None,
            last_modified: None,
        });
        let first = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let Outcome::Read { parsed, etag, .. } = first.outcome else {
            panic!("not read")
        };
        assert_eq!(parsed.items.len(), 1);
        assert_eq!(etag.as_deref(), Some("\"v1\""));
        let asked = Instant::now();
        f.send(Job {
            feed: 1,
            url,
            etag,
            last_modified: None,
        });
        let second = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(second.outcome, Outcome::Unchanged));
        // The same host twice: the second request waited.
        assert!(asked.elapsed() >= SAME_HOST_GAP - Duration::from_millis(200));
        let seen = server.join().unwrap();
        assert!(seen[0].contains("user-agent: membrane/0.0.0"));
    }
}
