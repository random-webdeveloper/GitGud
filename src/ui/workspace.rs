//! Window root: custom titlebar with project tabs + window buttons, the
//! client-side window frame on Linux, and the start page for new tabs.

use gpui::{
    AnyElement, Bounds, Context, CursorStyle, Decorations, Entity, FontWeight, HitboxBehavior,
    MouseButton, PathPromptOptions, Pixels, Point, ResizeEdge, Size, Window, WindowControlArea,
    canvas, div, point, prelude::*, px, size, transparent_black,
};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use super::components::{ButtonKind, button, icon, icon_button};
use super::repo_view::RepoView;
use super::text_input::{InputEvent, TextInput};
use crate::assets::Icon;
use crate::git;
use crate::state::AppState;
use crate::theme::{self, theme};

const FRAME_INSET: Pixels = px(8.);

pub enum Tab {
    Repo(Entity<RepoView>),
    Start,
}

/// A tab being dragged to a new position in the titlebar.
#[derive(Clone)]
struct DraggedTab {
    ix: usize,
    title: String,
    width: Pixels,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        div()
            .h(px(30.))
            .w(self.width)
            .pl(px(12.))
            .pr(px(6.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded_t(theme::RADIUS)
            .bg(t.surface_container)
            .text_color(t.on_surface)
            .font_family(t.font_sans.clone())
            .text_size(theme::text())
            .font_weight(FontWeight::SEMIBOLD)
            .shadow_lg()
            .opacity(0.9)
            .child(icon(Icon::Folder, px(13.), t.on_surface))
            .child(div().flex_1().truncate().child(self.title.clone()))
    }
}

pub struct Workspace {
    pub(super) tabs: Vec<Tab>,
    pub(super) active: usize,
    pub(super) state: AppState,
    pub(super) settings: Option<super::settings::Settings>,
    clone_url: Entity<TextInput>,
    start_message: Option<(bool, String)>,
    busy: bool,
    pub(super) accounts: crate::accounts::AccountsFile,
    pub(super) account_menu: bool,
    pub(super) account_menu_at: gpui::Point<Pixels>,
    pub(super) connect: Option<super::accounts_ui::Connect>,
    pub(super) account_detail: Option<super::accounts_ui::AccountDetail>,
    pub(super) repo_list: Option<super::accounts_ui::RepoList>,
    pub(super) repo_filter: Entity<TextInput>,
    /// Wayland blur behind the window; None once found unavailable
    #[cfg(target_os = "linux")]
    blur: Option<Option<super::wayland_blur::Blur>>,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = AppState::load();
        let clone_url = cx.new(|cx| TextInput::new(cx, "https://github.com/owner/repo.git  ·  git@gitlab.com:group/repo.git"));
        cx.subscribe_in(&clone_url, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::Submit = ev {
                this.clone_repo(window, cx);
            }
        })
        .detach();

        let repo_filter = cx.new(|cx| TextInput::new(cx, "Filter"));
        cx.subscribe(&repo_filter, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        // the start page shows the update notice too
        cx.observe_global::<super::updater_ui::Updater>(|_, cx| cx.notify()).detach();
        let accounts = super::accounts_ui::init_accounts(cx);
        let mut ws = Self {
            settings: None,
            tabs: Vec::new(),
            active: 0,
            state: state.clone(),
            clone_url,
            start_message: None,
            busy: false,
            accounts,
            account_menu: false,
            account_menu_at: point(px(0.), px(0.)),
            connect: None,
            account_detail: None,
            repo_list: None,
            repo_filter,
            #[cfg(target_os = "linux")]
            blur: None,
        };
        for p in &state.open_tabs {
            if git::is_repo(p) {
                let view = cx.new(|cx| RepoView::new(p.clone(), window, cx));
                ws.watch_repo_view(&view, window, cx);
                ws.tabs.push(Tab::Repo(view));
            }
        }
        if ws.tabs.is_empty() {
            // Opened from inside a repository? Use it.
            if let Ok(cwd) = std::env::current_dir() {
                if git::is_repo(&cwd) {
                    let view = cx.new(|cx| RepoView::new(cwd, window, cx));
                    ws.watch_repo_view(&view, window, cx);
                    ws.tabs.push(Tab::Repo(view));
                }
            }
        }
        if ws.tabs.is_empty() {
            ws.tabs.push(Tab::Start);
        }
        ws.active = state.active_tab.min(ws.tabs.len() - 1);
        ws.publish_accounts(cx);
        ws
    }

