//! Per-file diff, full content and history.

use anyhow::Result;
use git2::{DiffFormat, DiffOptions, Oid, Repository, Sort};
use std::collections::HashSet;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileSource {
    Commit(Oid),
    Unstaged,
    Staged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Hunk,
    Context,
    Add,
    Del,
}

#[derive(Clone, Debug)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
    /// the line ended with "\r\n" (needed to rebuild exact patches)
    pub cr: bool,
    /// followed by "\ No newline at end of file"
    pub no_eol: bool,
}

/// One `@@` hunk of `FileData::diff`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HunkInfo {
    /// index of the `Hunk` line in `diff`
    pub line: usize,
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
}

#[derive(Clone, Debug, Default)]
pub struct FileData {
    pub diff: Vec<DiffLine>,
    /// Full file (the "after" side; the "before" side for deleted files)
    pub content: Vec<String>,
    /// the "before" side (for highlighting removed lines)
    pub old_content: Vec<String>,
    /// New-side line numbers that were added / changed
    pub added: HashSet<u32>,
    pub deleted_file: bool,
    pub binary: bool,
    pub additions: usize,
    pub deletions: usize,
    /// Set for image files: raw bytes of both sides for a visual preview.
    pub image: Option<ImagePreview>,
    pub hunks: Vec<HunkInfo>,
    /// 'A' new / untracked, 'D' deleted, 'M' anything else
    pub status: char,
    /// git file mode of the new (or deleted) side, e.g. 0o100644
    pub mode: u32,
}

#[derive(Clone, Debug)]
pub struct ImagePreview {
    /// lower-case file extension (png, jpg, svg, …)
    pub ext: String,
    pub old: Option<Vec<u8>>,
    pub new: Option<Vec<u8>>,
}

const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "svg"];
const MAX_IMAGE_BYTES: usize = 50 * 1024 * 1024;

pub fn image_ext(file: &str) -> Option<String> {
    let ext = Path::new(file).extension()?.to_str()?.to_ascii_lowercase();
    IMAGE_EXTS.contains(&ext.as_str()).then_some(ext)
}

fn blob_bytes(repo: &Repository, tree: Option<&git2::Tree>, file: &str) -> Option<Vec<u8>> {
    let id = tree?.get_path(Path::new(file)).ok()?.id();
    let blob = repo.find_blob(id).ok()?;
    (blob.size() <= MAX_IMAGE_BYTES).then(|| blob.content().to_vec())
}

fn index_bytes(repo: &Repository, file: &str) -> Option<Vec<u8>> {
    let id = repo.index().ok()?.get_path(Path::new(file), 0)?.id;
    let blob = repo.find_blob(id).ok()?;
    (blob.size() <= MAX_IMAGE_BYTES).then(|| blob.content().to_vec())
}

/// Both sides of an image file for the given source.
fn image_sides(repo: &Repository, path: &Path, source: FileSource, file: &str) -> Result<(Option<Vec<u8>>, Option<Vec<u8>>)> {
    let head_tree = repo.head().ok().and_then(|h| h.peel_to_tree().ok());
    Ok(match source {
        FileSource::Commit(oid) => {
            let c = repo.find_commit(oid)?;
            let parent = c.parent(0).ok().and_then(|p| p.tree().ok());
            (blob_bytes(repo, parent.as_ref(), file), blob_bytes(repo, Some(&c.tree()?), file))
        }
        FileSource::Staged => (blob_bytes(repo, head_tree.as_ref(), file), index_bytes(repo, file)),
        FileSource::Unstaged => {
            let old = index_bytes(repo, file).or_else(|| blob_bytes(repo, head_tree.as_ref(), file));
            let full = repo.workdir().unwrap_or(path).join(file);
            let new = std::fs::read(full).ok().filter(|b| b.len() <= MAX_IMAGE_BYTES);
            (old, new)
        }
    })
}

#[derive(Clone, Debug)]
pub struct HistoryEntry {
    pub oid: Oid,
    pub short: String,
    pub summary: String,
    pub author: String,
    pub time: i64,
}

fn blob_text(repo: &Repository, id: Oid) -> Option<(String, bool)> {
    let blob = repo.find_blob(id).ok()?;
    Some(bytes_to_text(blob.content()))
}

