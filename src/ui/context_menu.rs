//! Context menus: right-click on a commit (or ⋮ in its header) and
//! right-click on a working-copy file.

use gpui::{
    AnyElement, ClipboardItem, Context, Corner, FontWeight, Pixels, Point, anchored, deferred, div,
    prelude::*, px,
};
use git2::Oid;
use std::rc::Rc;

use super::components::icon;
use super::repo_view::RepoView;
use crate::assets::Icon;
use crate::git;
use crate::theme::{self, theme};

#[derive(Clone)]
pub enum MenuTarget {
    Commit(Oid),
    WorkFile { path: String, staged: bool },
    /// a branch was dropped onto another one
    BranchDrop { source: String, target: String },
    LocalBranch(String),
    RemoteBranch { remote: String, branch: String },
    Stash { index: usize, oid: Oid },
    Tag(String),
    Remote(String),
    Submodule(String),
    Worktree(std::path::PathBuf),
}

pub struct ContextMenu {
    pub target: MenuTarget,
    pub position: Point<Pixels>,
    pub anchor: Corner,
}

type Handler = Rc<dyn Fn(&mut RepoView, &mut Context<RepoView>)>;

enum Entry {
    Header(String),
    Divider,
    Action { label: String, icon: Icon, danger: bool, git: bool, run: Handler },
}

fn action(label: impl Into<String>, icon: Icon, run: impl Fn(&mut RepoView, &mut Context<RepoView>) + 'static) -> Entry {
    Entry::Action { label: label.into(), icon, danger: false, git: true, run: Rc::new(run) }
}

/// Opens a dialog (no git yet, so it stays enabled while git is busy).
fn dialog(label: impl Into<String>, icon: Icon, run: impl Fn(&mut RepoView, &mut Context<RepoView>) + 'static) -> Entry {
    Entry::Action { label: label.into(), icon, danger: false, git: false, run: Rc::new(run) }
}

fn danger(label: impl Into<String>, icon: Icon, run: impl Fn(&mut RepoView, &mut Context<RepoView>) + 'static) -> Entry {
    Entry::Action { label: label.into(), icon, danger: true, git: true, run: Rc::new(run) }
}

fn copy(label: impl Into<String>, text: String) -> Entry {
    Entry::Action {
        label: label.into(),
        icon: Icon::Clone,
        danger: false,
        git: false,
        run: Rc::new(move |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))),
    }
}

impl RepoView {
    pub(super) fn open_menu(&mut self, target: MenuTarget, position: Point<Pixels>, anchor: Corner, cx: &mut Context<Self>) {
        self.pull_menu = false;
        self.branch_popover = false;
        self.context_menu = Some(ContextMenu { target, position, anchor });
        cx.notify();
    }

