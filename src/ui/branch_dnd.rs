//! Drag a branch onto another one (sidebar, or its commit row in the graph) to
//! get a merge offer. Any branch can be dragged; only local branches accept
//! a drop, since you can't merge into a remote-tracking branch.

use gpui::{
    Context, Corner, FontWeight, Half, Pixels, Point, Render, Stateful, Div, Window, div,
    prelude::*, px,
};

use super::components::icon;
use super::context_menu::MenuTarget;
use super::repo_view::RepoView;
use crate::assets::Icon;
use crate::theme::{self, theme};

#[derive(Clone)]
pub struct DraggedBranch {
    /// name as git understands it: "feature/x" or "origin/feature/x"
    pub name: String,
    pub remote: bool,
    position: Point<Pixels>,
}

impl Render for DraggedBranch {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let h = px(24.);
        div()
            .pl(self.position.x - px(12.))
            .pt(self.position.y - h.half())
            .child(
                div()
                    .h(h)
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(theme::RADIUS_FULL)
                    .bg(t.primary_container)
                    .text_color(t.on_primary_container)
                    .font_family(t.font_sans.clone())
                    .text_size(theme::text_sm())
                    .font_weight(FontWeight::SEMIBOLD)
                    .shadow_lg()
                    .child(icon(if self.remote { Icon::Cloud } else { Icon::Branch }, px(12.), t.on_primary_container))
                    .child(self.name.clone()),
            )
    }
}

/// Make `el` a drag source for branch `name`.
pub fn draggable(el: Stateful<Div>, name: String, remote: bool) -> Stateful<Div> {
    el.cursor_grab().on_drag(DraggedBranch { name, remote, position: Point::default() }, |b, position, _, cx| {
        let mut b = b.clone();
        b.position = position;
        cx.new(|_| b)
    })
}

impl RepoView {
    /// Make `el` a drop target for local branch `target`.
    pub(super) fn droppable(&self, el: Stateful<Div>, target: String, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = theme();
        let check = target.clone();
        el.drag_over::<DraggedBranch>(move |style, dragged, _, _| {
            if dragged.name == check {
                style
            } else {
                style.bg(t.primary.opacity(0.18)).border_color(t.primary)
            }
        })
        .on_drop(cx.listener(move |this, dragged: &DraggedBranch, window, cx| {
            if dragged.name == target {
                return;
            }
            let at = window.mouse_position();
            this.open_menu(
                MenuTarget::BranchDrop { source: dragged.name.clone(), target: target.clone() },
                at,
                Corner::TopLeft,
                cx,
            );
        }))
    }
}
