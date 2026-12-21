# Design: Quiet native

A calm, dense UI that looks at home on Windows 11 and GNOME, in light and dark. The owner
approves every new screen before it is built: if something isn't drawn in `mockups/`, draw
it first (with `source/`) and get it approved.

![Main window](mockups/main-overview.webp)

| Screen | Mockups |
|---|---|
| Main window | `main-overview`, `main-scrolled` (glass bars over the list), `files-page`, `peers-page`, `info-page`, `info-v2-hybrid`, `piece-map-page` |
| Swarm page | clickable source in [`source/swarm-page/prototype.html`](source/swarm-page/prototype.html); since Dec 2026 docked under the Peers list with a black sky and slow orbit: [`source/peers-swarm/prototype.html`](source/peers-swarm/prototype.html) (approved and built) |
| Trackers page | clickable source in [`source/trackers-page/prototype.html`](source/trackers-page/prototype.html) |
| Add torrent | floating window in [`source/add-torrent/prototype.html`](source/add-torrent/prototype.html) (approved and built Dec 2026; the `add-torrent*` mockups are the old dialog) |
| Trackers, Peers, Files tabs | `trackers`, `trackers-sort`, `peers`, `files` (+ `-1280x720`) |
| Create torrent | page in the main area in [`source/create-torrent/prototype.html`](source/create-torrent/prototype.html) (approved and built Dec 2026; the `create-torrent*` mockups are the old page) |
| Settings | every page, Quick speed limits and Free space in [`source/settings-page/prototype.html`](source/settings-page/prototype.html) (approved and built Dec 2026; the `settings-*` mockups are the old pages) |
| Statistics | clickable source in [`source/statistics-page/prototype.html`](source/statistics-page/prototype.html) (approved Dec 2026; the old `statistics*` mockups predate the main window style) |
| Window buttons | circles approved and built Dec 2026; circles and rounded squares side by side in [`source/window-buttons/prototype.html`](source/window-buttons/prototype.html) |
| Updater | [`updater/`](updater/README.md): sidebar card, What's new, updating, Settings › About › Updates (light only for now) |
| Welcome | [`welcome/`](welcome/README.md): first start, quick settings, import offer, Skip; empty list |

Every screen has a `dark-` twin with the same layout. Mockups are `.webp` at 1x.
`source/render.sh` runs the Python generators (HTML) and renders them with headless Chrome at 2x.

## Rules

- **Own window frame**: no system title bar. Minimize, maximize and close are 30 px white
  circles (like the pills, smaller shadow), 6 px apart, centred in the top bar at its right
  end after a thin divider ([`source/window-buttons/prototype.html`](source/window-buttons/prototype.html),
  approved Dec 2026). Hover fills them, Close turns red; faint while the window is in the
  background. Dialogs such as Add torrent have Close only.
- **Scaling**: the geometry is the same at 1080p, 1440p and on a 4K TV at 300 %. 1280×720
  logical (4K at 300 %) is the smallest layout designed for.
- **Font**: Funnel Sans, weight 300 by default; its digits are tabular, so live numbers use it
  too. Roboto Mono only where mono is needed (the info hash, pairing codes).
- **Sidebar** 208 px: status filters with counts, favourite save folders (hearts) as filters (hidden when
  none is starred), totals at the bottom and Settings.
- **Main window** (approved Dec 2026, clickable source in
  [`source/main-window/prototype.html`](source/main-window/prototype.html)): the sidebar, a
  top bar, the torrent list and a bottom bar. No inspector.
- **Top bar** 52 px: view name and count ("7 of 24" while filters are on), then the Sort
  pill, the Search or filter field and Add.
