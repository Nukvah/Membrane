<p align="center">
  <img src="docs/logo.png" width="128" height="128" alt="Membrane logo">
</p>

<h1 align="center">Membrane</h1>

<p align="center">
  A light BitTorrent client for Windows and Linux, written in Rust.<br>
  Desktop first, built to stay under 40 MB of RAM.
</p>

<p align="center">
  <img src="docs/app/readme/overview-light.png" width="49%" alt="Torrent list with the Overview tab, light theme">
  <img src="docs/app/readme/overview-dark.png" width="49%" alt="Torrent list with the Overview tab, dark theme">
</p>

## Features

- **Add torrents** with the button (Ctrl+O), by pasting a magnet link or `.torrent` path anywhere
  (Ctrl+V), or by dropping `.torrent` files on the window. Pick files, the save folder (with
  favourites) and whether to start right away; magnets fetch their file list while the dialog is open.
- **The list:** pause, resume and remove one or many torrents, filter (Downloading, Seeding, Paused,
  Errors), search by name and sort by any column. Errors such as a full disk or a missing folder
  show on the row. Everything is kept across restarts without rechecking every piece.
- **Detail panel** for the selected torrent:
  - **Overview:** live pieces map, percent done, time left, speeds, peers, availability and ratio.
  - **Trackers:** status, seeds, peers and next announce, errors in words; add a tracker.
  - **Peers:** country flag, client, progress, speeds, uTP or TCP.
  - **Files:** tree with checkboxes, progress and priority, search, rename.
  - **Speed:** down and up over the last minutes, with the limits drawn in.
- **Right-click menus** for torrents and files, per-torrent options, sequential download,
  **create a torrent** and **export the .torrent**.
- **Settings**, applied right away:
  - **Speed & data:** a monthly data cap with usage per day and an action at the cap,
    speed limits, scheduled limits, connection limits and a download queue.
  - **General:** save folders, listening port, UPnP, DHT / peer exchange / local discovery,
    connection encryption (off, allowed, required), seeding goals, open at login, notifications, theme (light, dark, follow the system).
  - **Remote:** a web interface: a page any browser on your network (a phone, another
    computer) can open with a password, to see the list, add, pause, resume and remove.
    Or Linked: pair two Membranes with a one-time code, then pick the other computer in the
    sidebar to see its list here and add, pause, resume and remove there, over an encrypted
    connection.
- **Desktop:** tray icon with speeds and Pause all, close to tray, one window that takes over
  magnet links and `.torrent` files opened from elsewhere, and a handler for both.

<p align="center">
  <img src="docs/app/readme/settings-general.png" width="70%" alt="Settings, General">
</p>

## Status

Pre-release. Milestones M0 to M5 of the [roadmap](docs/ROADMAP.md) are built; packaging for the
first release (M6) is in progress. Windows and Debian are the targets; Android may follow, macOS is not planned.

Built on [librqbit](https://github.com/ikatson/rqbit) (Apache-2.0), whose code is becoming
Membrane's own engine in `crates/membrane-engine`, and [Slint](https://slint.dev) with its software renderer (`crates/membrane-app`).
The design for every screen, light and dark, is in [docs/design](docs/design/README.md).

## Install

Packages are on the [releases page](https://github.com/Nukvah/membrane/releases) once
v0.1 is out (until then, from the **Packages** workflow under Actions).

- **Windows 10 and 11:** run `Membrane-0.1.0-setup-x64.exe`. It installs for your user only,
  without administrator rights, and can make Membrane open magnet links and `.torrent` files.
  The installer is not signed yet, so SmartScreen may warn: **More info › Run anyway**.
  Uninstall from Settings › Apps; your downloads are kept, and your settings too unless you tick
  the box to remove them.
- **Debian 12 or later:** `sudo apt install ./membrane_0.1.0-1_amd64.deb`. Membrane appears in
  the app menu and is offered for magnet links and `.torrent` files.
  Remove with `sudo apt remove membrane` (settings in your home folder are kept).

How the packages are built: [packaging/README.md](packaging/README.md).

## Build and run

```sh
cargo run --release -p membrane-app -- [--dir DOWNLOAD_DIR] [--state STATE_DIR | --no-state] [MAGNET | URL | FILE.torrent]...
```

On Linux the build needs the fontconfig and xkbcommon development packages
(`libfontconfig-dev libxkbcommon-dev` on Debian). On Windows it needs the MSVC toolchain.

| | Windows | Linux |
|---|---|---|
| Downloads (or the folder in Settings, or `--dir`) | `Downloads\Membrane` | `~/Downloads/Membrane` |
| Settings | `%APPDATA%\Membrane\settings.toml` | `~/.config/membrane/settings.toml` |
| Torrent list and progress | `%APPDATA%\Membrane` | `~/.local/share/membrane` |

`--state` keeps everything in another folder; `--no-state` keeps nothing. `--quit` asks the
running Membrane to quit and waits until it has.

On Windows a release build has no console window. Started from a terminal it still writes its
log there (after the prompt returns); `2> log.txt` sends it to a file.

On Linux the file pickers use the desktop portal (`xdg-desktop-portal`, installed with GNOME, KDE
and most desktops). Dropping `.torrent` files on the window works on Windows, X11 and
Wayland; under Wayland a magnet link dragged from a browser can be dropped too.

## Development

Environment variables:

| Variable | Effect |
|---|---|
| `MEMBRANE_RSS_LOG=1` | Print memory (RSS and PSS on Linux, Working Set and Private Bytes on Windows), peers and speeds to stderr every 5 s. |
| `MEMBRANE_PEERS=ip:port,...` | Hand these peers to every torrent, for local swarm testing. |
| `MEMBRANE_DOWN_LIMIT=bytes_per_sec` | Cap the download speed (wins over Settings). |
| `MEMBRANE_UP_LIMIT=bytes_per_sec` | Cap the upload speed (wins over Settings). |
| `MEMBRANE_THEME=light\|dark` | Force the light or dark theme instead of the theme setting. |
| `MEMBRANE_TEST_LOCAL_IS_PUBLIC=1` | Count peers on local addresses as "from the internet" for the port check (local swarm tests). |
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

## Licences

Membrane is licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your
option. The packages ship `THIRD-PARTY-LICENSES.txt`, made from `Cargo.lock` with cargo-about.

- librqbit is Apache-2.0. Its code, with Membrane's changes, now lives in `crates/membrane-engine/src/bt` (notice in `bt/LICENSE`), see [vendor/README.md](vendor/README.md).
- Slint is used under its royalty-free desktop licence; the app credits it in Settings › About.
- The Funnel Sans and Roboto Mono fonts are under the SIL Open Font License, see
  [crates/membrane-app/ui/fonts](crates/membrane-app/ui/fonts/README.md).
- Country data and flags: see [crates/membrane-app/data](crates/membrane-app/data/README.md).