fn bytes_to_text(bytes: &[u8]) -> (String, bool) {
    if bytes.iter().take(8000).any(|b| *b == 0) {
        (String::new(), true)
    } else {
        (String::from_utf8_lossy(bytes).to_string(), false)
    }
}

/// Stashes made with -u keep untracked files in a third parent: that
/// parent's tree, if `file` is only there.
fn stash_untracked_tree<'r>(repo: &'r Repository, c: &git2::Commit, file: &str) -> Option<git2::Tree<'r>> {
    if c.parent_count() != 3 || c.tree().ok()?.get_path(Path::new(file)).is_ok() {
        return None;
    }
    let t = repo.find_commit(c.parent_id(2).ok()?).ok()?.tree().ok()?;
    t.get_path(Path::new(file)).is_ok().then_some(t)
}

pub fn load_file(path: &Path, source: FileSource, file: &str, ignore_ws: bool) -> Result<FileData> {
    let repo = Repository::open(path)?;
    let mut opts = DiffOptions::new();
    opts.ignore_whitespace(ignore_ws);
    opts.pathspec(file)
        .disable_pathspec_match(true)
        .context_lines(3)
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .show_untracked_content(true);

    let head_tree = repo.head().ok().and_then(|h| h.peel_to_tree().ok());
    let diff = match source {
        FileSource::Commit(oid) => {
            let c = repo.find_commit(oid)?;
            match stash_untracked_tree(&repo, &c, file) {
                Some(t) => repo.diff_tree_to_tree(None, Some(&t), Some(&mut opts))?,
                None => {
                    let parent = c.parent(0).ok().map(|p| p.tree()).transpose()?;
                    repo.diff_tree_to_tree(parent.as_ref(), Some(&c.tree()?), Some(&mut opts))?
                }
            }
        }
        FileSource::Staged => repo.diff_tree_to_index(head_tree.as_ref(), None, Some(&mut opts))?,
        FileSource::Unstaged => repo.diff_index_to_workdir(None, Some(&mut opts))?,
    };

    let mut data = FileData { status: 'M', ..Default::default() };
    let mut binary = false;
    diff.print(DiffFormat::Patch, |delta, hunk, line| {
        if delta.flags().is_binary() {
            binary = true;
        }
        match delta.status() {
            git2::Delta::Deleted => {
                data.deleted_file = true;
                data.status = 'D';
                data.mode = u32::from(delta.old_file().mode());
            }
            git2::Delta::Added | git2::Delta::Untracked => {
                data.status = 'A';
                data.mode = u32::from(delta.new_file().mode());
            }
            _ => data.mode = u32::from(delta.new_file().mode()),
        }
        let raw = String::from_utf8_lossy(line.content());
        let cr = raw.ends_with("\r\n");
        let text = raw.trim_end_matches(['\n', '\r']).to_string();
        let kind = match line.origin() {
            'H' => LineKind::Hunk,
            '+' => LineKind::Add,
            '-' => LineKind::Del,
            ' ' => LineKind::Context,
            'B' => {
                binary = true;
                return true;
            }
            // "\ No newline at end of file" belongs to the line before
            '=' | '>' | '<' => {
                if let Some(l) = data.diff.last_mut() {
                    l.no_eol = true;
                }
                return true;
            }
            _ => return true,
        };
        if kind == LineKind::Hunk {
            if let Some(h) = hunk {
                data.hunks.push(HunkInfo {
                    line: data.diff.len(),
                    old_start: h.old_start(),
                    old_lines: h.old_lines(),
                    new_start: h.new_start(),
                    new_lines: h.new_lines(),
                });
            }
        }
        match kind {
            LineKind::Add => {
                data.additions += 1;
                if let Some(n) = line.new_lineno() {
                    data.added.insert(n);
                }
            }
            LineKind::Del => data.deletions += 1,
            _ => {}
        }
        data.diff.push(DiffLine { kind, old: line.old_lineno(), new: line.new_lineno(), text, cr, no_eol: false });
        true
    })?;

    // Full content
    let text = match source {
        FileSource::Commit(oid) => {
            let c = repo.find_commit(oid)?;
            let in_tree = |t: &git2::Tree| t.get_path(Path::new(file)).ok().map(|e| e.id());
            let id = in_tree(&c.tree()?)
                .or_else(|| stash_untracked_tree(&repo, &c, file).and_then(|t| in_tree(&t)))
                .or_else(|| c.parent(0).ok().and_then(|p| p.tree().ok()).and_then(|t| in_tree(&t)));
            id.and_then(|id| blob_text(&repo, id))
        }
        FileSource::Staged => {
            let index = repo.index()?;
            let id = index
                .get_path(Path::new(file), 0)
                .map(|e| e.id)
                .or_else(|| head_tree.as_ref().and_then(|t| t.get_path(Path::new(file)).ok()).map(|e| e.id()));
            id.and_then(|id| blob_text(&repo, id))
        }
        FileSource::Unstaged => {
            let full = repo.workdir().unwrap_or(path).join(file);
            match std::fs::read(&full) {
                Ok(bytes) => Some(bytes_to_text(&bytes)),
                Err(_) => repo.index()?.get_path(Path::new(file), 0).and_then(|e| blob_text(&repo, e.id)),
            }
        }
    };
    if let Some((text, bin)) = text {
        binary |= bin;
        data.content = text.lines().map(str::to_string).collect();
    }
    // "before" side: parent commit / HEAD / index
    let in_tree = |t: &git2::Tree| t.get_path(Path::new(file)).ok().map(|e| e.id());
    let old_id = match source {
        FileSource::Commit(oid) => repo.find_commit(oid)?.parent(0).ok().and_then(|p| p.tree().ok()).and_then(|t| in_tree(&t)),
        FileSource::Staged => head_tree.as_ref().and_then(in_tree),
        FileSource::Unstaged => repo
            .index()?
            .get_path(Path::new(file), 0)
            .map(|e| e.id)
            .or_else(|| head_tree.as_ref().and_then(in_tree)),
    };
    if let Some((text, false)) = old_id.and_then(|id| blob_text(&repo, id)) {
        data.old_content = text.lines().map(str::to_string).collect();
    }
    if let Some(ext) = image_ext(file) {
        let (old, new) = image_sides(&repo, path, source, file)?;
        data.image = Some(ImagePreview { ext, old, new });
    }
    data.binary = binary;
    if binary {
        data.diff.clear();
        data.content.clear();
        data.old_content.clear();
    }
    Ok(data)
}

