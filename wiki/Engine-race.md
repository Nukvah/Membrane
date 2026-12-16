Goal: come as close as possible to the theoretical best in every scenario; the other engines
(libtorrent, anacrolix, rtorrent, aria2) show what is already done, not where to stop. Under
the same speed cap, and get the rarest pieces before the few peers that have them leave.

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
| `tft` | 128 MiB, 6 MiB/s down, 1 MiB/s up. 2 slow seeds and 20 peers that want pieces too and keep the client unchoked only while it sends them at least 20 KiB/s (checked every 10 s, after 10 s free). |
| `start` | 128 MiB in 32 KiB pieces, from a magnet link (80 KB of metadata in 5 parts). 8 seeds, 20-300 ms, handed out by the tracker. 4 MiB/s line. Times count from the client's launch. |
| `startin` | The `start` swarm, but the peers connect to the client (at the port it announces) instead of the tracker handing them out: peers behind a router. |
| `rough` | 128 MiB, 3 MiB/s line. 4 seeds and 9 partial peers with up to 300 ms of jitter and 1-4 s stalls a few times a minute; the partial peers leave and come back every 25-55 s; one fast peer sends half its pieces wrong. |
| `many` | 40 torrents of 16 MiB at once (bench.py runs 40 `small` swarms), each with its own tracker, 4 seeds and a 1 MiB/s line. |
| `seeder` | 32 MiB new torrent: the client is the only seed (1 MiB/s up), 20 peers with nothing that trade among themselves at 100-400 KiB/s. "Copy" is when the peers together first have every piece (best: 32 s). |

## End of Shalidor's Insights, 2026-12-15

Every scenario, seeds 1-5, on the Linux bench machine: Membrane at the end of the milestone
(main e34cf7d), the v0.1.0 engine, and the other engines. Medians in seconds, from the client's
first handshake (`start`, `startin`: from its launch). `seeder` gives the time until the peers
together first had every piece ("copy"). "Best" is the best possible time for the scenario.

| scenario (best) | Membrane | v0.1.0 | stock librqbit | libtorrent | qBittorrent | Transmission | rtorrent | aria2 | anacrolix |
|---|---|---|---|---|---|---|---|---|---|
| rare (42.7) | **42.8** | 43.5 | 60.2 | 44.6 | 43.9 | 111.7 | 104.9 | 46.6 | 43.0 |
| mixed (42.7) | **42.8** | 43.7 | 59.0 | 43.3 | 43.3 | 53.0 | 47.9 | 46.2 | 43.0 |
| slowtail (12.0) | **12.0** | 12.2 | 17.0 | 12.2 | 12.3 | 28.5 | 12.5 | 18.3 | 13.7 |
| tft (21.4) | **21.6** | 74.0 | 27.1 | 24.5 | 51.2 | 68.3 | 126.7 | 55.1 | 70.4 |
| start (32.0) | **38.5** | 39.3 | 42.7 | 38.7 | 39.6 | none | 39.1 | 43.0 | 38.7 |
| startin (32.0) | **38.5** | none | none | 38.8 | 44.2 | 50.0 | 49.4 | 41.2 | 38.7 |
| rough (44.8) | **45.6** | 47.4 | 56.3 | 48.8 | 46.9 | 59.4 | 46.7 | 48.4 | 48.2 |
| many (16.1) | **16.3** | 16.2 | 16.3 | 33.4 | 17.9 | 26.5 | 21.8 | 7 of 40 | 16.6 |
| seeder, copy (32.0) | **34.4** | 44.4 | none | 60.9 | 38.9 | 56.3 | 64.7 | 40.2 | 64.7 |

Peak memory (PSS, MiB, median):

| scenario | Membrane | v0.1.0 | stock librqbit | libtorrent | qBittorrent | Transmission | rtorrent | aria2 | anacrolix |
|---|---|---|---|---|---|---|---|---|---|
| rare | 7.2 | 7.7 | 18.9 | 145.7 | 166.2 | 21.3 | 157.1 | 15.8 | 169.5 |
| mixed | 7.6 | 8.1 | 20.3 | 272.3 | 291.7 | 23.7 | 204.2 | 22.8 | 301.9 |
| many (40 torrents) | 14.4 | 15.8 | 36.9 | 467.7 | 645.8 | 69.6 | 652.4 | 19.0 | 686.4 |
| seeder | 7.3 | 7.2 | | 53.0 | 75.0 | 20.1 | 61.0 | 11.4 | 81.2 |

What it shows:

