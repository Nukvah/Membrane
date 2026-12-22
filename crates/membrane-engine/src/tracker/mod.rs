//! Trackers: HTTP ([`http`]) and UDP ([`udp`]) ones, each announced to on its own
//! schedule ([`announce`]), and what each one last answered for the Trackers tab. Torrents
//! that aren't running get their counts from scrapes. The session sees all this through
//! [`seam`]'s traits.

mod announce;
mod http;
pub mod seam;
mod udp;

pub use seam::*;

use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::Context;
use url::Url;

use crate::meta::Id20;
use futures::future::BoxFuture;
use futures::stream::BoxStream;

/// Makes a session's [`SessionTrackers`]: opens the UDP socket every UDP announce of the
/// session goes through.
#[derive(Debug, Default, Clone, Copy)]
pub struct SessionTrackersFactory;

impl TrackersFactory for SessionTrackersFactory {
    fn create(&self, ctx: TrackerContext) -> BoxFuture<'_, anyhow::Result<Arc<dyn Trackers>>> {
        Box::pin(async move {
            let udp = udp::UdpTrackers::new(ctx.cancel)
                .await
                .context("can't open the UDP tracker socket")?;
            Ok(Arc::new(SessionTrackers {
                http: ctx.http,
                udp,
                public_ips: ctx.public_ips,
            }) as Arc<dyn Trackers>)
        })
    }
}

/// A session's trackers: its HTTP client and its UDP socket, shared by all its torrents.
pub struct SessionTrackers {
    http: reqwest::Client,
    udp: udp::UdpTrackers,
    public_ips: Arc<PublicIps>,
}

impl std::fmt::Debug for SessionTrackers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionTrackers").finish_non_exhaustive()
    }
}

impl Trackers for SessionTrackers {
    fn start(&self, start: TrackerStart) -> Option<BoxStream<'static, SocketAddr>> {
        announce::Announcer::start(
            start,
            self.http.clone(),
            self.udp.clone(),
            self.public_ips.clone(),
        )
    }

    fn scrape(
        &self,
        url: Url,
        hashes: Vec<Id20>,
    ) -> BoxFuture<'static, anyhow::Result<Vec<(Id20, ScrapeCounts)>>> {
        let (http, udp) = (self.http.clone(), self.udp.clone());
        Box::pin(async move { announce::scrape(&http, &udp, &url, &hashes).await })
    }
}

/// Reads what a tracker might send (see `crate::fuzz`): `how` picks the kind of answer.
#[cfg(any(test, fuzzing))]
pub(crate) fn read_any(how: u8, data: &[u8]) {
    match how % 4 {
        0 => drop(http::parse_answer(data)),
        1 => drop(http::parse_scrape(data)),
        n => drop(udp::parse_reply(data, n == 3)),
    }
}
