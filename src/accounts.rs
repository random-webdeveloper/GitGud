//! GitHub / GitLab accounts via the OAuth 2.0 device flow.
//!
//! - Several accounts can be connected at once (GitHub, gitlab.com, any
//!   self-hosted GitLab). Each repository uses the account whose host
//!   matches its remote.
//! - Tokens live in the OS keyring (Secret Service / Keychain / Windows
//!   Credential Manager); only non-secret metadata goes to accounts.json.
//! - All functions here block (network, keyring): call them from a
//!   background executor.

use anyhow::{Context as _, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const KEYRING_SERVICE: &str = "dev.gitgud.GitGud";
/// `workflow` is needed to push changes to `.github/workflows/*`.
const GITHUB_SCOPES: &str = "repo read:user workflow";
/// `api` (includes read_api) lets GitGud write merge request comments.
const GITLAB_SCOPES: &str = "read_user api read_repository write_repository";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Provider {
    GitHub,
    GitLab,
}

impl Provider {
    pub fn label(self) -> &'static str {
        match self {
            Provider::GitHub => "GitHub",
            Provider::GitLab => "GitLab",
        }
    }
}

/// Non-secret account metadata (persisted in accounts.json).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Account {
    pub provider: Provider,
    /// "github.com", "gitlab.com", "git.example.com"
    pub host: String,
    pub username: String,
    pub name: Option<String>,
    pub client_id: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
}

impl Account {
    fn keyring_user(&self) -> String {
        format!("{}/{}", self.host, self.username)
    }
    pub fn initials(&self) -> String {
        crate::git::initials(self.name.as_deref().unwrap_or(&self.username))
    }
}

/// What goes into the keyring.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Token {
    pub access_token: String,
    pub refresh_token: Option<String>,
    /// unix seconds; None = does not expire (GitHub OAuth apps)
    pub expires_at: Option<u64>,
}

// ---- persisted settings ----------------------------------------------------

#[derive(Default, Serialize, Deserialize)]
pub struct AccountsFile {
    #[serde(default)]
    pub accounts: Vec<Account>,
    /// OAuth client ids per host, e.g. {"github.com": "Iv1…", "gitlab.com": "…"}
    #[serde(default)]
    pub client_ids: HashMap<String, String>,
}

fn file() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("gitgud").join("accounts.json"))
}

impl AccountsFile {
    pub fn load() -> Self {
        file()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) {
        let Some(f) = file() else { return };
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(f, json);
        }
    }
    /// Client id for a host: settings file first, then the id baked in at build time.
    pub fn client_id(&self, provider: Provider, host: &str) -> Option<String> {
        if let Some(id) = self.client_ids.get(host).filter(|s| !s.is_empty()) {
            return Some(id.clone());
        }
        builtin_client_id(provider, host)
    }
}

/// GitGud's own OAuth apps. Client IDs of device-flow apps are public by
/// design (no secret is involved), like the ones baked into `gh` or `glab`.
/// A build can override them with GITGUD_GITHUB_CLIENT_ID / GITGUD_GITLAB_CLIENT_ID.
const GITHUB_CLIENT_ID: &str = "Ov23liHeXZD8uSxqsKJz";
/// Empty until a gitlab.com application is registered for GitGud.
const GITLAB_CLIENT_ID: &str = "";

/// The client id that ships with GitGud for this host, if any
/// (self-hosted GitLab instances always need their own application).
pub fn builtin_client_id(provider: Provider, host: &str) -> Option<String> {
    let id = match (provider, host) {
        (Provider::GitHub, "github.com") => option_env!("GITGUD_GITHUB_CLIENT_ID").unwrap_or(GITHUB_CLIENT_ID),
        (Provider::GitLab, "gitlab.com") => option_env!("GITGUD_GITLAB_CLIENT_ID").unwrap_or(GITLAB_CLIENT_ID),
        _ => "",
    };
    (!id.is_empty()).then(|| id.to_string())
}

