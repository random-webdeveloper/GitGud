//! Pull / merge requests of the repository's hoster: the list behind the
//! sidebar section, and the view a click on one opens in the centre
//! (overview with the description, changed files with their diffs,
//! comments with a box to write one).
//!
//! All API calls run on the background executor (see `crate::forge`).

use gpui::{
    AnyElement, Context, Entity, EventEmitter, FontWeight, Subscription, Task, Window, div,
    prelude::*, px,
};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::components::{ButtonKind, avatar, button, icon, icon_button, status_chip};
use super::markdown::{self, Block};
use super::repo_view::RepoView;
use super::text_input::{InputEvent, TextInput};
use crate::assets::Icon;
use crate::forge::{self, PrComment, PrDetail, PrFile, PrState, PrSummary, Remote};
use crate::git::diff::{FileData, LineKind};
use crate::highlight::Spans;
use crate::theme::{self, theme};

/// Refresh the sidebar list at most this often on its own (window
/// activation, repository reloads).
const LIST_TTL: Duration = Duration::from_secs(60);

// ---- the sidebar list ------------------------------------------------------------

#[derive(Default)]
pub enum PrListState {
    /// the remote is not on GitHub / GitLab: no section at all
    #[default]
    Hidden,
    /// GitHub / GitLab, but no account connected for the host
    NoAccount,
    Loading,
    Ready(Vec<PrSummary>),
    Failed(String),
}

#[derive(Default)]
pub struct PrList {
    pub remote: Option<Remote>,
    pub state: PrListState,
    fetched: Option<Instant>,
    task: Option<Task<()>>,
}

impl PrList {
    pub fn count(&self) -> Option<usize> {
        match &self.state {
            PrListState::Ready(l) => Some(l.len()),
            _ => None,
        }
    }
}

