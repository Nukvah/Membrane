//! The controller's side of Linked: this window showing and steering another Membrane.
//!
//! A thread with a one-thread tokio runtime, started the first time it is needed. It reads
//! the watched Membrane's list every `POLL` and carries out requests (pause, add, pairing…);
//! answers go back to the app as `Event`s on the UI thread.

use std::{net::SocketAddr, sync::Arc, time::Duration};

use tokio::sync::mpsc;

use super::link::{self, Fingerprint, Identity, PairingClient};

/// How often the list of the Membrane shown is read.
pub const POLL: Duration = Duration::from_millis(1500);

/// A paired Membrane: where it is and the certificate it must show.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// "host:port".
    pub address: String,
    pub fingerprint: Fingerprint,
}

/// What came back.
#[derive(Debug)]
pub enum Event {
    /// The watched Membrane's list as JSON (`remote::state_json`), or why it couldn't be read.
    State {
        target: Target,
        result: Result<String, String>,
    },
    /// Whether a paired Membrane answers, and still knows us.
    Probed {
        target: Target,
        reachable: bool,
        paired: bool,
        name: Option<String>,
    },
    /// Pairing finished: its name and certificate, or what went wrong.
    Paired {
        address: String,
        result: Result<(String, Fingerprint), String>,
    },
    /// A request was turned down or couldn't be sent.
    Failed { target: Target, message: String },
}

enum Job {
    Watch(Option<Target>),
    Send {
        target: Target,
        method: &'static str,
        path: &'static str,
        body: Option<serde_json::Value>,
    },
    SendFile {
        target: Target,
        bytes: bytes::Bytes,
        paused: bool,
    },
    Probe(Vec<Target>),
    Pair {
        address: String,
        code: String,
        name: String,
    },
}

pub struct Controller {
    jobs: mpsc::UnboundedSender<Job>,
}

impl Controller {
    pub fn start(
        me: Arc<Identity>,
        events: impl Fn(Event) + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let (jobs, rx) = mpsc::unbounded_channel();
        let events: Arc<dyn Fn(Event) + Send + Sync> = Arc::new(events);
        std::thread::Builder::new()
            .name("membrane-control".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => {
                        tracing::warn!("linked: {e}");
                        return;
                    }
                };
                rt.block_on(run(me, rx, events));
            })?;
        Ok(Self { jobs })
    }

    /// Read this Membrane's list from now on (`None`: none).
    pub fn watch(&self, target: Option<Target>) {
        let _ = self.jobs.send(Job::Watch(target));
    }

    pub fn send(
        &self,
        target: Target,
        method: &'static str,
        path: &'static str,
        body: Option<serde_json::Value>,
    ) {
        let _ = self.jobs.send(Job::Send {
            target,
            method,
            path,
            body,
        });
    }

    pub fn send_file(&self, target: Target, bytes: bytes::Bytes, paused: bool) {
        let _ = self.jobs.send(Job::SendFile {
            target,
            bytes,
            paused,
        });
    }

    pub fn probe(&self, targets: Vec<Target>) {
        let _ = self.jobs.send(Job::Probe(targets));
    }

    pub fn pair(&self, address: String, code: String, name: String) {
        let _ = self.jobs.send(Job::Pair {
            address,
            code,
            name,
        });
    }
}

async fn run(
    me: Arc<Identity>,
    mut rx: mpsc::UnboundedReceiver<Job>,
    events: Arc<dyn Fn(Event) + Send + Sync>,
) {
    let mut watched: Option<Target> = None;
    let mut tick = tokio::time::interval(POLL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            job = rx.recv() => {
                let Some(job) = job else { return };
                let (me, events) = (me.clone(), events.clone());
                match job {
                    Job::Watch(t) => {
                        watched = t;
                        tick.reset_immediately();
                    }
                    Job::Send { target, method, path, body } => {
                        tokio::spawn(async move {
                            let r = call(&me, &target, method, path, body).await;
                            if let Some(message) = failure(r) {
                                events(Event::Failed { target, message });
                            }
                        });
                    }
                    Job::SendFile { target, bytes, paused } => {
                        tokio::spawn(async move {
                            let r = match resolve(&target.address).await {
                                Ok(addr) => {
                                    let path = if paused { "/api/add-file?paused=1" } else { "/api/add-file" };
                                    link::request_bytes(&me, addr, Some(target.fingerprint), path, bytes).await.map_err(|e| e.to_string())
                                }
                                Err(e) => Err(e),
                            };
                            if let Some(message) = failure(r) {
                                events(Event::Failed { target, message });
                            }
                        });
                    }
                    Job::Probe(targets) => {
                        for target in targets {
                            let (me, events) = (me.clone(), events.clone());
                            tokio::spawn(async move {
                                let r = call(&me, &target, "GET", "/link/hello", None).await;
                                let (reachable, paired, name) = match r {
                                    Ok(r) if r.status == 200 => {
                                        let v: serde_json::Value = serde_json::from_slice(&r.body).unwrap_or_default();
                                        (true, v["paired"] == true, v["name"].as_str().map(str::to_owned))
                                    }
                                    Ok(_) => (true, false, None),
                                    Err(_) => (false, false, None),
                                };
                                events(Event::Probed { target, reachable, paired, name });
                            });
                        }
                    }
                    Job::Pair { address, code, name } => {
                        tokio::spawn(async move {
                            let result = pair(&me, &address, &code, &name).await;
                            events(Event::Paired { address, result });
                        });
                    }
                }
            }
            _ = tick.tick() => {
                let Some(target) = watched.clone() else { continue };
                let (me, events) = (me.clone(), events.clone());
                // Waited for, so a slow Membrane isn't asked again before it answers.
                let result = match call(&me, &target, "GET", "/api/state", None).await {
                    Ok(r) if r.status == 200 => Ok(String::from_utf8_lossy(&r.body).into_owned()),
                    Ok(r) => Err(refusal(r.status, &r.body)),
                    Err(e) => Err(e),
                };
                events(Event::State { target, result });
            }
        }
    }
}