    fn commit_entries(&self, oid: Oid) -> Vec<Entry> {
        let sha = oid.to_string();
        let short = sha[..7].to_string();
        let branch = self.data.as_ref().and_then(|d| d.head_branch.clone()).unwrap_or_else(|| "HEAD".into());
        let (s1, s2, s3, s4, s5, s6, s7) = (sha.clone(), sha.clone(), sha.clone(), sha.clone(), sha.clone(), sha.clone(), sha.clone());
        let hard_branch = branch.clone();
        vec![
            Entry::Header(short.clone()),
            action("Cherry-pick", Icon::CherryPick, move |this, cx| {
                let s = s1.clone();
                this.run_op("Cherry-pick", move |p| git::ops::cherry_pick(p, &s), cx);
            }),
            action("Revert", Icon::Undo, move |this, cx| {
                let s = s2.clone();
                this.run_op("Revert", move |p| git::ops::revert(p, &s), cx);
            }),
            Entry::Divider,
            dialog("Create branch here …", Icon::Branch, move |this, cx| this.ask_create_branch(s6.clone(), s6[..7].to_string(), cx)),
            dialog("Interactive rebase from here …", Icon::History, move |this, cx| this.open_rebase_dialog(oid, cx)),
            dialog("Create tag here …", Icon::Tag, move |this, cx| this.ask_create_tag(s7.clone(), cx)),
            Entry::Divider,
            Entry::Header(format!("Reset {branch} to this commit")),
            action("Soft – keep changes staged", Icon::History, move |this, cx| {
                let s = s3.clone();
                this.run_op("Reset (soft)", move |p| git::ops::reset(p, &s, git::ops::ResetMode::Soft), cx);
            }),
            action("Mixed – keep changes unstaged", Icon::History, move |this, cx| {
                let s = s4.clone();
                this.run_op("Reset (mixed)", move |p| git::ops::reset(p, &s, git::ops::ResetMode::Mixed), cx);
            }),
            Entry::Action {
                label: "Hard – discard all changes …".into(),
                icon: Icon::Trash,
                danger: true,
                git: true,
                run: Rc::new(move |this, cx| {
                    let s = s5.clone();
                    let short = s[..7].to_string();
                    this.confirm(
                        format!("Hard reset {hard_branch} to {short}?"),
                        "Commits after it leave the branch and all uncommitted changes are deleted. This cannot be undone.",
                        "Reset hard",
                        move |this, cx| this.run_op("Reset (hard)", move |p| git::ops::reset(p, &s, git::ops::ResetMode::Hard), cx),
                        cx,
                    );
                }),
            },
            Entry::Divider,
            Entry::Action {
                label: "Copy SHA".into(),
                icon: Icon::Clone,
                danger: false,
                git: false,
                run: Rc::new(move |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(sha.clone()))),
            },
        ]
    }

    fn file_entries(&self, path: &str, staged: bool) -> Vec<Entry> {
        let name = path.rsplit('/').next().unwrap_or(path).to_string();
        let (p1, p2) = (path.to_string(), path.to_string());
        let mut entries = vec![Entry::Header(name.clone())];
        let conflicted = !staged && self.status.unstaged.iter().any(|f| f.path == path && f.kind == 'C');
        if conflicted {
            entries.extend(conflict_entries(path));
            return entries;
        }
        entries.push(if staged {
            action("Unstage", Icon::Remove, move |this, cx| {
                let p = vec![p1.clone()];
                this.run_op("Unstage", move |d| git::ops::unstage(d, &p), cx);
            })
        } else {
            action("Stage", Icon::Add, move |this, cx| {
                let p = vec![p1.clone()];
                this.run_op("Stage", move |d| git::ops::stage(d, &p), cx);
            })
        });
        entries.push(Entry::Divider);
        entries.push(Entry::Action {
            label: "Discard changes …".into(),
            icon: Icon::Trash,
            danger: true,
            git: true,
            run: Rc::new(move |this, cx| this.ask_discard_file(p2.clone(), cx)),
        });
        entries
    }

    fn drop_entries(&self, source: &str, target: &str) -> Vec<Entry> {
        let (src, dst) = (source.to_string(), target.to_string());
        let (src2, dst2) = (src.clone(), dst.clone());
        vec![
            Entry::Header(format!("{source} → {target}")),
            action(format!("Merge {source} into {target}"), Icon::Merge, move |this, cx| this.ask_merge(src.clone(), dst.clone(), cx)),
            action(format!("Rebase {target} onto {source}"), Icon::History, move |this, cx| this.ask_rebase(src2.clone(), dst2.clone(), cx)),
        ]
    }

    /// Confirm, then throw away all changes in one file.
    pub(super) fn ask_discard_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.confirm(
            format!("Discard changes in {}?", path.rsplit('/').next().unwrap_or(&path)),
            format!("All staged and unstaged changes in {path} are lost. New files are deleted. This cannot be undone."),
            "Discard",
            move |this, cx| this.run_op("Discard", move |p| git::ops::discard_file(p, &path), cx),
            cx,
        );
    }

    pub(super) fn render_context_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = theme();
        let menu = self.context_menu.as_ref()?;
        let entries = match &menu.target {
            MenuTarget::Commit(oid) => self.commit_entries(*oid),
            MenuTarget::WorkFile { path, staged } => self.file_entries(path, *staged),
            MenuTarget::BranchDrop { source, target } => self.drop_entries(source, target),
            MenuTarget::LocalBranch(name) => self.local_branch_entries(name),
            MenuTarget::RemoteBranch { remote, branch } => self.remote_branch_entries(remote, branch),
            MenuTarget::Stash { index, oid } => self.stash_entries(*index, *oid),
            MenuTarget::Tag(name) => self.tag_entries(name),
            MenuTarget::Remote(name) => self.remote_entries(name),
            MenuTarget::Submodule(path) => self.submodule_entries(path),
            MenuTarget::Worktree(path) => self.worktree_entries(path),
        };
        let busy = self.busy.is_some();

        let items: Vec<AnyElement> = entries
            .into_iter()
            .enumerate()
            .map(|(ix, e)| match e {
                Entry::Header(text) => div()
                    .px(px(12.))
                    .pt(px(if ix == 0 { 0. } else { 2. }))
                    .pb(px(4.))
                    .text_size(theme::text_xs())
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.outline)
                    .when(ix == 0, |s| s.font_family(t.font_mono.clone()))
                    .child(text)
                    .into_any_element(),
                Entry::Divider => div().my(px(4.)).h(px(1.)).bg(t.outline_variant.opacity(0.6)).into_any_element(),
                Entry::Action { label, icon: ic, danger, git, run } => {
                    // git operations wait while another one runs
                    let enabled = !(busy && git);
                    let fg = if !enabled { t.outline } else if danger { t.error } else { t.on_surface };
                    div()
                        .id(("ctx-item", ix))
                        .h(px(32.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .text_color(fg)
                        .when(enabled, |s| {
                            s.cursor_pointer().hover(|s| s.bg(t.hover)).on_click(cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                run(this, cx);
                                cx.notify();
                            }))
                        })
                        .child(icon(ic, px(15.), if danger && enabled { t.error } else if enabled { t.on_surface_variant } else { t.outline }))
                        .child(label)
                        .into_any_element()
                }
            })
            .collect();

        Some(
            deferred(
                anchored().position(menu.position).anchor(menu.anchor).snap_to_window_with_margin(px(8.)).child(
                    div()
                        .id("context-menu")
                        .occlude()
                        .min_w(px(220.))
                        .py(px(6.))
                        .rounded(theme::RADIUS)
                        .bg(t.surface_high)
                        .shadow_lg()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.context_menu = None;
                            cx.notify();
                        }))
                        .children(items),
                ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

