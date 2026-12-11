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

Real-swarm traffic is limited to 30 GB per day in total. Up to M6 a real-swarm RAM check stays at
1.5 GB per run; M7 uses the larger allowance for its real-swarm runs. Everything that can be tested
without the internet uses the local swarm.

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

## M7 · Our own engine, one part at a time

The engine is librqbit 9.1.0 with about 25 Membrane changes on top (`vendor/README.md`). M7 replaces
it part by part with Membrane's own code, until librqbit's main crate is gone. There is always one
engine: each stage swaps one part behind the interface it already has, so `membrane-core` and the
app don't change, and the old code is deleted when the stage ends. Stages go in order; a stage
starts only when the one before it passes its exit criteria.

Why: the per-peer memory under load (in the M1 profile 13.4 MB of a 28 MB peak was per-peer task
state, buffers and channels), limits and counters designed in rather than patched on, encryption,
and no waiting on upstream or rebasing our changes onto a newer librqbit.

Not rewritten: bencode, `.torrent` parsing and the peer-protocol message types (no gain), and DHT,
uTP, UPnP and LSD. Those are separate, self-contained crates that Membrane has never had to patch;
they stay as ordinary dependencies unless one gets in the way.

For every stage
- Parts not yet replaced keep running on the vendored librqbit; the vendored copy shrinks stage
  by stage.
- Local swarm and `soak` pass before and after; the existing tests in `membrane-core` still pass.
- Interop swarm (new in M7.0): the local swarm plus other clients (for example qBittorrent and
  Transmission) running in containers, so most compatibility bugs show up without internet traffic.
- One real-swarm run on public Linux ISO torrents, within the daily allowance, with memory flat
  over the last 10 minutes and inside the load budget.

### M7.0 · Test bed

Scope
- Interop swarm: a script that starts the other clients in containers with made-up torrents, seeds
  to and downloads from Membrane, and checks the files.
- A baseline: speed, memory and counted bytes for the current engine on the local, interop and real
  swarm, recorded in `docs/ram/m7.md`. Every later stage compares against it.

Exit criteria
- The interop swarm runs with one command on Linux and finishes in under 10 minutes.
- Baseline numbers recorded.

Progress: `tools/interop/interop.py` (qBittorrent and Transmission in Docker, all transfers pass,
about 1 minute) and `tools/interop/baseline.py` (speed, cap, load); real-swarm baseline on
Windows 11 (peak 29.3 MB Private Bytes, flat). Numbers in `docs/ram/m7.md`. Left: why the
real-swarm run uploaded nothing (most likely no incoming connections).

### M7.1 · Storage and files

Scope
- Membrane's own storage: opening files only while used, renames, pre-allocation, missing and
  changed files, re-check, resume data. Most of it is already Membrane code inside the vendored
  `storage/` and `file_ops.rs`.

Exit criteria
- `file_access` tests pass; quitting mid-download and starting again resumes without a re-check.
- On Windows another program can open a finished file while Membrane runs.

Progress: part 1 done, the file storage is Membrane's own (`crates/membrane-engine`), plugged in
through librqbit's storage traits. Part 2 done, the start-up check (files present, spot check of
saved progress, full check) is Membrane's own too, behind a new `TorrentChecker` trait. Part 3
done: librqbit's file storage and its own start-up check are deleted, so a session needs
Membrane's (the examples use them too). The fast-resume bitfield file stays with session
persistence (M7.5).

Done. Exit criteria: `tests/file_access.rs` (another program opens a seeding file, nothing holds a
paused one) and `tests/resume_mid_download.rs` (quit at a third, start again with no peer: the
progress is all there from the saved state, then it finishes with the right bytes) run on Windows
and Linux in CI; `tests/start_check.rs` covers changed and missing files.

### M7.2 · Speed limits and byte counting

Scope
- One place that limits and counts every byte: session and per-torrent caps, alternative limits,
  the data cap and Statistics all read the same counters.

Exit criteria
- A 600 KB/s cap stays under 630 KB/s as a 5-second average on the local and real swarm.
- Data-cap counts match the bytes sent and received within 1 %.

