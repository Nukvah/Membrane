//! One torrent's announces, from librqbit's `tracker_comms.rs`: a task per tracker that
//! announces, waits what the tracker asks (or until a forced re-announce), and repeats,
//! retrying with backoff on errors, or when a tracker that refused us says (BEP 31). The peers they return come out as one stream, and each
//! answer goes into the torrent's [`TrackerReport`] for the Trackers tab.
//!
//! Each tracker gets "started" on its first announce, "completed" once when the download
//! finishes, and "stopped" when the torrent stops (paused or removed), so it drops us from
//! its list right away.

use std::collections::HashSet;
use std::net::{SocketAddr, SocketAddrV4, SocketAddrV6};
use std::sync::Arc;
use std::time::Duration;

use crate::meta::Id20;
use crate::tracker::{
    PublicIps, StopOnDrop, TorrentStatsProvider, TrackerReport, TrackerStart, TrackerState,
    TrackerStats, TrackerStatsState,
};
use anyhow::{Context, bail};
use backon::{ExponentialBuilder, Retryable};
use futures::StreamExt;
use futures::stream::{BoxStream, FuturesUnordered};
use parking_lot::Mutex;
use rand::RngExt;
use tracing::{Instrument, debug, debug_span, trace, trace_span};
use url::Url;

use super::http;
use super::udp::{self, UdpTrackerClient};

/// How long a "stopped" announce may take before it is given up.
const STOPPED_TIMEOUT: Duration = Duration::from_secs(5);

/// The shortest wait between two announces to one tracker, whatever it asks.
const MIN_INTERVAL: Duration = Duration::from_secs(5);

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
    match e
        .downcast_ref::<http::TrackerFailure>()
        .and_then(|f| f.retry_in)
    {
        Some(http::RetryIn::Never) => None,
        Some(http::RetryIn::Minutes(m)) => {
            backoff.reset();
            Some(Duration::from_secs(m.saturating_mul(60)).max(MIN_INTERVAL))
        }
        None => Some(backoff.next()),
    }
}

/// The event an announce carries (BEP 3, BEP 15).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Event {
    None,
    Started,
    Completed,
    Stopped,
}

impl Event {
    fn http(self) -> Option<http::TrackerRequestEvent> {
        match self {
            Event::None => None,
            Event::Started => Some(http::TrackerRequestEvent::Started),
            Event::Completed => Some(http::TrackerRequestEvent::Completed),
            Event::Stopped => Some(http::TrackerRequestEvent::Stopped),
        }
    }

    fn udp(self) -> u32 {
        match self {
            Event::None => udp::EVENT_NONE,
            Event::Started => udp::EVENT_STARTED,
            Event::Completed => udp::EVENT_COMPLETED,
            Event::Stopped => udp::EVENT_STOPPED,
        }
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

/// What one announce returned.
struct Answer {
    interval: Duration,
    seeders: u32,
    leechers: u32,
    peers: Vec<SocketAddr>,
    /// Where the tracker sees us (BEP 24; HTTP trackers only).
    external_ip: Option<std::net::IpAddr>,
}

pub(super) struct TrackerComms {
    info_hash: Id20,
    peer_id: Id20,
    stats: Box<dyn TorrentStatsProvider>,
    force_tracker_interval: Option<Duration>,
    tx: tokio::sync::mpsc::Sender<SocketAddr>,
    // This MUST be set as trackers don't work with 0 port.
    announce_port: u16,
    reqwest_client: reqwest::Client,
    udp_client: UdpTrackerClient,
    key: u32,
    report: Arc<TrackerReport>,
    /// Trackers that answered "started": they get "stopped" when the torrent stops.
    started: Mutex<HashSet<Url>>,
    public_ips: Arc<PublicIps>,
}

#[derive(Clone)]
enum SupportedTracker {
    Udp(Url),
    Http(Url),
}

impl SupportedTracker {
    fn url(&self) -> &Url {
        match self {
            SupportedTracker::Udp(u) | SupportedTracker::Http(u) => u,
        }
    }
}

impl std::fmt::Debug for SupportedTracker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self.url(), f)
    }
}

