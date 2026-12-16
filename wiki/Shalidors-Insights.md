The milestone after v0.1.0: most of the rest of the engine rewrite, so that Membrane's engine
is its own and not librqbit's, plus the bugs found around the release. No new features until
the engine is all Membrane's (no BitTorrent v2, no redesign waves).

The goal is the one in [Engine race](Engine-race.md): come as close as possible to the theoretical best
in every bench scenario, not only beat the other clients. Every step below names the scenarios
it must improve and the ones it must not make worse. This document and the findings stay
public, like the rest of `docs/engine`.

**Status: in progress. Steps 1 to 8 are built, and swarm recording (6b): the recorder, the
first real recordings, `fit`, `replay` and the real scenarios `real-seeds` and `real-tft`,
with the upload fix `real-tft` found (7b). Next: step 9.**

## Where the engine stands

Already Membrane's own (`crates/membrane-engine/src`, about 9,400 lines): the piece picker,
the choker, speed caps, peer connections and their handshake, trackers, magnet metadata and
peer exchange, the files on disk, the saved torrent list and the session.

Still from librqbit:

| part | where | size |
|---|---|---|
| The running torrent: the download loop, peer tasks, which blocks are asked of whom, endgame | `bt/torrent_state` | 5,200 lines |
| Which blocks and pieces we have and have queued (replaced in step 6) | `bt/chunk_tracker.rs`, `bt/piece_tracker.rs` | 1,150 lines |
| Reading and writing pieces, hash checks, fast resume bitfields (now Membrane's own, step 10) | `bt/file_ops.rs`, `bt/storage`, `bt/bitv*.rs` | 1,200 lines |
| Sockets: listening and connecting, IPv4 and IPv6 | `bt/listen.rs`, `bt/stream_connect.rs`, `librqbit-dualstack-sockets` | 450 lines + crate |
| Creating .torrent files | `bt/create_torrent_file.rs` | 330 lines |
| Smaller glue: API names, errors, stats, spawn helpers | the rest of `bt/` | 1,900 lines |
| DHT, local discovery, UPnP, uTP | `librqbit-dht`, `librqbit-lsd`, `librqbit-upnp`, `librqbit-utp` | crates |

Shalidor's Insights replaces everything in that table except DHT and uTP, which are large,
protocol-heavy and barely touched by the bench (it turns both off). They are the next
milestone; see the end.

## Where the bench stands (gap to the best, medians of seeds 1-3)

| scenario | Membrane now | target at the end |
|---|---|---|
| tft | 1 % (was 248 %, wave 3 done) | under 25 % |
| seeder, first copy | 43 % (35 % before wave 3's swarm change) | under 3 % |
| rough | 4 % (was 9 % against a best that counted the corrupt peer, step 9) | under 2 % |
| seeder, every peer done | 8 % | under 5 % |
| rare | 0.5 % (was 3 %, step 5) | under 1 % |
| mixed | 0.5 % (was 3 %, step 5) | under 1 % |
| start | 0.2 % | under 1 % |
| slowtail | 0.3 % (was 2 %, step 5) | under 1 % |
| many | 2 % | under 1 %, PSS no higher than now (14 MiB) |

Memory: under load (2 torrents, about 200 peers, 2 MB/s) under 90 MB, idle under 30 MB, light
use under 40 MB, and flat over time. The engine is far below that today (8-9 MiB PSS in the
bench, 15.8 MB in `baseline.py`'s load test), so the budget leaves room for better state
(block-level tracking, per-peer history) but no step may grow without a reason in its PR.

The 4K idle figure (37 MB) is the UI's pixel buffer, not the engine, so it is not part of this
milestone.

## Rules for every step

- One pull request per step (big steps in a few), each with a bench run of every scenario,
  seeds 1-3, against main, and the RAM numbers (`baseline.py` load, bench PSS).
- "Must improve": the step's target scenarios move by more than the noise band (measured in
  step 1). "Must not regress": every other scenario stays inside the noise band.
- The old and new code don't run side by side for long: each step switches over and deletes
  what it replaced, so the engine never carries two versions of a part.
- Interop stays green: `tools/interop` against qBittorrent and Transmission after every step
  that touches the wire, storage or the torrent loop.
- No real-swarm runs on the owner's line except where a step says so (2 TB monthly cap); when
  one is needed, under 2 GB, and asked for first.

## The steps

### 1. Release fixes (v0.1.1)

Bugs from the release, before any engine work, so v0.1.1 can ship while the rewrite runs.

- **Windows notifications show as from PowerShell.** `notify-rust` falls back to PowerShell's
  app id. Give Membrane its own AppUserModelID: set it on the process at start, put it on the
  installer's Start menu shortcut, and pass it to the notifications.
- **Slow start and the "Download finished" flood** (fixed in PR 91): the owner's check on
  Windows. Add the start timings from its log to the bug report template, so a slow start can
  be measured later.
- **A torrent stopped by a passing write error does a full check when resumed.** Recheck only
  the pieces written since the last saved bitfield; keep the full check for missing files.
- The first real update through the in-app updater (v0.1.0 to v0.1.1) on Windows and Debian.
- Clippy: `make_peer_rx` takes 8 arguments.

Bench: none expected to move; all must not regress.

### 2. Sharper bench (done)

So the rest of the plan can be judged by numbers. Built as `tools/swarmbench/gate.py`; how it
works and main's baseline are in [Engine race](Engine-race.md#the-gate-gatepy).

- **A gate**: Membrane alone on every scenario, seeds 1-3, compared with
  `docs/engine/baseline.json`; better, worse or same per scenario, past a noise band measured
  per scenario (two runs of each seed).
- **A truer best**: the line speed plus one round trip to the quickest peer there at the start.
  Hashing the last piece is under a millisecond at these piece sizes, so it is left out.
- **The `tft` caveat**: already handled by wave 3 (PR 95), whose peers hold only 8 KiB in
  flight when the client's upload is capped, about what a home router queues.
- RAM in the gate: bench PSS past +10 %, and `--ram` runs `baseline.py`'s load test against
  the 90 MB budget.

### 3. Own peer messages, bencode and buffers (done)

The bottom layer first, since everything above uses it.

- `wire::msg`: every peer message Membrane speaks (BEP 3, 6 fast extension, 10 extended
  handshake, 9 metadata, 11 peer exchange), read straight from the connection's two-slice read
  buffer without copying blocks, written straight into its write buffer.
  `vendor/librqbit-peer-protocol` is gone.
- `bencode.rs`: a zero-copy reader and a sorted-dict writer. Tracker replies and the extended
  messages use it. The import keeps its own small reader in the app for now.
- `bt/` no longer re-exports `librqbit-buffers` or `librqbit-clone-to-owned`. Their last direct
  uses, and `librqbit-bencode`'s, are the torrent file types (`TorrentMetaV1Info<ByteBufOwned>`),
  so they leave with step 4. `librqbit-core` and `librqbit-dht` still pull all three in.

Bench: gate same as main on all 8 scenarios (2 runs per seed), load test 14.7 MB (main 15.3),
`many` PSS about 13.5 MiB (main 14.7). Interop with qBittorrent 5.3 and Transmission 4.1
passes with encryption off and required.

### 4. Own torrent and magnet types (done)

- `meta/`: the info hash (`Id20`), piece and block lengths, the parsed .torrent, magnet
  links, peer ids, and SHA-1 on `ring`. A `TorrentInfo` keeps the raw info dict and points
  into it, so names and paths are decoded only when asked for (a few bytes per file).
- Torrent creation writes its files with the own bencode writer and reads them back to check.
- `librqbit-core`, `librqbit-sha1-wrapper`, `librqbit-bencode`, `librqbit-buffers` and
  `librqbit-clone-to-owned` are gone from the engine and `membrane-core`. `librqbit-dht` and
  `librqbit-lsd` still bring `librqbit-core` along; the DHT and LSD calls convert the id.
- Two changes on purpose: junk after the end of a .torrent file is ignored (it was refused),
  and a torrent with fewer piece hashes than pieces is refused at once (it failed later).

Tests: there is no .torrent in the test data, so 50,000 generated ones (single files,
folders, padding files, legacy encodings, broken paths, damaged bytes) were read by both
parsers: same result for all of them apart from the trailing junk above.
Bench: gate same as main on all 8 scenarios (2 runs per seed), load test 13.3 MB (main 15.3),
`many` PSS about 12.8 MiB (main 14.7). Interop with qBittorrent and Transmission passes with
encryption allowed and required.

### 5. Own piece state: blocks, not pieces (done)

Measured first: the bench now records when the client's line sits idle (`line_idle`). In
`rare` and `mixed` the last 1-3 % was the line idle for about 1.3 s at the end while a few
peers finished the last pieces at their own speed.

- When nothing is queued, a peer **helps** with a piece another peer holds instead of taking
  it over: it asks for the piece's blocks from the far end, while the holder works from the
  start. Only holders no faster than the helper get help, the one that would finish last
  first, spread over pieces (fewest helpers first).
- A helper takes a block the holder (or another helper) asked for only if it would come at
  least 2x sooner from the helper, judged by each peer's speed now and its queue; the other
  request is cancelled. A block that still arrives after its cancel is kept if it comes first.
- The first copy of a block to arrive is written; the other requests for it are cancelled. A
  piece whose holder leaves stays with its first helper.
- A piece with blocks from several peers that fails its check bans no one: it is fetched
  again from one peer only, and a second failure then blames that peer.
- The old endgame (take a whole piece from a peer 2x slower) is gone; taking over a stuck
  piece (10x) stays.

The block state stays in `chunk_tracker.rs` (one bit per block) and the picker (holder and
helpers per piece): the single block map with one task owning it comes with step 6.

Found on the way: blocks that moved between peers of about the same speed were thrown away
when they arrived after their cancel, so in `tft` the same block could hop between three
peers for seconds (26 s instead of 21.6). Hence the 2x rule and keeping late blocks.

Bench (gate, 2 runs per seed, against main): `rare` 44.0 -> 42.9 s (gap 0.5 %), `mixed` 43.5 ->
42.9 s (0.5 %), `slowtail` 12.2 -> 12.0 s (0.3 %), `start` 37.2 -> 36.1 s; `tft`, `rough`,
`many` and `seeder` within noise. Load test 13.7 MB (main 15.3), `many` PSS about 13.5 MiB.
Interop with qBittorrent and Transmission passes with encryption allowed and required.

### 6. Own torrent loop

The biggest step: `bt/torrent_state` (5,200 lines) replaced by Membrane's own. Likely 2-3
pull requests.

- One task per torrent owns the torrent's state (block map, peers, choke state); peer tasks
  only read and write their connection and send it events. No shared locks between peers, so
  no lock order to get wrong and no waiting on a lock under load.
- Peer lifecycle (connecting, live, dead, not needed), reconnects with backoff, bans.
- The request pipeline per peer (wave 1's 2 s of the peer's speed) and the endgame (wave 2)
  carried over, measured again.
- Incoming peers during a magnet's metadata fetch (libtorrent takes them; Membrane doesn't).
- Pause, resume, stop on error, file priorities and "only these files".
- Drop the rest of `bt/` except storage (next step).

Must improve: `start` (incoming during metadata). Must not regress: everything else, and RAM
under load under 90 MB.

**Part 1 (download loop).** One task per torrent now owns everything about downloading: each
peer's request queue and speed, which piece each peer works on, the endgame helpers and
hand-overs, which blocks are being written and the piece checks. Peer tasks send it what
arrived (bitfield, have, choke, unchoke, reject, block) and it answers; it sends requests
back through each peer's writer. Gone: the request task per peer, a lock per piece, the
notifications peers waited on, and the shared per-peer queues the endgame had to read under
locks. Requests under the speed cap are booked, not waited for, so one slow lane holds no
peer up. Bench (gate, 2 runs per seed): every scenario the same as step 5 (`rare` 42.9 s,
`mixed` 42.9, `slowtail` 12.0, `tft` 21.8, `start` 36.1, `rough` 46.6, `many` 16.3, `seeder`
45.9 within its band), load test 14.0 MB. Interop with qBittorrent and Transmission passes.

**Part 2 (incoming peers for magnet links).** Peers that connect to us for a magnet link whose
metadata is still being fetched were refused (the session only knew torrents already added).
They are now asked for the metadata like the peers we dial, and their connections are kept
and handed to the torrent once it starts: what they said meanwhile (handshakes, which pieces
they have, choking, interest) is replayed to it. A peer behind a router can't be dialed back,
and one that is let go may not connect again for minutes.

Found on the way: when one incoming connection was refused (any reason), the listener stopped
answering the other connections being checked until the next connection arrived, so peers
waited up to their own timeout for our handshake. Fixed.

New bench scenario `startin`: the `start` swarm, but the peers only connect in. Before: never
finished. Now 0.1 % from the best (first block 0.28 s from launch, of which 0.2 s is waiting
for our first announce to bring the peers).

**Part 3 (choking and dialing in the loop).** The torrent loop now also runs the choke
rounds (each peer's interest and whether we unchoke it live there; the upload side reads the
decision from the peer's counters) and dials peers: new ones as connection slots free up,
failed ones again after their backoff. The choker task, the peer adder, the reconnect
scheduler and their locks, queues and notifications are gone. Bench (gate, 2 runs per seed):
every scenario the same; `rough`, the noisiest, checked again with 8 runs each against part
1 (median 47.3 s both). Load test 14.2 MB.

**Blame for mixed pieces.** The real-swarm test after part 3 (a Linux install image from a magnet,
795 MB, 403 s at the 2 MB/s cap, 8.9 MiB peak) had 6 pieces fail their check, 5 of them with
blocks from several peers. Such a failure banned no one, so one peer sending bad blocks could
spoil piece after piece. Now each block's sender is noted; when a piece from several peers
fails, each block's SHA-1 is kept, and once the piece passes, the blocks that differ name the
peer that sent bad data, which is then treated like the sender of a whole bad piece. If no
block differs, it says so: that would be a fault of ours, not a peer's.

**Part 4 (the loop's own piece map).** The old chunk and piece trackers (1,150 lines from
librqbit) are replaced by Membrane's piece map (`pieces.rs`): which pieces we have and want,
which are queued or taken, and the written blocks of the pieces under way (kept only for
those, not a bit for every block of the torrent). The download loop owns it together with the
picker and the file order; pausing takes it back, and picking files changes it in place.
Peers never lock it. What everyone else reads (our pieces for uploads and bitfields,
progress, bytes per file, who sends which piece for the detail view) is published as plain
atomic values, so an upload request, a stats refresh or the detail view never waits on the
loop. The old shared lock over the torrent's state is gone. Bench (gate, 2 runs per seed):
every scenario the same as part 3, load test 14.4 MB.

**Part 5 (the rest of `bt/`).** Everything librqbit left in `bt/` except the files on disk
and the sockets (step 10) is now Membrane's own:

- The torrent itself (`torrent/`): checking, paused and live, moved between by one loop
  under the torrent's lock instead of a function calling itself from inside the check task.
  A check that ends after a recheck or removal replaced it is ignored; waiting for a check
  wakes on the change instead of polling every 100 ms; the empty in-between state is gone.
- The live torrent around the download loop: the handler that turns a peer's messages into
  loop events, dialing and taking peers (one path for dialed, incoming and held-over
  peers), the peer table, uploads (one task per torrent: torrent cap, then session cap, a
  block read only for a peer still unchoked), and the speed and stats counters. Session-wide
  stats that nothing read are gone.
- The finished-pieces file (`store::have`): one writer task per torrent writes the newest
  copy; a failed write deletes the file so the next start checks instead of trusting it.
- File reads, writes and piece hashing walk the files with one helper; torrent creation
  hashes all files in one blocking job.
- The small glue: peer errors (`wire`), tasks and the blocking pool (`tasks`), vectored
  reads (`wire::io`), file infos (`meta`), the identity peers see (`identity`). The traits
  the parts plug in through moved next to their implementations (`choke`, `picker`,
  `exchange`, `wire`, `tracker`, each in a `seam` module).

Left in `bt/` (step 10): `storage`, `listen.rs`, `stream_connect.rs`. Three dependencies
(`http`, `serde_with`, `serde_derive`) are gone with the code that used them.
Bench (gate, 2 runs per seed): every scenario the same as part 4 (`rare` 42.9 s, `mixed`
42.8, `slowtail` 12.0, `tft` 21.6, `start` 36.1, `startin` 36.1, `rough` 46.6, `many` 16.3,
`seeder` 44.8 within its band), load test 13.7 MB. Interop with qBittorrent and Transmission
passes with encryption allowed and required.

### 6b. Swarm recording

**Status: built. Part 1: the recorder, the format and `swarmbench dump`. Part 2: the first
real recordings, `swarmbench fit` and `replay`, and `real-seeds` in the gate. Next real
recording wanted: a swarm with many downloaders (tit for tat).**

What part 1 built:

- `crates/membrane-engine/src/record/`: `format.rs` (the file format, plain `std`, which
  `tools/swarmbench` builds in too) and the `Recorder`, which the download loop calls for each
  event while a recording runs. With recording off the loop holds no recorder, and each hook
  is one `if`.
- `membrane --record-swarm` or `MEMBRANE_RECORD=1` (app); `MEMBRANE_RECORD=DIR` for the
  bench's `interop_peer`. Recordings go to `recordings` in the state folder
  (`%APPDATA%\Membrane\recordings`, `~/.local/share/membrane/recordings`).
- `swarmbench dump FILE`: the recording as text, one line per record.
- Tests: every record and the header read back; piece sets pick the smallest form; a
  recording holds no address or port of its peers; a recording cut short (Membrane killed)
  reads up to its last flush; a busy recording turns lean past 1 MB an hour.

Checked on the bench (`MEMBRANE_RECORD=/tmp/recs bench.py --clients membrane`): `mixed`
recorded 37 peers (3 seeds, 33 partial peers with their piece counts, the watcher with
nothing), the late joins and early leaves, speeds and round trips, all 512 pieces done;
`rough` its stalls (16 stalls, 15 recoveries), the corrupt peer's bad data and its ban;
`tft` the HAVEs of the trading peers and our unchokes. 4 to 12 kB a recording (40 s).

Bench (gate, recording off): every scenario the same as before (`rare` 42.8 s, `mixed` 42.9,
`slowtail` 12.0, `tft` 21.6, `start` 36.1, `startin` 36.1, `rough` 46.3, `many` 16.3,
`seeder` 45.8 within its band), load test 13.4 MB. With recording on, every time the same
too; `rough` came out slower in the gate's single run, but 6 runs each way, on and off, gave
the same times (45.3 to 48.5 s on, 44.4 to 48.4 s off), so that was its usual spread. Memory
with recording on: about 0.8 MiB once per Membrane (the compressor's code and its buffer while
it writes), and little per torrent (`many`'s 40 recordings at once: 13.8 MiB, against 13.1 to
13.7 off). The first build kept a live compressor per recording (12 MiB more for `many`); now
records wait in memory and each 30 s write is one zstd frame of its own, about as small.

Where it differs from the plan below, and why:

- Speeds are one byte in steps of about 6.8 %, not 3 %: 3 % steps from 1 KiB/s to
  10 GiB/s need over 500 values. 6.8 % still reads finer than the 6 % change that writes a
  sample.
- The switch to lean mode is a record at the time it happens, not a header flag (the header
  is written first), so the bench also knows when.
- A peer that comes back is written with its whole piece set in the smallest form, not as
  the change from before: keeping every departed peer's set would cost more memory than the
  bytes it saves.
- New peer addresses are counted per minute for every source (tracker, DHT, peer exchange,
  local, given), not only the DHT.
- Whether incoming peers could reach us: the header says whether a port listens, and the
  end record how many peers from the internet had connected by then (none behind CGNAT).
- A stall also gets a record when the peer sends again (how long it stalled).
- Only torrents that download are recorded: one already finished when it starts is not.
- Compression: one zstd frame (level 3) per 30 s write instead of one long stream with a
  256 KiB window, so no compressor stays in memory between writes.

**Part 2: the first real recordings.** Eight downloads on the owner's line (Windows, behind
CGNAT, all-seed swarms of about 1.4 GB in 1 MiB pieces, several at once), plus five empty files
from torrents the download queue paused right after they started (the recorder now keeps no
file when no peer ever came). What they showed, against what the made-up swarms assumed:

- 10 to 20 peers, nearly all seeds; each download finished in 154 to 283 s, 5 to 9 MiB/s.
- Speeds spread widely: the middle peer sent about 350 KiB/s while kept busy, a tenth under
  16 KiB/s, a tenth over 1.6 MiB/s.
- A fifth of the peers never unchoked us; half the peers left before we finished, the median
  one after 13 s. The bench's peers all unchoke at once and stay.
- In every swarm about one seed in twenty chokes and unchokes us every few seconds (unchoked
  for 0.5 to 4.6 s, choked for up to 2.6 s), 30 to 77 times in a download.
- 300 to 1,500 REJECTs per download: about 70 % within 3 s of a choke (a fast peer refuses
  every request it drops), about 15 % at the end, answering our cancels. Nearly every real
  peer speaks the fast extension; the bench's peers didn't.
- Most real peers take 2000 requests (`reqq`), one in ten 500.
- Round trips: the lowest seen per peer is 80 to 1,250 ms (median 230); the usual one is
  near 1 s, because we keep about 2 s of requests waiting at each peer.
- Stalls: most peers rarely stall, a quarter 4 to 22 times a busy minute, about 1.5 s each.

What part 2 built:

- Bench peers that act like these (`tools/swarmbench`): `fast` (REJECT for a request dropped
  by a choke, refused past the queue, or cancelled, as libtorrent does), `reqq` (told in the
  extension handshake, more is refused), and `chokes`: unchoke after a while, flap on and
  off, or follow an exact list of times. Every older scenario keeps its peers as they were.
- `swarmbench fit FILE...`: reads recordings and prints the swarm as a profile (JSON, the 10,
  25, 50, 75 and 90 % points of each measure, no piece or peer identities).
  `tools/swarmbench/real/seeds.json` is the profile of the eight recordings.
- `real-seeds`: a scenario drawn from that profile, 256 MiB in 1 MiB pieces, real speeds and
  real timing, so each seed is another swarm like the recorded ones. In the gate.
- `swarmbench run replay:FILE` plays one recording: each recorded peer joins when it did, has
  what it had, sends at its usual busy speed, stalls as often, and chokes us at its recorded
  times; the torrent is cut to 256 MiB, speeds and time stay real. `swarmbench replay FILE`
  lists the peers it would play; `swarmbench peers SCENARIO SEED` lists any scenario's.
- The best possible time of a swarm whose peers choke or come late adds up what the peers
  offer over time (each at its speed while there and unchoking, a flapping peer its share
  of time unchoked, a stalling one its time not stalled), capped by the line. Scenarios
  without such peers keep the old figure.

The replay checks itself: Membrane on the replays of three recordings got 5.2, 7.9 and
6.1 MiB/s, against 5.8, 7.1 and 6.9 MiB/s (median) on the real line. A replay is only the
first 256 MiB of the download, which starts slower, so about 10 % apart is as close as it
can get.

Membrane on `real-seeds`: 1 to 4 % from the best (seeds 1 to 3). It also found a bug the
made-up swarms never showed: at the end of some downloads, memory climbed to hundreds of MiB
(up to 429 MiB) and CPU time tripled, for several seconds. A peer with the fast extension
answers a cancel with a REJECT. A helping peer cancelled a block at its holder and asked for
it again at once, so the REJECT answering the cancel was taken as the refusal of the new
request: the piece was cancelled and asked for again, which brought the next REJECT, tens of
thousands of times a second. Now a peer's pending cancels are kept, and the first answer to
a cancelled block (REJECT or the block) is taken as the cancel's. Seed 3, six runs: 7.6 MiB
and 83.7 to 84.2 s every time (before: 7.6 to 429 MiB, 84 to 95 s). Real swarms can do the
same (libtorrent rejects cancelled requests), just at their slower round trips.

It found one more: now and then seed 1 took 177 s instead of 67 s (twice in about 15 gate
runs, both times the first run, both 176.9 s). The last piece sat for 106 s with fast seeds
connected and unchoked. Its holder, a slow peer that chokes on and off, rejected its blocks
and gave the piece up, so its first helper, the fastest seed, became the holder. That peer
had only asked for blocks from the far end; the ones the old holder had were asked of nobody
now. No other peer helps a holder faster than itself, and the new holder never looked at
its own piece again, so the piece waited until a new peer of unknown speed came along (176 s).
Now a peer that looks for its next piece first asks for any blocks of a piece it holds that
nobody asks for. A trace shows the same piece left with 10 such blocks in normal runs too:
usually another peer happened to save it.

What recordings from behind CGNAT still can't give: how peers that download from us choke us
(tit for tat). A recording of a swarm with many downloaders is next.

A hidden recording mode in Membrane, so the bench swarms can be built from real swarms instead
of guessed ones. It is turned on during a normal download, so it costs no extra data. It
records how the swarm behaves and nothing about who is in it or what is shared. The owner
hands recordings back, and `swarmbench` replays them or builds scenarios fitted to them. This
matters more the closer the engine gets to the best: the last few percent depend on how real
peers behave, and the made-up swarms only hold what we guessed.

It needs the own torrent loop (step 6, part 4): every peer event passes through that one task,
so the recorder is one call per event there and touches nothing else.

#### Turning it on

- Settings > App > Record downloads (read at start), or start Membrane with `--record-swarm`
  (or set `MEMBRANE_RECORD=1`); every torrent that downloads while it runs is recorded.
  Membrane must not be running already: a second start only hands its links to the running
  one. Recordings are kept two weeks, and 500 MB at most.
- One file per torrent per run, in a `recordings` folder next to the log
  (`%APPDATA%\Membrane\recordings` on Windows, `~/.local/share/membrane/recordings` on Debian),
  named by a random number, not the torrent.
- A recording ends when the torrent has finished and seeded 10 more minutes, when the torrent
  is removed or paused, when Membrane exits, or at 20 MB. It is written out every 30 s, so a
  crash loses at most that.
- Off costs nothing (one check per event). On: under 0.5 MB of memory per recorded torrent
  (the compressor's window), and no measurable CPU.

#### What is recorded

Two kinds of data: **events** when something happens (exact time, to the millisecond), and
**samples** for things that flow all the time (speeds, round trips), which as events would be
millions of lines.

| what | how | why the bench needs it |
|---|---|---|
| A peer connects: where we heard of it (tracker, DHT, peer exchange, local, incoming), TCP or uTP, IPv4 or IPv6, which extensions it offers, how many requests it takes | event | where peers come from and how fast |
| The client it says it is, with its version ("BitComet 2.07"), from its extension handshake or its peer id, at most 40 characters | event | whether some clients serve better than others |
| Its pieces at the start: all, none, or the exact set | event | rarity |
| Each piece it gets later (HAVE), batched per peer per second | event | rarity over time, how fast other peers progress |
| It chokes or unchokes us, becomes interested or not; we choke or unchoke it | event | choke timing, tit for tat |
| It rejects a request, stalls (no block for 2x its usual time), sends a bad piece (and whether the blame was clear) | event | rough peers |
| It leaves: who closed (it, us, timeout, error, ban) and how long it lived | event | churn |
| Its download speed to us and our upload to it, every second, only when it changed by more than 6 % or 10 s passed; with a flag that says whether we kept it busy the whole second | sample | peer speeds |
| Round trip from request to block: lowest and median over each 5 s | sample | round trips, jitter |
| Failed connection attempts, counted per 10 s by reason (timeout, refused, handshake) | counts | how many peers are reachable |
| Tracker replies: seeds and leechers it reports, peers it gave, interval (trackers are numbered, no addresses); DHT peers found per minute | event | swarm size beyond who we reached |
| Our own side: each piece we finish, our speed caps and connection limits, pause/resume | event | to line up what we saw with what we did |

The busy flag is what makes speeds usable: a peer that sent 50 KiB/s while we kept 20 requests
in flight can do 50 KiB/s; one that sent 50 KiB/s while we only asked for a little may do much
more. Without the flag the recording would copy our own picking back into the bench.

Not recorded: the blocks we asked for and from whom (that is our engine's behaviour, which
the bench produces itself, and it would be most of the file), and anything in the next section.

#### Privacy

- Peers are numbers 1, 2, 3… in the order we first see them, fresh for each recording. The
  same address keeps its number within one recording (so a reconnect is seen as one), but the
  address itself is never written, not even hashed.
- Not written: IP addresses, ports, peer ids, the info hash, the
  torrent's name, file names and sizes, tracker addresses, the date or the time of day
  (times count from the start of the recording), the country or the network.
- The torrent itself appears only as piece size and piece count, which the bench needs. That
  alone could match a public torrent, so recordings stay private: they go from the owner
  to the cloud session and are never committed. What goes into the public repo is the scenario
  fitted from them (distributions and timelines, with no piece count of the real torrent).
- `swarmbench dump <file>` turns a recording into plain text (one line per event), so the
  owner can see exactly what is in it before sending. At the end it sums up by client:
  peers, about how much came from them, top speed, stalls, refused requests, chokes and bad
  data.
- Client names and versions are written (the remote peer's software, not anything about the
  owner), because the best peers in real recordings seemed to run one client more than
  others. Recordings made before that have none.

#### The format

A small header, then one zstd stream of records.

- Header: `MBSR`, format version, Membrane version, OS (Windows or Linux), piece size, piece
  count, whether it started from a magnet link, whether incoming connections could reach us
  (behind CGNAT they can't), the caps and connection limits.
- A record: time since the last record in milliseconds (variable-length integer, usually one
  byte), one byte for the kind, then its fields, all variable-length integers.
- Speeds: one byte each, on a log scale in 3 % steps (1 KiB/s to beyond 10 GiB/s). The speed
  measurement itself is noisier than that.
- Piece sets: whichever is smallest of a bitfield, the list of pieces it has, or the list of
  pieces it lacks (each as the distance from the previous one). Seeds and empty peers cost one
  byte. A peer that reconnects is stored as the change from what we knew.
- HAVEs: per peer per second, the count and the sorted pieces as distances.
- Compression: zstd level 3 with a 256 KiB window, streamed and flushed every 30 s.

#### Size

Measured on made-up recordings written in this format (a simulator with realistic peer
counts, churn and piece mixes; real swarms are smoother, so these lean high):

| case | file |
|---|---|
| The test download: 795 MB image, 403 s at 2 MB/s, 99 peers at once (148 seen) | about 90 kB |
| An hour of downloading, 7 GB in 4 MiB pieces, 100 peers, 720 seen | about 400 kB |
| An hour of seeding to 100 leechers | about 480 kB |
| A huge swarm: 500 peers at once, 3,500 seen, 16,000 pieces, one hour | about 5.6 MB |

So a typical download is well under 1 MB. Most of the size is speed samples, HAVEs and the
piece sets of the peers we meet. The budget: **1 MB per recorded hour, 20 MB per file.** A
recording that runs over 1 MB in an hour switches to a lean mode for the rest of it: speeds
every 5 s, round trips every 30 s, and while downloading, no HAVEs for pieces we already have
(they don't change what we can fetch). The lean mode is written in the header, so the bench
knows.

#### How the bench uses it

- `swarmbench replay <file>`: the recorded swarm as a scenario. Each recorded peer becomes a
  bench peer that joins and leaves at its recorded times, starts with its recorded pieces and
  gains pieces when it did, sends at its recorded speed when kept busy, answers with its
  recorded round trips, and chokes us when it did. The real torrent is scaled to the bench
  (pieces mapped to fewer pieces by rarity rank, time scaled with them) so a replay runs in a
  minute or two, not the hour it took.
- `swarmbench fit <file>`: the same swarm as distributions (speeds, round trips, lifetimes,
  churn, choke patterns, how rarity changes) that a seeded scenario draws from, so a real
  swarm becomes many repeatable variations. Fitted scenarios are what go into `gate.py` (as
  `real-*`) and the public repo.
- The best possible time of a replayed swarm is computed like the others, so a recording
  gives a real gap to the best, not only a made-up one.
- Our own side (finished pieces, speed) lets the replay check itself: Membrane on the replay
  should land near what it did on the real line. If it doesn't, the replay misses something.

#### What the owner's recordings can't show

Behind CGNAT, peers can't reach us: every recorded peer is one we dialed, and we upload little.
So recordings show download-side behaviour well (speeds, choking, churn, rarity, round trips)
but say little about how peers answer our upload (tit for tat) or about incoming peers. The
header marks it, and those parts of the bench stay made-up until a recording from a reachable
line exists.

#### Building it

1. The recorder in the engine (behind the flag), the format, and `swarmbench dump`. Tested on
   the bench: a recording of a made-up swarm, read back, holds what the swarm did.
2. `swarmbench replay` and `fit`, checked on recordings of the made-up swarms first: replaying
   `mixed` should give `mixed`'s times.
3. The first real recording: a normal download on the owner's line with the flag on (no
   extra data; any download the owner makes anyway). Then the first `real-*` scenario.

Bench: the gate stays the same with recording off (it is off in the gate); with it on, no
scenario may slow down past the noise band.

### 7. Upload under tit for tat

The largest gap (248 %). `tft`'s best (21 s) is reachable: 20 KiB/s to each of 20 peers is
400 KiB/s of a 1 MiB/s line.

- The choker keeps every peer that sends back, giving each the least that keeps it sending
  (learned per peer: when it chokes us, raise its share), instead of filling the line for a few.
- Leave room on the upload line: our own requests and HAVEs go ahead of piece data in the
  write queue, and upload stays a little under the cap so they never wait behind it.
- Seeding keeps today's rule (upload to whoever takes it fastest).

Must improve: `tft` (target under 25 %, both variants from step 2). Must not regress: `seeder`,
`mixed`, `rare`.

### 7b. Upload to the peers that give back (done)

Found by the first recording of a real swarm among leechers (4 GB, 2 seeds and 26 leechers
on the tracker, upload capped at 2.4 MiB/s in the app). Two partial peers sent us most of the
torrent. We uploaded 1.15 GB, but about half went to peers that sent us next to nothing, while
the second-biggest source got 28 MiB from us and choked us four times for about 10 s.

The cause was the upload queue: one queue per torrent, first come first served, behind the
cap. A peer that keeps 2000 requests open fills it, and everyone else's blocks wait behind
seconds of its data. Choking decides who may ask, not who gets the bandwidth.

Now each peer has its own queue, and the next block goes by weighted fair queueing: a peer's
weight is an even share (a quarter of the upload, split among the peers asking) plus the rest
in proportion to what it sent us over about the last 10 s. While seeding nobody sends, so
every peer gets the same share. Blocks for a peer we have choked are refused at once,
without waiting for (and using up) the cap. Without a cap every block goes at once, as before.

`real-tft` (new in the gate) is shaped on that recording, at a quarter of its speeds: one fast
partial peer with half the pieces, one partner behind a 400 ms round trip, a slow seed, four
small traders, and three peers with 250 requests open that never unchoke us. The partners
choke the client whenever it gives them too little over 10 s. Membrane is capped at
600 KiB/s up.

| | seed 1 | seed 2 | seed 3 |
|---|---|---|---|
| before (one queue) | 136.8 s | 158.7 s | 147.2 s |
| after | 84.9 s | 90.9 s | 94.3 s |

Its best (59.6 s) adds up every peer's speed and ignores which pieces each has. After the
fix every peer sends at its full speed for nearly the whole run (the fast peer runs out of
pieces to give at about 45 s), so the gap left is the bound's, not the client's.

### 8. First seed: each piece once (done)

When Membrane is the only seed (a torrent it just made), it sends each piece once before any
piece twice, and tells each peer only about pieces nobody has yet (BEP 16, super-seeding), on
by itself while no other seed is around.

Must improve: `seeder` first copy (target under 3 %) and every peer done (under 5 %). Must not
regress: `tft`, upload on the other scenarios.

**Built** (`torrent/live/superseed.rs`, hooks in the download loop):

- On when a torrent starts with every piece. New connections hear "have none" (or no
  bitfield) instead of "have all".
- Each peer is offered one piece with a HAVE: the one the fewest connected peers have, offered
  to the fewest others. When the peer has it, it gets the next: when we have sent it every
  block of the piece, or its HAVE comes from a trade. Not only on its HAVE: clients don't
  announce a piece to a peer that says it has it (a Membrane downloader stopped after one
  piece).
- Each piece a peer finishes within a second of the offer lets it have one more offered at
  once (up to 64), one taking over 4 s halves that; past the first, only pieces offered to
  nobody else. One at a time left a fast peer idle between pieces: in the interop swarm
  qBittorrent took 60 s for the 180 MB it gets in 2 s from a plain seed; with the window,
  3.1-3.5 s (Transmission 14.2-14.6 s, was 15.1).
- A peer alone with us is offered pieces in order: rarity means nothing yet, and a download
  that streams wants them so (the in-order test got them scattered).
- `SessionOptions::no_super_seed` turns it off (the tests of plain seeding messages).
- Off for good as soon as every piece is at some connected peer: the first copy is out.
  Each peer then gets HAVEs for the pieces it still lacks, and new connections hear "have
  all" again. With another seed in the swarm that happens as soon as its bitfield arrives,
  so a restart in a healthy swarm costs a few seconds of hidden pieces, not more. A peer
  that connected just before the end and was missed is told everything when its bitfield
  comes in.
- Seeding after finishing a download never super-seeds: every piece came from someone.

`seeder`, first copy: 42.9 / 42.9 / 42.8 s before, 33.0 / 32.9 / 32.9 s after (seeds 1-3),
2.8 % from the best, with exactly one copy's worth uploaded by then. Every peer done is the
same as before, 12-14 % from its bound: our upload runs at the cap to the end, and the rest
is the peers trading among themselves. Staying in super-seeding until the end gained 2 %,
not worth hiding pieces in real swarms, so that target stays open.

### 9. Rough swarms

- A stalled peer (no block for 2x its usual time) gives its blocks to others at once and gets
  fewer requests until it recovers, instead of waiting for the 3 s stuck rule.
- Peers that leave and come back reconnect right away, with what we knew of them kept.
- Round trip per peer from its jitter, not only its average.

Must improve: `rough` (target under 2 %, see below). Must not regress: `start`, `rare`.

**Where `rough` loses time** (main at v0.1.3, seeds 1-3, plus a swarm recording and a
download-loop trace of seed 1):

| seed | Membrane | best before | gap before | best now | gap now |
|---|---|---|---|---|---|
| 1 | 47.0 s | 42.69 s | 10.1 % | 44.77 s | 5.0 % |
| 2 | 47.1 s | 42.69 s | 10.2 % | 45.25 s | 4.0 % |
| 3 | 44.9 s | 42.69 s | 5.1 % | 43.30 s | 3.6 % |

- **Half the gap was the bench.** Its best was the line alone, since no peer in `rough`
  chokes. Adding up what the peers offer over time (stalls and time away included) still
  gives the line, but only because it counts the corrupt peer (1 MiB/s, half its pieces
  wrong) as if all it sent were good. Every client bans it at its first bad piece (Membrane
  at 0.3 s, and again at 4.5 s when it comes back), and its good pieces can't be told from
  its bad ones before they arrive. Without it, the other peers offer less than the 3 MiB/s
  line from about 25 s to 40 s, while the partial peers are away. The best now leaves out a
  peer that sends at least 10 % of its pieces wrong. No other scenario's best moves
  (`real-seeds`' 2 % peers stay in). On the baseline's times, the gap is 3.2 % (it was
  8.2 %), and the rivals' 46.6-48.9 s in [Engine race](Engine-race.md) are 4-9 % from it.
- **What is left, about 2 s in seed 1:** about 0.8 s of idle line in the last 2 s, about
  0.6 s of line left unused mid-download while some peer is stalled, 0.2 s of bad data (one
  bad piece before each of its two bans), and small idle gaps.
- **The tail waits on our own queues.** Under the line cap, every peer's round trip reads
  about 2 s (its lowest is 30-400 ms). That is `REQUEST_QUEUE_SECS`: 2 s of each peer's
  speed stays asked for, and with the line shared, every request waits behind all the
  others. In the last 2 s, every block left is already promised to some peer. A hand-over
  only happens when the helper would be 2x sooner (`HAND_OVER_MARGIN`), and the helper's own
  2 s queue makes that rare. When a peer stalls there (seed 1: peer 20 at 44.1 s), its blocks
  wait for it. The trace shows helpers moving one block every 25-50 ms toward the end, each
  behind 2 s of their own.
- **Peers that come back don't depend on us.** In `rough`, the partial peers that leave dial
  us again when they return (incoming, as new peers). Our redial backoff doesn't affect this
  scenario. Keeping what we knew of a returning peer still helps, but `rough` can't measure it.

**Revised order:**

1. Bench: leave the corrupt peer out of the best (this note's PR).
2. Request queue sized from each peer's lowest round trip, not a fixed 2 s: enough to cover
   the lowest round trip plus its jitter at its speed, so the line stays full with a fraction
   of the queue. That shortens the tail and makes every hand-over cheaper. It replaces the
   "round trip from jitter" item.
3. A stalled peer (no block for 2x its usual gap) hands its blocks over at once and gets a
   small window until it sends again.
4. A returning peer keeps its history (speed, round trip, bad pieces), matched by address.
   Judged on a new case in the bench, since `rough` doesn't show it.

**Tried: shorter request queues** (item 2). Queues sized as 2 lowest round trips plus 0.4 s,
at least 0.75 s, brought every round trip under the line cap from about 2 s down to 0.6-1 s,
and the line idled about 0.3 s less at the end of `rough`. Finish times stayed within
`rough`'s noise (2-5 s from run to run on the same code), and `slowtail` came out 0.05-0.17 s
slower in every run with any floor under 2 s (12.09-12.23 s against 12.04 s). Not kept.

**A real tail.** A recording of a 447 MiB download from four seeds (15 MiB/s at its best)
reached 98 % at 38 s, then took 5 s for its last 10 pieces. During those 5 s, the fastest seed
(6 MiB/s, 67 ms round trip) had nothing asked of it. The last pieces sat with a seed that had
slowed to 80-200 KiB/s without stopping, so its averaged speed still said it would be sooner.
That seed also refused 100-150 requests at a time about every 8 s, without choking. Neither a
replay of the recording (each peer at its average speed) nor any made-up scenario reproduces
this yet.

**Built** (`torrent/live/download.rs`, the hand-over check):

- A peer with requests out and no block for twice its usual gap (at least 0.5 s) has
  stalled. Its blocks go to any helper, whatever the helper's own queue, instead of waiting
  until the helper would be twice as quick.
- A peer's speed for the hand-over check is also capped by what it sent since its last
  measure, so a holder that slows down looks slow within half a second, not after its
  average catches up.

The request queue stays at 2 s. No bench scenario shows a change (see the PR for the gate),
because none has a holder that slows down near the end. A later real download should show
whether the tail of the recording above is gone.

### 10. Own storage, sockets, local discovery and UPnP

- Storage: `bt/file_ops.rs`, `bt/storage` and the fast-resume bitfields replaced by
  `storage`. Files open only when a piece in them is read or written, and close when idle, so
  a 60,000-file torrent doesn't open 57,000 files at start (the slow start in PR 91's notes).
  Writes stay shared with other programs (PR 19: never block other programs).
- Sockets: listening and connecting on IPv4 and IPv6, replacing `bt/listen.rs`,
  `bt/stream_connect.rs` and `librqbit-dualstack-sockets`.
- Local discovery (BEP 14) and UPnP port mapping: small protocols, own versions.

Must improve: start time with 200 saved torrents and the 60,000-file one (window at once,
restore under 1 s for the 200). Must not regress: every scenario, `many` RAM.

**Storage (done).** The file handling itself was already Membrane's own (`storage/`: files
opened when used, closed when a file completes, when the torrent pauses and after 30 s
unused; another program's delete or change stops the torrent instead of being undone). What
was left of `bt/storage` were the traits the torrent calls it through and the check trait.
They are now Membrane's own in `storage/seam.rs` and `storage/check.rs`. The storage factory
is a plain trait object (`create` returns `Box<dyn TorrentStorage>`) instead of a generic
with type-id lookups that nothing used. No behaviour changes: interop is byte-identical.

**Sockets (done).** `net/` replaces `bt/listen.rs`, `bt/stream_connect.rs` and the direct use of
`librqbit-dualstack-sockets` (uTP still pulls it in until uTP is our own). `net/socket.rs` binds
one IPv6 socket that takes IPv4 too and hands back v4-mapped addresses (`::ffff:a.b.c.d`) as
plain IPv4, so a peer is never counted twice; the UDP tracker socket is the same kind. Dialling
is unchanged: TCP first, uTP beside it after 1 s or once TCP fails, first to connect wins. One
fix on the way: when TCP failed before uTP had started waiting, uTP waited the full second
anyway; the signal now keeps until uTP looks. `bt/` is gone; the librqbit notice for the files
still derived from it (trackers, peer exchange, metadata, the connection) is
`crates/membrane-engine/LICENSE-librqbit`.

**Local discovery (done).** `net/lsd.rs`, BEP 14: each torrent is announced to
239.192.152.143:6771 (and ff15::efc0:988f) on every interface at start and every 5 minutes; a
search heard for a torrent we have gives that peer and is answered at most once a second per
torrent, so the other side learns of us at once. Own messages are skipped by a random cookie.
The socket shares port 6771 (SO_REUSEADDR and SO_REUSEPORT), so another client on the same
machine still hears the group. Several `Infohash` lines in one message are read (BEP 14 allows
it).

**UPnP (done).** `net/upnp.rs`: an SSDP search for the WAN IP (v2, v1) and PPP connection
services, the router's description read for the control URL, and `AddPortMapping` for our
address on the router's side. Two changes from before: UDP is mapped too when uTP listens
(only TCP was), and the lease is 20 minutes renewed every 10 (was 1 minute every 30 s). A
router that only takes permanent mappings (error 725) gets one. Tested against a fake router
(`maps_tcp_and_udp_on_a_router`, `falls_back_to_a_permanent_mapping`); a real router check
needs the owner's network.

**Start time (met).** `examples/restore_time.rs` makes 200 small torrents and one of 60,000
files, all seeding, then times restarts: the engine is up in 70 ms (the window can show),
every torrent is listed and the restore done at 0.32 s, and all are seeding at 0.44 s (this
container, 3 runs within 10 ms). The lazy file handling did this before the step began; the
example keeps it measured.

### 11. Close the milestone

- Bench: every scenario, seeds 1-5, against the v0.1.0 engine and the rivals; results into
  [Engine race](Engine-race.md).
- One small real-swarm check on the owner's line (under 2 GB, asked first) that nothing broke
  and memory is where the bench says.
- `bt/` and its librqbit licence notice removed if no derived code is left. If some is (DHT and
  uTP still come from librqbit crates), the notices stay where the code is.
- Docs: how the engine is built, in `docs/engine`.

**Done.** The race (every scenario, seeds 1-5, against v0.1.0 and seven other engines) is on
[Engine race](Engine-race.md#end-of-shalidors-insights-2026-12-15): Membrane fastest or level
in every scenario, 7-15 MiB throughout. The real-swarm check: a 795 MB installer in 232 s at
3.4 MB/s (cap 4 MB/s), peak 13.6 MiB, as the bench's load test says. `bt/` is gone; the
librqbit notice is `crates/membrane-engine/LICENSE-librqbit` for the files still derived from
it. The engine's map is `docs/engine/README.md`.

Left for later: the real download stalled twice early on (6 s and 12 s) while a build ran on
the same machine; `realswarm.py` doesn't log peers, so whether those were Membrane's is open.

## After Shalidor's Insights

- **DHT** (BEP 5) and **uTP** (BEP 29, with LEDBAT): the last librqbit crates. Both need a
  bench of their own first (a made-up DHT, uTP under loss and delay), so they are a milestone
  of their own.
- **Hole punching** (BEP 55, `ut_holepunch`): done ahead of the milestone, on librqbit's uTP
  (see [Handoff](Handoff.md)), with `tools/interop/holepunch.py` as its test. Why it was wanted: a real
  recording of a fresh swarm (277 MiB, owner behind CGNAT) got nothing for 887 s: none of the
  124 peers we reached had a piece, 956 dials failed, and the seeds the trackers counted were
  never reached. A peer connected to both sides can help two peers behind NATs open a direct
  UDP path; without it, seeds behind a NAT are invisible to users who can't take incoming
  connections. The milestone needs a bench scenario for it: seeds that only take uTP after a
  hole punch, a client that can't be reached.
- Then the features waiting behind the engine: BitTorrent v2 and the redesign waves.

## Order and size

Steps 1 and 2 first (small, a day or two). Steps 3 and 4 are the foundation and mostly
mechanical. Steps 5 and 6 are the heart and the riskiest; 7, 8 and 9 are where the large gaps
close and depend on 6. Step 10 can run in parallel with 7-9. Roughly 15-20 pull requests.