- **Sorting and filters** (approved Dec 2026, clickable source in
  [`source/torrent-list/prototype.html`](source/torrent-list/prototype.html)). Sort opens a
  popover: Activity, Name, Date added, Size, Progress, Time left, Download speed, Upload speed,
  Ratio, Peers, each with its icon, then the direction in words that fit the key ("Biggest
  first / Smallest first"); the pill shows an arrow for it. Activity (the default) has no
  direction: downloading (soonest done first), file list, stuck, errors, queued, paused, then
  Finished, uploading ones first. Time left is the old ETA · Done: running ones by time left,
  then "Not moving", then "Done" by when they finished, latest on top. Each sidebar view keeps
  its own sort, kept between runs (Seeding starts by upload speed, Downloading by time left,
  Paused and Completed by date added). Every row ends with the value it is sorted by, in ink
  with the key's icon, zeros too ("18 of 42 peers", "↓ 0 B/s", "done Dec 14, 21:40"), and
  leaves out where it would show it otherwise. Quiet labels follow the sort: Date added by
  day and month; speeds and peers put idle ones under "Not downloading" / "Not uploading" /
  "No peers". The search field also filters: its popover offers Save folder (a heart makes it
  a favourite, shown in the sidebar), Tracker (a lock for private ones) and Added (today, this
  week, this month), each with how many torrents it would leave; typing narrows names and
  offers the text as a name filter (Enter). Picked filters are chips on a line at the top of
  the list ("3 of 24 shown", Clear all): two of a kind mean either, different kinds both. They
  stay across views until cleared, not across restarts. Sidebar counts follow the filters and
  search, blue where there are matches, faded where none; an empty view offers Show in All
  torrents and Clear filters. Favourite folders in the sidebar have filled hearts.
- **List**: two-line rows led by Membrane's own 32 px file-type icon (`FileIcon.svelte`: the
  one file's type, a folder when there are more), beside both lines. Line one: name, file count ("12 files") when there is more than
  one, then on the right "↓ 8.4 MB/s · 24 min left · 19.1 GB" and the percentage. Line two:
  a 6 px solid bar from the icon to the right edge, so all bars start and end at the same x. In the
  default Activity sort, active torrents first (downloading, stuck, queued, paused), then a
  quiet "Finished" label and the seeding and done ones. No column headers.
- **Bars** are flat colours, no gradients. Downloading bars shimmer: a soft light sweeps along
  the fill every ~2 s, each row offset so they don't pulse together; off under reduced motion.
  Queued is an empty track of faint diagonal stripes (like the Statistics pace) that drift
  slowly to the right; still under reduced motion. Completed (finished and not seeding) has
  no bar: a green check (finished colour) stands where the percentage would be, and the row
  keeps the height of the others with its one line centred. Seeding keeps its green bar.
  A partial seed (some files skipped, the rest done and shared) reads "Seeding 3 of 7 files"
  after its upload speed; paused and queued rows add the swarm's counts, the most any
  tracker counted in its last answer or scrape, or the DHT's scrape ("Paused · 14 seeds ·
  52 peers"). Approved
  Dec 2026.
- **Bottom bar** 56 px, shown while a torrent is selected: its name and percentage, then pill
  buttons Files, Peers, Trackers and Info (each with its count; each opens its own page), then
  round pause, open folder and remove.
- **Pills** are white (dark: `#1C1C20`), fully rounded, with a hairline inner border and a
  soft shadow. Add is the accent colour with a faint accent glow.
- **Glass bars**: the list scrolls under the top and bottom bars, which are translucent with a
  20 px backdrop blur. The scroll handle stops at their edges.
- **Scrollbars**: no track and no arrows, a thin rounded handle.
- **Files page** replaces the main area, a dense tree under the same glass bars. Top bar: a
  round arrow-only Back pill, "Files" over the torrent's name, the Search files pill. A summary
  line ("11 files · 10.4 GB · 1 skipped · 48% done"), then columns Name, Size, Done, Priority.
  Rows are 36 px: chevron for folders, checkbox, Membrane's icon for the file type (folders
  get the folder icon), name, size, percentage, priority. Progress is a 2 px line along the
  bottom of the row, from the icon to the right edge, in the list bar colours; a skipped file
  has none. Priority is a quiet button with a chevron that opens Max, High, Normal, Skip: Max
  red with a bolt (the file comes before anything else; the other files wait until every Max
  file is done, and its progress line turns red), High amber, Normal grey, Skip faint, Mixed
  for a folder whose files differ. A file taken from another torrent when it was added
  (approved Dec 2026, design round B) has a quiet outlined chip after its name: copy icon and
  "from Starfall Atlas", tooltip "Taken from … when this torrent was added, and checked piece
  by piece". Click, Ctrl-click and Shift-click (range) select. The
  bottom bar shows for a selected file: its name and size, then Open and Show in folder pills.
  Keys: Enter opens, F2 renames, Ctrl C copies the paths.
