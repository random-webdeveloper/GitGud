//! Keyboard shortcuts, following Git Tower's layout
//! (https://www.git-tower.com/help/faq-and-tips/keyboard-shortcuts):
//! the Mac bindings on macOS, the Windows bindings on Linux and Windows.
//!
//! Two key contexts:
//! - `RepoView`: the whole tab. Modifier shortcuts work even while typing.
//! - `RepoList`: the centre column (graph / file view). Single-key
//!   shortcuts (Space, Delete, Ctrl+C) only fire here, never in a text field.
//! - `Sidebar`: the branch list after a branch was clicked; Up / Down show
//!   the previous / next branch in the graph.

use gpui::{App, Context, KeyBinding, ScrollStrategy, Window, actions};

use super::repo_view::{RepoView, Selection};
use crate::git::{self, diff::FileSource, ops::PullMode};

actions!(
    gitgud,
    [
        Refresh,
        ShowWorkingCopy,
        ShowHistory,
        ShowStashes,
        ShowHead,
        ActivateCommit,
        ConfirmCommit,
        ToggleStageFile,
        StageAll,
        UnstageAll,
        SaveStash,
        ApplyStash,
        DiscardFile,
        Fetch,
        Pull,
        Push,
        CopySha,
        NewBranch,
        Dismiss,
        SelectPrev,
        SelectNext,
        SelectFirst,
        SelectLast,
        OpenSelected,
        BranchPrev,
        BranchNext,
    ]
);

/// (key, action, context) for every shortcut; shown in the README too.
pub fn bind_keys(cx: &mut App) {
    const TAB: Option<&str> = Some("RepoView");
    const LIST: Option<&str> = Some("RepoList");
    if cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("cmd-r", Refresh, TAB),
            KeyBinding::new("cmd-1", ShowWorkingCopy, TAB),
            KeyBinding::new("cmd-2", ShowHistory, TAB),
            KeyBinding::new("cmd-3", ShowStashes, TAB),
            KeyBinding::new("cmd-0", ShowHead, TAB),
            KeyBinding::new("cmd-shift-c", ActivateCommit, TAB),
            KeyBinding::new("cmd-enter", ConfirmCommit, TAB),
            KeyBinding::new("cmd-shift-e", StageAll, TAB),
            KeyBinding::new("cmd-alt-shift-e", UnstageAll, TAB),
            KeyBinding::new("cmd-shift-s", SaveStash, TAB),
            KeyBinding::new("cmd-alt-shift-s", ApplyStash, TAB),
            KeyBinding::new("cmd-shift-f", Fetch, TAB),
            KeyBinding::new("cmd-shift-p", Pull, TAB),
            KeyBinding::new("cmd-shift-u", Push, TAB),
            KeyBinding::new("cmd-b", NewBranch, TAB),
            KeyBinding::new("escape", Dismiss, TAB),
            KeyBinding::new("escape", Dismiss, Some("Settings")),
            KeyBinding::new("escape", Dismiss, Some("Dialog")),
            KeyBinding::new("space", ToggleStageFile, LIST),
            KeyBinding::new("cmd-shift-backspace", DiscardFile, LIST),
            KeyBinding::new("cmd-c", CopySha, LIST),
            KeyBinding::new("up", SelectPrev, LIST),
            KeyBinding::new("down", SelectNext, LIST),
            KeyBinding::new("home", SelectFirst, LIST),
            KeyBinding::new("end", SelectLast, LIST),
            KeyBinding::new("enter", OpenSelected, LIST),
            KeyBinding::new("up", BranchPrev, Some("Sidebar")),
            KeyBinding::new("down", BranchNext, Some("Sidebar")),
        ]);
    } else {
        cx.bind_keys([
            KeyBinding::new("f5", Refresh, TAB),
            KeyBinding::new("ctrl-1", ShowWorkingCopy, TAB),
            KeyBinding::new("ctrl-2", ShowHistory, TAB),
            KeyBinding::new("ctrl-3", ShowStashes, TAB),
            KeyBinding::new("ctrl-0", ShowHead, TAB),
            KeyBinding::new("ctrl-shift-c", ActivateCommit, TAB),
            KeyBinding::new("ctrl-enter", ConfirmCommit, TAB),
            KeyBinding::new("ctrl-shift-a", StageAll, TAB),
            // Tower for Windows has no unstage-all key; mirror Mac's extra Alt
            KeyBinding::new("ctrl-alt-shift-a", UnstageAll, TAB),
            KeyBinding::new("ctrl-s", SaveStash, TAB),
            KeyBinding::new("ctrl-shift-s", ApplyStash, TAB),
            KeyBinding::new("ctrl-f", Fetch, TAB),
            KeyBinding::new("ctrl-p", Pull, TAB),
            KeyBinding::new("ctrl-u", Push, TAB),
            KeyBinding::new("ctrl-b", NewBranch, TAB),
            KeyBinding::new("escape", Dismiss, TAB),
            KeyBinding::new("escape", Dismiss, Some("Settings")),
            KeyBinding::new("escape", Dismiss, Some("Dialog")),
            KeyBinding::new("space", ToggleStageFile, LIST),
            KeyBinding::new("delete", DiscardFile, LIST),
            KeyBinding::new("ctrl-c", CopySha, LIST),
            KeyBinding::new("up", SelectPrev, LIST),
            KeyBinding::new("down", SelectNext, LIST),
            KeyBinding::new("home", SelectFirst, LIST),
            KeyBinding::new("end", SelectLast, LIST),
            KeyBinding::new("enter", OpenSelected, LIST),
            KeyBinding::new("up", BranchPrev, Some("Sidebar")),
            KeyBinding::new("down", BranchNext, Some("Sidebar")),
        ]);
    }
}

