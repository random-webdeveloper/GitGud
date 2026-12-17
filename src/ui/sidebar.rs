//! Left sidebar: branches (local / remote) on top; worktrees, tags, submodules
//! and stashes docked at the bottom.

use gpui::{AnyElement, Context, FontWeight, ElementId, div, prelude::*, px};
use std::collections::HashSet;

use super::components::{icon, segment, segmented};
use super::context_menu::MenuTarget;
use super::repo_view::RepoView;
use crate::assets::Icon;
use crate::git::{self, Host};
use crate::theme::{self, theme};

/// Narrowest the left column can be dragged to, and how much room it
/// always leaves the commit list next to the detail panel.
const MIN_SIDEBAR_W: f32 = 180.;
pub(super) const MIN_CENTRE_W: f32 = 320.;

/// The left column's right edge being dragged.
pub(super) struct DraggedSidebar;

impl Render for DraggedSidebar {
    fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// A branch in the sidebar list.
#[derive(Clone, PartialEq, Eq)]
pub enum BranchKey {
    Local(String),
    /// remote name, branch name
    Remote(String, String),
}

/// A branch as the sidebar shows it, for moving with the arrow keys.
#[derive(Clone)]
pub struct BranchStop {
    key: BranchKey,
    tip: Option<git2::Oid>,
    /// child index in the scrolling branch list
    row: usize,
}

impl RepoView {
    /// Show `key`'s tip in the graph and mark it in the sidebar.
    fn show_branch(&mut self, key: BranchKey, tip: Option<git2::Oid>, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.branch_cursor = Some(key);
        window.focus(&self.sidebar_focus, cx);
        if let Some(oid) = tip {
            self.jump_to_commit(oid, cx);
        }
        cx.notify();
    }

    /// Up / Down in the branch list.
    pub(super) fn move_branch_cursor(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.branch_order.is_empty() {
            return;
        }
        let pos = self.branch_cursor.as_ref().and_then(|k| self.branch_order.iter().position(|s| &s.key == k));
        let next = match pos {
            Some(p) => (p as isize + step).clamp(0, self.branch_order.len() as isize - 1) as usize,
            None => 0,
        };
        let stop = self.branch_order[next].clone();
        self.sidebar_scroll.scroll_to_item(stop.row);
        self.branch_cursor = Some(stop.key);
        if let Some(oid) = stop.tip {
            self.jump_to_commit(oid, cx);
        }
        cx.notify();
    }

    /// The marked branch, while its tip is what the graph shows selected.
    fn branch_marked(&self, key: &BranchKey, tip: Option<git2::Oid>) -> bool {
        self.branch_cursor.as_ref() == Some(key)
            && tip.is_some_and(|oid| self.selection == super::repo_view::Selection::Commit(oid))
    }

    pub(super) fn sidebar_w(&self) -> gpui::Pixels {
        px(self.cols.sidebar)
    }

    /// Body drag: put the left column's right edge at `x` (relative to the
    /// body, which is `total` wide).
    pub(super) fn resize_sidebar(&mut self, x: f32, total: f32, cx: &mut Context<Self>) {
        let max = (total - self.cols.panel - MIN_CENTRE_W).max(MIN_SIDEBAR_W);
        let w = x.clamp(MIN_SIDEBAR_W, max).round();
        if w != self.cols.sidebar {
            self.cols.sidebar = w;
            self.cols_dirty = true;
            cx.notify();
        }
    }

    /// Left column with a grip on its right edge to resize it; double-click
    /// the grip for the default width.
    pub(super) fn with_sidebar_grip(&self, column: AnyElement, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        div().relative().flex_none().flex().child(column).child(
            div()
                .id("sidebar-grip")
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(px(5.))
                .cursor_col_resize()
                .hover(|s| s.bg(t.primary.opacity(0.5)))
                .on_drag(DraggedSidebar, |_, _, _, cx| cx.new(|_| DraggedSidebar))
                .on_click(cx.listener(|this, ev: &gpui::ClickEvent, _, cx| {
                    if ev.click_count() == 2 {
                        this.cols.sidebar = f32::from(theme::SIDEBAR_W);
                        this.cols.save();
                        cx.notify();
                    }
                })),
        )
    }

