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

The app as it is now (M3), running against a local test swarm:

| Overview | Peers, dark |
|---|---|
| ![Overview tab](docs/app/overview.png) | ![Peers tab, dark theme](docs/app/peers-dark.png) |
| ![Trackers tab](docs/app/trackers.png) | ![Files tab](docs/app/files.png) |

## Status

Usable for daily downloading (milestone M2 of [docs/ROADMAP.md](docs/ROADMAP.md)):

- **Add** torrents with the Add torrent button (Ctrl+O), by pasting a magnet link or `.torrent`
  path anywhere in the window (Ctrl+V), or by dropping `.torrent` files onto the window. The dialog
  shows the file tree with checkboxes, the save folder and free space, and "Start right away".
  Magnet links fetch their file list from peers while the dialog is open; "Add" before that
  arrives adds the whole torrent.
- **Pause, resume, remove** one or many torrents (click, Ctrl+click, Shift+click, Ctrl+A) from the
  buttons above the list, the right-click menu or the Delete key. Remove can also delete the files.
- **Filter** with the chips (All, Downloading, Seeding, Paused, Errors), **search** by name, and
  **sort** by any column (click again to flip, a third time for the added order).
- **Kept across restarts**: the list, paused or running state, chosen files and save folders are
  saved, with the finished pieces of each torrent. On start a few pieces per torrent are spot
  checked instead of hashing everything.
- Rows show errors in place: disk full, save folder missing, files missing (a folder that was moved
  or a drive that was unplugged; resume to check and download again).

- **Detail bubble** under the list, for the selected torrent (milestone M3):
  - **Overview**: down/up speed over the last 60 seconds; the pieces island, a 42×7 grid where
    each dot is a stretch of the torrent (have, just finished, missing, or the colour of the peer
    sending it) with a bar under each column for how many peers have that stretch; and the stats
    row (downloaded, uploaded and ratio, time left, availability, save folder, info hash with copy).
  - **Trackers**: status, seeds, peers and next announce per tracker, with errors in words
    (timed out, host not found, the tracker's own reason); peers found by DHT, peer exchange and
    local discovery; **Add tracker** on a running torrent.
  - **Peers**: country flag, address, client, how much the peer has, speeds, uTP or TCP; chips per
    country to show only one. Countries come from a public-domain table bundled with the app.
  - **Files**: tree with checkboxes, progress and priority. Skip stops a file downloading, High
    fetches it first. Search by words, with the matches marked; double-click a file to open it.
- Double-click a torrent (or right-click, **Open folder**) to show it in the file manager.
- **Favourite save folders** in the add dialog: star a folder, then pick it with one click.
- **Dark theme** follows the system (`MEMBRANE_THEME=light` or `dark` overrides it until the
  settings window exists).

Settings and the data cap, desktop integration and packaging come next.

## Build and run

```sh
cargo run --release -p membrane-app -- [--dir DOWNLOAD_DIR] [--state STATE_DIR | --no-state] [MAGNET | URL | FILE.torrent]...
```

Downloads go to `~/Downloads/Membrane` unless `--dir` is given (the add dialog remembers the
last folder picked). The torrent list and progress are kept in `%APPDATA%\Membrane` on Windows
and `~/.local/share/membrane` on Linux; `--state` uses another folder and `--no-state` keeps nothing.

On Linux the file pickers use the desktop portal (`xdg-desktop-portal`, installed with GNOME,
KDE and most desktops). Dropping files onto the window works on Windows and on X11; winit does not
support it on Wayland yet, so there use the button or Ctrl+V.

On Linux the build needs the fontconfig and xkbcommon development packages
(for example `libfontconfig-dev libxkbcommon-dev` on Debian/Ubuntu).

Environment variables for development:

| Variable | Effect |
|---|---|
| `MEMBRANE_RSS_LOG=1` | Print memory (RSS and PSS on Linux, Working Set and Private Bytes on Windows), peers and speeds to stderr every 5 s. |
| `MEMBRANE_PEERS=ip:port,...` | Hand these peers to every torrent, for local swarm testing. |
| `MEMBRANE_DOWN_LIMIT=bytes_per_sec` | Cap the download speed. |
| `MEMBRANE_UP_LIMIT=bytes_per_sec` | Cap the upload speed. |
| `MEMBRANE_THEME=light\|dark` | Force the light or dark theme instead of following the system. |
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

Memory measurements: [docs/prototype-ram.md](docs/prototype-ram.md), [docs/ram/m1.md](docs/ram/m1.md), [docs/ram/m2.md](docs/ram/m2.md).

## Licenses

- librqbit is Apache-2.0. A patched copy lives in `vendor/librqbit`, see [vendor/README.md](vendor/README.md).
- Slint is used under its royalty-free desktop license, which asks the app to credit Slint
  (an "About Slint" entry will go into the settings screen).
- The Figtree font in `crates/membrane-app/ui/fonts` is under the SIL Open Font License (`OFL.txt`).