Progress: speed caps and byte counts are Membrane's own (`crates/membrane-engine/src/traffic.rs`),
behind a new `Traffic` interface in librqbit. One meter for the session and one per torrent; the
global caps, scheduled and slow-mode caps, per-torrent caps, the data cap and Statistics all go
through them. Local: `tests/speed_cap.rs` (600 KiB/s cap down and up: worst 5-second average
601–611 KiB/s, counts equal to the file size on both ends). Left: the real-swarm check of the
cap, with the next Windows run.

### M7.3 · Piece picker

Scope
- Membrane's own piece and block picker: rarest first, file priorities and Skip, download in
  order with take-over from slow peers, keeping written blocks of a piece that goes back to the
  queue, endgame.

Exit criteria
- `in_order` tests pass; a video starts playing while it downloads in order on the real swarm.
- Counted bytes not in verified pieces stay under 5 % on the local swarm paused every 3 s.

Progress: part 1 done, picking moved to `crates/membrane-engine/src/picker.rs` behind a new
`PiecePicker` interface, with librqbit's order unchanged (files by priority, each file's first
and last piece first, in-order mode with take-over, pieces taken over from slow peers). Its
tests run now. Part 2 done: rarest first (librqbit had none), within groups (each file to fetch
first, then the rest), pieces 8 or more peers have staying in file order. Part 3: the exit
criteria as tests, `tests/picker_swarm.rs`: paused every 3 s, 0.1–0.3 % of counted bytes not
in verified pieces; a seeder 32 KiB/s slow next to a fast one doesn't hold up the end. Left:
watching a video while it downloads in order on the real swarm, with the next Windows run.

### M7.4 · Peer connections

Scope
- Membrane's own peer connections: handshake, wire protocol, choking and unchoking, request
  pipelining, fast extension, extension handshake, session-wide and per-torrent peer limits, the
  retry queue and peer list limits from M1.
- Shared buffer pool instead of a task with its own buffers per peer.
- Encryption (MSE/PE): off, allowed or required; the Network setting stops saying "not available".
- Peers tab and detail data (client, transport, source, pieces) from the new code.

Exit criteria
- Interop swarm passes with encryption off, allowed and required.
- Load check (2 torrents, about 200 live peers, 2 MB/s down) at least 5 MB lower than the M7.0
  baseline, and memory flat on the real swarm.
- Download speed on the real swarm no lower than the baseline.

Progress: part 1 done, message buffers are shared: a connection holds one only while it writes
a message or reads one that isn't whole yet. Load check 29.6 MB peak against 38.3 MB for main
in the same session (35.5 MB in the M7.0 baseline), flat, same speed. Part 2 done, choking:
tit-for-tat with optimistic unchoke, upload slots that grow while peers take their share
(at least 4), and one idle peer a minute dropped when the torrent is full and others wait.
Load check 19.9 MB peak against 32.6 MB for M7.3's main in the same session, flat, same speed and
download. Part 3 done, encryption (MSE/PE, what qBittorrent and Transmission speak): off,
allowed (the default: the handshake hidden, the data encrypted only when the peer insists, as
libtorrent does) or required (all data RC4), in Settings › Network. Interop passes with all
three; all 9 pairs of settings tested between two sessions. Load check 20.6 MB against
19.8 MB for main, same speed with allowed (2 GB in 4 to 5 s; 8 to 9 s with required). Part 4
done, the connection code itself is Membrane's (`membrane-engine`'s `wire`): connecting, the
handshakes (encrypted or not), reading and writing messages, keep-alives, timeouts and the
shared buffers, behind a `PeerWire` seam; librqbit keeps what the messages mean. Load check
17.0 MB against 20.4 MB for main in the same session, same speed and download. Part 4b done,
the fast extension (BEP 6, which qBittorrent and Transmission speak): "have all" / "have none"
instead of the bitfield, a reject for a request we won't serve instead of silence, and a
rejected piece goes back to the queue at once. Interop passes with all three encryption
settings; load check 14.8 MB PSS against 14.5 MB for main in the same session (within
noise), same speed and download. Part 5 done, the Peers tab's data comes from the connection
code: the client named from the peer id when a peer sends no name (it showed as "Unknown"),
and each peer's encryption next to its transport ("encrypted", or "hidden" when only the
handshake is). Load check 15.8 MB PSS against
16.7 MB for main in the same session (within noise), same speed and download. On the real swarm on Windows
11: 20.3 MB peak Private Bytes against 29.3 MB for M7.0, flat, the 2 MB/s cap held; nothing
uploaded there, because the port isn't reachable from outside (no UPnP router) and the peers
Membrane reaches are 93 % seeders, not an engine fault. M7.4's exit criteria are met.