    fn section_header(
        &self,
        id: &'static str,
        title: &'static str,
        count: impl Into<Option<usize>>,
        open: bool,
        cx: &mut Context<Self>,
        toggle: impl Fn(&mut Self) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let t = theme();
        div()
            .id(id)
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .h(px(28.))
            .px(px(4.))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(px(6.))
            .cursor_pointer()
            .text_color(t.on_surface_variant)
            .hover(|s| s.bg(t.hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                toggle(this);
                this.open.save();
                cx.notify();
            }))
            .child(icon(if open { Icon::ChevronDown } else { Icon::ChevronRight }, px(12.), t.on_surface_variant))
            .child(div().flex_none().text_size(px(10.5)).font_weight(FontWeight::BOLD).child(title.to_uppercase()))
            // no number while it is unknown (no account, loading, error)
            .when_some(count.into(), |s, n| s.child(div().min_w_0().truncate().text_size(px(10.5)).text_color(t.outline).child(n.to_string())))
    }

    fn item(id: impl Into<ElementId>, indent: f32) -> gpui::Stateful<gpui::Div> {
        let t = theme();
        div()
            .id(id)
            .h(px(24.))
            .w_full()
            .pl(px(indent))
            .pr(px(10.))
            .flex()
            .items_center()
            .gap(px(7.))
            .text_color(t.on_surface_variant)
            .cursor_pointer()
            .hover(|s| s.bg(t.hover))
    }

