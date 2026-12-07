//! Left sidebar: branches (local / remote) on top; worktrees, tags, submodules
//! and stashes docked at the bottom.

use gpui::{AnyElement, Context, FontWeight, ElementId, div, prelude::*, px};

use super::components::{icon, segment, segmented};
use super::context_menu::MenuTarget;
use super::repo_view::RepoView;
use crate::assets::Icon;
use crate::git::{self, Host};
use crate::theme::{self, theme};

impl RepoView {
    fn section_header(
        &self,
        id: &'static str,
        title: &'static str,
        count: usize,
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
            .child(div().min_w_0().truncate().text_size(px(10.5)).text_color(t.outline).child(count.to_string()))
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

    pub(super) fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let filter = self.filter.read(cx).text().to_lowercase();
        let matches = |s: &str| filter.is_empty() || s.to_lowercase().contains(&filter);
        let Some(data) = self.data.clone() else {
            return div().w(theme::SIDEBAR_W).flex_none().bg(t.surface_low).into_any_element();
        };

        let mut rows: Vec<AnyElement> = Vec::new();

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
                                this.open_menu(MenuTarget::Worktree(p2.clone()), ev.position, gpui::Corner::TopLeft, cx);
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
                for (ix, b) in data.locals.iter().enumerate().filter(|(_, b)| matches(&b.name)) {
                    let name = b.name.clone();
                    let menu_name = b.name.clone();
                    let fg = if b.is_head { t.primary } else { t.on_surface_variant };
                    let drag_row = super::branch_dnd::draggable(Self::item(("local", ix), 26.), b.name.clone(), false);
                    let row = self.droppable(drag_row, b.name.clone(), cx);
                    rows.push(
                        row
                            .when(b.is_head, |s| s.bg(t.selected.opacity(0.6)))
                            .text_color(fg)
                            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                                if ev.click_count() == 2 {
                                    let n = name.clone();
                                    this.run_op("Checkout", move |p| git::ops::checkout(p, &n), cx);
                                }
                            }))
                            .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                this.open_menu(MenuTarget::LocalBranch(menu_name.clone()), ev.position, gpui::Corner::TopLeft, cx);
                            }))
                            .child(icon(if b.is_head { Icon::Check } else { Icon::Branch }, px(13.), fg))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .when(b.is_head, |s| s.font_weight(FontWeight::BOLD))
                                    .child(b.name.clone()),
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
                                this.open_menu(MenuTarget::Remote(remote_name.clone()), ev.position, gpui::Corner::TopLeft, cx);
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
                    for (bi, b) in r.branches.iter().enumerate().filter(|(_, b)| matches(b)) {
                        let (remote, branch) = (r.name.clone(), b.clone());
                        let (menu_remote, menu_branch) = (r.name.clone(), b.clone());
                        let full = format!("{}/{}", r.name, b);
                        rows.push(
                            super::branch_dnd::draggable(Self::item(ElementId::NamedInteger(format!("remote-{ri}").into(), bi as u64), 46.), full, true)
                                .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                                    if ev.click_count() == 2 {
                                        let (r, b) = (remote.clone(), branch.clone());
                                        this.run_op("Checkout", move |p| git::ops::checkout_remote(p, &r, &b), cx);
                                    }
                                }))
                                .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    let target = MenuTarget::RemoteBranch { remote: menu_remote.clone(), branch: menu_branch.clone() };
                                    this.open_menu(target, ev.position, gpui::Corner::TopLeft, cx);
                                }))
                                .child(icon(Icon::Cloud, px(12.), t.on_surface_variant))
                                .child(div().flex_1().min_w_0().truncate().child(b.clone()))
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
        rows = worktree_rows;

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
                            this.open_menu(MenuTarget::Tag(name.clone()), ev.position, gpui::Corner::TopLeft, cx);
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
                            this.open_menu(MenuTarget::Submodule(p2.clone()), ev.position, gpui::Corner::TopLeft, cx);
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
                            this.open_menu(MenuTarget::Stash { index, oid }, ev.position, gpui::Corner::TopLeft, cx);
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
            .w(theme::SIDEBAR_W)
            .flex_none()
            .flex()
            .flex_col()
            .bg(t.surface_low)
            .overflow_hidden()
            .border_r_1()
            .border_color(t.outline_variant.opacity(0.5))
            .child(
                div().flex_none().p(px(8.)).pb(px(4.)).child(
                    div()
                        .w(theme::SIDEBAR_W - px(17.))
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
            .child(div().id("sidebar-scroll").flex_1().min_h_0().overflow_y_scroll().pb(px(8.)).children(branch_rows))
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