/// "host:port", or a host alone (the default port).
/// The address as typed, with the default port when none was given.
fn with_port(address: &str) -> String {
    let port = crate::settings::Remote::default().link_port;
    if address.parse::<std::net::Ipv6Addr>().is_ok() {
        format!("[{address}]:{port}")
    } else if address
        .rsplit_once(':')
        .is_some_and(|(_, p)| p.parse::<u16>().is_ok())
        && !address.ends_with(']')
    {
        address.to_owned()
    } else {
        format!("{address}:{port}")
    }
}

async fn resolve(address: &str) -> Result<SocketAddr, String> {
    match tokio::net::lookup_host(&with_port(address)).await {
        Ok(mut it) => it
            .next()
            .ok_or_else(|| format!("{address} isn't a computer on the network")),
        Err(_) => Err(format!("{address} isn't a computer on the network")),
    }
}

async fn call(
    me: &Identity,
    target: &Target,
    method: &'static str,
    path: &'static str,
    body: Option<serde_json::Value>,
) -> Result<link::Reply, String> {
    let addr = resolve(&target.address).await?;
    link::request(me, addr, Some(target.fingerprint), method, path, body)
        .await
        .map_err(|e| reach_error(&target.address, &e))
}

fn reach_error(address: &str, e: &anyhow::Error) -> String {
    let text = format!("{e:#}");
    if text.contains("certificate") || text.contains("InvalidCertificate") {
        format!("{address} answered as a different Membrane. Pair with it again.")
    } else {
        format!("Can't reach {address}. Is Membrane running there, with Linked on?")
    }
}

fn refusal(status: u16, body: &[u8]) -> String {
    match status {
        401 => "That Membrane doesn't let this one control it any more. Pair again.".to_owned(),
        _ => {
            let text = String::from_utf8_lossy(body);
            if text.trim().is_empty() {
                format!("That Membrane answered {status}.")
            } else {
                text.into_owned()
            }
        }
    }
}

fn failure(r: Result<link::Reply, String>) -> Option<String> {
    match r {
        Ok(r) if (200..300).contains(&r.status) => None,
        Ok(r) => Some(refusal(r.status, &r.body)),
        Err(e) => Some(e),
    }
}

/// Steps 2 to 4 of pairing (see `link`).
async fn pair(
    me: &Identity,
    address: &str,
    code: &str,
    name: &str,
) -> Result<(String, Fingerprint), String> {
    if link::normalize_code(code).len() != 8 {
        return Err("The code has 8 letters and digits, as shown on the other computer.".into());
    }
    let addr = resolve(address).await?;
    let client = PairingClient::start(code);
    let ask = serde_json::json!({ "name": name, "a": link::hex(&client.a) });
    let r = link::request(me, addr, None, "POST", "/link/pair", Some(ask))
        .await
        .map_err(|e| reach_error(address, &e))?;
    if r.status != 200 {
        return Err(match r.status {
            404 => format!(
                "{address} isn't letting other Membranes control it. Turn that on there first."
            ),
            _ => refusal(r.status, &r.body),
        });
    }
    let host = r.peer;
    let v: serde_json::Value = serde_json::from_slice(&r.body).map_err(|e| e.to_string())?;
    let (Some(b), Some(mac)) = (
        v["b"].as_str().and_then(link::unhex),
        v["mac"].as_str().and_then(link::unhex),
    ) else {
        return Err("That Membrane answered something unexpected.".into());
    };
    let Some(mine) = client.finish(host, me.fingerprint, &b, &mac) else {
        return Err("Wrong code. Check it on the other computer and try again.".into());
    };
    let confirm = serde_json::json!({ "mac": link::hex(&mine) });
    let r = link::request(me, addr, Some(host), "POST", "/link/confirm", Some(confirm))
        .await
        .map_err(|e| reach_error(address, &e))?;
    if r.status != 204 {
        return Err(refusal(r.status, &r.body));
    }
    let their_name = v["name"]
        .as_str()
        .filter(|n| !n.is_empty())
        .unwrap_or(address)
        .to_owned();
    Ok((their_name, host))
}

#[cfg(test)]
mod tests {
    use super::with_port;

    #[test]
    fn adds_the_default_port() {
        assert_eq!(with_port("192.168.1.20"), "192.168.1.20:8081");
        assert_eq!(with_port("192.168.1.20:9000"), "192.168.1.20:9000");
        assert_eq!(with_port("moonforge.local"), "moonforge.local:8081");
        assert_eq!(with_port("fe80::1"), "[fe80::1]:8081");
        assert_eq!(with_port("[fe80::1]"), "[fe80::1]:8081");
        assert_eq!(with_port("[fe80::1]:9000"), "[fe80::1]:9000");
    }
}