#[derive(Clone, Copy, Debug)]
enum UdpTrackerResolveResult {
    One(SocketAddr),
    Two(SocketAddrV4, SocketAddrV6),
}

async fn udp_tracker_to_socket_addrs(
    host: url::Host<&str>,
    port: u16,
) -> anyhow::Result<UdpTrackerResolveResult> {
    let res = match host {
        url::Host::Domain(name) => {
            // Use the first IPv4 and the first IPv6 addresses only.

            let mut v4: Option<SocketAddrV4> = None;
            let mut v6: Option<SocketAddrV6> = None;
            for addr in tokio::net::lookup_host((name, port))
                .await
                .with_context(|| format!("error looking up hostname {name}"))?
            {
                match (v4, v6, addr) {
                    (None, _, SocketAddr::V4(addr)) => v4 = Some(addr),
                    (_, None, SocketAddr::V6(addr)) => v6 = Some(addr),
                    _ => continue,
                }
            }
            let res = match (v4, v6) {
                (Some(v4), Some(v6)) => UdpTrackerResolveResult::Two(v4, v6),
                (Some(v4), None) => UdpTrackerResolveResult::One(v4.into()),
                (None, Some(v6)) => UdpTrackerResolveResult::One(v6.into()),
                _ => anyhow::bail!("zero addresses returned looking up {name}"),
            };
            trace!(?res, "resolved");
            res
        }
        url::Host::Ipv4(addr) => UdpTrackerResolveResult::One((addr, port).into()),
        url::Host::Ipv6(addr) => UdpTrackerResolveResult::One((addr, port).into()),
    };
    Ok(res)
}

fn udp_host_port(url: &Url) -> anyhow::Result<(url::Host<&str>, u16)> {
    if url.scheme() != "udp" {
        bail!("expected UDP scheme in {}", url);
    }
    Ok((
        url.host().context("missing host")?,
        url.port().context("missing port")?,
    ))
}

/// Scrapes one tracker (BEP 48 over HTTP, BEP 15 over UDP), in as many requests as it
/// takes. Torrents it didn't answer for are left out.
pub(super) async fn scrape(
    http_client: &reqwest::Client,
    udp_client: &UdpTrackerClient,
    url: &Url,
    hashes: &[Id20],
) -> anyhow::Result<Vec<(Id20, crate::tracker::ScrapeCounts)>> {
    let mut out = Vec::new();
    match url.scheme() {
        "udp" => {
            let (host, port) = udp_host_port(url)?;
            let addr = match udp_tracker_to_socket_addrs(host, port).await? {
                UdpTrackerResolveResult::One(a) => a,
                UdpTrackerResolveResult::Two(v4, _) => v4.into(),
            };
            for chunk in hashes.chunks(udp::MAX_SCRAPE) {
                out.extend(udp_client.scrape(addr, chunk).await?);
            }
        }
        "http" | "https" => {
            let scrape =
                http::scrape_url(url).context("this tracker's address can't be scraped")?;
            // Long URLs are refused by some servers: 50 torrents a request.
            for chunk in hashes.chunks(50) {
                let query = http::scrape_query(&scrape, chunk);
                let mut u = scrape.clone();
                u.set_query(Some(&query));
                let response = http_client.get(u).send().await?;
                if !response.status().is_success() {
                    bail!("tracker responded with {:?}", response.status());
                }
                let got = http::parse_scrape(&response.bytes().await?)?;
                out.extend(got.into_iter().filter(|(h, _)| chunk.contains(h)));
            }
        }
        other => bail!("{other} trackers are not supported"),
    }
    Ok(out)
}

/// Sends "stopped" to the trackers that were started, when the announce stream is dropped.
struct StopAnnounce {
    comms: Arc<TrackerComms>,
}

