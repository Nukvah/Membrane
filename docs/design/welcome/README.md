# Welcome page (first start)

Approved 2026-12-12, redesigned for 0.2.0 on 2026-12-17 (`source/welcome/prototype.html`). A
short, skippable page with a few quick settings, shown once on the first start. It fills the whole
window (no sidebar yet), with glass top and bottom bars. Built in
`crates/membrane-app/src/welcome.rs` and `ui/src/main/WelcomePage.svelte`; the empty list card is in
`TorrentsView.svelte`. The screenshots below are of the 0.1 page.

![Welcome](app/welcome-light.webp)

| Screenshot | What |
|---|---|
| `app/welcome-light.webp` | The page at 1280 × 800, another app's torrents found |
| `app/welcome-dark.webp` | Theme switched to Dark on the page (applies at once) |
| `app/empty.webp` | The list after Start or Skip, with no torrents yet |

## When it shows

When there is no settings file yet (`settings::Store::fresh`): a new install, or after the
uninstaller removed "Settings and torrent list". Updating from an older Membrane never shows it.
`--no-state` never shows it. `MEMBRANE_TEST_WELCOME=1` shows it on any start.

## What is on it

One page, no steps. Every row except the speed limits and the handler switch is the real setting
(`SettingsData` / `UpdateData`) and applies as soon as it is changed, like the Settings pages.

- **Bring your torrents over**: only when qBittorrent or Transmission has torrents Membrane can
  read (`import::detect` + `import::count`, on a thread; qBittorrent's SQLite database doesn't
  count). Not now / Bring them over. Bring them over opens Settings › Import with that app picked
  after Start.
- **Downloads**: Save torrents to (Change… opens the folder picker); Open magnet links and
  .torrent files (a switch; on Start, Membrane is made the app for them if it isn't already; if it
  already is, the switch shows on and can't be changed here).
- **Speed and data**: Limit speed, down and up in MB/s, empty = none (applied when a box loses
  focus); Monthly data cap (switch + amount).
- **App**: Keep downloading when the window is closed (tray), Open at login, Theme, Interface
  size, Check for updates.

## Skip and Start

- **Skip** puts back the settings the page opened with (the line beside the buttons says which),
  saves them and shows the list. The handler and the import are left alone.
- **Start using Membrane** keeps everything, sets the link handler if its switch is on, and opens
  Settings › Import when Bring them over was chosen. A new Interface size only applies when the
  window is made, so then Membrane restarts by itself (`--after-update`, which waits for this one
  to quit) and opens the import there (`--open-import qbittorrent|transmission`).

## Empty list

With no torrents (and no search, remote or note), the list shows a dashed card: how to add one,
Add torrent, Import from another app (Settings › Import), and the save folder under it.
