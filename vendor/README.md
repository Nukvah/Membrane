# Vendored crates

## librqbit 9.1.0 (moved into membrane-engine)

librqbit 9.1.0 (Apache-2.0) was vendored here as `librqbit/`. M7.5 part 3 moved its code into
`crates/membrane-engine/src/bt` (the notice is in `bt/LICENSE`), so `vendor/librqbit` is gone and
the workspace no longer depends on the `librqbit` crate. Peers still see the client as
"rqbit 9.1.0". Before the move, part 3 deleted what Membrane never built: the HTTP API and its
client (`http_api*`, all of `api.rs` but `TorrentIdOrHash`), the Postgres session store, the UPnP
media server adapter, the folder watcher, the tracing setup helpers, the web UI build script,
librqbit's end-to-end tests (they never built here), and the features and dependencies only
those used. Step 3a deleted the rest of what was never turned on: the `disable-upload`,
`timed_existence`, `async-bt`, `storage_examples` and `storage_middleware` features with their
code (storage examples and middleware), and uTP's metrics export. With the move, the inline tests that needed the missing test files went too, and
so did two switches for librqbit's own benchmarks.

The first commit that added `vendor/librqbit` has the crate unchanged, so `git diff` against
that commit (and against `bt/` after the move) shows everything Membrane changed. The changes,
mostly aimed at memory in real swarms (paths are under `crates/membrane-engine/src/bt`):