impl Drop for StopAnnounce {
    fn drop(&mut self) {
        let urls: Vec<Url> = self.comms.started.lock().drain().collect();
        if urls.is_empty() {
            return;
        }
        // Without a runtime (the whole program is ending) there is nobody to send it.
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let comms = self.comms.clone();
        rt.spawn(
            async move {
                let stats = comms.stats.get();
                let sends = urls.iter().map(|url| {
                    let comms = &comms;
                    async move {
                        let r = tokio::time::timeout(STOPPED_TIMEOUT, comms.stopped(url, &stats))
                            .await
                            .unwrap_or_else(|_| Err(anyhow::anyhow!("timed out")));
                        if let Err(e) = r {
                            debug!(tracker = %url, "error sending stopped: {e:#}");
                        }
                    }
                });
                futures::future::join_all(sends).await;
            }
            .instrument(debug_span!("tracker_stopped")),
        );
    }
}

impl TrackerComms {
    /// Starts announcing `start.trackers`; see [`crate::tracker::Trackers::start`].
    pub(super) fn start(
        start: TrackerStart,
        reqwest_client: reqwest::Client,
        udp_client: UdpTrackerClient,
        public_ips: Arc<PublicIps>,
    ) -> Option<BoxStream<'static, SocketAddr>> {
        let TrackerStart {
            info_hash,
            peer_id,
            trackers,
            stats,
            force_interval,
            announce_port,
            report,
        } = start;
        let trackers = trackers
            .into_iter()
            .filter_map(|t| match t.scheme() {
                "http" | "https" => Some(SupportedTracker::Http(t)),
                "udp" => Some(SupportedTracker::Udp(t)),
                _ => {
                    debug!("unsupported tracker URL: {}", t);
                    report.register(
                        t.as_str(),
                        TrackerState::Error(format!("{} trackers are not supported", t.scheme())),
                    );
                    None
                }
            })
            .collect::<Vec<_>>();
        if trackers.is_empty() {
            debug!(?info_hash, "trackers list is empty");
            return None;
        }

        trace!(?trackers);
        let urls: Vec<String> = trackers.iter().map(|t| t.url().to_string()).collect();
        for u in &urls {
            report.register(u, TrackerState::Updating);
        }

        let (tx, mut rx) = tokio::sync::mpsc::channel::<SocketAddr>(16);

        let s = async_stream::stream! {
            let _stop = StopOnDrop { report: report.clone(), urls };
            let comms = Arc::new(Self {
                info_hash,
                peer_id,
                stats,
                force_tracker_interval: force_interval,
                tx,
                announce_port,
                reqwest_client,
                udp_client,
                key: rand::random(),
                report,
                started: Default::default(),
                public_ips,
            });
            let _stopped = StopAnnounce { comms: comms.clone() };
            let mut futures = FuturesUnordered::new();
            for tracker in trackers {
                futures.push(comms.clone().monitor(tracker));
            }
            while !futures.is_empty() {
                tokio::select! {
                    addr = rx.recv() => {
                        if let Some(addr) = addr {
                            yield addr;
                        }
                    }
                    e = futures.next() => {
                        if let Some(Err(e)) = e {
                            debug!("error: {e}");
                        }
                    }
                }
            }
        };

