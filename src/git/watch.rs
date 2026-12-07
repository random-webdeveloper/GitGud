//! Filesystem watcher for one repository.
//!
//! Cheap by design:
//! - ignored top-level directories (target/, node_modules/, …) are never
//!   watched, so build output can't flood us;
//! - inside the git dir only refs, HEAD, index and friends count; the
//!   object database, logs and lock files are filtered out;
//! - the UI side debounces the resulting change notifications.

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use git2::Repository;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// A tracked / untracked file or the index changed: status refresh.
    Workdir,
    /// HEAD, a ref, packed-refs, FETCH_HEAD, … changed: full reload.
    GitMeta,
    /// A new top-level directory appeared and needs its own watch.
    NewDir(PathBuf),
}

pub struct RepoWatcher {
    watcher: Arc<Mutex<RecommendedWatcher>>,
    workdir: Option<PathBuf>,
}

impl RepoWatcher {
    /// Start watching a newly created top-level directory (unless ignored).
    pub fn add_dir(&self, dir: &Path) {
        if let Some(wd) = &self.workdir {
            if let Ok(repo) = Repository::open(wd) {
                if let Ok(rel) = dir.strip_prefix(wd) {
                    if repo.is_path_ignored(rel).unwrap_or(false) {
                        return;
                    }
                }
            }
        }
        let _ = self.watcher.lock().unwrap().watch(dir, RecursiveMode::Recursive);
    }
}

struct Filter {
    repo: Repository,
    workdir: Option<PathBuf>,
    gitdir: PathBuf,
    commondir: PathBuf,
    /// first path component → ignored?
    top_ignored: HashMap<String, bool>,
}

impl Filter {
    fn classify(&mut self, path: &Path, is_create: bool) -> Option<Change> {
        for gd in [&self.gitdir, &self.commondir] {
            if let Ok(rel) = path.strip_prefix(gd) {
                let rel_s = rel.to_string_lossy();
                let first = rel.components().next().map(|c| c.as_os_str().to_string_lossy().to_string()).unwrap_or_default();
                if rel_s.ends_with(".lock")
                    || matches!(first.as_str(), "objects" | "logs" | "hooks" | "lfs" | "modules" | "info")
                {
                    return None;
                }
                return Some(if first == "index" { Change::Workdir } else { Change::GitMeta });
            }
        }
        let wd = self.workdir.as_ref()?;
        let rel = path.strip_prefix(wd).ok()?;
        let first = rel.components().next()?.as_os_str().to_string_lossy().to_string();
        if first == ".git" {
            return None;
        }
        let repo = &self.repo;
        let top_ignored = *self.top_ignored.entry(first.clone()).or_insert_with(|| {
            repo.is_path_ignored(Path::new(&first)).unwrap_or(false)
                || repo.is_path_ignored(Path::new(&format!("{first}/"))).unwrap_or(false)
        });
        if top_ignored {
            return None;
        }
        if rel.components().count() == 1 && is_create && path.is_dir() {
            self.top_ignored.remove(&first);
            return Some(Change::NewDir(path.to_path_buf()));
        }
        if self.repo.is_path_ignored(rel).unwrap_or(false) {
            return None;
        }
        Some(Change::Workdir)
    }
}

/// Set up watches. Call on a background thread: registering recursive watches
/// on a big tree takes a moment.
pub fn watch(path: &Path) -> anyhow::Result<(RepoWatcher, UnboundedReceiver<Change>)> {
    let repo = Repository::open(path)?;
    let workdir = repo.workdir().map(Path::to_path_buf);
    let gitdir = repo.path().to_path_buf();
    let commondir = repo.commondir().to_path_buf();

    let (tx, rx): (UnboundedSender<Change>, _) = unbounded();
    let mut filter = Filter {
        repo: Repository::open(path)?,
        workdir: workdir.clone(),
        gitdir: gitdir.clone(),
        commondir: commondir.clone(),
        top_ignored: HashMap::new(),
    };
    let watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
        let Ok(event) = res else {
            // overflow or similar: be safe and reload everything
            let _ = tx.unbounded_send(Change::GitMeta);
            return;
        };
        if event.kind.is_access() {
            return;
        }
        let is_create = event.kind.is_create();
        let mut sent_workdir = false;
        let mut sent_meta = false;
        for p in &event.paths {
            match filter.classify(p, is_create) {
                Some(Change::Workdir) if !sent_workdir => {
                    sent_workdir = true;
                    let _ = tx.unbounded_send(Change::Workdir);
                }
                Some(Change::GitMeta) if !sent_meta => {
                    sent_meta = true;
                    let _ = tx.unbounded_send(Change::GitMeta);
                }
                Some(c @ Change::NewDir(_)) => {
                    let _ = tx.unbounded_send(c);
                }
                _ => {}
            }
        }
    })?;
    let watcher = Arc::new(Mutex::new(watcher));

    {
        let mut w = watcher.lock().unwrap();
        w.watch(&gitdir, RecursiveMode::NonRecursive)?;
        if commondir != gitdir {
            w.watch(&commondir, RecursiveMode::NonRecursive)?;
        }
        let refs = commondir.join("refs");
        if refs.is_dir() {
            w.watch(&refs, RecursiveMode::Recursive)?;
        }
        if let Some(wd) = &workdir {
            w.watch(wd, RecursiveMode::NonRecursive)?;
            for entry in std::fs::read_dir(wd)?.flatten() {
                let p = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();
                if name == ".git" || !p.is_dir() {
                    continue;
                }
                let ignored = repo.is_path_ignored(Path::new(&name)).unwrap_or(false)
                    || repo.is_path_ignored(Path::new(&format!("{name}/"))).unwrap_or(false);
                if !ignored {
                    // a single unreadable dir must not break the whole watcher
                    let _ = w.watch(&p, RecursiveMode::Recursive);
                }
            }
        }
    }

    Ok((RepoWatcher { watcher, workdir }, rx))
}