/// Commits on any branch, remote branch or tag that changed `file`
/// (compared to the first parent).
pub fn file_history(path: &Path, file: &str) -> Result<Vec<HistoryEntry>> {
    let repo = Repository::open(path)?;
    let mut walk = repo.revwalk()?;
    walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;
    let _ = walk.push_head();
    for glob in ["refs/heads", "refs/remotes", "refs/tags"] {
        let _ = walk.push_glob(glob);
    }
    let p = Path::new(file);
    let mut out = Vec::new();
    for oid in walk.take(50_000) {
        let oid = oid?;
        let c = repo.find_commit(oid)?;
        let mine = c.tree()?.get_path(p).ok().map(|e| e.id());
        let theirs = c.parent(0).ok().and_then(|pc| pc.tree().ok()).and_then(|t| t.get_path(p).ok()).map(|e| e.id());
        if mine != theirs {
            out.push(HistoryEntry {
                oid,
                short: oid.to_string()[..7].to_string(),
                summary: c.summary().unwrap_or("").to_string(),
                author: c.author().name().unwrap_or("?").to_string(),
                time: c.time().seconds(),
            });
            if out.len() >= 1000 {
                break;
            }
        }
    }
    Ok(out)
}

// ---- blame ------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct BlameLine {
    /// `None` = not committed yet
    pub oid: Option<Oid>,
    pub short: String,
    pub author: String,
    pub time: i64,
    pub summary: String,
    /// first line of a run from the same commit (shows the details)
    pub first: bool,
}

