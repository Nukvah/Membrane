<p align="center">
  <img src="docs/logo.png" width="128" height="128" alt="Membrane logo">
</p>

<h1 align="center">Membrane</h1>

<p align="center">
  A light BitTorrent client for Windows and Linux, written in Rust.<br>
</p>

<p align="center">
  <img src="docs/screenshots/overview-light.png" width="49%" alt="Torrent list with the Overview tab, light theme">
  <img src="docs/screenshots/overview-dark.png" width="49%" alt="Torrent list with the Overview tab, dark theme">
</p>

## Licences

Membrane is licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your
option. The packages ship `THIRD-PARTY-LICENSES.txt`, made from `Cargo.lock` with cargo-about.

- librqbit is Apache-2.0. Engine files derived from it say so in their first lines (notice in
  `crates/membrane-engine/LICENSE-librqbit`); patched crates are listed in [vendor/README.md](vendor/README.md).
- Slint is used under its royalty-free desktop licence; the app credits it in Settings › About.
- The Funnel Sans and Roboto Mono fonts are under the SIL Open Font License, see
  [crates/membrane-app/ui/fonts](crates/membrane-app/ui/fonts/README.md).
- Country data and flags: see [crates/membrane-app/data](crates/membrane-app/data/README.md).
