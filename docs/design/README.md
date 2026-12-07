> **Replaced (Dec 2026):** the app is moving to the **Quiet native** design.
> Goals, approved mockups, build waves and progress: [quiet-native/README.md](quiet-native/README.md).
> The soft bento notes below describe the UI that is being replaced.

# Membrane UI design

Chosen direction: **soft bento look with Console's functionality**.
Light sage background, rounded "bubbles", pastel accents, dense data inside.

![Overview](mockups/1-overview.png)

| Trackers | Peers | Files |
|---|---|---|
| ![Trackers](mockups/2-trackers.png) | ![Peers](mockups/3-peers.png) | ![Files](mockups/4-files.png) |

`source/` holds the static HTML each mockup was rendered from (open in a browser).
`explorations/` holds the four directions this one was picked from (soft bento, console, quiet native, flow).

## Layout

```
┌──────┬───────────────────────────────────────────────────────────┐
│ rail │ List bubble: filter chips · search · ▶ ❚❚ 🗑 · Add torrent │
│      │   dense table, one row per torrent                         │
│      ├───────────────────────────────────────────────────────────┤
│      │ Detail bubble: [Overview|Trackers|Peers|Files] · selected  │
│      │   tab content for the selected torrent                     │
│      │                               ↓ speed  ↑ speed  free space │
└──────┴───────────────────────────────────────────────────────────┘
```

- **Rail** (64 px): logo, Torrents, Statistics, RSS/automation, Settings at the bottom.
- **No header row** (changed Dec 2026): the list bubble starts at the top. Search, resume/pause/remove and
  the primary "Add torrent" button sit right of the filter chips. Total down/up speed and free disk space
  are plain dim text in the window's bottom right corner, under the detail bubble.
- **List bubble**: chips All / Downloading / Seeding / Paused / Errors with counts; columns
  Name · Size · Progress (bar + %) · Status pill · Down · Up · ETA · Peers (connected / known) · Ratio.
  Selected row: tinted background + 2 px soft outline.
- **Detail bubble** (follows the list selection), segmented tabs:
  - **Overview**: pieces tile and a stats rail side by side, Save to and Info hash below (see
    "Overview tab" below). The speed chart has its own Speed tab after Files.
  - **Trackers**: table URL · status pill · seeds · peers · next announce; cards for DHT, peer exchange,
    local discovery; "Add tracker".
  - **Peers**: country flag chips with counts above the table (click one to show only that country);
    columns flag · address · client · has (bar + %) · down · up · transport (uTP/TCP).
  - **Files**: tree with checkboxes, size, progress bar, priority picker (High / Normal / Skip).
- **Add torrent dialog**: magnet/.torrent field, selected size + free space tiles, save folder picker,
  file tree with checkboxes, "Start right away", "Download in order", Cancel / "Add N files".

## Settings window

Same frame (rail, header), with the Settings rail button active. A section list bubble on the left
(Speed & data, General, RSS & automation, Appearance, About) and bento tiles on the right.

| Speed & data | General |
|---|---|
| ![Speed & data](mockups/5-settings-speed-data.png) | ![General](mockups/6-settings-general.png) |

- **Speed & data** opens first, because speed limits and the data cap matter most day to day.
  - **Monthly data cap** (`sky` tile, full width): on/off, cap value with unit (default 2 TB), used this
    month as a big number, stacked down/up usage bar with an 80 % warning marker, projection for the
    month, daily usage bars for the calendar month, action when the cap is reached
    (Pause all / Slow to 1 MB/s / Only notify), "Count uploads" checkbox. Resets on the 1st.
  - **Download limit** and **Upload limit** tiles: on/off, number + unit, slider, live current speed.
  - **Scheduled limits** (`lilac`): on/off, time range, weekday chips, the alternative down/up limits.
  - **Connections**: peers per torrent (default 100), total connections (500), active downloads (3).
- **General**: Downloads (save folder, separate folder for unfinished files, start right away,
  pre-allocate), Network (listening port with open/closed check, UPnP, DHT/PEX/LSD, encryption shown as
  not available since librqbit has no MSE/PE), Seeding (stop at ratio or after N days, then pause or remove),
  App (open at login, close to tray, finish notification, theme), and an About strip with versions,
  licenses and the "Made with Slint" credit the Slint license asks for.
- Controls: switch (40×24), number field with a unit dropdown, segmented control, slider, checkbox.
  Changes apply right away, no Save button.

## Pieces island

Chosen: **live swarm dots + rarity chart** (in the Overview mockup above).