/// Who last touched each line: at `oid` for a commit, at HEAD plus the
/// index / working copy contents otherwise.
pub fn blame(path: &Path, source: FileSource, file: &str) -> Result<Vec<BlameLine>> {
    let repo = Repository::open(path)?;
    let mut opts = git2::BlameOptions::new();
    if let FileSource::Commit(oid) = source {
        opts.newest_commit(oid);
    }
    let base = repo.blame_file(Path::new(file), Some(&mut opts))?;
    let buffer = match source {
        FileSource::Commit(_) => None,
        FileSource::Staged => {
            let id = repo.index()?.get_path(Path::new(file), 0).map(|e| e.id);
            id.and_then(|id| repo.find_blob(id).ok()).map(|b| b.content().to_vec())
        }
        FileSource::Unstaged => std::fs::read(repo.workdir().unwrap_or(path).join(file)).ok(),
    };
    let blame = match &buffer {
        Some(b) => base.blame_buffer(b)?,
        None => base,
    };
    let lines = match &buffer {
        Some(b) => bytes_to_text(b).0.lines().count(),
        None => blame.iter().map(|h| h.final_start_line() + h.lines_in_hunk() - 1).max().unwrap_or(0),
    };
    let mut cache: std::collections::HashMap<Oid, (String, String, i64)> = Default::default();
    let mut out = Vec::with_capacity(lines);
    let mut prev: Option<Option<Oid>> = None;
    for n in 1..=lines {
        let hunk = blame.get_line(n);
        let oid = hunk.as_ref().map(|h| h.final_commit_id()).filter(|o| !o.is_zero());
        let (author, summary, time) = match oid {
            Some(o) => cache
                .entry(o)
                .or_insert_with(|| {
                    repo.find_commit(o)
                        .map(|c| (c.author().name().unwrap_or("?").to_string(), c.summary().unwrap_or("").to_string(), c.time().seconds()))
                        .unwrap_or_default()
                })
                .clone(),
            None => ("You".to_string(), "Not committed yet".to_string(), 0),
        };
        out.push(BlameLine {
            oid,
            short: oid.map(|o| o.to_string()[..7].to_string()).unwrap_or_default(),
            author,
            time,
            summary,
            first: prev != Some(oid),
        });
        prev = Some(oid);
    }
    Ok(out)
}

// ---- partial staging -------------------------------------------------------------

/// Build a patch from the selected lines of `data.diff` for `git apply`.
///
/// `reverse` is for patches that are applied with `--reverse` (unstage,
/// discard): unselected `+` lines then stay as context and unselected `-`
/// lines are dropped; forward (stage) it's the other way round.
/// Returns `None` when the selection contains no change.
pub fn build_patch(data: &FileData, path: &str, selected: impl Fn(usize) -> bool, reverse: bool) -> Option<String> {
    let mut body = String::new();
    let mut delta: i64 = 0;
    for (n, h) in data.hunks.iter().enumerate() {
        let end = data.hunks.get(n + 1).map(|x| x.line).unwrap_or(data.diff.len());
        let mut lines: Vec<(char, &DiffLine)> = Vec::new();
        for ix in h.line + 1..end {
            let l = &data.diff[ix];
            let sel = selected(ix);
            let c = match (l.kind, sel, reverse) {
                (LineKind::Context, _, _) => ' ',
                (LineKind::Add, true, _) => '+',
                (LineKind::Del, true, _) => '-',
                (LineKind::Add, false, false) | (LineKind::Del, false, true) => continue,
                (LineKind::Add, false, true) | (LineKind::Del, false, false) => ' ',
                (LineKind::Hunk, _, _) => continue,
            };
            lines.push((c, l));
        }
        if !lines.iter().any(|(c, _)| *c != ' ') {
            continue;
        }
        let old_n = lines.iter().filter(|(c, _)| *c != '+').count() as i64;
        let new_n = lines.iter().filter(|(c, _)| *c != '-').count() as i64;
        // The side that matches the file being patched keeps its original
        // position (old side forward, new side for --reverse); the other one
        // is shifted by what earlier hunks of this patch add or remove.
        let (old_start, new_start) = if reverse {
            let ns = h.new_start as i64;
            (if old_n == 0 { 0 } else { (ns + delta).max(1) }, ns)
        } else {
            let os = h.old_start as i64;
            (os, if new_n == 0 { 0 } else { (os + delta).max(1) })
        };
        delta += if reverse { old_n - new_n } else { new_n - old_n };
        body.push_str(&format!("@@ -{old_start},{old_n} +{new_start},{new_n} @@\n"));
        for (c, l) in lines {
            body.push(c);
            body.push_str(&l.text);
            body.push_str(if l.cr { "\r\n" } else { "\n" });
            if l.no_eol {
                body.push_str("\\ No newline at end of file\n");
            }
        }
    }
    if body.is_empty() {
        return None;
    }
    let mode = if data.mode == 0 { 0o100644 } else { data.mode };
    let header = match data.status {
        'A' => format!("diff --git a/{path} b/{path}\nnew file mode {mode:o}\n--- /dev/null\n+++ b/{path}\n"),
        'D' => format!("diff --git a/{path} b/{path}\ndeleted file mode {mode:o}\n--- a/{path}\n+++ /dev/null\n"),
        _ => format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n"),
    };
    Some(header + &body)
}