    fn persist(&mut self, cx: &App) {
        self.state.open_tabs = self
            .tabs
            .iter()
            .filter_map(|t| match t {
                Tab::Repo(v) => Some(v.read(cx).path.clone()),
                Tab::Start => None,
            })
            .collect();
        self.state.active_tab = self.active;
        self.state.save();
    }

    pub fn open_repo(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // already open? focus it
        if let Some(ix) = self.tabs.iter().position(|t| matches!(t, Tab::Repo(v) if v.read(cx).path == path)) {
            self.active = ix;
        } else {
            let view = cx.new(|cx| RepoView::new(path.clone(), window, cx));
            self.watch_repo_view(&view, window, cx);
            if matches!(self.tabs.get(self.active), Some(Tab::Start)) {
                self.tabs[self.active] = Tab::Repo(view);
            } else {
                self.tabs.push(Tab::Repo(view));
                self.active = self.tabs.len() - 1;
            }
        }
        self.state.remember(&path);
        self.start_message = None;
        self.persist(cx);
        cx.notify();
    }

    /// The toolbar profile picture lives in the tab; the menu in the window.
    fn watch_repo_view(&mut self, view: &Entity<RepoView>, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(view, window, |this, _, ev: &super::repo_view::RepoViewEvent, window, cx| match ev {
            super::repo_view::RepoViewEvent::OpenAccounts(at) => this.toggle_account_menu(*at, cx),
            super::repo_view::RepoViewEvent::OpenRepo(path) => this.open_repo(path.clone(), window, cx),
        })
        .detach();
    }

    fn new_tab(&mut self, cx: &mut Context<Self>) {
        self.tabs.push(Tab::Start);
        self.active = self.tabs.len() - 1;
        cx.notify();
    }

    /// Move tab `from` to position `to`; the active tab stays active.
    fn move_tab(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let len = self.tabs.len();
        if from >= len || from == to {
            return;
        }
        let to = to.min(len - 1);
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        let a = self.active;
        self.active = if a == from {
            to
        } else if from < a && a <= to {
            a - 1
        } else if to <= a && a < from {
            a + 1
        } else {
            a
        };
        self.persist(cx);
        cx.notify();
    }

    fn close_tab(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        self.tabs.remove(ix);
        if self.tabs.is_empty() {
            self.tabs.push(Tab::Start);
        }
        if self.active >= self.tabs.len() || self.active > ix {
            self.active = self.active.saturating_sub(1).min(self.tabs.len() - 1);
        }
        self.persist(cx);
        cx.notify();
    }

    fn prompt_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open repository".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            this.update_in(cx, |this, window, cx| {
                if git::is_repo(&path) {
                    this.open_repo(path, window, cx);
                } else {
                    this.start_message = Some((true, format!("{} is not a Git repository.", path.display())));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn clone_repo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.clone_url.read(cx).text().trim().to_string();
        self.clone_url_into(url, window, cx);
    }