| Change | Where | Why |
|---|---|---|
| Session-wide peer limit (`SessionOptions::peer_limit_total`) | `session.rs`, `torrent_state/live/mod.rs` | librqbit only limits peers per torrent. Membrane uses 500 in total, like qBittorrent. |
| One retry queue per torrent instead of one sleeping task per dead peer | `torrent_state/live/mod.rs` | Real swarms hand out thousands of unreachable peers. Each one kept a task (about 2.5 KB) alive for up to a day. |
| Forget a peer after 3 failed retries in a row (about 10 s, 1 min, 6 min) | `torrent_state/live/peer/stats/atomic.rs` | Same as libtorrent's `max_failcount`. It was retried for 24 hours before. |
| Forget incoming peers when they disconnect | `torrent_state/live/mod.rs` | They were never retried, but stayed in the peer table for good. |
| At most 1000 known peers per torrent | `torrent_state/live/peers/mod.rs` | Like libtorrent's `max_peerlist_size`. Each entry costs about 750 bytes. |
| 17 KiB read buffer per peer instead of 32 KiB | `read_buf.rs` | One whole message (about 16.1 KiB) is all it has to hold. |
| Stop with "files missing" when saved progress says pieces are done but the file is gone | `torrent_state/initializing.rs` | After a moved folder or an unplugged drive, librqbit silently rechecked and downloaded everything again. Resuming after the error does that, on purpose. |
| Write the finished-pieces bitfield on pause, and on request (`ManagedTorrent::flush_have_pieces`) | `torrent_state/live/mod.rs`, `torrent_state/mod.rs` | It was written every 16 MiB, so quitting forgot up to 16 MiB per torrent; a torrent paused early came back at 0 %. Membrane flushes all torrents before it quits. |
| Hand out each torrent id once in the JSON session store | `session_persistence/json.rs` | Ids came from the largest stored id, so torrents added at the same moment (several files dropped at once) got the same id and all but one were silently dropped. |
| `ManagedTorrent::add_peers` | `torrent_state/mod.rs` | Hands extra peers to a live torrent. Torrents restored from the saved session don't keep `initial_peers`, which local swarm tests need. |
| Detail snapshot (`ManagedTorrent::membrane_detail`): pieces grid with availability and who is sending each piece, live peers with client, transport, bytes and pieces, known and connected peers by source | `membrane.rs`, `torrent_state/live/membrane_detail.rs`, `piece_tracker.rs`, `chunk_tracker.rs` | The detail bubble (M3). Covers only pieces of the files being downloaded. Built on demand for one torrent; never holds the peer table and the piece lock together. |
| Where each peer was found (tracker, DHT, PEX, LSD, incoming) | `session.rs`, `torrent_state/live/peer/mod.rs`, `peers/mod.rs`, `torrent_state/mod.rs` | The DHT / peer exchange / local discovery cards. Each source stamps its addresses in the merged peer stream; one byte per peer. |
| Tracker status (`MembraneTorrentInfo::tracker_report`) | `session.rs`, `trackers.rs` (was in `librqbit-tracker-comms`, see below) | The Trackers tab: status, seeds, peers, next announce and errors per tracker. |
| `Session::add_tracker`; the torrent's tracker set behind a lock | `session.rs`, `torrent_state/mod.rs`, `session_persistence/json.rs` | "Add tracker" on a running torrent: it is saved with the torrent and asked right away. |
| High-priority files (`ManagedTorrent::membrane_set_high_priority_files`) | `torrent_state/live/mod.rs` | The Files tab's High priority: those files are fetched first. librqbit had a fixed by-name order. Membrane saves the setting itself. |
| Speed caps and byte counts outside the crate (M7.2): `limits::Traffic` (wait before a request, count and wait when a block arrives, wait before sending, count what was sent, caps, totals) and `TrafficFactory`; `SessionOptions::membrane_traffic`, required. `Session::ratelimits` became `Session::traffic`, a torrent's caps live in its `Traffic`. librqbit's `Limits` and the governor crate are gone | `limits.rs`, `session.rs`, `membrane.rs`, `torrent_state/mod.rs`, `torrent_state/live/mod.rs`, `http_api/handlers/configure.rs`, `error.rs`, `Cargo.toml` | Membrane's own meter (`crates/membrane-engine/src/traffic.rs`) paces and counts. It keeps the earlier fixes: a bucket of a tenth of a second (a whole second let a 600 KB/s cap run at 875 KB/s after a quiet moment) and arrivals paced as well as requests (bunched answers reached 936 KB/s on a real swarm). Blocks that arrive unasked count too, so the data cap sees what the line carried. |
| Piece picker outside the crate (M7.3): `piece_picker::PiecePicker` (pick a piece or one to take over, pieces in flight, release a peer's or all) and `PiecePickerFactory`, with plain piece indices; `SessionOptions::membrane_picker`, required. `PieceTracker` keeps the queue in step with the picker; `ChunkTracker::iter_queued_pieces` is gone (`membrane_queued` gives the queue) | `piece_picker.rs`, `piece_tracker.rs`, `chunk_tracker.rs`, `membrane.rs`, `session.rs`, `torrent_state/live/mod.rs`, `torrent_state/live/membrane_detail.rs` | Membrane's own picker (`crates/membrane-engine/src/picker.rs`) picks; the in-order row above applies to it. librqbit's picker tests went with it (they never built here). |
| Who has which piece, for rarest first (M7.3): `piece_picker::PieceAvailability`, which librqbit tells about every live peer's bitfield, each have and each peer that stops being live, without the torrent's lock; `PickRequest::first_files` (how many files to fetch first) | `piece_picker.rs`, `torrent_state/live/peers/mod.rs`, `torrent_state/live/peer/mod.rs`, `torrent_state/live/mod.rs`, `torrent_state/live/membrane_detail.rs` | librqbit picked no piece by rarity. |
| Message buffers shared by all connections (M7.4 part 1): a connection takes a buffer from a pool only while it writes a message or reads one that isn't whole yet; an idle connection waits with a 64-byte read. Moved to `crates/membrane-engine/src/wire/` with the connection code (part 4) | (was `membrane_bufpool.rs`, `read_buf.rs`, `peer_connection.rs`) | Every connection held its own read and write buffer of about 17 KiB each, about 7 MB at 200 peers. Load check: peak 38.3 → 29.6 MB, same speed. |
| Choking outside the crate (M7.4): `choke::Choker` (given the live peers with interest, choke state and byte counts every 10 s and when a peer becomes interested, says whom to unchoke and which peer to drop) and `ChokerFactory`; `SessionOptions::membrane_choker`, required. No unconditional unchoke after the handshake; incoming peers start uninterested; requests from a choked peer are ignored, and queued blocks for a peer choked meanwhile are not sent. A quiet connection we wait on no data from may stay quiet 150 s instead of 10 s; keep-alives every 60 s instead of 120 s | `choke.rs`, `lib.rs`, `membrane.rs`, `session.rs`, `peer_connection.rs`, `read_buf.rs`, `torrent_state/live/mod.rs`, `torrent_state/live/peer/mod.rs` | librqbit unchoked every peer at once and never choked, so peers that gave nothing back took upload as much as those that did. Membrane's tit-for-tat (`crates/membrane-engine/src/choke.rs`) decides. The 10 s read timeout cut every connection where both sides were choked, which is normal once peers choke. |
| Encrypted connections (M7.4 part 3): off, allowed or required. Done by membrane-engine's `wire` (see the row below); the session hands it new incoming connections to read the handshake, encrypted or not | (was `peer_crypto.rs`, `stream_connect.rs`, `read_buf.rs`) | librqbit had no encryption; the Network setting said "Not available". |
| The peer connection itself outside the crate (M7.4 part 4): `peer_wire::PeerWire` (connect and run a connection, read the handshake of an incoming one, run that), `WireHandler` (what librqbit's torrent does with each message; the old `PeerConnectionHandler`, now usable as a trait object, with `read_chunk` async), `WireConnect` (TCP, uTP or proxy, librqbit's `StreamConnector`), `WriterRequest`. `SessionOptions::membrane_wire`, required. `peer_connection.rs` keeps only `PeerConnectionOptions`; `read_buf.rs`, `membrane_bufpool.rs` and `peer_crypto.rs` are gone. `CheckedIncomingConnection` carries the wire's `Accepted`. `vectored_traits` and the stream type aliases are public | `peer_wire.rs`, `peer_connection.rs`, `session.rs`, `membrane.rs`, `torrent_state/live/mod.rs`, `peer_info_reader/mod.rs`, `dht_utils.rs`, `stream_connect.rs`, `type_aliases.rs`, `vectored_traits.rs`, `lib.rs` | Membrane's `wire` (`crates/membrane-engine/src/wire/`) runs connections: handshakes (encrypted or not), the extension handshake, reading and writing messages, keep-alives, timeouts and the shared buffers. librqbit's buffer tests now build and run there. |
| The fast extension (BEP 6, M7.4 part 4b): `LivePeerState::fast` (both handshakes offer it); "have all" / "have none" taken as a bitfield; a request from a peer we choke, or one still queued when we choke it, gets a reject instead of silence; a reject from the peer gives the piece back to the queue (`PieceTracker::release_piece_owned_by`) and cancels the rest of its requests; suggest and allowed fast are ignored. Without the extension, a choke now gives back the pieces of the requests it dropped (`LivePeerState::membrane_forget_all`). `WireHandler::membrane_have_all` | `torrent_state/live/mod.rs`, `torrent_state/live/peer/mod.rs`, `piece_tracker.rs`, `peer_wire.rs` | qBittorrent and Transmission speak it. A piece a peer won't send no longer waits until another peer takes it over. Membrane's `wire` offers it in every handshake and sends what we have first, before the extension handshake. |
| Peers tab data from the wire (M7.4 part 5): `WireHandler::membrane_peer_info` with `WirePeerInfo` (client name, `WireCrypto`: plain, encrypted handshake only, or RC4), `Accepted::crypto`; `LivePeerState::crypto` and `SwarmPeer::crypto`. librqbit's own client name from the extension handshake (`format_peer_client_name`) is gone | `peer_wire.rs`, `membrane.rs`, `torrent_state/live/mod.rs`, `torrent_state/live/peer/mod.rs`, `torrent_state/live/membrane_detail.rs` | Membrane's `wire` names the client from the extension handshake or, when the peer sends none, from its peer id (peers used to show as "Unknown"), and says how each connection is encrypted. |
| A full peer list makes room by forgetting a peer we are done with (`PeerStates::add_if_not_seen`) | `torrent_state/live/peers/mod.rs` | The list holds 1000 peers. Peers marked NotNeeded (a clean disconnect, or any end once the torrent is complete, so every seeder after the download) stayed in it for good, and once it was full every new peer from the DHT, trackers and PEX was dropped: a finished torrent ran out of peers and uploaded nothing, while qBittorrent kept finding downloaders through the DHT. |
| Keep blocks already written when a piece goes back to the queue (its peer dropped, the torrent paused), and skip written blocks when requesting a piece | `chunk_tracker.rs`, `piece_tracker.rs`, `torrent_state/live/mod.rs` | Partial pieces were wiped and fetched again, which counted towards the data cap: on a real swarm about a third of the counted bytes were never stored. Local swarm paused every 3 s: 100 % → 4 % of counted bytes not (yet) in verified pieces. |
| Peer exchange switch (`SessionOptions::disable_pex`) | `session.rs`, `torrent_state/live/mod.rs` | Settings › Network turns DHT, peer exchange and local discovery off together. |
| Count incoming handshakes from public addresses (`Session::membrane_incoming_public`); bytes moved by the session (`Session::membrane_transferred`) | `session.rs`, `membrane.rs` | The listening port shows "Open" once a peer on the internet reached it; the monthly data cap counts the session's bytes. |
| Per-torrent speed caps that can change (`ManagedTorrent::membrane_set_ratelimits`) | `membrane.rs`, `torrent_state/mod.rs`, `torrent_state/live/mod.rs`, `session.rs` | Torrent options. librqbit fixed a torrent's caps when it was added; now they live with the torrent across pauses and can be changed while it runs. |
| Full re-check on request (`Session::membrane_recheck`) | `session.rs`, `torrent_state/mod.rs` | Force re-check: forgets the saved progress and hashes every piece; a running torrent carries on afterwards, a paused one stays paused. |
| Renamed files (`SessionOptions::membrane_renames`, `Session::membrane_set_renamed`) | `session.rs`, `torrent_state/initializing.rs` | Rename in the Files tab: the storage opens (and deletes) a renamed file under its new name. Membrane saves the names itself. |
| Files opened only while used: closed on pause, when a file completes (reads reopen it read-only) and after 30 s unused; reopened without creating; Windows handles share read, write and delete (`TorrentStorage::release_file_handles`, `release_idle_file_handles`, `check_files_unchanged`) | `storage/mod.rs`, `storage/middleware/*`, `torrent_state/live/mod.rs`, `torrent_state/mod.rs` | librqbit kept every file open for writing from start to quit, paused or not, so on Windows 7-Zip and other programs could not open a finished download until Membrane closed. A file another program deletes or changes stops the torrent with "files missing" / "files changed" (checked every 10 s, and on every reopen) instead of being kept from it. Force re-check starts from freshly created files. |
| Download pieces in order (`ManagedTorrent::membrane_set_sequential`, `AddTorrentOptions::membrane_sequential`) | `membrane.rs`, `session.rs`, `torrent_state/mod.rs`, `torrent_state/live/mod.rs`, `chunk_tracker.rs`, `piece_tracker.rs` | Watching a video while it downloads. librqbit fetched each file's first and last piece and then the rest; now each file goes strictly from its start, and the earliest piece being fetched is taken over from a peer that is 3x slower than the asking one (after at least 2 s), since a player waits on it. Membrane saves the setting itself. |
| `CreateTorrentOptions`: private flag, comment, progress counter; files sorted; one tracker per tier plus `announce`; 256 KiB reads | `create_torrent_file.rs` | Create torrent. Reading 8 KiB at a time was slow on big folders. |
| Tracker announces outside the crate (M7.5 part 1): `trackers::Trackers` (start one torrent's announces: its trackers, its numbers for "left" and the events, the port, the report; a stream of the peers they hand out) and `TrackersFactory`, made once per session with its HTTP client, cancel token and bound device; `SessionOptions::membrane_trackers`, required. `TrackerReport` and the stats types moved into `trackers.rs`; the `librqbit-tracker-comms` dependency is gone | `trackers.rs`, `session.rs`, `membrane.rs`, `lib.rs`, `Cargo.toml` | Membrane's own tracker code (`crates/membrane-engine/src/tracker/`, from `librqbit-tracker-comms`) announces. It now sends "started" once, "completed" when the download finishes and "stopped" when the torrent stops; librqbit sent "started" on every UDP announce and never the other two. HTTP trackers are asked again after their "interval"; librqbit used the shorter "min interval". |
| Magnet links' metadata and peer exchange outside the crate (M7.5 part 2): `exchange::MetadataFetcher` (given the info hash and the stream of peers, returns the checked info dictionary, the rest of the stream and the peers tried) and `exchange::PeerExchange` (the peers worth trying from a peer list, and the task that sends a peer ours), with `LivePeers` for the torrent's connected peers; `SessionOptions::membrane_metadata` and `membrane_pex`, both required. `dht_utils.rs` and `peer_info_reader/` are deleted. A request for a metadata piece we don't have gets a reject (BEP 9) instead of dropping the peer | `exchange.rs`, `session.rs`, `torrent_state/live/mod.rs`, `lib.rs` | Membrane's own code (`crates/membrane-engine/src/exchange/`) fetches and exchanges. It fixes what librqbit did wrong: addresses on our own network went to peers on the internet, a peer list's dropped peers were tried as new ones, a peer that never answered held a metadata slot for good, and each peer asked got a buffer of the size it claimed (up to 32 MiB) before sending anything. |
| Storage outside the crate (M7.1): `StorageFactory::on_disk` instead of a type check for session persistence; `ManagedTorrentShared::output_folder`, `allow_overwrite`, `membrane_renamed_files`; `storage::OutsideChange` next to the traits. librqbit's `storage/filesystem` (and the mmap example built on it) is deleted: a session needs `SessionOptions::default_storage_factory` | `storage/mod.rs`, `storage/middleware/*`, `session_persistence/json.rs`, `torrent_state/mod.rs`, `session.rs`, `bitv.rs`, `Cargo.toml` (fs4 gone) | Membrane's own file storage (`crates/membrane-engine`) plugs in through the storage traits; pre-allocation, sparse files, renamed files and opening files only while used live there. |
| Start-up check outside the crate (M7.1): `storage::check::TorrentChecker` (files present, spot check of saved progress, full check) with `CheckContext`; `SessionOptions::membrane_checker`, required. librqbit's own check (`FileOps::initial_check` and the spot check in `initializing.rs`) is deleted | `storage/check.rs`, `session.rs`, `torrent_state/initializing.rs`, `file_ops.rs` | Membrane's own checker (`crates/membrane-engine/src/storage/check.rs`) does the checks; the "files missing" row above applies to it. |

## librqbit-tracker-comms 9.1.0 (gone)

`librqbit-tracker-comms` was vendored with two changes: the `TrackerReport` behind the Trackers
tab (each tracker's last answer, stopped on pause, Force re-announce), and a UDP tracker socket
that falls back to IPv4 only when an IPv6 socket can't be opened. In M7.5 part 1 its code moved
into `crates/membrane-engine/src/tracker/` (Apache-2.0, like librqbit; each file says where it
came from), the report into librqbit's `trackers.rs` (now `crates/membrane-engine/src/bt/trackers.rs`), and the vendored copy was deleted.

## librqbit-peer-protocol 9.1.0

`librqbit-peer-protocol/` is the published crate (Apache-2.0, notice in its `LICENSE`), the
peer messages librqbit and Membrane's `wire` read and write, also used through
`[patch.crates-io]`; its first commit is unchanged. Change, in `lib.rs`: the fast extension's
messages (BEP 6), `Message::HaveAll`, `HaveNone`, `Reject`, `Suggest` and `AllowedFast`, and
`Handshake::FAST` / `supports_fast` for its bit in the handshake. Its tests don't build here
(they read a file from librqbit's repository); run on a copy, they pass, with two new ones for
these messages.

## i-slint-backend-winit 1.19.1

`i-slint-backend-winit/` is Slint's published winit backend (GPL-3.0-only OR the Slint
royalty-free or software licence, texts in its `LICENSES/`; Membrane uses it under the
royalty-free licence, like the rest of Slint), also used through `[patch.crates-io]`; its first
commit is unchanged. Change, in `renderer/sw.rs`: a minimized window drops its softbuffer surface
(the pixel buffer, window width × height × 4 bytes: 4.5 MB at 1240×900, 18 MB at 200 % scaling)
and makes a new one at the next frame after it is restored. Hiding a window (closing it to the
tray) already gave everything back through `SLINT_DESTROY_WINDOW_ON_HIDE`, which Membrane sets.
Worth offering upstream (github.com/slint-ui/slint); once Slint frees it by itself, drop the folder
and its `[patch.crates-io]` entry.
Second change, in `winitwindowadapter.rs` (`MouseWheel`): the motion preference is "reduced" only
while a mouse-wheel event is handled, so ListView and ScrollView jump by each notch in one frame
instead of animating it (each animation frame redraws the whole list with the software renderer,
which looked choppy). Not for the whole app: a reduced preference also turns off every `animate` in
the UI (name slides, toggles, the pieces fade). Membrane-only; to undo, restore the `MouseWheel` arm
from the folder's first commit.

These librqbit changes are worth offering upstream (github.com/ikatson/rqbit). Once upstream has them, or
an equivalent, drop the librqbit folders and their `[patch.crates-io]` entries.

## smithay-clipboard 0.7.3

`smithay-clipboard/` is the published crate (MIT, notice in its `LICENSE`), the clipboard Slint's
winit backend uses under Wayland, also used through `[patch.crates-io]`; its first commit is
unchanged. Change: drag and drop. winit takes no drops under Wayland, and a second `wl_data_device`
for them is not an option: GNOME's compositor keeps only a client's newest data device per seat, so
the clipboard would stop seeing what is copied (Ctrl+V would break). So the clipboard's own data
device takes them: `dnd::set_drop_handler` (new `dnd.rs`) names the accepted types and gets the
hover and the dropped data; `state.rs` calls it from the data device's enter, leave and drop. Without
a handler, drops are refused as before. Also in `state.rs`: a seat with a pointer gets the data device
even without a keyboard (it was made only with the keyboard), so drops work on a seat without one.
Membrane uses it in `crates/membrane-app/src/wayland_drop.rs`. Worth offering upstream
(github.com/smithay/smithay-clipboard), or dropping once winit takes drops under Wayland.
