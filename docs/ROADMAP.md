# Membrane roadmap

Desktop first: Windows and Debian (Linux) are the targets. Android comes later. macOS is not a target.
Each milestone ends with a release build that passes its
exit criteria, including a RAM check. Milestones go in order; a later one starts only when the one
before it is done.

## Memory budget

| Scenario | Limit |
|---|---|
| Idle, no torrents, default window | under 30 MB |
| Light use: up to 10 torrents, seeding or slow, under 50 live peers in total | under 40 MB |
| Load: 2 torrents, about 200 live peers, 2 MB/s down | at most half of qBittorrent on the same torrents (about 65 MB, since qBittorrent used 130 MB) |

Numbers are Private Bytes on Windows and PSS on Linux. Working Set and RSS are noted too, but they
include shared system libraries.

## How every RAM check is run

1. **Idle**: start with no torrents, wait 2 minutes, read memory.
2. **Local swarm**: `local_swarm` with 10 made-up torrents at 25 MB/s, 10 minutes (no internet traffic).
3. **Real swarm**: 2 public Linux ISO torrents, download capped at 2 MB/s and upload at 0.5 MB/s,
   30 minutes, stopped before 1.5 GB has been downloaded. Memory must stop growing: less than
   1 MB of change over the last 10 minutes.
4. Record the numbers in `docs/ram/` (one file per milestone) with the window size and OS.

The owner's internet has a monthly data cap, so real-swarm runs stay at one per milestone unless a
fix needs checking, and never more than 1.5 GB each. Everything else uses the local swarm.

---

## M0 · Prototype (done)

librqbit core wrapped in `membrane-core`, Slint software renderer window with the live torrent list,
100 peers per torrent, RAM measured on Linux and Windows.

## M1 · Memory under real swarms

The prototype passes idle and local tests but grew to 58 MB Private Bytes with about 200 peers and had
not levelled off. This comes first, because every later milestone builds on the engine.

Scope
- Session-wide connection limit of 500 (librqbit only limits per torrent), enforced in `membrane-core`.
- Find where memory per peer goes (heap profile with `dhat` or `heaptrack` on the local swarm with
  many simulated peers) and cut it: buffer sizes, per-peer queues, "seen" peer list growth.
- Local swarm example able to simulate 200+ peers, so most of this work needs no internet.
- Upstream issues or patches to librqbit where the fix belongs there (IPv6 socket at startup,
  connection cap, memory per peer).

Exit criteria
- 500 total connections hold across 5 torrents in the local swarm.
- Real-swarm check: memory flat over the last 10 minutes and inside the load budget on Windows.
- Idle and light-use checks inside budget on Windows and Debian.

## M2 · Daily use: add, pause, resume, remove, keep across restarts

Scope
- Add torrent dialog from the design: magnet, URL or `.torrent` file, file tree with checkboxes,
  save folder picker, free space, "Start right away", "Download in order".
- Drag and drop of `.torrent` files and magnet text onto the window; paste a magnet with Ctrl/Cmd+V.
- Pause, resume and remove (with "also delete files") for one or many selected torrents.
- Filter chips (All, Downloading, Seeding, Paused, Errors) with counts, search box, sorting by column.
- Header: global down/up speed pills and free disk space.
- Session persistence: torrents, their state and fast resume survive a restart without a full recheck.
- Error states shown on the row (disk full, folder missing, tracker errors).

Exit criteria
- A torrent can be added, paused, resumed and removed using only the UI, on Windows and Debian.
- After quitting mid-download and starting again, every torrent comes back in the same state within
  5 seconds and without rechecking finished data.
- Light-use check inside budget with 10 torrents loaded from the saved session.

## M3 · Detail bubble: Overview, Trackers, Peers, Files

Scope
- Bottom bubble with segmented tabs that follow the list selection.
- **Overview**: 60-second down/up speed chart, pieces island (live swarm dots + rarity bars,
  fixed 42×7 cells), and the stats row (downloaded, uploaded/ratio, time left, availability,
  save folder, info hash with copy).
- **Trackers**: tracker table with status and next announce, DHT / PEX / LSD cards, add tracker.
- **Peers**: table with bundled flag images, client, progress, speeds, transport; country filter chips.
  Needs an offline IP-to-country table bundled with the app (pick one with a licence that allows it).