    pub(super) fn clone_url_into(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        if url.is_empty() || self.busy {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose destination folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(parent) = paths.into_iter().next() else { return };
            this.update(cx, |this, cx| {
                this.busy = true;
                this.start_message = Some((false, format!("Cloning {url} …")));
                cx.notify();
            })
            .ok();
            // show clone progress on the start page while it runs
            let sink: git::ops::progress::Sink = Default::default();
            let watch = sink.clone();
            let label = url.clone();
            let poll = this.clone();
            cx.spawn(async move |cx| {
                loop {
                    cx.background_executor().timer(std::time::Duration::from_millis(150)).await;
                    let p = watch.lock().unwrap().clone();
                    let Ok(busy) = poll.update(cx, |this, cx| {
                        if this.busy {
                            let text = match &p {
                                Some(p) => format!("Cloning {label} · {} {}%{}", p.phase, p.percent.unwrap_or(0), if p.detail.is_empty() { String::new() } else { format!(" · {}", p.detail) }),
                                None => format!("Cloning {label} …"),
                            };
                            this.start_message = Some((false, text));
                            cx.notify();
                        }
                        this.busy
                    }) else {
                        break;
                    };
                    if !busy {
                        break;
                    }
                }
            })
            .detach();
            let result = cx
                .background_executor()
                .spawn(async move { git::ops::progress::with(&sink, || git::ops::clone(&url, &parent)) })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(path) => this.open_repo(path, window, cx),
                    Err(e) => {
                        this.start_message = Some((true, e.to_string()));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    // ---- rendering ---------------------------------------------------------

    fn render_titlebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let is_mac = cfg!(target_os = "macos");
        let show_buttons = match window.window_decorations() {
            Decorations::Client { .. } => !is_mac,
            Decorations::Server => cfg!(target_os = "windows"),
        };

        // Translucent: the titlebar background leaves out the active tab, so
        // the tab sits on the window like the toolbar below it and both get
        // the same colour (stacked see-through layers would mix).
        let translucent = theme::translucent();
        // window corners (client decorations), inside the 1 px frame border
        let corner = match window.window_decorations() {
            Decorations::Client { tiling } if !is_mac && !tiling.is_tiled() => theme::RADIUS + px(1.),
            _ => px(0.),
        };
        let active_tab: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));

        let mut tabs: Vec<AnyElement> = Vec::new();
        for (ix, tab) in self.tabs.iter().enumerate() {
            let active = ix == self.active;
            let (title, dirty) = match tab {
                Tab::Repo(v) => {
                    let v = v.read(cx);
                    (v.title(), v.has_changes())
                }
                Tab::Start => ("New tab".to_string(), false),
            };
            let fg = if active { t.on_surface } else { t.outline };
            tabs.push(
                div()
                    .id(("tab", ix))
                    .h(px(30.))
                    .min_w(px(140.))
                    .max_w(px(220.))
                    .pl(px(12.))
                    .pr(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded_t(theme::RADIUS)
                    .text_color(fg)
                    .cursor_pointer()
                    .when(active, |s| s.bg(theme::pane(t.surface_container)))
                    .when(active && translucent, |s| {
                        let slot = active_tab.clone();
                        s.relative().child(
                            canvas(
                                // the canvas fills the padding box; the tab's
                                // background also covers its 2 px side borders
                                move |b, _, _| slot.set(Some(Bounds::new(point(b.origin.x - px(2.), b.origin.y), size(b.size.width + px(4.), b.size.height)))),
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                        )
                    })
                    .when(!active, |s| s.hover(|s| s.bg(t.hover)))
                    .border_x_2()
                    .border_color(transparent_black())
                    // drag a tab onto another one to move it there; the bar
                    // on the side shows where it lands
                    // a drag here sorts the tab, never moves the window
                    .on_hover(|hovered, window, _| {
                        if *hovered {
                            set_window_movable(window, false);
                        }
                    })
                    .on_drag(DraggedTab { ix, title: title.clone(), width: px(0.) }, |d, _, window, cx| {
                        let mut d = d.clone();
                        d.width = px(180.).min(window.viewport_size().width);
                        cx.new(|_| d)
                    })
                    .drag_over::<DraggedTab>(move |style, d, _, _| {
                        if d.ix == ix {
                            style
                        } else if d.ix > ix {
                            style.border_l_2().border_color(t.primary)
                        } else {
                            style.border_r_2().border_color(t.primary)
                        }
                    })
                    .on_drop(cx.listener(move |this, d: &DraggedTab, _, cx| this.move_tab(d.ix, ix, cx)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.active = ix;
                        // keyboard shortcuts follow the visible tab
                        if let Some(Tab::Repo(v)) = this.tabs.get(ix) {
                            window.focus(&gpui::Focusable::focus_handle(v.read(cx), cx));
                        }
                        this.persist(cx);
                        cx.notify();
                    }))
                    .child(icon(Icon::Folder, px(13.), fg))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                            .child(title),
                    )
                    .when(dirty, |s| s.child(div().size(px(6.)).rounded(px(3.)).bg(t.modified)))
                    .child(icon_button(("tab-close", ix), Icon::Close, px(20.), cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_tab(ix, cx);
                    })))
                    .into_any_element(),
            );
        }

        let drag_area = div()
            .id("titlebar-drag")
            .flex_1()
            .h_full()
            .window_control_area(WindowControlArea::Drag)
            .on_hover(|hovered, window, _| set_window_movable(window, *hovered))
            // a tab dropped on the free titlebar goes to the end
            .on_drop(cx.listener(|this, d: &DraggedTab, _, cx| {
                let last = this.tabs.len().saturating_sub(1);
                this.move_tab(d.ix, last, cx)
            }))
            .on_mouse_down(MouseButton::Left, |ev, window, _| {
                if ev.click_count == 2 {
                    if cfg!(target_os = "macos") {
                        window.titlebar_double_click();
                    } else {
                        window.zoom_window();
                    }
                } else {
                    start_window_move(window);
                }
            })
            .on_mouse_down(MouseButton::Right, |ev, window, _| window.show_window_menu(ev.position));

        div()
            .h(theme::TITLEBAR_H)
            .flex_none()
            .flex()
            .items_end()
            .when(!translucent, |s| s.bg(t.surface_lowest))
            .when(translucent, |s| {
                s.relative().child(
                    canvas(|_, _, _| {}, move |b, _, window, _| paint_titlebar_bg(b, corner, active_tab.get(), window))
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                )
            })
            .pl(if is_mac { px(78.) } else { px(10.) })
            .gap(px(2.))
            .child(
                div()
                    .h(theme::TITLEBAR_H)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pr(px(10.))
                    // the logo is part of the free titlebar: drag the window from here too
                    .id("titlebar-logo")
                    .on_hover(|hovered, window, _| set_window_movable(window, *hovered))
                    .on_mouse_down(MouseButton::Left, |ev, window, _| {
                        if ev.click_count == 1 {
                            start_window_move(window);
                        }
                    })
                    .child(gpui::img("logo/gitgud.svg").size(px(26.)).flex_none()),
            )
            .children(tabs)
            .child(
                div().h(theme::TITLEBAR_H).flex().items_center().pl(px(4.)).child(icon_button(
                    "new-tab",
                    Icon::Add,
                    px(28.),
                    cx.listener(|this, _, _, cx| this.new_tab(cx)),
                )),
            )
            .child(drag_area)
            .child(
                div().h(theme::TITLEBAR_H).flex().items_center().pr(px(6.)).child(
                    icon_button("settings", Icon::Settings, px(28.), cx.listener(|this, _, window, cx| this.open_settings(window, cx)))
                        .tooltip(super::overlay::tooltip("Settings")),
                ),
            )
            .when(show_buttons, |s| s.child(window_buttons(window)))
    }

    fn render_start(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let recent: Vec<AnyElement> = self
            .state
            .recent
            .iter()
            .filter(|p| p.exists())
            .take(8)
            .enumerate()
            .map(|(ix, p)| {
                let path = p.clone();
                let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                div()
                    .id(("recent", ix))
                    .h(px(36.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(theme::RADIUS)
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_repo(path.clone(), window, cx)))
                    .child(icon(Icon::Folder, px(15.), t.primary))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                    .child(div().flex_1().truncate().text_color(t.outline).text_size(theme::text_sm()).child(p.display().to_string()))
                    .into_any_element()
            })
            .collect();

        let me = cx.entity().downgrade();
        let profile = super::accounts_ui::profile_button(None, cx, move |at, _, cx| {
            me.update(cx, |this, cx| this.toggle_account_menu(at, cx)).ok();
        });
        div()
            .size_full()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::pane(t.surface))
            .child(div().absolute().top(px(8.)).right(px(12.)).child(profile))
            .children(super::updater_ui::chip(cx).map(|c| div().absolute().bottom(px(10.)).right(px(12.)).text_size(theme::text_sm()).child(c)))
            .child(
                div()
                    .w(px(560.))
                    .flex()
                    .flex_col()
                    .gap(px(20.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(div().text_size(px(24.)).font_weight(FontWeight::BOLD).child("Open a repository"))
                            .child(div().text_color(t.on_surface_variant).child("Open a local repository or clone one from GitHub / GitLab.")),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                button("open", "Open local repository …")
                                    .kind(ButtonKind::Filled)
                                    .icon(Icon::Folder)
                                    .height(36.)
                                    .on_click(cx.listener(|this, _, window, cx| this.prompt_open(window, cx))),
                            ),
                    )
                    .child(
                        div()
                            .p(px(16.))
                            .rounded(theme::RADIUS_LG)
                            .bg(t.surface_container)
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(icon(Icon::Hub, px(15.), t.on_surface_variant))
                                    .child(div().font_weight(FontWeight::BOLD).child("Clone")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.))
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_1()
                                            .h(px(34.))
                                            .px(px(12.))
                                            .flex()
                                            .items_center()
                                            .rounded(px(6.))
                                            .border_1()
                                            .border_color(t.outline)
                                            .child(self.clone_url.clone()),
                                    )
                                    .child(
                                        button("clone", "Clone …")
                                            .kind(ButtonKind::Tonal)
                                            .icon(Icon::Clone)
                                            .height(34.)
                                            .disabled(self.busy)
                                            .on_click(cx.listener(|this, _, window, cx| this.clone_repo(window, cx))),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(theme::text_sm())
                                    .text_color(t.outline)
                                    .child("HTTPS uses your Git credential helper, SSH uses your SSH agent."),
                            ),
                    )
                    .when_some(self.start_message.clone(), |s, (err, msg)| {
                        s.child(
                            div()
                                .px(px(12.))
                                .py(px(8.))
                                .rounded(theme::RADIUS)
                                .bg(if err { t.error.opacity(0.14) } else { t.selected })
                                .text_color(if err { t.error } else { t.on_surface })
                                .child(msg),
                        )
                    })
                    .children(self.render_remote_repos(cx))
                    .when(!recent.is_empty(), |s| {
                        s.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(theme::text_xs() + px(0.5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(t.on_surface_variant)
                                        .pb(px(4.))
                                        .child("RECENT"),
                                )
                                .children(recent),
                        )
                    }),
            )
    }
}

