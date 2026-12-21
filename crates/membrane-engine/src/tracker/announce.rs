//! One torrent's announces. Each tracker gets a task that announces, waits the interval
//! the tracker asks (or less when the user asks for Announce), and repeats. After a failure
//! it waits what the tracker said (BEP 31) or a backoff that grows. The peers of every
//! tracker come out as one stream, and each answer goes into the torrent's
//! [`TrackerReport`] for the Trackers tab.
//!
//! A hybrid torrent announces under both info hashes, one right after the other: peers
//! that know only one of them still find us, and we them.
//!
//! Each tracker gets "started" on its first announce, "completed" once when the download
//! finishes, and "stopped" when the torrent stops (paused or removed), so it drops us from
//! its list right away.

use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, bail};
use futures::StreamExt;
use futures::stream::{BoxStream, FuturesUnordered};
use parking_lot::Mutex;
use rand::RngExt;
use tracing::{Instrument, debug, debug_span, trace};
use url::Url;

use super::udp::{self, UdpTrackers};
use super::{
    PublicIps, ScrapeCounts, StopOnDrop, TorrentStatsProvider, TrackerReport, TrackerStart,
    TrackerState, TrackerStats, TrackerStatsState, http,
};
use crate::meta::Id20;

/// How long a "stopped" announce may take before it is given up.
const STOPPED_TIMEOUT: Duration = Duration::from_secs(5);

/// The shortest wait between two announces to one tracker, whatever it asks.
const MIN_INTERVAL: Duration = Duration::from_secs(5);

/// The longest wait a tracker can ask for. The time of its next announce is worked out from
/// it, and a number near the largest there is would be past what a clock can hold.
const MAX_INTERVAL: Duration = Duration::from_secs(7 * 24 * 3600);

/// The longest answer read from an HTTP tracker: real ones are a few KiB.
const MAX_ANSWER: usize = 2 * 1024 * 1024;

/// How long an HTTP tracker may take for a whole answer.
const HTTP_TIMEOUT: Duration = Duration::from_secs(60);

/// Peers taken from one answer at most; trackers send 50 to 200.
pub(super) const MAX_PEERS: usize = 2000;

/// HTTP scrapes ask for this many torrents at most: some servers refuse long URLs.
const HTTP_SCRAPE: usize = 50;

/// The event an announce carries (BEP 3, BEP 15).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Event {
    None,
    Started,
    Completed,
    Stopped,
}

/// What an announce sends, over HTTP or UDP.
#[derive(Debug, Clone)]
pub(super) struct Request {
    pub info_hash: Id20,
    pub peer_id: Id20,
    pub port: u16,
    pub uploaded: u64,
    pub downloaded: u64,
    pub left: u64,
    pub event: Event,
    /// Random per torrent, so a tracker knows us after our address changes.
    pub key: u32,
}

/// What a tracker answered, over HTTP or UDP.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Answer {
    /// Seconds until the next announce (over HTTP: "min interval" if that is longer).
    pub interval: u64,
    pub seeders: u32,
    pub leechers: u32,
    pub peers: Vec<SocketAddr>,
    /// Where the tracker sees us (BEP 24, HTTP only).
    pub external_ip: Option<IpAddr>,
}

/// Waits after failed announces: 10 s, doubling up to 10 minutes, each up to a quarter
/// longer at random so that many torrents on one tracker spread out.
#[derive(Debug, Default)]
struct Backoff {
    failures: u32,
}

impl Backoff {
    const MIN: Duration = Duration::from_secs(10);
    const MAX: Duration = Duration::from_secs(600);

    fn next(&mut self) -> Duration {
        let base = Self::MIN
            .saturating_mul(1 << self.failures.min(10))
            .min(Self::MAX);
        self.failures = self.failures.saturating_add(1);
        base.mul_f64(1.0 + rand::rng().random_range(0.0..0.25))
    }

    fn reset(&mut self) {
        self.failures = 0;
    }
}

