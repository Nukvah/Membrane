<p align="center">
  <img src="docs/logo.png" width="128" height="128" alt="Membrane logo">
</p>

<h1 align="center">Membrane</h1>

<p align="center">
  BitTorrent client for Windows and Linux<br>
</p>

<div align="center">

[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/membrane/)

</div>

<p align="center">
  <a href="https://github.com/Nukvah/membrane/releases/latest"><img src="docs/buttons/download.svg" alt="Download" height="44"></a>
  <a href="https://nukvah.github.io/Membrane/demo/"><img src="docs/buttons/demo.svg" alt="Try it in your browser" height="44"></a>
  <a href="https://nukvah.github.io/Membrane/"><img src="docs/buttons/website.svg" alt="Visit website" height="44"></a>
</p>

<p align="center">
  <a href="https://nukvah.github.io/Membrane/demo/">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/demo-dark.webp">
      <img src="docs/screenshots/demo-light.webp" width="840" alt="Membrane's window with torrents downloading and seeding. Click to try the demo.">
    </picture>
  </a>
</p>

<p align="center">
  The demo is the app's real window with made-up torrents. Nothing is downloaded or installed.
</p>

## Licences

Membrane is licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your
option. [NOTICE](NOTICE) credits the work by others that Membrane includes. The packages ship it
with `THIRD-PARTY-LICENSES.txt`, the full licence texts, made from `Cargo.lock` with cargo-about.

- Tauri and Svelte are MIT (Tauri also Apache-2.0).
- The Funnel Sans and Roboto Mono fonts are under the SIL Open Font License, see
  [crates/membrane-app/ui/public/fonts](crates/membrane-app/ui/public/fonts/README.md).
- The landing page's Jost font is under the SIL Open Font License, see
  [landing/jost-license.txt](landing/jost-license.txt).
- Country data and flags: see [crates/membrane-app/data](crates/membrane-app/data/README.md).
