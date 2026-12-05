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

## Real swarms on Windows 11

Two public Linux ISO torrents (795 MB and 6.3 GB), 10 minutes, download capped at 2 MB/s and
upload at 0.5 MB/s, default window 1216×599, Windows 11 Pro, 100% scaling. Sampled every 15 s.

| Time | Working Set | Private Bytes |
|---|---|---|
| 15 s | 58.9 MB | 33.9 MB |
| 4–6 min | 73–76 MB | 50–52 MB |
| 9–10 min | 80–82 MB | 56–58 MB |
| Peak | 81.9 MB | 58.1 MB |

Near the end the torrents had 88 and 113 live peers (about 1,960 seen each). Memory had not levelled
off: it rose about 1.5 MB per minute in the second half. This is well over the 40 MB target, and the
peer count is the clear difference from the local run. Working Set on Windows also counts shared
system DLLs, so Private Bytes is the closer comparison to Linux PSS.

## Target (decided 2026-12-05)

- Under 40 MB idle or with light use.
- Under load, use at most half of what qBittorrent uses for the same torrents. For reference,
  qBittorrent went from 30 MB idle to 130 MB on the same 6.3 GB ISO at a 2 MB/s cap.
- Connection defaults follow qBittorrent: 100 peers per torrent (set in this PR) and
  500 in total. librqbit has no session-wide connection cap yet, so the 500 total is still to do.

## How it was measured

- `MEMBRANE_RSS_LOG=1` prints `VmRSS` and `Pss` (from `/proc/self/smaps_rollup`) every 5 s.
- Peers came from the `local_swarm` example (see the README) on 127.0.0.1, with made-up files.
  The build machine had no route to public peers and IPv6 disabled in the kernel, so this is a
  single-seeder swarm per torrent, not a real internet swarm with dozens of peers each.
- Xvfb at 24-bit colour.

## Caveats and next measurements

- Real swarms open many more connections, and memory grows with them (see the Windows run).
  A longer run is needed to see where growth stops.
- librqbit 9.1 always opens an IPv6 UDP socket for trackers, so it fails to start on a host booted
  with IPv6 disabled in the kernel. Rare on desktops, but worth reporting upstream.
- uTP asks for a 160 MB socket receive buffer. That is kernel memory, not counted in RSS, and Linux
  caps it at `rmem_max` (warning logged at startup).
- macOS numbers are still to be taken.

## Ideas if memory gets tight

- A smaller default window, since the pixel buffer grows with window size.
- Lower the peer limit for idle seeding torrents.
- One tokio worker thread instead of two.
