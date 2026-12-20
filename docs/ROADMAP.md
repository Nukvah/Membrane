# Roadmap

Desktop first: Windows and Debian. Android may come later; macOS is not a target.

## Where things stand (0.4.0)

| Release | What it brought |
|---|---|
| 0.1.x | The first releases: Windows installer, `.deb`, signed apt repository, in-app updater, import from qBittorrent and Transmission. |
| 0.2.x | The app moved to Tauri and Svelte: every page redrawn in light and dark, sorting and filters, right-click menus, Max priority, swarm map, piece map, Statistics with the data cap, Welcome page. |
| 0.3.0 | Membrane's own DHT (IPv4 and IPv6, BEP 32 and 42) and uTP with LEDBAT on one UDP port, hole punching over uTP (BEP 55). |
| 0.4.0 | Web seeds (BEP 19 and 17), files you already have (BEP 38), DHT scrape (BEP 33), tracker fixes, and Membrane's own peer connection, trackers, metadata fetch, peer exchange and session. |

The engine is now entirely Membrane's own code, under MIT or Apache-2.0: no librqbit is left,
so the engine rewrite is done and new features are open again. How the engine is built and
how a change is judged: [engine/README.md](engine/README.md).

## Next: 0.5.0, BitTorrent v2

0.5.0 is about BitTorrent v2 (BEP 52) and nothing else. The goal: Membrane downloads, seeds
and creates v2 and hybrid torrents as well as it does v1 ones, with no step back on the bench
or in memory for v1.

What it takes:

- **Reading v2 metadata**: the `file tree`, `meta version` 2, `piece length` with files
  aligned to pieces, and the `piece layers` (per-file Merkle trees over 16 KiB blocks, SHA-256).
  The SHA-256 info hash, truncated to 20 bytes where the wire, trackers and DHT expect 20.
- **Hybrid torrents** (v1 and v2 in one): both info hashes, both sets of hashes checked
  against each other, pad files (BEP 47) laid out the same way for both.
- **Magnet links** with `xt=urn:btmh:` (alone or next to `urn:btih:`): today a v2-only link is
  refused. Metadata fetch (BEP 9) for v2 info dicts, which carry no piece layers.
- **Wire**: the v2 bit in the handshake, upgrading a hybrid connection to v2, and the hash
  messages (hash request, hashes, hash reject) to fetch piece layers from peers.
- **Checking pieces by Merkle tree**: a bad block is found down to 16 KiB instead of a whole
  piece, so a bad peer is caught sooner and less is downloaded again. Resume data and the
  start-up check keep what they need of the trees.
- **Trackers and DHT**: announce under both hashes for hybrids, the truncated hash for v2.
- **Files you already have**: v2 gives every file its own root hash, so a file shared by two
  torrents can be found without guessing (ties in with BEP 38).
- **Creating torrents**: Create torrent makes v1, v2 or hybrid (hybrid by default), and Export
  keeps the piece layers.
- **The app**: show which version a torrent is, both hashes on the Info page, and copy either
  magnet link.
- **Bench and interop**: v2 and hybrid swarms in `tools/swarmbench`, and qBittorrent
  (libtorrent 2.x) in `tools/interop` downloading from and seeding to Membrane over v2.
- **Memory**: piece layers cost 32 bytes per 16 KiB block for a whole torrent's worth of
  leaves if kept; keep only what is needed and stay inside the budget.

A real-swarm test on a v2 or hybrid torrent closes the milestone (small, asked for first).

## Left to confirm

- **Windows checks** from the owner of what has not been confirmed on a real machine since the
  move to Tauri: Default apps, open at login, the window frame (drag, Snap with Win+arrows,
  shadow), memory in the tray.
- **The 4K TV** at 300 %: scaling and idle memory, measured again on the Tauri window.
- **Upload on a real swarm** has never been seen from outside: the test line is behind CGNAT.
  Hole punching helps; a forwarded port would show the rest.
- **Download in order** on a real swarm: a video should start playing while it downloads.

## Later

- RSS feeds and automation.
- Remote control of another Membrane.
- Android: a separate UI on the same `membrane-core`, with its own memory budget.

## Open questions

- Code signing: a Windows certificate costs money; without one, users see a SmartScreen
  warning. Releases ship unsigned for now.
- Other Linux packages (AppImage, Flatpak) beyond the `.deb`.
