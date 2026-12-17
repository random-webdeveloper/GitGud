//! One project tab: toolbar, sidebar, commit graph, detail panel, status bar.

use gpui::{
    AnyElement, Context, Focusable, Anchor, Entity, FontWeight, Subscription, Task,
    UniformListScrollHandle, Window, anchored, deferred, div, prelude::*, px,
};
use git2::Oid;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::components::{ButtonKind, button, icon};
use super::text_input::{InputEvent, TextInput};
use crate::assets::Icon;
use crate::git::{self, CommitDetail, RepoData, WorkStatus, ops::PullMode};
use crate::theme::{self, theme};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    None,
    Wip,
    Commit(Oid),
}

pub enum RepoViewEvent {
    /// profile picture clicked at this window position
    OpenAccounts(gpui::Point<gpui::Pixels>),
    /// open another repository (submodule, worktree) in a tab
    OpenRepo(PathBuf),
}

impl gpui::EventEmitter<RepoViewEvent> for RepoView {}

/// Which sidebar sections are expanded; remembered across restarts in
/// `<config>/gitgud/sidebar.json` (shared by all repositories).
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Sections {
    pub worktrees: bool,
    pub branches: bool,
    pub tags: bool,
    pub subs: bool,
    pub stash: bool,
    /// pull / merge requests (closed at first)
    pub prs: bool,
}

impl Default for Sections {
    /// only the branches are open at first
    fn default() -> Self {
        Self { worktrees: false, branches: true, tags: false, subs: false, stash: false, prs: false }
    }
}

impl Sections {
    fn file() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("gitgud").join("sidebar.json"))
    }

    pub fn load() -> Self {
        Self::file()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(f) = Self::file() else { return };
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(f, json);
        }
    }
}