fn window_buttons(window: &Window) -> impl IntoElement {
    let t = theme();
    let maximized = window.is_maximized();
    let btn = |id: &'static str, ic: Icon, area: WindowControlArea, close: bool| {
        div()
            .id(id)
            .w(px(46.))
            .h(theme::TITLEBAR_H)
            .flex()
            .items_center()
            .justify_center()
            .window_control_area(area)
            .when(close, |s| s.hover(|s| s.bg(gpui::rgb(0xc42b1c))))
            .when(!close, |s| s.hover(|s| s.bg(t.hover)))
            .child(icon(ic, px(14.), t.on_surface_variant))
    };
    div()
        .flex()
        .child(btn("win-min", Icon::Minimize, WindowControlArea::Min, false).on_click(|_, window, _| window.minimize_window()))
        .child(
            btn("win-max", if maximized { Icon::Restore } else { Icon::Maximize }, WindowControlArea::Max, false)
                .on_click(|_, window, _| window.zoom_window()),
        )
        .child(btn("win-close", Icon::Close, WindowControlArea::Close, true).on_click(|_, _, cx| cx.quit()))
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let decorations = window.window_decorations();
        let rounding = theme::RADIUS + px(2.);
        match decorations {
            Decorations::Client { tiling } if !tiling.is_tiled() => window.set_client_inset(FRAME_INSET),
            Decorations::Client { .. } => window.set_client_inset(px(0.)),
            Decorations::Server => {}
        }
        #[cfg(target_os = "linux")]
        self.update_blur(decorations, rounding, window);

        let content = match self.tabs.get(self.active) {
            Some(Tab::Repo(v)) => v.clone().into_any_element(),
            _ => self.render_start(cx).into_any_element(),
        };

        let inner = div()
            .id("window")
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            // translucent: the areas inside paint their own see-through backgrounds
            .when(!theme::translucent(), |s| s.bg(t.surface))
            .font_family(t.font_sans.clone())
            .text_size(theme::text())
            .line_height(px((16. * theme::scale()).round()))
            .text_color(t.on_surface)
            .cursor(CursorStyle::Arrow)
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .child(self.render_titlebar(window, cx))
            .child(div().flex_1().min_h_0().child(content))
            .children(self.render_account_menu(window, cx))
            .children(self.render_connect(window, cx))
            .children(self.render_account_detail(window, cx))
            .children(self.render_settings(window, cx));

        // Linux client-side decorations: transparent inset with resize edges
        div()
            .id("frame")
            .size_full()
            .bg(transparent_black())
            .map(|el| match decorations {
                Decorations::Server => el.child(inner),
                Decorations::Client { tiling } => el
                    .child(
                        canvas(
                            |_b, window, _| {
                                window.insert_hitbox(
                                    Bounds::new(point(px(0.), px(0.)), window.window_bounds().get_bounds().size),
                                    HitboxBehavior::Normal,
                                )
                            },
                            move |_b, hitbox, window, _| {
                                let size = window.window_bounds().get_bounds().size;
                                if let Some(edge) = resize_edge(window.mouse_position(), FRAME_INSET, size) {
                                    window.set_cursor_style(cursor_for(edge), &hitbox);
                                }
                            },
                        )
                        .size_full()
                        .absolute(),
                    )
                    .when(!tiling.is_tiled(), |el| el.p(FRAME_INSET))
                    .on_mouse_move(|_, window, _| window.refresh())
                    .on_mouse_down(MouseButton::Left, move |e, window, _| {
                        let size = window.window_bounds().get_bounds().size;
                        if let Some(edge) = resize_edge(e.position, FRAME_INSET, size) {
                            window.start_window_resize(edge);
                        }
                    })
                    .child(
                        inner
                            .when(!tiling.is_tiled(), |el| {
                                el.rounded(rounding)
                                    .border_1()
                                    .border_color(t.outline_variant.opacity(0.6))
                                    .shadow(vec![gpui::BoxShadow {
                                        color: gpui::hsla(0., 0., 0., 0.45),
                                        blur_radius: FRAME_INSET / 1.5,
                                        spread_radius: px(0.),
                                        offset: point(px(0.), px(1.)),
                                    }])
                            }),
                    ),
            })
    }
}

