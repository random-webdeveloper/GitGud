//! Clipboard and "open in browser" that also work on Linux / Wayland.
//!
//! GPUI 0.2.2 on Wayland sets the clipboard with the serial of the last
//! *key press*: after a mouse click only, the compositor (e.g. KWin)
//! ignores it. And its URL opener goes through the portal with an
//! activation token that can get lost. So on Linux we additionally use
//! `wl-copy` and start `xdg-open` ourselves, falling back to GPUI.

use gpui::{App, ClipboardItem};

/// Put `text` on the clipboard.
pub fn copy_text(cx: &mut App, text: impl Into<String>) {
    let text = text.into();
    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        wl_copy(&text);
    }
}

#[cfg(target_os = "linux")]
fn wl_copy(text: &str) {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let Ok(mut child) = Command::new("wl-copy").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else {
        return; // wl-clipboard not installed: GPUI's own copy is all we have
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    // wl-copy forks to serve the selection; reap the parent
    std::thread::spawn(move || {
        let _ = child.wait();
    });
}

/// Open `url` in the default browser.
pub fn open_url(cx: &mut App, url: &str) {
    #[cfg(target_os = "linux")]
    {
        use std::process::{Command, Stdio};
        if let Ok(mut child) = Command::new("xdg-open").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return;
        }
    }
    cx.open_url(url);
}
