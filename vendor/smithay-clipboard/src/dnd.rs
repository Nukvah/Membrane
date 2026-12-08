//! Membrane: drag and drop onto the application's windows.
//!
//! A client should have one `wl_data_device` per seat: GNOME's compositor only keeps the
//! newest one, so a second one for drops would take the clipboard away from this crate.
//! So drops are taken on the clipboard's own data device and handed to the application
//! through [`set_drop_handler`]. Without a handler, drops are refused as before.

use std::io::Read;
use std::sync::OnceLock;

use sctk::data_device_manager::data_device::DataDeviceData;
use sctk::data_device_manager::data_offer::DragOffer;
use sctk::reexports::client::protocol::wl_data_device::WlDataDevice;
use sctk::reexports::client::protocol::wl_data_device_manager::DndAction;
use sctk::reexports::client::{Connection, Proxy};

/// What the handler is told, on the clipboard's thread or a short-lived reading thread.
#[derive(Debug)]
pub enum DropEvent {
    /// Something in one of the accepted types is over a window (true), or it left (false).
    Hover(bool),
    /// It was dropped: the data in the first accepted type the source offers.
    Dropped { mime_type: String, data: Vec<u8> },
}

struct Handler {
    mime_types: &'static [&'static str],
    on_event: Box<dyn Fn(DropEvent) + Send + Sync>,
}

static HANDLER: OnceLock<Handler> = OnceLock::new();

/// More than any list of dropped files; a source that sends more is cut off.
const MAX_BYTES: u64 = 4 << 20;

/// Accepts drops in `mime_types` (best first) from now on. Only the first call counts.
pub fn set_drop_handler(
    mime_types: &'static [&'static str],
    on_event: impl Fn(DropEvent) + Send + Sync + 'static,
) {
    let _ = HANDLER.set(Handler { mime_types, on_event: Box::new(on_event) });
}

fn offer_of(data_device: &WlDataDevice) -> Option<DragOffer> {
    data_device.data::<DataDeviceData>()?.drag_offer()
}

fn best_type(handler: &Handler, offer: &DragOffer) -> Option<&'static str> {
    offer.with_mime_types(|offered| {
        handler.mime_types.iter().copied().find(|m| offered.iter().any(|o| o == m))
    })
}

pub(crate) fn enter(data_device: &WlDataDevice) {
    let (Some(handler), Some(offer)) = (HANDLER.get(), offer_of(data_device)) else { return };
    let mime_type = best_type(handler, &offer);
    offer.accept_mime_type(offer.serial, mime_type.map(str::to_owned));
    let action = if mime_type.is_some() { DndAction::Copy } else { DndAction::empty() };
    offer.set_actions(action, action);
    if mime_type.is_some() {
        (handler.on_event)(DropEvent::Hover(true));
    }
}

pub(crate) fn leave() {
    if let Some(handler) = HANDLER.get() {
        (handler.on_event)(DropEvent::Hover(false));
    }
}

pub(crate) fn drop_performed(conn: &Connection, data_device: &WlDataDevice) {
    let (Some(handler), Some(offer)) = (HANDLER.get(), offer_of(data_device)) else { return };
    let pipe = best_type(handler, &offer).and_then(|m| Some((m, offer.receive(m.into()).ok()?)));
    let Some((mime_type, pipe)) = pipe else {
        offer.destroy();
        (handler.on_event)(DropEvent::Hover(false));
        return;
    };
    // The source writes while we read, so not on this thread, which reads the socket.
    let conn = conn.clone();
    let spawned =
        std::thread::Builder::new().name("smithay-clipboard-drop".into()).spawn(move || {
            let _ = conn.flush();
            let mut data = Vec::new();
            let _ = pipe.take(MAX_BYTES).read_to_end(&mut data);
            if !offer.selected_action.is_empty() {
                offer.finish();
            }
            offer.destroy();
            let _ = conn.flush();
            (handler.on_event)(DropEvent::Dropped { mime_type: mime_type.into(), data });
        });
    if spawned.is_err() {
        (handler.on_event)(DropEvent::Hover(false));
    }
}