impl RepoView {
    fn local_branch_entries(&self, name: &str) -> Vec<Entry> {
        let head = self.data.as_ref().and_then(|d| d.head_branch.clone());
        let is_head = head.as_deref() == Some(name);
        let n = name.to_string();
        let mut e = vec![Entry::Header(n.clone())];
        if !is_head {
            let b = n.clone();
            e.push(action(format!("Check out {n}"), Icon::Check, move |this, cx| {
                let b = b.clone();
                this.run_op("Checkout", move |p| git::ops::checkout(p, &b), cx);
            }));
            if let Some(h) = head.clone() {
                let (src, dst) = (n.clone(), h.clone());
                e.push(action(format!("Merge {n} into {h}"), Icon::Merge, move |this, cx| this.ask_merge(src.clone(), dst.clone(), cx)));
            }
            e.push(Entry::Divider);
        }
        let b = n.clone();
        e.push(action(format!("Push {n}"), Icon::Push, move |this, cx| {
            let b = b.clone();
            this.run_op("Push", move |p| git::ops::push_branch(p, &b, false), cx);
        }));
        let b = n.clone();
        e.push(danger("Force push (with lease) …", Icon::Push, move |this, cx| {
            let b = b.clone();
            this.confirm(
                format!("Force push {b}?"),
                "The remote branch is overwritten with your local one. --force-with-lease refuses if someone else pushed in the meantime, but commits only on the remote are lost otherwise.",
                "Force push",
                move |this, cx| this.run_op("Force push", move |p| git::ops::push_branch(p, &b, true), cx),
                cx,
            );
        }));
        let b = n.clone();
        e.push(dialog("Set upstream …", Icon::Cloud, move |this, cx| this.ask_set_upstream(b.clone(), cx)));
        e.push(Entry::Divider);
        let b = n.clone();
        e.push(dialog("Create branch here …", Icon::Branch, move |this, cx| this.ask_create_branch(b.clone(), b.clone(), cx)));
        if !is_head {
            let b = n.clone();
            e.push(dialog("Check out in new worktree …", Icon::Tree, move |this, cx| this.ask_add_worktree(b.clone(), cx)));
        }
        let b = n.clone();
        e.push(dialog("Rename …", Icon::Edit, move |this, cx| this.ask_rename_branch(b.clone(), cx)));
        if !is_head {
            let b = n.clone();
            e.push(danger("Delete …", Icon::Trash, move |this, cx| this.ask_delete_branch(b.clone(), cx)));
        }
        e.push(Entry::Divider);
        e.push(copy("Copy name", n));
        e
    }