impl AccountsFile {
}

// ---- HTTP helpers ------------------------------------------------------------

pub(crate) static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .user_agent(concat!("GitGud/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
});

pub fn now_pub() -> u64 {
    now()
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn post_form(url: &str, form: &[(&str, &str)]) -> Result<(u16, serde_json::Value)> {
    let mut resp = AGENT
        .post(url)
        .header("Accept", "application/json")
        .send_form(form.iter().copied())
        .with_context(|| format!("request to {url} failed"))?;
    let status = resp.status().as_u16();
    let body: serde_json::Value = resp.body_mut().read_json().unwrap_or(serde_json::Value::Null);
    Ok((status, body))
}

fn get_json(url: &str, token: &str) -> Result<serde_json::Value> {
    let mut resp = AGENT
        .get(url)
        .header("Accept", "application/json")
        .header("Authorization", &format!("Bearer {token}"))
        .call()
        .with_context(|| format!("request to {url} failed"))?;
    let status = resp.status().as_u16();
    let body: serde_json::Value = resp.body_mut().read_json().unwrap_or(serde_json::Value::Null);
    if status == 401 {
        bail!("not authorised – the token is invalid, expired or lacks the read_user / read_api scope");
    }
    if status >= 400 {
        bail!("{url}: HTTP {status} {}", body["message"].as_str().unwrap_or(""));
    }
    Ok(body)
}

fn s(v: &serde_json::Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| x.as_str()).map(str::to_string)
}

// ---- device flow --------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    /// GitLab: URL with the code already filled in
    pub verification_uri_complete: Option<String>,
    pub interval: u64,
    pub expires_at: u64,
}

pub enum Poll {
    Pending,
    SlowDown,
    Done(Token),
}

fn device_endpoint(provider: Provider, host: &str) -> String {
    match provider {
        Provider::GitHub => format!("https://{host}/login/device/code"),
        Provider::GitLab => format!("https://{host}/oauth/authorize_device"),
    }
}

fn token_endpoint(provider: Provider, host: &str) -> String {
    match provider {
        Provider::GitHub => format!("https://{host}/login/oauth/access_token"),
        Provider::GitLab => format!("https://{host}/oauth/token"),
    }
}

/// Step 1: ask for a user code.
pub fn start_device_flow(provider: Provider, host: &str, client_id: &str) -> Result<DeviceCode> {
    let scope = match provider {
        Provider::GitHub => GITHUB_SCOPES,
        Provider::GitLab => GITLAB_SCOPES,
    };
    let (status, body) = post_form(&device_endpoint(provider, host), &[("client_id", client_id), ("scope", scope)])?;
    if status >= 400 || body.get("device_code").is_none() {
        let msg = match (provider, status) {
            // GitHub answers 404 for unknown client ids / disabled device flow
            (Provider::GitHub, 404) => "unknown client ID, or Device Flow is not enabled for this OAuth app".to_string(),
            _ => s(&body, "error_description").or_else(|| s(&body, "error")).unwrap_or_else(|| format!("HTTP {status}")),
        };
        bail!("{} refused the login request: {msg}", provider.label());
    }
    Ok(DeviceCode {
        device_code: s(&body, "device_code").unwrap_or_default(),
        user_code: s(&body, "user_code").unwrap_or_default(),
        verification_uri: s(&body, "verification_uri").unwrap_or_else(|| format!("https://{host}/login/device")),
        verification_uri_complete: s(&body, "verification_uri_complete"),
        interval: body["interval"].as_u64().unwrap_or(5).max(1),
        expires_at: now() + body["expires_in"].as_u64().unwrap_or(900),
    })
}

fn token_from(body: &serde_json::Value) -> Option<Token> {
    let access_token = s(body, "access_token")?;
    Some(Token {
        access_token,
        refresh_token: s(body, "refresh_token"),
        expires_at: body["expires_in"].as_u64().map(|e| now() + e),
    })
}

