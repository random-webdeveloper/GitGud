//! Right panel: working copy (stage / unstage / commit), commit details, or
//! an empty state when nothing is selected.

use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px};

use super::components::{
    ButtonKind, avatar, button, count_badge, icon, icon_button, path_label, status_chip,
};
use super::repo_view::{RepoView, Selection};
use crate::assets::Icon;
use crate::git::{self, FileEntry, diff::FileSource};
use crate::theme::{self, theme};

/// Narrowest the detail panel can be dragged to.
const MIN_PANEL_W: f32 = 280.;

/// The detail panel's left edge being dragged.
pub(super) struct DraggedPanel;

impl gpui::Render for DraggedPanel {
    fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl RepoView {
    /// Body drag: put the panel's left edge at `x` (relative to the body,
    /// which is `total` wide).
    pub(super) fn resize_panel(&mut self, x: f32, total: f32, cx: &mut Context<Self>) {
        let max = (total - self.cols.sidebar - super::sidebar::MIN_CENTRE_W).max(MIN_PANEL_W);
        let w = (total - x).clamp(MIN_PANEL_W, max).round();
        if w != self.cols.panel {
            self.cols.panel = w;
            self.cols_dirty = true;
            cx.notify();
        }
    }

    pub(super) fn render_panel(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let content = match self.selection {
            // working copy from the sidebar without changes: nothing to commit
            Selection::Wip if !self.wip_dirty() && !self.amend => self.render_nothing("Nothing to commit.").into_any_element(),
            Selection::Wip => self.render_wip(cx).into_any_element(),
            Selection::Commit(_) => self.render_commit(cx).into_any_element(),
            Selection::None => self.render_nothing("Select a commit to see its details.").into_any_element(),
        };
        div()
            .relative()
            .w(px(self.cols.panel))
            .flex_none()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(theme::pane(t.surface_low))
            .border_l_1()
            .border_color(t.outline_variant.opacity(0.5))
            .child(content)
            // grip on the left edge; double-click for the default width
            .child(
                div()
                    .id("panel-grip")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .w(px(5.))
                    .cursor_col_resize()
                    .hover(|s| s.bg(t.primary.opacity(0.5)))
                    .on_drag(DraggedPanel, |_, _, _, cx| cx.new(|_| DraggedPanel))
                    .on_click(cx.listener(|this, ev: &gpui::ClickEvent, _, cx| {
                        if ev.click_count() == 2 {
                            this.cols.panel = f32::from(theme::DETAIL_W);
                            this.cols.save();
                            cx.notify();
                        }
                    })),
            )
    }

    fn render_nothing(&self, hint: &'static str) -> impl IntoElement {
        let t = theme();
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .px(px(24.))
            .child(icon(Icon::Check, px(22.), t.added))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Working copy is clean"))
            .child(div().text_size(theme::text_sm()).text_color(t.outline).child(hint))
    }

    fn active_file(&self, source: FileSource) -> Option<&str> {
        self.file_view.as_ref().filter(|f| f.source == source).map(|f| f.path.as_str())
    }

    fn file_rows(&self, files: &[FileEntry], staged: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme();
        let source = if staged { FileSource::Staged } else { FileSource::Unstaged };
        let active = self.active_file(source).map(str::to_string);
        files
            .iter()
            .enumerate()
            .map(|(ix, f)| {
                let path = f.path.clone();
                let open_path = f.path.clone();
                let menu_path = f.path.clone();
                let is_active = active.as_deref() == Some(f.path.as_str());
                let conflicted = f.kind == 'C';
                let group: SharedString = format!("file-{}-{ix}", if staged { "s" } else { "u" }).into();
                div()
                    .id(gpui::ElementId::Name(group.clone()))
                    .group(group.clone())
                    .h(px(24.))
                    .pl(px(14.))
                    .pr(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .when(is_active, |s| s.bg(t.selected))
                    .when(!is_active, |s| s.hover(|s| s.bg(t.hover)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.list_focus, cx);
                        this.open_file(open_path.clone(), source, cx)
                    }))
                    .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        let target = super::context_menu::MenuTarget::WorkFile { path: menu_path.clone(), staged };
                        this.open_menu(target, ev.position, gpui::Anchor::TopLeft, cx);
                    }))
                    .child(status_chip(f.kind))
                    .child(path_label(&f.path))
                    .child(
                        div().opacity(0.).group_hover(group, |s| s.opacity(1.)).child(
                            button(("file-act", ix + if staged { 100_000 } else { 0 }), if staged { "Unstage" } else if conflicted { "Mark resolved" } else { "Stage" })
                                .kind(ButtonKind::Outlined)
                                .height(20.)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let p = vec![path.clone()];
                                    if staged {
                                        this.run_op("Unstage", move |d| git::ops::unstage(d, &p), cx);
                                    } else {
                                        this.run_op("Stage", move |d| git::ops::stage(d, &p), cx);
                                    }
                                })),
                        ),
                    )
                    .into_any_element()
            })
            .collect()
    }

    /// One half of the working-copy file area: header + its own scroll list.
    fn file_section(
        &self,
        id: &'static str,
        title: &'static str,
        files: &[FileEntry],
        staged: bool,
        action: AnyElement,
        empty_hint: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = theme();
        let (badge_bg, badge_fg) = if staged {
            (t.primary_container, t.on_primary_container)
        } else {
            (t.surface_highest, t.on_surface_variant)
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when(staged, |s| s.border_t_1().border_color(t.outline_variant.opacity(0.5)))
            .child(
                div()
                    .h(px(34.))
                    .flex_none()
                    .pl(px(12.))
                    .pr(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().text_size(theme::text_sm() + px(0.5)).font_weight(FontWeight::BOLD).child(title))
                    .child(count_badge(files.len(), badge_bg, badge_fg))
                    .child(div().flex_1())
                    .child(action),
            )
            .child(
                div()
                    .id(id)
                    .track_scroll(&self.wip_scroll[staged as usize])
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(self.file_rows(files, staged, cx))
                    .when(files.is_empty(), |s| {
                        s.child(div().px(px(14.)).py(px(6.)).text_size(theme::text_sm() + px(0.5)).text_color(t.outline).child(empty_hint))
                    }),
            )
    }

    fn render_wip(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let branch = self.data.as_ref().and_then(|d| d.head_branch.clone()).unwrap_or_else(|| "HEAD".into());
        let unstaged = self.status.unstaged.clone();
        let staged = self.status.staged.clone();
        let total = self.status.total();
        let summary_len = self.summary.read(cx).text().chars().count();
        let can_commit = summary_len > 0 && (!staged.is_empty() || self.amend) && self.busy.is_none();
        let commit_label = if self.amend {
            "Amend last commit".to_string()
        } else if staged.is_empty() {
            "Nothing staged".to_string()
        } else {
            format!("Commit {} {}", staged.len(), if staged.len() == 1 { "file" } else { "files" })
        };

        let field_label = |label: &'static str, focused: bool| {
            div()
                .absolute()
                .left(px(9.))
                .top(px(-7.))
                .px(px(4.))
                .bg(t.surface_container)
                .text_size(theme::text_xs())
                .line_height(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if focused { t.primary } else { t.on_surface_variant })
                .child(label)
        };

        let stage_all = button("stage-all", "Stage all")
            .icon(Icon::Add)
            .disabled(unstaged.is_empty())
            .on_click(cx.listener(|this, _, _, cx| this.run_op("Stage all", git::ops::stage_all, cx)))
            .into_any_element();
        let unstage_all = button("unstage-all", "Unstage all")
            .kind(ButtonKind::Outlined)
            .icon(Icon::Remove)
            .disabled(staged.is_empty())
            .on_click(cx.listener(|this, _, _, cx| this.run_op("Unstage all", git::ops::unstage_all, cx)))
            .into_any_element();

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .border_b_1()
                    .border_color(t.outline_variant.opacity(0.5))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_size(theme::text_lg()).font_weight(FontWeight::BOLD).child("Working copy"))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(4.))
                                    .text_size(theme::text_sm())
                                    .text_color(t.outline)
                                    .child(format!("{total} {} on", if total == 1 { "change" } else { "changes" }))
                                    .child(div().text_color(t.primary).font_weight(FontWeight::SEMIBOLD).child(branch)),
                            ),
                    )
                    .child(
                        icon_button("discard-all", Icon::Trash, px(28.), cx.listener(move |this, _, _, cx| {
                            this.confirm(
                                "Discard all changes?",
                                format!(
                                    "All {total} uncommitted {} (staged and unstaged) are lost and new files are deleted. This cannot be undone.",
                                    if total == 1 { "change" } else { "changes" }
                                ),
                                "Discard all",
                                |this, cx| this.run_op("Discard all", git::ops::discard_all, cx),
                                cx,
                            )
                        }))
                        .tooltip(super::overlay::tooltip("Discard all changes")),
                    ),
            )
            .children(self.render_op_banner(cx))
            // Both lists always share the space 50/50, each scrolls on its own
            .child(self.file_section("unstaged-list", "Unstaged", &unstaged, false, stage_all, "No unstaged changes.", cx))
            .child(self.file_section("staged-list", "Staged", &staged, true, unstage_all, "Nothing staged yet.", cx))
            .child(
                div()
                    .flex_none()
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .bg(t.surface_container)
                    .border_t_1()
                    .border_color(t.outline_variant.opacity(0.5))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().flex_1().text_size(theme::text_sm() + px(0.5)).font_weight(FontWeight::BOLD).child("Commit"))
                            .child(
                                div()
                                    .id("amend")
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .cursor_pointer()
                                    .text_size(theme::text_sm())
                                    .text_color(t.on_surface_variant)
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_amend(cx)))
                                    .child("Amend")
                                    .child(switch(self.amend)),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .child(
                                div()
                                    .h(px(34.))
                                    .pl(px(11.))
                                    .pr(px(48.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.))
                                    .border_2()
                                    .border_color(t.primary)
                                    .child(self.summary.clone()),
                            )
                            .child(field_label("Summary", true))
                            .child(
                                div()
                                    .absolute()
                                    .right(px(10.))
                                    .top(px(9.))
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if summary_len > 72 { t.error } else { t.outline })
                                    .child(format!("{summary_len}/72")),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .child(
                                div()
                                    .id("body-field")
                                    .min_h(px(84.))
                                    .max_h(px(220.))
                                    .overflow_y_scroll()
                                    .px(px(11.))
                                    .py(px(9.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(t.outline)
                                    .line_height(px(17.))
                                    .child(self.body.clone()),
                            )
                            .child(field_label("Description", false)),
                    )
                    .child(
                        button("commit", commit_label)
                            .kind(ButtonKind::Filled)
                            .icon(Icon::Check)
                            .height(36.)
                            .full_width()
                            .disabled(!can_commit)
                            .on_click(cx.listener(|this, _, _, cx| this.commit(cx))),
                    ),
            )
    }

    /// "Merge in progress" etc. with Continue / Skip / Abort.
    fn render_op_banner(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = theme();
        let op = self.status.in_progress.clone()?;
        let kind = op.kind;
        let conflicts = self.status.unstaged.iter().filter(|f| f.kind == 'C').count();
        let busy = self.busy.is_some();
        let color = if conflicts > 0 { t.conflicted } else { t.modified };
        let title = match op.step {
            Some((n, total)) => format!("{} in progress · {n}/{total}", kind.label()),
            None => format!("{} in progress", kind.label()),
        };
        let mut what = match kind {
            git::OpKind::Merge => op.incoming.clone().map(|i| format!("Merging {i}")),
            git::OpKind::Rebase => match (&op.branch, &op.onto) {
                (Some(b), Some(o)) => Some(format!("{b} onto {o}")),
                (None, Some(o)) => Some(format!("onto {o}")),
                _ => None,
            },
            _ => op.incoming.clone(),
        };
        if kind == git::OpKind::Rebase {
            if let Some(i) = &op.incoming {
                what = Some(match what {
                    Some(w) => format!("{w} · stopped at {i}"),
                    None => format!("Stopped at {i}"),
                });
            }
        }
        let state = if conflicts > 0 {
            format!("{conflicts} conflicted {} – resolve, then continue", if conflicts == 1 { "file" } else { "files" })
        } else {
            "All conflicts resolved – continue when ready".to_string()
        };
        let labels: (&'static str, &'static str, &'static str) = match kind {
            git::OpKind::Merge => ("Continue merge", "Abort merge", ""),
            git::OpKind::CherryPick => ("Continue cherry-pick", "Abort cherry-pick", "Skip cherry-pick"),
            git::OpKind::Revert => ("Continue revert", "Abort revert", "Skip revert"),
            git::OpKind::Rebase => ("Continue rebase", "Abort rebase", "Skip commit"),
        };
        let can_skip = kind != git::OpKind::Merge;
        Some(
            div()
                .flex_none()
                .m(px(8.))
                .mb(px(0.))
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .rounded(theme::RADIUS)
                .bg(color.opacity(0.10))
                .border_1()
                .border_color(color.opacity(0.45))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(icon(Icon::Warning, px(16.), color))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(div().font_weight(FontWeight::BOLD).text_color(color).child(title))
                                .when_some(what, |s, w| s.child(div().text_size(theme::text_sm()).text_color(t.on_surface_variant).truncate().child(w)))
                                .child(div().text_size(theme::text_sm()).text_color(t.outline).child(state)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(
                            button("op-abort", "Abort")
                                .kind(ButtonKind::Outlined)
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.confirm(
                                        format!("Abort the {}?", kind.label().to_lowercase()),
                                        "The repository goes back to the state before it started. Conflict resolutions made so far are lost.",
                                        "Abort",
                                        move |this, cx| this.run_op(labels.1, move |p| git::ops::op_abort(p, kind), cx),
                                        cx,
                                    )
                                })),
                        )
                        .when(can_skip, |s| {
                            s.child(
                                button("op-skip", "Skip")
                                    .kind(ButtonKind::Outlined)
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.confirm(
                                            "Skip this commit?",
                                            "The commit that stopped is left out and its changes, including your resolutions, are discarded.",
                                            "Skip",
                                            move |this, cx| this.run_op(labels.2, move |p| git::ops::op_skip(p, kind), cx),
                                            cx,
                                        )
                                    })),
                            )
                        })
                        .child(
                            button("op-continue", "Continue")
                                .kind(ButtonKind::Filled)
                                .icon(Icon::Check)
                                .disabled(busy || conflicts > 0)
                                .on_click(cx.listener(move |this, _, _, cx| this.run_op(labels.0, move |p| git::ops::op_continue(p, kind), cx))),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_commit(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let Some(d) = self.detail.clone() else {
            return div().flex_1().flex().items_center().justify_center().text_color(t.outline).child("Loading commit …").into_any_element();
        };
        let color = self
            .data
            .as_ref()
            .and_then(|data| {
                let ix = data.commits.iter().position(|c| c.oid == d.oid)?;
                data.graph.get(ix + data.has_wip as usize).map(|g| t.lane(g.color as usize))
            })
            .unwrap_or(t.lane(0));
        let refs = self.data.as_ref().and_then(|data| data.refs.get(&d.oid).cloned()).unwrap_or_default();
        let adds: usize = d.files.iter().map(|f| f.additions).sum();
        let dels: usize = d.files.iter().map(|f| f.deletions).sum();
        let sha = d.sha.clone();
        let short = d.sha[..7].to_string();
        let oid = d.oid;
        let active = self.active_file(FileSource::Commit(oid)).map(str::to_string);
        let stash = self.data.as_ref().and_then(|data| data.stashes.iter().find(|s| s.oid == oid).map(|s| s.index));
        let parents: Vec<String> = if stash.is_some() { d.parents.iter().take(1).cloned().collect() } else { d.parents.clone() };

        let files: Vec<AnyElement> = d
            .files
            .iter()
            .enumerate()
            .map(|(ix, f)| {
                let path = f.path.clone();
                let is_active = active.as_deref() == Some(f.path.as_str());
                div()
                    .id(("cfile", ix))
                    .h(px(24.))
                    .pl(px(14.))
                    .pr(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .when(is_active, |s| s.bg(t.selected))
                    .when(!is_active, |s| s.hover(|s| s.bg(t.hover)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.list_focus, cx);
                        this.open_file(path.clone(), FileSource::Commit(oid), cx)
                    }))
                    .child(status_chip(f.kind))
                    .child(path_label(&f.path))
                    .child(div().text_size(theme::text_xs() + px(0.5)).font_weight(FontWeight::BOLD).text_color(t.added).child(format!("+{}", f.additions)))
                    .child(
                        div()
                            .min_w(px(28.))
                            .flex()
                            .justify_end()
                            .text_size(theme::text_xs() + px(0.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(t.deleted)
                            .child(format!("−{}", f.deletions)),
                    )
                    .into_any_element()
            })
            .collect();

        let n_files = d.files.len();

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pl(px(12.))
                    .pr(px(8.))
                    .border_b_1()
                    .border_color(t.outline_variant.opacity(0.5))
                    .child(div().text_size(theme::text_lg()).font_weight(FontWeight::BOLD).child(match stash {
                        Some(i) => format!("Stash {{{i}}}"),
                        None => "Commit".to_string(),
                    }))
                    .child(
                        div()
                            .id("copy-sha")
                            .h(px(22.))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .rounded(px(11.))
                            .bg(t.surface_high)
                            .font_family(t.font_mono.clone())
                            .text_size(theme::text_sm())
                            .cursor_pointer()
                            .hover(|s| s.bg(t.surface_highest))
                            .on_click(move |_, _, cx| super::desktop::copy_text(cx, sha.clone()))
                            .child(short)
                            .child(icon(Icon::Clone, px(12.), t.outline)),
                    )
                    .when(!parents.is_empty(), |s| {
                        s.child(
                            div()
                                .flex()
                                .gap(px(4.))
                                .text_size(theme::text_sm())
                                .text_color(t.outline)
                                .child(if stash.is_some() { "Base" } else if parents.len() > 1 { "Parents" } else { "Parent" })
                                .child(div().font_family(t.font_mono.clone()).text_color(t.primary).child(parents.join(" · "))),
                        )
                    })
                    .child(div().flex_1())
                    .child(icon_button("commit-more", Icon::MoreVert, px(28.), cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                        let target = match stash {
                            Some(index) => super::context_menu::MenuTarget::Stash { index, oid },
                            None => super::context_menu::MenuTarget::Commit(oid),
                        };
                        this.open_menu(target, ev.position(), gpui::Anchor::TopRight, cx);
                    })))
                    .child(icon_button("close-detail", Icon::Close, px(28.), cx.listener(|this, _, _, cx| {
                        this.close_file(cx);
                        let next = if this.show_wip() { Selection::Wip } else { Selection::None };
                        this.select(next, cx)
                    }))),
            )
            .child(
                div()
                    .id("commit-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .pt(px(14.))
                            .px(px(12.))
                            .pb(px(12.))
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .border_b_1()
                            .border_color(t.outline_variant.opacity(0.5))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(avatar(&d.initials, color, px(32.), crate::avatars::get(&d.email, cx)))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(d.author.clone()))
                                            .child(div().text_size(theme::text_sm()).text_color(t.outline).truncate().child(d.email.clone())),
                                    )
                                    .child(div().text_size(theme::text_sm()).text_color(t.outline).child(git::format_time(d.time))),
                            )
                            .when_some(d.signature.clone(), |s, (status, signer)| {
                                let (color, text) = match status {
                                    'G' => (t.added, "Good signature"),
                                    'U' => (t.added, "Good signature (unknown validity)"),
                                    'X' => (t.modified, "Good signature, expired"),
                                    'Y' => (t.modified, "Good signature, expired key"),
                                    'R' => (t.error, "Signed with a revoked key"),
                                    'B' => (t.error, "Bad signature"),
                                    _ => (t.modified, "Signed – can't verify (key missing)"),
                                };
                                s.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .text_size(theme::text_sm())
                                        .child(
                                            div()
                                                .h(px(20.))
                                                .px(px(8.))
                                                .flex()
                                                .items_center()
                                                .gap(px(5.))
                                                .rounded(px(10.))
                                                .bg(color.opacity(0.16))
                                                .text_color(color)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(icon(Icon::Shield, px(12.), color))
                                                .child(text),
                                        )
                                        .when(!signer.is_empty(), |s| s.child(div().min_w_0().truncate().text_color(t.outline).child(signer))),
                                )
                            })
                            .child(div().text_size(px(13.5)).line_height(px(19.)).font_weight(FontWeight::SEMIBOLD).child(d.summary.clone()))
                            .when(!d.body.is_empty(), |s| s.child(div().line_height(px(18.)).text_color(t.on_surface_variant).child(d.body.clone())))
                            .when(!refs.is_empty(), |s| {
                                s.child(div().flex().flex_wrap().gap(px(6.)).children(refs.iter().map(|r| {
                                    let label = if r.tag { format!("Tag {}", r.name) } else { r.name.clone() };
                                    div()
                                        .h(px(20.))
                                        .px(px(8.))
                                        .flex()
                                        .items_center()
                                        .rounded(px(10.))
                                        .bg(color.opacity(0.16))
                                        .border_1()
                                        .border_color(color.opacity(0.45))
                                        .text_color(color)
                                        .text_size(theme::text_sm())
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(label)
                                })))
                            })

                    )
                    .child(
                        div()
                            .h(px(34.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(theme::text_sm() + px(0.5))
                                    .font_weight(FontWeight::BOLD)
                                    .child(format!("{n_files} {}", if n_files == 1 { "file" } else { "files" })),
                            )
                            .child(div().text_size(theme::text_sm()).font_weight(FontWeight::BOLD).text_color(t.added).child(format!("+{adds}")))
                            .child(div().text_size(theme::text_sm()).font_weight(FontWeight::BOLD).text_color(t.deleted).child(format!("−{dels}"))),
                    )
                    .children(files),
            )
            .into_any_element()
    }
}

fn switch(on: bool) -> impl IntoElement {
    let t = theme();
    div()
        .w(px(28.))
        .h(px(16.))
        .rounded(px(8.))
        .relative()
        .when(on, |s| s.bg(t.primary))
        .when(!on, |s| s.border_2().border_color(t.outline))
        .child(
            div()
                .absolute()
                .top(px(if on { 3. } else { 2. }))
                .left(px(if on { 15. } else { 2. }))
                .size(px(if on { 10. } else { 8. }))
                .rounded(px(5.))
                .bg(if on { t.on_primary } else { t.outline }),
        )
}