impl RepoView {
    pub(super) fn on_refresh(&mut self, _: &Refresh, _: &mut Window, cx: &mut Context<Self>) {
        self.reload(cx);
        self.refresh_prs(true, cx);
    }

    pub(super) fn on_show_working_copy(&mut self, _: &ShowWorkingCopy, window: &mut Window, cx: &mut Context<Self>) {
        self.close_file(cx);
        let sel = if self.show_wip() { Selection::Wip } else { Selection::None };
        self.select(sel, cx);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        window.focus(&self.list_focus, cx);
    }

    pub(super) fn on_show_history(&mut self, _: &ShowHistory, window: &mut Window, cx: &mut Context<Self>) {
        self.close_file(cx);
        window.focus(&self.list_focus, cx);
    }

    pub(super) fn on_show_stashes(&mut self, _: &ShowStashes, _: &mut Window, cx: &mut Context<Self>) {
        self.close_file(cx);
        self.open.stash = true;
        self.open.save();
        cx.notify();
    }

    pub(super) fn on_show_head(&mut self, _: &ShowHead, window: &mut Window, cx: &mut Context<Self>) {
        let Some(data) = self.data.clone() else { return };
        let Some(ix) = data
            .commits
            .iter()
            .position(|c| data.refs.get(&c.oid).is_some_and(|r| r.iter().any(|l| l.head)))
        else {
            return;
        };
        self.close_file(cx);
        self.select(Selection::Commit(data.commits[ix].oid), cx);
        self.scroll.scroll_to_item(ix + data.has_wip as usize, ScrollStrategy::Center);
        window.focus(&self.list_focus, cx);
    }

    pub(super) fn on_activate_commit(&mut self, _: &ActivateCommit, window: &mut Window, cx: &mut Context<Self>) {
        if !self.show_wip() && !self.amend {
            return;
        }
        self.select(Selection::Wip, cx);
        window.focus(&self.summary.read(cx).focus_handle(cx), cx);
    }

    pub(super) fn on_confirm_commit(&mut self, _: &ConfirmCommit, _: &mut Window, cx: &mut Context<Self>) {
        if self.selection == Selection::Wip {
            self.commit(cx);
        }
    }

    /// Space: stage / unstage the selected lines, otherwise the file
    /// currently shown in the file view.
    pub(super) fn on_toggle_stage_file(&mut self, _: &ToggleStageFile, _: &mut Window, cx: &mut Context<Self>) {
        let Some(fv) = self.file_view.as_ref() else { return };
        // selected diff lines go first
        if !fv.selected.is_empty() && fv.mode == super::file_view::ViewMode::Diff {
            match fv.source {
                FileSource::Unstaged => self.partial(super::file_view::PartialOp::Stage, None, cx),
                FileSource::Staged => self.partial(super::file_view::PartialOp::Unstage, None, cx),
                FileSource::Commit(_) => {}
            }
            return;
        }
        let paths = vec![fv.path.clone()];
        match fv.source {
            FileSource::Unstaged => self.run_op("Stage", move |p| git::ops::stage(p, &paths), cx),
            FileSource::Staged => self.run_op("Unstage", move |p| git::ops::unstage(p, &paths), cx),
            FileSource::Commit(_) => {}
        }
    }

