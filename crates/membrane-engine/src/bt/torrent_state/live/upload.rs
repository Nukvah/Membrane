//! The upload queue: blocks peers asked of us wait here for the upload caps (the
//! torrent's, then the session's), and go to the peer's connection to be read and sent.

use std::{
    net::SocketAddr,
    num::NonZeroU32,
    sync::{Arc, atomic::Ordering},
};

use tokio::sync::mpsc::UnboundedReceiver;

use crate::bt::peer_wire::WriterRequest;
use crate::meta::ChunkInfo;
use crate::wire::msg::{Message, Request};

use super::{
    TorrentStateLive,
    peers::{PeerCountersAtomic, PeerTx},
};

/// A block a peer asked for.
pub(crate) struct UploadRequest {
    pub addr: SocketAddr,
    pub counters: Arc<PeerCountersAtomic>,
    pub tx: PeerTx,
    pub chunk: ChunkInfo,
}

pub(crate) type UploadTx = tokio::sync::mpsc::UnboundedSender<UploadRequest>;

/// Sends each block in turn once the caps let it go. A peer whose connection closed
/// meanwhile is skipped; one we choked meanwhile gets a reject (fast extension) or nothing.
pub(super) async fn run(
    state: Arc<TorrentStateLive>,
    mut rx: UnboundedReceiver<UploadRequest>,
) -> crate::bt::Result<()> {
    while let Some(r) = rx.recv().await {
        let Some(len) = NonZeroU32::new(r.chunk.size) else {
            continue;
        };
        let session = state.session_traffic.clone();
        let wait = async {
            state.shared.membrane.traffic.upload(len).await;
            if let Some(s) = &session {
                s.upload(len).await;
            }
        };
        tokio::select! {
            _ = r.tx.closed() => continue,
            _ = wait => {}
        }
        if !r.counters.unchoked.load(Ordering::Relaxed) {
            if state.peers.with_live(r.addr, |l| l.fast).unwrap_or(false) {
                let c = r.chunk;
                let reject = Request::new(c.piece_index.get(), c.offset, c.size);
                let _ = r.tx.send(WriterRequest::Message(Message::Reject(reject)));
            }
            continue;
        }
        let _ = r.tx.send(WriterRequest::ReadChunkRequest(r.chunk));
    }
    Ok(())
}
