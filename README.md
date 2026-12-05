# Membrane

A cross-platform BitTorrent client in Rust. Desktop first, with a goal of staying under 40 MB of RAM.

- **Engine:** [librqbit](https://github.com/ikatson/rqbit) (Apache-2.0), wrapped by `crates/membrane-core`.
- **UI:** [Slint](https://slint.dev) with the software renderer, in `crates/membrane-app`.
- **Design:** soft bento look with Console density, see [docs/design](docs/design/README.md).

## Screenshots

These are **design renders** of where the UI is heading, not screenshots of the running app.
The app is still being built and does not have all of this yet. More screens and the full spec are in
[docs/design](docs/design/README.md).

| Light | Dark |
|---|---|
| ![Overview, light](docs/design/mockups/1-overview.png) | ![Overview, dark](docs/design/mockups/dark/1-overview.png) |
| Torrent list, Overview tab with speed and live pieces, Add torrent dialog | Same, dark theme |
| ![Peers, light](docs/design/mockups/3-peers.png) | ![Peers, dark](docs/design/mockups/dark/3-peers.png) |
| Peers tab with country flags and filter chips | Same, dark theme |
| ![Settings, light](docs/design/mockups/5-settings-speed-data.png) | ![Settings, dark](docs/design/mockups/dark/5-settings-speed-data.png) |
| Settings: data cap, speed limits, connections | Same, dark theme |

The current prototype window, for comparison:

![Prototype torrent list](docs/prototype/list.png)

## Status

Prototype. The window shows the torrent list with live data. Adding torrents from the UI,
pause/resume, the detail tabs, settings and packaging come next.

## Build and run

```sh
cargo run --release -p membrane-app -- [--dir DOWNLOAD_DIR] [MAGNET | URL | FILE.torrent]...
```

Downloads go to `~/Downloads/Membrane` unless `--dir` is given.

On Linux the build needs the fontconfig and xkbcommon development packages
(for example `libfontconfig-dev libxkbcommon-dev` on Debian/Ubuntu).

Environment variables for development:

| Variable | Effect |
|---|---|
| `MEMBRANE_RSS_LOG=1` | Print memory (RSS and PSS on Linux, Working Set and Private Bytes on Windows), peers and speeds to stderr every 5 s. |
| `MEMBRANE_PEERS=ip:port,...` | Hand these peers to every torrent, for local swarm testing. |
| `MEMBRANE_DOWN_LIMIT=bytes_per_sec` | Cap the download speed. |
| `MEMBRANE_UP_LIMIT=bytes_per_sec` | Cap the upload speed. |
| `RUST_LOG=...` | Log filter (defaults to warnings). |

### Local swarm for testing

`local_swarm` seeds made-up test torrents on localhost, so memory can be measured without internet peers:

```sh
cargo run --release -p membrane-core --example local_swarm -- /tmp/swarm 10 1000 51413
MEMBRANE_RSS_LOG=1 MEMBRANE_PEERS=127.0.0.1:51413 MEMBRANE_DOWN_LIMIT=25000000 \
  cargo run --release -p membrane-app -- --dir /tmp/dl /tmp/swarm/*.torrent
```

### Many peers, without a window

`crowd` starts many slow peers on localhost (each its own session, TCP and uTP), and `soak`
runs the engine without a window and prints peers, speeds and memory every 10 s:

```sh
cargo run --release -p membrane-core --example local_swarm -- /tmp/swarm 2 300 51413
cargo run --release -p membrane-core --example crowd -- /tmp/crowd 20000 220 127.0.0.1:51413 \
  /tmp/swarm/0.torrent /tmp/swarm/1.torrent > /tmp/crowd.txt
MEMBRANE_PEERS="127.0.0.1:51413,$(cat /tmp/crowd.txt)" MEMBRANE_DOWN_LIMIT=1000000 \
  cargo run --release -p membrane-core --example soak -- /tmp/dl 10 /tmp/swarm/*.torrent
```

Adding addresses where nothing listens to `MEMBRANE_PEERS` imitates the many unreachable
peers of a real swarm. `MEMBRANE_PEERS_PER_TORRENT` and `MEMBRANE_PEERS_TOTAL` change the
connection limits (100 and 500 by default).

For heap profiles, build with `cargo build --profile profiling` (release with line tables)
and run under `heaptrack`.

Memory measurements: [docs/prototype-ram.md](docs/prototype-ram.md), [docs/ram/m1.md](docs/ram/m1.md).

## Licenses

- librqbit is Apache-2.0. A patched copy lives in `vendor/librqbit`, see [vendor/README.md](vendor/README.md).
- Slint is used under its royalty-free desktop license, which asks the app to credit Slint
  (an "About Slint" entry will go into the settings screen).
- The Manrope font in `crates/membrane-app/ui/fonts` is under the SIL Open Font License (`OFL.txt`).