    /// Collapsible group of branches sharing a "prefix/".
    #[allow(clippy::too_many_arguments)]
    fn folder_row(&self, key: String, name: String, indent: f32, count: usize, open: bool, has_head: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = theme();
        let fg = if has_head && !open { t.primary } else { t.on_surface_variant };
        Self::item(ElementId::Name(key.clone().into()), indent - 14.)
            .gap(px(2.))
            .text_color(fg)
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.collapsed_groups.remove(&key) {
                    this.collapsed_groups.insert(key.clone());
                }
                cx.notify();
            }))
            .child(icon(if open { Icon::ChevronDown } else { Icon::ChevronRight }, px(12.), t.outline))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(icon(Icon::Folder, px(13.), fg))
                    .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(name)),
            )
            .child(div().text_size(theme::text_xs()).text_color(t.outline).child(count.to_string()))
            .into_any_element()
    }

    /// "Working copy" entry above the branches (setting), with the kinds of
    /// change it holds; selecting it opens the commit panel.
    fn render_wip_entry(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let s = &self.status;
        let (m, a, d) = (s.count(&['M', 'R', 'C']), s.count(&['A', '?']), s.count(&['D']));
        let selected = self.selection == super::repo_view::Selection::Wip && self.file_view.is_none();
        let fg = if self.wip_dirty() { t.on_surface } else { t.on_surface_variant };
        // edge to edge like the branch rows below; an explicit width (minus
        // the 1 px right border) because w_full() let a clean entry shrink
        // to its content
        let w = self.sidebar_w() - px(1.);
        div().flex_none().w(w).pb(px(4.)).child(
            div()
                .id("wip-entry")
                .w(w)
                .h(px(28.))
                .pl(px(12.))
                .pr(px(10.))
                .flex()
                .items_center()
                .gap(px(7.))
                .cursor_pointer()
                .text_color(fg)
                .when(selected, |s| s.bg(t.selected))
                .when(!selected, |s| s.hover(|s| s.bg(t.hover)))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_file(cx);
                    this.select(super::repo_view::Selection::Wip, cx);
                    window.focus(&this.list_focus, cx);
                }))
                .child(icon(Icon::Edit, px(13.), fg))
                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child("Working copy"))
                .when_some(s.in_progress.as_ref(), |el, op| {
                    el.child(div().text_size(theme::text_xs()).font_weight(FontWeight::BOLD).text_color(t.modified).child(op.kind.label()))
                })
                .when(m > 0, |el| el.child(super::graph_view::stat(Icon::Edit, m, t.modified)))
                .when(a > 0, |el| el.child(super::graph_view::stat(Icon::Add, a, t.added)))
                .when(d > 0, |el| el.child(super::graph_view::stat(Icon::Remove, d, t.deleted)))
                .when(!self.wip_dirty(), |el| el.child(div().text_size(theme::text_xs()).text_color(t.outline).child("clean"))),
        )
    }

    pub(super) fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let filter = self.filter.read(cx).text().to_lowercase();
        let matches = |s: &str| filter.is_empty() || s.to_lowercase().contains(&filter);
        let Some(data) = self.data.clone() else {
            return div().w(self.sidebar_w()).flex_none().bg(theme::pane(t.surface_low)).into_any_element();
        };

        let mut rows: Vec<AnyElement> = Vec::new();
        let mut order: Vec<BranchStop> = Vec::new();

        // ---- Worktrees (only when there are linked ones) ---------------------
        if !data.worktrees.is_empty() {
            rows.push(
                div()
                    .px(px(4.))
                    .flex()
                    .child(self.section_header("sec-worktrees", "Worktrees", data.worktrees.len(), self.open.worktrees, cx, |v| {
                        v.open.worktrees = !v.open.worktrees
                    }))
                    .into_any_element(),
            );
            if self.open.worktrees {
                for (ix, w) in data.worktrees.iter().enumerate() {
                    let name = w.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    if !matches(&name) && !matches(&w.head) {
                        continue;
                    }
                    let (p1, p2) = (w.path.clone(), w.path.clone());
                    let fg = if w.current { t.primary } else if w.missing { t.outline } else { t.on_surface_variant };
                    rows.push(
                        Self::item(("worktree", ix), 26.)
                            .text_color(fg)
                            .when(w.current, |s| s.bg(t.selected.opacity(0.6)))
                            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                                if ev.click_count() == 2 {
                                    this.open_worktree(p1.clone(), cx);
                                }
                            }))
                            .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                this.open_menu(MenuTarget::Worktree(p2.clone()), ev.position, gpui::Anchor::TopLeft, cx);
                            }))
                            .child(icon(if w.current { Icon::Check } else { Icon::Tree }, px(13.), fg))
                            .child(div().flex_1().min_w_0().truncate().when(w.current, |s| s.font_weight(FontWeight::BOLD)).child(name))
                            .when(w.locked, |s| s.child(div().text_size(theme::text_xs()).text_color(t.modified).child("locked")))
                            .when(w.missing, |s| s.child(div().text_size(theme::text_xs()).text_color(t.error).child("missing")))
                            .child(div().max_w(px(90.)).truncate().text_size(theme::text_xs()).text_color(t.outline).child(w.head.clone()))
                            .into_any_element(),
                    );
                }
            }
        }
        // worktrees go to the bottom group with tags, submodules, stashes
        let worktree_rows = std::mem::take(&mut rows);

        // ---- Branches -------------------------------------------------------
        let branch_count = if self.remote_mode {
            data.remotes.iter().map(|r| r.branches.len()).sum()
        } else {
            data.locals.len()
        };
        let remote_mode = self.remote_mode;
        rows.push(
            div()
                .w_full()
                .h(px(30.))
                .pl(px(4.))
                .pr(px(8.))
                .flex()
                .items_center()
                .gap(px(4.))
                .overflow_hidden()
                .child(self.section_header("sec-branches", "Branches", branch_count, self.open.branches, cx, |v| {
                    v.open.branches = !v.open.branches
                }))
                .child(segmented(
                    22.,
                    vec![
                        segment("seg-local", Some("Local"), None, !remote_mode, true, false, cx.listener(|this, _, _, cx| {
                            this.remote_mode = false;
                            cx.notify();
                        }))
                        // fixed widths (room for the check): switching never shifts anything
                        .w(px(62.))
                        .justify_center()
                        .into_any_element(),
                        segment("seg-remote", Some("Remote"), None, remote_mode, false, true, cx.listener(|this, _, _, cx| {
                            this.remote_mode = true;
                            cx.notify();
                        }))
                        .w(px(74.))
                        .justify_center()
                        .into_any_element(),
                    ],
                ))
                .into_any_element(),
        );
        if self.open.branches {
            if !self.remote_mode {
                let names = data.locals.iter().enumerate().filter(|(_, b)| matches(&b.name)).map(|(ix, b)| (ix, b.name.as_str()));
                let head = data.locals.iter().position(|b| b.is_head);
                for entry in branch_tree(names, "local:", head, &self.collapsed_groups, !filter.is_empty()) {
                    let (ix, leaf, depth) = match entry {
                        TreeEntry::Folder { key, name, depth, count, open, has_head } => {
                            rows.push(self.folder_row(key, name, 26. + depth as f32 * BRANCH_INDENT, count, open, has_head, cx));
                            continue;
                        }
                        TreeEntry::Leaf { ix, name, depth } => (ix, name, depth),
                    };
                    let b = &data.locals[ix];
                    let name = b.name.clone();
                    let tip = b.oid;
                    let key = BranchKey::Local(b.name.clone());
                    let marked = self.branch_marked(&key, tip);
                    order.push(BranchStop { key: key.clone(), tip, row: rows.len() });
                    let menu_name = b.name.clone();
                    let fg = if b.is_head { t.primary } else { t.on_surface_variant };
                    let drag_row = super::branch_dnd::draggable(Self::item(("local", ix), 26. + depth as f32 * BRANCH_INDENT), b.name.clone(), false);
                    let row = self.droppable(drag_row, b.name.clone(), cx);
                    rows.push(
                        row
                            .when(b.is_head, |s| s.bg(t.selected.opacity(0.6)))
                            .when(marked, |s| s.bg(if b.is_head { t.selected } else { t.selected.opacity(0.4) }))
                            .text_color(fg)
                            // click: show the branch tip in the graph; double-click: check out
                            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                                if ev.click_count() == 2 {
                                    let n = name.clone();
                                    this.run_op("Checkout", move |p| git::ops::checkout(p, &n), cx);
                                } else {
                                    this.show_branch(key.clone(), tip, window, cx);
                                }
                            }))
                            .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                this.open_menu(MenuTarget::LocalBranch(menu_name.clone()), ev.position, gpui::Anchor::TopLeft, cx);
                            }))
                            .child(icon(if b.is_head { Icon::Check } else { Icon::Branch }, px(13.), fg))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .when(b.is_head, |s| s.font_weight(FontWeight::BOLD))
                                    .child(leaf),
                            )
                            .when(b.ahead > 0, |s| {
                                s.child(div().text_size(theme::text_xs()).font_weight(FontWeight::SEMIBOLD).text_color(t.primary).child(format!("↑{}", b.ahead)))
                            })
                            .when(b.behind > 0, |s| {
                                s.child(div().text_size(theme::text_xs()).font_weight(FontWeight::SEMIBOLD).text_color(t.modified).child(format!("↓{}", b.behind)))
                            })
                            .when(!b.has_upstream, |s| s.child(div().text_size(theme::text_xs()).text_color(t.outline).child("local")))
                            .into_any_element(),
                    );
                }
            } else {
                for (ri, r) in data.remotes.iter().enumerate() {
                    let (hbg, hfg) = match r.host {
                        Host::GitLab => (t.lane(6).opacity(0.18), t.lane(6)),
                        Host::GitHub => (t.surface_highest, t.on_surface),
                        Host::Other => (t.surface_high, t.on_surface_variant),
                    };
                    let remote_name = r.name.clone();
                    rows.push(
                        Self::item(("remote-head", ri), 26.)
                            .cursor_default()
                            .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                this.open_menu(MenuTarget::Remote(remote_name.clone()), ev.position, gpui::Anchor::TopLeft, cx);
                            }))
                            .child(icon(Icon::Hub, px(13.), t.on_surface_variant))
                            .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(r.name.clone()))
                            .child(
                                div()
                                    .h(px(16.))
                                    .px(px(6.))
                                    .rounded(px(8.))
                                    .bg(hbg)
                                    .text_color(hfg)
                                    .text_size(theme::text_xs())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex()
                                    .items_center()
                                    .child(r.host.label()),
                            )
                            .into_any_element(),
                    );
                    let names = r.branches.iter().enumerate().filter(|(_, b)| matches(b)).map(|(bi, b)| (bi, b.as_str()));
                    let prefix = format!("remote:{}:", r.name);
                    for entry in branch_tree(names, &prefix, None, &self.collapsed_groups, !filter.is_empty()) {
                        let (bi, leaf, depth) = match entry {
                            TreeEntry::Folder { key, name, depth, count, open, has_head } => {
                                rows.push(self.folder_row(key, name, 46. + depth as f32 * BRANCH_INDENT, count, open, has_head, cx));
                                continue;
                            }
                            TreeEntry::Leaf { ix, name, depth } => (ix, name, depth),
                        };
                        let b = &r.branches[bi];
                        let (remote, branch) = (r.name.clone(), b.clone());
                        let tip = r.oids.get(b).copied();
                        let key = BranchKey::Remote(r.name.clone(), b.clone());
                        let marked = self.branch_marked(&key, tip);
                        order.push(BranchStop { key: key.clone(), tip, row: rows.len() });
                        let (menu_remote, menu_branch) = (r.name.clone(), b.clone());
                        let full = format!("{}/{}", r.name, b);
                        rows.push(
                            super::branch_dnd::draggable(Self::item(ElementId::NamedInteger(format!("remote-{ri}").into(), bi as u64), 46. + depth as f32 * BRANCH_INDENT), full, true)
                                .when(marked, |s| s.bg(t.selected.opacity(0.4)))
                                .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                                    if ev.click_count() == 2 {
                                        let (r, b) = (remote.clone(), branch.clone());
                                        this.run_op("Checkout", move |p| git::ops::checkout_remote(p, &r, &b), cx);
                                    } else {
                                        this.show_branch(key.clone(), tip, window, cx);
                                    }
                                }))
                                .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    let target = MenuTarget::RemoteBranch { remote: menu_remote.clone(), branch: menu_branch.clone() };
                                    this.open_menu(target, ev.position, gpui::Anchor::TopLeft, cx);
                                }))
                                .child(icon(Icon::Cloud, px(12.), t.on_surface_variant))
                                .child(div().flex_1().min_w_0().truncate().child(leaf))
                                .into_any_element(),
                        );
                    }
                }
                rows.push(
                    Self::item("add-remote", 26.)
                        .text_color(t.outline)
                        .on_click(cx.listener(|this, _, _, cx| this.ask_add_remote(cx)))
                        .child(icon(Icon::Add, px(13.), t.outline))
                        .child("Add remote …")
                        .into_any_element(),
                );
            }
        }

        // branches fill the top; everything below docks at the bottom of the
        // sidebar and opens upwards
        let branch_rows = std::mem::take(&mut rows);
        self.branch_order = order;
        rows = worktree_rows;

        // ---- Pull / merge requests (GitHub / GitLab remotes only) ------------------
        self.render_pr_section(&mut rows, &matches, cx);

        // ---- Tags (only when there are any) ---------------------------------------
        if !data.tags.is_empty() {
        rows.push(
            div()
                .mt(px(4.))
                .px(px(4.))
                .flex()
                .child(self.section_header("sec-tags", "Tags", data.tags.len(), self.open.tags, cx, |v| v.open.tags = !v.open.tags))
                .into_any_element(),
        );
        if self.open.tags {
            for (ix, tag) in data.tags.iter().enumerate().filter(|(_, t)| matches(&t.name)) {
                let (oid, name) = (tag.oid, tag.name.clone());
                rows.push(
                    Self::item(("tag", ix), 26.)
                        .on_click(cx.listener(move |this, _, _, cx| this.jump_to_commit(oid, cx)))
                        .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                            this.open_menu(MenuTarget::Tag(name.clone()), ev.position, gpui::Anchor::TopLeft, cx);
                        }))
                        .child(icon(Icon::Tag, px(13.), t.on_surface_variant))
                        .child(div().flex_1().min_w_0().truncate().child(tag.name.clone()))
                        .when_some(tag.time, |s, time| s.child(div().text_size(theme::text_xs()).text_color(t.outline).child(git::format_date(time))))
                        .into_any_element(),
                );
            }
        }
        }

        // ---- Submodules ------------------------------------------------------
        if !data.submodules.is_empty() {
        rows.push(
            div()
                .mt(px(4.))
                .px(px(4.))
                .flex()
                .child(self.section_header("sec-subs", "Submodules", data.submodules.len(), self.open.subs, cx, |v| v.open.subs = !v.open.subs))
                .into_any_element(),
        );
        if self.open.subs {
            for (ix, s) in data.submodules.iter().enumerate().filter(|(_, s)| matches(&s.path)) {
                let (p1, p2) = (s.path.clone(), s.path.clone());
                let fg = if s.initialized { t.on_surface_variant } else { t.outline };
                rows.push(
                    Self::item(("sub", ix), 26.)
                        .text_color(fg)
                        .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                            if ev.click_count() == 2 {
                                this.open_submodule(&p1, cx);
                            }
                        }))
                        .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                            this.open_menu(MenuTarget::Submodule(p2.clone()), ev.position, gpui::Anchor::TopLeft, cx);
                        }))
                        .child(icon(Icon::Submodule, px(13.), fg))
                        .child(div().flex_1().min_w_0().truncate().child(s.path.clone()))
                        .when(!s.initialized, |el| el.child(div().text_size(theme::text_xs()).text_color(t.outline).child("not initialized")))
                        .when(s.outdated, |el| el.child(div().text_size(theme::text_xs()).text_color(t.modified).child("outdated")))
                        .child(div().font_family(t.font_mono.clone()).text_size(theme::text_xs()).text_color(t.outline).child(s.short.clone()))
                        .when(s.dirty, |el| el.child(div().size(px(6.)).rounded(px(3.)).bg(t.modified)))
                        .into_any_element(),
                );
            }
        }
        }

        // ---- Stashes -----------------------------------------------------------
        if !data.stashes.is_empty() {
        rows.push(
            div()
                .mt(px(4.))
                .px(px(4.))
                .flex()
                .child(self.section_header("sec-stash", "Stashes", data.stashes.len(), self.open.stash, cx, |v| v.open.stash = !v.open.stash))
                .into_any_element(),
        );
        if self.open.stash {
            for (ix, st) in data.stashes.iter().enumerate().filter(|(_, s)| matches(&s.message)) {
                let (oid, index) = (st.oid, st.index);
                let selected = self.selection == super::repo_view::Selection::Commit(oid);
                rows.push(
                    Self::item(("stash", ix), 26.)
                        .when(selected, |s| s.bg(t.selected))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.close_file(cx);
                            this.select(super::repo_view::Selection::Commit(oid), cx);
                        }))
                        .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                            this.open_menu(MenuTarget::Stash { index, oid }, ev.position, gpui::Anchor::TopLeft, cx);
                        }))
                        .child(icon(Icon::Stash, px(13.), t.on_surface_variant))
                        .child(div().flex_1().min_w_0().truncate().child(stash_label(&st.message)))
                        .child(div().font_family(t.font_mono.clone()).text_size(theme::text_xs()).text_color(t.outline).child(format!("{{{index}}}")))
                        .into_any_element(),
                );
            }
        }
        }

        div()
            .w(self.sidebar_w())
            .flex_none()
            .flex()
            .flex_col()
            .bg(theme::pane(t.surface_low))
            .overflow_hidden()
            .border_r_1()
            .border_color(t.outline_variant.opacity(0.5))
            .child(
                div().flex_none().p(px(8.)).pb(px(4.)).child(
                    div()
                        .w(self.sidebar_w() - px(17.))
                        .h(px(28.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded(theme::RADIUS)
                        .bg(t.surface_container)
                        .border_1()
                        .border_color(t.outline_variant.opacity(0.5))
                        .text_size(theme::text_sm() + px(0.5))
                        .child(icon(Icon::Filter, px(13.), t.outline))
                        .child(div().flex_1().min_w_0().overflow_hidden().child(self.filter.clone())),
                ),
            )
            .when(super::repo_view::wip_in_sidebar(), |s| s.child(self.render_wip_entry(cx)))
            .child(
                div()
                    .id("sidebar-scroll")
                    .key_context("Sidebar")
                    .track_focus(&self.sidebar_focus)
                    .track_scroll(&self.sidebar_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb(px(8.))
                    .children(branch_rows),
            )
            .when(!rows.is_empty(), |s| {
                s.child(
                    div()
                        .id("sidebar-bottom")
                        .flex_none()
                        .max_h(gpui::relative(0.5))
                        .overflow_y_scroll()
                        .pt(px(2.))
                        .pb(px(6.))
                        .border_t_1()
                        .border_color(t.outline_variant.opacity(0.5))
                        .children(rows),
                )
            })
            .into_any_element()
    }
}

impl RepoView {
    /// Section with the open pull requests (merge requests on GitLab):
    /// nothing for other hosters, a hint without an account.
    fn render_pr_section(&self, rows: &mut Vec<AnyElement>, matches: &dyn Fn(&str) -> bool, cx: &mut Context<Self>) {
        use super::pr_view::PrListState;
        let t = theme();
        let Some(remote) = self.prs.remote.as_ref() else { return };
        if matches!(self.prs.state, PrListState::Hidden) {
            return;
        }
        let open = self.open.prs;
        let header = self.section_header("sec-prs", remote.noun(), self.prs.count(), open, cx, |v| v.open.prs = !v.open.prs);
        let can_reload = !matches!(self.prs.state, PrListState::NoAccount | PrListState::Loading);
        rows.push(
            div()
                .mt(px(4.))
                .px(px(4.))
                .flex()
                .items_center()
                .child(header)
                .when(open && can_reload, |s| {
                    s.child(
                        super::components::icon_button("prs-reload", Icon::Refresh, px(22.), cx.listener(|this, _, _, cx| this.refresh_prs(true, cx)))
                            .tooltip(super::overlay::tooltip(format!("Reload {}", remote.noun().to_lowercase()))),
                    )
                })
                .into_any_element(),
        );
        if !open {
            return;
        }
        let note = |id: &'static str, text: String, color: gpui::Hsla| {
            Self::item(id, 26.)
                .h_auto()
                .min_h(px(24.))
                .py(px(3.))
                .cursor_default()
                .text_size(theme::text_sm())
                .text_color(color)
                .child(div().flex_1().min_w_0().child(text))
        };
        match &self.prs.state {
            PrListState::Hidden => {}
            PrListState::NoAccount => rows.push(
                note("prs-note", format!("Connect a {} account for {} (profile picture, top right).", remote.provider.label(), remote.host), t.outline)
                    .into_any_element(),
            ),
            PrListState::Loading => rows.push(note("prs-note", "Loading …".into(), t.outline).into_any_element()),
            PrListState::Failed(e) => {
                let full = e.clone();
                rows.push(
                    note("prs-note", super::overlay::error_summary(e), t.error)
                        .cursor_pointer()
                        .tooltip(super::overlay::tooltip("Show details"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.error_detail = Some(full.clone());
                            cx.notify();
                        }))
                        .into_any_element(),
                )
            }
            PrListState::Ready(list) if list.is_empty() => {
                rows.push(note("prs-note", format!("No open {}", remote.noun().to_lowercase()), t.outline).into_any_element())
            }
            PrListState::Ready(list) => {
                let shown = self.open_pr_number(cx);
                for (ix, pr) in list.iter().enumerate() {
                    let number = remote.number_label(pr.number);
                    if !(matches(&pr.title) || matches(&pr.author) || matches(&pr.source) || matches(&number)) {
                        continue;
                    }
                    let selected = shown == Some(pr.number);
                    let fg = if pr.draft { t.outline } else { t.on_surface_variant };
                    let summary = pr.clone();
                    rows.push(
                        Self::item(("pr", ix), 26.)
                            .h(px(38.))
                            .items_start()
                            .pt(px(4.))
                            .when(selected, |s| s.bg(t.selected))
                            .on_click(cx.listener(move |this, _, _, cx| this.open_pr(summary.clone(), cx)))
                            .tooltip(super::overlay::tooltip(format!("{number} {}\n{} wants to merge {} into {}", pr.title, pr.author, pr.source, pr.target)))
                            .child(div().pt(px(1.)).child(icon(Icon::PullRequest, px(13.), if pr.draft { t.outline } else { t.added })))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(5.))
                                            .child(div().flex_1().min_w_0().truncate().text_color(if selected { t.on_surface } else { fg }).child(pr.title.clone()))
                                            .child(div().flex_none().text_size(theme::text_xs()).text_color(t.outline).child(number.clone())),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(5.))
                                            .text_size(theme::text_xs())
                                            .text_color(t.outline)
                                            .child(div().flex_none().max_w(px(90.)).truncate().child(pr.author.clone()))
                                            .child("·")
                                            .child(div().flex_1().min_w_0().truncate().font_family(t.font_mono.clone()).child(pr.source.clone()))
                                            .when(pr.draft, |s| s.child(div().flex_none().child("draft"))),
                                    ),
                            )
                            .into_any_element(),
                    );
                }
            }
        }
    }
}