### M7.5 · Session and torrent state

Scope
- Membrane's own session: adding from magnet (metadata from peers), trackers (with the tracker
  report), PEX, saving and restoring the session, pause, resume and remove.
- librqbit's main crate and `librqbit-tracker-comms` leave the workspace; DHT, uTP, UPnP and LSD
  stay as published crates.

Exit criteria
- Everything in M2 to M5 exit criteria still holds.
- Full RAM check (idle, local swarm, real swarm) on Windows and Debian recorded in `docs/ram/m7.md`.
- `vendor/librqbit` and `vendor/librqbit-tracker-comms` deleted.

Progress: part 1 done, the tracker code is Membrane's (`membrane-engine`'s `tracker`): HTTP and
UDP announces and the Trackers tab report, behind a `Trackers` seam; `librqbit-tracker-comms` is
deleted. Each tracker now gets "started" once, "completed" when the download finishes and
"stopped" when the torrent is paused or removed (librqbit sent "started" on every UDP announce
and never the other two), and HTTP trackers are asked at their "interval", not their shorter
"min interval". Interop passes with all three encryption settings (the clients find each other
only through a tracker); a new test downloads through a tracker alone. Load check 16.1 MB PSS
against 15.9 MB for main in the same session (within noise), same speed and download. Real
trackers get checked with the next Windows run.
Part 2 done, magnet links' metadata and peer exchange are Membrane's (`membrane-engine`'s
`exchange`), behind two seams. Fixed on the way: addresses on our own network are no longer
sent to peers on the internet, a peer list's dropped peers are no longer tried as new ones, a
peer that never sends the metadata is given up after a minute, and the metadata buffer grows as
pieces arrive instead of taking the size the peer claims up front. A new test downloads from a
magnet link given only one slow peer, finding the seeder through peer exchange. Load check
16.0 MB PSS against 15.8 MB for main in the same session (within noise), same speed and
download; interop passes with all three encryption settings.
Part 3: what is left of librqbit moves into `membrane-engine` as Membrane's own code, then gets
trimmed and read for bugs, area by area. Step 1 done: about 4,900 lines Membrane never built are
deleted (HTTP API, Postgres store, web UI build, librqbit's own tests). Step 2 done: the rest moved
into `membrane-engine` (`bt`), `vendor/librqbit` is deleted and nothing depends on the `librqbit`
crate any more; no change in behaviour. All tests pass, interop passes with all three encryption
settings, and speed and the load check match main (16.5 MB PSS against 16.3 MB, within noise). Step
3a done: the features nobody turned on are deleted with their code (about 330 lines), no behaviour
change. Step 3b done: the peer list read, one bug fixed (a peer that connected to us while queued
was dialed anyway, with a false "bug" error). Step 3c done: the download loop read and file
streaming deleted (Membrane has no player); eight bugs fixed, each with a test: the rest of a piece
taken back from a peer was still requested from it, a pause during a piece's hash check stalled the
torrent short of 100 % until restart, a file deselected and selected again while downloading lost
its piece, deselected files were downloaded anyway when their peer left, interest was sent to peers
with nothing we need, blocks at a file boundary reopened the file before it, and Create torrent
wrote an extra hash for whole pieces and dropped the last one when the last file was empty. Step 3d
done: starting, pausing, resuming and errors read; three bugs fixed, each with a test: a piece that
couldn't be read back for its hash check was lost and the torrent never finished (it now stops with
an error, as on a failed write), Resume during a paused torrent's file check was dropped, and Pause
during a check left the torrent on "Checking" with no way to resume it. Step 3e done: saving and
restoring the session read, unused error kinds deleted; four bugs fixed, each with a test: a
damaged `session.json` (a power cut while saving; it wasn't synced before replacing the old one)
stopped the app from starting, a torrent removed while its details were being saved came back on
the next start, a torrent whose `.torrent` file was gone held up the start until peers sent its
details (possibly forever), and one whose `.torrent` file was damaged vanished from the list. Step
3 is done. Left from it: 9 clippy warnings in `bt` (a cast in `trackers.rs`, `make_peer_rx` in
`session.rs` with 8 arguments, `Default::default()` for unit structs in the `storage/mod.rs`
tests); a torrent stopped by an error (disk full, say) does a full check when resumed, which is
on purpose for "files missing" but slow for a big torrent after a passing write error.
Part 4: Membrane's own session and persistence in place of `bt`'s, in three steps. 4a, the torrent
store: done, below. 4b: Move and Rename change the torrent in place instead of taking it out of
the session and adding it back (a skip or tracker change made just before then can be lost, and
the row briefly shows 0 %). 4c: the session itself (`bt/session.rs`) becomes Membrane's own module
outside `bt`, split by job (start-up and listening, adding, removing), with what Membrane never
uses deleted (SOCKS proxy, block and allow lists from a URL, binding to a network device). Then
part 5, the full RAM check on Windows and Debian. Real trackers, magnet links and peer exchange on
real swarms get checked with the next Windows run.
Step 4a done: Membrane's torrent store (`membrane-engine`'s `store`) keeps the list in one
`torrents.json` in the state folder: each torrent's folder, files to download, paused or not,
trackers, download order, high-priority files and renamed files, with its `.torrent` and `.bitv`
files beside it as before. It replaces librqbit's `session.json` and the three files
`membrane-core` kept next to it (`renames.txt`, `priorities.txt`, `sequential.txt`); a state
folder from an older Membrane is moved over on the first start and those files are deleted.
Fixed on the way: high priorities of a removed torrent were kept and came back when the same
torrent was added again.
Step 4b done: Move and Rename change the torrent in place (`Session::membrane_change_files`):
it is paused while its files move, keeps its place in the list, its progress and everything set
on it, and a running one carries on. They took it out of the session and added it back, so a
skip made just before a rename was lost (new test in `tests/torrent_store.rs`), the row briefly
showed "Checking" and 0 %, and the torrent's upload count started from zero. A torrent still
checking its files can't be moved; one with an error can (it opens the files in the new place
when resumed).
Step 4c done: the session is Membrane's own module (`membrane-engine`'s `session`), out of `bt`
and split by job: starting (listeners, DHT, local discovery, UPnP, the saved torrents), adding,
removing, changing torrents (pause, resume, recheck, trackers, files, Move and Rename), where
peers come from, and peers that connect to us. Deleted with it, all never used by Membrane: the
SOCKS proxy, block and allow lists loaded from a URL, binding to one network device, picking files
by a regex, a sub-folder option, and adding from a command-line argument or standard input
(570 lines fewer in all, and the `tokio-socks` and `regex` dependencies gone). No change in behaviour.
Part 4 is done. Left from it: `make_peer_rx` still takes 8 arguments (clippy).
Part 5, the full RAM check (`docs/ram/m7.md`): idle 8.9 MB on Windows and 25 MB PSS on Linux, the
local swarm 18.4 and 34.9 MB, the Windows real swarm 33.2 MB at peak, all inside the budget. The
real swarm isn't flat over its last 10 minutes (+2.7 MB): freed memory from many short peer
connections that the allocator keeps (about 0.7 KB per new peer, reproduced on localhost; the live
heap stays under 8 MB). Fixed: the peer list rebuilt its table for addresses it already knew, and
freed memory now goes back to the system once a minute; the real swarm again had no steady climb
(+1.3 MB end to end over its last 10 minutes, down and back up). Left: idle with the window
maximized at 3840×2160 is 37 MB, over budget, all of it the pixel buffer.

## Later

- Engine goal: beat other torrent engines on how fast the rarest pieces arrive and on total
  finish time under the same speed cap. First a benchmark to compete on: the same made-up swarm
  and cap for Membrane and other clients in containers (like `tools/interop`), timing the first
  copy of each rare piece and the finish.
- Statistics page and RSS/automation (both have a rail button in the design).
- Dark theme.
- Android: a separate UI on the same `membrane-core`, with its own memory budget.
- Remote control is in (Settings › Remote): the web interface and Linked both ways. Later:
  the detail pane, Move, Rename and the other options for another Membrane's torrents.

## Open questions

- Code signing: a Windows signing certificate costs money; without one, users see a SmartScreen
  warning. v0.1 ships unsigned; the options are in [packaging/README.md](../packaging/README.md#windows-code-signing).
- Whether other Linux packages (AppImage, Flatpak) are wanted beyond the `.deb` (not for v0.1).
- Whether the add dialog should also open for torrents added from a browser, or add them straight away.
