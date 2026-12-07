//! Centre column: commit list with lane graph; row 0 is the working copy.

use gpui::{
    AnyElement, Bounds, Corner, MouseButton, Context, FontWeight, Hsla, PathBuilder, Pixels, Window, canvas, div,
    point, prelude::*, px, uniform_list,
};
use std::ops::Range;
use std::sync::Arc;

use super::components::{icon, segment, segmented};
use super::repo_view::{RepoView, Selection};
use crate::assets::Icon;
use crate::git::{self, GraphRow, RepoData, SegKind};
use crate::theme::{self, theme};

const REFS_W: f32 = 160.;
const MAX_GRAPH_W: f32 = 360.;

fn lane_x(i: u16) -> f32 {
    14. + i as f32 * theme::LANE_W_GRAPH
}


fn paint_row(bounds: Bounds<Pixels>, row: &GraphRow, wip: bool, window: &mut Window) {
    let t = theme();
    let o = bounds.origin;
    let h = theme::ROW_H;
    let mid = h / 2.;
    let p = |x: f32, y: f32| point(o.x + px(x), o.y + px(y));
    for s in &row.segments {
        let (a, b) = (lane_x(s.from), lane_x(s.to));
        let mut pb = PathBuilder::stroke(px(2.));
        if s.dashed {
            pb = pb.dash_array(&[px(3.), px(3.)]);
        }
        match s.kind {
            SegKind::Through => {
                pb.move_to(p(a, 0.));
                pb.line_to(p(a, h));
            }
            SegKind::Top => {
                pb.move_to(p(a, 0.));
                if a == b {
                    pb.line_to(p(a, mid));
                } else {
                    pb.curve_to(p(b, mid), p(a, mid));
                }
            }
            SegKind::Bottom => {
                pb.move_to(p(a, mid));
                if a == b {
                    pb.line_to(p(a, h));
                } else {
                    pb.curve_to(p(b, h), p(b, mid));
                }
            }
        }
        if let Ok(path) = pb.build() {
            window.paint_path(path, t.lane(s.color as usize));
        }
    }
    if wip {
        // dashed ring for the working copy
        let c = (lane_x(row.col), mid);
        let r = 7.;
        let mut pb = PathBuilder::stroke(px(2.)).dash_array(&[px(3.), px(2.5)]);
        let n = 28;
        for i in 0..=n {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            let pt = p(c.0 + r * a.cos(), c.1 + r * a.sin());
            if i == 0 {
                pb.move_to(pt);
            } else {
                pb.line_to(pt);
            }
        }
        if let Ok(path) = pb.build() {
            window.paint_path(path, t.lane(row.color as usize));
        }
    }
}

impl RepoView {
    fn graph_width(data: &RepoData) -> f32 {
        (28. + (data.max_lanes.saturating_sub(1)) as f32 * theme::LANE_W_GRAPH).clamp(64., MAX_GRAPH_W)
    }

