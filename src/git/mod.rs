//! Read side of the git layer (libgit2). Everything here is plain data so it
//! can be produced on a background thread and handed to the UI.

pub mod diff;
pub mod graph;
pub mod ops;
pub mod watch;

use anyhow::{Context as _, Result};
use git2::{BranchType, DiffOptions, Oid, Repository, Sort, StatusOptions};
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub use graph::{GraphRow, SegKind};

/// Upper bound for the commit list; the list is virtualised, but the revwalk
/// and lane layout are not free.
const MAX_COMMITS: usize = 20_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    GitHub,
    GitLab,
    Other,
}

impl Host {
    pub fn from_url(url: &str) -> Self {
        let u = url.to_ascii_lowercase();
        if u.contains("github.com") {
            Host::GitHub
        } else if u.contains("gitlab") {
            Host::GitLab
        } else {
            Host::Other
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Host::GitHub => "GitHub",
            Host::GitLab => "GitLab",
            Host::Other => "Git",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct RefLabel {
    pub name: String,
    /// full remote-tracking name ("origin/main") when this label has one
    pub remote_ref: Option<String>,
    pub local: bool,
    pub remote: bool,
    pub tag: bool,
    pub head: bool,
}

#[derive(Clone, Debug)]
pub struct CommitInfo {
    pub oid: Oid,
    pub summary: String,
    pub author: String,
    pub initials: String,
    pub email: String,
    pub parents: Vec<Oid>,
}

#[derive(Clone, Debug)]
pub struct BranchInfo {
    pub name: String,
    pub is_head: bool,
    pub ahead: usize,
    pub behind: usize,
    pub has_upstream: bool,
    /// the commit the branch points at
    pub oid: Option<Oid>,
}

#[derive(Clone, Debug)]
pub struct RemoteInfo {
    pub name: String,
    pub url: String,
    pub host: Host,
    pub branches: Vec<String>,
    /// commit each of `branches` points at
    pub oids: HashMap<String, Oid>,
}

#[derive(Clone, Debug)]
pub struct TagInfo {
    pub name: String,
    pub time: Option<i64>,
    /// the commit it points at
    pub oid: Oid,
}

#[derive(Clone, Debug)]
pub struct SubmoduleInfo {
    pub path: String,
    pub short: String,
    pub dirty: bool,
    /// checked out (has its own repository in the working copy)
    pub initialized: bool,
    /// the commit recorded in the superproject differs from the checked-out one
    pub outdated: bool,
}

#[derive(Clone, Debug)]
pub struct WorktreeInfo {
    pub path: std::path::PathBuf,
    /// checked-out branch, or a short SHA when detached
    pub head: String,
    /// the main working tree (not a linked one)
    pub main: bool,
    /// the worktree this tab shows
    pub current: bool,
    pub locked: bool,
    /// its directory is gone (`git worktree prune` would remove it)
    pub missing: bool,
}

#[derive(Clone, Debug)]
pub struct StashInfo {
    /// n in stash@{n}
    pub index: usize,
    pub message: String,
    pub oid: Oid,
}

#[derive(Clone, Debug)]
pub struct RepoData {
    pub name: String,
    pub head_branch: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub locals: Vec<BranchInfo>,
    pub remotes: Vec<RemoteInfo>,
    pub tags: Vec<TagInfo>,
    pub submodules: Vec<SubmoduleInfo>,
    pub stashes: Vec<StashInfo>,
    /// all working trees of the repository (only filled when there are linked ones)
    pub worktrees: Vec<WorktreeInfo>,
    /// the repository uses Git LFS (.gitattributes filter=lfs or .git/lfs)
    pub lfs: bool,
    /// Whether row 0 of `graph` is the working copy.
    pub has_wip: bool,
    /// Commits, newest first. Row `i + has_wip as usize` of `graph` is
    /// `commits[i]`.
    pub commits: Vec<CommitInfo>,
    pub graph: Vec<GraphRow>,
    pub max_lanes: usize,
    pub refs: HashMap<Oid, Vec<RefLabel>>,
    /// commits on the upstream of a local branch that the branch does not
    /// have yet (not pulled); drawn greyed out
    pub unpulled: HashSet<Oid>,
    /// Unix time of the last fetch (mtime of FETCH_HEAD)
    pub last_fetch: Option<i64>,
    pub user_name: Option<String>,
    pub undo: UndoState,
}

impl RepoData {
    pub fn primary_remote(&self) -> Option<&RemoteInfo> {
        self.remotes
            .iter()
            .find(|r| r.name == "origin")
            .or_else(|| self.remotes.first())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub path: String,
    /// One of M A D R C ?
    pub kind: char,
}

#[derive(Clone, Debug, Default)]
pub struct WorkStatus {
    pub unstaged: Vec<FileEntry>,
    pub staged: Vec<FileEntry>,
    /// merge / rebase / cherry-pick / revert that stopped half way
    pub in_progress: Option<InProgress>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpKind {
    Merge,
    CherryPick,
    Revert,
    Rebase,
}

impl OpKind {
    pub fn label(self) -> &'static str {
        match self {
            OpKind::Merge => "Merge",
            OpKind::CherryPick => "Cherry-pick",
            OpKind::Revert => "Revert",
            OpKind::Rebase => "Rebase",
        }
    }
    /// git sub-command that understands --continue / --abort
    pub fn command(self) -> &'static str {
        match self {
            OpKind::Merge => "merge",
            OpKind::CherryPick => "cherry-pick",
            OpKind::Revert => "revert",
            OpKind::Rebase => "rebase",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InProgress {
    pub kind: OpKind,
    /// rebase: (current step, total)
    pub step: Option<(usize, usize)>,
    /// what is being merged / picked / replayed ("feature-x", "a1b2c3d Fix …")
    pub incoming: Option<String>,
    /// rebase: the branch being rebased
    pub branch: Option<String>,
    /// rebase: short sha of the new base
    pub onto: Option<String>,
}

/// Detect an operation that stopped half way (usually because of conflicts).
pub fn in_progress(repo: &Repository) -> Option<InProgress> {
    let dir = repo.path();
    let read = |p: &Path| std::fs::read_to_string(p).ok().map(|s| s.trim().to_string());
    let short = |sha: Option<String>| sha.map(|s| s.chars().take(7).collect::<String>());
    let summary = |sha: &str| {
        let oid = Oid::from_str(sha.trim()).ok()?;
        let c = repo.find_commit(oid).ok()?;
        Some(format!("{} {}", &oid.to_string()[..7], c.summary().unwrap_or("")))
    };
    for (sub, next, last) in [("rebase-merge", "msgnum", "end"), ("rebase-apply", "next", "last")] {
        let d = dir.join(sub);
        if d.is_dir() {
            let num = |f: &str| read(&d.join(f)).and_then(|s| s.parse::<usize>().ok());
            let step = num(next).zip(num(last));
            let branch = read(&d.join("head-name")).map(|h| h.trim_start_matches("refs/heads/").to_string());
            let incoming = read(&d.join("stopped-sha"))
                .or_else(|| read(&d.join("original-commit")))
                .and_then(|s| summary(&s));
            return Some(InProgress { kind: OpKind::Rebase, step, incoming, branch, onto: short(read(&d.join("onto"))) });
        }
    }
    if let Some(sha) = read(&dir.join("MERGE_HEAD")) {
        // "Merge branch 'feature' into main" → feature
        let name = read(&dir.join("MERGE_MSG")).and_then(|m| {
            let first = m.lines().next()?.to_string();
            let a = first.find('\'')?;
            let b = first[a + 1..].find('\'')?;
            Some(first[a + 1..a + 1 + b].to_string())
        });
        let incoming = name.or_else(|| short(Some(sha.lines().next().unwrap_or("").to_string())));
        return Some(InProgress { kind: OpKind::Merge, step: None, incoming, branch: None, onto: None });
    }
    for (file, kind) in [("CHERRY_PICK_HEAD", OpKind::CherryPick), ("REVERT_HEAD", OpKind::Revert)] {
        if let Some(sha) = read(&dir.join(file)) {
            return Some(InProgress { kind, step: None, incoming: summary(&sha), branch: None, onto: None });
        }
    }
    None
}

impl WorkStatus {
    pub fn total(&self) -> usize {
        let mut set: HashSet<&str> = HashSet::new();
        for f in self.unstaged.iter().chain(&self.staged) {
            set.insert(&f.path);
        }
        set.len()
    }
    pub fn count(&self, kinds: &[char]) -> usize {
        self.unstaged
            .iter()
            .chain(&self.staged)
            .filter(|f| kinds.contains(&f.kind))
            .count()
    }
}

#[derive(Clone, Debug)]
pub struct FileStat {
    pub path: String,
    pub kind: char,
    pub additions: usize,
    pub deletions: usize,
}

#[derive(Clone, Debug)]
pub struct CommitDetail {
    pub oid: Oid,
    pub sha: String,
    pub parents: Vec<String>,
    pub author: String,
    pub initials: String,
    pub email: String,
    pub time: i64,
    pub summary: String,
    pub body: String,
    pub files: Vec<FileStat>,
    /// (`%G?` status, signer) for signed commits
    pub signature: Option<(char, String)>,
}

pub fn initials(name: &str) -> String {
    let mut parts = name.split_whitespace().filter_map(|p| p.chars().next());
    let a = parts.next();
    let b = name.split_whitespace().last().and_then(|p| p.chars().next());
    match (a, b) {
        (Some(a), Some(b)) if name.split_whitespace().count() > 1 => {
            format!("{}{}", a.to_uppercase(), b.to_uppercase())
        }
        (Some(a), _) => a.to_uppercase().to_string(),
        _ => "?".into(),
    }
}

pub fn is_repo(path: &Path) -> bool {
    Repository::open(path).is_ok()
}

pub fn load(path: &Path, show_all: bool, with_wip: bool) -> Result<RepoData> {
    let repo = Repository::open(path).with_context(|| format!("{} is not a Git repository", path.display()))?;
    let workdir = repo.workdir().unwrap_or(path).to_path_buf();
    let name = workdir
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "repo".into());

    let head = repo.head().ok();
    let head_oid = head.as_ref().and_then(|h| h.target());
    let head_branch = head
        .as_ref()
        .filter(|h| h.is_branch())
        .and_then(|h| h.shorthand().map(str::to_string));

    // ---- local branches -------------------------------------------------
    let mut locals = Vec::new();
    let (mut ahead, mut behind) = (0, 0);
    let mut unpulled = HashSet::new();
    for b in repo.branches(Some(BranchType::Local))? {
        let (branch, _) = b?;
        let Some(bname) = branch.name()?.map(str::to_string) else { continue };
        let is_head = branch.is_head();
        let mut info = BranchInfo { name: bname, is_head, ahead: 0, behind: 0, has_upstream: false, oid: branch.get().target() };
        if let (Ok(up), Some(local_oid)) = (branch.upstream(), branch.get().target()) {
            info.has_upstream = true;
            if let Some(up_oid) = up.get().target() {
                if let Ok((a, b)) = repo.graph_ahead_behind(local_oid, up_oid) {
                    info.ahead = a;
                    info.behind = b;
                }
                if info.behind > 0 {
                    if let Ok(mut walk) = repo.revwalk() {
                        if walk.push(up_oid).is_ok() && walk.hide(local_oid).is_ok() {
                            unpulled.extend(walk.flatten());
                        }
                    }
                }
            }
        }
        if is_head {
            ahead = info.ahead;
            behind = info.behind;
        }
        locals.push(info);
    }
    locals.sort_by(|a, b| b.is_head.cmp(&a.is_head).then(a.name.cmp(&b.name)));

    // ---- remotes ----------------------------------------------------------
    let mut remotes: Vec<RemoteInfo> = Vec::new();
    for rname in repo.remotes()?.iter().flatten() {
        let url = repo
            .find_remote(rname)
            .ok()
            .and_then(|r| r.url().map(str::to_string))
            .unwrap_or_default();
        remotes.push(RemoteInfo { name: rname.to_string(), host: Host::from_url(&url), url, branches: vec![], oids: HashMap::new() });
    }
    for b in repo.branches(Some(BranchType::Remote))? {
        let (branch, _) = b?;
        let Some(full) = branch.name()?.map(str::to_string) else { continue };
        if full.ends_with("/HEAD") {
            continue;
        }
        if let Some((remote, short)) = full.split_once('/') {
            if let Some(r) = remotes.iter_mut().find(|r| r.name == remote) {
                if let Some(oid) = branch.get().target() {
                    r.oids.insert(short.to_string(), oid);
                }
                r.branches.push(short.to_string());
            }
        }
    }
    for r in &mut remotes {
        r.branches.sort();
    }

    // ---- refs per commit --------------------------------------------------
    let mut refs: HashMap<Oid, Vec<RefLabel>> = HashMap::new();
    let mut tags = Vec::new();
    let mut tips: Vec<Oid> = Vec::new();
    for r in repo.references()? {
        let r = r?;
        let Some(full) = r.name().map(str::to_string) else { continue };
        let Ok(commit) = r.peel_to_commit() else { continue };
        let oid = commit.id();
        let labels = refs.entry(oid).or_default();
        if let Some(n) = full.strip_prefix("refs/heads/") {
            tips.push(oid);
            let is_head = head_branch.as_deref() == Some(n);
            match labels.iter_mut().find(|l| !l.tag && l.name == n) {
                Some(l) => {
                    l.local = true;
                    l.head |= is_head;
                }
                None => labels.push(RefLabel { name: n.into(), local: true, head: is_head, ..Default::default() }),
            }
        } else if let Some(n) = full.strip_prefix("refs/remotes/") {
            if n.ends_with("/HEAD") {
                continue;
            }
            tips.push(oid);
            let short = n.split_once('/').map(|(_, s)| s).unwrap_or(n);
            match labels.iter_mut().find(|l| !l.tag && l.name == short) {
                Some(l) => {
                    l.remote = true;
                    l.remote_ref.get_or_insert_with(|| n.to_string());
                }
                None => labels.push(RefLabel { name: short.into(), remote: true, remote_ref: Some(n.into()), ..Default::default() }),
            }
        } else if let Some(n) = full.strip_prefix("refs/tags/") {
            tips.push(oid);
            labels.push(RefLabel { name: n.into(), tag: true, ..Default::default() });
            tags.push(TagInfo { name: n.into(), time: Some(commit.time().seconds()), oid });
        }
    }
    for labels in refs.values_mut() {
        labels.sort_by_key(|l| (!l.head, l.tag, !l.local));
    }
    refs.retain(|_, v| !v.is_empty());
    tags.sort_by(|a, b| b.time.cmp(&a.time).then(b.name.cmp(&a.name)));

    // ---- submodules --------------------------------------------------------
    let mut submodules = Vec::new();
    if let Ok(subs) = repo.submodules() {
        for s in subs {
            let path = s.path().to_string_lossy().to_string();
            let short = s
                .workdir_id()
                .or(s.index_id())
                .map(|o| o.to_string()[..7].to_string())
                .unwrap_or_default();
            let dirty = repo
                .submodule_status(&path, git2::SubmoduleIgnore::None)
                .map(|st| {
                    st.intersects(
                        git2::SubmoduleStatus::WD_MODIFIED
                            | git2::SubmoduleStatus::WD_WD_MODIFIED
                            | git2::SubmoduleStatus::WD_INDEX_MODIFIED
                            | git2::SubmoduleStatus::WD_UNTRACKED,
                    )
                })
                .unwrap_or(false);
            let st = repo.submodule_status(&path, git2::SubmoduleIgnore::None).ok();
            let initialized = st.is_some_and(|st| !st.contains(git2::SubmoduleStatus::WD_UNINITIALIZED)) && s.open().is_ok();
            let outdated = initialized && s.workdir_id().is_some() && s.workdir_id() != s.head_id();
            submodules.push(SubmoduleInfo { path, short, dirty, initialized, outdated });
        }
    }

    // ---- stashes ------------------------------------------------------------
    let mut stashes = Vec::new();
    let mut stash_repo = Repository::open(path)?;
    let _ = stash_repo.stash_foreach(|index, msg, oid| {
        stashes.push(StashInfo { index, message: msg.to_string(), oid: *oid });
        true
    });

    // ---- commits -----------------------------------------------------------
    let mut walk = repo.revwalk()?;
    walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;
    if let Some(h) = head_oid {
        walk.push(h)?;
    }
    if show_all {
        for t in &tips {
            let _ = walk.push(*t);
        }
    }
    let mut commits = Vec::new();
    for oid in walk.take(MAX_COMMITS) {
        let oid = oid?;
        let c = repo.find_commit(oid)?;
        let author = c.author().name().unwrap_or("?").to_string();
        commits.push(CommitInfo {
            oid,
            summary: c.summary().unwrap_or("").to_string(),
            initials: initials(&author),
            email: c.author().email().unwrap_or("").to_string(),
            author,
            parents: c.parent_ids().collect(),
        });
    }

    // Graph: optional WIP pseudo row on top, pointing at HEAD
    let has_wip = with_wip && head_oid.is_some();
    let present: HashSet<Oid> = commits.iter().map(|c| c.oid).collect();
    let mut ids = Vec::new();
    let mut parents = Vec::new();
    if has_wip {
        ids.push(Oid::zero());
        parents.push(head_oid.into_iter().collect::<Vec<_>>());
    }
    for c in &commits {
        ids.push(c.oid);
        // Parents cut off by MAX_COMMITS would keep lanes open forever
        parents.push(c.parents.iter().copied().filter(|p| present.contains(p)).collect());
    }
    let (graph, max_lanes) = graph::layout(&ids, &parents, has_wip);

    let last_fetch = std::fs::metadata(repo.path().join("FETCH_HEAD"))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64);
    let user_name = repo.config().ok().and_then(|c| c.get_string("user.name").ok());
    let undo = undo_state(&repo);
    let worktrees = worktrees(&repo, &workdir);
    let lfs = std::fs::read_to_string(workdir.join(".gitattributes")).is_ok_and(|a| a.contains("filter=lfs"))
        || Path::new(repo.commondir()).join("lfs").is_dir();

    Ok(RepoData {
        name,
        head_branch,
        ahead,
        behind,
        locals,
        remotes,
        tags,
        submodules,
        stashes,
        worktrees,
        lfs,
        has_wip,
        commits,
        graph,
        max_lanes,
        refs,
        unpulled,
        last_fetch,
        user_name,
        undo,
    })
}

pub fn status(path: &Path) -> Result<WorkStatus> {
    let repo = Repository::open(path)?;
    let mut opts = StatusOptions::new();
    opts.include_untracked(true)
        .recurse_untracked_dirs(true)
        .renames_head_to_index(true)
        .exclude_submodules(false);
    let statuses = repo.statuses(Some(&mut opts))?;
    let mut st = WorkStatus { in_progress: in_progress(&repo), ..Default::default() };
    for e in statuses.iter() {
        let s = e.status();
        let path = e.path().unwrap_or("").to_string();
        if s.is_conflicted() {
            st.unstaged.push(FileEntry { path, kind: 'C' });
            continue;
        }
        let staged = if s.is_index_new() {
            Some('A')
        } else if s.is_index_modified() || s.is_index_typechange() {
            Some('M')
        } else if s.is_index_deleted() {
            Some('D')
        } else if s.is_index_renamed() {
            Some('R')
        } else {
            None
        };
        if let Some(kind) = staged {
            let p = e
                .head_to_index()
                .and_then(|d| d.new_file().path().map(|p| p.to_string_lossy().to_string()))
                .unwrap_or_else(|| path.clone());
            st.staged.push(FileEntry { path: p, kind });
        }
        let unstaged = if s.is_wt_new() {
            Some('?')
        } else if s.is_wt_modified() || s.is_wt_typechange() {
            Some('M')
        } else if s.is_wt_deleted() {
            Some('D')
        } else if s.is_wt_renamed() {
            Some('R')
        } else {
            None
        };
        if let Some(kind) = unstaged {
            st.unstaged.push(FileEntry { path, kind });
        }
    }
    Ok(st)
}

pub fn commit_detail(path: &Path, oid: Oid) -> Result<CommitDetail> {
    let repo = Repository::open(path)?;
    let c = repo.find_commit(oid)?;
    let tree = c.tree()?;
    let parent_tree = c.parent(0).ok().map(|p| p.tree()).transpose()?;
    let mut opts = DiffOptions::new();
    let mut diff = repo.diff_tree_to_tree(parent_tree.as_ref(), Some(&tree), Some(&mut opts))?;
    let _ = diff.find_similar(None);

    let mut files = Vec::new();
    for (i, delta) in diff.deltas().enumerate() {
        let kind = match delta.status() {
            git2::Delta::Added => 'A',
            git2::Delta::Deleted => 'D',
            git2::Delta::Renamed => 'R',
            _ => 'M',
        };
        let path = delta
            .new_file()
            .path()
            .or(delta.old_file().path())
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let (additions, deletions) = git2::Patch::from_diff(&diff, i)
            .ok()
            .flatten()
            .and_then(|p| p.line_stats().ok())
            .map(|(_, a, d)| (a, d))
            .unwrap_or((0, 0));
        files.push(FileStat { path, kind, additions, deletions });
    }

    // a stash keeps its untracked files in a third parent commit
    if c.parent_count() == 3 {
        if let Ok(untracked) = c.parent(2).and_then(|p| p.tree()) {
            let udiff = repo.diff_tree_to_tree(None, Some(&untracked), None)?;
            for (i, delta) in udiff.deltas().enumerate() {
                let path = delta.new_file().path().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
                let additions = git2::Patch::from_diff(&udiff, i)
                    .ok()
                    .flatten()
                    .and_then(|p| p.line_stats().ok())
                    .map(|(_, a, _)| a)
                    .unwrap_or(0);
                files.push(FileStat { path, kind: 'A', additions, deletions: 0 });
            }
        }
    }

    let author = c.author().name().unwrap_or("?").to_string();
    let message = c.message().unwrap_or("").to_string();
    let mut lines = message.splitn(2, '\n');
    let summary = lines.next().unwrap_or("").trim().to_string();
    let body = lines.next().unwrap_or("").trim().to_string();
    Ok(CommitDetail {
        oid,
        sha: oid.to_string(),
        parents: c.parent_ids().map(|p| p.to_string()[..7].to_string()).collect(),
        initials: initials(&author),
        email: c.author().email().unwrap_or("").to_string(),
        author,
        time: c.time().seconds(),
        summary,
        body,
        files,
        signature: signature_status(path, oid),
    })
}

/// "Today 14:22", "Yesterday 09:10", "Dec 4, 15:02", "Dec 4, 2024"
pub fn format_time(secs: i64) -> String {
    use chrono::{Datelike, Local, TimeZone};
    let Some(t) = Local.timestamp_opt(secs, 0).single() else { return String::new() };
    let now = Local::now();
    let days = (now.date_naive() - t.date_naive()).num_days();
    if days == 0 {
        t.format("Today %H:%M").to_string()
    } else if days == 1 {
        t.format("Yesterday %H:%M").to_string()
    } else if t.year() == now.year() {
        t.format("%b %-d, %H:%M").to_string()
    } else {
        t.format("%b %-d, %Y").to_string()
    }
}

pub fn format_date(secs: i64) -> String {
    use chrono::{Local, TimeZone};
    Local
        .timestamp_opt(secs, 0)
        .single()
        .map(|t| t.format("%b %-d, %Y").to_string())
        .unwrap_or_default()
}

/// Is local branch `name` fully merged into HEAD (safe to delete with -d)?
pub fn branch_merged(path: &Path, name: &str) -> bool {
    let Ok(repo) = Repository::open(path) else { return false };
    let Ok(b) = repo.find_branch(name, BranchType::Local) else { return false };
    let (Some(tip), Some(head)) = (b.get().target(), repo.head().ok().and_then(|h| h.target())) else { return false };
    tip == head || repo.graph_descendant_of(head, tip).unwrap_or(false)
}

/// Upstream of a local branch ("origin/main"), if any.
pub fn upstream_of(path: &Path, name: &str) -> Option<String> {
    let repo = Repository::open(path).ok()?;
    let b = repo.find_branch(name, BranchType::Local).ok()?;
    let up = b.upstream().ok()?;
    up.name().ok().flatten().map(str::to_string)
}

#[derive(Clone, Debug)]
pub struct RebaseCommit {
    pub oid: Oid,
    pub short: String,
    pub summary: String,
    /// full message (for reword)
    pub message: String,
    pub is_merge: bool,
}

/// Commits from `from` (inclusive) up to HEAD, oldest first, plus the base
/// to rebase onto (`from`'s parent; `None` = root commit).
pub fn rebase_commits(path: &Path, from: Oid) -> Result<(Option<String>, Vec<RebaseCommit>)> {
    let repo = Repository::open(path)?;
    let head = repo.head()?.target().context("HEAD has no commit")?;
    if head != from && !repo.graph_descendant_of(head, from)? {
        anyhow::bail!("This commit is not part of the current branch");
    }
    let c = repo.find_commit(from)?;
    let base = c.parent_id(0).ok();
    let mut walk = repo.revwalk()?;
    walk.set_sorting(Sort::TOPOLOGICAL | Sort::REVERSE)?;
    walk.push(head)?;
    if let Some(b) = base {
        walk.hide(b)?;
    }
    let mut out = Vec::new();
    for oid in walk {
        let oid = oid?;
        let c = repo.find_commit(oid)?;
        out.push(RebaseCommit {
            oid,
            short: oid.to_string()[..7].to_string(),
            summary: c.summary().unwrap_or("").to_string(),
            message: c.message().unwrap_or("").trim_end().to_string(),
            is_merge: c.parent_count() > 1,
        });
    }
    Ok((base.map(|b| b.to_string()), out))
}

// ---- undo / redo via the HEAD reflog ------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepKind {
    Commit,
    Amend,
    Checkout,
    Reset,
    Merge,
    Rebase,
    CherryPick,
    Revert,
    Pull,
    Other,
}

/// One user-level action read from the HEAD reflog (a whole rebase counts
/// as one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReflogStep {
    pub kind: StepKind,
    /// "commit “Fix login”", "checkout of feature", …
    pub what: String,
    pub old: Oid,
    pub new: Oid,
    /// checkout: where HEAD came from / went to (branch name or sha)
    pub from: Option<String>,
    pub to: Option<String>,
    /// commits that leave the branch when this step is undone
    pub commits: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UndoState {
    pub undo: Option<ReflogStep>,
    pub redo: Option<ReflogStep>,
}

/// GitGud's own undo / redo moves are tagged in the reflog with these.
pub const UNDO_TAG: &str = "gitgud undo";
pub const REDO_TAG: &str = "gitgud redo";

fn quoted(s: &str) -> String {
    let s = s.trim();
    let short: String = s.chars().take(50).collect();
    if short.len() < s.len() { format!("\u{201c}{short}…\u{201d}") } else { format!("\u{201c}{s}\u{201d}") }
}

/// Classify one reflog message ("commit: msg", "checkout: moving from a to b", …).
fn classify(msg: &str) -> (StepKind, String, Option<String>, Option<String>) {
    let (action, rest) = msg.split_once(": ").unwrap_or((msg, ""));
    let action = action.trim();
    let mut from = None;
    let mut to = None;
    let (kind, what) = if action == "commit" || action == "commit (initial)" {
        (StepKind::Commit, format!("commit {}", quoted(rest)))
    } else if action == "commit (amend)" {
        (StepKind::Amend, format!("amend of {}", quoted(rest)))
    } else if action == "commit (merge)" {
        (StepKind::Merge, format!("merge commit {}", quoted(rest)))
    } else if action == "checkout" || action == "switch" {
        if let Some(m) = rest.strip_prefix("moving from ") {
            if let Some((a, b)) = m.split_once(" to ") {
                from = Some(a.to_string());
                to = Some(b.to_string());
            }
        }
        (StepKind::Checkout, format!("checkout of {}", to.clone().unwrap_or_default()))
    } else if action.starts_with("reset") {
        (StepKind::Reset, format!("reset {}", rest.trim_start_matches("moving to ")))
    } else if action.starts_with("merge") {
        let what = action.strip_prefix("merge ").map(|b| format!("merge of {b}")).unwrap_or_else(|| "merge".into());
        (StepKind::Merge, what)
    } else if action.starts_with("pull") {
        (StepKind::Pull, "pull".into())
    } else if action.starts_with("rebase") {
        (StepKind::Rebase, "rebase".into())
    } else if action.starts_with("cherry-pick") {
        (StepKind::CherryPick, format!("cherry-pick of {}", quoted(rest)))
    } else if action.starts_with("revert") {
        (StepKind::Revert, format!("revert {}", quoted(rest)))
    } else {
        (StepKind::Other, action.to_string())
    };
    (kind, what, from, to)
}

/// Replay the HEAD reflog (oldest first) to find what Undo and Redo would
/// do. Our own undo / redo entries pop from / push back onto the stack of
/// done actions; any other action clears the redo stack.
pub fn undo_state(repo: &Repository) -> UndoState {
    let Ok(log) = repo.reflog("HEAD") else { return UndoState::default() };
    let n = log.len().min(300);
    let mut done: Vec<ReflogStep> = Vec::new();
    let mut undone: Vec<ReflogStep> = Vec::new();
    let mut group: Option<ReflogStep> = None; // a rebase in progress
    for i in (0..n).rev() {
        let Some(e) = log.get(i) else { continue };
        let msg = e.message().unwrap_or("").to_string();
        let (old, new) = (e.id_old(), e.id_new());
        if msg.starts_with(UNDO_TAG) {
            if let Some(s) = done.pop() {
                undone.push(s);
            }
            continue;
        }
        if msg.starts_with(REDO_TAG) {
            if let Some(s) = undone.pop() {
                done.push(s);
            }
            continue;
        }
        let action = msg.split_once(": ").map(|(a, _)| a).unwrap_or(&msg).to_string();
        // rebases write many entries: (start) … (pick) … (finish) / (abort)
        if action.contains("(start)") {
            let (kind, _, _, _) = classify(&msg);
            let what = if kind == StepKind::Pull { "pull (rebase)".to_string() } else { "rebase".to_string() };
            group = Some(ReflogStep { kind: StepKind::Rebase, what, old, new, from: None, to: None, commits: 0 });
            continue;
        }
        if let Some(g) = group.as_mut() {
            g.new = new;
            if action.contains("(finish)") {
                if let Some(b) = msg.split("returning to ").nth(1) {
                    g.what = format!("{} of {}", g.what, b.trim().trim_start_matches("refs/heads/"));
                }
                done.push(group.take().unwrap());
                undone.clear();
            } else if action.contains("(abort)") {
                group = None;
            }
            continue;
        }
        let (kind, what, from, to) = classify(&msg);
        done.push(ReflogStep { kind, what, old, new, from, to, commits: 0 });
        undone.clear();
    }
    let head = repo.head().ok().and_then(|h| h.target());
    let count = |s: &mut ReflogStep| {
        s.commits = repo.graph_ahead_behind(s.new, s.old).map(|(a, _)| a).unwrap_or(0);
    };
    // only offer steps that match where HEAD is now (and that can be undone)
    let mut undo = done.pop().filter(|s| Some(s.new) == head && !s.old.is_zero());
    let mut redo = undone.pop().filter(|s| Some(s.old) == head);
    if let Some(s) = undo.as_mut() {
        count(s);
    }
    if let Some(s) = redo.as_mut() {
        count(s);
    }
    UndoState { undo, redo }
}

fn head_label(path: &Path) -> String {
    let Ok(r) = Repository::open(path) else { return String::new() };
    let Ok(h) = r.head() else { return String::new() };
    if h.is_branch() {
        h.shorthand().unwrap_or("").to_string()
    } else {
        h.target().map(|o| o.to_string()[..7].to_string()).unwrap_or_default()
    }
}

/// Main working tree plus linked ones; empty when there are no linked ones.
fn worktrees(repo: &Repository, workdir: &Path) -> Vec<WorktreeInfo> {
    let Ok(names) = repo.worktrees() else { return Vec::new() };
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let here = canon(workdir);
    // commondir is the main repository's .git
    let main_path = Path::new(repo.commondir()).parent().map(Path::to_path_buf);
    let mut out = Vec::new();
    for name in names.iter().flatten() {
        let Ok(wt) = repo.find_worktree(name) else { continue };
        let path = wt.path().to_path_buf();
        let missing = !path.exists();
        out.push(WorktreeInfo {
            head: if missing { String::new() } else { head_label(&path) },
            current: canon(&path) == here,
            locked: matches!(wt.is_locked(), Ok(git2::WorktreeLockStatus::Locked(_))),
            missing,
            main: false,
            path,
        });
    }
    if out.is_empty() {
        return out;
    }
    if let Some(main) = main_path {
        out.insert(0, WorktreeInfo { head: head_label(&main), current: canon(&main) == here, locked: false, missing: false, main: true, path: main });
    }
    out
}

/// Signature check of a commit: (status letter of `%G?`, signer).
/// `None` when the commit isn't signed (no gpg / ssh run needed).
pub fn signature_status(path: &Path, oid: Oid) -> Option<(char, String)> {
    let repo = Repository::open(path).ok()?;
    repo.extract_signature(&oid, None).ok()?;
    let out = ops::verify_signature(path, &oid.to_string()).ok()?;
    let mut lines = out.lines();
    let status = lines.next()?.chars().next()?;
    let signer = lines.next().unwrap_or("").trim().to_string();
    Some((status, signer))
}