    fn remote_branch_entries(&self, remote: &str, branch: &str) -> Vec<Entry> {
        let full = format!("{remote}/{branch}");
        let (r, b) = (remote.to_string(), branch.to_string());
        let (r2, b2) = (r.clone(), b.clone());
        let f = full.clone();
        vec![
            Entry::Header(full.clone()),
            action(format!("Check out {b}"), Icon::Check, move |this, cx| {
                let (r, b) = (r.clone(), b.clone());
                this.run_op("Checkout", move |p| git::ops::checkout_remote(p, &r, &b), cx);
            }),
            dialog("Create branch here …", Icon::Branch, move |this, cx| this.ask_create_branch(f.clone(), f.clone(), cx)),
            Entry::Divider,
            danger(format!("Delete {b2} on {r2} …"), Icon::Trash, move |this, cx| {
                let (r, b) = (r2.clone(), b2.clone());
                this.confirm(
                    format!("Delete {b} on {r}?"),
                    format!("The branch is deleted on the remote {r} for everyone. Local branches are kept."),
                    "Delete",
                    move |this, cx| this.run_op("Delete remote branch", move |p| git::ops::delete_remote_branch(p, &r, &b), cx),
                    cx,
                );
            }),
            Entry::Divider,
            copy("Copy name", full),
        ]
    }

    pub(super) fn ask_merge(&mut self, src: String, dst: String, cx: &mut Context<Self>) {
        let current = self.data.as_ref().and_then(|d| d.head_branch.clone());
        let mut detail = String::new();
        if current.as_deref() != Some(dst.as_str()) {
            detail.push_str(&format!("{dst} is checked out first. "));
        }
        detail.push_str(&format!(
            "The changes from {src} are merged into {dst}; a merge commit is created unless a fast-forward is possible."
        ));
        self.confirm_safe(
            format!("Merge {src} into {dst}?"),
            detail,
            "Merge",
            move |this, cx| this.run_op("Merge", move |p| git::ops::merge(p, &src, &dst), cx),
            cx,
        );
    }

    fn stash_entries(&self, index: usize, oid: Oid) -> Vec<Entry> {
        let label = self
            .data
            .as_ref()
            .and_then(|d| d.stashes.iter().find(|s| s.oid == oid))
            .map(|s| super::sidebar::stash_label(&s.message))
            .unwrap_or_default();
        let l2 = label.clone();
        vec![
            Entry::Header(format!("stash@{{{index}}}")),
            action("Apply", Icon::StashPop, move |this, cx| this.run_op("Apply stash", move |p| git::ops::stash_apply(p, index), cx)),
            action("Pop (apply and drop)", Icon::StashPop, move |this, cx| {
                if this.selection == super::repo_view::Selection::Commit(oid) {
                    this.select(super::repo_view::Selection::None, cx);
                }
                this.run_op("Pop stash", move |p| git::ops::stash_pop_at(p, index), cx)
            }),
            Entry::Divider,
            danger("Drop …", Icon::Trash, move |this, cx| {
                this.confirm(
                    format!("Drop stash@{{{index}}}?"),
                    format!("\u{201c}{l2}\u{201d} is deleted. This cannot be undone from GitGud."),
                    "Drop",
                    move |this, cx| {
                        if this.selection == super::repo_view::Selection::Commit(oid) {
                            this.select(super::repo_view::Selection::None, cx);
                        }
                        this.run_op("Drop stash", move |p| git::ops::stash_drop(p, index), cx)
                    },
                    cx,
                );
            }),
            Entry::Divider,
            copy("Copy SHA", oid.to_string()),
        ]
    }

