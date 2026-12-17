//! Material 3 colour tokens (dark and light) and sizing used throughout
//! GitGud. Theme and text size can be switched at runtime (Settings).
//!
//! The palette follows the M3 tonal system (surface containers, primary /
//! secondary containers, outline variants) generated from a blue seed.
//! Everything is intentionally compact – GitKraken-like information density.

use gpui::{Hsla, Pixels, Rgba, px, rgb, rgba};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

#[derive(Clone)]
pub struct Theme {
    pub dark: bool,
    // Surfaces
    pub surface_lowest: Hsla,
    /// tab bar at the top (a bit lighter than the status bar)
    pub titlebar: Hsla,
    pub surface: Hsla,
    pub surface_low: Hsla,
    pub surface_container: Hsla,
    pub surface_high: Hsla,
    pub surface_highest: Hsla,
    pub on_surface: Hsla,
    pub on_surface_variant: Hsla,
    pub outline: Hsla,
    pub outline_variant: Hsla,

    // Accents
    pub primary: Hsla,
    pub on_primary: Hsla,
    pub primary_container: Hsla,
    pub on_primary_container: Hsla,
    pub secondary_container: Hsla,
    pub on_secondary_container: Hsla,
    pub error: Hsla,
    pub on_error: Hsla,

    // State layers (M3: 8% hover, 12% pressed / selected)
    pub hover: Hsla,
    pub pressed: Hsla,
    pub selected: Hsla,

    // Git semantics
    pub added: Hsla,
    pub modified: Hsla,
    pub deleted: Hsla,
    pub renamed: Hsla,
    pub conflicted: Hsla,
    pub diff_add_bg: Hsla,
    pub diff_del_bg: Hsla,
    pub diff_hunk_bg: Hsla,

    pub lanes: Vec<Hsla>,

    // Fonts (resolved at startup)
    pub font_sans: String,
    pub font_mono: String,
}

fn c(v: u32) -> Hsla {
    rgb(v).into()
}
fn ca(v: u32) -> Hsla {
    let r: Rgba = rgba(v);
    r.into()
}

impl Theme {
    pub fn dark(font_sans: String, font_mono: String) -> Self {
        Self {
            dark: true,
            surface_lowest: c(0x0c0e13),
            titlebar: c(0x16181d),
            surface: c(0x111318),
            surface_low: c(0x191c20),
            surface_container: c(0x1d2024),
            surface_high: c(0x282a2f),
            surface_highest: c(0x33353a),
            on_surface: c(0xe2e2e9),
            on_surface_variant: c(0xc4c6d0),
            outline: c(0x8e9099),
            outline_variant: c(0x44474e),

            primary: c(0xa8c8ff),
            on_primary: c(0x05305f),
            primary_container: c(0x254777),
            on_primary_container: c(0xd6e3ff),
            secondary_container: c(0x3e4759),
            on_secondary_container: c(0xdae2f9),
            error: c(0xffb4ab),
            on_error: c(0x690005),

            hover: ca(0xe2e2e914),
            pressed: ca(0xe2e2e91f),
            selected: ca(0xa8c8ff29),

            added: c(0x81c995),
            modified: c(0xfdd663),
            deleted: c(0xf28b82),
            renamed: c(0x8ab4f8),
            conflicted: c(0xff8bcb),
            diff_add_bg: ca(0x81c99526),
            diff_del_bg: ca(0xf28b8226),
            diff_hunk_bg: ca(0xa8c8ff1a),

            lanes: [
                0x8ab4f8, 0x81c995, 0xf28b82, 0xfdd663, 0xc58af9, 0x78d9ec, 0xfcad70, 0xff8bcb,
            ]
            .into_iter()
            .map(c)
            .collect(),

            font_sans,
            font_mono,
        }
    }

