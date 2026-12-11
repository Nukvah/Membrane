# Quiet native: redesign plan and handoff

Membrane is moving from the soft bento look (see `../README.md`) to **Quiet native**: a calm,
dense, light UI that looks at home on Windows 11 and GNOME. This file is the single place
to pick the work up from: the goals, every design decision the owner approved, the build
waves and where each one stands.

**Working rule:** the owner approves every design before it is built. If something isn't
drawn in `mockups/`, draw it first (see `source/`) and get it approved.

## Goals

1. Look like the mockups below, in light and dark.
2. Our own window frame: no system title bar. Our own minimize, maximize and close.
3. Sort the torrent list with **one sort button**: Size, Progress, Status, Down, Up,
   ETA · Done, Peers, Ratio (plus Added order and Name).
4. Dense UI whose **geometry scales the same** at 1080p, 1440p and on a 4K TV at 300 %
   (4K at 300 % is 1280×720 logical: the smallest layout we design for).
5. Keep RAM in budget: under 40 MB idle or light use (wave 1 measured 27 MB PSS idle).

## Approved design

![Main window](mockups/main-overview.webp)

| Screen | Mockups |
|---|---|
| Main window | `main-overview`, `main-1280x720`, `main-sort-ratio` |
| Add torrent | `add-torrent`, `add-torrent-1280x720`, `add-torrent-handoff` |
| Trackers tab | `trackers`, `trackers-sort`, `trackers-1280x720` |
| Peers tab | `peers`, `peers-1280x720` |
| Files tab | `files`, `files-1280x720` |
| Create torrent | `create-torrent`, `create-torrent-empty` (+ `dark-`) |
| Settings | `settings-speed` (+`-full`, `-1280x720`), `settings-general` (+`-full`), `settings-about` |
| Statistics | `statistics`, `statistics-scrolled`, `statistics-new`, `statistics-1280x720` (+ `dark-`) |

Mockups are `.webp` at 1x in `mockups/`. `source/` has the Python generators (HTML)
and `render.sh` (headless Chrome, 2x).

### Dark (wave 5, approved)

![Main window, dark](mockups/dark-main-overview.webp)

`dark-main-overview`, `dark-main-1280x720`, `dark-add-torrent`, `dark-trackers`, `dark-peers`,
`dark-files`, `dark-settings-speed`, `dark-settings-general`, `dark-settings-about`.

The layout is the light one; only colours change. `source/gen_dark.py` recolours the light
pages, and its `DARK` table is the light-to-dark colour list the theme will use:

| Role | Light | Dark |
|---|---|---|
| Window / list | `#FFFFFF` | `#111113` |
| Sidebar | `#F4F4F5` | `#0B0B0C` |
| Inspector | `#FCFCFD` | `#141416` |
| Cards, dialogs, menus, chosen tab | `#FFFFFF` | `#1A1A1D` |
| Fields, search, segmented | `#F1F1F3` | `#1E1E21` |
| Lines | `#E7E7EA` / `#F0F0F2` | `#232326` / `#1B1B1E` |
| Text / dim / faint | `#18181B` / `#5F6168` / `#7C7E86` | `#ECECEF` / `#A3A3AC` / `#8C8C95` |
| Accent (blue) | `#2459D6` | `#5B8CF0` |
| Selected row / icon tile | `#EAF0FD` / `#DCE6FB` | `#16203A` / `#1E2C4C` |
| Upload, seeding, done (green) | `#16A34A` | `#4CC27E` |
| Warn: stalled, high priority, stars (orange) | `#C2570C` | `#F08A4B` |
| Queued (purple) | `#6D28D9` | `#A78BFA` |
| Sidebar mark | `tray-black` | `tray-white` |

### Look
- Palette (light): background #F4F4F5 (sidebar), surface #FFFFFF, line #E7E7EA,
  ink #18181B, dim #5F6168, accent / download #2459D6, upload #C2570C, green #15803D,
  purple #6D28D9, selected row #EAF0FD. Tokens live in `crates/membrane-app/ui/theme.slint`.
- Font: **Funnel Sans**, weight 300 by default. Its default digits are tabular, so live
  numbers use it too (no mono for numbers). **Roboto Mono** only where mono is needed
  (today: the info hash); it is a placeholder.
