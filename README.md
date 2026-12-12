<p align="center">
  <img src="docs/logo.png" width="128" height="128" alt="Membrane logo">
</p>

<h1 align="center">Membrane</h1>

<p align="center">
  A light BitTorrent client for Windows and Linux, written in Rust.<br>
  Desktop first, built to stay under 40 MB of RAM.
</p>

<p align="center">
  <img src="docs/screenshots/overview-light.png" width="49%" alt="Torrent list with the Overview tab, light theme">
  <img src="docs/screenshots/overview-dark.png" width="49%" alt="Torrent list with the Overview tab, dark theme">
</p>

## Features

- **Add torrents** with the button (Ctrl+O), by pasting a magnet link or `.torrent` path anywhere
  (Ctrl+V), or by dropping `.torrent` files on the window. Pick files, the save folder (with
  favourites) and whether to start right away; magnets fetch their file list while the dialog is open.
- **The list:** pause, resume and remove one or many torrents, filter (Downloading, Seeding, Paused,
  Completed, Errors, starred folders), search by name and sort by size, progress, status, speed,
  time left, peers, ratio, date added or name. Errors such as a full disk or a missing folder
  show on the row. Everything is kept across restarts without rechecking every piece.
- **Detail panel** for the selected torrent, with its speed over the last minute, progress,
  peers, ratio and folder on top:
  - **Overview:** live pieces map and the fastest peers.
  - **Trackers:** status, seeds, leeches and next announce, errors in words; add a tracker.
  - **Peers:** country flag, client, progress, speeds, uTP or TCP, encrypted or not.
  - **Files:** tree with checkboxes, progress and priority, search, rename.
- **Statistics:** what was downloaded and uploaded per day and month.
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
  - **Import:** bring torrents over from qBittorrent or Transmission with their folders,
    file names, progress and labels, so finished data is reused instead of downloaded again.
- **Desktop:** tray icon with speeds and Pause all, close to tray, one window that takes over
  magnet links and `.torrent` files opened from elsewhere, and a handler for both.

<p align="center">
  <img src="docs/screenshots/settings-general.png" width="49%" alt="Settings, General">
  <img src="docs/screenshots/settings-import.png" width="49%" alt="Settings, Import from qBittorrent">
</p>

## Status

Pre-release: the app, the packages and Membrane's own engine are built, and v0.1 is close.
What is left is in the [roadmap](docs/ROADMAP.md). Windows and Debian are the targets;
Android may follow, macOS is not planned.

The engine (`crates/membrane-engine`) grew out of [librqbit](https://github.com/ikatson/rqbit)
(Apache-2.0); librqbit's DHT, uTP and UPnP crates are used as they are. The UI
is [Slint](https://slint.dev) with its software renderer (`crates/membrane-app`); the design is
in [docs/design](docs/design/README.md).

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

Environment variables, the local test swarms, the interop tests with other clients and how
memory is checked: [docs/development.md](docs/development.md).

## Licences

Membrane is licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your
option. The packages ship `THIRD-PARTY-LICENSES.txt`, made from `Cargo.lock` with cargo-about.

- librqbit is Apache-2.0. Its code, with Membrane's changes, lives in `crates/membrane-engine/src/bt`
  (notice in `bt/LICENSE`); patched crates are listed in [vendor/README.md](vendor/README.md).
- Slint is used under its royalty-free desktop licence; the app credits it in Settings › About.
- The Funnel Sans and Roboto Mono fonts are under the SIL Open Font License, see
  [crates/membrane-app/ui/fonts](crates/membrane-app/ui/fonts/README.md).
- Country data and flags: see [crates/membrane-app/data](crates/membrane-app/data/README.md).