    fn tag_entries(&self, name: &str) -> Vec<Entry> {
        let remote = self.data.as_ref().and_then(|d| d.primary_remote().map(|r| r.name.clone()));
        let n = name.to_string();
        let mut e = vec![Entry::Header(n.clone())];
        if let Some(r) = remote.clone() {
            let (t, r1) = (n.clone(), r.clone());
            e.push(action(format!("Push {n} to {r}"), Icon::Push, move |this, cx| {
                let (t, r) = (t.clone(), r1.clone());
                this.run_op("Push tag", move |p| git::ops::push_tag(p, &r, &t), cx);
            }));
            let r2 = r.clone();
            e.push(action(format!("Push all tags to {r}"), Icon::Push, move |this, cx| {
                let r = r2.clone();
                this.run_op("Push tags", move |p| git::ops::push_all_tags(p, &r), cx);
            }));
            e.push(Entry::Divider);
        }
        let t = n.clone();
        e.push(danger("Delete …", Icon::Trash, move |this, cx| {
            let t = t.clone();
            this.confirm(
                format!("Delete tag {t}?"),
                "The tag is removed from this repository. A pushed tag stays on the remote.",
                "Delete",
                move |this, cx| this.run_op("Delete tag", move |p| git::ops::delete_tag(p, &t), cx),
                cx,
            );
        }));
        if let Some(r) = remote {
            let t = n.clone();
            e.push(danger(format!("Delete on {r} …"), Icon::Trash, move |this, cx| {
                let (t, r) = (t.clone(), r.clone());
                this.confirm(
                    format!("Delete tag {t} on {r}?"),
                    format!("The tag is removed from {r} for everyone. The local tag is kept."),
                    "Delete",
                    move |this, cx| this.run_op("Delete remote tag", move |p| git::ops::delete_remote_tag(p, &r, &t), cx),
                    cx,
                );
            }));
        }
        e.push(Entry::Divider);
        e.push(copy("Copy name", n));
        e
    }

    fn remote_entries(&self, name: &str) -> Vec<Entry> {
        let url = self.data.as_ref().and_then(|d| d.remotes.iter().find(|r| r.name == name).map(|r| r.url.clone())).unwrap_or_default();
        let n = name.to_string();
        let (n1, n2, n3, n4) = (n.clone(), n.clone(), n.clone(), n.clone());
        let u = url.clone();
        vec![
            Entry::Header(n.clone()),
            action(format!("Fetch {n}"), Icon::Fetch, move |this, cx| {
                let n = n1.clone();
                this.run_op("Fetch", move |p| git::ops::fetch_remote(p, &n), cx);
            }),
            Entry::Divider,
            dialog("Edit URL …", Icon::Edit, move |this, cx| {
                use super::overlay::PromptSpec;
                let n = n2.clone();
                this.prompt(
                    PromptSpec::new(format!("URL of {n}"), "Save").field("URL", "https://github.com/owner/repo.git", u.clone(), true),
                    move |this, r, cx| {
                        let url = r.values[0].trim().to_string();
                        this.run_op("Set remote URL", move |p| git::ops::remote_set_url(p, &n, &url), cx);
                    },
                    cx,
                );
            }),
            dialog("Rename …", Icon::Edit, move |this, cx| {
                use super::overlay::PromptSpec;
                let old = n3.clone();
                this.prompt(
                    PromptSpec::new(format!("Rename remote {old}"), "Rename")
                        .detail("Remote-tracking branches and upstream settings move along.")
                        .field("New name", "", old.clone(), true),
                    move |this, r, cx| {
                        let new = r.values[0].trim().to_string();
                        if new != old {
                            this.run_op("Rename remote", move |p| git::ops::remote_rename(p, &old, &new), cx);
                        }
                    },
                    cx,
                );
            }),
            danger("Remove …", Icon::Trash, move |this, cx| {
                let n = n4.clone();
                this.confirm(
                    format!("Remove remote {n}?"),
                    format!("The remote and its remote-tracking branches are removed from this repository. Nothing is deleted on the server."),
                    "Remove",
                    move |this, cx| this.run_op("Remove remote", move |p| git::ops::remote_remove(p, &n), cx),
                    cx,
                );
            }),
            Entry::Divider,
            copy("Copy URL", url),
        ]
    }