impl Workspace {
    /// Wayland: blur behind the window's rounded rectangle while translucent.
    #[cfg(target_os = "linux")]
    fn update_blur(&mut self, decorations: Decorations, rounding: Pixels, window: &Window) {
        if !theme::translucent() && self.blur.is_none() {
            return;
        }
        let Some(blur) = self.blur.get_or_insert_with(|| super::wayland_blur::Blur::new(window)) else { return };
        let size = window.viewport_size();
        let (inset, radius) = match decorations {
            Decorations::Client { tiling } if !tiling.is_tiled() => (f32::from(FRAME_INSET), f32::from(rounding)),
            _ => (0., 0.),
        };
        // KWin measures the region from the window geometry, i.e. without
        // the shadow inset (the protocol says surface-local; KWin differs)
        blur.set(theme::translucent().then(|| super::wayland_blur::Area {
            x: 0,
            y: 0,
            w: (f32::from(size.width) - 2. * inset) as i32,
            h: (f32::from(size.height) - 2. * inset) as i32,
            radius: radius.round() as i32,
        }));
    }
}

/// Translucent titlebar background: the whole bar except the active tab
/// (rounded at the top like the tab), which paints its own background.
/// `corner`: the window's own rounding, which paths are not clipped to.
fn paint_titlebar_bg(bar: Bounds<Pixels>, corner: Pixels, tab: Option<Bounds<Pixels>>, window: &mut Window) {
    let (left, top, right, bottom) = (bar.left(), bar.top(), bar.right(), bar.bottom());
    let mut path = gpui::PathBuilder::fill();
    path.move_to(point(left, bottom));
    path.line_to(point(left, top + corner));
    if corner > px(0.) {
        path.arc_to(point(corner, corner), px(0.), false, true, point(left + corner, top));
    }
    path.line_to(point(right - corner, top));
    if corner > px(0.) {
        path.arc_to(point(corner, corner), px(0.), false, true, point(right, top + corner));
    }
    path.line_to(point(right, bottom));
    if let Some(tab) = tab {
        let r = theme::RADIUS.min(tab.size.width / 2.).min(tab.size.height);
        let radii = point(r, r);
        let (tl, tr, tt) = (tab.left(), tab.right(), tab.top());
        path.line_to(point(tr, bottom));
        path.line_to(point(tr, tt + r));
        path.arc_to(radii, px(0.), false, false, point(tr - r, tt));
        path.line_to(point(tl + r, tt));
        path.arc_to(radii, px(0.), false, false, point(tl, tt + r));
        path.line_to(point(tl, bottom));
    }
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, theme::pane(theme().surface_lowest));
    }
}

