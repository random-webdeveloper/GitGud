//! Linux / Wayland: blur behind the translucent window.
//!
//! gpui 0.2 only speaks the old `org_kde_kwin_blur` protocol, which current
//! KWin no longer offers; it has `ext-background-effect-v1` instead. This
//! joins gpui's Wayland connection (same `wl_display`, own event queue) and
//! asks for blur behind the window's rounded rectangle only, so the shadow
//! margin of the client-side decorations stays unblurred.
//!
//! Where the compositor has neither protocol (or on X11) nothing happens and
//! the window is plainly translucent.

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_compositor::WlCompositor, wl_region::WlRegion, wl_registry::WlRegistry, wl_surface::WlSurface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1 as Manager,
    ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1 as Effect,
};

struct State;

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlRegion);
delegate_noop!(State: ignore Manager);
delegate_noop!(State: Effect);

/// Blurred area: rounded rectangle in logical pixels, relative to the window
/// geometry (where KWin puts the origin, inside the client-side shadow).
#[derive(Clone, Copy, PartialEq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub radius: i32,
}

pub struct Blur {
    conn: Connection,
    queue: EventQueue<State>,
    compositor: WlCompositor,
    effect: Effect,
    current: Option<Area>,
}

impl Blur {
    /// None unless the window is on Wayland and the compositor offers
    /// ext-background-effect-v1.
    pub fn new(window: &gpui::Window) -> Option<Self> {
        let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else { return None };
        let RawWindowHandle::Wayland(surface) = HasWindowHandle::window_handle(window).ok()?.as_raw() else { return None };
        // Safety: both pointers come from gpui's live connection and surface,
        // which outlive the (single) workspace window this belongs to.
        let conn = Connection::from_backend(unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) });
        let (globals, queue) = registry_queue_init::<State>(&conn).ok()?;
        let qh = queue.handle();
        let manager: Manager = globals.bind(&qh, 1..=1, ()).ok()?;
        let compositor: WlCompositor = globals.bind(&qh, 1..=4, ()).ok()?;
        let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.surface.as_ptr().cast()) }.ok()?;
        let surface = WlSurface::from_id(&conn, id).ok()?;
        let effect = manager.get_background_effect(&surface, &qh, ());
        let _ = conn.flush();
        Some(Self { conn, queue, compositor, effect, current: None })
    }

    /// Blur behind `area`, or nowhere. Takes effect with gpui's next frame
    /// (the request is double-buffered on the surface commit).
    pub fn set(&mut self, area: Option<Area>) {
        if self.current == area {
            return;
        }
        self.current = area;
        match area {
            None => self.effect.set_blur_region(None),
            Some(a) => {
                let region = self.compositor.create_region(&self.queue.handle(), ());
                for (x, y, w, h) in rounded_rect(a) {
                    region.add(x, y, w, h);
                }
                self.effect.set_blur_region(Some(&region));
                region.destroy();
            }
        }
        let _ = self.conn.flush();
        // nothing of interest arrives here; just keep the queue short
        let _ = self.queue.dispatch_pending(&mut State);
    }
}

/// The rounded rectangle as rows: a full-width middle plus one-pixel strips
/// for the rounded top and bottom.
fn rounded_rect(a: Area) -> Vec<(i32, i32, i32, i32)> {
    let r = a.radius.clamp(0, a.w.min(a.h) / 2);
    let mut rects = vec![(a.x, a.y + r, a.w, a.h - 2 * r)];
    for i in 0..r {
        let dy = r as f32 - i as f32 - 0.5;
        let dx = (r as f32 - (r as f32 * r as f32 - dy * dy).max(0.).sqrt()).ceil() as i32;
        let w = a.w - 2 * dx;
        rects.push((a.x + dx, a.y + i, w, 1));
        rects.push((a.x + dx, a.y + a.h - 1 - i, w, 1));
    }
    rects
}