- Membrane is the fastest or level with the fastest in every scenario. Its median gap to the
  best possible time (the bench's own measure, per seed) is about 1 % or less everywhere but
  `rough` (3.3 %) and `seeder` (7.3 %).
- Against v0.1.0 the big steps are `tft` (74.0 s to 21.6 s: upload slots that grow while
  peers take their share, and uploads shared by what each peer sends back), `seeder` (44.4 s
  to 34.4 s: super-seeding the first copy) and `startin` (v0.1.0 never took the peers that
  connect to it on this machine).
- Memory stays 7 to 15 MiB in every scenario; the libtorrent-based clients and anacrolix use
  150 to 690 MiB for the same swarms.
- Gaps in the rivals' rows are setup, not their engines: Transmission didn't connect in
  `start` and stock librqbit in `startin` and `seeder` (no handshake in 180 s), and aria2 runs
  5 downloads at a time by default, so only 7 of the 40 `many` torrents finished.

Versions: libtorrent 2.0.11 (Debian's Python binding, which qBittorrent also uses), stock
librqbit 9.1.0 built with rustls and without its web UI, anacrolix v1.66.1, and Debian's
Transmission, rtorrent and aria2. The real-swarm check the same day: a 795 MB Linux installer
from its public swarm in 232 s at 3.4 MB/s under a 4 MB/s cap, peak 13.6 MiB.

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

## More aspects, 2026-12-12

Upload, start-up, waste and bad conditions, and the client as the first seed. Medians of seeds
1-3. Membrane is main after wave 2 ("fixed": with the two
fixes below).

| scenario | | Membrane | fixed | qBittorrent | libtorrent | anacrolix | rtorrent | aria2 |
|---|---|---|---|---|---|---|---|---|
| tft (best 21.3) | finish | 74.3 | | **51.3** | 212.4 | 69.4 | 126.8 | 54.6 |
| | peers keeping it unchoked | 51 % | | 20 % | 100 % | 100 % | 100 % | 47 % |
| start (best 32) | finish | 47.8 | 37.2 | 37.3 | **36.3** | 36.6 | 37.7 | 40.3 |
| | first piece after launch | **0.14** | 0.12 | 1.61 | 0.65 | 0.38 | 1.40 | 6.14 |
| | waste | 22 % | 0.4 % | 0.3 % | 0.1 % | 0.0 % | 0.8 % | 0.6 % |
| rough (best 42.7) | finish | 48.9 | **46.6** | 47.9 | 47.6 | 48.5 | 47.1 | 48.5 |
| | wrong data taken after the first wrong piece | 1.64 MiB | 0.25 MiB | 0 | 0 | 0.25 MiB | 0.77 MiB | 1.75 MiB |
| many (best 16) | finish | **16.3** | | 17.6 | 34.8 | 16.7 | 26.8 | 7 of 40 done |
| | PSS | **14 MiB** | | 642 MiB | 50 MiB | 653 MiB | 643 MiB | 24 MiB |
| seeder (best 32) | first copy | 43.2 | | **39.0** | 61.0 | 64.9 | 59.9 | 40.2 |

What it shows:

- **Start-up**: Membrane is the quickest to its first piece by far. With small pieces it took
  pieces over as "stuck" while they were only waiting behind the holder's request queue, and
  fetched a fifth of the torrent twice; fixed (a piece counts as stuck only after 3 s).
- **Bad data**: a peer that sends wrong pieces is disconnected, but it came straight back.
  Fixed: after 2 pieces that fail their hash check, Membrane takes no more connections from
  that address (one would wrongly blame a peer whose piece was taken over half done).
- **Tit for tat**: every client fills its 1 MiB/s upload; what differs is how it spreads it.
  qBittorrent uploads to 4 peers at a time and gets their pieces back; libtorrent and rtorrent
  feed all 20, keep them all reciprocating, and still lose, because their own requests wait
  behind a full upload pipe. Membrane spreads unevenly and half the peers choke it. Next wave.
- **First seed**: no client sends each piece once (super-seeding): Membrane's first full copy
  costs 43 MiB of upload for 32 MiB; qBittorrent and aria2 about 39-40. (Everyone finishes at about 136 s: after the first copy,
  the peers' trading speed decides.) Next wave.
- **Many torrents**: aria2 started only 7 of 40, even with `-j 100`.
- From a magnet link Membrane takes no incoming peers before it has the metadata (libtorrent
  does), so in `start` the tracker hands peers out and the client connects. To fix.

`tft` caveat: the client's upload cap is enforced by reading its data slower, so its
requests queue behind its uploads in the socket; on a real line they queue in the modem.
Since wave 3 a capped peer's receive buffer is 8 KiB (about 0.2 s of upload in flight over 20
peers, like a home router); before, loopback's default held more than a second.

## Wave 3: upload under tit for tat

`tft` was 248 % over its best. Three causes, each measured on seed 1:

1. **Our requests waited behind our own uploads.** The kernel took megabytes of piece data
   per connection, and a request written after it waited seconds. Now the kernel keeps at most
   16 KiB unsent (`TCP_NOTSENT_LOWAT`, Linux), the rest waits in Membrane's writer, and the
   writer sends small messages (requests, have) before queued piece data. Choke and unchoke
   still wait for the blocks asked for before them. Limit swept: 16 KiB 21.6 s, 128 KiB 33.5,
   256 KiB 50, none 76.
2. **Upload went to too few peers.** The choker started at 4 slots and added one every 10 s;
   peers that trade tit for tat had choked Membrane long before it reached them. While
   downloading, every interested peer now gets a share from the start (up to 20 slots), and
   when every unchoked peer takes its share the slots grow at once to what the upload carries
   (at most double); the rate rule trims them as before. A torrent that starts as a seed starts
   at 4, and while seeding a newcomer's rate counts from its first round (counting it in full
   made the first copy 3 s slower).
3. **The swarm's queue was too deep** (see the caveat above). Main on the new swarm is still at
   74.3 s, so the engine changes are what moved it.

Medians, seeds 1-6 for Membrane, 1-3 for the rest, same swarm:

| | Membrane main | Membrane | qBittorrent | aria2 | anacrolix | rtorrent | libtorrent |
|---|---|---|---|---|---|---|---|
| tft (best 21.3) | 74.3 | **21.6** | 51.1 | 55.7 | 72.2 | 126.8 | 213.4 |
| peers keeping it unchoked | 51 % | **100 %** | 20 % | 46 % | 100 % | 100 % | 100 % |

The rivals' times are the same as on the old swarm. `seeder` first copy: Membrane 45.8 s
(seeds 1-6), main 46.3 on the same swarm. rare, mixed, slowtail, start and many are
unchanged; rough moves 45-53 s run to run for main too and nothing uploads there.

## Gap to the theoretical best

Every result now has `gap_pct`: how far its main time is above the scenario's best possible
(`best_possible_s`): the line speed, or all peers there from the start together if that is
less; the client's upload cap for the first copy when it seeds. `seeder` also has
`gap_all_pct`: every peer done, against all wanting peers fed by the client's upload and the
peers' own trading together (`best_peers_done_s`). Medians of the per-run gaps, seeds 1-3, main
with the fixes above:

| scenario | Membrane | best rival |
|---|---|---|
| seeder, first copy | 35 % | qBittorrent 22 % |
| rough | 9 % | rtorrent 11 % |
| seeder, every peer done | 8 % | aria2 7 % |
| rare | 3 % | anacrolix 0 % |
| mixed | 3 % | anacrolix 1 % |
| start | 2 % | libtorrent 0.4 % |
| slowtail | 2 % | qBittorrent 2 % |
| many | 2 % | anacrolix 5 % |
| tft | 1 % after wave 3 (was 248 %) | qBittorrent 141 % |

`tft`'s best (21 s) is reachable: 20 KiB/s to each of the 20 peers is 400 KiB/s, well under
the 1 MiB/s cap, and keeps all of them sending. So the next waves, largest gap first:

1. **Upload under tit for tat**: done in wave 3 (above).
2. **First seed**: send each piece once before any twice (super-seeding), so the first copy
   costs the size of the torrent.
3. **Rough swarms**: stalls and peers coming back.
4. The last 2-3 % elsewhere (start-up, tails).

## The gate: `gate.py`

Every engine change from now on is judged against a saved baseline instead of a full race:

```sh
python3 tools/swarmbench/gate.py                      # this build against docs/engine/baseline.json
python3 tools/swarmbench/gate.py --ram                # plus baseline.py's load test (3 min)
python3 tools/swarmbench/gate.py --save --repeat 2    # record a new baseline (about 45 min)
```

It runs Membrane alone through every scenario, seeds 1-3, and says per scenario whether the
main time (finish; first full copy for `seeder`) got better, worse or stayed the same, and
exits 1 if anything got worse. "Same" means inside the scenario's noise band: the widest gap
between two runs of one seed when the baseline was recorded, at least 2 % and 0.3 s. Memory
counts as worse past +10 % of the baseline's peak PSS, and the load test past +10 % or at
90 MB. An engine PR that moves a scenario on purpose records the new baseline on its branch.

## Swarm recordings

With Settings > App > Record downloads on (or started with `--record-swarm`, or
`MEMBRANE_RECORD=1`), Membrane records how the swarm of each downloading torrent behaves, with
no addresses or names, to find what went wrong in a real download and to fit bench scenarios
to real swarms (see [Shalidor's Insights](Shalidors-Insights.md), step 6b). Recordings are
kept two weeks (and 500 MB at most). Format 2 also records the engine's failed self-checks and
each minute with nothing downloaded while peers had pieces we want; `dump` lists those, and
whether the download never finished, before the records. Every warning and error also goes to
`membrane.log` in the state folder, and a self-check line there names its recording. The bench's Membrane does it with
`MEMBRANE_RECORD=DIR`. To read one:

```sh
cargo run -p swarmbench -- dump FILE.mbsr
```

Recordings of real swarms stay private; only scenarios fitted from them go in the repository.

```sh
cargo run -p swarmbench -- fit FILE.mbsr...      # the swarms as a profile (JSON)
cargo run -p swarmbench -- replay FILE.mbsr      # the peers a replay plays
python3 tools/swarmbench/bench.py --clients membrane --scenarios replay:/path/FILE.mbsr
```

`real-seeds` is drawn from `tools/swarmbench/real/seeds.json`, the profile of the first eight
real recordings (all-seed swarms): peers that choke on and off, never unchoke, leave early,
REJECT requests (fast extension) and take 500 or 2000 requests at a time, at real speeds and
round trips.

`real-tft` is built by hand on one real recording among leechers (see step 7b of
[Shalidor's Insights](Shalidors-Insights.md)): partners that choke the client unless it uploads
to them, and peers with deep request queues that only take. It is the one scenario that sets
the client's own upload cap (600 KiB/s): swarmbench prints it on its `ready` line and
`bench.py` hands it to Membrane (`MEMBRANE_UP_LIMIT`); the other clients run uncapped there.

`drops` is the first scenario about finishing rather than speed: 6 seeds that reset the
connection (TCP RST) right after a block now and then, and come back. `bench.py` slows the
client's disk for it (`MEMBRANE_SLOW_WRITES=20`, 20 ms before each block write), as a busy
disk does, so that some connections end while a block of theirs waits to be written. Main
before the fix hung there 6 times out of 6, like a real download that stopped at 1051 of 1052
pieces; with it, 6 out of 6 finish.

A Membrane run counts as finished only when Membrane says it has every piece (`end: have`). A
run where every block went out but Membrane never said so (`end: sent`) is a hang: `bench.py`
gives it no finish time, and `gate.py` fails the scenario if any of its runs hung.

The engine also checks itself (`DownloadLoop::self_check`, once a second) for states that
should never last, and logs each as an error starting with `self-check failed`:

- a block still "being written" after 10 s (what PR 131 fixed);
- a peer that unchoked us and has a piece we want, with no request from us for 30 s.

`interop_peer` logs errors to stderr. `bench.py` stops a Membrane run at its first such line
(no need to wait out the swarm), gives it no finish time and records the count and the first
line (`self_checks`, `self_check_first`); `gate.py` fails a scenario with any. With the PR 131
fix switched off, a `drops` run fails in about 14 s instead of hanging until the swarm gives
up at about 47 s.

`best_possible_s` now also counts one round trip to the quickest peer there at the start: no
client gets its first block sooner. The line-only figure is kept as `best_line_s`.

Baseline of main (`a5bd578`, v0.1.1), 2 runs of each seed, medians:

| scenario | time | band | gap to best | peak PSS |
|---|---|---|---|---|
| rare | 44.0 s | 0.96 s | 2.8 % | 7.6 MiB |
| mixed | 43.5 s | 0.87 s | 2.4 % | 8.1 MiB |
| slowtail | 12.2 s | 0.30 s | 2.0 % | 8.0 MiB |
| tft | 21.6 s | 0.43 s | 1.1 % | 7.9 MiB |
| start | 37.2 s | 0.74 s | 2.2 % | 7.5 MiB |
| rough | 46.5 s | 3.5 s | 10.8 % | 7.4 MiB |
| many | 16.3 s | 0.33 s | 1.1 % | 14.7 MiB |
| seeder, first copy | 45.5 s | 4.0 s | 43 % | 7.5 MiB |
| load test (220 peers, 3 min) | | | | 15.3 MB |

`rough` and `seeder` are the noisy ones (bands of 8-9 %): judge a change there with
`--repeat 2`. The `seeder` gap grew from 35 % to 43 % with wave 3's smaller peer receive
buffers, not an engine change: super-seeding is the step that closes it.