/// "On main: fix" → "fix", "WIP on main: 1a2b3c4 Subject" → "WIP: Subject"
pub fn stash_label(message: &str) -> String {
    if let Some(rest) = message.strip_prefix("WIP on ") {
        let subject = rest.split_once(": ").map(|(_, s)| s).unwrap_or(rest);
        let subject = subject.split_once(' ').map(|(_, s)| s).unwrap_or(subject);
        return format!("WIP: {subject}");
    }
    if let Some(rest) = message.strip_prefix("On ") {
        if let Some((_, msg)) = rest.split_once(": ") {
            return msg.to_string();
        }
    }
    message.to_string()
}

/// Extra indent per branch group level.
const BRANCH_INDENT: f32 = 14.;

enum TreeEntry {
    Folder { key: String, name: String, depth: usize, count: usize, open: bool, has_head: bool },
    Leaf { ix: usize, name: String, depth: usize },
}

#[derive(Default)]
struct TreeNode {
    /// children in order of first appearance
    items: Vec<TreeItem>,
}

enum TreeItem {
    Leaf(usize, String),
    Folder(String, TreeNode),
}

impl TreeNode {
    fn insert(&mut self, ix: usize, path: &[&str]) {
        match path {
            [] => {}
            [leaf] => self.items.push(TreeItem::Leaf(ix, leaf.to_string())),
            [dir, rest @ ..] => {
                let pos = self.items.iter().position(|i| matches!(i, TreeItem::Folder(n, _) if n == dir));
                let pos = pos.unwrap_or_else(|| {
                    self.items.push(TreeItem::Folder(dir.to_string(), TreeNode::default()));
                    self.items.len() - 1
                });
                if let TreeItem::Folder(_, node) = &mut self.items[pos] {
                    node.insert(ix, rest);
                }
            }
        }
    }