        Some(s.boxed())
    }

    /// Announces to one tracker until the torrent stops or the tracker is removed.
    async fn monitor(self: Arc<Self>, tracker: SupportedTracker) -> anyhow::Result<()> {
        let url = tracker.url().to_string();
        let report = self.report.clone();
        tokio::select! {
            r = self.run(tracker) => r,
            _ = report.removed(&url) => {
                debug!(%url, "tracker removed");
                Ok(())
            }
        }
    }

    async fn run(self: Arc<Self>, tracker: SupportedTracker) -> anyhow::Result<()> {
        let info_hash = self.info_hash;
        match tracker {
            SupportedTracker::Udp(url) => {
                let span = debug_span!(parent: None, "udp_tracker", tracker = %url, info_hash = ?info_hash);
                self.task_single_tracker_monitor_udp(url)
                    .instrument(span)
                    .await
            }
            SupportedTracker::Http(url) => {
                let span = debug_span!(
                    parent: None,
                    "http_tracker",
                    tracker = %url,
                    info_hash = ?info_hash
                );
                self.task_single_tracker_monitor_http(url)
                    .instrument(span)
                    .await
            }
        }
    }

    /// Waits `interval`, or less if a re-announce is forced (for every tracker or this one).
    async fn wait(&self, url: &str, interval: Duration) {
        tokio::select! {
            _ = tokio::time::sleep(interval) => {}
            _ = self.report.kicked_for(url) => {}
        }
    }

    /// Hands the answer's peers to the torrent and records the answer.
    async fn answered(&self, url: &Url, answer: Answer) -> anyhow::Result<Duration> {
        let interval = self
            .force_tracker_interval
            .unwrap_or(answer.interval)
            .max(MIN_INTERVAL);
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
            self.tx.send(peer).await.context("rx closed")?;
        }
        Ok(interval)
    }

    fn mark_started(&self, url: &Url) {
        self.started.lock().insert(url.clone());
    }

    async fn task_single_tracker_monitor_http(&self, tracker_url: Url) -> anyhow::Result<()> {
        trace!(url=%tracker_url, "starting monitor");
        let url = tracker_url.as_str();
        let mut events = Events::default();
        let mut backoff = Backoff::default();
        loop {
            let stats = self.stats.get();
            let event = events.next(&stats);
            match self.announce_http(&tracker_url, event, &stats).await {
                Ok(answer) => {
                    events.sent(event, &stats);
                    backoff.reset();
                    self.mark_started(&tracker_url);
                    let interval = self.answered(&tracker_url, answer).await?;
                    debug!("sleeping for {:?} after calling tracker", interval);
                    self.wait(url, interval).await;
                }
                Err(e) => self.after_failure(url, &e, &mut backoff).await,
            }
        }
    }

    /// Records a failed announce and waits for the retry: what the tracker asked (BEP 31)
    /// or the backoff; for a tracker that asked never to be asked again, until the user
    /// asks it (Announce). Either way Announce cuts the wait short.
    async fn after_failure(&self, url: &str, e: &anyhow::Error, backoff: &mut Backoff) {
        let retry = retry_after(e, backoff);
        debug!(?retry, "error calling tracker: {e:#}");
        self.report.failed(url, e, retry);
        match retry {
            Some(d) => self.wait(url, d).await,
            None => self.report.kicked_for(url).await,
        }
    }

    async fn announce_http(
        &self,
        tracker_url: &Url,
        event: Event,
        stats: &TrackerStats,
    ) -> anyhow::Result<Answer> {
        let request = http::TrackerRequest {
            info_hash: &self.info_hash,
            peer_id: &self.peer_id,
            port: self.announce_port,
            uploaded: stats.uploaded_bytes,
            downloaded: stats.downloaded_bytes,
            left: stats.left(),
            compact: true,
            no_peer_id: false,
            event: event.http(),
            ip: None,
            numwant: None,
            key: Some(self.key),
            trackerid: None,
        };

        let mut url = tracker_url.clone();

        let mut queries = request.as_querystring();
        if let Some(url_query) = url.query() {
            queries.push_str(&format!("&{}", url_query));
        }
        url.set_query(Some(&queries));

        let response: reqwest::Response = self.reqwest_client.get(url).send().await?;
        if !response.status().is_success() {
            anyhow::bail!("tracker responded with {:?}", response.status());
        }
        let bytes = response.bytes().await?;
        let response = http::parse_response(&bytes)?;

        // "min interval" only limits re-announces we ask for; the tracker wants "interval".
        let interval = response.interval.max(response.min_interval.unwrap_or(0));
        Ok(Answer {
            interval: Duration::from_secs(interval),
            seeders: response.complete.min(u32::MAX as u64) as u32,
            leechers: response.incomplete.min(u32::MAX as u64) as u32,
            peers: response.peers,
            external_ip: response.external_ip,
        })
    }

    async fn task_single_tracker_monitor_udp(&self, url: Url) -> anyhow::Result<()> {
        let (host, port) = udp_host_port(&url)?;

        let report_url = url.to_string();
        let url_data = udp::url_data(&url);
        let mut events = Events::default();
        let mut backoff = Backoff::default();
        let mut prev_addrs: Option<UdpTrackerResolveResult> = None;
        loop {
            // This should retry forever until the addrs are resolved.
            let addrs = (async || {
                udp_tracker_to_socket_addrs(host.clone(), port)
                    .instrument(trace_span!("resolve", ?host))
                    .await
                    .or_else(|err| prev_addrs.ok_or(err))
            })
            .retry(
                ExponentialBuilder::new()
                    .without_max_times()
                    .with_max_delay(Duration::from_secs(60))
                    .with_jitter(),
            )
            .notify(|err, retry| {
                debug!(retry_in=?retry, "error resolving tracker: {err:#}");
                self.report.failed(&report_url, err, Some(retry));
            })
            .await
            .context("this shouldn't happen: failed resolving tracker addrs")?;

            prev_addrs = Some(addrs);

            let stats = self.stats.get();
            let event = events.next(&stats);
            let result = match addrs {
                UdpTrackerResolveResult::One(addr) => {
                    self.announce_udp(addr, event, &stats, &url_data)
                        .instrument(trace_span!("udp request", ?addr))
                        .await
                }
                UdpTrackerResolveResult::Two(v4, v6) => {
                    let (r4, r6) = tokio::join!(
                        self.announce_udp(v4.into(), event, &stats, &url_data)
                            .instrument(trace_span!("udp request", addr=?v4)),
                        self.announce_udp(v6.into(), event, &stats, &url_data)
                            .instrument(trace_span!("udp request", addr=?v6))
                    );
                    match (r4, r6) {
                        (Ok(mut a4), Ok(a6)) => {
                            a4.peers.extend(a6.peers);
                            Ok(a4)
                        }
                        (Ok(a), Err(_)) | (Err(_), Ok(a)) => Ok(a),
                        (Err(e), Err(_)) => Err(e),
                    }
                }
            };
            match result {
                Ok(answer) => {
                    events.sent(event, &stats);
                    backoff.reset();
                    self.mark_started(&url);
                    let interval = self.answered(&url, answer).await?;
                    trace!(?interval, "sleeping");
                    self.wait(&report_url, interval).await;
                }
                Err(e) => self.after_failure(&report_url, &e, &mut backoff).await,
            }
        }
    }

    async fn announce_udp(
        &self,
        addr: SocketAddr,
        event: Event,
        stats: &TrackerStats,
        url_data: &[u8],
    ) -> anyhow::Result<Answer> {
        let request = udp::AnnounceFields {
            info_hash: self.info_hash,
            peer_id: self.peer_id,
            downloaded: stats.downloaded_bytes,
            left: stats.left(),
            uploaded: stats.uploaded_bytes,
            event: event.udp(),
            key: self.key,
            port: self.announce_port,
            url_data: url_data.to_vec(),
        };

        match self.udp_client.announce(addr, request).await {
            Ok(response) => {
                trace!(len = response.addrs.len(), "received announce response");
                Ok(Answer {
                    interval: Duration::from_secs(response.interval as u64),
                    seeders: response.seeders,
                    leechers: response.leechers,
                    peers: response.addrs,
                    external_ip: None,
                })
            }
            Err(e) => {
                debug!(?addr, "error reading announce response: {e:#}");
                Err(e)
            }
        }
    }

    /// One "stopped" announce; the answer's peers are not used.
    async fn stopped(&self, url: &Url, stats: &TrackerStats) -> anyhow::Result<()> {
        match url.scheme() {
            "udp" => {
                let (host, port) = udp_host_port(url)?;
                let addr = match udp_tracker_to_socket_addrs(host, port).await? {
                    UdpTrackerResolveResult::One(a) => a,
                    UdpTrackerResolveResult::Two(v4, _) => v4.into(),
                };
                self.announce_udp(addr, Event::Stopped, stats, &udp::url_data(url))
                    .await?;
            }
            _ => {
                self.announce_http(url, Event::Stopped, stats).await?;
            }
        }
        debug!(tracker = %url, "sent stopped");
        Ok(())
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
}