- **Peers page** replaces the main area like Files, with the same 36 px rows and glass top
  bar (round Back pill, "Peers" over the torrent's name). Summary line ("10 peers of 42 seen
  · 6 sending to you · 4 seeds") with country chips on the right to filter. Columns Country
  (flag and code), Address (with transport, "uTP · encrypted", faint), Client, Found via
  (DHT, Tracker, PEX, Local network, or Incoming with a small arrow), Has, Download, Upload,
  Got · Sent. Click a column name to sort. Peers moving data come first, idle ones under a
  quiet "Idle" label. The 2 px line under a row is how much that peer has: green for a seed,
  grey otherwise. Idle speeds show "–". A web seed (approved Dec 2026, design round A) is a
  row like any peer: a globe and "Web" in place of the flag, the server's host as the address
  (HTTPS or HTTP after it), "Web seed" as the client, "Web seed list" as how it was found.
- **Info page** replaces the main area like Files and Peers (round Back pill, "Info" over the
  torrent's name), content in a centred column of up to 880 px. Top: the percentage at 40 px
  light, "2.6 GB of 4.2 GB", and on the right the speeds and time left. Under it the pieces
  bar: one 8 px rounded bar where every piece you have is a green stripe at its place in the
  torrent and pieces arriving now are blue; neighbouring pieces merge into solid runs. A
  legend (Have, Downloading now, Missing) and "1,248 of 2,016 pieces". Then a row split in
  two: the speed chart (download line with a faint fill, upload line in green) with a quiet
  1 min / 5 min / 15 min switch in its heading (1 min by default, remembered between runs),
  and the Piece map card: the whole torrent scaled to a fixed 42 × 16 grid in a hairline
  card, so it looks the same for any torrent ("1 square = 3 pieces" beside the heading). A
  square fills green in proportion to how many of its pieces you have; a square with a piece
  arriving now is blue and breathes (still under reduced motion). It updates live. Hover lifts
  the card and shows an "All pieces →" pill; click opens the Piece map page. The speed chart is
  as tall as the card. The Swarm map lives on the Peers page only.
  Then Details, two columns of label and
  value: size, uploaded, ratio, peers, availability, pieces, added, completed, save folder
  (with Open), private, BitTorrent version ("v1", "v2 only", "Hybrid · v1 and v2"), the info
  hash with Copy (a hybrid has two rows, Info hash v1 and Info hash v2; a v2-only torrent only
  the v2 one), and Magnet link: Copy gives the link with every hash the torrent has, and a
  hybrid adds quieter "v1 only" and "v2 only" links (approved Dec 2026, `info-v2-hybrid`).
- **Completion in the top bar** (approved Dec 2026,
  [`source/completion-bar/prototype.html`](source/completion-bar/prototype.html)): Files, Peers,
  Trackers, Info and the Piece map show the torrent's completion right after the page title,
  past a hairline: a 26 px ring in the list's colours (blue downloading, grey paused, red stuck,
  faint turning dashes queued), or a green check when seeding or completed, then the big word
  ("63%", "Seeding", "Completed", "Queued") over a quiet line ("2.1 GB of 3.4 GB · 4 min left",
  "ratio 1.42 · ↑ 1.2 MB/s" with the upload green). The top bar's bottom edge is a 3 px page
  wide progress line in the same colours, shimmering while data moves. In the torrent bar at
  the foot of these pages, clicking the marked pill again goes back to the list.
- **Create torrent** (approved Dec 2026, [`source/create-torrent/prototype.html`](source/create-torrent/prototype.html))
  replaces the main area like Statistics (the sidebar entry lit), flat sections like Settings
  in a 784 px column. What to share: a drop area (a drop anywhere on the window counts) with
  Choose file and Choose folder; once picked, its name, size and path with Change, and the
  biggest files with Show all. About it: Name (locked for a single file, which keeps its own
  name), Comment, Piece size (Auto says what it picked and how many pieces). Trackers: one per
  row, checked as typed, a bad one red and blocking Create; a pasted list adds one per line;
  Private, with a warning when it has no tracker. Web seeds (approved Dec 2026): the same
  list for http:// or https:// addresses of the same files, written as `url-list`; a bad one
  blocks Create; Start over empties it. After creating: the .torrent goes next to
  what is shared unless another folder is picked (no save dialog), Start seeding right away.
  The glass bottom bar shows the summary, Start over and Create torrent; then the progress,
  time left and Stop (the form fades); then a green card with the magnet link and Copy, and
  Show in folder, Show in list (opens its Info) and Create another.
- **Swarm map** (approved Dec 2026,
  [`source/peers-swarm/prototype.html`](source/peers-swarm/prototype.html); first drawn as a page
  of its own in [`source/swarm-page/prototype.html`](source/swarm-page/prototype.html)): a dock
  232 px tall at the bottom of the Peers page, under the list. Its header, over a fade, has a
  globe icon, "Swarm map", peers and seeds, the total ↓ and ↑ speeds, a chevron that folds the
  dock to a 40 px strip (remembered in settings) and an Expand pill; a double-click on empty
  sky expands too. Expand grows the dock over the page into the full view: round Back pill,
  "Swarm" over the torrent's name, Orbit / From above, and a Live pill that pauses the motion;
  Back or Esc folds it down again. The sky is pitch black (#000, so OLED pixels stay off) in
  both themes, and everything on it uses the dark tokens. The live swarm is a 3D star map:
  you are the sun in the middle, ringed with your completion (blue while you download; a full
  green circle and a green glow once you have it all; "You · 63%" under it in the full view),
  each connected peer a star. Distance is
  response time, the time a request asked while nothing else waits on the peer takes to come
  back (log scale, faint rings at 10, 50, 150 and 500 ms, labelled in the full view; peers not
  timed yet sit just outside the last ring); size is how much data it moves; seeds are green,
  other peers white with a green ring for how much they have; idle peers are dimmer. Peers of
  one country sit in one sector, joined by faint constellation lines. Blue light flows in along
  a line for download, green flows out for upload. New peers arrive with a flare, leaving ones
  fade. The camera orbits slowly, one turn in about 150 s; dragging turns the map by hand and
  the orbit carries on from there; the wheel zooms in the full view. Hover shows a card
  (address, client, has, speeds, response, found via). Map and table are linked: hovering a
  row lights its star and the other way round, and a click on either picks the peer (the full
  view's bottom bar shows it with Show in Peers). Under reduced motion nothing moves by itself.
- **Statistics page** (approved Dec 2026,
  [`source/statistics-page/prototype.html`](source/statistics-page/prototype.html)): opens from
  the sidebar and replaces the main area, content in Info's centred 880 px column. Glass top bar:
  "Statistics" with "since 1 June 2026" faint, then a This month pill with a return icon (only
  while another month shows) and a month switcher pill (‹ calendar icon December 2026 ›). Every
  section heading has a small faint icon, and the settings links a gear. Top, like Info's hero: the month's total
  at 40 px light, "of 2 TB data cap", and on the right ↓ downloaded, ↑ uploaded and the ratio.
  Under it the cap bar, 8 px: downloaded blue, uploaded green, and for the current month a
  striped stretch to where today's pace ends; legend, "Resets in 15 days" and Data cap settings.
  Without a cap: "moved this month", the pace as a line, and Set one in Settings. Then Day by
  day: one stacked bar a day (download under upload, the way the cap counts), faint gridlines
  with sizes on the left, a dot for days still to come, today's bar shimmering; hover shows the
  day's numbers. Then By month (12 months / All): the same stacked bars, the cap as a dashed
  line, months before counting began hatched "Not counted yet"; the shown month's name is
  underlined and clicking a bar shows that month. Before a month has ended it is an empty note.
  Then All time (label and value, like Info's Details) and Shared the most: 36 px rows with Name,
  Size, Uploaded, Ratio (click a column to sort), a green 2 px line for the share of the top one;
  a click opens that torrent's Info.
- **Trackers page** (approved Dec 2026,
  [`source/trackers-page/prototype.html`](source/trackers-page/prototype.html)) replaces the main
  area like Peers (round Back pill, "Trackers" over the torrent's name, Announce now and Add
  tracker pills). Summary line ("6 trackers · 3 working · 2 failing · 113 peers handed out"),
  then 36 px rows with columns Address (scheme and path faint, host in ink), Status, Seeds,
  Leeches, Peers, Next announce; click a column name to sort, working trackers first by
  default. Status is a dot and a word: Working green, Asking now blue and pulsing, Timed out
  orange, a failure red with its reason ("Connection refused"), Stopped grey while paused.
  Seeds and leeches are what the tracker counts in the swarm, Peers is what it handed out last
  time; "–" until it answers. Next announce counts down ("in 12 min", "retry in 4 min").
  Under a quiet "Other sources" label: DHT, Peer exchange and Local network, each with its
  state, found and connected peers (DHT also its node count); for a private torrent DHT and
  peer exchange read "Off for private torrents". Add tracker opens an inline field at the top of
  the list that takes one address or a pasted list. A selected tracker fills the bottom bar:
  its host and status, then Announce (asks only that tracker), Copy address, Edit and a round
  remove (Announce now in the top bar asks every tracker). A torrent with no trackers shows an empty state with Add tracker, the other sources still under it.
  Web seeds (approved Dec 2026, design round A) sit under their own quiet label, above Other
  sources, with an "Add web seed" link on its right that opens the same inline field there.
  Each row: a globe, the address (host in ink), status (Downloading or Connected, idle in
  green, Connecting… blue, a failure red with a short reason such as "Not found (404)",
  Paused or "Not needed, download done" grey), what it sent ("2.4 GB got") and its speed.
  None: a quiet line says what a web seed is. A selected one fills the bottom bar with Copy
  address, Edit and Remove web seed. A paused or queued torrent's Seeds and Leeches come from
  a tracker scrape (every 30 minutes), with "Paused · scraped 12 min ago" as the status; the
  DHT line shows the DHT's scrape estimate instead of found peers ("~16 seeds · ~60 peers",
  BEP 33).
- **Piece map page** opens from the Info page's Piece map card and replaces the main area like
  Peers (round Back pill, "Piece map" over the torrent's name). Summary line ("1,248 of 2,016
  pieces · 2 MB each · 36 arriving now · 85 rare · 1 file skipped") with the legend on the
  right. Then every piece as a 10 px square (2 px gap), in
  order, under a heading for its file (name, size, piece count, percentage); a piece that spans
  two files shows under both. Have green, arriving now blue (breathing), rare orange (missing,
  and only one connected peer has it), missing grey, skipped hatched. Hover a square: piece number, state (and from
  how many peers it is arriving), file, how many peers have it.
- **Version tag** (approved Dec 2026, `add-version-tag`, `info-version-tag`): a torrent's
  BitTorrent version as a small rounded square beside the title of the Add torrent window
  (once the metadata is in) and in the Info page's BitTorrent version row (after the word "Hybrid" for hybrids): "v1" grey, "v2" in the accent (clients
  without v2 can't use it), a hybrid one tag split "v1 | v2" with the v2 half tinted; a
  tooltip says what it means (`VersionTag.svelte`).
- **Add torrent** (proposed, [`source/add-torrent/prototype.html`](source/add-torrent/prototype.html)):
  a floating window of its own, 760 × 640 (min 640 × 520, resizable, size remembered),
  opened centred on the main window; several can be open at once. Glass top bar with an
  accent icon tile, "Add torrent" over the torrent's name, then a Pieces in order toggle pill
  and a Torrent settings pill (gear) that opens quick settings for this torrent only: stop
  seeding at ratio, stop seeding after, download and upload limits. Empty fields follow Settings (the
  peer limit is always the one in Settings); the pill's badge counts what differs, and Use defaults clears them.
  The "Magnet link or .torrent file" row (link field, Browse) shows only when opened from the
  Add button; a .torrent or magnet opened from the system or a browser is already known, so
  the window starts at Save to. With nothing picked yet, a drop zone takes .torrent files.
  Save to: the favourite folders as a list in a hairline card, one 40 px row each: a chevron
  when it has subfolders (approved Dec 2026), radio,
  folder icon, name, path, a thin free-space bar and "212 GB free", and a filled heart (the
  favourite mark, rose `#E11D48` / `#F43F5E`; click to remove). The last row, "Other folder…",
  opens the picker and then shows an empty heart to add it to the favourites. The chevron
  opens a favourite's subfolders as 36 px rows indented under it, which open the same way and
  can be picked; they aren't favourites (no free space, an empty heart on hover only). An
  opened folder ends with "New folder in Maps": click, type a name, Enter makes and picks it.
  Under them a disk bar (used, this torrent in accent,
  free) turns orange with "12.5 GB more than is free" when it doesn't fit (the button becomes
  Add anyway). Files: the Files page's 36 px tree (checkbox, file icon, size, and the same
  Priority dropdown: Max, High, Normal, Skip; Skip unticks the file, ticking it again makes it
  Normal) in a hairline card with Search files. A magnet without its file list yet shows
  "Asking 4 peers for the file list" with a quiet bar; Add works already. A torrent already
  in the list shows a banner with Show in list, Add trackers and Add web seeds instead. Under
  the disk bar, a quiet line names the torrent's web seeds when it has some ("3 trackers and
  2 web seeds: mirror.example, …"). Files the torrent shares with one already in the list
  (BEP 38, approved Dec 2026, design round B) get a card under the disk bar: copy icon in a
  blue tile, "2 files are already on disk from Starfall Atlas", "They're linked or copied
  into this folder and every piece is checked first: 4.0 GB less to download", and a Use
  them toggle pill, on by default (off: grey tile, "all 4.0 GB of them are downloaded
  again"). Those files carry a small blue "On disk" tag in the tree, faint and struck
  through while Use them is off. Same piece hashes: hard linked (copied on another drive);
  a guess by size and name, `similar` or a shared collection: copied. Glass bottom bar:
  Start right away, Cancel and Add torrent. Other dialogs follow its style.
- **Settings** (approved Dec 2026) replaces the main area like Statistics; the sidebar stays.
  The glass top bar holds one pill with the pages (Speed & data, General, Remote, Import,
  About; the current one on the icon-tile blue) and a Search pill. A centred 720 px column of
  flat sections like Statistics': heading with a faint icon and hint (a switch on the right
  when the section can be turned off), then rows with label and hint on the left and controls
  on the right. Every action has an icon from `icons.ts`; choices are segmented with an icon
  each. "Changes apply right away" closes each page.
  - Speed & data: the month's use against the cap (Statistics' colours, pace stripes, a link
    to Statistics), the cap rows; speed limits with a tile, "now" speed, slider, amount and
    switch; scheduled limits with day chips; connections with Reset to the default.
  - General: favourite folders as a hairline list (folder, path, drive fill, free, Default or
    Make default on hover, filled rose heart to remove, Add a folder · N of 8); downloads,
    network (port chip), seeding, app; Look with the theme as three small window previews and
    the interface size, with Restart now once it changed.
  - Remote: how Membrane runs as three radio rows with icon tiles, then This computer and
    Membranes you control (Linked) or the web interface. The pairing code is Roboto Mono.
  - Import: 860 px column, source cards, Files-page rows with a progress line, options, and
    a glass bottom bar with Cancel and Import N torrents.
  - About: app icon, name and version with Source code and Support on Ko-fi (heart) on the
    right; updates, Built with (licence tags) and Your files.
- **Quick popovers** open from the sidebar's totals instead of Settings, beside the sidebar,
  with no pointer: Download and Upload are one block (highlighted together while open) that
  opens Speed limits (both limits with switch, slider and amount; during scheduled hours the
  scheduled ones and Use normal limits; All speed settings). A bolt after Download or Upload
  says that limit is on. Free space opens Disk space: each drive with its free space and a bar
  (accent = Membrane's torrents, grey = everything else), orange with a note when unfinished
  torrents won't fit, then the biggest torrents on disk (hover: Show in folder, Remove; click:
  Info). Esc or a click outside closes them.
- **Right-click menus** are cards like the popovers (icons from `icons.ts` on every item,
  key hints on the right, arrows and Enter to move, → opens a submenu, Esc closes). On the
  torrent list: a header with the progress ring and status, four tiles for Files, Peers,
  Trackers, Info, then the first action by status (Pause, Resume, Start now, Seed again) and
  Open folder; Torrent settings… (its own limits, stop seeding rule, Pieces in order) and the
  Pieces in order switch; Move to (favourite folders with hearts, Other folder…) and Rename…
  (F2); Check files again, Ask trackers for peers; Copy magnet link (Ctrl C), Save .torrent
  file…; Remove… (Del) in red. With several selected the header is a count tile and the
  items say how many they touch. On the Files page: Open, Show in folder, a Max / High /
  Normal / Skip segmented row with a note, Rename… (F2), Copy path (Ctrl C); folders add
  Expand all / Collapse all; several files keep only the priority row and Copy N paths.
- **Dialogs** (Remove, Rename, Torrent settings) sit on a scrim: an icon tile, title, text,
  the body, and a footer with Enter / Esc hints and the buttons. Remove lists the torrents,
  notes seeding, private trackers and unfinished ones, and has "Also delete the downloaded
  files": ticked, it turns red, says the files are deleted for good (not to the Recycle
  Bin), and the button becomes a red Remove and delete files. Del opens it unticked,
  Shift+Del already ticked.

