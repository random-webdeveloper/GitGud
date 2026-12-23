//! File mode: the centre shows one file's diff (or the whole file) and the
//! sidebar shows that file's history.

use gpui::{
    AnyElement, Context, FontWeight, Hsla, ListAlignment, ListState, Pixels, UniformListScrollHandle, Window, canvas,
    div, list, prelude::*, px, uniform_list,
};
use std::cell::Cell;
use std::ops::Range;
use std::sync::Arc;

use super::components::{ButtonKind, button, icon, icon_button, path_label, segment, segmented};
use super::repo_view::{RepoView, Selection};
use crate::assets::Icon;
use crate::git::{
    self,
    diff::{ConflictBlock, FileData, FileSource, HistoryEntry, LineKind},
    ops::BlockChoice,
};
use crate::highlight::Spans;
use crate::theme::{self, theme};

const HISTORY_ROW_H: f32 = 40.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Diff,
    File,
    Blame,
}

/// One row of the side-by-side diff: a hunk header, or an old / new pair
/// (indices into `FileData::diff`).
#[derive(Clone, Copy)]
pub enum SplitRow {
    Hunk(usize),
    Pair(Option<usize>, Option<usize>),
}

fn split_rows(d: &FileData) -> Vec<SplitRow> {
    let mut out = Vec::new();
    let (mut dels, mut adds): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    let flush = |out: &mut Vec<SplitRow>, dels: &mut Vec<usize>, adds: &mut Vec<usize>| {
        for i in 0..dels.len().max(adds.len()) {
            out.push(SplitRow::Pair(dels.get(i).copied(), adds.get(i).copied()));
        }
        dels.clear();
        adds.clear();
    };
    for (ix, l) in d.diff.iter().enumerate() {
        match l.kind {
            LineKind::Del => dels.push(ix),
            LineKind::Add => adds.push(ix),
            LineKind::Context => {
                flush(&mut out, &mut dels, &mut adds);
                out.push(SplitRow::Pair(Some(ix), Some(ix)));
            }
            LineKind::Hunk => {
                flush(&mut out, &mut dels, &mut adds);
                out.push(SplitRow::Hunk(ix));
            }
        }
    }
    flush(&mut out, &mut dels, &mut adds);
    out
}

/// Scroll state of a list of code rows. Long lines wrap, so rows differ in
/// height; the measured heights are dropped when the rows change.
pub struct CodeList {
    state: ListState,
    shown: Cell<Option<(u64, usize, usize, Pixels)>>,
}

impl CodeList {
    pub fn new() -> Self {
        Self { state: ListState::new(0, ListAlignment::Top, px(1000.)), shown: Cell::new(None) }
    }

    pub fn scroll_to_top(&self) {
        self.state.scroll_to(Default::default());
    }

    /// The list element for `rows` rows. `rev` and `view` identify the
    /// content: when they change, rows are measured again and the first
    /// visible row stays.
    pub fn render(
        &self,
        id: &'static str,
        (rev, view): (u64, usize),
        rows: usize,
        render_row: impl FnMut(usize, &mut Window, &mut gpui::App) -> AnyElement + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let line_h = px(theme::code_line_h());
        let shown = Some((rev, view, rows, theme::text_code()));
        if self.shown.replace(shown) != shown {
            let top = self.state.logical_scroll_top();
            self.state.reset_with_uniform_height(rows, line_h);
            self.state.scroll_to(top);
        }
        div()
            .id(id)
            .flex_1()
            .min_h_0()
            .font_family(theme().font_mono.clone())
            .text_size(theme::text_code())
            .line_height(line_h)
            .child(list(self.state.clone(), render_row).size_full())
    }
}

