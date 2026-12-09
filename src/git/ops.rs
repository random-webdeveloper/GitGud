//! Write side: everything that changes a repository goes through the `git`
//! CLI, so hooks, commit signing, LFS filters, SSH agents and credential
//! helpers (GitHub / GitLab tokens) behave exactly like on the command line.

use anyhow::{Result, bail};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullMode {
    Fetch,
    FastForwardOnly,
    FastForwardOrMerge,
    Rebase,
}

impl PullMode {
    pub const ALL: [PullMode; 4] = [
        PullMode::Fetch,
        PullMode::FastForwardOnly,
        PullMode::FastForwardOrMerge,
        PullMode::Rebase,
    ];
    pub fn label(self) -> &'static str {
        match self {
            PullMode::Fetch => "Fetch",
            PullMode::FastForwardOnly => "Pull (fast-forward only)",
            PullMode::FastForwardOrMerge => "Pull (fast-forward if possible)",
            PullMode::Rebase => "Pull (Rebase)",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            PullMode::Fetch => "Download from all remotes, don't merge",
            PullMode::FastForwardOnly => "Aborts if a merge would be needed",
            PullMode::FastForwardOrMerge => "Otherwise create a merge commit",
            PullMode::Rebase => "Replay local commits on top",
        }
    }
    pub fn short(self) -> &'static str {
        match self {
            PullMode::Fetch => "Fetch",
            _ => "Pull",
        }
    }
}

fn git(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        // never block on an interactive credential prompt
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    // HTTPS auth with the connected GitHub / GitLab account of the remote's host
    crate::accounts::apply_git_credentials(&mut cmd);
    cmd
}

fn run(dir: &Path, args: &[&str]) -> Result<String> {
    run_env(dir, args, &[])
}