## Colours

Tokens live in `crates/membrane-app/ui/src/lib/tokens.css`; the shared controls in
`ui/src/lib/controls`. `npm run gallery` (in `crates/membrane-app/ui`) shows every control in
light and dark side by side ([gallery.webp](gallery.webp)).

| Role | Light | Dark |
|---|---|---|
| Window / list | `#FFFFFF` | `#111113` |
| Sidebar | `#F4F4F5` | `#0B0B0C` |
| Top and bottom bars (glass) | `#F4F4F5` at 72 % | `#0B0B0C` at 70 % |
| Cards, dialogs, menus | `#FFFFFF` | `#1A1A1D` |
| Fields, search, segmented | `#F1F1F3` | `#1E1E21` |
| Lines | `#E7E7EA` / `#F0F0F2` | `#232326` / `#1B1B1E` |
| Text / dim / faint | `#18181B` / `#5F6168` / `#7C7E86` | `#ECECEF` / `#A3A3AC` / `#8C8C95` |
| Accent | `#2459D6` | `#5B8CF0` |
| Selected row / icon tile | `#EAF0FD` / `#DCE6FB` | `#16203A` / `#1E2C4C` |
| Upload, seeding, done | `#16A34A` | `#4CC27E` |
| Stalled, stars | `#C2570C` | `#F08A4B` |
| Max priority, destructive | `#DC2626` | `#F87171` |
| High priority | `#D97706` | `#FBBF24` |
| Queued | `#6D28D9` | `#A78BFA` |

List bars (the "Green done" set): downloading `#2563EB` / `#60A5FA`, finished `#22A35A` /
`#2F9E5E`, stuck `#DC2626` / `#F87171`, paused and queued `#B8BAC0` / `#55555D` (light / dark).
