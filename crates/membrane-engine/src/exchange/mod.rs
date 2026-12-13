//! What peers swap besides pieces: a magnet link's metadata ([`metadata`],
//! BEP 9) and peer lists ([`pex`], BEP 11). Plugs into `bt` through its
//! `MetadataFetcher` and `PeerExchange`.

pub mod metadata;
mod held;
pub mod pex;

pub use metadata::Metadata;
pub use pex::Pex;
