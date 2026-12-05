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
│ rail │ Header: title · ↓ speed · ↑ speed · free space · search · Add │
│      ├───────────────────────────────────────────────────────────┤
│      │ List bubble: filter chips · resume/pause/remove           │
│      │   dense table, one row per torrent                         │
│      ├───────────────────────────────────────────────────────────┤
│      │ Detail bubble: [Overview|Trackers|Peers|Files] · selected  │
│      │   tab content for the selected torrent                     │
└──────┴───────────────────────────────────────────────────────────┘
```

- **Rail** (64 px): logo, Torrents, Statistics, RSS/automation, Settings at the bottom.
- **Header**: page title, global down/up speed pills, free disk space, search, primary "Add torrent" button.
- **List bubble**: chips All / Downloading / Seeding / Paused / Errors with counts; columns
  Name · Size · Progress (bar + %) · Status pill · Down · Up · ETA · Peers (connected / known) · Ratio.
  Selected row: tinted background + 2 px soft outline.
- **Detail bubble** (follows the list selection), segmented tabs:
  - **Overview**: speed chart (last 60 s, down + up) and pieces map side by side; below, a row of
    Downloaded, Uploaded/ratio, Time left, Availability, Save to, Info hash.
  - **Trackers**: table URL · status pill · seeds · peers · next announce; cards for DHT, peer exchange,
    local discovery; "Add tracker".
  - **Peers**: country badge · address · client · has (bar + %) · down · up · transport (uTP/TCP).
  - **Files**: tree with checkboxes, size, progress bar, priority picker (High / Normal / Skip).
- **Add torrent dialog**: magnet/.torrent field, selected size + free space tiles, save folder picker,
  file tree with checkboxes, "Start right away", "Download in order", Cancel / "Add N files".

## Tokens

| Token | Value | Use |
|---|---|---|
| `bg` | `#E9ECE6` | window background |
| `surface` | `#FBFBF8` | bubbles, dialog |
| `surface-soft` | `#F2F4EF` | chips, inner rows, icon buttons |
| `ink` | `#1D2420` | text, primary button |
| `ink-dim` | `#5A645E` | secondary text, column headers |
| `line` | `#E2E6DF` | dividers, chart grid |
| `down` | `#2F62C9` | download speed, active progress |
| `up` | `#C8641E` | upload speed, stalled |
| `accent` | `#2E6B4E` | completed / seeding, checkboxes |
| `mint` / `sky` / `peach` / `lilac` | `#D6EADB` / `#D9E6F5` / `#F5DCCB` / `#E1DEF3` | pastel tiles and status pills |

Status pills: Downloading `sky`/`#1F4C9E`, Seeding `mint`/`#24583F`, Paused `#ECECE6`/`#4D5550`,
Queued `lilac`/`#4A3F92`, Stalled `peach`/`#8A4313`.

- **Type**: Manrope (400–800), tabular numbers for all figures. Title 24/800, body 13/500–600,
  column headers 11/700 uppercase +0.04em.
- **Radii**: window 28, bubble 24, inner tile 18, input/button 14, row 11–12, pill 99.
- **Spacing**: 14 px between bubbles, 16–18 px bubble padding, rows ~34 px.

## Notes for Slint (software renderer, < 40 MB RAM target)

- Everything is flat fills, rounded rectangles, 1–2 px borders and text: cheap for the software renderer.
- No blur or glass. The window drop shadow in the mockups is presentation only.
- Speed chart: one `Path` per series (60 samples) plus one filled area; redraw at 1 Hz.
- Pieces map: draw as a single image/`Path` updated in batches, not one element per piece.
- Peers and files tables use `ListView` so only visible rows exist.
- All names in the mockups are made up.
