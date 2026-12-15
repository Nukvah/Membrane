//! Tries UPnP port mapping once against the router of the network this runs on, and
//! prints each step: the routers found, our address, the router's outside address (and
//! whether peers on the internet could reach it at all), then a mapping made, read back
//! and removed again. Nothing is left mapped.
//!
//! `cargo run --release -p membrane-core --example upnp_check -- [PORT]` (default 51413)

use membrane_engine::net::upnp::{Proto, check};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let port: u16 = std::env::args()
        .nth(1)
        .map(|p| p.parse().expect("PORT"))
        .unwrap_or(51413);
    for line in check(port, &[Proto::Tcp, Proto::Udp]).await {
        println!("{line}");
    }
}