    pub fn light(font_sans: String, font_mono: String) -> Self {
        Self {
            dark: false,
            surface_lowest: c(0xffffff),
            titlebar: c(0xffffff),
            surface: c(0xf9f9ff),
            surface_low: c(0xf3f3fa),
            surface_container: c(0xededf4),
            surface_high: c(0xe7e8ee),
            surface_highest: c(0xe2e2e9),
            on_surface: c(0x191c20),
            on_surface_variant: c(0x44474e),
            outline: c(0x74777f),
            outline_variant: c(0xc4c6d0),

            primary: c(0x415f91),
            on_primary: c(0xffffff),
            primary_container: c(0xd6e3ff),
            on_primary_container: c(0x284777),
            secondary_container: c(0xdae2f9),
            on_secondary_container: c(0x3e4759),
            error: c(0xba1a1a),
            on_error: c(0xffffff),

            hover: ca(0x191c2012),
            pressed: ca(0x191c201f),
            selected: ca(0x415f9124),

            added: c(0x1e8e3e),
            modified: c(0xb06000),
            deleted: c(0xd93025),
            renamed: c(0x1967d2),
            conflicted: c(0xb80672),
            diff_add_bg: ca(0x1e8e3e1f),
            diff_del_bg: ca(0xd930251c),
            diff_hunk_bg: ca(0x415f9114),

            lanes: [
                0x1a73e8, 0x188038, 0xd93025, 0xe37400, 0x9334e6, 0x129eaf, 0xe8710a, 0xd01884,
            ]
            .into_iter()
            .map(c)
            .collect(),

            font_sans,
            font_mono,
        }
    }

    /// "Graphite": close to the native macOS dark appearance. Neutral greys,
    /// lighter bars than the content, the system blue as accent and the
    /// system colours for git states and graph lanes.
    pub fn graphite(font_sans: String, font_mono: String) -> Self {
        Self {
            dark: true,
            surface_lowest: c(0x262626),
            titlebar: c(0x2a2a2a),
            surface: c(0x1e1e1e),
            surface_low: c(0x252525),
            surface_container: c(0x2c2c2c),
            surface_high: c(0x353535),
            surface_highest: c(0x404040),
            on_surface: c(0xdfdfdf),
            on_surface_variant: c(0xb4b4b4),
            outline: c(0x8d8d92),
            outline_variant: c(0x3d3d3d),

            primary: c(0x0a84ff),
            on_primary: c(0xffffff),
            primary_container: c(0x1d4f8f),
            on_primary_container: c(0xdcebff),
            secondary_container: c(0x3a3a3c),
            on_secondary_container: c(0xe5e5e7),
            error: c(0xff453a),
            on_error: c(0xffffff),

            hover: ca(0xffffff10),
            pressed: ca(0xffffff1a),
            selected: ca(0x0a84ff40),

            added: c(0x32d74b),
            modified: c(0xffd60a),
            deleted: c(0xff453a),
            renamed: c(0x64d2ff),
            conflicted: c(0xbf5af2),
            diff_add_bg: ca(0x32d74b24),
            diff_del_bg: ca(0xff453a24),
            diff_hunk_bg: ca(0x0a84ff1a),

            lanes: [
                0x0a84ff, 0x32d74b, 0xff9f0a, 0xbf5af2, 0xff453a, 0x64d2ff, 0xffd60a, 0xff375f,
            ]
            .into_iter()
            .map(c)
            .collect(),

            font_sans,
            font_mono,
        }
    }

    pub fn lane(&self, ix: usize) -> Hsla {
        self.lanes[ix % self.lanes.len()]
    }
}

/// The selectable colour sets (Settings → Theme).
#[derive(Clone, Copy, PartialEq)]
pub enum Palette {
    Dark,
    Graphite,
    Light,
}

