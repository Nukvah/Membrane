# Membrane roadmap

Desktop first: Windows and Debian. Android may come later; macOS is not a target. The memory
budget and how it is checked are in [development.md](development.md#memory).

## Now: Shalidor's Insights

v0.1.0 is out (2026-12-12). Until the engine is all Membrane's own, only bug fixes and the
engine rewrite: no new features. The milestone covering most of what is left of librqbit, with
the bench targets for each step, is [engine/shalidors-insights.md](engine/shalidors-insights.md).

## Left over from v0.1

- **Owner's Windows check** of what is not yet confirmed: Default apps, open at login, Private
  Bytes in the tray, the list's file-type icons, and the window frame (drag, Snap with
  Win+arrows, shadow).
- **The 4K TV**: on Debian the app showed far too small at 300 %, most likely GNOME on X11
  keeping its scale out of `Xft.dpi` (not confirmed). Idle with the window maximized at
  3840×2160 is 37 MB, over the 30 MB budget, all of it the software renderer's pixel buffer.
- **Upload on a real swarm** has never been seen: the test machine's port isn't reachable from
  outside (no UPnP router). Needs a forwarded port.
- **Download in order** on a real swarm: a video should start playing while it downloads.

Smaller things:
- `make_peer_rx` in the session takes 8 arguments (clippy).
- A torrent stopped by an error (disk full, say) does a full check when resumed: right for
  "files missing", slow for a big torrent after a passing write error. (Shalidor's Insights,
  step 1.)

## Later

- **DHT and uTP of Membrane's own**: the milestone after Shalidor's Insights.
- BitTorrent v2 and the redesign waves, once the engine is Membrane's own.
- RSS feeds and automation.
- Remote control of another Membrane: the detail pane, Move, Rename and the other options.
- Android: a separate UI on the same `membrane-core`, with its own memory budget.

## Open questions

- Code signing: a Windows certificate costs money; without one, users see a SmartScreen
  warning. v0.1 ships unsigned; the options are in
  [packaging/README.md](../packaging/README.md#windows-code-signing).
- Other Linux packages (AppImage, Flatpak) beyond the `.deb`.
