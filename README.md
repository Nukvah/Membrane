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

- Add torrents from the button, a pasted magnet link or `.torrent` path, or by dropping files
  on the window; pick files and the save folder before it starts.
- Filter, search and sort the list; a detail panel with a live pieces map, trackers, peers
  and a file tree with priorities.
- A monthly data cap, speed limits and schedules, a download queue and seeding goals.
- A web interface for your phone, or link two Membranes to control one from the other.
- Import torrents from qBittorrent or Transmission without downloading finished data again.
- Tray icon, light and dark themes, and updates offered in the app.

The full list is on the [wiki](https://github.com/Nukvah/membrane/wiki/Features).

## Install

Get the newest package from the [releases page](https://github.com/Nukvah/membrane/releases/latest):

- **Windows 10 and 11:** run `Membrane-X.Y.Z-setup-x64.exe` (no administrator rights needed).
- **Debian 12 or later:** `sudo apt install ./membrane_X.Y.Z-1_amd64.deb`

More in [Install](https://github.com/Nukvah/membrane/wiki/Install).

## Documentation

The [wiki](https://github.com/Nukvah/membrane/wiki) has how to [build and run](https://github.com/Nukvah/membrane/wiki/Build-and-run) Membrane, the
[development guide](https://github.com/Nukvah/membrane/wiki/Development), the [roadmap](https://github.com/Nukvah/membrane/wiki/Roadmap) and the
[engine benchmark](https://github.com/Nukvah/membrane/wiki/Engine-race). Its pages come from the [`wiki/`](wiki) folder here.
The design is in [docs/design](docs/design/README.md).

Membrane's engine (`crates/membrane-engine`) grew out of [librqbit](https://github.com/ikatson/rqbit)
(Apache-2.0); librqbit's DHT, uTP and UPnP crates are used as they are. The window is
[Tauri](https://tauri.app) with a [Svelte](https://svelte.dev) frontend (`crates/membrane-app`,
frontend in `crates/membrane-app/ui`); the move from Slint is under way for 0.2.0.

## Licences

Membrane is licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your
option. The packages ship `THIRD-PARTY-LICENSES.txt`, made from `Cargo.lock` with cargo-about.

- librqbit is Apache-2.0. Engine files derived from it say so in their first lines (notice in
  `crates/membrane-engine/LICENSE-librqbit`).
- Tauri and Svelte are MIT (Tauri also Apache-2.0).
- The Funnel Sans and Roboto Mono fonts are under the SIL Open Font License, see
  [crates/membrane-app/ui/public/fonts](crates/membrane-app/ui/public/fonts/README.md).
- Country data and flags: see [crates/membrane-app/data](crates/membrane-app/data/README.md).