/// How long to wait after a failed announce: what the tracker asked (BEP 31), else the
/// backoff. `None`: it asked never to be asked again.
fn retry_after(e: &anyhow::Error, backoff: &mut Backoff) -> Option<Duration> {
    match e.downcast_ref::<http::Refused>().and_then(|r| r.retry_in) {
        Some(http::RetryIn::Never) => None,
        Some(http::RetryIn::Minutes(m)) => {
            backoff.reset();
            Some(Duration::from_secs(m.saturating_mul(60)).clamp(MIN_INTERVAL, MAX_INTERVAL))
        }
        None => Some(backoff.next()),
    }
}

/// Which events one tracker was sent.
#[derive(Debug, Default)]
pub(super) struct Events {
    started: bool,
    /// Seen downloading (live, not complete): only then does finishing send "completed".
    /// A torrent that was complete from the start never sends it.
    downloading: bool,
    completed: bool,
}

impl Events {
    /// The event for the next announce, with the torrent's current numbers.
    pub(super) fn next(&self, stats: &TrackerStats) -> Event {
        if !self.started {
            Event::Started
        } else if self.downloading
            && !self.completed
            && stats.torrent_state == TrackerStatsState::Live
            && stats.is_completed()
        {
            Event::Completed
        } else {
            Event::None
        }
    }

    /// The tracker answered an announce that carried `event`.
    pub(super) fn sent(&mut self, event: Event, stats: &TrackerStats) {
        self.started = true;
        if event == Event::Completed {
            self.completed = true;
        }
        if stats.torrent_state == TrackerStatsState::Live && !stats.is_completed() {
            self.downloading = true;
        }
    }
}

/// A UDP tracker's addresses: its first IPv4 and its first IPv6 one, IPv4 first.
async fn udp_addrs(url: &Url) -> anyhow::Result<Vec<SocketAddr>> {
    let port = url.port().context("UDP tracker without a port")?;
    let name = match url.host().context("tracker without a host")? {
        url::Host::Ipv4(ip) => return Ok(vec![(ip, port).into()]),
        url::Host::Ipv6(ip) => return Ok(vec![(ip, port).into()]),
        url::Host::Domain(name) => name,
    };
    let found: Vec<SocketAddr> = tokio::net::lookup_host((name, port))
        .await
        .with_context(|| format!("can't look up {name}"))?
        .collect();
    let addrs: Vec<SocketAddr> = [
        found.iter().find(|a| a.is_ipv4()),
        found.iter().find(|a| a.is_ipv6()),
    ]
    .into_iter()
    .flatten()
    .copied()
    .collect();
    if addrs.is_empty() {
        bail!("{name} has no address");
    }
    Ok(addrs)
}