static WIP_IN_SIDEBAR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Working copy shown above the sidebar branches (always) instead of as the
/// first graph row (only with changes). App-wide setting.
pub fn set_wip_in_sidebar(on: bool) {
    WIP_IN_SIDEBAR.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn wip_in_sidebar() -> bool {
    WIP_IN_SIDEBAR.load(std::sync::atomic::Ordering::Relaxed)
}

static SNACKBAR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Status messages (progress, results, errors) as a snackbar above the
/// status bar instead of at its right end. App-wide setting.
pub fn set_snackbar(on: bool) {
    SNACKBAR.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn snackbar() -> bool {
    SNACKBAR.load(std::sync::atomic::Ordering::Relaxed)
}

/// How long a snackbar with a success message stays; errors stay until closed.
const SNACK_DONE_AFTER: std::time::Duration = std::time::Duration::from_secs(4);

pub struct RepoView {
    pub path: PathBuf,
    pub(super) focus_handle: gpui::FocusHandle,
    /// focus target of the centre column (graph / file view)
    pub(super) list_focus: gpui::FocusHandle,
    pub(super) data: Option<Arc<RepoData>>,
    pub(super) status: WorkStatus,
    pub(super) error: Option<String>,
    pub(super) toast: Option<(bool, String)>,
    /// the toast the snackbar was last shown for, and whether it was closed
    /// (or timed out) since
    pub(super) snack_seen: Option<(bool, String)>,
    pub(super) snack_closed: bool,
    pub(super) busy: Option<&'static str>,
    /// live progress of the running network operation
    pub(super) progress: git::ops::progress::Sink,
    pub(super) show_all: bool,
    pub(super) remote_mode: bool,
    pub(super) open: Sections,
    /// widths of the commit list columns (user resizable)
    pub(super) cols: super::graph_view::Columns,
    pub(super) cols_dirty: bool,
    /// sidebar branch groups ("feature" for feature/x) that are collapsed
    pub(super) collapsed_groups: std::collections::HashSet<String>,
    /// focus of the sidebar branch list (arrow keys move between branches)
    pub(super) sidebar_focus: gpui::FocusHandle,
    pub(super) sidebar_scroll: gpui::ScrollHandle,
    /// branch last clicked / moved to in the sidebar
    pub(super) branch_cursor: Option<super::sidebar::BranchKey>,
    /// branches in the order the sidebar shows them (filled while rendering)
    pub(super) branch_order: Vec<super::sidebar::BranchStop>,
    /// scroll of the unstaged / staged file lists in the commit panel
    pub(super) wip_scroll: [gpui::ScrollHandle; 2],
    pub(super) selection: Selection,
    pub(super) detail: Option<CommitDetail>,
    pub(super) summary: Entity<TextInput>,
    pub(super) body: Entity<TextInput>,
    pub(super) filter: Entity<TextInput>,
    pub(super) search: Entity<TextInput>,
    pub(super) branch_input: Entity<TextInput>,
    pub(super) amend: bool,
    pub(super) pull_mode: PullMode,
    pub(super) pull_menu: bool,
    pub(super) branch_popover: bool,
    pub(super) scroll: UniformListScrollHandle,
    pub(super) file_view: Option<super::file_view::FileView>,
    /// open pull / merge requests of the primary remote (sidebar)
    pub(super) prs: super::pr_view::PrList,
    /// the pull request shown in the centre instead of the graph
    pub(super) pr_view: Option<(Entity<super::pr_view::PrView>, Subscription)>,
    pub(super) context_menu: Option<super::context_menu::ContextMenu>,
    pub(super) confirm: Option<super::overlay::Confirm>,
    pub(super) prompt: Option<super::overlay::Prompt>,
    /// full text of the last error, shown in a dialog
    pub(super) error_detail: Option<String>,
    pub(super) rebase: Option<super::rebase_dialog::RebaseDialog>,
    /// open this repository in a tab once the running op succeeded
    pub(super) pending_open: Option<PathBuf>,
    /// commits matching the search, in graph order (indices into `commits`)
    pub(super) search_hits: Vec<usize>,
    pub(super) search_set: std::collections::HashSet<Oid>,
    pub(super) search_cursor: Option<usize>,
    pub(super) search_paths: bool,
    pub(super) search_content: bool,
    pub(super) searching: bool,
    _search_task: Option<Task<()>>,
    /// diff view preferences (kept while the tab is open)
    pub(super) side_by_side: bool,
    pub(super) ignore_ws: bool,
    pub(super) _file_task: Option<Task<()>>,
    _watcher: Option<git::watch::RepoWatcher>,
    _watch_task: Option<Task<()>>,
    _status_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
    _load: Option<Task<()>>,
    _detail_task: Option<Task<()>>,
}

impl RepoView {
    pub fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let summary = cx.new(|cx| TextInput::new(cx, "What changed?"));
        let body = cx.new(|cx| TextInput::new(cx, "Optional: what and why").multiline(4));
        let filter = cx.new(|cx| TextInput::new(cx, "Filter"));
        let search = cx.new(|cx| TextInput::new(cx, "Commits, authors, SHA"));
        let branch_input = cx.new(|cx| TextInput::new(cx, "feature/new-branch"));

        let mut subs = Vec::new();
        for input in [&summary, &body] {
            subs.push(cx.subscribe_in(input, window, |this, _, ev: &InputEvent, _, cx| match ev {
                InputEvent::Submit => this.commit(cx),
                InputEvent::Changed => cx.notify(),
            }));
        }
        subs.push(cx.subscribe(&filter, |_, _, _: &InputEvent, cx| cx.notify()));
        subs.push(cx.subscribe(&search, |this, _, ev: &InputEvent, cx| match ev {
            InputEvent::Changed => this.update_search(cx),
            InputEvent::Submit => this.search_step(true, cx),
        }));
        subs.push(cx.subscribe_in(&branch_input, window, |this, input, ev: &InputEvent, _, cx| {
            if let InputEvent::Submit = ev {
                let name = input.read(cx).text().trim().to_string();
                if !name.is_empty() {
                    this.branch_popover = false;
                    input.update(cx, |i, cx| i.set_text("", cx));
                    this.run_op("Create branch", move |p| git::ops::create_branch(p, &name), cx);
                }
            }
        }));
        // re-render when accounts / profile pictures change
        subs.push(cx.observe_global::<super::accounts_ui::AccountsGlobal>(|this, cx| {
            // a new account may give this repository pull requests
            this.refresh_prs(false, cx);
            cx.notify();
        }));
        // update notice / download progress in the status bar
        subs.push(cx.observe_global::<super::updater_ui::Updater>(|_, cx| cx.notify()));
        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.reload(cx);
            }
        }));

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let mut view = Self {
            path,
            focus_handle,
            list_focus: cx.focus_handle(),
            data: None,
            status: WorkStatus::default(),
            error: None,
            toast: None,
            snack_seen: None,
            snack_closed: false,
            busy: None,
            progress: Default::default(),
            show_all: true,
            remote_mode: false,
            open: Sections::load(),
            cols: super::graph_view::Columns::load(),
            cols_dirty: false,
            collapsed_groups: Default::default(),
            sidebar_focus: cx.focus_handle(),
            sidebar_scroll: gpui::ScrollHandle::new(),
            branch_cursor: None,
            branch_order: Vec::new(),
            wip_scroll: [gpui::ScrollHandle::new(), gpui::ScrollHandle::new()],
            selection: Selection::None,
            detail: None,
            summary,
            body,
            filter,
            search,
            branch_input,
            amend: false,
            pull_mode: PullMode::FastForwardOrMerge,
            pull_menu: false,
            branch_popover: false,
            scroll: UniformListScrollHandle::new(),
            file_view: None,
            prs: Default::default(),
            pr_view: None,
            context_menu: None,
            confirm: None,
            prompt: None,
            error_detail: None,
            rebase: None,
            pending_open: None,
            search_hits: Vec::new(),
            search_set: Default::default(),
            search_cursor: None,
            search_paths: false,
            search_content: false,
            searching: false,
            _search_task: None,
            side_by_side: false,
            ignore_ws: false,
            _file_task: None,
            _watcher: None,
            _watch_task: None,
            _status_task: None,
            _subs: subs,
            _load: None,
            _detail_task: None,
        };
        view.reload(cx);
        view.start_watching(cx);
        view
    }

    /// Watch the repository on disk and refresh as soon as something changes
    /// (commits from another tool, edits, checkouts …). Notifications are
    /// coalesced: after the first event we wait until things are quiet for
    /// 150 ms (at most 1 s), then do a single status refresh or full reload.
    fn start_watching(&mut self, cx: &mut Context<Self>) {
        use futures::StreamExt;
        use git::watch::Change;
        let path = self.path.clone();
        self._watch_task = Some(cx.spawn(async move |this, cx| {
            let Ok((watcher, mut rx)) = cx.background_executor().spawn(async move { git::watch::watch(&path) }).await else {
                return;
            };
            if this.update(cx, |this, _| this._watcher = Some(watcher)).is_err() {
                return;
            }
            const QUIET: std::time::Duration = std::time::Duration::from_millis(150);
            const MAX_WAIT: std::time::Duration = std::time::Duration::from_millis(1000);
            while let Some(first) = rx.next().await {
                let mut changes = vec![first];
                let started = std::time::Instant::now();
                loop {
                    cx.background_executor().timer(QUIET).await;
                    let mut more = false;
                    #[allow(deprecated)]
                    while let Ok(Some(c)) = rx.try_next() {
                        more = true;
                        if !changes.contains(&c) {
                            changes.push(c);
                        }
                    }
                    if !more || started.elapsed() >= MAX_WAIT {
                        break;
                    }
                }
                let alive = this.update(cx, |this, cx| {
                    let mut meta = false;
                    let mut work = false;
                    for c in &changes {
                        match c {
                            Change::GitMeta => meta = true,
                            Change::Workdir => work = true,
                            Change::NewDir(dir) => {
                                work = true;
                                if let Some(w) = &this._watcher {
                                    w.add_dir(dir);
                                }
                            }
                        }
                    }
                    if meta {
                        this.reload(cx);
                    } else if work {
                        this.refresh_status(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    /// Cheap refresh: only the working-tree status. Falls back to a full
    /// reload when the WIP row has to appear or disappear.
    pub(super) fn refresh_status(&mut self, cx: &mut Context<Self>) {
        let path = self.path.clone();
        self._status_task = Some(cx.spawn(async move |this, cx| {
            let status = cx.background_executor().spawn(async move { git::status(&path) }).await;
            this.update(cx, |this, cx| {
                let Ok(status) = status else { return };
                let dirty = !status.unstaged.is_empty() || !status.staged.is_empty() || status.in_progress.is_some();
                let had_wip = this.data.as_ref().is_some_and(|d| d.has_wip);
                if (dirty && !wip_in_sidebar()) != had_wip {
                    this.reload(cx);
                    return;
                }
                if this.status.unstaged != status.unstaged
                    || this.status.staged != status.staged
                    || this.status.in_progress != status.in_progress
                {
                    this.status = status;
                    this.apply_selection_rules();
                    this.refresh_file_view(cx);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    fn apply_selection_rules(&mut self) {
        let dirty = self.wip_dirty();
        let shown = self.show_wip();
        match self.selection {
            Selection::None if dirty => self.selection = Selection::Wip,
            Selection::Wip if !shown => self.selection = Selection::None,
            _ => {}
        }
    }

    pub fn title(&self) -> String {
        self.data
            .as_ref()
            .map(|d| d.name.clone())
            .unwrap_or_else(|| self.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())
    }

    pub fn has_changes(&self) -> bool {
        !self.status.unstaged.is_empty() || !self.status.staged.is_empty()
    }

    /// There is something in the working copy: changes or a stopped merge,
    /// rebase, cherry-pick or revert.
    pub fn wip_dirty(&self) -> bool {
        self.has_changes() || self.status.in_progress.is_some()
    }

    /// The working copy can be selected: it has something, or it lives in
    /// the sidebar, where it is always shown.
    pub fn show_wip(&self) -> bool {
        wip_in_sidebar() || self.wip_dirty()
    }

    // ---- loading ------------------------------------------------------------

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let path = self.path.clone();
        let show_all = self.show_all;
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let status = git::status(&path).unwrap_or_default();
                    let dirty = !status.unstaged.is_empty() || !status.staged.is_empty() || status.in_progress.is_some();
                    // the graph's WIP row, unless the working copy is in the sidebar
                    (git::load(&path, show_all, dirty && !wip_in_sidebar()), status)
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    (Ok(data), status) => {
                        this.data = Some(Arc::new(data));
                        this.status = status;
                        this.error = None;
                        if !this.search.read(cx).text().trim().is_empty() {
                            this.update_search(cx);
                        }
                        this.apply_selection_rules();
                        this.refresh_file_view(cx);
                        this.refresh_prs(false, cx);
                    }
                    (Err(e), _) => this.error = Some(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    pub(super) fn select(&mut self, sel: Selection, cx: &mut Context<Self>) {
        self.selection = sel;
        self.pull_menu = false;
        match sel {
            Selection::None | Selection::Wip => self.detail = None,
            Selection::Commit(oid) => {
                if self.detail.as_ref().map(|d| d.oid) != Some(oid) {
                    let path = self.path.clone();
                    self._detail_task = Some(cx.spawn(async move |this, cx| {
                        let res = cx.background_executor().spawn(async move { git::commit_detail(&path, oid) }).await;
                        this.update(cx, |this, cx| {
                            match res {
                                Ok(d) => this.detail = Some(d),
                                Err(e) => this.toast = Some((true, e.to_string())),
                            }
                            cx.notify();
                        })
                        .ok();
                    }));
                }
            }
        }
        cx.notify();
    }

    /// Recompute the search hits: summary, author and SHA right away;
    /// changed paths / content (`git log -S`) in the background when those
    /// options are on.
    pub(super) fn update_search(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().trim().to_string();
        let Some(data) = self.data.clone() else { return };
        let q = query.to_lowercase();
        let local: std::collections::HashSet<Oid> = if q.is_empty() {
            Default::default()
        } else {
            data.commits
                .iter()
                .filter(|c| c.summary.to_lowercase().contains(&q) || c.author.to_lowercase().contains(&q) || c.oid.to_string().starts_with(&q))
                .map(|c| c.oid)
                .collect()
        };
        self.apply_search(local.clone(), &data);
        self._search_task = None;
        self.searching = false;
        if !q.is_empty() && (self.search_paths || self.search_content) {
            let (path, paths, content, all) = (self.path.clone(), self.search_paths, self.search_content, self.show_all);
            self.searching = true;
            self._search_task = Some(cx.spawn(async move |this, cx| {
                // wait until typing pauses
                cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
                let res = cx.background_executor().spawn(async move { git::ops::search_log(&path, &query, paths, content, all) }).await;
                this.update(cx, |this, cx| {
                    this.searching = false;
                    let mut set = local;
                    match res {
                        Ok(shas) => set.extend(shas.iter().filter_map(|s| Oid::from_str(s).ok())),
                        Err(e) => this.toast = Some((true, e.to_string())),
                    }
                    if let Some(data) = this.data.clone() {
                        this.apply_search(set, &data);
                    }
                    cx.notify();
                })
                .ok();
            }));
        }
        cx.notify();
    }

    fn apply_search(&mut self, set: std::collections::HashSet<Oid>, data: &RepoData) {
        self.search_hits = data.commits.iter().enumerate().filter(|(_, c)| set.contains(&c.oid)).map(|(i, _)| i).collect();
        self.search_set = set;
        // keep the cursor on the selected commit if it's still a hit
        self.search_cursor = match self.selection {
            Selection::Commit(oid) => self.search_hits.iter().position(|&i| data.commits[i].oid == oid),
            _ => None,
        };
    }

    /// Enter / ↓: next hit, ↑: previous hit (wrapping).
    pub(super) fn search_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let n = self.search_hits.len();
        if n == 0 {
            return;
        }
        let next = match (self.search_cursor, forward) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(c), true) => (c + 1) % n,
            (Some(c), false) => (c + n - 1) % n,
        };
        self.search_cursor = Some(next);
        let Some(data) = self.data.clone() else { return };
        let oid = data.commits[self.search_hits[next]].oid;
        self.jump_to_commit(oid, cx);
        self.search_cursor = Some(next);
    }

    /// Select a commit and scroll the graph to it (if it's in the list).
    pub(super) fn jump_to_commit(&mut self, oid: Oid, cx: &mut Context<Self>) {
        self.close_file(cx);
        self.select(Selection::Commit(oid), cx);
        if let Some(data) = self.data.as_ref() {
            if let Some(ix) = data.commits.iter().position(|c| c.oid == oid) {
                self.scroll.scroll_to_item(ix + data.has_wip as usize, gpui::ScrollStrategy::Center);
            }
        }
    }

    /// Run a git command in the background, then reload.
    pub(super) fn run_op(
        &mut self,
        label: &'static str,
        f: impl FnOnce(&Path) -> anyhow::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(label);
        self.toast = None;
        let path = self.path.clone();
        let sink = self.progress.clone();
        cx.notify();
        // repaint the status bar while git reports progress
        cx.spawn(async move |this, cx| {
            let mut last = None;
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(120)).await;
                let Ok(busy) = this.update(cx, |this, cx| {
                    let now = this.progress.lock().unwrap().clone();
                    if now != last {
                        last = now;
                        cx.notify();
                    }
                    this.busy.is_some()
                }) else {
                    break;
                };
                if !busy {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let res = git::ops::progress::with(&sink, || f(&path));
                    // stopped with conflicts? (merge, pull, rebase, cherry-pick, stash pop …)
                    let stopped = res.is_err() && git::status(&path).is_ok_and(|s| s.unstaged.iter().any(|f| f.kind == 'C'));
                    (res, stopped)
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = None;
                let (res, stopped) = res;
                this.toast = Some(match res {
                    Ok(()) => (false, format!("{label}: done")),
                    Err(_) if stopped => (true, format!("{label}: conflicts – resolve them in the working copy")),
                    Err(e) => (true, e.to_string()),
                });
                if stopped {
                    this.selection = Selection::Wip;
                    this.detail = None;
                }
                if let Some(p) = this.pending_open.take() {
                    if matches!(this.toast, Some((false, _))) && p.exists() {
                        cx.emit(RepoViewEvent::OpenRepo(p));
                    }
                }
                this.reload(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Undo / redo the last reflog step. Steps that take several commits
    /// off the branch (merges, rebases, pulls …) ask first.
    pub(super) fn undo(&mut self, redo: bool, cx: &mut Context<Self>) {
        let Some(state) = self.data.as_ref().map(|d| d.undo.clone()) else { return };
        let Some(step) = (if redo { state.redo } else { state.undo }) else { return };
        let label: &'static str = if redo { "Redo" } else { "Undo" };
        let branch = self.data.as_ref().and_then(|d| d.head_branch.clone()).unwrap_or_else(|| "HEAD".into());
        let run = move |this: &mut Self, cx: &mut Context<Self>| {
            this.run_op(label, move |p| git::ops::undo_step(p, &step, redo), cx)
        };
        let s = if redo { None } else { self.data.as_ref().and_then(|d| d.undo.undo.clone()) };
        match s {
            Some(st) if st.commits > 1 || st.kind == git::StepKind::Rebase => {
                let n = st.commits;
                self.confirm(
                    format!("Undo {}?", st.what),
                    format!(
                        "{branch} moves back to {}{}. Uncommitted changes are kept; Redo brings it back.",
                        &st.old.to_string()[..7],
                        if n > 0 { format!(" and {n} {} leave it", if n == 1 { "commit" } else { "commits" }) } else { String::new() }
                    ),
                    "Undo",
                    run,
                    cx,
                );
            }
            _ => run(self, cx),
        }
    }

    pub(super) fn commit(&mut self, cx: &mut Context<Self>) {
        let summary = self.summary.read(cx).text().trim().to_string();
        let body = self.body.read(cx).text().to_string();
        if summary.is_empty() || (self.status.staged.is_empty() && !self.amend) {
            return;
        }
        let amend = self.amend;
        self.summary.update(cx, |i, cx| i.set_text("", cx));
        self.body.update(cx, |i, cx| i.set_text("", cx));
        self.amend = false;
        self.run_op("Commit", move |p| git::ops::commit(p, &summary, &body, amend), cx);
    }

    pub(super) fn toggle_amend(&mut self, cx: &mut Context<Self>) {
        self.amend = !self.amend;
        if self.amend && self.summary.read(cx).text().is_empty() {
            if let Ok((s, b)) = git::ops::last_commit_message(&self.path) {
                self.summary.update(cx, |i, cx| i.set_text(s, cx));
                self.body.update(cx, |i, cx| i.set_text(b, cx));
            }
        }
        cx.notify();
    }

    /// The primary remote for the profile menu: (title "GitHub · origin",
    /// connected account, URL, web page of the repository).
    pub fn connection(&self) -> Option<(String, Option<String>, String, Option<String>)> {
        let r = self.data.as_ref()?.primary_remote()?;
        let account = crate::accounts::remote_host(&r.url).and_then(|h| crate::accounts::account_for_host(&h));
        Some((format!("{} · {}", r.host.label(), r.name), account, r.url.clone(), self.remote_web_url()))
    }

    fn remote_web_url(&self) -> Option<String> {
        let url = self.data.as_ref()?.primary_remote()?.url.clone();
        let url = url.trim_end_matches(".git").to_string();
        if let Some(rest) = url.strip_prefix("git@") {
            let (host, path) = rest.split_once(':')?;
            return Some(format!("https://{host}/{path}"));
        }
        if let Some(rest) = url.strip_prefix("ssh://git@") {
            return Some(format!("https://{}", rest.replacen(':', "/", 1)));
        }
        url.starts_with("http").then_some(url)
    }

    // ---- toolbar -------------------------------------------------------------

    fn tool_button(
        &self,
        id: &'static str,
        ic: Icon,
        label: &'static str,
        enabled: bool,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let t = theme();
        let fg = if enabled { t.on_surface_variant } else { t.outline_variant };
        div()
            .id(id)
            .h(px(40.))
            .min_w(px(44.))
            .px(px(6.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(2.))
            .rounded(theme::RADIUS)
            .text_size(px(10.5))
            .line_height(px(12.))
            .text_color(fg)
            .when(enabled, |s| {
                s.cursor_pointer()
                    .hover(|s| s.bg(t.hover))
                    .active(|s| s.bg(t.pressed))
                    .on_click(cx.listener(move |this, _, window, cx| f(this, window, cx)))
            })
            .child(icon(ic, px(16.), fg))
            .child(label)
    }

    fn render_toolbar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let data = self.data.clone();
        let branch = data
            .as_ref()
            .and_then(|d| d.head_branch.clone())
            .unwrap_or_else(|| "HEAD (detached)".into());
        let ahead = data.as_ref().map(|d| d.ahead).unwrap_or(0);
        let has_stash = data.as_ref().is_some_and(|d| !d.stashes.is_empty());
        let user = data.as_ref().and_then(|d| d.user_name.clone()).map(|n| git::initials(&n));
        let busy = self.busy.is_some();
        let mode = self.pull_mode;
        let has_query = !self.search.read(cx).text().trim().is_empty();
        let searching_now = self.searching;
        let hits = self.search_hits.len();
        let cursor = self.search_cursor;

        let crumb = |label: &'static str, value: String, ic: Option<Icon>| {
            div()
                .h(px(30.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(theme::RADIUS_FULL)
                .child(div().text_size(px(10.5)).text_color(t.outline).child(label))
                .when_some(ic, |s, ic| s.child(icon(ic, px(13.), t.primary)))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(value))
        };

        // Pull split button with dropdown
        let pull_icon = if mode == PullMode::Fetch { Icon::Fetch } else { Icon::Pull };
        let pull_fg = if busy { t.outline_variant } else { t.on_surface_variant };
        let pull = div()
            .relative()
            .flex()
            .items_center()
            .child(
                div()
                    .id("pull-main")
                    .h(px(40.))
                    .min_w(px(44.))
                    .pl(px(6.))
                    .pr(px(4.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(2.))
                    .rounded_l(theme::RADIUS)
                    .text_size(px(10.5))
                    .line_height(px(12.))
                    .text_color(pull_fg)
                    .when(!busy, |s| {
                        s.cursor_pointer().hover(|s| s.bg(t.hover)).on_click(cx.listener(move |this, _, _, cx| {
                            let m = this.pull_mode;
                            this.run_op(if m == PullMode::Fetch { "Fetch" } else { "Pull" }, move |p| git::ops::pull(p, m), cx);
                        }))
                    })
                    .tooltip(if mode == PullMode::Fetch {
                        tip("Fetch", keys("⌘⇧F", "Ctrl+F"))
                    } else {
                        tip(mode.label(), keys("⌘⇧P", "Ctrl+P"))
                    })
                    .child(icon(pull_icon, px(16.), pull_fg))
                    .child(mode.short()),
            )
            .child(
                div()
                    .id("pull-chevron")
                    .w(px(14.))
                    .h(px(40.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_r(theme::RADIUS)
                    .cursor_pointer()
                    .when(self.pull_menu, |s| s.bg(t.pressed))
                    .hover(|s| s.bg(t.hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pull_menu = !this.pull_menu;
                        cx.notify();
                    }))
                    .tooltip(super::overlay::tooltip("Fetch & pull options"))
                    .child(icon(Icon::ChevronDown, px(10.), t.on_surface_variant)),
            )
            .when(self.pull_menu, |s| {
                let items: Vec<AnyElement> = PullMode::ALL
                    .iter()
                    .map(|m| {
                        let m = *m;
                        let active = m == mode;
                        div()
                            .id(m.label())
                            .h(px(38.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .cursor_pointer()
                            .when(active, |s| s.bg(t.selected.opacity(0.7)))
                            .hover(|s| s.bg(t.hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pull_mode = m;
                                this.pull_menu = false;
                                cx.notify();
                            }))
                            .child(div().w(px(16.)).when(active, |s| s.child(icon(Icon::Check, px(14.), t.primary))))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(div().font_weight(FontWeight::MEDIUM).child(m.label()))
                                    .child(div().text_size(px(10.5)).line_height(px(13.)).text_color(t.outline).child(m.hint())),
                            )
                            .into_any_element()
                    })
                    .collect();
                s.child(div().absolute().top(px(42.)).left(px(0.)).child(deferred(
                    anchored().anchor(Anchor::TopLeft).snap_to_window().child(
                        div()
                            .id("pull-menu")
                            .occlude()
                            .w(px(260.))
                            .py(px(6.))
                            .rounded(theme::RADIUS)
                            .bg(t.surface_high)
                            .shadow_lg()
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                this.pull_menu = false;
                                cx.notify();
                            }))
                            .children(items),
                    ),
                ).with_priority(1)))
            });

        let push = self
            .tool_button("push", Icon::Push, "Push", !busy, cx, |this, _, cx| this.run_op("Push", git::ops::push, cx))
            .tooltip(tip("Push", keys("⌘⇧U", "Ctrl+U")))
            .relative()
            .when(ahead > 0, |s| {
                s.child(
                    div()
                        .absolute()
                        .top(px(3.))
                        .right(px(4.))
                        .min_w(px(14.))
                        .h(px(14.))
                        .px(px(4.))
                        .rounded(px(7.))
                        .bg(t.primary)
                        .text_color(t.on_primary)
                        .text_size(px(9.5))
                        .font_weight(FontWeight::BOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(ahead.to_string()),
                )
            });

        let branch_btn = div()
            .relative()
            .child(self.tool_button("branch", Icon::Branch, "Branch", !busy, cx, |this, window, cx| {
                this.branch_popover = !this.branch_popover;
                if this.branch_popover {
                    window.focus(&this.branch_input.read(cx).focus_handle(cx), cx);
                }
                cx.notify();
            }).tooltip(tip("New branch", keys("⌘B", "Ctrl+B"))))
            .when(self.branch_popover, |s| {
                s.child(div().absolute().top(px(42.)).left(px(0.)).child(deferred(
                    anchored().anchor(Anchor::TopLeft).snap_to_window().child(
                        div()
                            .id("branch-pop")
                            .occlude()
                            .w(px(280.))
                            .p(px(12.))
                            .rounded(theme::RADIUS)
                            .bg(t.surface_high)
                            .shadow_lg()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                this.branch_popover = false;
                                cx.notify();
                            }))
                            .child(div().font_weight(FontWeight::BOLD).child(format!("New branch from {branch}")))
                            .child(
                                div()
                                    .h(px(32.))
                                    .px(px(10.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.))
                                    .border_2()
                                    .border_color(t.primary)
                                    .child(self.branch_input.clone()),
                            )
                            .child(div().text_size(theme::text_sm()).text_color(t.outline).child("Enter creates the branch and switches to it")),
                    ),
                ).with_priority(1)))
            });

        let divider = || div().w(px(1.)).h(px(24.)).mx(px(6.)).bg(t.outline_variant.opacity(0.5));

        div()
            .h(theme::TOOLBAR_H)
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .bg(theme::pane(t.surface_container))
            .border_b_1()
            .border_color(t.outline_variant.opacity(0.5))
            .child(crumb("Repository", self.title(), None))
            .child(div().text_color(t.outline_variant).child("/"))
            .child(crumb("Branch", branch.clone(), Some(Icon::Branch)))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child({
                        let step = data.as_ref().and_then(|d| d.undo.undo.clone());
                        let tip_text = step.as_ref().map(|s| format!("Undo {}", s.what)).unwrap_or_else(|| "Nothing to undo".into());
                        self.tool_button("undo", Icon::Undo, "Undo", !busy && step.is_some(), cx, |this, _, cx| this.undo(false, cx))
                            .tooltip(super::overlay::tooltip(tip_text))
                    })
                    .child({
                        let step = data.as_ref().and_then(|d| d.undo.redo.clone());
                        let tip_text = step.as_ref().map(|s| format!("Redo {}", s.what)).unwrap_or_else(|| "Nothing to redo".into());
                        self.tool_button("redo", Icon::Redo, "Redo", !busy && step.is_some(), cx, |this, _, cx| this.undo(true, cx))
                            .tooltip(super::overlay::tooltip(tip_text))
                    })
                    .child(divider())
                    .child(pull)
                    .child(push)
                    .child(divider())
                    .child(branch_btn)
                    .child(self.tool_button("stash", Icon::StashPush, "Stash", !busy && self.has_changes(), cx, |this, _, cx| {
                        this.ask_stash(cx)
                    }).tooltip(tip("Stash changes …", keys("⌘⇧S", "Ctrl+S"))))
                    .child(self.tool_button("pop", Icon::StashPop, "Pop", !busy && has_stash, cx, |this, _, cx| {
                        this.run_op("Stash Pop", git::ops::stash_pop, cx)
                    }).tooltip(tip("Apply latest stash", keys("⌥⌘⇧S", "Ctrl+Shift+S")))),
            )
            .child(div().flex_1())
            .child(
                div()
                    .h(px(30.))
                    .w(px(300.))
                    .pl(px(12.))
                    .pr(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(theme::RADIUS_FULL)
                    .bg(t.surface_high)
                    .child(icon(Icon::Search, px(14.), t.on_surface_variant))
                    .child(div().flex_1().min_w_0().overflow_hidden().child(self.search.clone()))
                    .when(searching_now || has_query, |s| {
                        s.child(
                            div()
                                .flex_none()
                                .text_size(theme::text_xs())
                                .text_color(t.outline)
                                .child(if searching_now {
                                    "…".to_string()
                                } else {
                                    match cursor {
                                        Some(c) => format!("{} / {hits}", c + 1),
                                        None => format!("{hits}"),
                                    }
                                }),
                        )
                        .child(search_btn("search-prev", Icon::ChevronUp, hits > 0, "Previous match", cx.listener(|this, _, _, cx| this.search_step(false, cx))))
                        .child(search_btn("search-next", Icon::ChevronDown, hits > 0, "Next match   Enter", cx.listener(|this, _, _, cx| this.search_step(true, cx))))
                    })
                    .child(
                        search_toggle("search-paths", Icon::File, self.search_paths, "Also search changed file paths", cx.listener(|this, _, _, cx| {
                            this.search_paths = !this.search_paths;
                            this.update_search(cx);
                        })),
                    )
                    .child(
                        search_toggle("search-content", Icon::Code, self.search_content, "Also search added / removed code (git log -S)", cx.listener(|this, _, _, cx| {
                            this.search_content = !this.search_content;
                            this.update_search(cx);
                        })),
                    ),
            )
            .child({
                let me = cx.entity().downgrade();
                div().ml(px(6.)).child(super::accounts_ui::profile_button(user, cx, move |at, _, cx| {
                    me.update(cx, |_, cx| cx.emit(RepoViewEvent::OpenAccounts(at))).ok();
                }))
            })
    }

    /// The running operation with its progress, if any.
    fn render_busy(&self) -> Option<gpui::Div> {
        let t = theme();
        let b = self.busy?;
        let p = self.progress.lock().unwrap().clone();
        Some(match p {
            Some(p) => {
                let pct = p.percent.unwrap_or(0);
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(t.primary)
                    .child(format!("{b} · {} {pct}%", p.phase))
                    .child(
                        div()
                            .w(px(90.))
                            .h(px(4.))
                            .rounded(px(2.))
                            .bg(t.surface_highest)
                            .child(div().h_full().rounded(px(2.)).bg(t.primary).w(px(90. * pct as f32 / 100.))),
                    )
                    .when(!p.detail.is_empty(), |s| s.child(div().text_color(t.outline).child(p.detail.clone())))
            }
            None => div().text_color(t.primary).child(format!("{b} …")),
        })
    }

    /// The last result; an error opens its details on click.
    fn render_toast(&self, cx: &mut Context<Self>) -> Option<gpui::Stateful<gpui::Div>> {
        let t = theme();
        let (err, msg) = self.toast.clone()?;
        Some(
            div()
                .id("toast")
                .max_w(px(520.))
                .truncate()
                .text_color(if err { t.error } else { t.added })
                .when(err, |s| {
                    let full = msg.clone();
                    s.cursor_pointer()
                        .hover(|s| s.underline())
                        .tooltip(super::overlay::tooltip("Show details"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.error_detail = Some(full.clone());
                            cx.notify();
                        }))
                })
                .child(if err { super::overlay::error_summary(&msg) } else { msg.lines().next().unwrap_or("").to_string() }),
        )
    }

    /// Status messages as a snackbar floating above the status bar (setting).
    /// Success messages go away by themselves, errors stay until closed.
    fn render_snackbar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !snackbar() {
            return None;
        }
        if self.toast != self.snack_seen {
            self.snack_seen = self.toast.clone();
            self.snack_closed = false;
            if let Some((false, _)) = self.toast {
                let shown = self.toast.clone();
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SNACK_DONE_AFTER).await;
                    this.update(cx, |this, cx| {
                        if this.snack_seen == shown {
                            this.snack_closed = true;
                            cx.notify();
                        }
                    })
                    .ok();
                })
                .detach();
            }
        }
        let busy = self.render_busy();
        let toast = if self.snack_closed || busy.is_some() { None } else { self.render_toast(cx) };
        if busy.is_none() && toast.is_none() {
            return None;
        }
        let t = theme();
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(36.))
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("snackbar")
                        .occlude()
                        .min_w(px(280.))
                        .max_w(px(640.))
                        .min_h(px(40.))
                        .pl(px(16.))
                        .pr(px(if toast.is_some() { 6. } else { 16. }))
                        .py(px(6.))
                        .rounded(px(8.))
                        .bg(t.surface_highest)
                        .border_1()
                        .border_color(t.outline_variant.opacity(0.5))
                        .shadow_lg()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .text_size(theme::text_sm())
                        .children(busy)
                        .when_some(toast, |s, toast| {
                            s.child(div().flex_1().min_w_0().child(toast)).child(super::components::icon_button(
                                "snackbar-close",
                                Icon::Close,
                                px(26.),
                                cx.listener(|this, _, _, cx| {
                                    this.snack_closed = true;
                                    cx.notify();
                                }),
                            ))
                        }),
                )
                .into_any_element(),
        )
    }

    fn render_statusbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let d = self.data.as_ref();
        let branch = d.and_then(|d| d.head_branch.clone()).unwrap_or_else(|| "detached".into());
        let (ahead, behind) = d.map(|d| (d.ahead, d.behind)).unwrap_or((0, 0));
        let remote = d.and_then(|d| d.primary_remote().map(|r| format!("{} · {}", r.name, r.url)));
        let subs = d.map(|d| (d.submodules.len(), d.submodules.iter().filter(|s| s.dirty).count()));

        div()
            .h(px(24.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(14.))
            .px(px(12.))
            .bg(theme::pane(t.surface_lowest))
            .border_t_1()
            .border_color(t.outline_variant.opacity(0.5))
            .text_size(theme::text_sm())
            .text_color(t.on_surface_variant)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(icon(Icon::Branch, px(12.), t.primary))
                    .child(branch)
                    .child(div().text_color(t.primary).child(format!("↑{ahead}")))
                    .child(div().text_color(if behind > 0 { t.modified } else { t.outline }).child(format!("↓{behind}"))),
            )
            .when_some(remote, |s, r| s.child(div().text_color(t.outline).truncate().child(r)))
            .child(div().flex_1())
            .when(!snackbar(), |s| s.children(self.render_busy()).children(self.render_toast(cx)))
            .when(d.is_some_and(|d| d.lfs), |s| {
                s.child(
                    div()
                        .id("lfs-chip")
                        .h(px(16.))
                        .px(px(6.))
                        .rounded(px(8.))
                        .bg(t.surface_high)
                        .text_size(theme::text_xs())
                        .font_weight(FontWeight::BOLD)
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(t.surface_highest))
                        .tooltip(super::overlay::tooltip("Git LFS repository – click to pull LFS objects"))
                        .on_click(cx.listener(|this, _, _, cx| this.run_op("LFS pull", git::ops::lfs_pull, cx)))
                        .child("LFS"),
                )
            })
            .when_some(subs.filter(|(n, _)| *n > 0), |s, (n, dirty)| {
                s.child(div().text_color(t.outline).child(format!("{n} submodules · {dirty} modified")))
            })
            .children(super::updater_ui::chip(cx))
            .child(div().text_color(t.outline).child(concat!("GitGud ", env!("CARGO_PKG_VERSION"))))
    }
}

impl Render for RepoView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        let body: AnyElement = if let Some(err) = self.error.clone() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .bg(theme::pane(t.surface))
                .text_color(t.error)
                .child(icon(Icon::Warning, px(16.), t.error))
                .child(err)
                .child(
                    button("retry", "Reload")
                        .kind(ButtonKind::Outlined)
                        .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                )
                .into_any_element()
        } else {
            self.save_cols_after_drag(cx);
            let left = if self.file_view.is_some() { self.render_file_history(cx).into_any_element() } else { self.render_sidebar(cx).into_any_element() };
            let pr = self.pr_view.as_ref().map(|(v, _)| v.clone());
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .on_drag_move(cx.listener(|this, ev: &gpui::DragMoveEvent<super::sidebar::DraggedSidebar>, _, cx| {
                    let x = f32::from(ev.event.position.x - ev.bounds.origin.x);
                    this.resize_sidebar(x, f32::from(ev.bounds.size.width), cx);
                }))
                .on_drag_move(cx.listener(|this, ev: &gpui::DragMoveEvent<super::panel::DraggedPanel>, _, cx| {
                    let x = f32::from(ev.event.position.x - ev.bounds.origin.x);
                    this.resize_panel(x, f32::from(ev.bounds.size.width), cx);
                }))
                .child(self.with_sidebar_grip(left, cx))
                .map(|el| match pr {
                    // a pull request gets the centre and the panel's room
                    Some(pr) => el.child(pr),
                    None => el
                        .child(if self.file_view.is_some() { self.render_file_view(cx).into_any_element() } else { self.render_graph(cx).into_any_element() })
                        .child(self.render_panel(cx)),
                })
                .into_any_element()
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .key_context("RepoView")
            .track_focus(&self.focus_handle)
            // A click anywhere keeps keyboard shortcuts alive: if the click
            // didn't focus something inside (a text field), focus the tab.
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, window, cx| {
                if !this.focus_handle.contains_focused(window, cx) {
                    window.focus(&this.focus_handle, cx);
                }
            }))
            .on_action(cx.listener(Self::on_refresh))
            .on_action(cx.listener(Self::on_show_working_copy))
            .on_action(cx.listener(Self::on_show_history))
            .on_action(cx.listener(Self::on_show_stashes))
            .on_action(cx.listener(Self::on_show_head))
            .on_action(cx.listener(Self::on_activate_commit))
            .on_action(cx.listener(Self::on_confirm_commit))
            .on_action(cx.listener(Self::on_toggle_stage_file))
            .on_action(cx.listener(Self::on_stage_all))
            .on_action(cx.listener(Self::on_unstage_all))
            .on_action(cx.listener(Self::on_save_stash))
            .on_action(cx.listener(Self::on_apply_stash))
            .on_action(cx.listener(Self::on_discard_file))
            .on_action(cx.listener(Self::on_fetch))
            .on_action(cx.listener(Self::on_pull))
            .on_action(cx.listener(Self::on_push))
            .on_action(cx.listener(Self::on_copy_sha))
            .on_action(cx.listener(Self::on_new_branch))
            .on_action(cx.listener(Self::on_dismiss))
            .on_action(cx.listener(Self::on_select_prev))
            .on_action(cx.listener(Self::on_branch_prev))
            .on_action(cx.listener(Self::on_branch_next))
            .on_action(cx.listener(Self::on_select_next))
            .on_action(cx.listener(Self::on_select_first))
            .on_action(cx.listener(Self::on_select_last))
            .on_action(cx.listener(Self::on_open_selected))
            .child(self.render_toolbar(cx))
            .child(body)
            .child(self.render_statusbar(cx))
            .children(self.render_snackbar(cx))
            .children(self.render_context_menu(cx))
            .children(self.render_rebase(window, cx))
            .children(self.render_prompt(window, cx))
            .children(self.render_error_detail(window, cx))
            .children(self.render_confirm(window, cx))
    }
}

