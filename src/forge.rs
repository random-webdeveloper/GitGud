//! Pull requests (GitHub) and merge requests (GitLab) of a repository's
//! remote, through the hosters' REST APIs.
//!
//! - The hoster is recognised from the remote URL and the connected
//!   accounts: an account for the remote's host decides GitHub or GitLab
//!   (that covers self-hosted GitLab); without one only github.com and hosts
//!   with "gitlab" in their name are recognised, so the sidebar can say that
//!   an account is missing.
//! - Everything here blocks (network, keyring): call it from a background
//!   executor.

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::Value;

use crate::accounts::{self, AGENT, Account, Provider};

/// The hosted repository behind a remote.
#[derive(Clone, Debug, PartialEq)]
pub struct Remote {
    pub provider: Provider,
    pub host: String,
    /// "owner/name", GitLab: "group/sub/name"
    pub path: String,
    /// account used for the API; `None` = none connected for this host
    pub account: Option<Account>,
}

impl Remote {
    /// "Pull requests" / "Merge requests"
    pub fn noun(&self) -> &'static str {
        match self.provider {
            Provider::GitHub => "Pull Requests",
            Provider::GitLab => "Merge Requests",
        }
    }

    /// "#12" / "!12"
    pub fn number_label(&self, n: u64) -> String {
        match self.provider {
            Provider::GitHub => format!("#{n}"),
            Provider::GitLab => format!("!{n}"),
        }
    }

    fn api(&self) -> String {
        match self.provider {
            Provider::GitHub if self.host == "github.com" => format!("https://api.github.com/repos/{}", self.path),
            Provider::GitHub => format!("https://{}/api/v3/repos/{}", self.host, self.path),
            Provider::GitLab => format!("https://{}/api/v4/projects/{}", self.host, encode_path(&self.path)),
        }
    }
}

/// Which hoster serves `url`, judged by the connected accounts. `None` for
/// remotes that are neither GitHub nor GitLab (or local paths).
pub fn detect(url: &str, accounts: &[Account]) -> Option<Remote> {
    let (host, path) = split_remote_url(url)?;
    let account = accounts.iter().find(|a| a.host.eq_ignore_ascii_case(&host)).cloned();
    let provider = match &account {
        Some(a) => a.provider,
        None if host == "github.com" => Provider::GitHub,
        None if host.contains("gitlab") => Provider::GitLab,
        None => return None,
    };
    Some(Remote { provider, host, path, account })
}

/// (host, "owner/name") of https://host/owner/name.git, git@host:owner/name,
/// ssh://git@host:2222/owner/name.git …
fn split_remote_url(url: &str) -> Option<(String, String)> {
    let url = url.trim();
    let (host, path) = if let Some((_, rest)) = url.split_once("://") {
        let rest = rest.rsplit_once('@').map(|(_, r)| r).unwrap_or(rest);
        let (authority, path) = rest.split_once('/')?;
        (authority.split(':').next()?.to_string(), path.to_string())
    } else {
        // scp-like: [user@]host:path
        let rest = url.rsplit_once('@').map(|(_, r)| r).unwrap_or(url);
        let (host, path) = rest.split_once(':')?;
        if host.contains('/') {
            return None;
        }
        (host.to_string(), path.to_string())
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path).trim_end_matches('/');
    (!host.is_empty() && path.contains('/')).then(|| (host.to_ascii_lowercase(), path.to_string()))
}

fn encode_path(path: &str) -> String {
    path.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

// ---- data ---------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrState {
    Open,
    Draft,
    Merged,
    Closed,
}

impl PrState {
    pub fn label(self) -> &'static str {
        match self {
            PrState::Open => "Open",
            PrState::Draft => "Draft",
            PrState::Merged => "Merged",
            PrState::Closed => "Closed",
        }
    }
}

/// One entry of the open pull requests list.
#[derive(Clone, Debug)]
pub struct PrSummary {
    pub number: u64,
    pub title: String,
    pub author: String,
    pub author_avatar: Option<String>,
    /// branch the changes come from ("fork-owner:branch" for forks on GitHub)
    pub source: String,
    pub target: String,
    pub draft: bool,
    pub updated: i64,
    pub web_url: String,
}