    pub(super) fn on_stage_all(&mut self, _: &StageAll, _: &mut Window, cx: &mut Context<Self>) {
        if !self.status.unstaged.is_empty() {
            self.run_op("Stage all", git::ops::stage_all, cx);
        }
    }

    pub(super) fn on_unstage_all(&mut self, _: &UnstageAll, _: &mut Window, cx: &mut Context<Self>) {
        if !self.status.staged.is_empty() {
            self.run_op("Unstage all", git::ops::unstage_all, cx);
        }
    }

    pub(super) fn on_save_stash(&mut self, _: &SaveStash, _: &mut Window, cx: &mut Context<Self>) {
        self.ask_stash(cx);
    }

    pub(super) fn on_apply_stash(&mut self, _: &ApplyStash, _: &mut Window, cx: &mut Context<Self>) {
        if self.data.as_ref().is_some_and(|d| !d.stashes.is_empty()) {
            self.run_op("Stash Pop", git::ops::stash_pop, cx);
        }
    }

    /// Delete: discard the changes of the file shown in the file view
    /// (after a confirmation – this cannot be undone).
    pub(super) fn on_discard_file(&mut self, _: &DiscardFile, _: &mut Window, cx: &mut Context<Self>) {
        let Some(fv) = self.file_view.as_ref() else { return };
        if matches!(fv.source, FileSource::Commit(_)) {
            return;
        }
        if fv.source == FileSource::Unstaged && !fv.selected.is_empty() && fv.mode == super::file_view::ViewMode::Diff {
            self.partial(super::file_view::PartialOp::Discard, None, cx);
            return;
        }
        self.ask_discard_file(fv.path.clone(), cx);
    }

    pub(super) fn on_fetch(&mut self, _: &Fetch, _: &mut Window, cx: &mut Context<Self>) {
        self.run_op("Fetch", |p| git::ops::pull(p, PullMode::Fetch), cx);
    }

    /// Pull with the mode chosen in the pull dropdown (merge if it's set to Fetch).
    pub(super) fn on_pull(&mut self, _: &Pull, _: &mut Window, cx: &mut Context<Self>) {
        let mode = match self.pull_mode {
            PullMode::Fetch => PullMode::FastForwardOrMerge,
            m => m,
        };
        self.run_op("Pull", move |p| git::ops::pull(p, mode), cx);
    }

    pub(super) fn on_push(&mut self, _: &Push, _: &mut Window, cx: &mut Context<Self>) {
        self.run_op("Push", git::ops::push, cx);
    }

    pub(super) fn on_copy_sha(&mut self, _: &CopySha, _: &mut Window, cx: &mut Context<Self>) {
        if let Selection::Commit(oid) = self.selection {
            super::desktop::copy_text(cx, oid.to_string());
            self.toast = Some((false, format!("Copied {}", &oid.to_string()[..7])));
            cx.notify();
        }
    }