async fn http_get(client: &reqwest::Client, url: Url) -> anyhow::Result<Vec<u8>> {
    let mut response = client.get(url).timeout(HTTP_TIMEOUT).send().await?;
    let status = response.status();
    if !status.is_success() {
        bail!("tracker answered HTTP {status}");
    }
    // Read piece by piece: an answer can be longer than it says, or never end.
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if body.len() + chunk.len() > MAX_ANSWER {
            bail!("the tracker's answer is too long");
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Scrapes one tracker (BEP 48 over HTTP, BEP 15 over UDP), in as many requests as it
/// takes. Torrents it didn't answer for are left out.
pub(super) async fn scrape(
    http_client: &reqwest::Client,
    udp: &UdpTrackers,
    url: &Url,
    hashes: &[Id20],
) -> anyhow::Result<Vec<(Id20, ScrapeCounts)>> {
    let mut out = Vec::new();
    match url.scheme() {
        "udp" => {
            let addr = udp_addrs(url).await?[0];
            for chunk in hashes.chunks(udp::MAX_SCRAPE) {
                out.extend(udp.scrape(addr, chunk).await?);
            }
        }
        "http" | "https" => {
            let scrape =
                http::scrape_url(url).context("this tracker's address can't be scraped")?;
            for chunk in hashes.chunks(HTTP_SCRAPE) {
                let body = http_get(http_client, http::scrape_request(&scrape, chunk)).await?;
                let got = http::parse_scrape(&body)?;
                out.extend(got.into_iter().filter(|(h, _)| chunk.contains(h)));
            }
        }
        other => bail!("{other} trackers are not supported"),
    }
    Ok(out)
}

/// What every tracker task of one torrent shares.
pub(super) struct Announcer {
    info_hash: Id20,
    info_hash_v2: Option<Id20>,
    peer_id: Id20,
    key: u32,
    port: u16,
    stats: Box<dyn TorrentStatsProvider>,
    force_interval: Option<Duration>,
    peers: tokio::sync::mpsc::Sender<SocketAddr>,
    http: reqwest::Client,
    udp: UdpTrackers,
    report: Arc<TrackerReport>,
    public_ips: Arc<PublicIps>,
    /// Trackers that answered "started": they get "stopped" when the torrent stops.
    started: Mutex<HashSet<Url>>,
}

/// Sends "stopped" to the trackers that were started, when the announce stream is dropped.
struct SendStopped(Arc<Announcer>);

impl Drop for SendStopped {
    fn drop(&mut self) {
        let urls: Vec<Url> = self.0.started.lock().drain().collect();
        if urls.is_empty() {
            return;
        }
        // Without a runtime (the whole program is ending) there is nobody to send it.
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let a = self.0.clone();
        rt.spawn(
            async move {
                let stats = a.stats.get();
                futures::future::join_all(urls.iter().map(|url| {
                    let a = &a;
                    async move {
                        let sent = tokio::time::timeout(
                            STOPPED_TIMEOUT,
                            a.announce(url, Event::Stopped, &stats, &mut Vec::new()),
                        )
                        .await;
                        match sent {
                            Ok(Ok(_)) => debug!(tracker = %url, "sent stopped"),
                            Ok(Err(e)) => debug!(tracker = %url, "error sending stopped: {e:#}"),
                            Err(_) => debug!(tracker = %url, "sending stopped timed out"),
                        }
                    }
                }))
                .await;
            }
            .instrument(debug_span!("tracker_stopped")),
        );
    }
}

impl Announcer {
    /// Starts announcing `start.trackers`; see [`super::Trackers::start`].
    pub(super) fn start(
        start: TrackerStart,
        http: reqwest::Client,
        udp: UdpTrackers,
        public_ips: Arc<PublicIps>,
    ) -> Option<BoxStream<'static, SocketAddr>> {
        let TrackerStart {
            info_hash,
            info_hash_v2,
            peer_id,
            trackers,
            stats,
            force_interval,
            announce_port,
            report,
        } = start;
        let trackers: Vec<Url> = trackers
            .into_iter()
            .filter(|t| match t.scheme() {
                "http" | "https" | "udp" => true,
                other => {
                    debug!(tracker = %t, "unsupported tracker");
                    let e = format!("{other} trackers are not supported");
                    report.register(t.as_str(), TrackerState::Error(e));
                    false
                }
            })
            .collect();
        if trackers.is_empty() {
            debug!(?info_hash, "no tracker to announce to");
            return None;
        }
        let urls: Vec<String> = trackers.iter().map(|t| t.to_string()).collect();
        for u in &urls {
            report.register(u, TrackerState::Updating);
        }

        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        let s = async_stream::stream! {
            let _stop = StopOnDrop { report: report.clone(), urls };
            let a = Arc::new(Self {
                info_hash,
                info_hash_v2,
                peer_id,
                key: rand::random(),
                port: announce_port,
                stats,
                force_interval,
                peers: tx,
                http,
                udp,
                report,
                public_ips,
                started: Default::default(),
            });
            let _stopped = SendStopped(a.clone());
            let mut tasks: FuturesUnordered<_> =
                trackers.into_iter().map(|url| a.clone().watch(url)).collect();
            while !tasks.is_empty() {
                tokio::select! {
                    Some(peer) = rx.recv() => yield peer,
                    Some(r) = tasks.next() => {
                        if let Err(e) = r {
                            debug!("tracker task ended: {e:#}");
                        }
                    }
                }
            }
        };
        Some(s.boxed())
    }

    /// Announces to one tracker until the torrent stops or the user removes the tracker.
    async fn watch(self: Arc<Self>, url: Url) -> anyhow::Result<()> {
        let span =
            debug_span!(parent: None, "tracker", tracker = %url, info_hash = ?self.info_hash);
        tokio::select! {
            r = self.run(&url).instrument(span) => r,
            _ = self.report.removed(url.as_str()) => {
                debug!(tracker = %url, "tracker removed");
                Ok(())
            }
        }
    }

    async fn run(&self, url: &Url) -> anyhow::Result<()> {
        let mut events = Events::default();
        let mut backoff = Backoff::default();
        // A UDP tracker's last addresses, used when looking it up again fails.
        let mut addrs = Vec::new();
        loop {
            let stats = self.stats.get();
            let event = events.next(&stats);
            match self.announce(url, event, &stats, &mut addrs).await {
                Ok(answer) => {
                    events.sent(event, &stats);
                    backoff.reset();
                    self.started.lock().insert(url.clone());
                    let interval = self.answered(url, answer).await?;
                    trace!(?interval, "announced");
                    self.wait(url.as_str(), interval).await;
                }
                Err(e) => self.after_failure(url.as_str(), &e, &mut backoff).await,
            }
        }
    }

    /// One announce, and for a hybrid a second one under its v2 info hash: that one may
    /// fail (a tracker that doesn't know the hash), and adds its peers and counts.
    async fn announce(
        &self,
        url: &Url,
        event: Event,
        stats: &TrackerStats,
        addrs: &mut Vec<SocketAddr>,
    ) -> anyhow::Result<Answer> {
        let mut answer = self
            .announce_one(self.info_hash, url, event, stats, addrs)
            .await?;
        if let Some(v2) = self.info_hash_v2 {
            match self.announce_one(v2, url, event, stats, addrs).await {
                Ok(a) => {
                    answer.seeders = answer.seeders.max(a.seeders);
                    answer.leechers = answer.leechers.max(a.leechers);
                    for p in a.peers {
                        if !answer.peers.contains(&p) {
                            answer.peers.push(p);
                        }
                    }
                    answer.external_ip = answer.external_ip.or(a.external_ip);
                }
                Err(e) => debug!("announce under the v2 info hash failed: {e:#}"),
            }
        }
        Ok(answer)
    }

    /// One announce under `info_hash`. For a UDP tracker with an IPv4 and an IPv6
    /// address, to both at once, their peers merged; it fails only if both do.
    async fn announce_one(
        &self,
        info_hash: Id20,
        url: &Url,
        event: Event,
        stats: &TrackerStats,
        addrs: &mut Vec<SocketAddr>,
    ) -> anyhow::Result<Answer> {
        let r = Request {
            info_hash,
            peer_id: self.peer_id,
            port: self.port,
            uploaded: stats.uploaded_bytes,
            downloaded: stats.downloaded_bytes,
            left: stats.left(),
            event,
            key: self.key,
        };
        if url.scheme() != "udp" {
            let body = http_get(&self.http, http::announce_url(url, &r)).await?;
            return http::parse_answer(&body);
        }
        match udp_addrs(url).await {
            Ok(found) => *addrs = found,
            Err(e) if addrs.is_empty() => return Err(e),
            Err(e) => debug!("looking up again failed, using the last addresses: {e:#}"),
        }
        let data = udp::url_data(url);
        let results =
            futures::future::join_all(addrs.iter().map(|&addr| self.udp.announce(addr, &r, &data)))
                .await;
        let mut merged: Option<Answer> = None;
        let mut error = None;
        for result in results {
            match (result, &mut merged) {
                (Ok(a), Some(m)) => m.peers.extend(a.peers),
                (Ok(a), None) => merged = Some(a),
                (Err(e), _) => {
                    debug!("UDP announce failed: {e:#}");
                    error.get_or_insert(e);
                }
            }
        }
        merged.ok_or_else(|| error.expect("at least one address"))
    }

    /// Records an answer and hands its peers to the torrent. The wait until the next
    /// announce.
    async fn answered(&self, url: &Url, answer: Answer) -> anyhow::Result<Duration> {
        let interval = self
            .force_interval
            .unwrap_or(Duration::from_secs(answer.interval))
            .clamp(MIN_INTERVAL, MAX_INTERVAL);
        self.report.ok(
            url.as_str(),
            answer.seeders,
            answer.leechers,
            answer.peers.len(),
            interval,
        );
        if let Some(ip) = answer.external_ip {
            self.public_ips.seen(ip);
        }
        for peer in answer.peers {
            self.peers.send(peer).await.context("torrent gone")?;
        }
        Ok(interval)
    }

    /// Records a failed announce and waits for the retry: what the tracker asked (BEP 31)
    /// or the backoff; for a tracker that asked never to be asked again, until the user
    /// asks for Announce. Either way Announce cuts the wait short.
    async fn after_failure(&self, url: &str, e: &anyhow::Error, backoff: &mut Backoff) {
        let retry = retry_after(e, backoff);
        debug!(?retry, "announce failed: {e:#}");
        self.report.failed(url, e, retry);
        match retry {
            Some(d) => self.wait(url, d).await,
            None => self.report.kicked_for(url).await,
        }
    }

    /// Waits `d`, or less if the user asks for Announce (on every tracker or this one).
    async fn wait(&self, url: &str, d: Duration) {
        tokio::select! {
            _ = tokio::time::sleep(d) => {}
            _ = self.report.kicked_for(url) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(state: TrackerStatsState, downloaded: u64) -> TrackerStats {
        TrackerStats {
            uploaded_bytes: 0,
            downloaded_bytes: downloaded,
            total_bytes: 100,
            torrent_state: state,
        }
    }

    #[test]
    fn started_then_completed_once() {
        let mut e = Events::default();
        let s = stats(TrackerStatsState::Live, 10);
        assert_eq!(e.next(&s), Event::Started);
        e.sent(Event::Started, &s);
        assert_eq!(e.next(&s), Event::None);
        let done = stats(TrackerStatsState::Live, 100);
        assert_eq!(e.next(&done), Event::Completed);
        e.sent(Event::Completed, &done);
        assert_eq!(e.next(&done), Event::None);
    }

    #[test]
    fn failed_started_is_sent_again() {
        let e = Events::default();
        let s = stats(TrackerStatsState::Live, 10);
        assert_eq!(e.next(&s), Event::Started);
        // Not answered: still "started".
        assert_eq!(e.next(&s), Event::Started);
    }

    #[test]
    fn complete_from_the_start_never_sends_completed() {
        let mut e = Events::default();
        // Checking the files first, then seeding.
        let checking = stats(TrackerStatsState::Initializing, 0);
        e.sent(e.next(&checking), &checking);
        let seeding = stats(TrackerStatsState::Live, 100);
        assert_eq!(e.next(&seeding), Event::None);
        e.sent(Event::None, &seeding);
        assert_eq!(e.next(&seeding), Event::None);
    }

    #[test]
    fn retry_in_from_the_tracker_or_backoff() {
        let mut b = Backoff::default();
        let refused = |retry_in| {
            anyhow::Error::from(http::Refused {
                reason: "busy".into(),
                retry_in,
            })
        };
        assert_eq!(
            retry_after(&refused(Some(http::RetryIn::Minutes(2))), &mut b),
            Some(Duration::from_secs(120))
        );
        assert_eq!(
            retry_after(&refused(Some(http::RetryIn::Never)), &mut b),
            None
        );
        let first = retry_after(&anyhow::anyhow!("timed out"), &mut b).unwrap();
        assert!((Backoff::MIN..Backoff::MIN.mul_f64(1.25)).contains(&first));
        let second = retry_after(&refused(None), &mut b).unwrap();
        assert!(second >= Backoff::MIN * 2);
    }
}