    fn submodule_entries(&self, path: &str) -> Vec<Entry> {
        let initialized = self.data.as_ref().and_then(|d| d.submodules.iter().find(|s| s.path == path)).is_some_and(|s| s.initialized);
        let p = path.to_string();
        let (p1, p2) = (p.clone(), p.clone());
        let mut e = vec![Entry::Header(p.clone())];
        if initialized {
            e.push(dialog("Open in new tab", Icon::External, move |this, cx| this.open_submodule(&p1, cx)));
        }
        e.push(action(if initialized { "Update" } else { "Initialize and update" }, Icon::Refresh, move |this, cx| {
            let p = p2.clone();
            this.run_op("Update submodule", move |d| git::ops::submodule_update(d, Some(&p)), cx);
        }));
        e.push(Entry::Divider);
        e.push(action("Update all submodules", Icon::Refresh, |this, cx| {
            this.run_op("Update submodules", |d| git::ops::submodule_update(d, None), cx);
        }));
        e.push(action("Sync URLs from .gitmodules", Icon::Cloud, |this, cx| {
            this.run_op("Sync submodules", git::ops::submodule_sync, cx);
        }));
        e.push(Entry::Divider);
        e.push(copy("Copy path", p));
        e
    }

    fn worktree_entries(&self, path: &std::path::Path) -> Vec<Entry> {
        let Some(w) = self.data.as_ref().and_then(|d| d.worktrees.iter().find(|w| w.path == path)).cloned() else { return vec![] };
        let name = w.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let mut e = vec![Entry::Header(name.clone())];
        if !w.current && !w.missing {
            let p = w.path.clone();
            e.push(dialog("Open in new tab", Icon::External, move |this, cx| this.open_worktree(p.clone(), cx)));
        }
        if w.missing {
            e.push(action("Prune missing worktrees", Icon::Trash, |this, cx| this.run_op("Prune worktrees", git::ops::worktree_prune, cx)));
        } else if !w.main && !w.current {
            let p = w.path.to_string_lossy().to_string();
            e.push(danger("Remove …", Icon::Trash, move |this, cx| {
                let p = p.clone();
                let name = name.clone();
                this.confirm(
                    format!("Remove worktree {name}?"),
                    format!("The folder {p} is deleted, including uncommitted changes and untracked files in it. Its branch is kept."),
                    "Remove",
                    move |this, cx| this.run_op("Remove worktree", move |d| git::ops::worktree_remove(d, &p, true), cx),
                    cx,
                );
            }));
        }
        e.push(Entry::Divider);
        e.push(copy("Copy path", w.path.to_string_lossy().to_string()));
        e
    }

    pub(super) fn open_worktree(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        if path.exists() && git::is_repo(&path) {
            cx.emit(super::repo_view::RepoViewEvent::OpenRepo(path));
        } else {
            self.toast = Some((true, format!("{} doesn't exist any more", path.display())));
            cx.notify();
        }
    }