pub struct FileView {
    pub path: String,
    pub source: FileSource,
    pub mode: ViewMode,
    pub data: Option<FileData>,
    pub history: Vec<HistoryEntry>,
    pub history_loaded: bool,
    pub lines: CodeList,
    /// counts loads of `data`
    pub rev: u64,
    pub history_scroll: UniformListScrollHandle,
    /// decoded once per load, so GPUI's image cache keeps working
    pub images: Option<Images>,
    /// conflict marker blocks in the working-copy file (conflict mode)
    pub conflicts: Vec<ConflictBlock>,
    /// per content line: which part of a conflict it belongs to
    pub roles: Vec<LineRole>,
    /// diff lines picked for line-wise stage / unstage / discard
    pub selected: std::collections::BTreeSet<usize>,
    pub anchor: Option<usize>,
    /// syntax colours of `content` / `old_content`
    pub hl_new: Option<Vec<Spans>>,
    pub hl_old: Option<Vec<Spans>>,
    pub split: Vec<SplitRow>,
    /// loaded when Blame mode is opened
    pub blame: Option<Vec<git::diff::BlameLine>>,
    pub blame_task: Option<gpui::Task<()>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PartialOp {
    Stage,
    Unstage,
    Discard,
}

/// Small pill-shaped action inside a diff row (hunk / conflict headers).
fn row_pill(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    color: Hsla,
    enabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let t = theme();
    div()
        .id(id)
        .h(px(15.))
        .px(px(7.))
        .flex()
        .items_center()
        .rounded(px(8.))
        .bg(color.opacity(0.22))
        .text_color(color)
        .font_family(t.font_sans.clone())
        .text_size(theme::text_xs())
        .font_weight(FontWeight::SEMIBOLD)
        .when(!enabled, |s| s.opacity(0.5))
        .when(enabled, |s| s.cursor_pointer().hover(|s| s.bg(color.opacity(0.36))).on_click(on_click))
        .child(label)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LineRole {
    Normal,
    /// `<<<<<<<` line of block n (rendered with the block's buttons)
    Start(usize),
    Ours,
    BaseMarker,
    Base,
    Mid,
    Theirs,
    End,
}

fn line_roles(len: usize, blocks: &[ConflictBlock]) -> Vec<LineRole> {
    let mut roles = vec![LineRole::Normal; len];
    for (n, b) in blocks.iter().enumerate() {
        roles[b.start] = LineRole::Start(n);
        let ours_end = b.base.unwrap_or(b.mid);
        for r in &mut roles[b.start + 1..ours_end] {
            *r = LineRole::Ours;
        }
        if let Some(base) = b.base {
            roles[base] = LineRole::BaseMarker;
            for r in &mut roles[base + 1..b.mid] {
                *r = LineRole::Base;
            }
        }
        roles[b.mid] = LineRole::Mid;
        for r in &mut roles[b.mid + 1..b.end] {
            *r = LineRole::Theirs;
        }
        roles[b.end] = LineRole::End;
    }
    roles
}

pub struct ImageSide {
    pub image: Arc<gpui::Image>,
    pub bytes: usize,
    pub dims: Option<(usize, usize)>,
}

pub struct Images {
    pub svg: bool,
    pub old: Option<ImageSide>,
    pub new: Option<ImageSide>,
}

fn image_format(ext: &str) -> Option<gpui::ImageFormat> {
    use gpui::ImageFormat::*;
    Some(match ext {
        "png" => Png,
        "jpg" | "jpeg" => Jpeg,
        "gif" => Gif,
        "webp" => Webp,
        "bmp" => Bmp,
        "tif" | "tiff" => Tiff,
        "svg" => Svg,
        _ => return None,
    })
}

fn to_images(preview: &git::diff::ImagePreview) -> Option<Images> {
    let format = image_format(&preview.ext)?;
    let side = |bytes: &Option<Vec<u8>>| {
        bytes.as_ref().map(|b| ImageSide {
            dims: imagesize::blob_size(b).ok().map(|s| (s.width, s.height)),
            bytes: b.len(),
            image: Arc::new(gpui::Image::from_bytes(format, b.clone())),
        })
    };
    Some(Images { svg: preview.ext == "svg", old: side(&preview.old), new: side(&preview.new) })
}

fn human_size(n: usize) -> String {
    match n {
        n if n < 1024 => format!("{n} B"),
        n if n < 1024 * 1024 => format!("{:.1} KB", n as f64 / 1024.),
        n => format!("{:.1} MB", n as f64 / 1024. / 1024.),
    }
}

/// Checkerboard so transparent pixels are visible.
fn checkerboard() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, _, window, _| {
            let t = theme();
            let (a, b) = (t.surface_high, t.surface_container);
            let sq = px(10.);
            window.paint_quad(gpui::fill(bounds, a));
            let cols = (bounds.size.width / sq).ceil() as i32;
            let rows = (bounds.size.height / sq).ceil() as i32;
            for r in 0..rows {
                for c in 0..cols {
                    if (r + c) % 2 == 0 {
                        continue;
                    }
                    let origin = gpui::point(bounds.origin.x + sq * c as f32, bounds.origin.y + sq * r as f32);
                    let size = gpui::size(sq.min(bounds.right() - origin.x), sq.min(bounds.bottom() - origin.y));
                    window.paint_quad(gpui::fill(gpui::Bounds::new(origin, size), b));
                }
            }
        },
    )
    .absolute()
    .size_full()
}

fn image_pane(label: &'static str, color: gpui::Hsla, side: &ImageSide) -> impl IntoElement {
    let t = theme();
    let meta = match side.dims {
        Some((w, h)) => format!("{w} × {h} · {}", human_size(side.bytes)),
        None => human_size(side.bytes),
    };
    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .h(px(20.))
                        .px(px(8.))
                        .rounded(px(10.))
                        .bg(color.opacity(0.16))
                        .text_color(color)
                        .text_size(theme::text_sm())
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .child(label),
                )
                .child(div().text_size(theme::text_sm()).text_color(t.outline).child(meta)),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .relative()
                .rounded(theme::RADIUS)
                .overflow_hidden()
                .border_1()
                .border_color(t.outline_variant.opacity(0.6))
                .child(checkerboard())
                .child(
                    div()
                        .absolute()
                        .size_full()
                        .p(px(16.))
                        .child(gpui::img(side.image.clone()).size_full().object_fit(gpui::ObjectFit::ScaleDown)),
                ),
        )
}

impl RepoView {
    pub(super) fn open_file(&mut self, path: String, source: FileSource, cx: &mut Context<Self>) {
        let same_file = self.file_view.as_ref().is_some_and(|f| f.path == path);
        if same_file {
            let fv = self.file_view.as_mut().unwrap();
            fv.source = source;
            fv.data = None;
            fv.images = None;
            fv.blame = None;
        } else {
            self.file_view = Some(FileView {
                path: path.clone(),
                source,
                mode: ViewMode::Diff,
                data: None,
                history: Vec::new(),
                history_loaded: false,
                lines: CodeList::new(),
                rev: 0,
                history_scroll: UniformListScrollHandle::new(),
                images: None,
                conflicts: Vec::new(),
                roles: Vec::new(),
                selected: Default::default(),
                anchor: None,
                hl_new: None,
                hl_old: None,
                split: Vec::new(),
                blame: None,
                blame_task: None,
            });
        }
        self.pull_menu = false;
        self.pr_view = None;
        self.load_file_view(!same_file, cx);
        cx.notify();
    }

    pub(super) fn close_file(&mut self, cx: &mut Context<Self>) {
        self.file_view = None;
        self.pr_view = None;
        self._file_task = None;
        cx.notify();
    }

