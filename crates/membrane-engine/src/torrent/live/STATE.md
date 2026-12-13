# Live torrent state

## Who owns what

- **The download loop** (`download.rs`), one task per torrent, owns the piece state and
  every peer's download side: what each peer has, whether it chokes us, the blocks asked of
  it, its speed and request window, the piece it works on. It alone changes the piece map
  (`crate::pieces::PieceMap`) and the picker, picks pieces and sends requests and cancels.
  It also runs the choke rounds (each peer's interest and whether we unchoke it; the
  upload side reads that from the peer's counters) and dials peers: new ones as connection
  slots free up, failed ones again after their backoff.
- **Peer connections** (`connect.rs`: dialed, incoming, or held over from a magnet's
  metadata fetch) read and write their socket; `handler.rs` turns their messages into
  events. What the peer says about its pieces and its choking, and each block it sends,
  goes to the loop as a `DlEvent`, in order. A block is written by its connection, once the
  loop said yes (`DlEvent::Block`), then reported (`DlEvent::Written`).
- **Uploads** (`upload.rs`) are one task per torrent: requests wait for the torrent's and
  then the session's speed cap, and a block is read from disk only for a peer still
  unchoked.
- **The rest** (detail view, uploads, bitfields, stats) reads the map's published copy
  (`Published`: atomics, no lock). The map itself sits behind a mutex that only the loop,
  pausing, picking files and saving the bitfield take; peers never do. The peer table
  (`peers.rs`) is shared, for the detail view, peer exchange and the connection states.
- **Around it** (`crate::torrent`): checking, paused and live, moved between by `start.rs`
  under the torrent's lock.

## Piece states

A piece is in exactly one of:

```
have[piece]                  COMPLETED (checked)
taken[piece], picker has it  IN_FLIGHT: one holder, maybe helpers
taken[piece], all written    being checked
queued[piece]                QUEUED (wanted, not in flight)
none of the above            NOT_NEEDED
```

A block is written once: the loop keeps the blocks being written, and accepts a block only
from a peer fetching its piece (or one whose request was cancelled, if it comes first),
and only if it is neither written nor being written.

## Flows

- **Pick**: a peer with a free request slot gets the next block of its piece; with none
  left, the loop asks the picker (stuck takeover, queued piece, or help with a piece in
  flight). A helper takes a block only if it would come 2x sooner from it, and cancels the
  other request.
- **Block written**: marks it; the last block of a piece takes the piece out of flight,
  cancels its other requests and starts the check off the loop (`DlEvent::Checked`).
- **Check**: ok: have, counters, haves to peers. Failed with blocks from one peer: that
  address is counted bad (banned at 2) and disconnected. From several: fetched again from
  one peer only.
- **Peer gone / choked without the fast extension / reject**: its pieces go back to the
  queue, or to a helper.
- **Pause**: the loop is cancelled; in-flight pieces go back to the queue, written blocks
  are kept (those of a piece being checked are not: the check's answer is lost).
- **Files picked**: the map's wanted pieces change under its mutex; taken pieces stay off
  the queue. Then peers are looked at again (`DlEvent::Refresh`).