/// Step 2: poll until the user has approved the code in the browser.
pub fn poll_device_flow(provider: Provider, host: &str, client_id: &str, device_code: &str) -> Result<Poll> {
    let (_, body) = post_form(
        &token_endpoint(provider, host),
        &[
            ("client_id", client_id),
            ("device_code", device_code),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ],
    )?;
    if let Some(t) = token_from(&body) {
        return Ok(Poll::Done(t));
    }
    match s(&body, "error").as_deref() {
        Some("authorization_pending") => Ok(Poll::Pending),
        Some("slow_down") => Ok(Poll::SlowDown),
        Some("expired_token") => Err(anyhow!("The code expired – please start again")),
        Some("access_denied") => Err(anyhow!("Access was denied in the browser")),
        Some(other) => Err(anyhow!(s(&body, "error_description").unwrap_or_else(|| other.to_string()))),
        None => Err(anyhow!("Unexpected answer from {}", provider.label())),
    }
}

fn refresh(account: &Account, token: &Token) -> Result<Token> {
    let rt = token.refresh_token.as_deref().ok_or_else(|| anyhow!("token expired – please reconnect"))?;
    let (_, body) = post_form(
        &token_endpoint(account.provider, &account.host),
        &[("client_id", account.client_id.as_str()), ("refresh_token", rt), ("grant_type", "refresh_token")],
    )?;
    let mut t = token_from(&body).ok_or_else(|| anyhow!("token refresh failed – please reconnect"))?;
    if t.refresh_token.is_none() {
        t.refresh_token = token.refresh_token.clone();
    }
    Ok(t)
}

// ---- user & repos ---------------------------------------------------------------

/// Who does this token belong to? Returns (username, display name).
#[derive(Debug)]
pub struct UserInfo {
    pub username: String,
    pub name: Option<String>,
    pub avatar_url: Option<String>,
}

/// Who does this token belong to?
pub fn fetch_user(provider: Provider, host: &str, token: &str) -> Result<UserInfo> {
    let url = match provider {
        Provider::GitHub if host == "github.com" => "https://api.github.com/user".to_string(),
        Provider::GitHub => format!("https://{host}/api/v3/user"),
        Provider::GitLab => format!("https://{host}/api/v4/user"),
    };
    let v = get_json(&url, token)?;
    let username = s(&v, "login").or_else(|| s(&v, "username")).ok_or_else(|| anyhow!("no username in response"))?;
    Ok(UserInfo { username, name: s(&v, "name").filter(|n| !n.is_empty()), avatar_url: s(&v, "avatar_url") })
}

/// Download an image; `None` when the server has none (HTTP 404 / 410).
pub fn fetch_image(url: &str) -> Result<Option<Vec<u8>>> {
    let mut resp = AGENT.get(url).call()?;
    match resp.status().as_u16() {
        404 | 410 => Ok(None),
        s if s >= 400 => bail!("image: HTTP {s}"),
        _ => Ok(Some(resp.body_mut().with_config().limit(5 * 1024 * 1024).read_to_vec()?)),
    }
}

/// Download a profile picture (small size where the host supports it).
pub fn download_avatar(url: &str) -> Result<Vec<u8>> {
    let url = if url.contains("avatars.githubusercontent.com") {
        format!("{url}{}s=96", if url.contains('?') { "&" } else { "?" })
    } else {
        url.to_string()
    };
    let mut resp = AGENT.get(&url).call()?;
    if resp.status().as_u16() >= 400 {
        bail!("avatar: HTTP {}", resp.status());
    }
    Ok(resp.body_mut().with_config().limit(5 * 1024 * 1024).read_to_vec()?)
}

#[derive(Clone, Debug)]
pub struct RemoteRepo {
    pub full_name: String,
    pub description: Option<String>,
    pub clone_url: String,
    pub private: bool,
}

