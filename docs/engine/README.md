# How Membrane's engine is built

Membrane is three crates:

| crate | what it is |
|---|---|
| `membrane-engine` | The BitTorrent engine: sessions, torrents, peers, pieces, files, trackers. No UI. |
| `membrane-core` | What the app sees of the engine: `Engine::start`, add, pause, snapshots of the list and of one torrent's detail. It owns the async runtime (two worker threads). |
| `membrane-app` | The desktop app (Tauri, with a Svelte window in `ui/`). It only talks to `membrane-core`. |

This page is about `membrane-engine`. Each module's own documentation (`//!` at the top of
its `mod.rs`) says what it does in detail; this is the map.

## The parts

```
                    session ─────────── store (state folder)
                   /   |    \
     net (listen,    tracker  exchange (metadata, peer exchange)
     dial, LSD,        |         |          dht
     UPnP) ─────────── torrent ──┴──────────┘
                    /   |    \
               storage pieces picker   choke   traffic   record
                        |
                       wire (one task per peer connection)
```

- **`session`**: the list of torrents and everything shared between them: the listeners,
  DHT, local discovery, UPnP, the trackers' sockets, the speed caps. Adding, removing,
  pausing and bringing saved torrents back at start (in the background: the window doesn't
  wait).
- **`torrent`**: one torrent, in one of Checking, Paused, Live or Error. `torrent/live/` runs a
  started torrent; its `STATE.md` says who owns what.
- **Hole punching** (BEP 55, `torrent/live/holepunch.rs`): two peers that can't reach each
  other (both behind routers or a provider's shared address) meet through a peer connected to
  both. As relay we tell each of two of our peers to connect to the other; when a dial fails
  to a peer whose exchange flag says it can be punched, we ask the peer that named it for a
  rendezvous; told to connect, we dial over uTP at once while the other side dials us, so
  both routers open. The dial sends a quick burst of SYNs (0, 0.25, 0.5, 1, 2, 4, 8 s),
  each under its own connection id (libtorrent opens a second connection for a repeated
  SYN); the first answered wins. The two sides' SYNs usually cross, and both keep the same
  connection by libtorrent's rule: the lower port keeps the one it dialed and leaves the
  peer's SYN unanswered, the higher port takes the one it was dialed on (answering the
  handshake there) and answers no other SYN of that peer for a while. Off with peer
  exchange (and for private torrents).
- **`wire`**: a peer connection from the first byte to its end: handshakes (plain or
  encrypted, MSE), messages, keep-alives, timeouts. It doesn't decide anything; what the
  peer says goes to the torrent.
- **`pieces`**: the piece map: pieces we have, want, have queued, and the blocks written of
  those under way.
- **`picker`**: which piece a peer takes next: files in their order and priority, rarest
  first, in-order mode for streaming, taking over from a stuck peer.
- **`choke`**: who we upload to (tit for tat, with a slot count that grows while peers take
  their share).
- **`traffic`**: speed caps and byte counts, per torrent and for the session.
- **`storage`**: the files on disk, opened only while used, never locked against other
  programs, checked at start.
- **`tracker`**: HTTP and UDP announces, each tracker on its own schedule. A hybrid torrent
  announces, looks itself up in the DHT and is scraped under both info hashes, and takes
  peers that connect with either (BEP 52).
- **`exchange`**: what peers swap besides pieces: a magnet link's metadata (BEP 9), a v2
  torrent's missing piece layers (BEP 52 hash requests, `exchange/layers.rs`; each range is
  proven against its file's root, and the layers are written into the kept .torrent) and
  peer lists (BEP 11), with each peer's flags (seed, uTP, hole punching, reachable). A running
  v2 or hybrid torrent answers peers' hash requests from its piece layers (`meta/hashes.rs`),
  64 a second per peer at most.
- **`net`**: dual-stack TCP and UDP sockets, uTP (`net/utp/`, one UDP port with the DHT),
  the TCP and uTP listeners, dialling (TCP, then
  uTP; uTP first to internet peers while nobody from the internet has reached our TCP port;
  uTP only, with a burst of SYNs, to punch a hole), local service discovery (BEP 14) and UPnP
  port mapping.
- **`store`**: what is kept between runs in the state folder: `torrents.json`, each torrent's
  `.torrent` file and its finished pieces (`.bitv`). Every write is atomic.
- **`meta`**, **`bencode`**: info hashes, .torrent files (v1, v2 and hybrid; v2 Merkle trees
  in `meta/merkle.rs`), magnet links, and their encoding.
- **`webseed`**: web seeds (BEP 19 `url-list`, BEP 17 `httpseeds`, `ws=` in magnets). Each
  joins the torrent as a peer that has every piece and never chokes, at a made-up address in
  the discard-only IPv6 block that peer exchange leaves out; dialing it opens an in-memory
  pipe to a task that speaks the peer protocol on one side and HTTP range requests on the
  other. Nothing in the download loop knows about HTTP.
- **`record`**: swarm recording, a hidden mode that writes down how a real swarm behaves
  (anonymised), for fitting bench scenarios.

