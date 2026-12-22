//! HTTP requests to addresses a stranger chose: trackers and web seeds come from torrents
//! and magnet links. Such an address could make Membrane press a button on the router or
//! talk to another program on this computer, so requests to the local network only go out
//! when they look like what they claim to be, and a server on the internet can't send us
//! there. Answers are read up to a limit.

use std::time::Duration;

use anyhow::{Context, bail};
use reqwest::header::LOCATION;
use reqwest::{Client, RequestBuilder, Response};
use url::{Host, Url};

use crate::exchange::pex::is_local;

/// Redirects followed.
const MAX_HOPS: usize = 10;
/// A server that sends nothing for this long is given up.
const QUIET: Duration = Duration::from_secs(30);

/// Whose address it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The user's own: it may lead anywhere.
    User,
    Tracker,
    WebSeed,
}

/// Whether the address itself says it is on this computer or the local network.
pub fn names_local(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => is_local(ip.into()) || ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => is_local(ip.into()) || ip.is_unspecified(),
        Some(Host::Domain(d)) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            d == "localhost" || d.ends_with(".localhost")
        }
        None => false,
    }
}

/// The same, looking the name up if it takes one.
async fn leads_local(url: &Url) -> bool {
    if names_local(url) {
        return true;
    }
    let (Some(Host::Domain(name)), Some(port)) = (url.host(), url.port_or_known_default()) else {
        return false;
    };
    // A name that isn't found fails in the request itself.
    match tokio::net::lookup_host((name, port)).await {
        Ok(mut found) => found.any(|a| is_local(a.ip()) || a.ip().is_unspecified()),
        Err(_) => false,
    }
}

/// A request that could mean something to a router or another program.
fn looks_odd(from: Origin, url: &Url) -> bool {
    match from {
        Origin::User => false,
        Origin::Tracker => !["announce", "scrape"]
            .iter()
            .any(|p| url.path().contains(p)),
        Origin::WebSeed => url.query().is_some(),
    }
}

/// GETs `url`, following redirects. `asked` is the address as it was given, before we put
/// anything in it; `build` adds headers and the like.
pub async fn get(
    client: &Client,
    from: Origin,
    asked: &Url,
    url: Url,
    build: impl Fn(RequestBuilder) -> RequestBuilder,
) -> anyhow::Result<Response> {
    if looks_odd(from, asked) && leads_local(asked).await {
        let host = asked.host_str().unwrap_or_default();
        bail!("not asking {host}: an odd address on the local network");
    }
    let mut url = url;
    for _ in 0..=MAX_HOPS {
        let response = build(client.get(url.clone())).send().await?;
        let to = match response.headers().get(LOCATION) {
            Some(to) if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) => to,
            _ => return Ok(response),
        };
        let next = to
            .to_str()
            .ok()
            .and_then(|to| url.join(to).ok())
            .context("sent on to an address that can't be read")?;
        if !matches!(next.scheme(), "http" | "https") {
            bail!("sent on to something that isn't a web address");
        }
        if next.host() != url.host() && leads_local(&next).await && !leads_local(&url).await {
            let from = url.host_str().unwrap_or_default();
            bail!("{from} sent us on to the local network, not following");
        }
        url = next;
    }
    bail!("sent on too many times")
}

/// Reads an answer of up to `max` bytes. It can be longer than it says, or never end.
pub async fn read(mut response: Response, max: usize) -> anyhow::Result<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let Some(chunk) = response.chunk().await? else {
            return Ok(body);
        };
        if body.len() + chunk.len() > max {
            bail!("the answer is too long");
        }
        body.extend_from_slice(&chunk);
    }
}

/// The client these requests go through: redirects are followed by [`get`] alone.
pub fn client() -> reqwest::ClientBuilder {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(QUIET)
        .read_timeout(QUIET)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn local_addresses_are_told_apart() {
        for u in [
            "http://127.0.0.1/",
            "http://2130706433/",
            "http://0.0.0.0/",
            "http://192.168.1.1/",
            "http://[::1]/",
            "http://[::ffff:10.0.0.1]/",
            "http://LocalHost./",
            "http://169.254.169.254/",
        ] {
            assert!(names_local(&url(u)), "{u}");
        }
        assert!(!names_local(&url("http://tracker.example/")));
        assert!(!names_local(&url("http://203.0.113.4/")));
    }

    #[tokio::test]
    async fn odd_requests_stay_off_the_local_network() {
        let c = client().build().unwrap();
        for (from, u) in [
            (Origin::Tracker, "http://192.168.1.1/apply.cgi?reboot=1"),
            (Origin::Tracker, "http://localhost:1/shutdown"),
            (Origin::WebSeed, "http://127.0.0.1:1/run?cmd=x"),
        ] {
            let e = get(&c, from, &url(u), url(u), |r| r).await.unwrap_err();
            assert!(e.to_string().contains("local network"), "{e}");
        }
        assert!(!looks_odd(
            Origin::Tracker,
            &url("http://10.0.0.2/k3y/announce.php")
        ));
        assert!(!looks_odd(Origin::WebSeed, &url("http://10.0.0.2/files/")));
    }

    /// Answers every request with `answer`.
    async fn serve(answer: String) -> Url {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = url(&format!("http://{}/a", l.local_addr().unwrap()));
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let _ = s.read(&mut [0; 4096]).await;
                let _ = s.write_all(answer.as_bytes()).await;
            }
        });
        at
    }

    #[tokio::test]
    async fn redirects_are_followed_with_care() {
        let end = "HTTP/1.1 200 OK\r\ncontent-length: 4\r\nconnection: close\r\n\r\ndone";
        let to = |u: &str| {
            format!(
                "HTTP/1.1 302 Found\r\nlocation: {u}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
            )
        };
        let last = serve(end.into()).await;
        let first = serve(to(last.as_str())).await;
        let c = client()
            // A name on the internet that is served from here.
            .resolve("mirror.example", first.socket_addrs(|| None).unwrap()[0])
            .build()
            .unwrap();
        // Local to local is fine.
        let r = get(&c, Origin::WebSeed, &first, first.clone(), |r| r).await;
        assert_eq!(read(r.unwrap(), 10).await.unwrap(), b"done");
        // From the internet to here isn't.
        let mut outside = first.clone();
        outside.set_host(Some("mirror.example")).unwrap();
        let e = get(&c, Origin::User, &outside, outside.clone(), |r| r)
            .await
            .unwrap_err();
        assert!(e.to_string().contains("local network"), "{e}");
        // Round and round, elsewhere.
        for (t, why) in [("/a", "too many"), ("file:///etc/passwd", "web address")] {
            let u = serve(to(t)).await;
            let e = get(&c, Origin::User, &u, u.clone(), |r| r)
                .await
                .unwrap_err();
            assert!(e.to_string().contains(why), "{e}");
        }
        // More than asked for.
        let r = get(&c, Origin::User, &last, last.clone(), |r| r).await;
        assert!(read(r.unwrap(), 3).await.is_err());
    }
}