impl gpui::Focusable for RepoView {
    fn focus_handle(&self, _: &gpui::App) -> gpui::FocusHandle {
        self.focus_handle.clone()
    }
}

fn search_btn(
    id: &'static str,
    ic: Icon,
    enabled: bool,
    tip_text: &'static str,
    f: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let t = theme();
    let fg = if enabled { t.on_surface_variant } else { t.outline_variant };
    div()
        .id(id)
        .size(px(20.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(10.))
        .when(enabled, |s| s.cursor_pointer().hover(|s| s.bg(t.hover)).on_click(f))
        .tooltip(super::overlay::tooltip(tip_text))
        .child(icon(ic, px(13.), fg))
}

fn search_toggle(
    id: &'static str,
    ic: Icon,
    on: bool,
    tip_text: &'static str,
    f: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let t = theme();
    let fg = if on { t.primary } else { t.outline };
    div()
        .id(id)
        .size(px(20.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(10.))
        .cursor_pointer()
        .when(on, |s| s.bg(t.primary.opacity(0.18)))
        .when(!on, |s| s.hover(|s| s.bg(t.hover)))
        .on_click(f)
        .tooltip(super::overlay::tooltip(tip_text))
        .child(icon(ic, px(12.), fg))
}

/// "Push  Ctrl+U"
fn tip(label: &str, keys: &str) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static {
    super::overlay::tooltip(format!("{label}   {keys}"))
}

use super::overlay::keys;
