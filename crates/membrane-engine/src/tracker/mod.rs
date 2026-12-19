//! Tracker announces: HTTP ([`http`]) and UDP ([`udp`]) trackers, each
//! announced on its own schedule ([`announce`]), and what each one last answered for the
//! Trackers tab. Torrents that aren't running get their counts from scrapes. The session sees them through [`seam`]'s traits.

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
            let udp = udp::UdpTrackerClient::new(ctx.cancel)
                .await
                .context("error creating UDP tracker client")?;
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
    udp: udp::UdpTrackerClient,
    public_ips: Arc<PublicIps>,
}

impl std::fmt::Debug for SessionTrackers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionTrackers").finish_non_exhaustive()
    }
}

impl Trackers for SessionTrackers {
    fn start(&self, start: TrackerStart) -> Option<BoxStream<'static, SocketAddr>> {
        announce::TrackerComms::start(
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
