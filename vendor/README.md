# Vendored crates

## librqbit 9.1.0

`librqbit/` is the published librqbit 9.1.0 crate (Apache-2.0, notice in `librqbit/LICENSE`),
used through `[patch.crates-io]` in the workspace `Cargo.toml`. The web UI and test resources
are left out, so librqbit's own tests that read those files do not build here.

The first commit that added it has the crate unchanged, so `git diff` against that commit
shows everything Membrane changed. The changes, all aimed at memory in real swarms:

| Change | Where | Why |
|---|---|---|
| Session-wide peer limit (`SessionOptions::peer_limit_total`) | `session.rs`, `torrent_state/live/mod.rs` | librqbit only limits peers per torrent. Membrane uses 500 in total, like qBittorrent. |
| One retry queue per torrent instead of one sleeping task per dead peer | `torrent_state/live/mod.rs` | Real swarms hand out thousands of unreachable peers. Each one kept a task (about 2.5 KB) alive for up to a day. |
| Forget a peer after 3 failed retries in a row (about 10 s, 1 min, 6 min) | `torrent_state/live/peer/stats/atomic.rs` | Same as libtorrent's `max_failcount`. It was retried for 24 hours before. |
| Forget incoming peers when they disconnect | `torrent_state/live/mod.rs` | They were never retried, but stayed in the peer table for good. |
| At most 1000 known peers per torrent | `torrent_state/live/peers/mod.rs` | Like libtorrent's `max_peerlist_size`. Each entry costs about 750 bytes. |
| 17 KiB read buffer per peer instead of 32 KiB | `read_buf.rs` | One whole message (about 16.1 KiB) is all it has to hold. |

These are worth offering upstream (github.com/ikatson/rqbit). Once upstream has them, or
an equivalent, drop this folder and the `[patch.crates-io]` entry.