    fn load_file_view(&mut self, with_history: bool, cx: &mut Context<Self>) {
        let Some(fv) = self.file_view.as_ref() else { return };
        let (repo, file, source) = (self.path.clone(), fv.path.clone(), fv.source);
        let ignore_ws = self.ignore_ws;
        let dark = theme().dark;
        let reload_blame = fv.mode == ViewMode::Blame;
        self._file_task = Some(cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let data = git::diff::load_file(&repo, source, &file, ignore_ws).map(|mut d| {
                        // tabs expanded once, so highlight ranges match what is drawn
                        // (diff lines keep their tabs: patches are built from them)
                        for l in d.content.iter_mut().chain(d.old_content.iter_mut()) {
                            if l.contains('\t') {
                                *l = crate::highlight::expand_tabs(l);
                            }
                        }
                        let hl_new = crate::highlight::highlight(&file, &d.content, dark);
                        let hl_old = crate::highlight::highlight(&file, &d.old_content, dark);
                        (d, hl_new, hl_old)
                    });
                    let history = with_history.then(|| git::diff::file_history(&repo, &file).unwrap_or_default());
                    (data, history)
                })
                .await;
            this.update(cx, |this, cx| {
                let (data, history) = res;
                let data = data.map(|(d, hl_new, hl_old)| {
                    if let Some(fv) = this.file_view.as_mut() {
                        fv.hl_new = hl_new;
                        fv.hl_old = hl_old;
                        fv.split = split_rows(&d);
                    }
                    d
                });
                if let Some(fv) = this.file_view.as_mut() {
                    fv.rev += 1;
                    match data {
                        Ok(d) => {
                            fv.images = d.image.as_ref().and_then(to_images);
                            fv.conflicts = if fv.source == FileSource::Unstaged {
                                git::diff::conflict_blocks(&d.content)
                            } else {
                                Vec::new()
                            };
                            fv.roles = line_roles(d.content.len(), &fv.conflicts);
                            fv.selected.clear();
                            fv.anchor = None;
                            fv.data = Some(d);
                        }
                        Err(e) => {
                            fv.data = Some(FileData::default());
                            this.toast = Some((true, e.to_string()));
                        }
                    }
                    if let Some(h) = history {
                        fv.history = h;
                        fv.history_loaded = true;
                    }
                }
                if reload_blame {
                    this.load_blame(cx);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Reload the open file (e.g. after the theme changed).
    pub(super) fn reload_file_view(&mut self, cx: &mut Context<Self>) {
        if self.file_view.is_some() {
            self.load_file_view(false, cx);
        }
    }

    fn load_blame(&mut self, cx: &mut Context<Self>) {
        let Some(fv) = self.file_view.as_mut() else { return };
        let (repo, file, source) = (self.path.clone(), fv.path.clone(), fv.source);
        fv.blame_task = Some(cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { git::diff::blame(&repo, source, &file) }).await;
            this.update(cx, |this, cx| {
                match res {
                    Ok(b) => {
                        if let Some(fv) = this.file_view.as_mut() {
                            fv.blame = Some(b);
                        }
                    }
                    Err(e) => {
                        if let Some(fv) = this.file_view.as_mut() {
                            fv.blame = Some(Vec::new());
                        }
                        this.toast = Some((true, format!("Blame: {e}")));
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn set_view_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        if let Some(f) = self.file_view.as_mut() {
            f.mode = mode;
            if mode == ViewMode::Blame && f.blame.is_none() && f.blame_task.is_none() {
                self.load_blame(cx);
            }
        }
        cx.notify();
    }

    /// Working-copy source for `path`, if the file currently has changes.
    fn wip_source(&self, path: &str) -> Option<FileSource> {
        if self.status.unstaged.iter().any(|f| f.path == path) {
            Some(FileSource::Unstaged)
        } else if self.status.staged.iter().any(|f| f.path == path) {
            Some(FileSource::Staged)
        } else {
            None
        }
    }

    /// After a reload: keep a working-copy file view in sync with the status.
    pub(super) fn refresh_file_view(&mut self, cx: &mut Context<Self>) {
        let Some(fv) = self.file_view.as_ref() else { return };
        match fv.source {
            FileSource::Commit(_) => {}
            current => {
                let still_there = match current {
                    FileSource::Unstaged => self.status.unstaged.iter().any(|f| f.path == fv.path),
                    _ => self.status.staged.iter().any(|f| f.path == fv.path),
                };
                let next = if still_there { Some(current) } else { self.wip_source(&fv.path.clone()) };
                match next {
                    Some(src) => {
                        self.file_view.as_mut().unwrap().source = src;
                        self.load_file_view(true, cx);
                    }
                    None => self.file_view = None,
                }
            }
        }
    }

    // ---- sidebar: file history ---------------------------------------------

    pub(super) fn render_file_history(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let fv = self.file_view.as_ref().unwrap();
        let wip = self.wip_source(&fv.path);
        let wip_active = matches!(fv.source, FileSource::Unstaged | FileSource::Staged);
        let count = fv.history.len();
        let loaded = fv.history_loaded;
        let (dir, name) = match fv.path.rfind('/') {
            Some(i) => (fv.path[..=i].to_string(), fv.path[i + 1..].to_string()),
            None => (String::new(), fv.path.clone()),
        };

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
                div()
                    .h(px(36.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(6.))
                    .border_b_1()
                    .border_color(t.outline_variant.opacity(0.5))
                    .child(icon_button("history-back", Icon::ArrowBack, px(26.), cx.listener(|this, _, _, cx| this.close_file(cx))))
                    .child(div().text_size(px(10.5)).font_weight(FontWeight::BOLD).text_color(t.on_surface_variant).child("FILE HISTORY"))
                    .child(div().text_size(px(10.5)).text_color(t.outline).child(if loaded { count.to_string() } else { "…".into() })),
            )
            .child(
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .border_b_1()
                    .border_color(t.outline_variant.opacity(0.5))
                    .child(div().font_weight(FontWeight::BOLD).truncate().child(name))
                    .when(!dir.is_empty(), |s| s.child(div().text_size(theme::text_sm()).text_color(t.outline).truncate().child(dir))),
            )
            .when_some(wip, |s, src| {
                s.child(
                    div()
                        .id("history-wip")
                        .h(px(HISTORY_ROW_H))
                        .flex_none()
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .cursor_pointer()
                        .when(wip_active, |s| s.bg(t.selected))
                        .when(!wip_active, |s| s.hover(|s| s.bg(t.hover)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select(Selection::Wip, cx);
                            let p = this.file_view.as_ref().unwrap().path.clone();
                            this.open_file(p, src, cx);
                        }))
                        .child(icon(Icon::Edit, px(14.), t.modified))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(div().italic().child("Working copy"))
                                .child(div().text_size(theme::text_sm()).text_color(t.outline).child("Uncommitted changes")),
                        ),
                )
            })
            .child(
                uniform_list("file-history", count, cx.processor(|this, range: Range<usize>, _w: &mut Window, cx| this.render_history_rows(range, cx)))
                    .track_scroll(&fv.history_scroll)
                    .flex_1(),
            )
    }

    fn render_history_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme();
        let Some(fv) = self.file_view.as_ref() else { return vec![] };
        range
            .filter_map(|ix| fv.history.get(ix).cloned().map(|h| (ix, h)))
            .map(|(ix, h)| {
                let active = fv.source == FileSource::Commit(h.oid);
                let oid = h.oid;
                div()
                    .id(("hist", ix))
                    .w_full()
                    .h(px(HISTORY_ROW_H))
                    .px(px(12.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .cursor_pointer()
                    .when(active, |s| s.bg(t.selected))
                    .when(!active, |s| s.hover(|s| s.bg(t.hover)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select(Selection::Commit(oid), cx);
                        let p = this.file_view.as_ref().unwrap().path.clone();
                        this.open_file(p, FileSource::Commit(oid), cx);
                    }))
                    .child(div().truncate().child(h.summary.clone()))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .text_size(theme::text_sm())
                            .text_color(t.outline)
                            .child(div().flex_1().truncate().child(format!("{} · {}", h.author, git::format_time(h.time))))
                            .child(div().font_family(t.font_mono.clone()).child(h.short.clone())),
                    )
                    .into_any_element()
            })
            .collect()
    }

    // ---- centre: diff / full file -------------------------------------------

    pub(super) fn render_file_view(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let fv = self.file_view.as_ref().unwrap();
        // a conflicted file has no usable diff: always show its content
        let mode = if self.is_conflicted(fv) { ViewMode::File } else { fv.mode };
        let full = mode != ViewMode::Diff;
        let split = mode == ViewMode::Diff && self.side_by_side;
        let source_label = match fv.source {
            FileSource::Unstaged => "Unstaged".to_string(),
            FileSource::Staged => "Staged".to_string(),
            FileSource::Commit(oid) => oid.to_string()[..7].to_string(),
        };
        let (rows, message): (usize, Option<&'static str>) = match &fv.data {
            None => (0, Some("Loading …")),
            Some(d) if d.binary => (0, Some("Binary file – no preview")),
            Some(d) if full && d.content.is_empty() => (0, Some("File is empty")),
            Some(d) if !full && d.diff.is_empty() => (0, Some("No changes in this file")),
            Some(_) if mode == ViewMode::Blame && fv.blame.is_none() => (0, Some("Loading blame …")),
            Some(d) => (if full { d.content.len() } else if split { fv.split.len() } else { d.diff.len() }, None),
        };
        // Images: side-by-side preview (SVG keeps its text diff in Diff mode)
        let image_view: Option<AnyElement> = fv.images.as_ref().filter(|im| full || !im.svg).map(|im| {
            let panes: Vec<AnyElement> = if full {
                im.new.as_ref().or(im.old.as_ref()).map(|s| image_pane("Current", t.primary, s).into_any_element()).into_iter().collect()
            } else {
                match (&im.old, &im.new) {
                    (Some(o), Some(n)) => vec![
                        image_pane("Before", t.deleted, o).into_any_element(),
                        image_pane("After", t.added, n).into_any_element(),
                    ],
                    (None, Some(n)) => vec![image_pane("Added", t.added, n).into_any_element()],
                    (Some(o), None) => vec![image_pane("Deleted", t.deleted, o).into_any_element()],
                    (None, None) => vec![],
                }
            };
            div().flex_1().min_h_0().flex().gap(px(16.)).p(px(16.)).children(panes).into_any_element()
        });
        let is_image = fv.images.is_some();
        let conflicted = self.is_conflicted(fv);
        let conflict_mode = fv.source == FileSource::Unstaged && !fv.conflicts.is_empty();
        let (rows, message) = match (&fv.data, conflict_mode) {
            (Some(d), true) => (d.content.len(), None),
            _ => (rows, message),
        };
        // which set of rows the list shows
        let view = if conflict_mode {
            4
        } else if split {
            3
        } else {
            mode as usize
        };
        let n_blocks = fv.conflicts.len();
        let stats = fv.data.as_ref().filter(|_| !is_image && !conflicted).map(|d| (d.additions, d.deletions));
        let conflict_path = fv.path.clone();
        let busy = self.busy.is_some();
        let n_selected = if full { 0 } else { fv.selected.len() };
        let source = fv.source;
        let lfs_pointer = fv.data.as_ref().and_then(|d| d.content.first()).is_some_and(|l| l.starts_with("version https://git-lfs.github.com/spec/"));

        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .bg(theme::pane(t.surface))
            .key_context("RepoList")
            .track_focus(&self.list_focus)
            .child(
                div()
                    .h(px(36.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .pl(px(12.))
                    .pr(px(6.))
                    .border_b_1()
                    .border_color(t.outline_variant.opacity(0.5))
                    .child(icon(Icon::File, px(14.), t.on_surface_variant))
                    .child(div().flex_1().min_w_0().flex().child(path_label(&fv.path)))
                    .child(
                        div()
                            .h(px(20.))
                            .px(px(8.))
                            .rounded(px(10.))
                            .bg(t.surface_high)
                            .flex()
                            .items_center()
                            .font_family(t.font_mono.clone())
                            .text_size(theme::text_sm())
                            .text_color(t.on_surface_variant)
                            .child(source_label),
                    )
                    .when(lfs_pointer, |s| {
                        s.child(
                            div()
                                .h(px(20.))
                                .px(px(8.))
                                .rounded(px(10.))
                                .bg(t.primary.opacity(0.16))
                                .text_color(t.primary)
                                .flex()
                                .items_center()
                                .text_size(theme::text_sm())
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Git LFS pointer"),
                        )
                    })
                    .when_some(stats, |s, (a, d)| {
                        s.child(div().text_size(theme::text_sm()).font_weight(FontWeight::BOLD).text_color(t.added).child(format!("+{a}")))
                            .child(div().text_size(theme::text_sm()).font_weight(FontWeight::BOLD).text_color(t.deleted).child(format!("−{d}")))
                    })
                    .when(n_selected > 0, |s| {
                        let unstaged = source == FileSource::Unstaged;
                        s.child(
                            div()
                                .text_size(theme::text_sm())
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.primary)
                                .child(format!("{n_selected} {}", if n_selected == 1 { "line" } else { "lines" })),
                        )
                        .child(
                            button("lines-stage", if unstaged { "Stage lines" } else { "Unstage lines" })
                                .kind(ButtonKind::Filled)
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.partial(if unstaged { PartialOp::Stage } else { PartialOp::Unstage }, None, cx)
                                })),
                        )
                        .when(unstaged, |s| {
                            s.child(button("lines-discard", "Discard lines").kind(ButtonKind::Outlined).disabled(busy).on_click(
                                cx.listener(|this, _, _, cx| this.partial(PartialOp::Discard, None, cx)),
                            ))
                        })
                        .child(icon_button("lines-clear", Icon::Close, px(22.), cx.listener(|this, _, _, cx| {
                            if let Some(f) = this.file_view.as_mut() {
                                f.selected.clear();
                                f.anchor = None;
                            }
                            cx.notify();
                        })))
                    })
                    .when(conflicted, |s| {
                        let (p1, p2, p3) = (conflict_path.clone(), conflict_path.clone(), conflict_path.clone());
                        s.child(
                            div()
                                .text_size(theme::text_sm())
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if n_blocks > 0 { t.conflicted } else { t.added })
                                .child(match n_blocks {
                                    0 => "No conflict markers left".to_string(),
                                    1 => "1 conflict".to_string(),
                                    n => format!("{n} conflicts"),
                                }),
                        )
                        .child(button("take-ours", "Take ours").kind(ButtonKind::Outlined).disabled(busy).on_click(
                            cx.listener(move |this, _, _, cx| this.ask_take_side(p1.clone(), true, cx)),
                        ))
                        .child(button("take-theirs", "Take theirs").kind(ButtonKind::Outlined).disabled(busy).on_click(
                            cx.listener(move |this, _, _, cx| this.ask_take_side(p2.clone(), false, cx)),
                        ))
                        .child(
                            button("mark-resolved", "Mark resolved")
                                .kind(if n_blocks == 0 { ButtonKind::Filled } else { ButtonKind::Tonal })
                                .icon(Icon::Check)
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let p = p3.clone();
                                    if this.file_view.as_ref().is_some_and(|f| !f.conflicts.is_empty()) {
                                        let q = p.clone();
                                        this.confirm_safe(
                                            "Mark resolved with conflict markers?",
                                            format!("{q} still contains conflict markers. They are committed as they are."),
                                            "Mark resolved",
                                            move |this, cx| this.run_op("Mark resolved", move |d| git::ops::mark_resolved(d, &q), cx),
                                            cx,
                                        );
                                    } else {
                                        this.run_op("Mark resolved", move |d| git::ops::mark_resolved(d, &p), cx);
                                    }
                                })),
                        )
                    })
                    .when(!conflicted && mode == ViewMode::Diff && !is_image, |s| {
                        let ws = self.ignore_ws;
                        s.child(
                            toggle_chip("toggle-split", Icon::Split, self.side_by_side, cx.listener(|this, _, _, cx| {
                                this.side_by_side = !this.side_by_side;
                                cx.notify();
                            }))
                            .tooltip(super::overlay::tooltip(if self.side_by_side { "Unified diff" } else { "Side-by-side diff" })),
                        )
                        .child(
                            toggle_chip("toggle-ws", Icon::Whitespace, ws, cx.listener(|this, _, _, cx| {
                                this.ignore_ws = !this.ignore_ws;
                                this.load_file_view(false, cx);
                                cx.notify();
                            }))
                            .tooltip(super::overlay::tooltip(if ws {
                                "Show whitespace changes"
                            } else {
                                "Ignore whitespace changes (hunk staging is off meanwhile)"
                            })),
                        )
                    })
                    .when(!conflicted, |s| s.child(segmented(
                        24.,
                        vec![
                            segment("mode-diff", Some("Diff"), None, mode == ViewMode::Diff, true, false, cx.listener(|this, _, _, cx| {
                                this.set_view_mode(ViewMode::Diff, cx)
                            }))
                            .px(px(10.))
                            .into_any_element(),
                            segment("mode-file", Some("File"), None, mode == ViewMode::File, false, false, cx.listener(|this, _, _, cx| {
                                this.set_view_mode(ViewMode::File, cx)
                            }))
                            .px(px(10.))
                            .into_any_element(),
                            segment("mode-blame", Some("Blame"), None, mode == ViewMode::Blame, false, true, cx.listener(|this, _, _, cx| {
                                this.set_view_mode(ViewMode::Blame, cx)
                            }))
                            .px(px(10.))
                            .into_any_element(),
                        ],
                    )))
                    .child(icon_button("close-file", Icon::Close, px(28.), cx.listener(|this, _, _, cx| this.close_file(cx)))),
            )
            .map(|el| match (image_view, message) {
                (Some(view), _) => el.child(view),
                (None, Some(m)) => el.child(div().flex_1().flex().items_center().justify_center().text_color(t.outline).child(m)),
                (None, None) => el.child(
                    fv.lines.render(
                        "file-lines",
                        (fv.rev, view),
                        rows,
                        cx.processor(|this, ix: usize, _w: &mut Window, cx| {
                            this.render_file_lines(ix..ix + 1, cx).pop().unwrap_or_else(|| div().into_any_element())
                        }),
                    ),
                ),
            })
    }

    fn render_file_lines(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme();
        let Some(fv) = self.file_view.as_ref() else { return vec![] };
        let Some(d) = fv.data.as_ref() else { return vec![] };
        if fv.source == FileSource::Unstaged && !fv.conflicts.is_empty() {
            return self.render_conflict_lines(range, cx);
        }
        let mode = if self.is_conflicted(fv) { ViewMode::File } else { fv.mode };
        match mode {
            ViewMode::File => return self.render_full_lines(range),
            ViewMode::Blame => return self.render_blame_lines(range, cx),
            ViewMode::Diff if self.side_by_side => return self.render_split_lines(range, cx),
            ViewMode::Diff => {}
        }
        // hunk / line staging needs the exact diff
        let wip = matches!(fv.source, FileSource::Unstaged | FileSource::Staged) && !d.binary && !self.ignore_ws;
        // line-wise only for modified files; new / deleted files go by hunk
        let line_pick = wip && d.status == 'M';
        let busy = self.busy.is_some();

        let mut out = Vec::with_capacity(range.len());
        for ix in range {
            let Some(l) = d.diff.get(ix) else { continue };
            let (bg, sign, fg) = match l.kind {
                LineKind::Add => (Some(t.diff_add_bg), "+", t.on_surface),
                LineKind::Del => (Some(t.diff_del_bg), "−", t.on_surface),
                LineKind::Context => (None, " ", t.on_surface_variant),
                LineKind::Hunk => (Some(t.diff_hunk_bg), "", t.primary),
            };
            let sign_color = match l.kind {
                LineKind::Add => t.added,
                LineKind::Del => t.deleted,
                _ => t.outline,
            };
            let is_change = matches!(l.kind, LineKind::Add | LineKind::Del);
            let picked = is_change && fv.selected.contains(&ix);
            let mut row = div()
                .id(("dl", ix))
                .w_full()
                .min_h(px(theme::code_line_h()))
                .flex()
                .when_some(bg, |s, bg| s.bg(bg))
                .when(picked, |s| s.bg(t.primary.opacity(0.28)))
                .child(div().w(px(3.)).flex_none().when(picked, |s| s.bg(t.primary)))
                .child(gutter(l.old))
                .child(gutter(l.new))
                .child(div().w(px(16.)).flex_none().text_color(sign_color).child(sign))
                .child(code(&l.text, line_spans(fv, l), fg));
            if is_change && line_pick {
                row = row.cursor_pointer().on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                    this.toggle_line(ix, ev.modifiers().shift, cx);
                }));
            }
            if l.kind == LineKind::Hunk && wip {
                row = row.child(self.hunk_pills(ix, fv.source, busy, cx));
            }
            out.push(row.into_any_element());
        }
        out
    }

    fn hunk_pills(&self, ix: usize, source: FileSource, busy: bool, cx: &mut Context<Self>) -> gpui::Div {
        let t = theme();
        let mut pills = div().flex_none().h(px(theme::code_line_h())).pr(px(8.)).flex().items_center().gap(px(4.));
        if source == FileSource::Unstaged {
            pills = pills
                .child(row_pill(("stage-hunk", ix), "Stage hunk", t.added, !busy, cx.listener(move |this, _, _, cx| {
                    this.partial(PartialOp::Stage, Some(ix), cx)
                })))
                .child(row_pill(("discard-hunk", ix), "Discard hunk", t.deleted, !busy, cx.listener(move |this, _, _, cx| {
                    this.partial(PartialOp::Discard, Some(ix), cx)
                })));
        } else {
            pills = pills.child(row_pill(("unstage-hunk", ix), "Unstage hunk", t.primary, !busy, cx.listener(move |this, _, _, cx| {
                this.partial(PartialOp::Unstage, Some(ix), cx)
            })));
        }
        pills
    }

    /// Whole file, changed lines tinted.
    fn render_full_lines(&mut self, range: Range<usize>) -> Vec<AnyElement> {
        let t = theme();
        let Some(fv) = self.file_view.as_ref() else { return vec![] };
        let Some(d) = fv.data.as_ref() else { return vec![] };
        let mut out = Vec::with_capacity(range.len());
        for ix in range {
            let Some(line) = d.content.get(ix) else { continue };
            let n = ix as u32 + 1;
            let bg = if d.deleted_file {
                Some(t.diff_del_bg)
            } else if d.added.contains(&n) {
                Some(t.diff_add_bg)
            } else {
                None
            };
            let spans = fv.hl_new.as_ref().and_then(|h| h.get(ix));
            out.push(
                div()
                    .id(("fl", ix))
                    .w_full()
                    .min_h(px(theme::code_line_h()))
                    .flex()
                    .when_some(bg, |s, bg| s.bg(bg))
                    .child(gutter(Some(n)))
                    .child(code(line, spans, t.on_surface))
                    .into_any_element(),
            );
        }
        out
    }

    /// Old on the left, new on the right; changed runs paired line by line.
    fn render_split_lines(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme();
        let Some(fv) = self.file_view.as_ref() else { return vec![] };
        let Some(d) = fv.data.as_ref() else { return vec![] };
        let wip = matches!(fv.source, FileSource::Unstaged | FileSource::Staged) && !d.binary && !self.ignore_ws;
        let line_pick = wip && d.status == 'M';
        let busy = self.busy.is_some();
        let mut out = Vec::with_capacity(range.len());
        for rx in range {
            let Some(row) = fv.split.get(rx).copied() else { continue };
            let el = match row {
                SplitRow::Hunk(ix) => {
                    let l = &d.diff[ix];
                    div()
                        .id(("sl", rx))
                        .w_full()
                        .min_h(px(theme::code_line_h()))
                        .flex()
                        .bg(t.diff_hunk_bg)
                        .child(div().w(px(51.)).flex_none())
                        .child(div().flex_1().min_w_0().text_color(t.primary).child(l.text.clone()))
                        .when(wip, |s| s.child(self.hunk_pills(ix, fv.source, busy, cx)))
                }
                SplitRow::Pair(old, new) => {
                    let side = |ix: Option<usize>, new_side: bool, cx: &mut Context<Self>| {
                        let Some(ix) = ix else {
                            return div().flex_1().min_w_0().bg(t.surface_low).into_any_element();
                        };
                        let l = &d.diff[ix];
                        let changed = l.kind != LineKind::Context;
                        let picked = changed && fv.selected.contains(&ix);
                        let (bg, sign, sc) = match (changed, new_side) {
                            (false, _) => (None, " ", t.outline),
                            (true, true) => (Some(t.diff_add_bg), "+", t.added),
                            (true, false) => (Some(t.diff_del_bg), "−", t.deleted),
                        };
                        let fg = if changed { t.on_surface } else { t.on_surface_variant };
                        let mut cell = div()
                            .id(("sc", ix * 2 + new_side as usize))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .when_some(bg, |s, bg| s.bg(bg))
                            .when(picked, |s| s.bg(t.primary.opacity(0.28)))
                            .child(div().w(px(3.)).flex_none().when(picked, |s| s.bg(t.primary)))
                            .child(gutter(if new_side { l.new } else { l.old }))
                            .child(div().w(px(14.)).flex_none().text_color(sc).child(sign))
                            .child(code(&l.text, line_spans(fv, l), fg));
                        if changed && line_pick {
                            cell = cell.cursor_pointer().on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                                this.toggle_line(ix, ev.modifiers().shift, cx);
                            }));
                        }
                        cell.into_any_element()
                    };
                    div()
                        .id(("sl", rx))
                        .w_full()
                        .min_h(px(theme::code_line_h()))
                        .flex()
                        .child(side(old, false, cx))
                        .child(div().w(px(1.)).flex_none().bg(t.outline_variant.opacity(0.6)))
                        .child(side(new, true, cx))
                }
            };
            out.push(el.into_any_element());
        }
        out
    }

    /// Whole file with who / when / which commit per line; click the SHA to
    /// jump to that commit.
    fn render_blame_lines(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme();
        let Some(fv) = self.file_view.as_ref() else { return vec![] };
        let Some(d) = fv.data.as_ref() else { return vec![] };
        let Some(blame) = fv.blame.as_ref() else { return vec![] };
        let mut out = Vec::with_capacity(range.len());
        for ix in range {
            let Some(line) = d.content.get(ix) else { continue };
            let b = blame.get(ix);
            let info: AnyElement = match b.filter(|b| b.first) {
                Some(b) => {
                    let oid = b.oid;
                    div()
                        .id(("blame", ix))
                        .w_full()
                        .flex()
                        .gap(px(6.))
                        .overflow_hidden()
                        .font_family(t.font_sans.clone())
                        .text_size(theme::text_sm())
                        .when_some(oid, |s, oid| {
                            s.cursor_pointer()
                                .hover(|s| s.bg(t.hover))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select(Selection::Commit(oid), cx);
                                    let p = this.file_view.as_ref().map(|f| f.path.clone()).unwrap_or_default();
                                    this.open_file(p, FileSource::Commit(oid), cx);
                                }))
                        })
                        .tooltip(super::overlay::tooltip(b.summary.clone()))
                        .child(div().flex_none().font_family(t.font_mono.clone()).text_color(t.primary).child(if b.short.is_empty() { "·······".to_string() } else { b.short.clone() }))
                        .child(div().flex_1().min_w_0().truncate().text_color(t.on_surface_variant).child(b.author.clone()))
                        .child(div().flex_none().text_color(t.outline).child(if b.time > 0 { git::format_date(b.time) } else { String::new() }))
                        .into_any_element()
                }
                None => div().into_any_element(),
            };
            let spans = fv.hl_new.as_ref().and_then(|h| h.get(ix));
            out.push(
                div()
                    .id(("bl", ix))
                    .w_full()
                    .min_h(px(theme::code_line_h()))
                    .flex()
                    .when(b.is_some_and(|b| b.first) && ix > 0, |s| s.border_t_1().border_color(t.outline_variant.opacity(0.4)))
                    .child(
                        div()
                            .w(px(230.))
                            .flex_none()
                            .px(px(8.))
                            .bg(t.surface_low)
                            .border_r_1()
                            .border_color(t.outline_variant.opacity(0.5))
                            .child(info),
                    )
                    .child(gutter(Some(ix as u32 + 1)))
                    .child(code(line, spans, t.on_surface))
                    .into_any_element(),
            );
        }
        out
    }

    /// Click on a +/- line: toggle it; Shift+click selects the range from
    /// the last clicked line.
    fn toggle_line(&mut self, ix: usize, range: bool, cx: &mut Context<Self>) {
        let Some(fv) = self.file_view.as_mut() else { return };
        let Some(d) = fv.data.as_ref() else { return };
        let is_change = |i: usize| d.diff.get(i).is_some_and(|l| matches!(l.kind, LineKind::Add | LineKind::Del));
        match (range, fv.anchor) {
            (true, Some(a)) => {
                let (lo, hi) = (a.min(ix), a.max(ix));
                for i in lo..=hi {
                    if is_change(i) {
                        fv.selected.insert(i);
                    }
                }
            }
            _ => {
                if !fv.selected.remove(&ix) {
                    fv.selected.insert(ix);
                }
            }
        }
        fv.anchor = Some(ix);
        cx.notify();
    }

    /// Stage / unstage / discard part of the open working-copy file: the
    /// hunk whose header is diff line `hunk`, or the selected lines.
    pub(super) fn partial(&mut self, op: PartialOp, hunk: Option<usize>, cx: &mut Context<Self>) {
        let Some(fv) = self.file_view.as_ref() else { return };
        let Some(d) = fv.data.as_ref() else { return };
        let picked: std::collections::BTreeSet<usize> = match hunk {
            Some(h) => git::diff::hunk_range(d, h).map(|r| r.collect()).unwrap_or_default(),
            None => fv.selected.clone(),
        };
        let Some(patch) = git::diff::build_patch(d, &fv.path, |i| picked.contains(&i), op != PartialOp::Stage) else { return };
        let what = if hunk.is_some() { "hunk" } else { "lines" };
        let (label, cached, reverse): (&'static str, bool, bool) = match (op, hunk.is_some()) {
            (PartialOp::Stage, true) => ("Stage hunk", true, false),
            (PartialOp::Stage, false) => ("Stage lines", true, false),
            (PartialOp::Unstage, true) => ("Unstage hunk", true, true),
            (PartialOp::Unstage, false) => ("Unstage lines", true, true),
            (PartialOp::Discard, true) => ("Discard hunk", false, true),
            (PartialOp::Discard, false) => ("Discard lines", false, true),
        };
        let run = move |this: &mut Self, cx: &mut Context<Self>| {
            if let Some(f) = this.file_view.as_mut() {
                f.selected.clear();
                f.anchor = None;
            }
            this.run_op(label, move |p| git::ops::apply_patch(p, &patch, cached, reverse), cx)
        };
        if op == PartialOp::Discard {
            let name = fv.path.rsplit('/').next().unwrap_or(&fv.path).to_string();
            self.confirm(
                format!("Discard {what} in {name}?"),
                format!("The selected unstaged changes are removed from the file. This cannot be undone."),
                "Discard",
                run,
                cx,
            );
        } else {
            run(self, cx);
        }
    }

    /// The working-copy file shown is in conflict (status 'C').
    fn is_conflicted(&self, fv: &FileView) -> bool {
        fv.source == FileSource::Unstaged && self.status.unstaged.iter().any(|f| f.path == fv.path && f.kind == 'C')
    }

    /// Working-copy file with conflict markers: ours / theirs blocks
    /// coloured, each block with "use ours / theirs / both".
    fn render_conflict_lines(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme();
        let Some(fv) = self.file_view.as_ref() else { return vec![] };
        let Some(d) = fv.data.as_ref() else { return vec![] };
        let ours_c = t.renamed;
        let theirs_c = t.lane(4);
        let busy = self.busy.is_some();
        let mut out = Vec::with_capacity(range.len());
        for ix in range {
            let Some(line) = d.content.get(ix) else { continue };
            let role = fv.roles.get(ix).copied().unwrap_or(LineRole::Normal);
            let (bg, fg) = match role {
                LineRole::Normal => (None, t.on_surface),
                LineRole::Start(_) => (Some(ours_c.opacity(0.30)), ours_c),
                LineRole::Ours => (Some(ours_c.opacity(0.13)), t.on_surface),
                LineRole::BaseMarker => (Some(t.outline.opacity(0.25)), t.outline),
                LineRole::Base => (Some(t.outline.opacity(0.10)), t.on_surface_variant),
                LineRole::Mid => (Some(t.outline_variant.opacity(0.5)), t.outline),
                LineRole::Theirs => (Some(theirs_c.opacity(0.13)), t.on_surface),
                LineRole::End => (Some(theirs_c.opacity(0.30)), theirs_c),
            };
            let mut row = div()
                .w_full()
                .min_h(px(theme::code_line_h()))
                .flex()
                .when_some(bg, |s, bg| s.bg(bg))
                .child(
                    div()
                        .w(px(44.))
                        .flex_none()
                        .pr(px(8.))
                        .flex()
                        .justify_end()
                        .text_color(t.outline)
                        .child((ix + 1).to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(fg)
                        .when(matches!(role, LineRole::Start(_) | LineRole::End | LineRole::Mid | LineRole::BaseMarker), |s| {
                            s.font_weight(FontWeight::BOLD)
                        })
                        .child(line.replace('\t', "    ")),
                );
            if let LineRole::Start(n) = role {
                let path = fv.path.clone();
                let btn = |id: &'static str, label: &'static str, choice: BlockChoice, color: Hsla, cx: &mut Context<Self>| {
                    let path = path.clone();
                    row_pill((id, n), label, color, !busy, cx.listener(move |this, _, _, cx| {
                        let p = path.clone();
                        this.run_op("Resolve conflict", move |d| git::ops::resolve_block(d, &p, n, choice), cx);
                    }))
                };
                row = row.child(
                    div()
                        .flex_none()
                        .h(px(theme::code_line_h()))
                        .pr(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(btn("use-ours", "Use ours", BlockChoice::Ours, ours_c, cx))
                        .child(btn("use-theirs", "Use theirs", BlockChoice::Theirs, theirs_c, cx))
                        .child(btn("use-both", "Use both", BlockChoice::Both, t.on_surface_variant, cx)),
                );
            }
            out.push(row.into_any_element());
        }
        out
    }
}

pub(super) fn gutter(n: Option<u32>) -> gpui::Div {
    let t = theme();
    div()
        .w(px(44.))
        .flex_none()
        .pr(px(8.))
        .flex()
        .justify_end()
        .text_color(t.outline)
        .child(n.map(|n| n.to_string()).unwrap_or_default())
}

/// Syntax colours of one diff line: new side for added / context lines,
/// old side for removed ones.
fn line_spans<'a>(fv: &'a FileView, l: &git::diff::DiffLine) -> Option<&'a Spans> {
    match l.kind {
        LineKind::Del => fv.hl_old.as_ref().and_then(|h| h.get(l.old? as usize - 1)),
        LineKind::Add | LineKind::Context => fv.hl_new.as_ref().and_then(|h| h.get(l.new? as usize - 1)),
        LineKind::Hunk => None,
    }
}