fn cursor_for(edge: ResizeEdge) -> CursorStyle {
    match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}

fn resize_edge(pos: Point<Pixels>, inset: Pixels, size: Size<Pixels>) -> Option<ResizeEdge> {
    let corner = inset * 2.;
    let top = pos.y < inset;
    let bottom = pos.y > size.height - inset;
    let left = pos.x < inset;
    let right = pos.x > size.width - inset;
    let near_top = pos.y < corner;
    let near_bottom = pos.y > size.height - corner;
    let near_left = pos.x < corner;
    let near_right = pos.x > size.width - corner;
    Some(if (top && near_left) || (left && near_top) {
        ResizeEdge::TopLeft
    } else if (top && near_right) || (right && near_top) {
        ResizeEdge::TopRight
    } else if (bottom && near_left) || (left && near_bottom) {
        ResizeEdge::BottomLeft
    } else if (bottom && near_right) || (right && near_bottom) {
        ResizeEdge::BottomRight
    } else if top {
        ResizeEdge::Top
    } else if bottom {
        ResizeEdge::Bottom
    } else if left {
        ResizeEdge::Left
    } else if right {
        ResizeEdge::Right
    } else {
        return None;
    })
}

use gpui::App;

/// Move the window with the mouse-down being handled (Windows does it via
/// the hit-test area instead).
fn start_window_move(window: &mut Window) {
    #[cfg(target_os = "macos")]
    super::mac_titlebar::start_window_drag(window);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    window.start_window_move();
    #[cfg(target_os = "windows")]
    let _ = window;
}

/// macOS: let a drag in the native titlebar strip move the window or not.
fn set_window_movable(window: &mut Window, movable: bool) {
    #[cfg(target_os = "macos")]
    super::mac_titlebar::set_movable(window, movable);
    #[cfg(not(target_os = "macos"))]
    let _ = (window, movable);
}