/// Repositories the account can access, most recently active first.
pub fn list_repos(account: &Account, token: &str) -> Result<Vec<RemoteRepo>> {
    let mut out = Vec::new();
    for page in 1..=5 {
        let url = match account.provider {
            Provider::GitHub if account.host == "github.com" => {
                format!("https://api.github.com/user/repos?per_page=100&sort=pushed&page={page}")
            }
            Provider::GitHub => format!("https://{}/api/v3/user/repos?per_page=100&sort=pushed&page={page}", account.host),
            Provider::GitLab => format!(
                "https://{}/api/v4/projects?membership=true&order_by=last_activity_at&per_page=100&page={page}",
                account.host
            ),
        };
        let v = get_json(&url, token)?;
        let items = v.as_array().cloned().unwrap_or_default();
        let n = items.len();
        for r in items {
            out.push(match account.provider {
                Provider::GitHub => RemoteRepo {
                    full_name: s(&r, "full_name").unwrap_or_default(),
                    description: s(&r, "description"),
                    clone_url: s(&r, "clone_url").unwrap_or_default(),
                    private: r["private"].as_bool().unwrap_or(false),
                },
                Provider::GitLab => RemoteRepo {
                    full_name: s(&r, "path_with_namespace").unwrap_or_default(),
                    description: s(&r, "description").filter(|d| !d.is_empty()),
                    clone_url: s(&r, "http_url_to_repo").unwrap_or_default(),
                    private: s(&r, "visibility").as_deref() != Some("public"),
                },
            });
        }
        if n < 100 {
            break;
        }
    }
    Ok(out)
}

// ---- keyring --------------------------------------------------------------------

pub fn store_token(account: &Account, token: &Token) -> Result<()> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, &account.keyring_user())?;
    entry.set_password(&serde_json::to_string(token)?)?;
    Ok(())
}

pub fn delete_token(account: &Account) {
    if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, &account.keyring_user()) {
        let _ = entry.delete_credential();
    }
}

/// A usable access token, refreshed and re-stored when it expired.
pub fn access_token(account: &Account) -> Result<String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, &account.keyring_user())?;
    let token: Token = serde_json::from_str(&entry.get_password().context("no token in the keyring – please reconnect")?)?;
    match token.expires_at {
        Some(at) if at <= now() + 60 => {
            let fresh = refresh(account, &token)?;
            store_token(account, &fresh)?;
            Ok(fresh.access_token)
        }
        _ => Ok(token.access_token),
    }
}

// ---- credentials for the git CLI -------------------------------------------------

/// host → (username for git, token). Filled from the connected accounts so
/// HTTPS fetch / pull / push / clone authenticate with the right account.
static GIT_CREDENTIALS: LazyLock<Mutex<HashMap<String, (String, String)>>> = LazyLock::new(Default::default);
/// host → account username, for display
static ACCOUNT_NAMES: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

/// Username of the connected account used for `host`, if any.
pub fn account_for_host(host: &str) -> Option<String> {
    ACCOUNT_NAMES.lock().unwrap().get(host).cloned()
}

/// Refresh the credentials the git CLI gets (call after connect, at start-up,
/// and before network operations so expiring GitLab tokens are renewed).
pub fn refresh_git_credentials(accounts: &[Account]) {
    let mut map = HashMap::new();
    let mut names = HashMap::new();
    for a in accounts {
        names.entry(a.host.clone()).or_insert_with(|| a.username.clone());
        if let Ok(token) = access_token(a) {
            let user = match a.provider {
                Provider::GitHub => a.username.clone(),
                Provider::GitLab => "oauth2".to_string(),
            };
            // first account per host wins
            map.entry(a.host.clone()).or_insert((user, token));
        }
    }
    *GIT_CREDENTIALS.lock().unwrap() = map;
    *ACCOUNT_NAMES.lock().unwrap() = names;
}