static THEMES: OnceLock<[Theme; 3]> = OnceLock::new();
/// index into THEMES (Palette as u8)
static PALETTE: AtomicU32 = AtomicU32::new(0);
/// window background lets the desktop shimmer through (Settings)
static TRANSLUCENT: AtomicBool = AtomicBool::new(true);
/// base text size in tenths of a pixel (120 = 12 px)
static TEXT_TENTHS: AtomicU32 = AtomicU32::new(120);

pub fn init(font_sans: String, font_mono: String) {
    let _ = THEMES.set([
        Theme::dark(font_sans.clone(), font_mono.clone()),
        Theme::graphite(font_sans.clone(), font_mono.clone()),
        Theme::light(font_sans, font_mono),
    ]);
}

pub fn theme() -> &'static Theme {
    let themes = THEMES.get().expect("theme::init must be called first");
    &themes[PALETTE.load(Ordering::Relaxed) as usize]
}

pub fn set_palette(p: Palette) {
    PALETTE.store(p as u32, Ordering::Relaxed);
}

pub fn palette() -> Palette {
    match PALETTE.load(Ordering::Relaxed) {
        1 => Palette::Graphite,
        2 => Palette::Light,
        _ => Palette::Dark,
    }
}

pub fn set_translucent(on: bool) {
    TRANSLUCENT.store(on, Ordering::Relaxed);
}

pub fn translucent() -> bool {
    TRANSLUCENT.load(Ordering::Relaxed)
}

/// How the window asks the platform to draw behind it. Blurred where the
/// platform can (macOS vibrancy, Windows acrylic, KDE blur), otherwise plain
/// alpha; never opaque, the Linux client decorations need the transparent
/// corners.
pub fn window_background() -> gpui::WindowBackgroundAppearance {
    if translucent() { gpui::WindowBackgroundAppearance::Blurred } else { gpui::WindowBackgroundAppearance::Transparent }
}

/// Background of a large window area (titlebar, toolbar, sidebar, graph,
/// panel, status bar): slightly see-through while the window is translucent.
/// Areas paint this directly on the window, never on top of each other, so
/// the alpha does not stack. Dialogs, menus and controls stay opaque.
pub fn pane(c: Hsla) -> Hsla {
    if !translucent() {
        return c;
    }
    c.opacity(if theme().dark { 0.78 } else { 0.74 })
}

/// Base UI text size in px (11–14); everything text-related scales with it.
pub fn set_text_size(size: f32) {
    TEXT_TENTHS.store((size.clamp(10., 16.) * 10.).round() as u32, Ordering::Relaxed);
}

pub fn text_size() -> f32 {
    TEXT_TENTHS.load(Ordering::Relaxed) as f32 / 10.
}

/// size relative to the default 12 px
pub fn scale() -> f32 {
    text_size() / 12.
}

fn scaled(v: f32) -> Pixels {
    px((v * scale() * 2.).round() / 2.)
}

// ---- Metrics -------------------------------------------------------------

/// Base UI text size (GitKraken-like density); follows the setting.
pub fn text() -> Pixels {
    scaled(12.)
}
pub fn text_sm() -> Pixels {
    scaled(11.)
}
pub fn text_xs() -> Pixels {
    scaled(10.)
}
pub fn text_lg() -> Pixels {
    scaled(13.)
}
/// code in the file view
pub fn text_code() -> Pixels {
    scaled(11.5)
}
/// line height of the file view rows
pub fn code_line_h() -> f32 {
    (18. * scale()).round()
}

pub const TITLEBAR_H: Pixels = px(36.);
pub const TOOLBAR_H: Pixels = px(44.);
pub const ROW_H: f32 = 26.;
pub const LANE_W_GRAPH: f32 = 20.;
pub const SIDEBAR_W: Pixels = px(256.);
pub const DETAIL_W: Pixels = px(360.);
pub const RADIUS_SM: Pixels = px(4.);
pub const RADIUS: Pixels = px(8.);
pub const RADIUS_LG: Pixels = px(12.);
pub const RADIUS_FULL: Pixels = px(999.);