/// Index range (into `diff`) of the hunk that contains line `ix`.
pub fn hunk_range(data: &FileData, ix: usize) -> Option<std::ops::Range<usize>> {
    let n = data.hunks.iter().rposition(|h| h.line <= ix)?;
    let end = data.hunks.get(n + 1).map(|x| x.line).unwrap_or(data.diff.len());
    Some(data.hunks[n].line..end)
}

// ---- hosted diffs ------------------------------------------------------------------

/// The hunks of a unified diff as the hoster APIs send them (only the `@@`
/// sections, maybe preceded by `---` / `+++` lines) in the same form as a
/// local diff, so they render the same way.
pub fn parse_patch(patch: &str, status: char) -> FileData {
    let mut data = FileData { status, deleted_file: status == 'D', ..Default::default() };
    let (mut old, mut new) = (0u32, 0u32);
    let mut in_hunk = false;
    for raw in patch.split('\n') {
        let cr = raw.ends_with('\r');
        let line = raw.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("@@") {
            // "@@ -12,7 +12,9 @@ fn context"
            let mut nums = rest.split_whitespace();
            let range = |s: Option<&str>, sign: char| -> (u32, u32) {
                let s = s.and_then(|s| s.strip_prefix(sign)).unwrap_or("0");
                let (start, len) = s.split_once(',').unwrap_or((s, "1"));
                (start.parse().unwrap_or(0), len.parse().unwrap_or(1))
            };
            let (os, ol) = range(nums.next(), '-');
            let (ns, nl) = range(nums.next(), '+');
            data.hunks.push(HunkInfo { line: data.diff.len(), old_start: os, old_lines: ol, new_start: ns, new_lines: nl });
            data.diff.push(DiffLine { kind: LineKind::Hunk, old: None, new: None, text: line.to_string(), cr: false, no_eol: false });
            (old, new) = (os, ns);
            in_hunk = true;
            continue;
        }
        if !in_hunk {
            continue; // "diff --git", "---", "+++", index lines
        }
        let (kind, text) = match line.chars().next() {
            Some('+') => (LineKind::Add, &line[1..]),
            Some('-') => (LineKind::Del, &line[1..]),
            Some(' ') => (LineKind::Context, &line[1..]),
            Some('\\') => {
                if let Some(l) = data.diff.last_mut() {
                    l.no_eol = true;
                }
                continue;
            }
            // a trailing newline of the patch, or an empty context line some servers send without its space
            None if data.hunks.last().is_some_and(|h| old >= h.old_start + h.old_lines && new >= h.new_start + h.new_lines) => continue,
            None => (LineKind::Context, ""),
            Some(_) => continue,
        };
        let (o, n) = match kind {
            LineKind::Add => {
                new += 1;
                data.additions += 1;
                data.added.insert(new - 1);
                (None, Some(new - 1))
            }
            LineKind::Del => {
                old += 1;
                data.deletions += 1;
                (Some(old - 1), None)
            }
            _ => {
                old += 1;
                new += 1;
                (Some(old - 1), Some(new - 1))
            }
        };
        data.diff.push(DiffLine { kind, old: o, new: n, text: text.to_string(), cr, no_eol: false });
    }
    data
}

// ---- conflict markers ------------------------------------------------------------

/// Line indices of one `<<<<<<<` … `>>>>>>>` block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConflictBlock {
    pub start: usize,
    /// `|||||||` (diff3 / zdiff3 base section)
    pub base: Option<usize>,
    /// `=======`
    pub mid: usize,
    pub end: usize,
}