- **Files**: tree with checkboxes, progress, priority (High / Normal / Skip) wired to the engine.
- Tables use `ListView` so only visible rows exist; charts redraw at 1 Hz at most.

Exit criteria
- Each tab matches its mockup in `docs/design/mockups` closely enough that the owner signs off.
- Skipping a file in the Files tab stops it downloading.
- Real-swarm check with the Peers tab open the whole time: still inside the load budget.
  The country table adds at most 3 MB.

## M4 · Settings and data cap

Scope
- Settings window from the design, Speed & data first, then General and About.
- Config file in the usual place for each system; changes apply right away.
- Download and upload limits, scheduled alternative limits, connection limits
  (per torrent, total, active downloads with a queue).
- Monthly data cap: usage counted and saved per day, resets on the 1st, 80 % warning,
  action at the cap (Pause all / Slow to 1 MB/s / Only notify), "Count uploads" option.
- Seeding rules (stop at ratio or after N days, then pause or remove).
- Network: listening port with open/closed check, UPnP, DHT/PEX/LSD switches. Encryption shown as
  not available.
- About: versions, licences (librqbit Apache-2.0, Funnel Sans and Roboto Mono OFL) and the "Made with Slint" credit.

Exit criteria
- Every setting in the two settings mockups works and survives a restart.
- Data cap tested with a small cap (for example 200 MB) on the local swarm: the chosen action
  fires at the cap and usage counts match the bytes actually sent and received within 1 %.
- Idle check inside budget with the settings window open and closed.

## M5 · Desktop integration

Scope
- Single instance: opening a magnet link or `.torrent` while Membrane runs hands it to the open window.
- Register as handler for `magnet:` links and `.torrent` files on each system.
- Close to tray / menu bar icon with speeds, pause all, quit.
- Open at login, notification when a download finishes.
- HiDPI and window size/position remembered; check memory at 150 % and 200 % scaling, since the
  software renderer's pixel buffer grows with the window.

Exit criteria
- Clicking a magnet link in a browser adds it to the running app on Windows and Debian.
- Idle in tray (window closed) is under 25 MB, since the pixel buffer can be released.
- Light-use check inside budget at 150 % scaling.

Progress (PR 13): single instance per state folder with hand-over of links and files; "Use
Membrane" in Settings › General registers the magnet and .torrent handler; tray icon with speeds,
Show, Pause all, Resume all and Quit; Close to tray; open at login starts in the tray; window
size remembered; a hidden or minimized window gives back its pixel buffer. Linux numbers in
`docs/ram/m5.md`: tray 25.0 MB PSS, light use at 150 % 35.7 MB. Left for the owner's Windows
check: the tray, Default apps hand-over, a real browser click, Private Bytes in the tray.

## M6 · Packaging and first release (v0.1)

Scope
- GitHub Actions: build and test on Windows and Linux for every pull request.
- Release builds: Windows installer (NSIS, per user) and a Debian `.deb`; AppImage or Flatpak
  later if wanted.
- Licence files shipped with the app; third-party licence list generated from `Cargo.lock`.
- Update check (notify only, no auto-install) that can be turned off.
- README with install steps and screenshots.

Exit criteria
- A clean Windows and a clean Debian machine each install the package, add a magnet,
  download, and uninstall cleanly.
- Full RAM check (idle, local swarm, real swarm) on Windows and Debian recorded in `docs/ram/v0.1.md`.
- Tagged `v0.1.0` release with the packages attached.

## Later

- Statistics page and RSS/automation (both have a rail button in the design).
- Dark theme.
- Encryption (MSE/PE), if librqbit gains it or it can be contributed upstream.
- Android: a separate UI on the same `membrane-core`, with its own memory budget.
- Remote control is in (Settings › Remote): the web interface and Linked both ways. Later:
  the detail pane, Move, Rename and the other options for another Membrane's torrents.

## Open questions

- Code signing: a Windows signing certificate costs money; without one, users see a SmartScreen
  warning. v0.1 ships unsigned; the options are in [packaging/README.md](../packaging/README.md#windows-code-signing).
- Whether other Linux packages (AppImage, Flatpak) are wanted beyond the `.deb` (not for v0.1).
- Whether the add dialog should also open for torrents added from a browser, or add them straight away.
