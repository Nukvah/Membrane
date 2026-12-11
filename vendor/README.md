# Vendored crates

Published crates with a few Membrane changes, used through `[patch.crates-io]`. Each folder's
first commit is the crate unchanged, so `git diff` against it shows what Membrane changed. Once
upstream takes a change (or an equivalent), drop the folder and its `[patch.crates-io]` entry.

## librqbit-peer-protocol 9.1.0

Apache-2.0 (notice in its `LICENSE`). The peer messages Membrane's engine reads and writes.
Change, in `lib.rs`: the fast extension's messages (BEP 6), `Message::HaveAll`, `HaveNone`,
`Reject`, `Suggest` and `AllowedFast`, and `Handshake::FAST` / `supports_fast`. Its own tests
read a file from librqbit's repository and don't build here.

## i-slint-backend-winit 1.19.1

GPL-3.0-only OR the Slint royalty-free or software licence (texts in its `LICENSES/`); Membrane
uses it under the royalty-free licence, like the rest of Slint. Changes:

- `renderer/sw.rs`: a minimized window drops its pixel buffer (window width × height × 4 bytes)
  and makes a new one at the first frame after it is restored. Worth offering upstream.
- `winitwindowadapter.rs` (`MouseWheel`): the motion preference is "reduced" only while a
  mouse-wheel event is handled, so lists jump by each notch in one frame instead of animating
  it (every animation frame redraws the whole list with the software renderer). Membrane only.

## smithay-clipboard 0.7.3

MIT (notice in its `LICENSE`). The clipboard Slint's winit backend uses under Wayland. Change:
drag and drop, since winit takes no drops under Wayland and a second data device would break
the clipboard on GNOME (it keeps only a client's newest one per seat). `dnd::set_drop_handler`
(new `dnd.rs`) names the accepted types and receives the hover and the drop; `state.rs` calls
it, and gives a seat with a pointer the data device even without a keyboard. Used by
`crates/membrane-app/src/wayland_drop.rs`.

## librqbit 9.1.0 (no longer here)

librqbit's main crate became Membrane's engine: its remaining code lives in
`crates/membrane-engine/src/bt` (Apache-2.0, notice in `bt/LICENSE`), and every file there
carries a line saying it was changed. `librqbit-tracker-comms` became
`crates/membrane-engine/src/tracker`. The commit that first added `vendor/librqbit` has the
crate unchanged.
