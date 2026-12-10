//! Tracker announces (M7.5 part 1): HTTP ([`http`]) and UDP ([`udp`]) trackers, each
//! announced on its own schedule ([`announce`]), and what each one last answered for the
//! Trackers tab. Plugs into librqbit through its `TrackersFactory`.

mod announce;
mod http;
mod udp;

use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::Context;
use futures::stream::BoxStream;
use librqbit::peer_wire::BoxFuture;
use librqbit::trackers::{TrackerContext, TrackerStart, Trackers, TrackersFactory};

/// Makes a session's [`SessionTrackers`]: opens the UDP socket every UDP announce of the
/// session goes through.
#[derive(Debug, Default, Clone, Copy)]
pub struct SessionTrackersFactory;

impl TrackersFactory for SessionTrackersFactory {
    fn create(&self, ctx: TrackerContext) -> BoxFuture<'_, anyhow::Result<Arc<dyn Trackers>>> {
        Box::pin(async move {
            let udp = udp::UdpTrackerClient::new(ctx.cancel, ctx.bind_device.as_ref())
                .await
                .context("error creating UDP tracker client")?;
            Ok(Arc::new(SessionTrackers {
                http: ctx.http,
                udp,
            }) as Arc<dyn Trackers>)
        })
    }
}

/// A session's trackers: its HTTP client and its UDP socket, shared by all its torrents.
pub struct SessionTrackers {
    http: reqwest::Client,
    udp: udp::UdpTrackerClient,
}

impl std::fmt::Debug for SessionTrackers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionTrackers").finish_non_exhaustive()
    }
}

impl Trackers for SessionTrackers {
    fn start(&self, start: TrackerStart) -> Option<BoxStream<'static, SocketAddr>> {
        announce::TrackerComms::start(start, self.http.clone(), self.udp.clone())
    }
}
