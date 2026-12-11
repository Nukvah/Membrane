# Membrane roadmap

Desktop first: Windows and Debian. Android may come later; macOS is not a target. The memory
budget and how it is checked are in [development.md](development.md#memory).

## Left before v0.1

The app, the packaging and Membrane's own engine are built. Before the first release:

- **Owner's Windows check** of what can only be tried on a desktop: the tray and Pause all,
  close to tray, a magnet link clicked in a browser reaching the running app, Default apps,
  open at login, Private Bytes in the tray, the list's file-type icons, and the window frame
  (drag, Snap with Win+arrows, shadow).
- **The 4K TV**: on Debian the app showed far too small at 300 %, most likely GNOME on X11
  keeping its scale out of `Xft.dpi` (not confirmed). Idle with the window maximized at
  3840×2160 is 37 MB, over the 30 MB budget, all of it the software renderer's pixel buffer.
- **Upload on a real swarm** has never been seen: the test machine's port isn't reachable from
  outside (no UPnP router). Needs a forwarded port.
- **Download in order** on a real swarm: a video should start playing while it downloads.
- **Update check**: notify only, no auto-install, can be turned off.
- **Clean installs**: a clean Windows and a clean Debian machine each install the package, add
  a magnet, download and uninstall cleanly.
- **Release**: tag `v0.1.0` (the owner gives the go first); the Packages workflow drafts the
  release with both files.

Smaller things:
- `make_peer_rx` in the session takes 8 arguments (clippy).
- A torrent stopped by an error (disk full, say) does a full check when resumed: right for
  "files missing", slow for a big torrent after a passing write error.

## Later

- **Engine goal**: beat other torrent engines on how fast the rarest pieces arrive and on total
  finish time under the same speed cap. First a benchmark to compete on: the same made-up swarm
  and cap for Membrane and other clients in containers (like `tools/interop`), timing the first
  copy of each rare piece and the finish.
- RSS feeds and automation.
- Remote control of another Membrane: the detail pane, Move, Rename and the other options.
- Android: a separate UI on the same `membrane-core`, with its own memory budget.

## Open questions

- Code signing: a Windows certificate costs money; without one, users see a SmartScreen
  warning. v0.1 ships unsigned; the options are in
  [packaging/README.md](../packaging/README.md#windows-code-signing).
- Other Linux packages (AppImage, Flatpak) beyond the `.deb`.