    fn count(&self) -> usize {
        self.items.iter().map(|i| match i {
            TreeItem::Leaf(..) => 1,
            TreeItem::Folder(_, n) => n.count(),
        }).sum()
    }

    fn contains(&self, ix: usize) -> bool {
        self.items.iter().any(|i| match i {
            TreeItem::Leaf(j, _) => *j == ix,
            TreeItem::Folder(_, n) => n.contains(ix),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn flatten(&self, path: &str, depth: usize, head: Option<usize>, collapsed: &HashSet<String>, force_open: bool, out: &mut Vec<TreeEntry>) {
        for item in &self.items {
            match item {
                TreeItem::Leaf(ix, name) => out.push(TreeEntry::Leaf { ix: *ix, name: name.clone(), depth }),
                TreeItem::Folder(name, node) => {
                    let key = format!("{path}{name}/");
                    let open = force_open || !collapsed.contains(&key);
                    let has_head = head.is_some_and(|h| node.contains(h));
                    out.push(TreeEntry::Folder { key: key.clone(), name: name.clone(), depth, count: node.count(), open, has_head });
                    if open {
                        node.flatten(&key, depth + 1, head, collapsed, force_open, out);
                    }
                }
            }
        }
    }
}

/// Group branch names at their "/" into collapsible folders ("feature/a",
/// "feature/b" → feature ▸ a, b). `key_prefix` keeps the collapsed state of
/// local and each remote's groups apart; `force_open` ignores it (filtering).
fn branch_tree<'a>(
    names: impl Iterator<Item = (usize, &'a str)>,
    key_prefix: &str,
    head: Option<usize>,
    collapsed: &HashSet<String>,
    force_open: bool,
) -> Vec<TreeEntry> {
    let mut root = TreeNode::default();
    for (ix, name) in names {
        let parts: Vec<&str> = name.split('/').filter(|p| !p.is_empty()).collect();
        if parts.is_empty() {
            root.insert(ix, &[name]);
        } else {
            root.insert(ix, &parts);
        }
    }
    let mut out = Vec::new();
    root.flatten(key_prefix, 0, head, collapsed, force_open, &mut out);
    out
}
