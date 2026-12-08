//! macOS: our titlebar (tabs, buttons) is drawn under a transparent native
//! titlebar. AppKit moves the window when a drag starts on a view that
//! says it can move the window, which a transparent view does by default —
//! so dragging a tab dragged the whole window instead. gpui's view now says
//! no, and only the free titlebar area starts a window drag, itself.

// objc 0.2's msg_send!/sel! check cfg(feature = "cargo-clippy"), which
// newer rustc reports as unexpected_cfgs in this crate
#![allow(unexpected_cfgs)]

use objc::runtime::{BOOL, Class, NO, Object, Sel, class_addMethod};
use objc::{class, msg_send, sel, sel_impl};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

extern "C" fn cannot_move_window(_: &Object, _: Sel) -> BOOL {
    NO
}

/// Call once a window exists (gpui registers its view class lazily).
pub fn install() {
    #[cfg(target_arch = "aarch64")]
    const TYPES: &std::ffi::CStr = c"B@:";
    #[cfg(not(target_arch = "aarch64"))]
    const TYPES: &std::ffi::CStr = c"c@:";
    let Some(cls) = Class::get("GPUIView") else { return };
    unsafe {
        let imp: extern "C" fn(&Object, Sel) -> BOOL = cannot_move_window;
        // fails harmlessly if the method is already there
        class_addMethod(cls as *const Class as *mut Class, sel!(mouseDownCanMoveWindow), std::mem::transmute(imp), TYPES.as_ptr());
    }
}

/// Start moving the window with the mouse-down being handled right now.
pub fn start_window_drag(window: &gpui::Window) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
    let RawWindowHandle::AppKit(h) = handle.as_raw() else { return };
    unsafe {
        let view = h.ns_view.as_ptr() as *mut Object;
        let ns_window: *mut Object = msg_send![view, window];
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let event: *mut Object = msg_send![app, currentEvent];
        if !ns_window.is_null() && !event.is_null() {
            let _: () = msg_send![ns_window, performWindowDragWithEvent: event];
        }
    }
}
