//! Membrane: which peers we upload to (choking), behind an interface (M7.4). The choker
//! itself lives in membrane-engine (`choke`); librqbit sends the choke and unchoke messages
//! it decides on, and ignores requests from peers it chokes.
//!
//! librqbit unchoked every peer as soon as it connected and never choked anyone.

use std::{net::SocketAddr, time::Instant};

/// A live peer, as the choker sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChokePeer {
    pub addr: SocketAddr,
    /// The peer wants pieces from us.
    pub interested: bool,
    /// We let it download from us now.
    pub unchoked: bool,
    /// Piece bytes received from it so far.
    pub downloaded: u64,
    /// Piece bytes sent to it so far.
    pub uploaded: u64,
}

/// What the torrent is doing, for a round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChokeRound {
    pub now: Instant,
    /// Full rounds come every 10 s and may choke peers; between them, when a peer becomes
    /// interested, a round that isn't full may only unchoke more.
    pub full: bool,
    /// We have every piece we want, so only our upload counts.
    pub seeding: bool,
    /// The torrent is at its peer limit and known peers wait for a connection.
    pub crowded: bool,
}

/// The choker's decision.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChokeDecision {
    /// The peers to have unchoked from now on; the rest are choked.
    pub unchoke: Vec<SocketAddr>,
    /// A peer to disconnect, to make room for one that may be more useful. It is tried
    /// again later, like any peer that went away.
    pub drop: Option<SocketAddr>,
}

/// Decides who is unchoked, for one torrent while it runs.
pub trait Choker: Send {
    fn round(&mut self, round: ChokeRound, peers: &[ChokePeer]) -> ChokeDecision;
}

/// Makes each torrent's choker when it starts. Required in `SessionOptions::membrane_choker`.
pub trait ChokerFactory: Send + Sync + std::fmt::Debug {
    fn create(&self) -> Box<dyn Choker>;
}
