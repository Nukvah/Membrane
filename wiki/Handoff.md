Where the project stands and how to carry on, for anyone (person or coding agent) picking up
Membrane. Written at v0.1.3 (2026-12-14). Read this page first, then the pages it links to.

## In one paragraph

Membrane is a light BitTorrent client for Windows and Debian, in Rust, with a Slint UI. v0.1.3
is released (Windows installer, `.deb`, signed apt repository, in-app updater). Until the
engine is entirely Membrane's own, the project takes only bug fixes and engine work, no new
features. The engine milestone [Shalidor's Insights](Shalidors-Insights.md) has steps 1 to 8
done; **step 9 (rough swarms) is next**, then 10 (own storage, sockets, LSD, UPnP) and 11
(close). After that comes the DHT/uTP milestone (hole punching is in already).

## Rules that hold everywhere

These come from `CLAUDE.md` and from decisions the owner made. Follow them without asking.

- **Nothing personal in the repository**: no real names, personal e-mail, local paths or
  machine details. In tests, comments and examples, use made-up names ("Starfall",
  "Moonforge"), never real titles, authors or people. "Shalidor's Insights" is the one
  allowed exception.
- **Commits** by an agent are authored `Claude <noreply@anthropic.com>` and end with
  `Co-authored-by: Xzpy909 <217505861+Xzpy909@users.noreply.github.com>`. Never put a link to
  a chat or session in commits, PRs or anything pushed. Read the diff for all of this before
  pushing.
- **Docs go in `wiki/`**, which a workflow publishes to the GitHub wiki on every merge to
  `main`. Edits on the wiki website are overwritten.
- **One PR per change, based on `main`.** Don't stack PRs on other branches: the owner merges
  into whatever base the PR shows. The owner reviews and merges, and is set as the assignee.
- **Releases are tagged by the owner only.** Prepare a release PR, and the owner tags it and
  publishes the draft (see Releasing below).
- **Ask before** anything that can't be undone or reaches outside the repository: tags,
  releases, real-swarm tests on the owner's line, changes to secrets.
- **Real-swarm tests**: always say when one should be run, why, and how big. They use the
  owner's capped home line: under 2 GB each, asked for first. The test machine can't take
  incoming connections, so upload and incoming-peer paths are tested locally (bench
  `startin`, interop) instead.
- Licence: MIT OR Apache-2.0. Files derived from librqbit (Apache-2.0) say so in their first
  lines; the notice is `crates/membrane-engine/LICENSE-librqbit`.
- No milestone or history notes in code comments; history belongs in PRs and the wiki.

## The code

| Where | What |
|---|---|
| `crates/membrane-engine` | The engine, almost all Membrane's own. `torrent/live/download.rs` is the download loop (one task owns requests, endgame, writes, checks); `upload.rs` the upload queues (weighted fair queueing); `superseed.rs`; `choke/`, `picker/`, `pieces.rs`, `wire/`, `tracker/`, `meta/`, `session/`, `record/` (swarm recording), `storage/` (files on disk), `net/` (dual-stack sockets, listening, dialling, local discovery, UPnP). |
| `crates/membrane-core` | The API the app uses, plus examples used as test tools: `interop_peer`, `local_swarm`, `crowd`, `soak`. |
| `crates/membrane-app` | The Slint desktop app: UI, tray, settings, importer, updater. |
| `tools/swarmbench` | The made-up-swarm benchmark (`bench.py`, `gate.py`, `realswarm.py`) and the swarm recording tools (`dump`, `fit`, `replay`). |
| `tools/interop` | qBittorrent and Transmission in Docker against the engine; `baseline.py` for memory under load. |
| `packaging/` | NSIS installer, `.deb`, metainfo, man page, update signing. |
| `docs/releases/X.Y.Z.md` | Release notes; their `- ` lines are what the app shows under What's new. |

Build and run: [Build and run](Build-and-run.md). Environment variables and local swarms:
[Development](Development.md).

## How an engine change is judged

The engine's goal (owner's decision) is to come **as close as possible to the theoretical
best** in every bench scenario, not only to beat other clients, within the memory budget
(under 90 MB under load, 30 MB idle, 40 MB light use, flat over time).

1. Build, then `cargo test` and `cargo clippy --all-targets`.
2. `python3 tools/swarmbench/gate.py --repeat 2 --ram`: every scenario, seeds 1-3, two runs
   each, against `docs/engine/baseline.json`, plus memory under load. About 50 minutes. Each
   line says better, same or worse against a noise band.
