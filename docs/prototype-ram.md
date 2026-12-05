# Prototype memory measurements

First prototype: librqbit 9.1 behind a Slint 1.19 window (software renderer, winit backend) showing
the torrent list. Release build (`lto = "thin"`, stripped), 2 tokio worker threads.

![Torrent list](prototype/list.png)

## Results (Linux x86_64, X11)

| Scenario | Window | RSS | PSS |
|---|---|---|---|
| Idle, no torrents | 1200×560 | 23.3 MB | 19.6 MB |
| 11 torrents (14 GB), 10 downloading at 25 MB/s total | 1200×560 → 1280×720 | 31.3 MB, peak 32.0 MB | 27.6 MB |
| Same 11 torrents after restart (re-checking 10 GB), seeding | 1920×1080 | 33.8 MB | 27.0 MB |
| Same | 2560×1440 | 40.0 MB | 30.2 MB |

RSS is stable over a 10-minute download; no growth was seen once all torrents were live.
The 11th torrent is a public 4.1 GB Linux ISO torrent with no reachable peers, so it holds its
full piece table but stays stalled.

The software renderer keeps a full-window pixel buffer (4 bytes per pixel, shared with the X server),
so memory grows with window size: about 8 MB at 1080p and 15 MB at 1440p. That is why the 1440p
row crosses 40 MB while PSS stays near 30 MB.

## How it was measured

- `MEMBRANE_RSS_LOG=1` prints `VmRSS` and `Pss` (from `/proc/self/smaps_rollup`) every 5 s.
- Peers came from the `local_swarm` example (see the README) on 127.0.0.1, with made-up files.
  The build machine had no route to public peers and IPv6 disabled in the kernel, so this is a
  single-seeder swarm per torrent, not a real internet swarm with dozens of peers each.
- Xvfb at 24-bit colour.

## Caveats and next measurements

- Real swarms open many more connections. Each live peer costs buffers in librqbit, so a run
  against public torrents (50–200 peers) is needed before calling the target safe.
- librqbit 9.1 always opens an IPv6 UDP socket for trackers, so it fails to start on a host booted
  with IPv6 disabled in the kernel. Rare on desktops, but worth reporting upstream.
- uTP asks for a 160 MB socket receive buffer. That is kernel memory, not counted in RSS, and Linux
  caps it at `rmem_max` (warning logged at startup).
- Windows and macOS numbers are still to be taken.

## Ideas if memory gets tight

- A smaller default window, since the pixel buffer grows with window size.
- Lower the per-torrent peer limit (`peer_limit`) for idle seeding torrents.
- One tokio worker thread instead of two.