    /// Check `branch` out in a new worktree next to this repository.
    fn ask_add_worktree(&mut self, branch: String, cx: &mut Context<Self>) {
        use super::overlay::PromptSpec;
        let repo_name = self.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "repo".into());
        let parent = self.path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let suggestion = parent.join(format!("{repo_name}-{}", branch.replace('/', "-")));
        self.prompt(
            PromptSpec::new(format!("New worktree for {branch}"), "Create")
                .detail("A second working folder with its own checkout; it shares commits, branches and stashes with this one.")
                .field("Folder", "/path/to/folder", suggestion.to_string_lossy().to_string(), true)
                .check("Open it in a new tab", true),
            move |this, r, cx| {
                let path = r.values[0].trim().to_string();
                let open = r.checked;
                let b = branch.clone();
                let p = path.clone();
                this.run_op("Add worktree", move |d| git::ops::worktree_add(d, &p, &b), cx);
                if open {
                    this.pending_open = Some(std::path::PathBuf::from(path));
                }
            },
            cx,
        );
    }

    pub(super) fn open_submodule(&mut self, path: &str, cx: &mut Context<Self>) {
        let full = self.path.join(path);
        if git::is_repo(&full) {
            cx.emit(super::repo_view::RepoViewEvent::OpenRepo(full));
        } else {
            self.toast = Some((true, format!("{path} is not initialized yet – update it first")));
            cx.notify();
        }
    }

    pub(super) fn ask_add_remote(&mut self, cx: &mut Context<Self>) {
        use super::overlay::PromptSpec;
        let has_origin = self.data.as_ref().is_some_and(|d| d.remotes.iter().any(|r| r.name == "origin"));
        self.prompt(
            PromptSpec::new("Add remote", "Add")
                .field("Name", "origin", if has_origin { "" } else { "origin" }, true)
                .field("URL", "https://github.com/owner/repo.git or git@host:owner/repo.git", "", true)
                .check("Fetch after adding", true),
            |this, r, cx| {
                let (name, url, fetch) = (r.values[0].trim().to_string(), r.values[1].trim().to_string(), r.checked);
                this.run_op("Add remote", move |p| {
                    git::ops::remote_add(p, &name, &url)?;
                    if fetch {
                        git::ops::fetch_remote(p, &name)?;
                    }
                    Ok(())
                }, cx);
            },
            cx,
        );
    }

    fn ask_create_tag(&mut self, sha: String, cx: &mut Context<Self>) {
        use super::overlay::PromptSpec;
        self.prompt(
            PromptSpec::new(format!("New tag at {}", &sha[..7]), "Create tag")
                .detail("With a message the tag is annotated (author, date, message), without one it's lightweight.")
                .field("Tag name", "v1.0.0", "", true)
                .multiline("Message", "Optional: release notes", "", 3),
            move |this, r, cx| {
                let name = r.values[0].trim().to_string();
                let msg = r.values[1].clone();
                this.run_op("Create tag", move |p| git::ops::create_tag(p, &name, &sha, &msg), cx);
            },
            cx,
        );
    }

    /// Stash dialog: optional message, untracked files included by default.
    pub(super) fn ask_stash(&mut self, cx: &mut Context<Self>) {
        use super::overlay::PromptSpec;
        if !self.has_changes() {
            return;
        }
        self.prompt(
            PromptSpec::new("Stash changes", "Stash")
                .field("Message", "Optional: what is this?", "", false)
                .check("Include untracked files", true),
            |this, r, cx| {
                let msg = r.values[0].clone();
                let untracked = r.checked;
                this.run_op("Stash", move |p| git::ops::stash_push(p, &msg, untracked), cx);
            },
            cx,
        );
    }

    /// Replay `branch`'s own commits on top of `onto`.
    pub(super) fn ask_rebase(&mut self, onto: String, branch: String, cx: &mut Context<Self>) {
        let current = self.data.as_ref().and_then(|d| d.head_branch.clone());
        let mut detail = String::new();
        if current.as_deref() != Some(branch.as_str()) {
            detail.push_str(&format!("{branch} is checked out first. "));
        }
        detail.push_str(&format!(
            "Commits of {branch} that are not in {onto} are re-created on top of {onto}. Their SHAs change, so a pushed {branch} needs a force push afterwards."
        ));
        self.confirm_safe(
            format!("Rebase {branch} onto {onto}?"),
            detail,
            "Rebase",
            move |this, cx| this.run_op("Rebase", move |p| git::ops::rebase_onto(p, &onto, &branch), cx),
            cx,
        );
    }

    /// New branch at `start` (sha or branch name), shown as `label`.
    pub(super) fn ask_create_branch(&mut self, start: String, label: String, cx: &mut Context<Self>) {
        use super::overlay::PromptSpec;
        self.prompt(
            PromptSpec::new(format!("New branch at {label}"), "Create")
                .field("Branch name", "feature/new-branch", "", true)
                .check("Check out the new branch", true),
            move |this, r, cx| {
                let name = r.values[0].trim().to_string();
                let checkout = r.checked;
                this.run_op("Create branch", move |p| git::ops::create_branch_at(p, &name, &start, checkout), cx);
            },
            cx,
        );
    }

    fn ask_rename_branch(&mut self, old: String, cx: &mut Context<Self>) {
        use super::overlay::PromptSpec;
        self.prompt(
            PromptSpec::new(format!("Rename {old}"), "Rename").field("New name", "", old.clone(), true),
            move |this, r, cx| {
                let new = r.values[0].trim().to_string();
                if new != old {
                    this.run_op("Rename branch", move |p| git::ops::rename_branch(p, &old, &new), cx);
                }
            },
            cx,
        );
    }

    fn ask_set_upstream(&mut self, branch: String, cx: &mut Context<Self>) {
        use super::overlay::PromptSpec;
        let current = git::upstream_of(&self.path, &branch);
        let remote = self.data.as_ref().and_then(|d| d.primary_remote().map(|r| r.name.clone())).unwrap_or_else(|| "origin".into());
        let suggestion = current.clone().unwrap_or_else(|| format!("{remote}/{branch}"));
        let detail = match &current {
            Some(u) => format!("{branch} currently tracks {u}. Leave the field empty to remove the upstream."),
            None => format!("{branch} has no upstream yet. Pull and Push use the branch it tracks."),
        };
        self.prompt(
            PromptSpec::new(format!("Upstream of {branch}"), "Save").detail(detail).field("Remote branch", "origin/main", suggestion, false),
            move |this, r, cx| {
                let up = r.values[0].trim().to_string();
                if up.is_empty() {
                    this.run_op("Unset upstream", move |p| git::ops::unset_upstream(p, &branch), cx);
                } else {
                    this.run_op("Set upstream", move |p| git::ops::set_upstream(p, &branch, &up), cx);
                }
            },
            cx,
        );
    }

    fn ask_delete_branch(&mut self, name: String, cx: &mut Context<Self>) {
        let merged = git::branch_merged(&self.path, &name);
        let detail = if merged {
            format!("{name} is merged into HEAD, no commits are lost.")
        } else {
            format!("{name} has commits that are not merged into HEAD. They are only reachable through the reflog afterwards.")
        };
        self.confirm(
            format!("Delete branch {name}?"),
            detail,
            "Delete",
            move |this, cx| this.run_op("Delete branch", move |p| git::ops::delete_branch(p, &name, !merged), cx),
            cx,
        );
    }
}

