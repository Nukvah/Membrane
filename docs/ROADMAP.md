# Roadmap

Desktop first: Windows and Debian. Android may come later; macOS is not a target.

## Where things stand (0.5.1)

| Release | What it brought |
|---|---|
| 0.1.x | The first releases: Windows installer, `.deb`, signed apt repository, in-app updater, import from qBittorrent and Transmission. |
| 0.2.x | The app moved to Tauri and Svelte: every page redrawn in light and dark, sorting and filters, right-click menus, Max priority, swarm map, piece map, Statistics with the data cap, Welcome page. |
| 0.3.0 | Membrane's own DHT (IPv4 and IPv6, BEP 32 and 42) and uTP with LEDBAT on one UDP port, hole punching over uTP (BEP 55). |
| 0.4.0 | Web seeds (BEP 19 and 17), files you already have (BEP 38), DHT scrape (BEP 33), tracker fixes, and Membrane's own peer connection, trackers, metadata fetch, peer exchange and session. |
| 0.5.0 | BitTorrent v2 (BEP 52): v2-only and hybrid torrents from files and `btmh` magnet links, Merkle-tree piece checks, piece layers from peers, both info hashes on trackers and the DHT, v2 and hybrid in Create torrent, the version and both hashes in the app, v2 and hybrid swarms on the bench. |
| 0.5.1 | RSS and Atom feeds with download rules, watched folders, a faster start, faster huge torrents, less memory in the app, and a security audit of everything strangers can send, remote access, the updater and saved state. |

The engine is now entirely Membrane's own code, under MIT or Apache-2.0: no librqbit is left,
so the engine rewrite is done and new features are open again. How the engine is built and
how a change is judged: [engine/README.md](engine/README.md).

## Next: 0.6.0, features and seedbox scale

0.6.0 opens features again, and the engine gets ready for seedboxes: thousands to hundreds of
thousands of torrents, mostly seeding, on one machine. Membrane must keep its low memory per
torrent (the bench's 40-torrent run peaks at 14 MiB) while the library grows.

Hydranos, a Rust client built for a million seeds on one box, was benched against Membrane in
December 2026 (one seed, each scenario). Membrane finished first in every scenario and used 5
to 10 times less memory per active download (Hydranos: 44 to 86 MiB for one torrent, 75 MiB
for 40; Membrane: 7 to 14 MiB). Its low cost per torrent holds only for seeds at rest, about
7 KiB each. What it does better, and is worth learning from:

- **Announce scheduling for a big library**: a queue ordered by each torrent's due time, a
  cap on announces in flight per tracker host that drops when that tracker answers slowly
  (sending more to a slow tracker made it slower), `min interval` and BEP 31 `retry in`
  kept per tracker, and a catch-up after start that spreads the whole library out instead
  of announcing it all at once. Goal: no torrent past its announce deadline on a tracker
  that answers promptly.
- **Small state for seeds at rest**: a complete torrent that no peer is talking to keeps no
  piece hashes, no per-piece state and no open files, only what trackers and an incoming
  handshake need; the rest is loaded when a peer asks. Measure bytes per idle seed at
  1,000, 10,000 and 100,000 torrents, and set a budget for it.
- **Start-up of a big library**: load resume data without hashing anything, start the
  listener and announces before every torrent is loaded, and never block the UI.
- **Serving from a read cache**: read 128 KiB around a requested 16 KiB block once and keep
  it briefly, so the next requests of that slice come from memory; one memory cap for the
  whole session. Send without copying where the OS allows it (no encryption in Membrane).
- **CPU**: Hydranos used about half of Membrane's CPU time on the same downloads (rare 0.9
  against 1.9 s, mixed 1.2 against 2.9 s, 40 torrents 3.0 against 5.5 s). Profile the
  download loop (timers waking idle peers are a first suspect) and add CPU to the bench gate.
- **Tracker conformance written down**: each rule Membrane follows on the wire (session
  counters, events, `min interval`, tiers, private torrents) listed with the test that
  checks it, and an interop run against an open-source tracker.

New bench scenarios to judge it: a big library at rest (memory per seed, start-up time, CPU
while idle), announce load against a made-up slow tracker, and many seeds serving at once.

## Left to confirm

- **Windows checks** from the owner of what has not been confirmed on a real machine since the
  move to Tauri: Default apps, open at login, the window frame (drag, Snap with Win+arrows,
  shadow), memory in the tray.
- **The 4K TV** at 300 %: scaling and idle memory, measured again on the Tauri window.
- **Upload on a real swarm** has never been seen from outside: the test line is behind CGNAT.
  Hole punching helps; a forwarded port would show the rest.
- **Download in order** on a real swarm: a video should start playing while it downloads.

## Later

- Remote control of another Membrane.
- Android: a separate UI on the same `membrane-core`, with its own memory budget.

## Open questions

- Code signing: a Windows certificate costs money; without one, users see a SmartScreen
  warning. Releases ship unsigned for now.
- Other Linux packages (AppImage, Flatpak) beyond the `.deb`.
