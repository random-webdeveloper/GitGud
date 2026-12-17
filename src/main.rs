mod accounts;
mod avatars;
mod assets;
mod forge;
mod git;
mod highlight;
mod state;
mod theme;
mod ui;
mod updater;

use gpui::{
    App, Bounds, TitlebarOptions,
    WindowBounds, WindowDecorations, WindowOptions, actions, point, prelude::*, px, size,
};
use std::borrow::Cow;

actions!(gitgud, [Quit]);

/// Preferred UI faces, closest to Product Sans first.
const SANS: &[&str] = &[
    "Google Sans Flex",
    "Google Sans",
    "Product Sans",
    "Figtree",
    "Outfit",
    "Inter",
    "Segoe UI Variable Text",
    "Segoe UI",
    "SF Pro Text",
    "Adwaita Sans",
    "Cantarell",
    "Noto Sans",
    "Roboto",
    "Liberation Sans",
];
const MONO: &[&str] = &[
    "Google Sans Code",
    "JetBrains Mono",
    "Fira Code",
    "Cascadia Code",
    "SF Mono",
    "Menlo",
    "Consolas",
    "Adwaita Mono",
    "DejaVu Sans Mono",
    "Liberation Mono",
];

/// Bundled fonts (SIL OFL 1.1, see assets/fonts). Embedded so a release
/// build is a single self-contained binary.
const BUNDLED_FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/GoogleSansFlex-Regular.ttf"),
    include_bytes!("../assets/fonts/GoogleSansFlex-Medium.ttf"),
    include_bytes!("../assets/fonts/GoogleSansFlex-SemiBold.ttf"),
    include_bytes!("../assets/fonts/GoogleSansFlex-Bold.ttf"),
    include_bytes!("../assets/fonts/GoogleSansFlex-ExtraBold.ttf"),
    include_bytes!("../assets/fonts/GoogleSansCode-Regular.ttf"),
    include_bytes!("../assets/fonts/GoogleSansCode-Medium.ttf"),
    include_bytes!("../assets/fonts/GoogleSansCode-Bold.ttf"),
];

fn load_bundled_fonts(cx: &mut App) {
    let fonts = BUNDLED_FONTS.iter().map(|b| Cow::Borrowed(*b)).collect();
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        eprintln!("GitGud: could not load fonts: {e}");
    }
}

fn pick_font(available: &[String], wanted: &[&str], fallback: &str) -> String {
    wanted
        .iter()
        .find(|w| available.iter().any(|a| a.eq_ignore_ascii_case(w)))
        .map(|s| s.to_string())
        .unwrap_or_else(|| fallback.to_string())
}

fn main() {
    gpui_platform::application().with_assets(assets::Assets).run(|cx: &mut App| {
        load_bundled_fonts(cx);
        let names = cx.text_system().all_font_names();
        let sans = pick_font(&names, SANS, ".SystemUIFont");
        let mono = pick_font(&names, MONO, "monospace");
        theme::init(sans, mono);
        let saved = state::AppState::load();
        theme::set_palette(saved.palette());
        theme::set_text_size(saved.text_size);
        theme::set_translucent(saved.translucent);
        avatars::set_gravatar(saved.gravatar);
        ui::repo_view::set_wip_in_sidebar(saved.wip_in_sidebar);
        ui::repo_view::set_snackbar(saved.snackbar);
        ui::updater_ui::init(cx);

        ui::text_input::bind_keys(cx);
        ui::shortcuts::bind_keys(cx);
        let quit = ui::text_input::secondary_binding("secondary-q", Quit, None, cx);
        cx.bind_keys([quit]);
        cx.on_action(|_: &Quit, cx| cx.quit());

        let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
        let window = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("GitGud".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(12.), px(11.))),
                }),
                window_decorations: Some(WindowDecorations::Client),
                window_background: theme::window_background(),
                window_min_size: Some(size(px(960.), px(600.))),
                // macOS: movable only while hovering the free titlebar area,
                // so tabs can be dragged (see ui/mac_titlebar.rs)
                is_movable: !cfg!(target_os = "macos"),
                app_id: Some("dev.gitgud.GitGud".into()),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| ui::workspace::Workspace::new(window, cx)),
        );
        cx.spawn(async move |cx| {
            if let Err(e) = window.await {
                eprintln!("GitGud: could not open window: {e:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}