Parts plug into the torrent through traits in their `seam.rs` (`StorageFactory`,
`PiecePickerFactory`, `ChokerFactory`, `PeerWire`, `MetadataFetcher`, `PeerExchange`,
`TrackersFactory`). The session is handed one of each in `SessionOptions::parts`
(`Parts::standard` gives Membrane's own); tests swap single parts for fakes.

## A running torrent

One **download loop** task per torrent (`torrent/live/download.rs`) decides everything about
downloading. Peer connections are tasks of their own that only read and write their socket;
what a peer says (its pieces, choking, each block it sends) reaches the loop as an event, in
the order it was sent. Nothing a peer does waits on a lock another peer holds.

How a block comes in:

1. The loop picks a piece for a peer (the picker) and keeps about 2 s of that peer's speed
   in requests (`REQUEST_QUEUE_SECS`; at least 4, 16 at first).
2. The block arrives on the peer's connection, which asks the loop whether to write it. A
   block is written once, by the connection that has it.
3. When the piece's last block is on disk, it is checked off the loop (SHA-1; a v2-only
   torrent by Merkle tree against its piece layer, `meta/piece_hash.rs`). A good piece
   is announced to peers (HAVE); a bad one counts against the peer that sent it (banned at
   2), or is fetched again from one peer if several sent parts of it.

Near the end, a block can be handed over: when another peer would deliver it at least twice
as soon (by its speed and round trip), it is asked there too and the slower request is
cancelled. A peer that sent nothing for twice its usual gap (at least 0.5 s) counts as
stalled and its blocks go to others at once.

Uploads have one task per torrent (`upload.rs`): requests wait for the torrent's cap, then
the session's, and peers take turns by weight (an even share plus the rest by what they send
us), so a peer with a deep request queue can't take the whole upload.

The rest of the engine (the detail view, bitfields, stats) reads a published copy of the
piece map (atomics, no lock).

## Where it came from

The engine began as a fork of librqbit 9.1 (Apache-2.0). Every part has since been rewritten,
so it is all Membrane's own code, under Membrane's licence, with no librqbit crates.

- The DHT (`dht/`: read-only per BEP 43, IPv4 and IPv6, BEP 42 ids preferred) and uTP
  (`net/utp/`: BEP 29 with LEDBAT, on the one UDP port it shares with the DHT) are Membrane's
  own too.
- Files an older Membrane saved still read: the torrent list (`store/migrate.rs` takes
  librqbit's `session.json`) and the DHT's nodes (`dht/store.rs` takes librqbit-dht's
  `dht.json`).
- The bench (`tools/swarmbench`) uses `librqbit-utp` for its made-up peers, as another
  client's uTP to talk to. It is not part of the app.

## How it is measured

- **`tools/swarmbench`**: made-up swarms on localhost (no internet traffic), from scenarios
  fitted to real recordings. The swarm measures every client the same way. `bench.py` races
  clients; `gate.py` compares a build with `docs/engine/baseline.json` on every metric the
  bench records (finish, 90 %, rare pieces, first block and piece, first copy out, memory),
  each with its own noise band, and says "same", "better" or "worse" per scenario; a "worse"
  is re-run once and counts only if it comes back. `test_gate.py` checks those verdicts. The
  scenarios and the race results are on the wiki's Engine race page. The `dht-*` scenarios
  hand the client a magnet link with no tracker: it finds the peers on a made-up DHT of 1000
  nodes (`tools/swarmbench/src/dht.rs`) and has to dial them, as behind CGNAT. They measure
  the time to the first DHT peers and the queries it took.
  In the `utp-*` scenarios the peers speak only uTP, behind a relay with delay, loss and a
  queue in front of the line (`tools/swarmbench/src/utp.rs`); `utp-seed` shows how long the
  client's own uTP packets wait in its line's queue.
  `webseed` has a web mirror (HTTP, served by the swarm) beside a few slow peers, nobody able
  to connect to the client.
  `seed12` is the private-tracker race behind CGNAT: nobody can connect to the client, so it
  dials what the tracker hands out (every 30 s), downloads, then seeds until it has uploaded
  1.2 times what it got, while two rival uploaders serve the same leechers and most leechers
  arrive late. It measures the time to ratio 1.2 and 1.0, against uploading 1.2 copies at the
  full upload line.
  `v2-mixed` and `hybrid-mixed` are `mixed` with a v2-only and a hybrid torrent (BEP 52), the
  same swarm, so their times read against `mixed`'s. `v2-start` is `start` from a `btmh`
  magnet link: the metadata has no piece layers, so the client asks the seeds for them with
  hash requests first; it shows how many it sent (`hash_requests`, one per range of 512 is
  ideal).
- **`tools/interop`**: real qBittorrent and Transmission in Docker, transferring both ways,
  byte for byte. `--version v2` or `hybrid` makes the torrents BEP 52 ones (Transmission has
  no v2, so a v2 run is Membrane and qBittorrent alone).
- **`tools/interop/holepunch.py`**: two made-up home routers (Linux NAT) in Docker, a relay on a
  made-up internet, and a seed and a downloader behind the routers that can only meet by
  punching a hole; each role played by Membrane or qBittorrent.
- **`examples/restore_time.rs`**: how long a restart takes with many saved torrents.
- **`examples/upnp_check.rs`**: one UPnP mapping against the real router, step by step.
- **Fuzzing** (`crates/membrane-engine/src/fuzz.rs`): broken input for everything that reads
  what peers, DHT nodes and trackers send, for magnet links and .torrent files. The engine's
  tests run a short round; `cargo +nightly fuzz run <target>` in `crates/membrane-engine`
  looks for as long as it is let.
- **Swarm recordings** (`record`): the real swarms the scenarios are fitted to.

Every engine change runs the gate (each scenario, seeds 1-3, twice) and interop before it
merges; the numbers go in the pull request.