/// "Take ours / theirs / Mark resolved" for a conflicted file.
fn conflict_entries(path: &str) -> Vec<Entry> {
    let (p1, p2, p3) = (path.to_string(), path.to_string(), path.to_string());
    vec![
        action("Take ours (HEAD)", Icon::Check, move |this, cx| this.ask_take_side(p1.clone(), true, cx)),
        action("Take theirs (incoming)", Icon::Merge, move |this, cx| this.ask_take_side(p2.clone(), false, cx)),
        Entry::Divider,
        action("Mark resolved", Icon::Add, move |this, cx| {
            let p = p3.clone();
            this.run_op("Mark resolved", move |d| git::ops::mark_resolved(d, &p), cx);
        }),
    ]
}

impl RepoView {
    /// Resolve a whole conflicted file with one side (confirm: the other
    /// side's changes and manual edits are dropped).
    pub(super) fn ask_take_side(&mut self, path: String, ours: bool, cx: &mut Context<Self>) {
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        let (side, version, other) = if ours { ("ours (HEAD)", "HEAD", "incoming") } else { ("theirs (incoming)", "incoming", "HEAD") };
        self.confirm(
            format!("Take {side} for {name}?"),
            format!("The file is replaced by the {version} version and marked resolved. The {other} changes and any manual edits in this file are lost."),
            if ours { "Take ours" } else { "Take theirs" },
            move |this, cx| {
                this.run_op(if ours { "Take ours" } else { "Take theirs" }, move |d| git::ops::take_side(d, &path, ours), cx)
            },
            cx,
        );
    }
}