- Top: a dot grid. Each dot is a fixed range of pieces. Have = soft green, just finished = bright green,
  missing = white, in flight = the colour of the peer sending it (legend shows the peer's flag and client).
- Bottom: a bar per column of dots showing how many peers have that range. Rare ranges are orange and
  the rarest part is called out.
- Columns of dots and bars line up, so one glance shows a rare stretch and whether anyone is sending it.
- Pieces are grouped into a fixed number of cells (42 × 7 here), so drawing cost does not grow with
  torrent size.

The four takes it came from (ribbon, platter, per file, live swarm):

![Pieces island takes](explorations/pieces-island.png)

## Overview tab

Chosen (Dec 2026): **A · pieces + stats rail**, together with the header-less top above.

| Light | Dark |
|---|---|
| ![Overview, light](mockups/7-overview-rail.png) | ![Overview, dark](mockups/dark/7-overview-rail.png) |

- Left: the pieces tile as before (ribbon over a dot grid, one dot per piece while they fit, 4–22 px,
  no peer colours). It only covers the selected files.
- Right, 280 px: big percent in the mono font with a progress bar and "done of total", then lines for
  Time left, Down now, Up now, Peers (connected / known), Availability, Uploaded · ratio.
- Below both: one line with Save to and Info hash (with copy button).
- At 100 % the bottom island will switch to a seeding view (designed later).

The other three takes (bento tiles, pieces by file, console sheet):

![Overview takes](explorations/overview-variants.png)

## Flags

Peers show a country flag instead of a country code. Flags are small bundled images (rounded 21×14,
thin dark outline), not emoji, because Windows does not draw emoji flags.

## Themes

Settings › App › Theme: **Light / Dark / Follow system** (default Follow system). Themes change colours
only; layout, sizes and type are identical.

| Light | Dark |
|---|---|
| ![Light overview](mockups/1-overview.png) | ![Dark overview](mockups/dark/1-overview.png) |
| ![Light settings](mockups/5-settings-speed-data.png) | ![Dark settings](mockups/dark/5-settings-speed-data.png) |

All dark screens are in `mockups/dark/`. Dark uses neutral greys with no green tint: near-black window,
slightly lighter panels, a light grey primary button. Green stays only where it carries meaning
(pieces you have, Seeding, switches and checkboxes).

## Tokens

| Token | Light | Dark | Use |
|---|---|---|---|
| `bg` | `#E9ECE6` | `#0E0E0E` | window background |
| `surface` | `#FBFBF8` | `#181818` | bubbles, dialog |
| `surface-soft` | `#F2F4EF` | `#242424` | chips, inner rows, icon buttons |
| `raised` | `#FFFFFF` | `#2E2E2E` | active segment, fields inside tiles |
| `ink` | `#1D2420` | `#EDEDED` | text, primary button fill |
| `on-ink` | `#FFFFFF` | `#2E2E2E` | text on the primary button / active chip |
| `ink-dim` | `#5A645E` | `#A3A3A3` | secondary text, column headers |
| `line` | `#E2E6DF` | `#2C2C2C` | dividers, chart grid, bar tracks |
| `down` | `#2F62C9` | `#6E9BF5` | download speed, active progress |
| `up` | `#C8641E` | `#F0954F` | upload speed, stalled, rare pieces |
| `accent` | `#2E6B4E` | `#5DBB8A` | completed / seeding, switches, checkboxes |
| `mint` / `sky` / `peach` / `lilac` | `#D6EADB` / `#D9E6F5` / `#F5DCCB` / `#E1DEF3` | all `#202020` | tiles and status pill fills |
| `piece-have` / `piece-new` | `#A9C7B3` / `#3FA36D` | `#3E6B52` / `#7EE0A8` | pieces island dots |
| `piece-missing` | `#FFFFFF` | `#333333` | pieces island dots |
| `rarity-bar` | `#8FB59D` | `#5E5E5E` | pieces island bars (rare ones use `up`) |

Status pill text, light / dark: Downloading `#1F4C9E` / `#9DBDF7`, Seeding `#24583F` / `#8FD6AE`,
Paused `#4D5550` / `#BDBDBD`, Queued `#4A3F92` / `#C3BAF7`, Stalled `#8A4313` / `#F2B48A`.

- **Type**: Figtree (400–800, SIL OFL) for all text. Title 24/800, body 13/500–600,
  column headers 11/700 uppercase +0.04em.
- **Numbers**: live figures (speeds, sizes, time left / done, percentages, peer and seed counts, tab and
  chip counts, the "now 3.5 MB/s" current speed beside the Settings limits) use Atkinson Hyperlegible Mono (SIL OFL) at the same size and weight,
  so they keep their width as they change. Slint cannot switch on Figtree's tabular figures (`tnum`).
  Labels, names, paths and the info hash stay in Figtree. Token: `Tokens.num-font`.
- **Radii**: window 28, bubble 24, inner tile 18, input/button 14, row 11–12, pill 99.
- **Spacing**: 14 px between bubbles, 16–18 px bubble padding, rows ~34 px.

## Notes for Slint (software renderer, < 40 MB RAM target)

- Themes: keep one `Tokens` global with a `dark` flag and pick each colour from it; nothing else changes.

- Everything is flat fills, rounded rectangles, 1–2 px borders and text: cheap for the software renderer.
- No blur or glass. The window drop shadow in the mockups is presentation only.
- Speed chart: one `Path` per series (60 samples) plus one filled area; redraw at 1 Hz.
- Pieces map: draw as a single image/`Path` updated in batches, not one element per piece.
- Peers and files tables use `ListView` so only visible rows exist.
- All names in the mockups are made up.
