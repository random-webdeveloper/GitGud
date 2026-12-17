//! Interactive rebase: reorder, squash / fixup, reword or drop the commits
//! from a chosen commit up to HEAD, then run `git rebase -i` with that list.

use gpui::{AnyElement, Context, Entity, FontWeight, Window, anchored, deferred, div, prelude::*, px};

use super::components::{ButtonKind, button, icon, icon_button};
use super::repo_view::RepoView;
use super::text_input::TextInput;
use crate::assets::Icon;
use crate::git::{self, RebaseCommit, ops::RebaseAction};
use crate::theme::{self, theme};

pub struct RebaseItem {
    pub commit: RebaseCommit,
    pub action: RebaseAction,
    /// message editor, used when the action is Reword
    pub message: Entity<TextInput>,
}

pub struct RebaseDialog {
    pub branch: String,
    /// parent of the oldest commit; `None` rebases from the root
    pub base: Option<String>,
    /// newest first, like the graph
    pub items: Vec<RebaseItem>,
}

impl RebaseDialog {
    /// Why the list can't be started, if it can't.
    fn problem(&self, dirty: bool) -> Option<&'static str> {
        if dirty {
            return Some("Commit or stash your changes first.");
        }
        let kept: Vec<_> = self.items.iter().rev().filter(|i| i.action != RebaseAction::Drop).collect();
        if kept.is_empty() {
            return Some("At least one commit has to stay.");
        }
        if matches!(kept[0].action, RebaseAction::Squash | RebaseAction::Fixup) {
            return Some("The oldest commit can't be squashed – there is nothing before it to meld into.");
        }
        None
    }
}

impl RepoView {
    /// "Interactive rebase from here …" on a commit.
    pub(super) fn open_rebase_dialog(&mut self, from: git2::Oid, cx: &mut Context<Self>) {
        let branch = self.data.as_ref().and_then(|d| d.head_branch.clone()).unwrap_or_else(|| "HEAD".into());
        match git::rebase_commits(&self.path, from) {
            Ok((base, commits)) => {
                let items = commits
                    .into_iter()
                    .rev()
                    .map(|commit| {
                        let msg = commit.message.clone();
                        let message = cx.new(|cx| {
                            let mut i = TextInput::new(cx, "Commit message").multiline(2);
                            i.set_text(msg, cx);
                            i
                        });
                        RebaseItem { commit, action: RebaseAction::Pick, message }
                    })
                    .collect();
                self.context_menu = None;
                self.rebase = Some(RebaseDialog { branch, base, items });
            }
            Err(e) => self.toast = Some((true, e.to_string())),
        }
        cx.notify();
    }

    fn start_rebase(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.rebase.take() else { return };
        let todo: Vec<(RebaseAction, String, Option<String>)> = d
            .items
            .iter()
            .rev()
            .map(|i| {
                let msg = (i.action == RebaseAction::Reword).then(|| i.message.read(cx).text().to_string());
                (i.action, i.commit.oid.to_string(), msg)
            })
            .collect();
        let base = d.base.clone();
        self.run_op("Interactive rebase", move |p| git::ops::interactive_rebase(p, base.as_deref(), &todo), cx);
    }

    fn move_rebase_item(&mut self, ix: usize, up: bool, cx: &mut Context<Self>) {
        if let Some(d) = self.rebase.as_mut() {
            let to = if up { ix.checked_sub(1) } else { Some(ix + 1).filter(|j| *j < d.items.len()) };
            if let Some(j) = to {
                d.items.swap(ix, j);
            }
        }
        cx.notify();
    }