- No glass / Mica, no Tauri: stay on Slint.

### Layout
- **Sidebar** 208 px: status filters with counts (All, Downloading, Seeding, Paused,
  Completed), then starred save folders as filters (section hidden when none is starred),
  totals at the bottom (Download, Upload, Free space, This month) and Settings.
- **List**: two-line rows, 58 px. Line 1: file-type icon, name, size. Line 2: progress bar,
  then "63 % · 8.4 MB/s · 3 min left" style text. No column headers.
  Rows show **no peers or ratio**, except while sorting by Peers or Ratio: then that value
  shows in the row's right slot (`main-sort-ratio`).
- **Toolbar** over the list: "All torrents" title, resume / pause / remove, the sort button,
  search, blue Add.
- **Inspector** on the right, 400 px: name and size/added line, a speed card (last 60 s,
  down and up), key/values (Progress, Peers, Ratio, Save to), then tabs
  **Overview, Trackers, Peers, Files**. The Speed tab is **removed**. Window buttons sit
  at the inspector's top right.
  Its left hairline can be dragged (it turns accent on hover and while dragging): at least
  400 px, at most what leaves the list's toolbar its title, buttons and full search with
  the gap between them at its least. The width is saved (`app.inspector_width`).
- **Short names** in the Files tab: two separate toggles. The panel's is saved
  (`app.short_file_names`); the wide view's starts off each time it opens and is never
  saved. The folder no longer gets an "Every name here starts with …" box.
- **File-type icons** from the system: Windows `SHGetFileInfoW` by extension (cached per
  extension), Debian freedesktop MIME + icon theme. Single-file torrents show the file's
  icon, multi-file a folder. List icons in wave 2, file-tree icons in wave 4.

### Inspector tabs
- **Overview**: pieces grid, fastest peers.
- **Trackers**: rows read "seeds · leeches · peers". Small sort button: Status, Peers,
  Seeds, Leeches, Next announce, plus Ascending / Descending. Note: the core maps
  `Tracker.peers = r.leechers` today; the tracker report also has the peers returned, wire both.
- **Peers**: small sort button (Down, Up, Progress, Client, Country), one line of country
  chips with a "+N more" chip, 36 px rows (flag, client + ip · transport, has-bar with
  "Seed" at 100 %, down, up). Under each speed a small grey total downloaded / uploaded
  with that peer (librqbit `PeerCounters` fetched / uploaded bytes).