#[derive(Clone, Debug)]
pub struct PrDetail {
    pub summary: PrSummary,
    pub body: String,
    pub state: PrState,
    pub created: i64,
    pub labels: Vec<String>,
    /// "clean", "can_be_merged", "conflict" … as the hoster says it
    pub merge_status: Option<String>,
    pub commits: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct PrFile {
    pub path: String,
    /// before a rename
    pub old_path: Option<String>,
    /// A, D, M, R
    pub status: char,
    pub additions: usize,
    pub deletions: usize,
    /// unified diff hunks; `None` when the hoster left them out (binary, too large)
    pub patch: Option<String>,
}

#[derive(Clone, Debug)]
pub struct PrComment {
    pub author: String,
    pub avatar: Option<String>,
    pub created: i64,
    pub body: String,
    /// review comment on a line of code: (file, line)
    pub location: Option<(String, Option<u64>)>,
    /// review verdict ("Approved", "Changes requested") for review summaries
    pub verdict: Option<&'static str>,
}

// ---- HTTP -----------------------------------------------------------------------

const MAX_BODY: u64 = 64 * 1024 * 1024;

fn token(remote: &Remote) -> Result<String> {
    let account = remote
        .account
        .as_ref()
        .ok_or_else(|| anyhow!("no {} account connected for {}", remote.provider.label(), remote.host))?;
    accounts::access_token(account)
}

/// GET, or POST when there is a body.
fn request(remote: &Remote, url: &str, body: Option<&Value>) -> Result<Value> {
    let method = if body.is_some() { "POST" } else { "GET" };
    let token = token(remote)?;
    let auth = format!("Bearer {token}");
    let mut resp = match body {
        None => AGENT
            .get(url)
            .header("Accept", "application/vnd.github+json, application/json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header("Authorization", &auth)
            .call(),
        Some(b) => AGENT
            .post(url)
            .header("Accept", "application/vnd.github+json, application/json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header("Authorization", &auth)
            .send_json(b),
    }
    .with_context(|| format!("{} is not reachable", remote.host))?;
    let status = resp.status().as_u16();
    let bytes = resp.body_mut().with_config().limit(MAX_BODY).read_to_vec().unwrap_or_default();
    let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if status < 400 {
        return Ok(v);
    }
    let msg = v["message"].as_str().or_else(|| v["error"].as_str()).unwrap_or("").to_string();
    match (remote.provider, status) {
        (_, 401) => bail!("{} did not accept the token of {} – reconnect the account", remote.provider.label(), remote.host),
        (Provider::GitLab, 403) if method != "GET" => {
            bail!("GitLab refused: the token needs the “api” scope to write comments – reconnect the account with it (HTTP 403 {msg})")
        }
        (Provider::GitHub, 403) if msg.contains("rate limit") => bail!("GitHub API rate limit reached – try again later"),
        (_, 404) => bail!(
            "{} answered 404 for {} – the repository is private and the account has no access, or it does not exist",
            remote.provider.label(),
            remote.path
        ),
        _ => bail!("{}: HTTP {status} {msg}", remote.provider.label()),
    }
}

fn get(remote: &Remote, url: &str) -> Result<Value> {
    request(remote, url, None)
}

/// All items of a paged list endpoint (at most `max_pages` × 100).
fn get_all(remote: &Remote, url: &str, max_pages: usize) -> Result<Vec<Value>> {
    let sep = if url.contains('?') { '&' } else { '?' };
    let mut out = Vec::new();
    for page in 1..=max_pages {
        let v = get(remote, &format!("{url}{sep}per_page=100&page={page}"))?;
        let items = match v {
            Value::Array(a) => a,
            _ => break,
        };
        let n = items.len();
        out.extend(items);
        if n < 100 {
            break;
        }
    }
    Ok(out)
}

fn s(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or("").to_string()
}

fn avatar(user: &Value) -> Option<String> {
    user["avatar_url"].as_str().filter(|u| !u.is_empty()).map(str::to_string)
}

/// ISO 8601 / RFC 3339 → unix seconds (0 when missing).
fn time(v: &Value) -> i64 {
    v.as_str().and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()).map(|d| d.timestamp()).unwrap_or(0)
}

// ---- reading ---------------------------------------------------------------------

fn github_summary(p: &Value) -> PrSummary {
    let head_owner = p["head"]["repo"]["owner"]["login"].as_str();
    let base_owner = p["base"]["repo"]["owner"]["login"].as_str();
    let head_ref = s(&p["head"], "ref");
    PrSummary {
        number: p["number"].as_u64().unwrap_or(0),
        title: s(p, "title"),
        author: s(&p["user"], "login"),
        author_avatar: avatar(&p["user"]),
        // a fork's branch is shown with its owner
        source: match (head_owner, base_owner) {
            (Some(h), Some(b)) if h != b => format!("{h}:{head_ref}"),
            _ => head_ref,
        },
        target: s(&p["base"], "ref"),
        draft: p["draft"].as_bool().unwrap_or(false),
        updated: time(&p["updated_at"]),
        web_url: s(p, "html_url"),
    }
}

fn gitlab_summary(m: &Value) -> PrSummary {
    PrSummary {
        number: m["iid"].as_u64().unwrap_or(0),
        title: s(m, "title"),
        author: s(&m["author"], "username"),
        author_avatar: avatar(&m["author"]),
        source: s(m, "source_branch"),
        target: s(m, "target_branch"),
        draft: m["draft"].as_bool().or_else(|| m["work_in_progress"].as_bool()).unwrap_or(false),
        updated: time(&m["updated_at"]),
        web_url: s(m, "web_url"),
    }
}

/// Open pull / merge requests, most recently updated first.
pub fn list_open(remote: &Remote) -> Result<Vec<PrSummary>> {
    let base = remote.api();
    let mut out: Vec<PrSummary> = match remote.provider {
        Provider::GitHub => get_all(remote, &format!("{base}/pulls?state=open&sort=updated&direction=desc"), 3)?
            .iter()
            .map(github_summary)
            .collect(),
        Provider::GitLab => get_all(remote, &format!("{base}/merge_requests?state=opened&order_by=updated_at&sort=desc"), 3)?
            .iter()
            .map(gitlab_summary)
            .collect(),
    };
    out.sort_by(|a, b| b.updated.cmp(&a.updated));
    Ok(out)
}

pub fn detail(remote: &Remote, number: u64) -> Result<PrDetail> {
    let base = remote.api();
    Ok(match remote.provider {
        Provider::GitHub => {
            let p = get(remote, &format!("{base}/pulls/{number}"))?;
            let state = if p["merged"].as_bool().unwrap_or(false) || !p["merged_at"].is_null() {
                PrState::Merged
            } else if s(&p, "state") == "closed" {
                PrState::Closed
            } else if p["draft"].as_bool().unwrap_or(false) {
                PrState::Draft
            } else {
                PrState::Open
            };
            PrDetail {
                summary: github_summary(&p),
                body: s(&p, "body"),
                state,
                created: time(&p["created_at"]),
                labels: p["labels"].as_array().map(|l| l.iter().map(|x| s(x, "name")).collect()).unwrap_or_default(),
                merge_status: p["mergeable_state"].as_str().filter(|m| *m != "unknown").map(str::to_string),
                commits: p["commits"].as_u64(),
            }
        }
        Provider::GitLab => {
            let m = get(remote, &format!("{base}/merge_requests/{number}"))?;
            let summary = gitlab_summary(&m);
            let state = match s(&m, "state").as_str() {
                "merged" => PrState::Merged,
                "closed" | "locked" => PrState::Closed,
                _ if summary.draft => PrState::Draft,
                _ => PrState::Open,
            };
            PrDetail {
                summary,
                body: s(&m, "description"),
                state,
                created: time(&m["created_at"]),
                labels: m["labels"].as_array().map(|l| l.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
                merge_status: m["detailed_merge_status"].as_str().or_else(|| m["merge_status"].as_str()).map(str::to_string),
                commits: None,
            }
        }
    })
}

/// Count + and - lines of a unified diff.
fn count_changes(patch: &str) -> (usize, usize) {
    let (mut a, mut d) = (0, 0);
    for l in patch.lines() {
        if l.starts_with('+') && !l.starts_with("+++ ") {
            a += 1;
        } else if l.starts_with('-') && !l.starts_with("--- ") {
            d += 1;
        }
    }
    (a, d)
}

pub fn files(remote: &Remote, number: u64) -> Result<Vec<PrFile>> {
    let base = remote.api();
    match remote.provider {
        Provider::GitHub => Ok(get_all(remote, &format!("{base}/pulls/{number}/files"), 30)?
            .iter()
            .map(|f| PrFile {
                path: s(f, "filename"),
                old_path: f["previous_filename"].as_str().map(str::to_string),
                status: match f["status"].as_str().unwrap_or("") {
                    "added" => 'A',
                    "removed" => 'D',
                    "renamed" | "copied" => 'R',
                    _ => 'M',
                },
                additions: f["additions"].as_u64().unwrap_or(0) as usize,
                deletions: f["deletions"].as_u64().unwrap_or(0) as usize,
                patch: f["patch"].as_str().map(str::to_string),
            })
            .collect()),
        Provider::GitLab => {
            // /diffs is GitLab 15.7+; older servers only have /changes
            let items = match get_all(remote, &format!("{base}/merge_requests/{number}/diffs"), 30) {
                Ok(items) => items,
                Err(_) => get(remote, &format!("{base}/merge_requests/{number}/changes"))?["changes"].as_array().cloned().unwrap_or_default(),
            };
            Ok(items
                .iter()
                .map(|f| {
                    let diff = f["diff"].as_str().filter(|d| !d.is_empty()).map(str::to_string);
                    let (additions, deletions) = diff.as_deref().map(count_changes).unwrap_or((0, 0));
                    let (new, old) = (s(f, "new_path"), s(f, "old_path"));
                    let status = if f["new_file"].as_bool() == Some(true) {
                        'A'
                    } else if f["deleted_file"].as_bool() == Some(true) {
                        'D'
                    } else if f["renamed_file"].as_bool() == Some(true) {
                        'R'
                    } else {
                        'M'
                    };
                    PrFile {
                        path: if status == 'D' { old.clone() } else { new.clone() },
                        old_path: (status == 'R').then_some(old),
                        status,
                        additions,
                        deletions,
                        patch: diff,
                    }
                })
                .collect())
        }
    }
}

/// Conversation and review comments, oldest first.
pub fn comments(remote: &Remote, number: u64) -> Result<Vec<PrComment>> {
    let base = remote.api();
    let mut out = Vec::new();
    match remote.provider {
        Provider::GitHub => {
            for c in get_all(remote, &format!("{base}/issues/{number}/comments"), 10)? {
                out.push(PrComment { author: s(&c["user"], "login"), avatar: avatar(&c["user"]), created: time(&c["created_at"]), body: s(&c, "body"), location: None, verdict: None });
            }
            for c in get_all(remote, &format!("{base}/pulls/{number}/comments"), 10)? {
                let line = c["line"].as_u64().or_else(|| c["original_line"].as_u64());
                out.push(PrComment {
                    author: s(&c["user"], "login"),
                    avatar: avatar(&c["user"]),
                    created: time(&c["created_at"]),
                    body: s(&c, "body"),
                    location: Some((s(&c, "path"), line)),
                    verdict: None,
                });
            }
            for r in get_all(remote, &format!("{base}/pulls/{number}/reviews"), 5)? {
                let verdict = match r["state"].as_str().unwrap_or("") {
                    "APPROVED" => Some("Approved"),
                    "CHANGES_REQUESTED" => Some("Changes requested"),
                    _ => None,
                };
                let body = s(&r, "body");
                if body.trim().is_empty() && verdict.is_none() {
                    continue;
                }
                out.push(PrComment { author: s(&r["user"], "login"), avatar: avatar(&r["user"]), created: time(&r["submitted_at"]), body, location: None, verdict });
            }
        }
        Provider::GitLab => {
            for n in get_all(remote, &format!("{base}/merge_requests/{number}/notes?sort=asc&order_by=created_at"), 10)? {
                // "added 2 commits", "changed the description" …
                if n["system"].as_bool() == Some(true) {
                    continue;
                }
                let pos = &n["position"];
                let location = pos["new_path"]
                    .as_str()
                    .or_else(|| pos["old_path"].as_str())
                    .map(|p| (p.to_string(), pos["new_line"].as_u64().or_else(|| pos["old_line"].as_u64())));
                out.push(PrComment { author: s(&n["author"], "username"), avatar: avatar(&n["author"]), created: time(&n["created_at"]), body: s(&n, "body"), location, verdict: None });
            }
        }
    }
    out.sort_by_key(|c| c.created);
    Ok(out)
}

// ---- writing ---------------------------------------------------------------------

/// Add a comment to the conversation of a pull / merge request.
pub fn post_comment(remote: &Remote, number: u64, body: &str) -> Result<()> {
    if body.trim().is_empty() {
        bail!("the comment is empty");
    }
    let base = remote.api();
    let url = match remote.provider {
        Provider::GitHub => format!("{base}/issues/{number}/comments"),
        Provider::GitLab => format!("{base}/merge_requests/{number}/notes"),
    };
    request(remote, &url, Some(&serde_json::json!({ "body": body })))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_urls() {
        let p = |u: &str| split_remote_url(u);
        assert_eq!(p("https://github.com/a/b.git"), Some(("github.com".into(), "a/b".into())));
        assert_eq!(p("https://user@GitHub.com/a/b/"), Some(("github.com".into(), "a/b".into())));
        assert_eq!(p("git@gitlab.com:group/sub/x.git"), Some(("gitlab.com".into(), "group/sub/x".into())));
        assert_eq!(p("ssh://git@git.example.com:2222/team/x.git"), Some(("git.example.com".into(), "team/x".into())));
        assert_eq!(p("/home/me/repo"), None);
        assert_eq!(p("../other"), None);
    }

    #[test]
    fn detects_hoster() {
        let gl = Account {
            provider: Provider::GitLab,
            host: "git.example.com".into(),
            username: "me".into(),
            name: None,
            client_id: String::new(),
            avatar_url: None,
        };
        let r = detect("https://git.example.com/team/x.git", std::slice::from_ref(&gl)).unwrap();
        assert_eq!(r.provider, Provider::GitLab);
        assert!(r.account.is_some());
        assert_eq!(r.api(), "https://git.example.com/api/v4/projects/team%2Fx");
        let r = detect("git@github.com:a/b.git", &[gl]).unwrap();
        assert_eq!((r.provider, r.account.is_none()), (Provider::GitHub, true));
        assert_eq!(r.api(), "https://api.github.com/repos/a/b");
        assert!(detect("https://example.org/a/b.git", &[]).is_none());
    }
}

#[cfg(test)]
mod network {
    use super::*;

    /// Network + keyring: read the open pull requests of the remote given in
    /// GITGUD_PR_REMOTE with the connected accounts (nothing is written).
    #[test]
    #[ignore]
    fn reads_live_pull_requests() {
        let url = std::env::var("GITGUD_PR_REMOTE").unwrap_or_else(|_| "https://github.com/WolvenKit/WolvenKit.git".into());
        let accounts = accounts::AccountsFile::load().accounts;
        let remote = detect(&url, &accounts).expect("GitHub / GitLab remote");
        let list = list_open(&remote).unwrap();
        println!("{} open", list.len());
        let pr = list.first().expect("an open pull request");
        println!("{} {} by {} ({} → {})", remote.number_label(pr.number), pr.title, pr.author, pr.source, pr.target);
        let d = detail(&remote, pr.number).unwrap();
        println!("state {:?}, merge {:?}, body {} bytes", d.state, d.merge_status, d.body.len());
        // the parsed hosted diffs count the same lines as the hoster
        for pr in list.iter().take(8) {
            let f = files(&remote, pr.number).unwrap();
            println!("{}: {} files", remote.number_label(pr.number), f.len());
            for file in &f {
                if let Some(p) = &file.patch {
                    let parsed = crate::git::diff::parse_patch(p, file.status);
                    assert_eq!((parsed.additions, parsed.deletions), (file.additions, file.deletions), "{}", file.path);
                }
            }
        }
        let busiest = list.iter().take(8).map(|p| (comments(&remote, p.number).unwrap().len(), p.number)).max().unwrap();
        println!("most comments: {} on {}", busiest.0, remote.number_label(busiest.1));
    }
}