    pub(super) fn render_rebase(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = theme();
        let dirty = !self.status.staged.is_empty() || self.status.unstaged.iter().any(|f| f.kind != '?');
        let d = self.rebase.as_ref()?;
        let size = window.viewport_size();
        let problem = d.problem(dirty);
        let n = d.items.len();
        let merges = d.items.iter().any(|i| i.commit.is_merge);
        let base_label = d.base.as_deref().map(|b| b[..7].to_string()).unwrap_or_else(|| "the root".into());

        let rows: Vec<AnyElement> = d
            .items
            .iter()
            .enumerate()
            .map(|(ix, item)| {
                let action = item.action;
                let dropped = action == RebaseAction::Drop;
                let melded = matches!(action, RebaseAction::Squash | RebaseAction::Fixup);
                let chips: Vec<AnyElement> = RebaseAction::ALL
                    .iter()
                    .map(|a| {
                        let a = *a;
                        let active = a == action;
                        let color = match a {
                            RebaseAction::Drop => t.error,
                            RebaseAction::Squash | RebaseAction::Fixup => t.modified,
                            RebaseAction::Reword => t.renamed,
                            RebaseAction::Pick => t.added,
                        };
                        div()
                            .id(("rb-act", ix * 8 + a as usize))
                            .h(px(20.))
                            .px(px(7.))
                            .flex()
                            .items_center()
                            .rounded(px(10.))
                            .text_size(theme::text_xs() + px(0.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .when(active, |s| s.bg(color.opacity(0.22)).text_color(color))
                            .when(!active, |s| s.text_color(t.outline).hover(|s| s.bg(t.hover)))
                            .tooltip(super::overlay::tooltip(a.hint()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(d) = this.rebase.as_mut() {
                                    d.items[ix].action = a;
                                    if a == RebaseAction::Reword {
                                        window.focus(&d.items[ix].message.read(cx).focus_handle(cx), cx);
                                    }
                                }
                                cx.notify();
                            }))
                            .child(a.label())
                            .into_any_element()
                    })
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .py(px(6.))
                    .px(px(8.))
                    .rounded(theme::RADIUS)
                    // melded into the (older) commit below: accent on the left
                    .border_l_2()
                    .border_color(if melded { t.modified } else { gpui::transparent_black() })
                    .bg(t.surface_container)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(icon_button(("rb-up", ix), Icon::ChevronUp, px(14.), cx.listener(move |this, _, _, cx| this.move_rebase_item(ix, true, cx))))
                                    .child(icon_button(("rb-down", ix), Icon::ChevronDown, px(14.), cx.listener(move |this, _, _, cx| this.move_rebase_item(ix, false, cx)))),
                            )
                            .child(div().flex().gap(px(1.)).children(chips))
                            .child(
                                div()
                                    .font_family(t.font_mono.clone())
                                    .text_size(theme::text_sm())
                                    .text_color(t.primary)
                                    .child(item.commit.short.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .when(dropped, |s| s.line_through().text_color(t.outline))
                                    .child(item.commit.summary.clone()),
                            )
                            .when(item.commit.is_merge, |s| {
                                s.child(div().text_size(theme::text_xs()).text_color(t.modified).child("merge"))
                            }),
                    )
                    .when(action == RebaseAction::Reword, |s| {
                        s.child(
                            div()
                                .ml(px(26.))
                                .px(px(10.))
                                .py(px(7.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(t.primary)
                                .line_height(px(17.))
                                .bg(t.surface_low)
                                .child(item.message.clone()),
                        )
                    })
                    .into_any_element()
            })
            .collect();

        Some(
            deferred(anchored().position(gpui::point(px(0.), px(0.))).child(
                div()
                    .id("rebase-scrim")
                    .w(size.width)
                    .h(size.height)
                    .bg(gpui::hsla(0., 0., 0., 0.5))
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .id("rebase-card")
                            .w(px(640.))
                            .max_h(size.height * 0.85)
                            .p(px(24.))
                            .rounded(px(28.))
                            .bg(t.surface_high)
                            .shadow_lg()
                            .flex()
                            .flex_col()
                            .gap(px(14.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(div().text_size(px(18.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).child(format!("Interactive rebase of {}", d.branch)))
                                    .child(div().text_color(t.on_surface_variant).child(format!(
                                        "{n} {} on top of {base_label}, newest first. Use the arrows to reorder.",
                                        if n == 1 { "commit" } else { "commits" }
                                    ))),
                            )
                            .child(div().id("rebase-list").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(4.)).children(rows))
                            .when(merges, |s| {
                                s.child(
                                    div()
                                        .flex()
                                        .gap(px(6.))
                                        .text_size(theme::text_sm())
                                        .text_color(t.modified)
                                        .child(icon(Icon::Warning, px(14.), t.modified))
                                        .child("Merge commits in this range are flattened."),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(div().flex_1().text_size(theme::text_sm()).text_color(t.error).children(problem))
                                    .child(button("rebase-cancel", "Cancel").kind(ButtonKind::Outlined).height(34.).on_click(cx.listener(|this, _, _, cx| {
                                        this.rebase = None;
                                        cx.notify();
                                    })))
                                    .child(
                                        button("rebase-start", "Start rebase")
                                            .kind(ButtonKind::Filled)
                                            .height(34.)
                                            .disabled(problem.is_some() || self.busy.is_some())
                                            .on_click(cx.listener(|this, _, _, cx| this.start_rebase(cx))),
                                    ),
                            ),
                    ),
            ))
            .with_priority(3)
            .into_any_element(),
        )
    }
}

use gpui::Focusable as _;
