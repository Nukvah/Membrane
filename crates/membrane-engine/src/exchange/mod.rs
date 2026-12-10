//! What peers swap besides pieces (M7.5 part 2): a magnet link's metadata ([`metadata`],
//! BEP 9) and peer lists ([`pex`], BEP 11). Plugs into librqbit through its
//! `MetadataFetcher` and `PeerExchange`.

pub mod metadata;
pub mod pex;

pub use metadata::Metadata;
pub use pex::Pex;
