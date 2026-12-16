## Environment variables

| Variable | Effect |
|---|---|
| `MEMBRANE_RSS_LOG=1` | Print memory (RSS and PSS on Linux, Working Set and Private Bytes on Windows), peers and speeds to stderr every 5 s. |
| `MEMBRANE_PEERS=ip:port,...` | Hand these peers to every torrent, for local swarm testing. |
| `MEMBRANE_PEERS_PER_TORRENT`, `MEMBRANE_PEERS_TOTAL` | Connection limits for `soak` (100 and 500 by default). |
| `MEMBRANE_DOWN_LIMIT=bytes_per_sec` | Cap the download speed (wins over Settings). |
| `MEMBRANE_UP_LIMIT=bytes_per_sec` | Cap the upload speed (wins over Settings). |
| `MEMBRANE_THEME=light\|dark` | Force the light or dark theme instead of the theme setting. |
| `MEMBRANE_PUBLIC=1` | `interop_peer` only: turn on DHT, peer exchange and local discovery, to download a public torrent. |
| `MEMBRANE_PEX=1` | `interop_peer` only: turn on peer exchange (and with it hole punching) alone, for `tools/interop/holepunch.py`. |
| `MEMBRANE_TEST_LOCAL_IS_PUBLIC=1` | Count peers on local addresses as "from the internet" for the port check. |
| `SLINT_SCALE_FACTOR=1.5` | Interface scale while Settings › Interface size is Auto. |
| `RUST_LOG=...` | Log filter (defaults to warnings, plus Membrane's own info lines such as the start timings). |
| `MEMBRANE_TEST_NOTIFY=1` | Send a test notification at start. |

## Local swarm

`local_swarm` seeds made-up torrents on localhost, so the app can be tried and measured without
internet peers:

```sh
cargo run --release -p membrane-core --example local_swarm -- /tmp/swarm 10 1000 51413
MEMBRANE_RSS_LOG=1 MEMBRANE_PEERS=127.0.0.1:51413 MEMBRANE_DOWN_LIMIT=25000000 \
  cargo run --release -p membrane-app -- --dir /tmp/dl /tmp/swarm/*.torrent
```

Two `local_swarm` seeders running at once need different `LOCAL_SWARM_NAMES`, or their
torrents share files.

## Many peers, without a window

`crowd` starts many slow peers on localhost (each its own session, TCP and uTP), and `soak`
runs the engine without a window and prints peers, speeds and memory every 10 s:

```sh
cargo run --release -p membrane-core --example local_swarm -- /tmp/swarm 2 300 51413
cargo run --release -p membrane-core --example crowd -- /tmp/crowd 20000 220 127.0.0.1:51413 \
  /tmp/swarm/0.torrent /tmp/swarm/1.torrent > /tmp/crowd.txt
MEMBRANE_PEERS="127.0.0.1:51413,$(cat /tmp/crowd.txt)" MEMBRANE_DOWN_LIMIT=1000000 \
  cargo run --release -p membrane-core --example soak -- /tmp/dl 10 /tmp/swarm/*.torrent
```

Adding addresses where nothing listens to `MEMBRANE_PEERS` imitates the many unreachable peers
of a real swarm.

## Other clients and the engine baseline

- `tools/interop/interop.py`: qBittorrent and Transmission in Docker against Membrane's engine,
  every transfer checked byte for byte (`--encryption off|allowed|required`). About a minute.
- `tools/swarmbench`: a made-up swarm on localhost (slow peers, rare pieces, peers leaving,
  one line cap for all) that races Membrane against libtorrent, anacrolix, rtorrent and aria2
  on finish time, rare pieces, upload (tit for tat), start-up from a magnet, bad peers, many
  torrents and seeding a new torrent; `realswarm.py` races them on a public torrent. Results and
  how to run them: [Engine race](Engine-race.md).
- `tools/interop/baseline.py`: speed, the 600 KiB/s cap and memory under load (220 slow peers
  plus 1,800 dead addresses). Engine changes compare it against `main`, run from a second clone
  with its own `CARGO_TARGET_DIR`, alternating runs.

## Memory

| Scenario | Budget |
|---|---|
| Idle, no torrents, default window | under 30 MB |
| Light use: up to 10 torrents, seeding or slow, under 50 live peers | under 40 MB |
| Load: 2 torrents, about 200 live peers, 2 MB/s down | about 65 MB (half of qBittorrent on the same torrents) |

Private Bytes on Windows, PSS on Linux. A full check:

1. **Idle**: no torrents, wait 2 minutes.
2. **Local swarm**: `local_swarm` with 10 made-up torrents at 25 MB/s for 10 minutes.
3. **Real swarm**: 2 public Linux ISO torrents, 2 MB/s down, 30 minutes, under 1.5 GB. Memory
   must stop growing: under 1 MB of change over the last 10 minutes.

The software renderer's pixel buffer is window width × height × 4 bytes, so note the window
size with every number. For heap profiles, build with `cargo build --profile profiling`
(release with line tables) and run under `heaptrack`.

## Testing in a Linux container

- `Xvfb :9 -screen 0 1920x1080x24` with `openbox`; drive with `xdotool`, screenshot with
  ImageMagick `import -window root`. Use a 3840×2160 screen for 300 %.
- Containers without IPv6 need an `LD_PRELOAD` shim that maps IPv6 sockets to IPv4, otherwise
  the engine fails with "error starting listeners".
- Windows cross-check: `rustup target add x86_64-pc-windows-gnu` and `gcc-mingw-w64`, then
  `cargo build --release -p membrane-app --target x86_64-pc-windows-gnu`.
- Don't run `cargo fmt` over the whole repository: the code is formatted wider than the
  default, so it rewrites unrelated files.