3. If the change is meant to improve a scenario, `gate.py --save` (only for that scenario,
   with `--scenarios`) so the new baseline lands with the PR.
4. Anything that touches the wire, storage or the torrent loop: `tools/interop/interop.py`
   (needs Docker; start it with `nohup setsid dockerd > /tmp/dockerd.log 2>&1 < /dev/null &`,
   and `docker rm -f membrane-interop-qbit membrane-interop-tr` after an interrupted run).
5. Write what changed and why into the step's section of
   [Shalidor's Insights](Shalidors-Insights.md), with the numbers.

Bench gaps to the best now (seeds 1-3): rare, mixed, slowtail, start, startin under 1 %;
tft 1 %; many 1 %; seeder first copy 3 % (every peer done 12-14 %, target under 5 %);
real-seeds 1.5 %; rough about 4 % (step 9's target: under 2 %; it read 10 % before the
best stopped counting the corrupt peer); real-tft about 50 % (its
"best" ignores which peer has which piece, so it is not reachable). Load memory 13.6 MB.

A small rise in `startin`/`slowtail` memory (about +0.8 MiB) shows up from run to run on the
same code; check main back to back before treating it as real.

## Swarm recordings

Settings > App > Record downloads (or `--record-swarm`, or `MEMBRANE_RECORD=1`) makes the app record how each swarm behaves
(speeds, chokes, round trips, piece spread, the other peers' client names; no addresses or file names) into `.mbsr`
files. The owner records on real downloads and hands them back; `swarmbench fit` and `replay`
turn them into the `real-*` scenarios. Recordings stay private: only fitted scenarios are
committed. What the recordings taught so far is in the 6b and 7b sections of
[Shalidor's Insights](Shalidors-Insights.md).

## Releasing

1. A PR that bumps the version in the three crates (and `Cargo.lock`), adds
   `docs/releases/X.Y.Z.md`, and updates `packaging/linux/changelog`, the metainfo
   `<releases>`, `packaging/linux/membrane.1` and the file names in `packaging/README.md`
   (PR 117 is the model).
2. After it is merged, the owner tags `vX.Y.Z` on the merge commit. `package.yml` builds a
   draft release with the installer, the `.deb` and the signed `latest.json`.
3. The owner publishes the draft. That deploys the apt repository and tells the in-app updater.

## What is next

- **Shalidor's Insights is complete** (steps 9-11: rough swarms, own storage, sockets, local
  discovery and UPnP, the closing race on
  [Engine race](Engine-race.md#end-of-shalidors-insights-2026-12-15) and
  `docs/engine/README.md`).
- **Open**: the real download in the closing check stalled twice early on (6 s, 12 s) while a
  build ran on the same machine. `realswarm.py` doesn't log peers yet; worth adding before the
  next real-swarm check.
- **Hole punching** (BEP 55) is in, on librqbit's uTP: Membrane relays rendezvous, asks for one
  when a dial to a punchable peer fails, and punches when told to. While nobody on the internet
  has reached our TCP port, uTP goes first to internet peers, so they know us by our uTP
  address. `tools/interop/holepunch.py` tests it in Docker behind two made-up home routers, with
  Membrane or qBittorrent in each role. Not yet seen on a real swarm from behind CGNAT: worth a
  small real-swarm check (asked for first).
- **Next milestone: DHT and uTP of Membrane's own.** They need a bench of their own first.
- Left over from v0.1 and open questions: [Roadmap](Roadmap.md).

## Lessons that cost time

- At the end of a download, every block that is cancelled, rejected or handed to another
  peer must end up asked of someone. Three bugs so far were blocks or answers getting lost
  there: the reject storm (PR 113), and a promoted holder that never asked for its piece's
  remaining blocks (PR 118). A trace of `membrane_engine::torrent::live::download=trace`
  through `interop_peer` (`MEMBRANE_TRACE`) shows who asked for what.
- A rare slow bench run is worth chasing: it is usually a real stall that a real swarm would
  hit more often.
- Super-seeding: other clients don't send a HAVE for a piece to the peer that claims to have
  it, so a piece counts as delivered when its last block is sent.
- In the cloud container: no IPv6 (`tools/swarmbench/v6shim.c` via `LD_PRELOAD` for clients
  that need it); `target/` grows past 50 GB, so delete `target/debug/incremental` when the
  disk fills; tags can't be pushed from there.
