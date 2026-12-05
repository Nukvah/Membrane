# Membrane

A cross-platform BitTorrent client in Rust. Desktop first, with a goal of staying under 40 MB of RAM.

- **Engine:** [librqbit](https://github.com/ikatson/rqbit) (Apache-2.0), wrapped by `crates/membrane-core`.
- **UI:** [Slint](https://slint.dev) with the software renderer, in `crates/membrane-app`.
- **Design:** soft bento look with Console density, see [docs/design](docs/design/README.md).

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
| `MEMBRANE_RSS_LOG=1` | Print resident memory to stderr every 5 s (Linux). |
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

Memory measurements: [docs/prototype-ram.md](docs/prototype-ram.md).

## Licenses

- librqbit is Apache-2.0.
- Slint is used under its royalty-free desktop license, which asks the app to credit Slint
  (an "About Slint" entry will go into the settings screen).
- The Manrope font in `crates/membrane-app/ui/fonts` is under the SIL Open Font License (`OFL.txt`).