    pub(super) fn on_new_branch(&mut self, _: &NewBranch, window: &mut Window, cx: &mut Context<Self>) {
        self.pull_menu = false;
        self.context_menu = None;
        self.branch_popover = true;
        window.focus(&self.branch_input.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    // ---- keyboard navigation in the graph (RepoList only) -------------------------

    /// Graph row of the current selection (row 0 is the WIP row when shown).
    fn selected_row(&self) -> Option<usize> {
        let data = self.data.as_ref()?;
        match self.selection {
            Selection::Wip if data.has_wip => Some(0),
            Selection::Commit(oid) => data.commits.iter().position(|c| c.oid == oid).map(|i| i + data.has_wip as usize),
            _ => None,
        }
    }

    fn select_row(&mut self, row: usize, strategy: ScrollStrategy, cx: &mut Context<Self>) {
        let Some(data) = self.data.clone() else { return };
        let rows = data.commits.len() + data.has_wip as usize;
        if rows == 0 {
            return;
        }
        let row = row.min(rows - 1);
        let sel = if data.has_wip && row == 0 { Selection::Wip } else { Selection::Commit(data.commits[row - data.has_wip as usize].oid) };
        self.select(sel, cx);
        self.scroll.scroll_to_item(row, strategy);
    }

    pub(super) fn on_branch_prev(&mut self, _: &BranchPrev, _: &mut Window, cx: &mut Context<Self>) {
        self.move_branch_cursor(-1, cx);
    }

    pub(super) fn on_branch_next(&mut self, _: &BranchNext, _: &mut Window, cx: &mut Context<Self>) {
        self.move_branch_cursor(1, cx);
    }

    /// Up / Down while a file is open: the previous / next changed file of
    /// the working copy (unstaged, then staged) or of the commit.
    fn move_file(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(fv) = self.file_view.as_ref() else { return };
        let (path, source) = (fv.path.clone(), fv.source);
        let list: Vec<(String, FileSource)> = match source {
            FileSource::Unstaged | FileSource::Staged => self
                .status
                .unstaged
                .iter()
                .map(|f| (f.path.clone(), FileSource::Unstaged))
                .chain(self.status.staged.iter().map(|f| (f.path.clone(), FileSource::Staged)))
                .collect(),
            FileSource::Commit(oid) => match self.detail.as_ref().filter(|d| d.oid == oid) {
                Some(d) => d.files.iter().map(|f| (f.path.clone(), source)).collect(),
                None => return,
            },
        };
        let Some(pos) = list.iter().position(|(p, s)| *p == path && *s == source) else { return };
        let next = (pos as isize + step).clamp(0, list.len() as isize - 1) as usize;
        if next == pos {
            return;
        }
        let (p, s) = list[next].clone();
        // keep the row in view in its panel list
        let unstaged = self.status.unstaged.len();
        match s {
            FileSource::Unstaged => self.wip_scroll[0].scroll_to_item(next),
            FileSource::Staged => self.wip_scroll[1].scroll_to_item(next - unstaged),
            FileSource::Commit(_) => {}
        }
        self.open_file(p, s, cx);
    }

    pub(super) fn on_select_prev(&mut self, _: &SelectPrev, _: &mut Window, cx: &mut Context<Self>) {
        if self.file_view.is_some() {
            self.move_file(-1, cx);
            return;
        }
        let row = self.selected_row().map(|r| r.saturating_sub(1)).unwrap_or(0);
        self.select_row(row, ScrollStrategy::Top, cx);
    }

    pub(super) fn on_select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        if self.file_view.is_some() {
            self.move_file(1, cx);
            return;
        }
        let row = self.selected_row().map(|r| r + 1).unwrap_or(0);
        self.select_row(row, ScrollStrategy::Bottom, cx);
    }

    pub(super) fn on_select_first(&mut self, _: &SelectFirst, _: &mut Window, cx: &mut Context<Self>) {
        if self.file_view.is_none() {
            self.select_row(0, ScrollStrategy::Top, cx);
        }
    }

    pub(super) fn on_select_last(&mut self, _: &SelectLast, _: &mut Window, cx: &mut Context<Self>) {
        if self.file_view.is_none() {
            self.select_row(usize::MAX, ScrollStrategy::Bottom, cx);
        }
    }

    /// Enter: open the first changed file of the selected commit / the
    /// working copy.
    pub(super) fn on_open_selected(&mut self, _: &OpenSelected, _: &mut Window, cx: &mut Context<Self>) {
        if self.file_view.is_some() {
            return;
        }
        match self.selection {
            Selection::Wip => {
                if let Some(f) = self.status.unstaged.first() {
                    let p = f.path.clone();
                    self.open_file(p, FileSource::Unstaged, cx);
                } else if let Some(f) = self.status.staged.first() {
                    let p = f.path.clone();
                    self.open_file(p, FileSource::Staged, cx);
                }
            }
            Selection::Commit(oid) => {
                if let Some(f) = self.detail.as_ref().filter(|d| d.oid == oid).and_then(|d| d.files.first()) {
                    let p = f.path.clone();
                    self.open_file(p, FileSource::Commit(oid), cx);
                }
            }
            Selection::None => {}
        }
    }

    /// Escape: close the topmost overlay, otherwise leave the file view.
    pub(super) fn on_dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm.is_some() {
            // a confirmation on top of another dialog only closes itself
            self.confirm = None;
        } else if self.error_detail.is_some() {
            self.error_detail = None;
        } else if self.prompt.is_some() || self.rebase.is_some() || self.context_menu.is_some() || self.pull_menu || self.branch_popover {
            self.prompt = None;
            self.rebase = None;
            self.context_menu = None;
            self.pull_menu = false;
            self.branch_popover = false;
        } else if self.file_view.is_some() {
            self.close_file(cx);
        } else {
            return;
        }
        window.focus(&self.list_focus, cx);
        cx.notify();
    }
}

use gpui::Focusable as _;