    fn render_rows(&mut self, range: Range<usize>, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme();
        let Some(data) = self.data.clone() else { return vec![] };
        let gw = Self::graph_width(&data);
        let searching = !self.search.read(cx).text().trim().is_empty();
        let mut out = Vec::with_capacity(range.len());

        for ix in range {
            let Some(grow) = data.graph.get(ix).cloned() else { continue };
            let offset = data.has_wip as usize;
            let is_wip = data.has_wip && ix == 0;
            let commit = if is_wip { None } else { data.commits.get(ix - offset) };
            let selected = match (self.selection, commit) {
                (Selection::Wip, None) => true,
                (Selection::Commit(o), Some(c)) => o == c.oid,
                _ => false,
            };
            let color = t.lane(grow.color as usize);
            let dim = searching && commit.is_none_or(|c| !self.search_set.contains(&c.oid));

            // refs column
            let mut refs_cell = div()
                .w(px(REFS_W))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .pl(px(10.))
                .pr(px(6.))
                .overflow_hidden();
            if let Some(labels) = commit.and_then(|c| data.refs.get(&c.oid)) {
                if let Some(l) = labels.first() {
                    let mut pill = div().id(("pill", ix)).rounded(px(9.)).border_1().border_color(gpui::transparent_black()).child(ref_pill(l, color));
                    if l.local {
                        pill = super::branch_dnd::draggable(pill, l.name.clone(), false);
                        pill = self.droppable(pill, l.name.clone(), cx);
                    } else if let Some(remote) = l.remote_ref.clone() {
                        pill = super::branch_dnd::draggable(pill, remote, true);
                    }
                    let menu = if l.tag {
                        Some(super::context_menu::MenuTarget::Tag(l.name.clone()))
                    } else if l.local {
                        Some(super::context_menu::MenuTarget::LocalBranch(l.name.clone()))
                    } else if let Some((remote, branch)) = l.remote_ref.as_deref().and_then(|r| r.split_once('/')) {
                        Some(super::context_menu::MenuTarget::RemoteBranch { remote: remote.into(), branch: branch.into() })
                    } else {
                        None
                    };
                    if let Some(menu) = menu {
                        pill = pill.on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_menu(menu.clone(), ev.position, Corner::TopLeft, cx);
                        }));
                    }
                    refs_cell = refs_cell.child(pill);
                }
                if labels.len() > 1 {
                    refs_cell = refs_cell.child(
                        div()
                            .h(px(18.))
                            .px(px(5.))
                            .rounded(px(9.))
                            .bg(t.surface_high)
                            .text_color(t.on_surface_variant)
                            .text_size(theme::text_xs())
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .child(format!("+{}", labels.len() - 1)),
                    );
                }
            }

            // graph column
            let node_x = lane_x(grow.col);
            let paint_row_data = grow.clone();
            let mut graph_cell = div()
                .relative()
                .w(px(gw))
                .h(px(theme::ROW_H))
                .flex_none()
                .overflow_hidden()
                .child(
                    canvas(|_, _, _| (), move |b, _, window, _| paint_row(b, &paint_row_data, is_wip, window))
                        .absolute()
                        .size_full(),
                );
            if let Some(c) = commit {
                if grow.is_merge {
                    graph_cell = graph_cell.child(
                        div()
                            .absolute()
                            .top(px(8.))
                            .left(px(node_x - 5.))
                            .size(px(10.))
                            .rounded(px(5.))
                            .bg(t.surface)
                            .border(px(2.5))
                            .border_color(color),
                    );
                } else {
                    let node = div()
                        .absolute()
                        .top(px(3.))
                        .left(px(node_x - 10.))
                        .size(px(20.))
                        .rounded(px(10.))
                        .bg(color)
                        .border_2()
                        .border_color(t.surface);
                    graph_cell = graph_cell.child(match crate::avatars::get(&c.email, cx) {
                        // ring in the lane colour around the picture
                        Some(img) => node.border(px(0.5)).border_color(color).overflow_hidden().child(gpui::img(img).size_full().rounded(px(10.))),
                        None => node
                            .text_color(t.surface)
                            .text_size(px(8.5))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(c.initials.clone()),
                    });
                }
            }

            // message column
            let msg: AnyElement = if is_wip {
                let s = &self.status;
                let m = s.count(&['M', 'R', 'C']);
                let a = s.count(&['A', '?']);
                let d = s.count(&['D']);
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().italic().text_color(t.on_surface_variant).child("// WIP"))
                    .when_some(s.in_progress.as_ref(), |el, op| {
                        let c = if s.unstaged.iter().any(|f| f.kind == 'C') { t.conflicted } else { t.modified };
                        el.child(
                            div()
                                .h(px(16.))
                                .px(px(6.))
                                .rounded(px(8.))
                                .bg(c.opacity(0.16))
                                .text_color(c)
                                .text_size(theme::text_xs())
                                .font_weight(FontWeight::BOLD)
                                .flex()
                                .items_center()
                                .child(format!("{} in progress", op.kind.label())),
                        )
                    })
                    // only the kinds of change that exist
                    .when(m > 0, |el| el.child(stat(Icon::Edit, m, t.modified)))
                    .when(a > 0, |el| el.child(stat(Icon::Add, a, t.added)))
                    .when(d > 0, |el| el.child(stat(Icon::Remove, d, t.deleted)))
                    .into_any_element()
            } else {
                let c = commit.unwrap();
                div()
                    .truncate()
                    .text_color(if grow.is_merge { t.on_surface_variant } else { t.on_surface })
                    .child(c.summary.clone())
                    .into_any_element()
            };

            let sel = match commit {
                Some(c) => Selection::Commit(c.oid),
                None => Selection::Wip,
            };
            out.push(
                div()
                    .id(("row", ix))
                    .h(px(theme::ROW_H))
                    .w_full()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .when(selected, |s| s.bg(t.selected))
                    .when(!selected, |s| s.hover(|s| s.bg(t.hover.opacity(0.7))))
                    .when(dim, |s| s.opacity(0.35))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.list_focus);
                        this.select(sel, cx)
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                        if let Selection::Commit(oid) = sel {
                            window.focus(&this.list_focus);
                            this.select(sel, cx);
                            this.open_menu(super::context_menu::MenuTarget::Commit(oid), ev.position, Corner::TopLeft, cx);
                        }
                    }))
                    .child(refs_cell)
                    .child(graph_cell)
                    .child(div().flex_1().min_w_0().pl(px(8.)).pr(px(12.)).overflow_hidden().child(msg))
                    .into_any_element(),
            );
        }
        out
    }

    pub(super) fn render_graph(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let data: Option<Arc<RepoData>> = self.data.clone();
        let rows = data.as_ref().map(|d| d.graph.len()).unwrap_or(0);
        let count = data.as_ref().map(|d| d.commits.len()).unwrap_or(0);
        let gw = data.as_ref().map(|d| Self::graph_width(d)).unwrap_or(64.);
        let show_all = self.show_all;
        let last_fetch = data
            .as_ref()
            .and_then(|d| d.last_fetch)
            .map(|ts| {
                let mins = (chrono::Utc::now().timestamp() - ts).max(0) / 60;
                match mins {
                    0 => "Fetched just now".to_string(),
                    m if m < 60 => format!("Last fetched {m} min ago"),
                    m if m < 60 * 24 => format!("Last fetched {} h ago", m / 60),
                    m => format!("Last fetched {} days ago", m / 60 / 24),
                }
            })
            .unwrap_or_else(|| "Never fetched".into());

        let header_cell = |w: Option<f32>, label: &'static str| {
            let d = div().child(label);
            match w {
                Some(w) => d.w(px(w)).flex_none(),
                None => d.flex_1(),
            }
        };

        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .bg(t.surface)
            .key_context("RepoList")
            .track_focus(&self.list_focus)
            .child(
                div()
                    .h(px(36.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(10.))
                    .border_b_1()
                    .border_color(t.outline_variant.opacity(0.5))
                    .child(segmented(
                        24.,
                        vec![
                            segment("all-branches", Some("All branches"), None, show_all, true, false, cx.listener(|this, _, _, cx| {
                                if !this.show_all {
                                    this.show_all = true;
                                    this.reload(cx);
                                }
                            }))
                            .px(px(12.))
                            .into_any_element(),
                            segment("current-branch", Some("Current branch"), None, !show_all, false, true, cx.listener(|this, _, _, cx| {
                                if this.show_all {
                                    this.show_all = false;
                                    this.reload(cx);
                                }
                            }))
                            .px(px(12.))
                            .into_any_element(),
                        ],
                    ))
                    .child(div().text_size(theme::text_sm()).text_color(t.outline).child(format!("{count} commits")))
                    .child(div().flex_1())
                    .child(div().text_size(theme::text_sm()).text_color(t.outline).child(last_fetch)),
            )
            .child(
                div()
                    .h(px(24.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .text_size(theme::text_xs())
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.outline)
                    .border_b_1()
                    .border_color(t.outline_variant.opacity(0.5))
                    .child(header_cell(Some(REFS_W), "BRANCH / TAG").pl(px(12.)))
                    .child(header_cell(Some(gw), "GRAPH").pl(px(8.)))
                    .child(header_cell(None, "COMMIT MESSAGE").pl(px(8.))),
            )
            .child(
                uniform_list("commits", rows, cx.processor(|this, range, window, cx| this.render_rows(range, window, cx)))
                    .track_scroll(self.scroll.clone())
                    .flex_1(),
            )
    }
}

fn stat(ic: Icon, n: usize, color: Hsla) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(3.))
        .text_size(theme::text_sm())
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(icon(ic, px(11.), color))
        .child(n.to_string())
}

fn ref_pill(l: &git::RefLabel, color: Hsla) -> impl IntoElement {
    div()
        .max_w(px(122.))
        .h(px(18.))
        .px(px(7.))
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(px(9.))
        .bg(color.opacity(0.16))
        .border_1()
        .border_color(color.opacity(0.45))
        .text_color(color)
        .text_size(theme::text_sm())
        .font_weight(FontWeight::SEMIBOLD)
        .when(l.head, |s| s.child(icon(Icon::Check, px(11.), color)))
        .child(div().min_w_0().truncate().child(l.name.clone()))
        .when(l.local, |s| s.child(icon(Icon::Computer, px(11.), color)))
        .when(l.remote, |s| s.child(icon(Icon::Cloud, px(11.), color)))
        .when(l.tag, |s| s.child(icon(Icon::Tag, px(11.), color)))
}