- **Files**: small sort button (Name, Size, Progress, Priority), search, two-line tree rows
  (name over "size · %"), mini bar, priority. Hovering a cut-off name slides it left to
  show the end / extension, and back on leave (clip + animate the Text's x).

### Dialogs and Settings
- **Add torrent** (600 px modal): the "Magnet link or .torrent file" row shows **only**
  when opened from the in-app Add button. It is hidden when Windows or a browser hands a
  torrent or magnet over (`add-torrent-handoff`). Save to + starred folder chips, disk bar
  (selected / free), file tree with search, options.
- The other dialogs (Remove, Torrent options, Create torrent, Rename) follow the Add
  torrent style; no separate mockups.
- **Settings** replaces the main area. The sidebar becomes "‹ Back to torrents" plus
  Speed & data, General, About. Content: a centred 720 px column of white groups, rows
  with label + hint on the left and the control on the right, blue switches.
  - General › App gets **Interface size**: Auto, 100, 150, 200, 300 % (applies on restart).
  - About: version and licence (MIT OR Apache-2.0); Built with librqbit, Slint (official
    "Made with Slint" badge), Funnel Sans; View licences; Your files with Open folder.

## Build waves

| Wave | Scope | State |
|---|---|---|
| 1 | Shell: frameless window, own title bar and resize edges, scale detection + Interface size, palette, fonts | **Built** (PR 20) |
| 2a | Sort button on the current list (menu with keys + Ascending / Descending) | **Built** (PR 21) |
| 2b | Sidebar (status filters, starred folders, totals, Settings); icon strokes and sort arrow matched to the mockups | **Built** (PR 24) |
| 2c | Two-line 58 px list rows, no column headers, Peers / Ratio slot while sorting by them; placeholder icon slot | **Built** (PR 22) |
| 2d | New toolbar ("All torrents" title, resume / pause / remove, sort, search, blue Add), doubling as the title bar; Space starts / pauses the selection | **Built** (PR 23) |
| 2e | List file-type icons from the system | **Built** (PR 24) |
| 3 | Inspector: speed card, key/values, 4 tabs with their sort buttons, leeches/peers split, per-peer totals, hover-slide names; drop the Speed tab | **Built** (PR 25) |
| 4a | Add torrent and other dialogs, file-tree icons | **Built** |
| 4b | Settings pages (Back / sections / About), Interface size | **Built** |
| 5 | Dark theme, polish | **Built** |

### What wave 1 and 2a changed (code map)
- `ui/chrome.slint`, `src/chrome.rs`: `TitleBar` (36 px, drag after a 3 px move so
  double-click still maximizes), `ResizeEdges` (5 px edges, 12 px corners, hidden while
  maximized). winit `drag_window` / `drag_resize_window`. After the system takes over a
  move or resize it keeps the mouse release, so `chrome.rs` hands the UI a synthetic
  `PointerReleased`; without it every later click goes to the old edge. A window bigger
  than its screen is maximized at its first resize event (`fit_to_screen`). Windows:
  undecorated shadow + DWM rounded corners.
- `src/scale.rs`: sets `SLINT_SCALE_FACTOR` before the backend starts. Interface size
  setting wins; Auto on X11 takes the larger of `GDK_SCALE` / GNOME or Cinnamon
  `scaling-factor` and `Xft.dpi / 96`. Wayland and Windows keep the system scale.
- `ui/sort.slint`: `SortButton`. `ListState::pick_sort` / `set_sort_desc` in `src/list.rs`.
- `ui/theme.slint`: light palette replaced, dark untouched. Fonts in `ui/fonts/`
  (Funnel Sans static TTFs, Roboto Mono subset, OFL texts).
- Minimum window 960×640 (1180×640 since wave 3); default 1240×800.

### What wave 2c changed (code map)
- `ui/app.slint` `Row`: 58 px, icon slot (32 px, `Icons.file` tinted; real icons in 2e),
  name + size, 4 px bar, then percentage + `item.line`. The right slot shows
  `item.peers` / `"ratio " + item.ratio` only while `sort-column` is 7 / 8.
  Column headers, `HeaderCell`, `Pill`, `Num`, `Cols` and the `sort-by` callback are gone
  (and `ListState::click_column`).
- Colours: `TorrentItem.tone` (main.rs `row_tone`) indexes `Tone.colors`: downloading blue,
  done green (seeding, or paused at 100 % = "Completed"), paused grey, queued / checking
  purple, stalled orange, error red. `row_line` builds the second line; an error text wins.
- New tokens in `theme.slint`: `green`, `purple`, `row-paused`, `ink-faint`, `track`,
  `row-icon`, `row-icon-selected` (dark values are stand-ins until wave 5).
- Search field in the old toolbar now shrinks (120 to 230 px) so the toolbar fits at
  1240 px since 2a's sort button; 2d replaces that toolbar.
- Screens: `docs/app/quiet-native-rows/`.

### What wave 2d changed (code map)
- `ui/toolbar.slint`: `Toolbar`, 52 px like the mockup (`.bar` in `source/gen2.py`), white
  with a hairline under it. Title (the current filter's name until the 2b sidebar; empty
  in Settings, which keeps its own header until wave 4), plain 32 px icon buttons
  (`ToolButton`), the sort button (now 32 px, radius 8, `field` grey), search (210 px,
  shrinks to 120), blue Add. It is the window's title bar: empty parts move the window,
  double-click maximizes, caption buttons (46 × 36) at its top right. When the inspector
  arrives in wave 3 the caption buttons move to the inspector's top right.
- `ui/chrome.slint`: `TitleBar` is gone; `DragArea` and `CaptionButtons` are exported
  for the toolbar. While a dialog is open, `app.slint` draws a `DragArea` and the
  caption buttons over the bar's strip again, so the window still moves and closes.
- The old toolbar row in the list bubble now only holds the filter chips; 2b moves them
  to the sidebar.
- Space (no modifiers, list view) pauses the selection if any of it runs, else resumes it.
  It goes through the list's `FocusScope`, so a focused text field (search) keeps its
  spaces.
- New tokens: `accent-hover`, `accent-pressed`, `on-accent`.
- Screens: `docs/app/quiet-native-toolbar/`.

### What wave 2b and 2e changed (code map)
- **Icon strokes** (`theme.slint` `Icon`): Slint's `stroke-width` is in logical pixels, not
  in the 24-unit viewBox, so 1.8 px on a 16 px icon drew 1.5× heavier than the mockups'
  SVGs. `Icon` now has `weight` (SVG units, default 1.8) and draws
  `size * weight / 24` with round caps and joins, like `ic()` in `source/gen.py`. Set
  `weight`, never `stroke-width`, on an `Icon`. The sort button's direction arrow is the
  mockup's long arrow (`arrow-up-long` / `arrow-down-long`), not the chevron.
- `ui/sidebar.slint`: `Sidebar` (208 px, `Tokens.side`, hairline on the right). Brand strip
  52 px and part of the title bar (`DragArea`); the mark is the tray's black M
  (`Tokens.mark`, set in `sync_logo`). `NavItem` 30 px, radius 7, 16 px icon, 13.5 px
  label (500 when current), 12 px count. "Folders" heading and items only when a folder
  is starred. Totals: Download, Upload, Free space, This month (+ "of 2 TB" with a cap).
  Settings at the bottom opens Settings; any filter goes back to the list.
- Filters (`list.rs`): `Filter::Status(i)` over `FILTERS` = All torrents, Downloading,
  Seeding, Paused (not finished), Completed (100 %, seeding or not), Errors (shown only
  while some torrent has an error), and `Filter::Folder(path)`: torrents whose folder
  (`TorrentRow.folder`, librqbit's output folder) is the starred folder or inside it.
  UI keys: status index, starred folders from `FOLDER_KEY` (100). `App::push_sidebar`
  fills both models and the toolbar title (the filter's label). Unstarring the current
  folder falls back to All torrents.
- The rail, the filter chips and the totals line under the detail bubble are gone. The
  rail's "Create torrent" moved to the list's right-click menu ("Create new torrent…")
  and Ctrl+N. The list is full-bleed white; the detail bubble sits under it in a grey
  424 px strip until the wave 3 inspector. Notices are a 36 px strip under the list.
- `src/file_icons.rs`: `FileIcons::get(shape, px)`, cached per extension and size.
  `TorrentRow.shape` (`membrane_core::Shape`): `File(name)` for single-file torrents,
  `Folder`, `Unknown` while a magnet fetches its file list (drawn stand-in, row tint).
  Windows: `SHGetFileInfoW` with `SHGFI_USEFILEATTRIBUTES` (no file needed) for the icon
  location, `SHDefExtractIconW` at the exact pixel size, else the shell's 16 / 32 px icon;
  HICON to RGBA through `GetIconInfo` + `GetDIBits`. Linux: extension → MIME (`globs2`,
  highest weight), names from `mime/icons`, the MIME name, `generic-icons`,
  `<media>-x-generic`, then generic text; theme from gsettings or kdeglobals, its
  `Inherits`, then Adwaita and hicolor; nearest size per the icon theme spec. SVGs load
  through Slint (drawn at shown size), PNGs through `icon::decode_png`. Rows ask for
  `16 × scale` px.
- `local_swarm` takes `LOCAL_SWARM_NAMES=a.flac,b.mkv` to try the icons.
- Screens and side-by-side comparisons with the mockups: `docs/app/quiet-native-sidebar/`.

### What wave 3 changed (code map)
- `ui/detail.slint` is now the `Inspector` (400 px, `Tokens.insp`, hairline on the left),
  beside the list in `app.slint`; the detail bubble under the list is gone. Its top 36 px is
  a `DragArea` with the `CaptionButtons`; the toolbar only draws them while there is no
  inspector (`Toolbar.captions`, Settings). Minimum window 1180 × 640 (208 + 572 + 400), so
  the toolbar never cuts in; `window_state.rs` ignores smaller saved sizes.
- Header: name, then size and "added today 18:02". `TorrentMeta.added` (`torrents.toml`) is
  set when a torrent is first seen; torrents from before wave 3 have none and show the size
  only. `TorrentRow.added_at` carries it like `completed_at`. `format::added_on`.
- Speed card: last 60 s, no axes; the top is the peak + 15 % (at least 20 KB/s). A speed
  limit shows as a faint dashed line only once the speed reaches half of it.
- Key/values: Progress ("63% · 3 min left"), Peers ("42 connected of 118"), Ratio, Save to
  (the save folder, not the torrent's own folder inside it).
- Tabs Overview, Trackers, Peers, Files; Speed is gone. `detail_view.rs` fills the card and
  key/values every second and only the tab on screen.
  - Overview: pieces grid of 8 px cells, 2 px gaps, 5 rows of as many columns as fit (36);
    one cell per piece below that. Have `piece-have`, partly `piece-partly`, arriving or
    just finished accent. Fastest peers: top 5 by download speed (peers are now fetched on
    the Overview too).
  - Trackers: "seeds · leeches · peers". Core `Tracker` has `seeds`, `leeches` and `peers`
    (peers handed out in the last answer); the old `peers = leechers` mapping is gone.
    Sort: Status (working, updating, timed out, error, stopped), Peers, Seeds, Leeches, Next
    announce. Add tracker opens a field under the heading (Enter adds, Esc cancels).
    Other sources: DHT, Peer exchange, Local network with known peers.
  - Peers: sort Down, Up, Progress, Client, Country. Three country chips, the rest behind
    "+N more" (a menu); a chosen country from the menu takes the third chip's place.
    36 px rows; totals under the speeds from core `Peer.fetched` / `uploaded`
    (librqbit's per-peer counters). Addresses in full, as in the mockup (owner's call).
  - Files: sort Name (folders first), Size, Progress, Priority (`tree::FileSort`,
    `FileTree::sort` reorders siblings and keeps subtrees, selection and anchor; Progress
    and Priority are kept up every second). Two-line rows, 44 px mini bar, priority menu
    on files. File icons are still drawn (system icons in wave 4).
- `SlideName` (detail.slint): a cut-off name slides left on hover (700 ms) to show its end;
  it is drawn whole while sliding and elided at rest.
- `sort.slint`: `SmallSortButton` (24 px) for the three tabs, same menu as the list's.
- New tokens: `insp`, `line-soft`, `piece-partly`, `peer-bar`, `pill-ok`, `pill-busy`,
  `pill-error`, `flag-line` (dark values are stand-ins until wave 5).
- Screens: `docs/app/quiet-native-inspector/`.

### What wave 4a changed (code map)
- `ui/dialogs.slint` holds the shared dialog parts: `Scrim`, `Panel` (radius 12,
  `Tokens.dialog-line` border), `DialogHead` (title, grey subtitle, close), `DialogFoot`
  (`Tokens.insp` strip with a hairline, buttons on the right), `DialogButton` (34 px;
  primary blue, danger red), `FieldLabel`, `FieldBox` (34 px bordered field with a leading
  icon, blue ring on focus), `FieldInput` (`focus-input`, `select-text`, `paste-text`),
  `CheckOption`, `FolderChip`, `SearchBox`.
- Add torrent (600 px): subtitle "name · size · N files" once the metadata is in. The
  "Magnet link or .torrent file" row shows only when opened from the Add button or Ctrl+O
  (`add-handoff` is false); a torrent handed over by another start, the command line or a
  drop hides it (`open_sources` sets it after `open_add`). Save to with a star and the
  starred-folder chips; a disk bar with the used space grey (`Tokens.disk-used`) and the
  selection blue, "N selected" and "free of total" under it (`paths::disk_space`, fs4).
  Files: "N of M selected", search, a bordered tree of 32 px rows with system icons.
- Remove: the Remove button turns red once "Also delete the downloaded files" is ticked.
- Torrent options, Create torrent and Rename (`ui/torrent_dialogs.slint`) use the same
  head, fields, buttons and foot; the limit and seeding boxes are white bordered groups.
  Their toggles, number boxes and sliders are still the Settings widgets (restyled in 4b).
- File-tree icons: `TreeModel` takes a closure, so the Add dialog's tree and the Files tab
  get icons from one shared `FileIcons` (`file_icons::SharedIcons`, `for_line`); folders
  get the folder icon, files the icon for their extension.
- Inspector Save to: a multi-file torrent's own folder is left out even after the torrent
  was renamed in the list.
- Screens: `docs/app/quiet-native-dialogs/`.

### What wave 4b changed (code map)
- Sidebar (`sidebar.slint`): while Settings is open it shows "‹ Back to torrents", a
  "Settings" label and Speed & data, General, About (`SettingsData.page` 0 / 1 / 2), with
  "Changes apply right away." at the foot in place of the totals.
- Toolbar: the page's name as the title and "Search settings" (`SettingsSearch`) on the
  right; the old big "Settings" header is gone. A search dims the groups that don't match
  and jumps to the first page that has a match (`settings_view::page_of`).
- `SettingsView`: one `ScrollView` (white) holding a centred 720 px column of `Group`s
  (white, hairline border, radius 12) with a `GroupHead` (title, hint, optional switch on
  the right) and `SettingRow`s (label + hint left, controls right, hairlines edge to edge
  via `inset`). Each page starts at its top.
  - Speed & data: Monthly data cap (usage, bar with the 80 % mark, day bars with the
    month's first and last day, Cap, When the cap is reached, Count uploads), Speed limits
    (one row each: "now" speed, slider, amount, switch), Scheduled limits (Hours, Days,
    Limits during these hours), Connections.
  - General: Downloads, Network, Seeding, App (with Interface size: Auto, 100–300 %).
  - About: logo, version, licence; Built with (librqbit, Slint with the "Made with Slint"
    badge, Funnel Sans, View licences); Your files (settings file and the state folder,
    each with Open folder: `SettingsData.open-settings-folder` / `open-state-folder`).
- Widgets restyled for the light, bordered look (also used in Torrent options): `Toggle`
  36 × 20, `NumberBox` and `AmountBox` 32 px bordered with a hairline before the suffix /
  unit, `Segmented` grey track with a white chosen option, `LimitSlider` 3 px track and a
  white knob, blue `DayDot`s. Layouts put smaller items at the top of a row: a `Middle`
  centres one.
- The licences and the Slint about box are dialogs (`Panel`, `DialogHead`, `DialogFoot`).
- Screens: `docs/app/quiet-native-settings/`.

### After wave 4 (feedback)
- `SlideName` lives in `theme.slint` and is used in the list rows, the Add torrent file
  tree and the Files tab. It slides at about 80 px a second after a 250 ms pause (it was
  a fixed 0.7 s, too fast for long names).
- About shows the dark M alone (`Tokens.mark-large`, 64 px at the window's scale) like
  the mockup, not the app icon stretched from 44 px. `tray-black` now goes up to 192 px.
- The mouse wheel jumps instead of animating: Slint animated each notch over many frames
  and the software renderer redraws the whole list each frame, which looked choppy. The
  vendored winit backend always reports a reduced motion preference, which Slint uses only
  for that (`vendor/README.md`). A GPU renderer switch (PR 30) was tried and taken out
  again: it didn't help.

### What wave 5 changed (code map)
- `ui/theme.slint`: every `dark ?` value now follows `source/gen_dark.py` (near-black
  window `#111113`, sidebar `#0B0B0C`, inspector `#141416`, blue accent `#5B8CF0`).
  The old bento stand-ins (green accent, grey tiles) are gone.
- `Tokens.mark-white` and `mark-large-white` (from `tray-white`, now up to 192 px) are
  shown in the sidebar and on About in dark; `main.rs` `sync_logo` sets them.
- Peers tab: with no peers, a spacer takes the spare height, so the speed card above no
  longer stretches (light had it too).
- Screens: `docs/app/quiet-native-dark/` (main, Add torrent, Speed & data, About).

### After wave 5 (feedback)
- Uploads are green, the same green as seeding, done and the 100% bars (`Tokens.up` and
  `Tokens.green`: `#16A34A` light, `#4CC27E` dark). Orange stays for what needs a look
  (`Tokens.warn`: stalled, high priority, stars, the notice icon). `main-overview` and
  `main-1280x720` (light and dark) are redrawn with it.
- A just-finished piece shows bright for a second, then fades to the finished colour over
  2.2 s (`detail.slint` `PiecesGrid`, `NEW_TICKS` in `detail_view.rs`).
- Animations are back: the reduced motion preference that makes the mouse wheel jump also
  turned off every `animate` in Slint 1.19. The vendored winit backend now reduces motion
  only while a wheel event is handled (`vendor/README.md`).

### Create torrent page (code map)
- `ui/create.slint`: `CreateData` (moved from `torrent_dialogs.slint`, the old dialog is
  gone) and `CreatePage`: What to share (drop area, or the picked source with Change…,
  Name for folders, Piece size), Trackers (+ Private), After creating (Comment, Start
  seeding), and a footer with the progress, time left, Cancel and Create torrent….
- The sidebar has "Create torrent" under a line after the status filters; it is view 2 in
  `app.slint` (0 list, 1 Settings). Ctrl+N and the list's menu open it too.
- `menus.rs`: `set_create_source` (picked or dropped; a drop on the page picks the source
  instead of adding a torrent), `auto_piece_length` (about 1,500 pieces, 256 KiB to
  16 MiB), `stop_create`, `finish_create` (back to the list after a torrent is made).
- `CreateRequest.name` (core): a folder's torrent can be renamed; a single file keeps its
  own name, because it is seeded from where it is under that name.
- The drop area's border is solid: Slint has no dashed borders.
- Screens: `docs/app/create-torrent/`.

### Remote page (code map)
- Settings pages are now Speed & data, General, **Remote**, About (`SettingsData.page`
  0 / 1 / 2 / 3). About always stays the last page.
- `ModeGroup` ("How Membrane runs"): three `ModeRow`s, a radio with an icon tile, name and
  hint; the chosen one gets `Tokens.row-selected`. **Standalone** (as now, the default),
  **Linked** (pair with Membrane on another computer: control it, or be controlled after it
  signs in) and **Web interface** (a page any browser on the network can open). The mode is
  saved (`[remote] mode` in `settings.toml`).
- **Web interface** (`WebGroup`): the address (`AddressBox`, a read-only text that can be
  selected and copied) with an On / Off / Problem pill, the port (`web_port`, 8080), the
  password (`PasswordBox`: Enter or leaving the box sets it, Rust keeps only a PBKDF2 hash in
  `web_password` and signs every browser out) and "Only from this network" (`local_only`).
  The page is served only once a password is set. A taken port shows the Problem pill and
  is tried again every 10 seconds.
- The server: `src/remote/` (`mod.rs` routes and the list as JSON, `auth.rs` password hash,
  sessions, wrong-password limit, local addresses, `web/` the page itself). It runs on its
  own thread with a one-thread tokio runtime; commands reach the app through
  `App::remote_command` on the UI thread, so the queue and the rules apply.
- **Linked**, the side being controlled (`LinkedGroup`): the computer's name
  (`computer_name`, empty: the system's), "Let other Membranes control this one"
  (`allow_control`), then the address with its pill, the port (`link_port`, 8081),
  "Show pairing code" (`CodeBox`, 8 characters shown as `K7QP-9XM2`, 5 minutes, 3 tries,
  then Cancel) and the Membranes paired to control this one, each with Remove
  (`[[remote.controllers]]`: name, certificate fingerprint, when).
- **Linked**, the side in control (`ControlGroup`, "Membranes you control"): the paired
  Membranes, each with its address, online / offline and Remove, then "Pair with another
  Membrane" (address, the default port 8081 when none is typed, and the code). Saved as
  `[[remote.remotes]]` (name, address, certificate fingerprint). Pairing and every request
  run on `remote::control::Controller`, a thread with a one-thread tokio runtime that
  reports back through `Event`s; paired Membranes are probed every 30 seconds.
- The sidebar gets a **Computers** section once one is paired (`SideComputer`: this one,
  then each paired Membrane with a green / grey / red dot). Picking one swaps the list:
  `App::stash` keeps this computer's list, `App::viewing` says which Membrane is shown and
  its `/api/state` is read every 1.5 seconds. Pause, Resume, Remove and Add (a link, or the
  `.torrent` file's bytes) go there; the add dialog then hides Save to, the files and
  "in order", since it saves in its own folder. Details, Move, Rename, the options and the
  context menu stay for this computer's torrents. When it can't be reached the list empties
  and says why.
- Linked runs over TLS 1.3 with a self-signed certificate per Membrane (`link-cert.der`,
  `link-key.der` in the state folder) checked by fingerprint on both sides; pairing is
  SPAKE2 over the code (`remote/link.rs` explains the steps).
- Search: groups 9 (modes) and 10 (the mode's group) are on page 2, About moved to 11
  (`settings_view::page_of`, `TILE_WORDS`).
- Screens: `docs/app/remote-settings/` (`web-on`, `web-problem`, `linked-code`,
  `linked-paired`, `linked-control`, `linked-sidebar`, `linked-offline`), the web page itself in
  `docs/app/web-interface/`.

### Statistics page (code map)
- Approved mockups: `statistics`, `statistics-scrolled`, `statistics-new`, `statistics-1280x720`
  (+ `dark-`), from `source/gen5.py`.
- `ui/stats.slint`: `StatsData`, `StatsPage` (view 3 in `app.slint`), "Statistics" under
  Create torrent in the sidebar. Groups: the month (‹ › steps through the months counted;
  tiles Downloaded, Uploaded, Ratio, Busiest day; a bar per day, download blue beside upload
  green, tooltip on hover; the data cap line with a link to its settings), By month (last 12
  months or All, a dashed cap line only when some month reaches half the cap; clicking a
  month shows its days above; a note until the first month has ended), All time, Shared the
  most (top 5 of the list by lifetime upload from `torrents.toml`, or by ratio).
- `BarChart`: grid lines with round steps (`stats::scale`: 1, 2, 2.5 or 5 × 10ⁿ), dashes
  for the cap (Slint has no dashed lines).
- `src/stats.rs`: `StatsView` fills `StatsData` every second while the page shows; opening
  the page goes back to the current month.
- `usage.rs`: an ended month is kept in `usage-history.toml` (`History`: `since`, `months`,
  `added`, `finished`). `since` is the first day with data when the file is first made.
  `rules::Meta::observe` returns how many torrents were new and how many were seen
  finishing, and `Usage::note` counts them.
- Screens: `docs/app/statistics/`.

### Open items
- Owner to check the list's file icons on Windows (built and cross-compiled, not run
  there yet) and on the Debian desktop's own icon theme.
- Owner still to check wave 1 on Windows (drag, buttons, Snap with Win+arrows, shadow)
  and on the Debian TV. The TV showed the app far too small before; the cause is probably
  GNOME on X11 keeping its window scale out of `Xft.dpi` (not confirmed). Ask for
  `echo $XDG_SESSION_TYPE; xrdb -query | grep -i dpi; gsettings get org.gnome.desktop.interface scaling-factor`.

## Testing in a Linux container
- `Xvfb :9 -screen 0 1920x1080x24` plus `openbox`; drive with `xdotool`, screenshot with
  ImageMagick `import -window root`. Use a 3840×2160 Xvfb for 300 %.
- Scale: `SLINT_SCALE_FACTOR=1.5` (or 3) overrides everything.
- Containers without IPv6 need an `LD_PRELOAD` shim that maps IPv6 sockets to IPv4,
  otherwise the engine fails with "error starting listeners" (not in the repo).
- Local torrents without internet peers:
  `cargo run --release -p membrane-core --example local_swarm -- OUT 5 40 47001`,
  then pass the `.torrent` files to the app.
- Don't run `cargo fmt` over the whole repo: there is no `rustfmt.toml` and the code is
  formatted wider than the default, so it rewrites unrelated files.
- Windows cross-check: `rustup target add x86_64-pc-windows-gnu` and `gcc-mingw-w64`,
  then `cargo build --release -p membrane-app --target x86_64-pc-windows-gnu`.
