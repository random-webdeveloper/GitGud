//! macOS: our titlebar (tabs, buttons) is drawn under a transparent native
//! titlebar. A drag that starts there is handled by the window server
//! before the app sees the click, so dragging a tab moved the whole window.
//! The window is therefore created immovable and only becomes movable while
//! the pointer is over the free titlebar area (decided on hover, since the
//! mouse-down is too late); that area also starts the drag itself in case
//! the click lands below the native titlebar strip.

// objc 0.2's msg_send!/sel! check cfg(feature = "cargo-clippy"), which
// newer rustc reports as unexpected_cfgs in this crate
#![allow(unexpected_cfgs)]

use objc::runtime::{NO, Object, YES};
use objc::{class, msg_send, sel, sel_impl};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

fn ns_window(window: &gpui::Window) -> Option<*mut Object> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(h) = handle.as_raw() else { return None };
    let view = h.ns_view.as_ptr() as *mut Object;
    let ns_window: *mut Object = unsafe { msg_send![view, window] };
    (!ns_window.is_null()).then_some(ns_window)
}

/// Whether a drag in the native titlebar strip moves the window.
pub fn set_movable(window: &gpui::Window, movable: bool) {
    let Some(w) = ns_window(window) else { return };
    unsafe {
        let _: () = msg_send![w, setMovable: if movable { YES } else { NO }];
    }
}

/// Start moving the window with the mouse-down being handled right now.
pub fn start_window_drag(window: &gpui::Window) {
    let Some(w) = ns_window(window) else { return };
    unsafe {
        let _: () = msg_send![w, setMovable: YES];
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let event: *mut Object = msg_send![app, currentEvent];
        if !event.is_null() {
            let _: () = msg_send![w, performWindowDragWithEvent: event];
        }
    }
}