/// A line of code, coloured when highlight spans are known. Wraps when it is
/// too long; the row grows and its line number stays at the top.
pub(super) fn code(text: &str, spans: Option<&Spans>, fg: Hsla) -> gpui::Div {
    let expanded;
    let text = if text.contains('\t') {
        expanded = crate::highlight::expand_tabs(text);
        expanded.as_str()
    } else {
        text
    };
    let el = div().flex_1().min_w_0().text_color(fg);
    let valid = |s: &Spans| s.iter().all(|(r, _)| r.end <= text.len() && text.is_char_boundary(r.start) && text.is_char_boundary(r.end));
    match spans.filter(|s| !s.is_empty() && valid(s)) {
        Some(spans) => {
            let hl = spans.iter().map(|(r, c)| {
                (r.clone(), gpui::HighlightStyle { color: Some(gpui::rgb(*c).into()), ..Default::default() })
            });
            el.child(gpui::StyledText::new(text.to_string()).with_highlights(hl))
        }
        None => el.child(text.to_string()),
    }
}

/// Small icon toggle (pressed = tinted).
fn toggle_chip(
    id: &'static str,
    ic: Icon,
    on: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let t = theme();
    let fg = if on { t.primary } else { t.outline };
    div()
        .id(id)
        .size(px(24.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .when(on, |s| s.bg(t.primary.opacity(0.16)))
        .when(!on, |s| s.hover(|s| s.bg(t.hover)))
        .on_click(on_click)
        .child(icon(ic, px(14.), fg))
}
