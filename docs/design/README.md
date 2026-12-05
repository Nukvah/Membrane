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
  - **Overview**: speed chart (last 60 s, down + up) and the pieces island side by side; below, a row of
    Downloaded, Uploaded/ratio, Time left, Availability, Save to, Info hash.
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

## Flags

Peers show a country flag instead of a country code. Flags are small bundled images (rounded 21×14,
thin dark outline), not emoji, because Windows does not draw emoji flags.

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