/// `run` with extra environment variables (e.g. `GIT_EDITOR=true` so
/// `--continue` never waits for an editor).
fn run_env(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> Result<String> {
    let network = matches!(args.first(), Some(&("fetch" | "pull" | "push" | "clone")));
    if let (true, Some(sink)) = (network, progress::current()) {
        return progress::run(git(dir), args, envs, &sink);
    }
    let mut cmd = git(dir);
    cmd.args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = cmd.output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let msg = if err.is_empty() { String::from_utf8_lossy(&out.stdout).trim().to_string() } else { err };
        bail!("git {}: {}", args.first().unwrap_or(&""), msg);
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn run_paths(dir: &Path, args: &[&str], paths: &[String]) -> Result<String> {
    let mut all: Vec<&str> = args.to_vec();
    all.push("--");
    all.extend(paths.iter().map(String::as_str));
    run(dir, &all)
}

pub fn stage(dir: &Path, paths: &[String]) -> Result<()> {
    run_paths(dir, &["add", "-A"], paths).map(drop)
}

pub fn stage_all(dir: &Path) -> Result<()> {
    run(dir, &["add", "-A"]).map(drop)
}

pub fn unstage(dir: &Path, paths: &[String]) -> Result<()> {
    if run(dir, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok() {
        run_paths(dir, &["restore", "--staged"], paths).map(drop)
    } else {
        // no commit yet: just drop from the index
        run_paths(dir, &["rm", "--cached", "-r", "-q"], paths).map(drop)
    }
}

pub fn unstage_all(dir: &Path) -> Result<()> {
    if run(dir, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok() {
        run(dir, &["reset", "-q"]).map(drop)
    } else {
        run(dir, &["rm", "--cached", "-r", "-q", "."]).map(drop)
    }
}

pub fn discard_all(dir: &Path) -> Result<()> {
    run(dir, &["reset", "--hard", "-q"])?;
    run(dir, &["clean", "-fd", "-q"])?;
    // reset --hard leaves submodules alone: back to their recorded commits,
    // without their local changes (uninitialised ones are skipped)
    run(dir, &["submodule", "update", "--force", "--recursive", "-q"])?;
    run(dir, &["submodule", "foreach", "-q", "--recursive", "git clean -fd -q"]).map(drop)
}

/// Whether `path` is a submodule in HEAD.
fn is_submodule_in_head(dir: &Path, path: &str) -> bool {
    let p = vec![path.trim_end_matches('/').to_string()];
    run_paths(dir, &["ls-tree", "HEAD"], &p).is_ok_and(|o| o.starts_with("160000 "))
}

/// A submodule's "changes" are a different checked-out commit and/or local
/// edits inside it: put the commit HEAD records back (index and checkout)
/// and drop what was changed in there. `git restore` silently skips it.
fn discard_submodule(dir: &Path, path: &str) -> Result<()> {
    let path = path.trim_end_matches('/');
    let p = vec![path.to_string()];
    run_paths(dir, &["reset", "-q", "HEAD"], &p)?;
    run_paths(dir, &["submodule", "update", "--force", "--recursive", "-q"], &p)?;
    let sub = dir.join(path);
    if sub.join(".git").exists() {
        run(&sub, &["clean", "-fd", "-q"])?;
        run(&sub, &["submodule", "foreach", "-q", "--recursive", "git clean -fd -q"])?;
    }
    Ok(())
}

/// Throw away all changes (staged and unstaged) in one file. Files that
/// don't exist in HEAD (new / untracked) are removed.
pub fn discard_file(dir: &Path, path: &str) -> Result<()> {
    if is_submodule_in_head(dir, path) {
        return discard_submodule(dir, path);
    }
    let p = vec![path.to_string()];
    if run_paths(dir, &["restore", "--staged", "--worktree", "--source=HEAD"], &p).is_ok() {
        return Ok(());
    }
    let _ = run_paths(dir, &["rm", "-r", "-f", "-q", "--cached"], &p);
    run_paths(dir, &["clean", "-f", "-q"], &p).map(drop)
}

pub fn commit(dir: &Path, summary: &str, body: &str, amend: bool) -> Result<()> {
    let mut msg = summary.trim().to_string();
    if !body.trim().is_empty() {
        msg.push_str("\n\n");
        msg.push_str(body.trim_end());
    }
    let mut cmd = git(dir);
    cmd.args(["commit", "-F", "-"]).stdin(Stdio::piped());
    if amend {
        cmd.arg("--amend");
    }
    let mut child = cmd.spawn()?;
    child.stdin.take().unwrap().write_all(msg.as_bytes())?;
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!("git commit: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

pub fn last_commit_message(dir: &Path) -> Result<(String, String)> {
    let msg = run(dir, &["log", "-1", "--format=%B"])?;
    let mut it = msg.splitn(2, '\n');
    Ok((
        it.next().unwrap_or("").trim().to_string(),
        it.next().unwrap_or("").trim().to_string(),
    ))
}

pub fn checkout(dir: &Path, branch: &str) -> Result<()> {
    run(dir, &["switch", branch]).map(drop)
}

/// Check out a remote branch, creating a tracking branch if needed.
pub fn checkout_remote(dir: &Path, remote: &str, branch: &str) -> Result<()> {
    if run(dir, &["switch", branch]).is_ok() {
        return Ok(());
    }
    run(dir, &["switch", "-c", branch, "--track", &format!("{remote}/{branch}")]).map(drop)
}

pub fn create_branch(dir: &Path, name: &str) -> Result<()> {
    run(dir, &["switch", "-c", name]).map(drop)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
}

/// Move the current branch to `sha` (`git reset --soft|--mixed|--hard`).
pub fn reset(dir: &Path, sha: &str, mode: ResetMode) -> Result<()> {
    let flag = match mode {
        ResetMode::Soft => "--soft",
        ResetMode::Mixed => "--mixed",
        ResetMode::Hard => "--hard",
    };
    run(dir, &["reset", "-q", flag, sha]).map(drop)
}

/// Merge `source` into the local branch `target` (checking `target` out
/// first when it isn't the current branch).
pub fn merge(dir: &Path, source: &str, target: &str) -> Result<()> {
    let current = run(dir, &["branch", "--show-current"])?.trim().to_string();
    if current != target {
        run(dir, &["switch", target])?;
    }
    run(dir, &["merge", "--no-edit", source]).map(drop)
}

pub fn cherry_pick(dir: &Path, sha: &str) -> Result<()> {
    run(dir, &["cherry-pick", sha]).map(drop)
}

pub fn revert(dir: &Path, sha: &str) -> Result<()> {
    run(dir, &["revert", "--no-edit", sha]).map(drop)
}

pub fn pull(dir: &Path, mode: PullMode) -> Result<()> {
    match mode {
        PullMode::Fetch => run(dir, &["fetch", "--all", "--prune"]),
        PullMode::FastForwardOnly => run(dir, &["pull", "--ff-only"]),
        PullMode::FastForwardOrMerge => run(dir, &["pull", "--no-rebase"]),
        PullMode::Rebase => run(dir, &["pull", "--rebase"]),
    }
    .map(drop)
}

pub fn push(dir: &Path) -> Result<()> {
    let has_upstream = run(dir, &["rev-parse", "--abbrev-ref", "@{upstream}"]).is_ok();
    if has_upstream {
        run(dir, &["push"]).map(drop)
    } else {
        run(dir, &["push", "-u", "origin", "HEAD"]).map(drop)
    }
}

/// `git stash push [-u] [-m message]`
pub fn stash_push(dir: &Path, message: &str, untracked: bool) -> Result<()> {
    let mut args = vec!["stash", "push"];
    if untracked {
        args.push("-u");
    }
    if !message.trim().is_empty() {
        args.extend(["-m", message.trim()]);
    }
    run(dir, &args).map(drop)
}

pub fn stash_apply(dir: &Path, index: usize) -> Result<()> {
    run(dir, &["stash", "apply", &format!("stash@{{{index}}}")]).map(drop)
}

pub fn stash_pop_at(dir: &Path, index: usize) -> Result<()> {
    run(dir, &["stash", "pop", &format!("stash@{{{index}}}")]).map(drop)
}

pub fn stash_drop(dir: &Path, index: usize) -> Result<()> {
    run(dir, &["stash", "drop", &format!("stash@{{{index}}}")]).map(drop)
}

pub fn stash_pop(dir: &Path) -> Result<()> {
    run(dir, &["stash", "pop"]).map(drop)
}

pub fn clone(url: &str, parent: &Path) -> Result<std::path::PathBuf> {
    let name = url
        .trim_end_matches('/')
        .rsplit(['/', ':'])
        .next()
        .unwrap_or("repo")
        .trim_end_matches(".git")
        .to_string();
    if name.is_empty() {
        bail!("Invalid URL");
    }
    run(parent, &["clone", "--recurse-submodules", url, &name])?;
    Ok(parent.join(name))
}

// ---- worktrees / LFS / signatures ---------------------------------------------------

/// New worktree at `path` for `branch` (created from HEAD when it doesn't exist).
pub fn worktree_add(dir: &Path, path: &str, branch: &str) -> Result<()> {
    let exists = run(dir, &["rev-parse", "--verify", "-q", &format!("refs/heads/{branch}")]).is_ok();
    if exists {
        run(dir, &["worktree", "add", path, branch]).map(drop)
    } else {
        run(dir, &["worktree", "add", "-b", branch, path]).map(drop)
    }
}

pub fn worktree_remove(dir: &Path, path: &str, force: bool) -> Result<()> {
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(path);
    run(dir, &args).map(drop)
}

pub fn worktree_prune(dir: &Path) -> Result<()> {
    run(dir, &["worktree", "prune"]).map(drop)
}

/// `git lfs pull` (download LFS objects for the checked-out commit).
pub fn lfs_pull(dir: &Path) -> Result<()> {
    if run(dir, &["lfs", "version"]).is_err() {
        bail!("Git LFS is not installed (git lfs version failed)");
    }
    run(dir, &["lfs", "pull"]).map(drop)
}

/// First line: `%G?` (G good, B bad, U good but unknown validity, X / Y
/// expired, R revoked, E can't check, N none), second line: signer.
pub fn verify_signature(dir: &Path, sha: &str) -> Result<String> {
    run(dir, &["log", "-1", "--format=%G?%n%GS", sha])
}

// ---- identity ---------------------------------------------------------------------

/// (user.name, user.email) from the repository's own config (`local`) or
/// the global one; empty strings when unset.
pub fn identity(dir: &Path, local: bool) -> (String, String) {
    let scope = if local { "--local" } else { "--global" };
    let get = |key: &str| run(dir, &["config", scope, "--get", key]).map(|s| s.trim().to_string()).unwrap_or_default();
    (get("user.name"), get("user.email"))
}

/// Set (or with an empty value: remove) the repository's own identity.
pub fn set_identity(dir: &Path, name: &str, email: &str) -> Result<()> {
    for (key, value) in [("user.name", name), ("user.email", email)] {
        if value.is_empty() {
            // exit code 5 = wasn't set: fine
            let _ = run(dir, &["config", "--local", "--unset", key]);
        } else {
            run(dir, &["config", "--local", key, value])?;
        }
    }
    Ok(())
}

// ---- submodules --------------------------------------------------------------------

/// `git submodule update --init --recursive` for one submodule or all.
pub fn submodule_update(dir: &Path, path: Option<&str>) -> Result<()> {
    let mut args = vec!["submodule", "update", "--init", "--recursive"];
    if let Some(p) = path {
        args.extend(["--", p]);
    }
    run(dir, &args).map(drop)
}

/// Copy changed submodule URLs from .gitmodules into the config.
pub fn submodule_sync(dir: &Path) -> Result<()> {
    run(dir, &["submodule", "sync", "--recursive"]).map(drop)
}

// ---- remotes -----------------------------------------------------------------------

pub fn remote_add(dir: &Path, name: &str, url: &str) -> Result<()> {
    run(dir, &["remote", "add", name, url]).map(drop)
}

pub fn remote_remove(dir: &Path, name: &str) -> Result<()> {
    run(dir, &["remote", "remove", name]).map(drop)
}

pub fn remote_rename(dir: &Path, old: &str, new: &str) -> Result<()> {
    run(dir, &["remote", "rename", old, new]).map(drop)
}

pub fn remote_set_url(dir: &Path, name: &str, url: &str) -> Result<()> {
    run(dir, &["remote", "set-url", name, url]).map(drop)
}

pub fn fetch_remote(dir: &Path, name: &str) -> Result<()> {
    run(dir, &["fetch", "--prune", name]).map(drop)
}

// ---- search -----------------------------------------------------------------------

/// Commits whose changed paths contain `query` (case-insensitive) and/or
/// whose diff adds or removes `query` (`git log -S`).
pub fn search_log(dir: &Path, query: &str, paths: bool, content: bool, all: bool) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let base: Vec<&str> = if all { vec!["log", "--format=%H", "--all"] } else { vec!["log", "--format=%H"] };
    if paths {
        let spec = format!(":(glob,icase)**/*{}*", query.replace(['*', '?', '[', ']'], ""));
        let mut args = base.clone();
        args.extend(["--", &spec]);
        out.extend(run(dir, &args)?.lines().map(str::to_string));
    }
    if content {
        let s = format!("-S{query}");
        let mut args = base.clone();
        args.push(&s);
        out.extend(run(dir, &args)?.lines().map(str::to_string));
    }
    Ok(out)
}

// ---- conflicts / operations in progress ---------------------------------------

use super::OpKind;

/// `git <op> --continue` without opening an editor (keeps the prepared message).
pub fn op_continue(dir: &Path, kind: OpKind) -> Result<()> {
    run_env(dir, &[kind.command(), "--continue"], &[("GIT_EDITOR", "true")]).map(drop)
}

pub fn op_abort(dir: &Path, kind: OpKind) -> Result<()> {
    run(dir, &[kind.command(), "--abort"]).map(drop)
}

/// Skip the current commit of a rebase / cherry-pick / revert.
pub fn op_skip(dir: &Path, kind: OpKind) -> Result<()> {
    run_env(dir, &[kind.command(), "--skip"], &[("GIT_EDITOR", "true")]).map(drop)
}

/// Resolve a conflicted file with one side ("ours" = HEAD, "theirs" =
/// incoming). If that side deleted the file, the file is removed.
pub fn take_side(dir: &Path, path: &str, ours: bool) -> Result<()> {
    let p = vec![path.to_string()];
    let flag = if ours { "--ours" } else { "--theirs" };
    match run_paths(dir, &["checkout", flag], &p) {
        Ok(_) => run_paths(dir, &["add"], &p).map(drop),
        Err(_) => run_paths(dir, &["rm", "-q"], &p).map(drop),
    }
}

pub fn mark_resolved(dir: &Path, path: &str) -> Result<()> {
    stage(dir, &[path.to_string()])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockChoice {
    Ours,
    Theirs,
    Both,
}

/// Replace conflict block number `block` of `file` with one side (or both).
pub fn resolve_block(dir: &Path, file: &str, block: usize, choice: BlockChoice) -> Result<()> {
    let full = dir.join(file);
    let text = std::fs::read_to_string(&full)?;
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let blocks = super::diff::conflict_blocks(&lines);
    let Some(b) = blocks.get(block) else { bail!("Conflict block not found – file changed?") };
    let ours = &lines[b.start + 1..b.base.unwrap_or(b.mid)];
    let theirs = &lines[b.mid + 1..b.end];
    let mut out = String::with_capacity(text.len());
    lines[..b.start].iter().for_each(|l| out.push_str(l));
    match choice {
        BlockChoice::Ours => ours.iter().for_each(|l| out.push_str(l)),
        BlockChoice::Theirs => theirs.iter().for_each(|l| out.push_str(l)),
        BlockChoice::Both => ours.iter().chain(theirs).for_each(|l| out.push_str(l)),
    }
    lines[b.end + 1..].iter().for_each(|l| out.push_str(l));
    std::fs::write(&full, out)?;
    Ok(())
}

// ---- partial staging ------------------------------------------------------------

/// `git apply` a generated patch: `cached` = to the index, `reverse` =
/// take the changes back out (unstage / discard).
pub fn apply_patch(dir: &Path, patch: &str, cached: bool, reverse: bool) -> Result<()> {
    let mut cmd = git(dir);
    cmd.args(["apply", "--recount", "--whitespace=nowarn"]);
    if cached {
        cmd.arg("--cached");
    }
    if reverse {
        cmd.arg("--reverse");
    }
    cmd.arg("-").stdin(Stdio::piped());
    let mut child = cmd.spawn()?;
    child.stdin.take().unwrap().write_all(patch.as_bytes())?;
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!("git apply: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

// ---- branches ---------------------------------------------------------------------

/// Create `name` at `start` (any revision); optionally switch to it.
pub fn create_branch_at(dir: &Path, name: &str, start: &str, checkout: bool) -> Result<()> {
    if checkout {
        run(dir, &["switch", "-c", name, start]).map(drop)
    } else {
        run(dir, &["branch", name, start]).map(drop)
    }
}

pub fn rename_branch(dir: &Path, old: &str, new: &str) -> Result<()> {
    run(dir, &["branch", "-m", old, new]).map(drop)
}

/// `force` deletes even when the branch isn't merged.
pub fn delete_branch(dir: &Path, name: &str, force: bool) -> Result<()> {
    run(dir, &["branch", if force { "-D" } else { "-d" }, name]).map(drop)
}

/// Delete `branch` on `remote` (`git push <remote> --delete <branch>`).
pub fn delete_remote_branch(dir: &Path, remote: &str, branch: &str) -> Result<()> {
    run(dir, &["push", remote, "--delete", branch]).map(drop)
}

/// `upstream` like "origin/main".
pub fn set_upstream(dir: &Path, branch: &str, upstream: &str) -> Result<()> {
    run(dir, &["branch", &format!("--set-upstream-to={upstream}"), branch]).map(drop)
}

pub fn unset_upstream(dir: &Path, branch: &str) -> Result<()> {
    run(dir, &["branch", "--unset-upstream", branch]).map(drop)
}

/// Push a local branch to its upstream, or to `origin` (setting the
/// upstream) when it has none. `force` = `--force-with-lease`.
pub fn push_branch(dir: &Path, branch: &str, force: bool) -> Result<()> {
    let cfg = |key: &str| run(dir, &["config", "--get", &format!("branch.{branch}.{key}")]).ok().map(|s| s.trim().to_string());
    let mut args: Vec<String> = vec!["push".into()];
    if force {
        args.push("--force-with-lease".into());
    }
    match (cfg("remote"), cfg("merge")) {
        (Some(remote), Some(merge)) if remote != "." => {
            let target = merge.trim_start_matches("refs/heads/").to_string();
            args.extend([remote, format!("refs/heads/{branch}:refs/heads/{target}")]);
        }
        _ => {
            let remote = run(dir, &["remote"])?.lines().find(|r| *r == "origin").map(str::to_string);
            let remote = match remote {
                Some(r) => r,
                None => run(dir, &["remote"])?.lines().next().map(str::to_string).ok_or_else(|| anyhow::anyhow!("No remote configured"))?,
            };
            args.extend(["-u".into(), remote, format!("refs/heads/{branch}:refs/heads/{branch}")]);
        }
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    run(dir, &args).map(drop)
}

// ---- rebase -----------------------------------------------------------------------

/// Rebase local branch `branch` onto `onto` (`git rebase <onto> <branch>`).
pub fn rebase_onto(dir: &Path, onto: &str, branch: &str) -> Result<()> {
    run_env(dir, &["rebase", onto, branch], &[("GIT_EDITOR", "true")]).map(drop)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebaseAction {
    Pick,
    Reword,
    Squash,
    Fixup,
    Drop,
}

impl RebaseAction {
    pub const ALL: [RebaseAction; 5] = [RebaseAction::Pick, RebaseAction::Reword, RebaseAction::Squash, RebaseAction::Fixup, RebaseAction::Drop];
    pub fn label(self) -> &'static str {
        match self {
            RebaseAction::Pick => "Pick",
            RebaseAction::Reword => "Reword",
            RebaseAction::Squash => "Squash",
            RebaseAction::Fixup => "Fixup",
            RebaseAction::Drop => "Drop",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            RebaseAction::Pick => "Keep the commit",
            RebaseAction::Reword => "Keep it, change the message",
            RebaseAction::Squash => "Meld into the commit before, keep both messages",
            RebaseAction::Fixup => "Meld into the commit before, drop this message",
            RebaseAction::Drop => "Remove the commit",
        }
    }
}

/// `git rebase -i` with a prepared todo list (oldest first): the todo is
/// copied in by `GIT_SEQUENCE_EDITOR`, rewords become `pick` + `exec git
/// commit --amend -F <file>`, squash messages are kept as git joins them.
pub fn interactive_rebase(dir: &Path, base: Option<&str>, todo: &[(RebaseAction, String, Option<String>)]) -> Result<()> {
    let git_dir = run(dir, &["rev-parse", "--absolute-git-dir"])?.trim().to_string();
    let git_dir = Path::new(&git_dir);
    let quote = |p: &Path| format!("'{}'", p.to_string_lossy().replace('\\', "/").replace('\'', "'\\''"));
    let mut lines = String::new();
    for (n, (action, sha, msg)) in todo.iter().enumerate() {
        match action {
            RebaseAction::Pick => lines.push_str(&format!("pick {sha}\n")),
            RebaseAction::Squash => lines.push_str(&format!("squash {sha}\n")),
            RebaseAction::Fixup => lines.push_str(&format!("fixup {sha}\n")),
            RebaseAction::Drop => lines.push_str(&format!("drop {sha}\n")),
            RebaseAction::Reword => {
                let file = git_dir.join(format!("gitgud-reword-{n}.txt"));
                std::fs::write(&file, msg.as_deref().unwrap_or("").trim())?;
                lines.push_str(&format!("pick {sha}\nexec git commit --amend --allow-empty -F {}\n", quote(&file)));
            }
        }
    }
    let todo_file = git_dir.join("gitgud-rebase-todo");
    std::fs::write(&todo_file, lines)?;
    let editor = format!("cp {}", quote(&todo_file));
    let mut args = vec!["rebase", "-i"];
    match base {
        Some(b) => args.push(b),
        None => args.push("--root"),
    }
    run_env(dir, &args, &[("GIT_SEQUENCE_EDITOR", &editor), ("GIT_EDITOR", "true")]).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_repo(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("gitgud-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        run(&dir, &["init", "-q", "-b", "main"]).unwrap();
        run(&dir, &["config", "user.name", "T"]).unwrap();
        run(&dir, &["config", "user.email", "t@example.com"]).unwrap();
        run(&dir, &["config", "commit.gpgsign", "false"]).unwrap();
        dir
    }

    fn commit_file(dir: &Path, file: &str, text: &str, msg: &str) -> String {
        std::fs::write(dir.join(file), text).unwrap();
        run(dir, &["add", "-A"]).unwrap();
        run(dir, &["commit", "-q", "-m", msg]).unwrap();
        run(dir, &["rev-parse", "HEAD"]).unwrap().trim().to_string()
    }

    #[test]
    fn undo_redo_via_reflog() {
        use crate::git::{StepKind, undo_state};
        let dir = temp_repo("undo");
        commit_file(&dir, "a", "1", "one");
        let two = commit_file(&dir, "b", "2", "two");
        run(&dir, &["switch", "-q", "-c", "side"]).unwrap();
        let state = |d: &Path| undo_state(&git2::Repository::open(d).unwrap());
        // last action: checkout of side
        let s = state(&dir);
        let u = s.undo.clone().unwrap();
        assert_eq!(u.kind, StepKind::Checkout);
        assert_eq!(u.from.as_deref(), Some("main"));
        assert!(s.redo.is_none());
        undo_step(&dir, &u, false).unwrap();
        assert_eq!(run(&dir, &["branch", "--show-current"]).unwrap().trim(), "main");
        // next undo: the commit "two"; redo: the checkout
        let s = state(&dir);
        assert_eq!(s.undo.as_ref().unwrap().kind, StepKind::Commit);
        assert_eq!(s.redo.as_ref().unwrap().kind, StepKind::Checkout);
        undo_step(&dir, s.undo.as_ref().unwrap(), false).unwrap();
        assert_eq!(run(&dir, &["log", "--format=%s"]).unwrap().trim(), "one");
        assert!(!run(&dir, &["diff", "--cached", "--name-only"]).unwrap().trim().is_empty(), "changes come back staged");
        // redo the commit, then a new action clears redo
        let s = state(&dir);
        assert_eq!(s.redo.as_ref().unwrap().what, "commit \u{201c}two\u{201d}");
        undo_step(&dir, s.redo.as_ref().unwrap(), true).unwrap();
        assert_eq!(run(&dir, &["rev-parse", "HEAD"]).unwrap().trim(), two);
        let s = state(&dir);
        assert_eq!(s.undo.as_ref().unwrap().kind, StepKind::Commit);
        assert_eq!(s.redo.as_ref().unwrap().kind, StepKind::Checkout);
        commit_file(&dir, "c", "3", "three");
        assert!(state(&dir).redo.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn repo_identity() {
        let dir = temp_repo("identity");
        set_identity(&dir, "Grace Hopper", "grace@example.com").unwrap();
        assert_eq!(identity(&dir, true), ("Grace Hopper".to_string(), "grace@example.com".to_string()));
        set_identity(&dir, "", "").unwrap();
        assert_eq!(identity(&dir, true), (String::new(), String::new()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn interactive_rebase_todo() {
        let dir = temp_repo("rebase");
        commit_file(&dir, "a", "1", "one");
        let b = commit_file(&dir, "b", "2", "two");
        let c = commit_file(&dir, "c", "3", "three");
        let d = commit_file(&dir, "d", "4", "four");
        let e = commit_file(&dir, "e", "5", "five");
        let base = run(&dir, &["rev-parse", &format!("{b}^")]).unwrap().trim().to_string();
        let e_sha = e.clone();
        // oldest first: reword two, drop three, swap four/five and fixup five into four
        let todo = vec![
            (RebaseAction::Reword, b, Some("two – reworded\n\nbody".to_string())),
            (RebaseAction::Drop, c, None),
            (RebaseAction::Pick, e, None),
            (RebaseAction::Fixup, d, None),
        ];
        interactive_rebase(&dir, Some(&base), &todo).unwrap();
        let log = run(&dir, &["log", "--format=%s"]).unwrap();
        assert_eq!(log.lines().collect::<Vec<_>>(), vec!["five", "two – reworded", "one"]);
        let files = run(&dir, &["ls-files"]).unwrap();
        assert_eq!(files.lines().collect::<Vec<_>>(), vec!["a", "b", "d", "e"]);
        // the whole rebase is one undo step
        let u = crate::git::undo_state(&git2::Repository::open(&dir).unwrap()).undo.unwrap();
        assert_eq!(u.kind, crate::git::StepKind::Rebase);
        assert_eq!(u.old.to_string(), e_sha);
        undo_step(&dir, &u, false).unwrap();
        assert_eq!(run(&dir, &["rev-parse", "HEAD"]).unwrap().trim(), e_sha);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---- tags -------------------------------------------------------------------------

/// Lightweight tag, or annotated when `message` isn't empty.
pub fn create_tag(dir: &Path, name: &str, sha: &str, message: &str) -> Result<()> {
    if message.trim().is_empty() {
        return run(dir, &["tag", name, sha]).map(drop);
    }
    let mut cmd = git(dir);
    cmd.args(["tag", "-a", name, sha, "-F", "-"]).stdin(Stdio::piped());
    let mut child = cmd.spawn()?;
    child.stdin.take().unwrap().write_all(message.trim().as_bytes())?;
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!("git tag: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

pub fn delete_tag(dir: &Path, name: &str) -> Result<()> {
    run(dir, &["tag", "-d", name]).map(drop)
}

pub fn push_tag(dir: &Path, remote: &str, name: &str) -> Result<()> {
    run(dir, &["push", remote, &format!("refs/tags/{name}")]).map(drop)
}

pub fn push_all_tags(dir: &Path, remote: &str) -> Result<()> {
    run(dir, &["push", remote, "--tags"]).map(drop)
}

pub fn delete_remote_tag(dir: &Path, remote: &str, name: &str) -> Result<()> {
    run(dir, &["push", remote, "--delete", &format!("refs/tags/{name}")]).map(drop)
}

// ---- undo / redo ------------------------------------------------------------------

/// Undo (or redo) one reflog step. Uncommitted work is never thrown away:
/// commits are undone with --soft (their changes come back staged), resets
/// with --mixed, everything else with --keep (git refuses instead of
/// overwriting local changes) or --hard when nothing is uncommitted.
pub fn undo_step(dir: &Path, step: &super::ReflogStep, redo: bool) -> Result<()> {
    use super::StepKind;
    let tag = if redo { super::REDO_TAG } else { super::UNDO_TAG };
    let env = [("GIT_REFLOG_ACTION", tag)];
    if step.kind == StepKind::Checkout {
        let target = if redo { step.to.as_deref() } else { step.from.as_deref() };
        let target = target.ok_or_else(|| anyhow::anyhow!("Unknown checkout target"))?;
        return run_env(dir, &["checkout", target], &env).map(drop);
    }
    let target = (if redo { step.new } else { step.old }).to_string();
    let clean = run(dir, &["status", "--porcelain", "--untracked-files=no"])?.trim().is_empty();
    let mode = match step.kind {
        StepKind::Commit | StepKind::Amend => "--soft",
        _ if clean => "--hard",
        StepKind::Reset => "--mixed",
        _ => "--keep",
    };
    run_env(dir, &["reset", "-q", mode, &target], &env).map(drop)
}

// ---- progress -----------------------------------------------------------------------

/// Live progress of network commands (fetch, pull, push, clone): while a
/// sink is installed on the current thread, those commands run with
/// `--progress` and their stderr is parsed as it arrives.
pub mod progress {
    use anyhow::{Result, bail};
    use std::cell::RefCell;
    use std::io::Read;
    use std::process::Command;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct Progress {
        /// "Receiving objects", "Writing objects", "Resolving deltas" …
        pub phase: String,
        pub percent: Option<u8>,
        /// "1.20 MiB | 512.00 KiB/s"
        pub detail: String,
    }

    pub type Sink = Arc<Mutex<Option<Progress>>>;

    thread_local! {
        static CURRENT: RefCell<Option<Sink>> = const { RefCell::new(None) };
    }

    pub fn current() -> Option<Sink> {
        CURRENT.with(|c| c.borrow().clone())
    }

    /// Run `f` with `sink` receiving progress of the git commands it starts.
    pub fn with<T>(sink: &Sink, f: impl FnOnce() -> T) -> T {
        CURRENT.with(|c| *c.borrow_mut() = Some(sink.clone()));
        let out = f();
        CURRENT.with(|c| *c.borrow_mut() = None);
        out
    }

    /// "remote: Counting objects:  45% (450/1000), 1.20 MiB | 1 MiB/s"
    pub fn parse(line: &str) -> Option<Progress> {
        let line = line.trim().trim_start_matches("remote:").trim();
        let (phase, rest) = line.split_once(':')?;
        let rest = rest.trim();
        let pct_end = rest.find('%')?;
        let percent = rest[..pct_end].trim().parse::<u8>().ok()?;
        let detail = rest[pct_end + 1..]
            .split_once(')')
            .map(|(_, d)| d)
            .unwrap_or("")
            .trim_start_matches(',')
            .trim()
            .trim_end_matches(", done.")
            .trim_end_matches("done.")
            .trim()
            .to_string();
        Some(Progress { phase: phase.trim().to_string(), percent: Some(percent), detail })
    }

    /// Progress summaries without a percentage ("Enumerating objects: 8,
    /// done.", "Total 5 (delta 2), reused 0 …") – not worth showing.
    fn is_chatter(line: &str) -> bool {
        let l = line.trim().trim_start_matches("remote:").trim();
        ["Enumerating objects", "Counting objects", "Compressing objects", "Writing objects", "Receiving objects", "Resolving deltas", "Delta compression", "Total "]
            .iter()
            .any(|p| l.starts_with(p))
    }

    pub(super) fn run(mut cmd: Command, args: &[&str], envs: &[(&str, &str)], sink: &Sink) -> Result<String> {
        let mut all: Vec<&str> = vec![args[0], "--progress"];
        all.extend(&args[1..]);
        cmd.args(&all);
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn()?;
        let mut stdout = child.stdout.take().unwrap();
        let out_thread = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = stdout.read_to_string(&mut s);
            s
        });
        // stderr: progress lines end with \r, messages with \n
        let mut stderr = child.stderr.take().unwrap();
        let mut messages = Vec::new();
        let mut line = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = stderr.read(&mut buf)?;
            if n == 0 {
                break;
            }
            for &b in &buf[..n] {
                if b == b'\r' || b == b'\n' {
                    let text = String::from_utf8_lossy(&line).to_string();
                    line.clear();
                    match parse(&text) {
                        Some(p) => *sink.lock().unwrap() = Some(p),
                        None if !text.trim().is_empty() && !is_chatter(&text) => messages.push(text),
                        None => {}
                    }
                } else {
                    line.push(b);
                }
            }
        }
        if !line.is_empty() {
            messages.push(String::from_utf8_lossy(&line).to_string());
        }
        let status = child.wait()?;
        let stdout = out_thread.join().unwrap_or_default();
        *sink.lock().unwrap() = None;
        if !status.success() {
            let err = messages.join("\n");
            let msg = if err.trim().is_empty() { stdout.trim().to_string() } else { err.trim().to_string() };
            bail!("git {}: {}", args[0], msg);
        }
        Ok(stdout)
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn parses_progress() {
            let p = super::parse("Receiving objects:  45% (450/1000), 1.20 MiB | 1.00 MiB/s").unwrap();
            assert_eq!((p.phase.as_str(), p.percent, p.detail.as_str()), ("Receiving objects", Some(45), "1.20 MiB | 1.00 MiB/s"));
            let p = super::parse("remote: Counting objects: 100% (5/5), done.").unwrap();
            assert_eq!((p.phase.as_str(), p.percent, p.detail.as_str()), ("Counting objects", Some(100), ""));
            assert!(super::parse("To github.com:me/repo.git").is_none());
            assert!(super::is_chatter("Enumerating objects: 8, done."));
            assert!(super::is_chatter("remote: Total 5 (delta 2), reused 0 (delta 0)"));
            assert!(!super::is_chatter("fatal: could not read Username for 'https://github.com'"));
        }
    }
}