/// Add `credential.https://<host>.helper` entries for every connected host to
/// a git command. The token reaches git only through this process's child
/// environment, never via argv or a file.
pub fn apply_git_credentials(cmd: &mut std::process::Command) {
    let creds = GIT_CREDENTIALS.lock().unwrap();
    if creds.is_empty() {
        return;
    }
    let mut ix = 0;
    for (i, (host, (user, token))) in creds.iter().enumerate() {
        cmd.env(format!("GITGUD_CRED_USER_{i}"), user);
        cmd.env(format!("GITGUD_CRED_TOKEN_{i}"), token);
        cmd.env(format!("GIT_CONFIG_KEY_{ix}"), format!("credential.https://{host}.helper"));
        cmd.env(
            format!("GIT_CONFIG_VALUE_{ix}"),
            format!(
                "!f() {{ test \"$1\" = get && printf 'username=%s\\npassword=%s\\n' \"$GITGUD_CRED_USER_{i}\" \"$GITGUD_CRED_TOKEN_{i}\"; }}; f"
            ),
        );
        ix += 1;
    }
    cmd.env("GIT_CONFIG_COUNT", ix.to_string());
}

/// Host part of a remote URL (https://host/…, git@host:…, ssh://git@host/…).
pub fn remote_host(url: &str) -> Option<String> {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let rest = rest.rsplit_once('@').map(|(_, r)| r).unwrap_or(rest);
    let host = rest.split(['/', ':']).next()?;
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    #[test]
    fn remote_hosts() {
        assert_eq!(remote_host("https://github.com/a/b.git").as_deref(), Some("github.com"));
        assert_eq!(remote_host("git@gitlab.com:group/x.git").as_deref(), Some("gitlab.com"));
        assert_eq!(remote_host("ssh://git@git.example.com:2222/x.git").as_deref(), Some("git.example.com"));
        assert_eq!(remote_host("https://user@GitHub.com/a/b").as_deref(), Some("github.com"));
    }

    /// Each host gets its own account's credentials through the helper.
    #[test]
    fn git_gets_per_host_credentials() {
        {
            let mut m = GIT_CREDENTIALS.lock().unwrap();
            m.clear();
            m.insert("github.com".into(), ("octo".into(), "gh-token-123".into()));
            m.insert("gitlab.com".into(), ("oauth2".into(), "gl-token-456".into()));
        }
        let fill = |host: &str| {
            let mut cmd = Command::new("git");
            cmd.args(["credential", "fill"])
                .env("GIT_TERMINAL_PROMPT", "0")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("HOME", std::env::temp_dir())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            apply_git_credentials(&mut cmd);
            let mut child = cmd.spawn().unwrap();
            write!(child.stdin.take().unwrap(), "protocol=https\nhost={host}\n\n").unwrap();
            String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
        };
        let gh = fill("github.com");
        assert!(gh.contains("username=octo") && gh.contains("password=gh-token-123"), "{gh}");
        let gl = fill("gitlab.com");
        assert!(gl.contains("username=oauth2") && gl.contains("password=gl-token-456"), "{gl}");
        GIT_CREDENTIALS.lock().unwrap().clear();
    }

    /// Network: a wrong personal access token must give a readable error.
    #[test]
    #[ignore]
    fn gitlab_rejects_bad_token() {
        let err = fetch_user(Provider::GitLab, "gitlab.com", "glpat-gitgud-invalid-token").unwrap_err().to_string();
        println!("{err}");
        assert!(err.contains("not authorised"), "{err}");
    }

    /// Network: an unknown client id must be refused with a readable error.
    #[test]
    #[ignore]
    fn device_flow_rejects_unknown_client() {
        for (p, host) in [(Provider::GitHub, "github.com"), (Provider::GitLab, "gitlab.com")] {
            let err = start_device_flow(p, host, "gitgud-test-invalid-client-id").unwrap_err().to_string();
            println!("{host}: {err}");
            assert!(err.contains("refused"), "{err}");
        }
    }
}
