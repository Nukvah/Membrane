# The engine race

Goal: finish a torrent sooner than other engines (libtorrent, anacrolix, rtorrent, aria2)
under the same speed cap, and get the rarest pieces before the few peers that have them leave.

## The benchmark: `tools/swarmbench`

A made-up swarm on localhost, so no internet traffic. `swarmbench` makes a torrent from a seed
(nothing stored, every byte comes from its offset), runs a tracker and one peer per scenario
peer on 127.0.1.x. Peers only upload, each at its own speed and round trip, and all together at
most the scenario's line speed: the cap is the swarm's, the same for every client. Peers join
and leave on the scenario's clock, which starts at the client's first handshake. The peers
connect to the client (Transmission won't connect to loopback addresses).

The swarm itself measures, whatever the client: when each piece's last block went out and
when the client announced it had the piece (HAVE, to a "watcher" peer that has nothing).

`bench.py` races the clients, each with its own defaults except: no DHT, peer exchange, local
discovery or port mapping, no uTP, encryption not required, no limits of its own.

```sh
pip install libtorrent                         # libtorrent 2.1
apt install qbittorrent-nox rtorrent aria2
go install github.com/anacrolix/torrent/cmd/torrent@latest
python3 tools/swarmbench/bench.py --seeds 1,2,3
# also there: rqbit (stock librqbit), transmission
# an engine change against main: build it in its own target dir, then
python3 tools/swarmbench/bench.py --clients membrane --membrane-target /tmp/other-target \
  --membrane-label membrane-dev
```

Scenarios (`swarmbench list`):

| | |
|---|---|
| `rare` | 128 MiB, 256 KiB pieces, 3 MiB/s line. 40 pieces only 2 slow peers have (160 KiB/s each); they leave at 45 s. A slow seed comes at 100 s. 24 partial peers have the rest. |
| `mixed` | 256 MiB, 512 KiB pieces, 6 MiB/s line. 3 seeds, 30 partial peers at 30 KiB/s to 1.5 MiB/s, 10 to 400 ms; 6 leave, 3 join. |
| `slowtail` | 64 MiB, 1 MiB pieces, 8 MiB/s line. 2 fast seeds (2.5 MiB/s) and 30 seeds at 12 KiB/s, 300 ms. |
| `fast` | 512 MiB, 4 seeds, no cap. Every client but Transmission takes under a second; not in the default set. |

## Baseline, 2026-12-12

Linux container, 4 cores. Medians of seeds 1-3, seconds. "Best" is the line speed limit (or
all peers together, if less). "Rare <45 s" is how many of the 40 rare pieces came before their
holders left. PSS is peak memory of the engine process (qBittorrent includes its web UI;
libtorrent includes the Python interpreter, about 10 MiB).

| scenario | client | finish | 90 % done | rare done | rare <45 s | waste | PSS MiB |
|---|---|---|---|---|---|---|---|
| rare (best 42.7) | Membrane main | 59.6 | 39.0 | 36.7 | 40 | 0.1 % | 8.6 |
| | stock librqbit | 61.3 | 38.9 | 41.5 | 40 | 0.8 % | 20.9 |
| | libtorrent | 103.9 | 40.0 | 103.9 | 37 | 0.7 % | 28.6 |
| | qBittorrent | 101.0 | 39.4 | 101.0 | 38 | 0.9 % | 157 |
| | Transmission | 154.5 | 51.0 | 154.5 | 11 | 0.0 % | 18.6 |
| mixed (best 42.7) | Membrane main | 55.7 | 39.9 | | | 0.2 % | 9.0 |
| | stock librqbit | 56.4 | 40.6 | | | 4.3 % | 22.4 |
| | libtorrent | 43.1 | 39.8 | | | 1.1 % | 35.1 |
| | qBittorrent | 43.2 | 39.8 | | | 1.1 % | 283 |
| | Transmission | 54.0 | 51.5 | | | 0.8 % | 19.1 |
| slowtail (best 12.0) | Membrane main | 16.4 | 15.3 | | | 0.9 % | 8.9 |
| | stock librqbit | 17.0 | 15.8 | | | 7.4 % | 21.9 |
| | libtorrent | 12.5 | 11.3 | | | 0.3 % | 33.0 |
| | qBittorrent | 12.2 | 11.0 | | | 0.7 % | 92.6 |
| | Transmission | 52.0 | 37.5 | | | 3.2 % | 19.2 |

What it shows:

- Rarest first already works: Membrane had all 40 rare pieces by 37 s in every run.
  libtorrent and qBittorrent missed a few in 2 of 3 runs and then waited for the late seed.
- Throughput and the tail lose: by 90 % Membrane is level with libtorrent, then the last 10 %
  takes 16 s instead of 3 s. A slow peer is given 128 requests (2 MiB) whatever its speed, and
  a piece belongs to one peer at a time, so the last pieces sit with slow peers.
- Transmission's numbers may suffer from the setup (every peer comes in, none goes out); read
  them with care.

## Wave 1 and wave 2

Wave 1: each peer's request queue holds about 2 s of what it sends (4 to 500 blocks), and HAVEs
go to peers that sent no bitfield. Wave 2: a peer left with nothing to fetch looks for a slow
piece to take over every 250 ms instead of sleeping up to 5 s, near the end it takes a piece
over once the holder has had it for 2x (was 3x) the peer's own time per piece, and holders are
judged by their speed now rather than their average so far.

Comparisons are against Membrane before the race (stock librqbit and Transmission dropped:
Membrane started ahead of librqbit, and Transmission is far behind). anacrolix, rtorrent and
aria2 are in instead; qBittorrent is libtorrent with a UI, so it stays only for real swarms.
Same machine and seeds as the baseline, medians:

| scenario | client | finish | 90 % done | rare done | rare <45 s | PSS MiB |
|---|---|---|---|---|---|---|
| rare (best 42.7) | Membrane before | 59.6 | 39.0 | 36.7 | 40 | 8.6 |
| | Membrane wave 1 | 44.4 | 39.0 | 36.7 | 40 | |
| | Membrane wave 2 | 43.8 | 39.0 | 36.7 | 40 | 8.0 |
| | anacrolix | 42.7 | | | | 90-300 |
| | aria2 | about 46 | | | | |
| | rtorrent | 108.8 | | | misses some in 2 of 3 runs | |
| mixed (best 42.7) | Membrane before | 55.7 | 39.9 | | | 9.0 |
| | Membrane wave 1 | 47.2 | | | | |
| | Membrane wave 2 | 43.2 | 39.9 | | | 8.4 |
| | anacrolix | 43.0 | 41.2 | | | |
| | rtorrent | 43.5 | | | | |
| | aria2 | 47.8 | | | | |
| slowtail (best 12.0) | Membrane before | 16.4 | 15.3 | | | 8.9 |
| | Membrane wave 1 | 14.9 | | | | |
| | Membrane wave 2 | 12.2 | 11.1 | | | 8.3 |
| | anacrolix | 13.7 | | | | |
| | rtorrent | 12.5 | | | | |
| | aria2 | 15.6 | | | | |

On `mixed` Membrane is ahead at 90 % (39.9 s against anacrolix's 41.2 s) and loses the last
second or so: anacrolix seems to ask several peers for blocks of one piece, so the slow peers' pieces
finish together at the end; in Membrane a piece still belongs to one peer at a time.

## Real swarms: `realswarm.py`

`tools/swarmbench/realswarm.py` downloads one public torrent with each client in turn, under
the same caps (default 2 MB/s down, 256 kB/s up), and records progress, finish time and private
memory, then deletes the download. Windows or Linux, Python standard library only; Membrane is
the `interop_peer` example with `MEMBRANE_PUBLIC=1` (DHT, peer exchange, local discovery on).

On a well-seeded Linux ISO every good engine just runs at the cap: Membrane 208.1 s and
anacrolix 208.6 s for the same 409 MB at 2 MB/s. Real swarms check that nothing is broken and
what memory costs; the local scenarios are where engines differ.
