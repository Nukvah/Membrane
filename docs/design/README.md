# Design: Quiet native

A calm, dense UI that looks at home on Windows 11 and GNOME, in light and dark. The owner
approves every new screen before it is built: if something isn't drawn in `mockups/`, draw
it first (with `source/`) and get it approved.

![Main window](mockups/main-overview.webp)

| Screen | Mockups |
|---|---|
| Main window | `main-overview`, `main-1280x720`, `main-sort-ratio` |
| Add torrent | `add-torrent`, `add-torrent-1280x720`, `add-torrent-handoff` |
| Trackers, Peers, Files tabs | `trackers`, `trackers-sort`, `peers`, `files` (+ `-1280x720`) |
| Create torrent | `create-torrent`, `create-torrent-empty` |
| Settings | `settings-speed` (+ `-full`, `-1280x720`), `settings-general` (+ `-full`), `settings-about` |
| Settings › Import | `settings-import` (+ `-full`, `-1280x720`), `settings-import-transmission`, `settings-import-done` (light only for now) |
| Statistics | `statistics`, `statistics-scrolled`, `statistics-new`, `statistics-1280x720` |
| Updater | [`updater/`](updater/README.md): sidebar card, What's new, updating, Settings › About › Updates (light only for now) |
| Welcome | [`welcome/`](welcome/README.md): first start, quick settings, import offer, Skip; empty list |

Every screen has a `dark-` twin with the same layout. Mockups are `.webp` at 1x.
`source/render.sh` runs the Python generators (HTML) and renders them with headless Chrome at 2x.

## Rules

- **Own window frame**: no system title bar; minimize, maximize and close sit at the
  inspector's top right.
- **Scaling**: the geometry is the same at 1080p, 1440p and on a 4K TV at 300 %. 1280×720
  logical (4K at 300 %) is the smallest layout designed for.
- **Font**: Funnel Sans, weight 300 by default; its digits are tabular, so live numbers use it
  too. Roboto Mono only where mono is needed (the info hash).
- **Sidebar** 208 px: status filters with counts, starred save folders as filters (hidden when
  none is starred), totals at the bottom and Settings.
- **List**: two-line 58 px rows, no column headers: file-type icon (from the system), name and
  size; then progress bar and "63 % · 8.4 MB/s · 3 min left". Peers or ratio show in the
  row's right slot only while sorting by them. One sort button: Size, Progress, Status, Down,
  Up, ETA · Done, Peers, Ratio, Added, Name.
- **Inspector** on the right, at least 400 px, resizable by its left hairline: name, speed
  card, key/values, then the tabs Overview, Trackers, Peers, Files. A cut-off file name
  slides left on hover to show its end.
- **Add torrent**: the "Magnet link or .torrent file" row shows only when opened from the
  Add button, never for a torrent handed over by the system or a browser. Other dialogs
  follow its style.
- **Settings** replaces the main area: a centred 720 px column of groups, label and hint on
  the left, control on the right. Import's column is 860 px (narrower when the window is),
  with its Import button in a bar under the page.

## Colours

Tokens live in `crates/membrane-app/ui/src/lib/tokens.css`; the shared controls in
`ui/src/lib/controls`. `npm run gallery` (in `crates/membrane-app/ui`) shows every control in
light and dark side by side ([gallery.webp](gallery.webp)).

| Role | Light | Dark |
|---|---|---|
| Window / list | `#FFFFFF` | `#111113` |
| Sidebar | `#F4F4F5` | `#0B0B0C` |
| Inspector | `#FCFCFD` | `#141416` |
| Cards, dialogs, menus | `#FFFFFF` | `#1A1A1D` |
| Fields, search, segmented | `#F1F1F3` | `#1E1E21` |
| Lines | `#E7E7EA` / `#F0F0F2` | `#232326` / `#1B1B1E` |
| Text / dim / faint | `#18181B` / `#5F6168` / `#7C7E86` | `#ECECEF` / `#A3A3AC` / `#8C8C95` |
| Accent | `#2459D6` | `#5B8CF0` |
| Selected row / icon tile | `#EAF0FD` / `#DCE6FB` | `#16203A` / `#1E2C4C` |
| Upload, seeding, done | `#16A34A` | `#4CC27E` |
| Stalled, high priority, stars | `#C2570C` | `#F08A4B` |
| Queued | `#6D28D9` | `#A78BFA` |