impl RepoView {
    /// (Re)load the open pull requests of the primary remote: right away
    /// when the remote or its account changed or `force` is set, otherwise
    /// only when the last load is older than a minute.
    pub(super) fn refresh_prs(&mut self, force: bool, cx: &mut Context<Self>) {
        let accounts = cx.try_global::<super::accounts_ui::AccountsGlobal>().map(|g| g.accounts.clone()).unwrap_or_default();
        let remote = self.data.as_ref().and_then(|d| d.primary_remote()).and_then(|r| forge::detect(&r.url, &accounts));
        let changed = remote != self.prs.remote;
        let Some(remote) = remote else {
            self.prs = PrList::default();
            return;
        };
        if remote.account.is_none() {
            self.prs = PrList { remote: Some(remote), state: PrListState::NoAccount, fetched: None, task: None };
            return;
        }
        let stale = self.prs.fetched.is_none_or(|t| t.elapsed() >= LIST_TTL);
        if !changed && !force && (!stale || self.prs.task.is_some()) {
            return;
        }
        if changed || !matches!(self.prs.state, PrListState::Ready(_)) {
            self.prs.state = PrListState::Loading;
        }
        self.prs.remote = Some(remote.clone());
        self.prs.fetched = Some(Instant::now());
        self.prs.task = Some(cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { forge::list_open(&remote) }).await;
            this.update(cx, |this, cx| {
                this.prs.task = None;
                this.prs.state = match res {
                    Ok(list) => PrListState::Ready(list),
                    Err(e) => PrListState::Failed(e.to_string()),
                };
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Show pull request `number` in the centre.
    pub(super) fn open_pr(&mut self, summary: PrSummary, cx: &mut Context<Self>) {
        let Some(remote) = self.prs.remote.clone() else { return };
        if self.pr_view.as_ref().is_some_and(|(v, _)| v.read(cx).number == summary.number) {
            return;
        }
        self.file_view = None;
        self._file_task = None;
        let view = cx.new(|cx| PrView::new(remote, summary, cx));
        let sub = cx.subscribe(&view, |this, _, ev: &PrViewEvent, cx| match ev {
            PrViewEvent::Close => {
                this.pr_view = None;
                cx.notify();
            }
        });
        self.pr_view = Some((view, sub));
        cx.notify();
    }

    /// Number of the pull request shown in the centre, if any.
    pub(super) fn open_pr_number(&self, cx: &gpui::App) -> Option<u64> {
        self.pr_view.as_ref().map(|(v, _)| v.read(cx).number)
    }
}

// ---- the view ------------------------------------------------------------------------

pub enum PrViewEvent {
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Overview,
    Changes,
    Comments,
}

enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

struct ChangedFile {
    file: PrFile,
    data: Option<FileData>,
    /// syntax colours per diff line (filled when the file is first shown)
    spans: Option<Vec<Spans>>,
}

struct Comment {
    c: PrComment,
    body: Vec<Block>,
}

pub struct PrView {
    remote: Remote,
    pub number: u64,
    summary: PrSummary,
    tab: Tab,
    detail: Load<(PrDetail, Vec<Block>)>,
    files: Load<Vec<ChangedFile>>,
    comments: Load<Vec<Comment>>,
    selected: usize,
    diff_lines: super::file_view::CodeList,
    /// counts loads of `files`
    files_rev: u64,
    input: Entity<TextInput>,
    posting: bool,
    post_result: Option<Result<(), String>>,
    /// avatar URL → picture (`None` while loading or when there is none)
    avatars: HashMap<String, Option<Arc<gpui::Image>>>,
    _tasks: [Option<Task<()>>; 5],
    _sub: Subscription,
}

impl EventEmitter<PrViewEvent> for PrView {}

const T_DETAIL: usize = 0;
const T_FILES: usize = 1;
const T_COMMENTS: usize = 2;
const T_POST: usize = 3;
const T_HIGHLIGHT: usize = 4;

impl PrView {
    fn new(remote: Remote, summary: PrSummary, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new(cx, "Leave a comment (Markdown)").multiline(4));
        let sub = cx.subscribe(&input, |this, _, ev: &InputEvent, cx| match ev {
            InputEvent::Submit => this.post(cx),
            InputEvent::Changed => {
                this.post_result = None;
                cx.notify();
            }
        });
        let mut view = Self {
            number: summary.number,
            remote,
            summary,
            tab: Tab::Overview,
            detail: Load::Loading,
            files: Load::Loading,
            comments: Load::Loading,
            selected: 0,
            diff_lines: super::file_view::CodeList::new(),
            files_rev: 0,
            input,
            posting: false,
            post_result: None,
            avatars: HashMap::new(),
            _tasks: Default::default(),
            _sub: sub,
        };
        view.reload(cx);
        view
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.load_detail(cx);
        self.load_files(cx);
        self.load_comments(cx);
        let url = self.summary.author_avatar.clone();
        self.want_avatars(url.into_iter().collect(), cx);
    }

    fn load_detail(&mut self, cx: &mut Context<Self>) {
        let (remote, n) = (self.remote.clone(), self.number);
        self._tasks[T_DETAIL] = Some(cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { forge::detail(&remote, n).map(|d| { let md = markdown::parse(&d.body); (d, md) }) })
                .await;
            this.update(cx, |this, cx| {
                this.detail = match res {
                    Ok((d, md)) => {
                        this.summary = d.summary.clone();
                        Load::Ready((d, md))
                    }
                    Err(e) => Load::Failed(e.to_string()),
                };
                cx.notify();
            })
            .ok();
        }));
    }

    fn load_files(&mut self, cx: &mut Context<Self>) {
        let (remote, n) = (self.remote.clone(), self.number);
        self._tasks[T_FILES] = Some(cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    forge::files(&remote, n).map(|files| {
                        files
                            .into_iter()
                            .map(|f| {
                                let data = f.patch.as_deref().map(|p| crate::git::diff::parse_patch(p, f.status));
                                ChangedFile { file: f, data, spans: None }
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .await;
            this.update(cx, |this, cx| {
                this.files_rev += 1;
                this.files = match res {
                    Ok(f) => {
                        // a reload keeps the file shown
                        this.selected = this.selected.min(f.len().saturating_sub(1));
                        Load::Ready(f)
                    }
                    Err(e) => Load::Failed(e.to_string()),
                };
                if this.tab == Tab::Changes {
                    this.highlight_selected(cx);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn load_comments(&mut self, cx: &mut Context<Self>) {
        let (remote, n) = (self.remote.clone(), self.number);
        self._tasks[T_COMMENTS] = Some(cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    forge::comments(&remote, n)
                        .map(|list| list.into_iter().map(|c| Comment { body: markdown::parse(&c.body), c }).collect::<Vec<_>>())
                })
                .await;
            this.update(cx, |this, cx| {
                match res {
                    Ok(list) => {
                        let urls = list.iter().filter_map(|c| c.c.avatar.clone()).collect();
                        this.comments = Load::Ready(list);
                        this.want_avatars(urls, cx);
                    }
                    Err(e) => this.comments = Load::Failed(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Load the pictures behind `urls` that are not known yet.
    fn want_avatars(&mut self, urls: Vec<String>, cx: &mut Context<Self>) {
        let mut todo: Vec<String> = urls.into_iter().filter(|u| !self.avatars.contains_key(u)).collect();
        todo.sort();
        todo.dedup();
        if todo.is_empty() {
            return;
        }
        for u in &todo {
            self.avatars.insert(u.clone(), None);
        }
        cx.spawn(async move |this, cx| {
            for url in todo {
                let u = url.clone();
                let img = cx
                    .background_executor()
                    .spawn(async move {
                        let bytes = crate::accounts::download_avatar(&u).ok()?;
                        let format = crate::avatars::image_format_of(&bytes)?;
                        Some(Arc::new(gpui::Image::from_bytes(format, bytes)))
                    })
                    .await;
                if this
                    .update(cx, |this, cx| {
                        this.avatars.insert(url, img);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn select_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        if tab == Tab::Changes {
            self.highlight_selected(cx);
        }
        cx.notify();
    }

    fn select_file(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.selected = ix;
        self.diff_lines.scroll_to_top();
        self.highlight_selected(cx);
        cx.notify();
    }

    /// Syntax colours for the selected file's diff, computed once.
    fn highlight_selected(&mut self, cx: &mut Context<Self>) {
        let Load::Ready(files) = &self.files else { return };
        let Some(f) = files.get(self.selected) else { return };
        let Some(data) = f.data.clone().filter(|_| f.spans.is_none()) else { return };
        let (path, ix, dark) = (f.file.path.clone(), self.selected, theme().dark);
        self._tasks[T_HIGHLIGHT] = Some(cx.spawn(async move |this, cx| {
            let spans = cx.background_executor().spawn(async move { diff_spans(&path, &data, dark) }).await;
            this.update(cx, |this, cx| {
                if let Load::Ready(files) = &mut this.files {
                    if let Some(f) = files.get_mut(ix) {
                        f.spans = Some(spans);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn post(&mut self, cx: &mut Context<Self>) {
        let body = self.input.read(cx).text().trim().to_string();
        if body.is_empty() || self.posting {
            return;
        }
        self.posting = true;
        self.post_result = None;
        let (remote, n) = (self.remote.clone(), self.number);
        self._tasks[T_POST] = Some(cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { forge::post_comment(&remote, n, &body) }).await;
            this.update(cx, |this, cx| {
                this.posting = false;
                match res {
                    Ok(()) => {
                        this.input.update(cx, |i, cx| i.set_text("", cx));
                        this.post_result = Some(Ok(()));
                        this.load_comments(cx);
                    }
                    Err(e) => this.post_result = Some(Err(e.to_string())),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn avatar_for(&self, name: &str, url: Option<&String>, size: f32) -> gpui::Div {
        let t = theme();
        let image = url.and_then(|u| self.avatars.get(u).cloned().flatten());
        let color = t.lane(name.bytes().fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize)));
        avatar(&crate::git::initials(name), color, px(size), image)
    }

    // ---- rendering --------------------------------------------------------------

    fn state(&self) -> PrState {
        match &self.detail {
            Load::Ready((d, _)) => d.state,
            _ if self.summary.draft => PrState::Draft,
            _ => PrState::Open,
        }
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let state = self.state();
        let color = state_color(state);
        let s = &self.summary;
        let url = s.web_url.clone();
        div()
            .flex_none()
            .px(px(16.))
            .pt(px(12.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .child(div().pt(px(3.)).child(icon(Icon::PullRequest, px(18.), color)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(theme::text_lg() * 1.25)
                            .font_weight(FontWeight::BOLD)
                            .text_color(t.on_surface)
                            .child(format!("{}  {}", s.title, self.remote.number_label(s.number))),
                    )
                    .child(
                        icon_button("pr-web", Icon::External, px(28.), move |_, _, cx| cx.open_url(&url))
                            .tooltip(super::overlay::tooltip("Open in the browser")),
                    )
                    .child(
                        icon_button("pr-reload", Icon::Refresh, px(28.), cx.listener(|this, _, _, cx| this.reload(cx)))
                            .tooltip(super::overlay::tooltip("Reload")),
                    )
                    .child(
                        icon_button("pr-close", Icon::Close, px(28.), cx.listener(|_, _, _, cx| cx.emit(PrViewEvent::Close)))
                            .tooltip(super::overlay::tooltip("Close")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .pl(px(28.))
                    .text_size(theme::text_sm())
                    .text_color(t.on_surface_variant)
                    .child(state_chip(state))
                    .child(self.avatar_for(&s.author, s.author_avatar.as_ref(), 18.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_color(t.on_surface).child(s.author.clone()))
                    .child("wants to merge")
                    .child(branch_chip(&s.source))
                    .child("into")
                    .child(branch_chip(&s.target)),
            )
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let files = match &self.files {
            Load::Ready(f) => format!("Changes {}", f.len()),
            _ => "Changes".into(),
        };
        let comments = match &self.comments {
            Load::Ready(c) => format!("Comments {}", c.len()),
            _ => "Comments".into(),
        };
        let tab = |id: &'static str, label: String, which: Tab, cx: &mut Context<Self>| {
            let active = self.tab == which;
            div()
                .id(id)
                .h(px(34.))
                .px(px(12.))
                .flex()
                .items_center()
                .cursor_pointer()
                .border_b_2()
                .border_color(if active { t.primary } else { gpui::transparent_black() })
                .text_color(if active { t.on_surface } else { t.outline })
                .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                .hover(|s| s.text_color(t.on_surface))
                .on_click(cx.listener(move |this, _, _, cx| this.select_tab(which, cx)))
                .child(label)
        };
        div()
            .flex_none()
            .mt(px(8.))
            .px(px(16.))
            .flex()
            .border_b_1()
            .border_color(t.outline_variant.opacity(0.5))
            .child(tab("pr-tab-overview", "Overview".into(), Tab::Overview, cx))
            .child(tab("pr-tab-changes", files, Tab::Changes, cx))
            .child(tab("pr-tab-comments", comments, Tab::Comments, cx))
    }

    fn render_overview(&self) -> AnyElement {
        let t = theme();
        let (d, body) = match &self.detail {
            Load::Loading => return centered_note("Loading …"),
            Load::Failed(e) => return error_note(e),
            Load::Ready((d, body)) => (d, body),
        };
        let row = |label: &'static str, value: AnyElement| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .min_h(px(22.))
                .child(div().w(px(110.)).flex_none().text_color(t.outline).child(label))
                .child(div().flex_1().min_w_0().flex().items_center().gap(px(6.)).child(value))
        };
        let s = &d.summary;
        let mut meta = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(12.))
            .rounded(theme::RADIUS)
            .bg(t.surface_container)
            .text_size(theme::text_sm())
            .child(row("Status", state_chip(d.state).into_any_element()))
            .child(row(
                "Author",
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(self.avatar_for(&s.author, s.author_avatar.as_ref(), 18.))
                    .child(s.author.clone())
                    .into_any_element(),
            ))
            .child(row(
                "Branches",
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(branch_chip(&s.target))
                    .child(icon(Icon::ArrowBack, px(12.), t.outline))
                    .child(branch_chip(&s.source))
                    .into_any_element(),
            ))
            .child(row("Opened", div().child(crate::git::format_time(d.created)).into_any_element()))
            .child(row("Updated", div().child(crate::git::format_time(s.updated)).into_any_element()));
        if let Some(n) = d.commits {
            meta = meta.child(row("Commits", div().child(n.to_string()).into_any_element()));
        }
        if let Some(m) = &d.merge_status {
            meta = meta.child(row("Mergeable", div().child(merge_status_label(m)).into_any_element()));
        }
        if !d.labels.is_empty() {
            meta = meta.child(row(
                "Labels",
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .children(d.labels.iter().map(|l| {
                        div().h(px(18.)).px(px(8.)).rounded(px(9.)).bg(t.secondary_container).text_color(t.on_secondary_container).text_size(theme::text_xs()).flex().items_center().child(l.clone())
                    }))
                    .into_any_element(),
            ));
        }
        div()
            .id("pr-overview")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .max_w(px(920.))
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(meta)
                    .child(div().text_size(px(10.5)).font_weight(FontWeight::BOLD).text_color(t.on_surface_variant).child("DESCRIPTION"))
                    .child(if body.is_empty() {
                        div().italic().text_color(t.outline).child("No description provided.").into_any_element()
                    } else {
                        div().text_color(t.on_surface).child(markdown::render(body, "pr-body")).into_any_element()
                    }),
            )
            .into_any_element()
    }

    fn render_changes(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme();
        let files = match &self.files {
            Load::Loading => return centered_note("Loading …"),
            Load::Failed(e) => return error_note(e),
            Load::Ready(f) if f.is_empty() => return centered_note("No changed files"),
            Load::Ready(f) => f,
        };
        let list = div()
            .id("pr-files")
            .w(px(300.))
            .flex_none()
            .overflow_y_scroll()
            .py(px(4.))
            .border_r_1()
            .border_color(t.outline_variant.opacity(0.5))
            .children(files.iter().enumerate().map(|(ix, f)| {
                let active = ix == self.selected;
                let (dir, name) = match f.file.path.rfind('/') {
                    Some(i) => (f.file.path[..=i].to_string(), f.file.path[i + 1..].to_string()),
                    None => (String::new(), f.file.path.clone()),
                };
                div()
                    .id(("pr-file", ix))
                    .h(px(26.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .text_size(theme::text_sm())
                    .when(active, |s| s.bg(t.selected))
                    .when(!active, |s| s.hover(|s| s.bg(t.hover)))
                    .on_click(cx.listener(move |this, _, _, cx| this.select_file(ix, cx)))
                    .tooltip(super::overlay::tooltip(match &f.file.old_path {
                        Some(old) => format!("{old} → {}", f.file.path),
                        None => f.file.path.clone(),
                    }))
                    .child(status_chip(f.file.status))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(div().flex_none().text_color(t.on_surface).child(name))
                            .child(div().ml(px(6.)).min_w_0().truncate().text_color(t.outline).child(dir)),
                    )
                    .child(div().flex_none().text_size(theme::text_xs()).text_color(t.added).child(format!("+{}", f.file.additions)))
                    .child(div().flex_none().text_size(theme::text_xs()).text_color(t.deleted).child(format!("−{}", f.file.deletions)))
            }));

        let f = &files[self.selected.min(files.len() - 1)];
        let header = div()
            .h(px(32.))
            .flex_none()
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(10.))
            .border_b_1()
            .border_color(t.outline_variant.opacity(0.5))
            .child(icon(Icon::File, px(14.), t.on_surface_variant))
            .child(super::components::path_label(&f.file.path))
            .when_some(f.file.old_path.clone(), |s, old| s.child(div().text_size(theme::text_sm()).text_color(t.outline).truncate().child(format!("from {old}"))))
            .child(div().text_size(theme::text_sm()).font_weight(FontWeight::BOLD).text_color(t.added).child(format!("+{}", f.file.additions)))
            .child(div().text_size(theme::text_sm()).font_weight(FontWeight::BOLD).text_color(t.deleted).child(format!("−{}", f.file.deletions)));
        let rows = f.data.as_ref().map(|d| d.diff.len()).unwrap_or(0);
        let body = if rows == 0 {
            let url = self.summary.web_url.clone();
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .text_color(t.outline)
                .child(if f.data.is_none() { "No diff from the server (binary file, or too large)" } else { "No changed lines (mode change or rename)" })
                .child(button("pr-diff-web", "Open in the browser").kind(ButtonKind::Outlined).icon(Icon::External).on_click(move |_, _, cx| cx.open_url(&url)))
                .into_any_element()
        } else {
            self.diff_lines
                .render(
                    "pr-diff",
                    (self.files_rev, self.selected),
                    rows,
                    cx.processor(|this, ix: usize, _: &mut Window, _| {
                        this.render_diff_rows(ix..ix + 1).pop().unwrap_or_else(|| div().into_any_element())
                    }),
                )
                .into_any_element()
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .child(list)
            .child(div().flex_1().min_w_0().flex().flex_col().child(header).child(body))
            .into_any_element()
    }

    /// Unified diff rows, drawn like the file view's.
    fn render_diff_rows(&self, range: Range<usize>) -> Vec<AnyElement> {
        let t = theme();
        let Load::Ready(files) = &self.files else { return vec![] };
        let Some(f) = files.get(self.selected) else { return vec![] };
        let Some(d) = f.data.as_ref() else { return vec![] };
        range
            .filter_map(|ix| d.diff.get(ix).map(|l| (ix, l)))
            .map(|(ix, l)| {
                let (bg, sign, fg, sign_color) = match l.kind {
                    LineKind::Add => (Some(t.diff_add_bg), "+", t.on_surface, t.added),
                    LineKind::Del => (Some(t.diff_del_bg), "−", t.on_surface, t.deleted),
                    LineKind::Context => (None, " ", t.on_surface_variant, t.outline),
                    LineKind::Hunk => (Some(t.diff_hunk_bg), "", t.primary, t.outline),
                };
                let spans = f.spans.as_ref().and_then(|s| s.get(ix)).filter(|_| l.kind != LineKind::Hunk);
                div()
                    .id(("pr-dl", ix))
                    .w_full()
                    .min_h(px(theme::code_line_h()))
                    .flex()
                    .when_some(bg, |s, bg| s.bg(bg))
                    .child(div().w(px(3.)).flex_none())
                    .child(super::file_view::gutter(l.old))
                    .child(super::file_view::gutter(l.new))
                    .child(div().w(px(16.)).flex_none().text_color(sign_color).child(sign))
                    .child(super::file_view::code(&l.text, spans, fg))
                    .into_any_element()
            })
            .collect()
    }

    fn render_comments(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme();
        let list: AnyElement = match &self.comments {
            Load::Loading => centered_note("Loading …"),
            Load::Failed(e) => error_note(e),
            Load::Ready(list) => div()
                .id("pr-comments")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .max_w(px(920.))
                        .p(px(16.))
                        // block layout: rows keep their height (a flex column shrinks them)
                        .when(list.is_empty(), |s| s.child(div().italic().text_color(t.outline).child("No comments yet.")))
                        .children(list.iter().enumerate().map(|(ix, c)| self.render_comment(ix, c))),
                )
                .into_any_element(),
        };
        let can_post = self.remote.account.is_some();
        let busy = self.posting;
        let empty = self.input.read(cx).text().trim().is_empty();
        let composer = div()
            .flex_none()
            .w_full()
            .max_w(px(920.))
            .p(px(16.))
            .pt(px(8.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .min_h(px(84.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(theme::RADIUS)
                    .bg(t.surface_container)
                    .border_1()
                    .border_color(t.outline_variant)
                    .child(self.input.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_size(theme::text_sm())
                    .child(match &self.post_result {
                        Some(Err(e)) => div().flex_1().min_w_0().text_color(t.error).child(e.clone()),
                        Some(Ok(())) => div().flex_1().text_color(t.added).child("Comment posted"),
                        None => div().flex_1().text_color(t.outline).child(super::overlay::keys("Markdown · ⌘↩ sends", "Markdown · Ctrl+Enter sends")),
                    })
                    .child(
                        button("pr-post", if busy { "Sending …" } else { "Comment" })
                            .kind(ButtonKind::Filled)
                            .height(28.)
                            .icon(Icon::Comment)
                            .disabled(busy || empty || !can_post)
                            .on_click(cx.listener(|this, _, _, cx| this.post(cx))),
                    ),
            );
        div().flex_1().min_h_0().flex().flex_col().child(list).child(div().border_t_1().border_color(t.outline_variant.opacity(0.5)).child(composer)).into_any_element()
    }

    fn render_comment(&self, ix: usize, c: &Comment) -> AnyElement {
        let t = theme();
        let verdict_color = |v: &str| if v == "Approved" { t.added } else { t.modified };
        div()
            .w_full()
            .mb(px(12.))
            .flex()
            .items_start()
            .gap(px(10.))
            .child(self.avatar_for(&c.c.author, c.c.avatar.as_ref(), 28.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .rounded(theme::RADIUS)
                    .border_1()
                    .border_color(t.outline_variant.opacity(0.7))
                    .child(
                        div()
                            .px(px(12.))
                            .py(px(6.))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .rounded_t(theme::RADIUS)
                            .bg(t.surface_container)
                            .text_size(theme::text_sm())
                            .child(div().font_weight(FontWeight::BOLD).text_color(t.on_surface).child(c.c.author.clone()))
                            .child(div().text_color(t.outline).child(crate::git::format_time(c.c.created)))
                            .when_some(c.c.verdict, |s, v| {
                                s.child(div().h(px(18.)).px(px(8.)).rounded(px(9.)).bg(verdict_color(v).opacity(0.18)).text_color(verdict_color(v)).font_weight(FontWeight::SEMIBOLD).flex().items_center().child(v))
                            })
                            .when_some(c.c.location.clone(), |s, (path, line)| {
                                s.child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(t.font_mono.clone())
                                        .text_size(theme::text_xs())
                                        .text_color(t.on_surface_variant)
                                        .child(match line {
                                            Some(l) => format!("{path}:{l}"),
                                            None => path,
                                        }),
                                )
                            }),
                    )
                    .child(div().px(px(12.)).py(px(8.)).text_color(t.on_surface).child(if c.body.is_empty() {
                        div().italic().text_color(t.outline).child("No text").into_any_element()
                    } else {
                        markdown::render(&c.body, &format!("comment-{ix}"))
                    })),
            )
            .into_any_element()
    }
}

impl Render for PrView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let content = match self.tab {
            Tab::Overview => self.render_overview(),
            Tab::Changes => self.render_changes(cx),
            Tab::Comments => self.render_comments(cx),
        };
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme::pane(t.surface))
            .text_size(theme::text())
            .child(self.render_header(cx))
            .child(self.render_tabs(cx))
            .child(content)
    }
}

// ---- helpers ---------------------------------------------------------------------------

fn state_color(s: PrState) -> gpui::Hsla {
    let t = theme();
    match s {
        PrState::Open => t.added,
        PrState::Draft => t.outline,
        PrState::Merged => t.lane(4),
        PrState::Closed => t.deleted,
    }
}

fn state_chip(s: PrState) -> gpui::Div {
    let c = state_color(s);
    div()
        .h(px(20.))
        .px(px(8.))
        .flex_none()
        .rounded(px(10.))
        .bg(c.opacity(0.18))
        .text_color(c)
        .text_size(theme::text_sm())
        .font_weight(FontWeight::BOLD)
        .flex()
        .items_center()
        .gap(px(4.))
        .child(icon(Icon::PullRequest, px(12.), c))
        .child(s.label())
}

fn branch_chip(name: &str) -> gpui::Div {
    let t = theme();
    div()
        .h(px(20.))
        .px(px(7.))
        .min_w_0()
        .rounded(px(5.))
        .bg(t.primary.opacity(0.14))
        .text_color(t.primary)
        .font_family(t.font_mono.clone())
        .text_size(theme::text_xs())
        .flex()
        .items_center()
        .child(div().truncate().child(name.to_string()))
}

fn merge_status_label(m: &str) -> String {
    match m {
        "clean" | "can_be_merged" | "mergeable" => "Yes".into(),
        "dirty" | "conflict" | "cannot_be_merged" => "No – there are conflicts".into(),
        "blocked" => "Blocked (required reviews or checks)".into(),
        "behind" => "Branch is behind the target".into(),
        "unstable" => "Yes, but some checks failed".into(),
        "draft" | "draft_status" => "Draft".into(),
        "ci_must_pass" | "ci_still_running" => "Waiting for the pipeline".into(),
        "checking" | "preparing" | "unchecked" => "Being checked …".into(),
        other => other.replace('_', " "),
    }
}

fn centered_note(text: &'static str) -> AnyElement {
    div().flex_1().flex().items_center().justify_center().text_color(theme().outline).child(text).into_any_element()
}

fn error_note(e: &str) -> AnyElement {
    let t = theme();
    div()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .p(px(24.))
        .text_color(t.error)
        .child(icon(Icon::Warning, px(16.), t.error))
        .child(div().max_w(px(640.)).child(e.to_string()))
        .into_any_element()
}

/// Syntax colours for each line of a hosted diff: the new side (context +
/// added lines) and the old side (context + removed lines) are highlighted
/// as two pieces of the file; hunk lines stay plain.
fn diff_spans(path: &str, d: &FileData, dark: bool) -> Vec<Spans> {
    let expand = |s: &str| crate::highlight::expand_tabs(s);
    let new: Vec<String> = d.diff.iter().filter(|l| matches!(l.kind, LineKind::Add | LineKind::Context)).map(|l| expand(&l.text)).collect();
    let old: Vec<String> = d.diff.iter().filter(|l| l.kind == LineKind::Del).map(|l| expand(&l.text)).collect();
    let hl_new = crate::highlight::highlight(path, &new, dark).unwrap_or_default();
    let hl_old = crate::highlight::highlight(path, &old, dark).unwrap_or_default();
    let (mut n, mut o) = (0, 0);
    d.diff
        .iter()
        .map(|l| match l.kind {
            LineKind::Add | LineKind::Context => {
                n += 1;
                hl_new.get(n - 1).cloned().unwrap_or_default()
            }
            LineKind::Del => {
                o += 1;
                hl_old.get(o - 1).cloned().unwrap_or_default()
            }
            LineKind::Hunk => Vec::new(),
        })
        .collect()
}
