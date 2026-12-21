//! What peers swap besides pieces: a magnet link's metadata ([`metadata`],
//! BEP 9), a v2 torrent's piece layers ([`layers`], BEP 52) and peer lists ([`pex`], BEP 11). Plugs into the torrent through its
//! `MetadataFetcher` and `PeerExchange`.

pub mod seam;
pub use seam::*;

mod held;
pub mod layers;
pub mod metadata;
pub mod pex;

pub use metadata::Metadata;
pub use pex::Pex;