fn is_marker(line: &str, c: char) -> bool {
    let line = line.trim_end_matches(['\n', '\r']);
    line.len() >= 7 && line.chars().take(7).all(|x| x == c) && (line.len() == 7 || line[7..].starts_with(' '))
}

pub fn conflict_blocks<S: AsRef<str>>(lines: &[S]) -> Vec<ConflictBlock> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if is_marker(lines[i].as_ref(), '<') {
            let start = i;
            let (mut base, mut mid) = (None, None);
            let mut j = i + 1;
            while j < lines.len() {
                let l = lines[j].as_ref();
                if is_marker(l, '<') {
                    break; // malformed: restart at this marker
                } else if mid.is_none() && base.is_none() && is_marker(l, '|') {
                    base = Some(j);
                } else if mid.is_none() && l.trim_end_matches(['\n', '\r']) == "=======" {
                    mid = Some(j);
                } else if let (Some(m), true) = (mid, is_marker(l, '>')) {
                    out.push(ConflictBlock { start, base, mid: m, end: j });
                    break;
                }
                j += 1;
            }
            i = if out.last().is_some_and(|b| b.start == start) { j + 1 } else { j.max(i + 1) };
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(kind: LineKind, text: &str) -> DiffLine {
        DiffLine { kind, old: None, new: None, text: text.into(), cr: false, no_eol: false }
    }

    #[test]
    fn partial_patch() {
        let data = FileData {
            diff: vec![
                line(LineKind::Hunk, "@@ -1,3 +1,3 @@"),
                line(LineKind::Context, "a"),
                line(LineKind::Del, "b"),
                line(LineKind::Add, "B"),
                line(LineKind::Add, "C"),
                line(LineKind::Context, "c"),
            ],
            hunks: vec![HunkInfo { line: 0, old_start: 1, old_lines: 3, new_start: 1, new_lines: 4 }],
            status: 'M',
            ..Default::default()
        };
        // stage only "+C": "-b" becomes context, "+B" is dropped
        let p = build_patch(&data, "f", |i| i == 4, false).unwrap();
        assert!(p.ends_with("@@ -1,3 +1,4 @@\n a\n b\n+C\n c\n"), "{p}");
        // unstage only "-b": "+B" / "+C" stay as context
        let p = build_patch(&data, "f", |i| i == 2, true).unwrap();
        assert!(p.ends_with("@@ -1,5 +1,4 @@\n a\n-b\n B\n C\n c\n"), "{p}");
        assert!(build_patch(&data, "f", |i| i == 1, false).is_none());
    }

    #[test]
    fn hosted_patch() {
        let d = parse_patch("@@ -1,3 +1,4 @@ fn x\n a\n-b\n+B\n+C\n c\n@@ -10 +11,0 @@\n-z\n\\ No newline at end of file\n", 'M');
        let kinds: Vec<LineKind> = d.diff.iter().map(|l| l.kind).collect();
        use LineKind::*;
        assert_eq!(kinds, vec![Hunk, Context, Del, Add, Add, Context, Hunk, Del]);
        assert_eq!((d.additions, d.deletions), (2, 2));
        assert_eq!((d.diff[1].old, d.diff[1].new), (Some(1), Some(1)));
        assert_eq!((d.diff[3].old, d.diff[3].new), (None, Some(2)));
        assert_eq!((d.diff[5].old, d.diff[5].new), (Some(3), Some(4)));
        assert_eq!(d.diff[7].old, Some(10));
        assert!(d.diff[7].no_eol);
        assert_eq!(d.hunks.len(), 2);
    }

    #[test]
    fn finds_blocks() {
        let l = ["a", "<<<<<<< HEAD", "x", "=======", "y", ">>>>>>> b", "c", "<<<<<<< HEAD", "1", "||||||| base", "0", "=======", "2", ">>>>>>> b"];
        let b = conflict_blocks(&l);
        assert_eq!(b, vec![
            ConflictBlock { start: 1, base: None, mid: 3, end: 5 },
            ConflictBlock { start: 7, base: Some(9), mid: 11, end: 13 },
        ]);
    }
}
