//! Self-update from the project's GitHub releases.
//!
//! [`check`] asks the GitHub API (no token) for the latest release.
//! [`install`] downloads the package for this platform, checks its SHA-256
//! against the digest GitHub publishes for every asset, unpacks it and swaps
//! the installed app; [`restart`] starts the new version once this one has
//! quit. Where the app can't replace itself cleanly (development build,
//! unknown install location, no package for this platform) [`install_target`]
//! is `None` and the UI only opens the release page.
//!
//! `GITGUD_UPDATE_FROM=0.3.0` pretends to run that version and also enables
//! the check in development builds (which then only offer the release page).

use anyhow::{Context as _, Result, bail};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

const REPO: &str = "random-webdeveloper/GitGud";
pub const RELEASES_URL: &str = "https://github.com/random-webdeveloper/GitGud/releases";
const PRETEND_ENV: &str = "GITGUD_UPDATE_FROM";
/// Scratch directory next to the installed app (same file system, so the
/// final step is a rename).
const WORK_DIR: &str = ".gitgud-update";

static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(15 * 60)))
        .user_agent(concat!("GitGud/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
});

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Version(u64, u64, u64);

impl Version {
    /// "v1.2.3", "1.2", "1.2.3-beta" (the suffix is ignored)
    pub fn parse(s: &str) -> Option<Self> {
        let core = s.trim().trim_start_matches('v').split(['-', '+']).next()?;
        let mut parts = core.split('.');
        let mut num = || -> Option<u64> { parts.next().map_or(Some(0), |p| p.parse().ok()) };
        let v = Version(num()?, num()?, num()?);
        parts.next().is_none().then_some(v)
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: Version,
    /// the tag, e.g. "v0.3.2"
    pub tag: String,
    /// release page in the browser
    pub page: String,
    /// package for this platform, if the release has one
    pub asset: Option<Asset>,
}

#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// lowercase hex, from GitHub's "sha256:…" digest
    pub sha256: Option<String>,
}

/// Download / install progress, shared with the UI.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    /// download finished, unpacking and replacing
    pub installing: AtomicBool,
}

impl Progress {
    pub fn reset(&self) {
        self.done.store(0, Ordering::Relaxed);
        self.total.store(0, Ordering::Relaxed);
        self.installing.store(false, Ordering::Relaxed);
    }

    pub fn percent(&self) -> Option<u64> {
        let total = self.total.load(Ordering::Relaxed);
        (total > 0).then(|| (self.done.load(Ordering::Relaxed) * 100 / total).min(100))
    }
}

/// Where and how the running app can replace itself.
#[derive(Clone, Debug)]
pub enum Target {
    /// macOS: the `.app` bundle the app runs from
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    MacBundle(PathBuf),
    /// Linux: `~/.local/opt/gitgud` from `build-release.sh --install`
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    LinuxDir(PathBuf),
    /// Windows: the running gitgud.exe (renamed aside, then replaced)
    #[cfg_attr(not(windows), allow(dead_code))]
    WindowsExe(PathBuf),
}

impl Target {
    fn work_dir(&self) -> Option<PathBuf> {
        let base = match self {
            Target::MacBundle(bundle) => bundle.parent()?,
            Target::LinuxDir(dir) => dir.parent()?,
            Target::WindowsExe(exe) => exe.parent()?,
        };
        Some(base.join(WORK_DIR))
    }
}

pub fn current_version() -> Version {
    std::env::var(PRETEND_ENV)
        .ok()
        .and_then(|v| Version::parse(&v))
        .or_else(|| Version::parse(env!("CARGO_PKG_VERSION")))
        .unwrap_or(Version(0, 0, 0))
}

/// Development builds don't look for updates (unless `GITGUD_UPDATE_FROM` is set).
pub fn check_enabled() -> bool {
    std::env::var_os(PRETEND_ENV).is_some() || !is_dev_build()
}

fn is_dev_build() -> bool {
    if cfg!(debug_assertions) {
        return true;
    }
    // a release build run from a cargo target/ directory
    std::env::current_exe().map_or(true, |exe| {
        exe.ancestors().any(|p| p.file_name().is_some_and(|n| n == "target") && p.parent().is_some_and(|r| r.join("Cargo.toml").exists()))
    })
}

/// File name of this platform's package in a release, as built by
/// `.github/workflows/release.yml`.
pub fn asset_name(tag: &str) -> Option<String> {
    let v = tag.trim_start_matches('v');
    let arch = match std::env::consts::ARCH {
        "aarch64" if cfg!(target_os = "macos") => "arm64", // uname -m on macOS
        a => a,
    };
    match std::env::consts::OS {
        "macos" => Some(format!("GitGud-{v}-macos-{arch}.app.zip")),
        "linux" => Some(format!("gitgud-{v}-linux-{arch}.tar.gz")),
        "windows" => Some(format!("gitgud-{v}-windows-{arch}.zip")),
        _ => None,
    }
}

/// The latest release, if it is newer than the running version.
pub fn check() -> Result<Option<Release>> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let mut resp = AGENT
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call()
        .context("could not reach GitHub")?;
    let status = resp.status().as_u16();
    if status == 404 {
        return Ok(None); // no release published yet
    }
    let body: serde_json::Value = resp.body_mut().read_json().unwrap_or(serde_json::Value::Null);
    if status >= 400 {
        bail!("GitHub API: HTTP {status} {}", body["message"].as_str().unwrap_or(""));
    }
    Ok(parse_release(&body).filter(|r| r.version > current_version()))
}

fn parse_release(v: &serde_json::Value) -> Option<Release> {
    if v["draft"].as_bool() == Some(true) || v["prerelease"].as_bool() == Some(true) {
        return None;
    }
    let tag = v["tag_name"].as_str()?.to_string();
    let version = Version::parse(&tag)?;
    let page = v["html_url"].as_str().unwrap_or(RELEASES_URL).to_string();
    let wanted = asset_name(&tag);
    let asset = v["assets"].as_array().and_then(|assets| {
        let a = assets.iter().find(|a| wanted.as_deref().is_some_and(|w| a["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(w))))?;
        Some(Asset {
            name: a["name"].as_str()?.to_string(),
            url: a["browser_download_url"].as_str()?.to_string(),
            size: a["size"].as_u64().unwrap_or(0),
            sha256: a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(|h| h.to_ascii_lowercase()),
        })
    });
    Some(Release { version, tag, page, asset })
}

/// How this installation can update itself, or `None` → only offer the
/// release page.
pub fn install_target() -> Option<Target> {
    if is_dev_build() {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    platform_target(exe)
}

#[cfg(target_os = "macos")]
fn platform_target(exe: PathBuf) -> Option<Target> {
    let exe = exe.canonicalize().unwrap_or(exe);
    let macos = exe.parent()?;
    let bundle = macos.parent()?.parent()?;
    if macos.file_name()? != "MacOS" || bundle.extension()? != "app" {
        return None;
    }
    // started from a quarantined download: macOS runs a read-only copy
    if bundle.to_string_lossy().contains("/AppTranslocation/") {
        return None;
    }
    dir_writable(bundle.parent()?).then(|| Target::MacBundle(bundle.to_path_buf()))
}

#[cfg(target_os = "linux")]
fn platform_target(exe: PathBuf) -> Option<Target> {
    // canonical paths: on Fedora Atomic /home is a symlink to /var/home
    let dir = dirs::home_dir()?.join(".local/opt/gitgud").canonicalize().ok()?;
    let exe = exe.canonicalize().unwrap_or(exe);
    (exe.parent()? == dir && exe.file_name()? == "gitgud" && dir_writable(&dir)).then_some(Target::LinuxDir(dir))
}

#[cfg(windows)]
fn platform_target(exe: PathBuf) -> Option<Target> {
    (exe.extension()?.eq_ignore_ascii_case("exe") && dir_writable(exe.parent()?)).then_some(Target::WindowsExe(exe))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn platform_target(_: PathBuf) -> Option<Target> {
    None
}

#[allow(dead_code)] // not used on every platform
fn dir_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".gitgud-write-test-{}", std::process::id()));
    let ok = fs::File::create(&probe).is_ok();
    let _ = fs::remove_file(&probe);
    ok
}

/// Leftovers from an earlier update (scratch directory, the old Windows exe).
pub fn cleanup(target: &Target) {
    if let Some(work) = target.work_dir() {
        let _ = fs::remove_dir_all(work);
    }
    if let Target::WindowsExe(exe) = target {
        let _ = fs::remove_file(old_exe(exe));
    }
}

/// Download, verify, unpack and put the new version in place. Blocking.
pub fn install(release: &Release, target: &Target, progress: &Progress) -> Result<()> {
    let asset = release.asset.as_ref().context("the release has no package for this platform")?;
    let work = target.work_dir().context("no folder for the download")?;
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).with_context(|| format!("could not create {}", work.display()))?;
    let res = install_in(asset, target, &work, progress);
    let _ = fs::remove_dir_all(&work);
    res
}

fn install_in(asset: &Asset, target: &Target, work: &Path, progress: &Progress) -> Result<()> {
    // the name comes from the API; only use a plain file name
    let file = work.join(Path::new(&asset.name).file_name().context("bad package name")?);
    download(asset, &file, progress)?;
    progress.installing.store(true, Ordering::Relaxed);
    let unpacked = work.join("unpacked");
    fs::create_dir_all(&unpacked)?;
    unpack(&file, &unpacked)?;
    replace(target, &unpacked, work)
}

fn download(asset: &Asset, to: &Path, progress: &Progress) -> Result<()> {
    let mut resp = AGENT
        .get(&asset.url)
        .header("Accept", "application/octet-stream")
        .call()
        .with_context(|| format!("download of {} failed", asset.name))?;
    let status = resp.status().as_u16();
    if status >= 400 {
        bail!("download of {}: HTTP {status}", asset.name);
    }
    progress.total.store(resp.body().content_length().unwrap_or(asset.size), Ordering::Relaxed);
    let mut reader = resp.body_mut().as_reader();
    let mut out = fs::File::create(to).with_context(|| format!("could not write {}", to.display()))?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).with_context(|| format!("download of {} was interrupted", asset.name))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
        progress.done.fetch_add(n as u64, Ordering::Relaxed);
    }
    out.sync_all()?;
    if let Some(want) = &asset.sha256 {
        let got = format!("{:x}", hash.finalize());
        if &got != want {
            bail!("{} is damaged (SHA-256 {got}, expected {want})", asset.name);
        }
    }
    Ok(())
}

fn unpack(archive: &Path, into: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    // ditto keeps the bundle's symlinks, permissions and signature intact
    run(Command::new("/usr/bin/ditto").arg("-x").arg("-k").arg(archive).arg(into))?;
    #[cfg(target_os = "linux")]
    run(Command::new("tar").arg("-xzf").arg(archive).arg("-C").arg(into))?;
    #[cfg(windows)]
    {
        // tar.exe (bsdtar, Windows 10 1803+) reads zip; PowerShell as fallback
        let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let tar = run(Command::new(system.join(r"System32\tar.exe")).arg("-xf").arg(archive).arg("-C").arg(into));
        if tar.is_err() {
            let ps = format!(
                "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
                archive.display().to_string().replace('\'', "''"),
                into.display().to_string().replace('\'', "''")
            );
            run(Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &ps]))?;
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    let _ = (archive, into);
    Ok(())
}

#[allow(dead_code)] // not used on every platform
fn run(cmd: &mut Command) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let name = cmd.get_program().to_string_lossy().to_string();
    let out = cmd.stdin(Stdio::null()).output().with_context(|| format!("could not run {name}"))?;
    if !out.status.success() {
        bail!("{name} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// The single top-level directory of an unpacked package
/// (`gitgud-<version>-<os>-<arch>/`).
#[allow(dead_code)] // not used on every platform
fn package_root(unpacked: &Path) -> Result<PathBuf> {
    let mut dirs = fs::read_dir(unpacked)?.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir());
    match (dirs.next(), dirs.next()) {
        (Some(d), None) => Ok(d),
        _ => bail!("unexpected package layout"),
    }
}

/// Copy the package's other files (icons, licenses) over the installed
/// ones, skipping `skip`. Best effort: the program is what matters.
#[allow(dead_code)] // not used on every platform
fn copy_extras(from: &Path, to: &Path, skip: &str) {
    let Ok(entries) = fs::read_dir(from) else { return };
    for e in entries.flatten() {
        let (src, name) = (e.path(), e.file_name());
        if name == skip {
            continue;
        }
        let dst = to.join(&name);
        if src.is_dir() {
            let _ = fs::create_dir_all(&dst);
            copy_extras(&src, &dst, skip);
        } else {
            let _ = fs::copy(&src, &dst);
        }
    }
}

fn replace(target: &Target, unpacked: &Path, work: &Path) -> Result<()> {
    match target {
        Target::MacBundle(bundle) => replace_mac(bundle, unpacked, work),
        Target::LinuxDir(dir) => replace_linux(dir, unpacked),
        Target::WindowsExe(exe) => replace_windows(exe, unpacked),
    }
}

#[cfg(target_os = "macos")]
fn replace_mac(bundle: &Path, unpacked: &Path, work: &Path) -> Result<()> {
    let new = unpacked.join("GitGud.app");
    if !new.join("Contents/MacOS/gitgud").is_file() {
        bail!("unexpected package layout (no GitGud.app)");
    }
    // A download through ureq carries no quarantine attribute, so Gatekeeper
    // doesn't assess the new bundle. Remove it anyway in case something
    // added it; the ad-hoc signature has to be intact.
    let _ = run(Command::new("/usr/bin/xattr").args(["-dr", "com.apple.quarantine"]).arg(&new));
    run(Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict"]).arg(&new)).context("the new app's signature is invalid")?;
    // swap: the running process keeps its already loaded binary
    let old = work.join("old.app");
    // macOS 13+ may refuse (Privacy & Security → App Management)
    fs::rename(bundle, &old).with_context(|| {
        format!("could not move {} aside – if macOS blocked it, allow GitGud under System Settings → Privacy & Security → App Management", bundle.display())
    })?;
    if let Err(e) = fs::rename(&new, bundle) {
        let _ = fs::rename(&old, bundle);
        return Err(e).with_context(|| format!("could not put the new app at {}", bundle.display()));
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn replace_mac(_: &Path, _: &Path, _: &Path) -> Result<()> {
    bail!("not on macOS")
}

#[cfg(unix)]
fn replace_linux(dir: &Path, unpacked: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let root = package_root(unpacked)?;
    let bin = root.join("gitgud");
    if !bin.is_file() {
        bail!("unexpected package layout (no gitgud binary)");
    }
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755))?;
    // rename over the running binary: the process keeps the old inode
    fs::rename(&bin, dir.join("gitgud")).with_context(|| format!("could not replace {}", dir.join("gitgud").display()))?;
    copy_extras(&root, dir, "gitgud");
    Ok(())
}

#[cfg(not(unix))]
fn replace_linux(_: &Path, _: &Path) -> Result<()> {
    bail!("not on Linux")
}

#[allow(dead_code)] // not used on every platform
fn old_exe(exe: &Path) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(".old");
    exe.with_file_name(name)
}

fn replace_windows(exe: &Path, unpacked: &Path) -> Result<()> {
    if !cfg!(windows) {
        bail!("not on Windows");
    }
    let root = package_root(unpacked)?;
    let new = root.join("gitgud.exe");
    if !new.is_file() {
        bail!("unexpected package layout (no gitgud.exe)");
    }
    // a running exe can't be overwritten, but it can be renamed
    let old = old_exe(exe);
    let _ = fs::remove_file(&old);
    fs::rename(exe, &old).with_context(|| format!("could not move {} aside", exe.display()))?;
    if let Err(e) = fs::rename(&new, exe) {
        let _ = fs::rename(&old, exe);
        return Err(e).with_context(|| format!("could not put the new gitgud.exe at {}", exe.display()));
    }
    if let Some(dir) = exe.parent() {
        copy_extras(&root, dir, "gitgud.exe");
    }
    Ok(())
}

/// Start the newly installed version. On macOS and Linux it waits until
/// this process has exited, so the caller should quit right after.
pub fn restart(target: &Target) -> Result<()> {
    let mut cmd = match target {
        Target::MacBundle(bundle) => wait_then(Path::new("/usr/bin/open"), Some(bundle)),
        Target::LinuxDir(dir) => wait_then(&dir.join("gitgud"), None),
        Target::WindowsExe(exe) => {
            #[cfg_attr(not(windows), allow(unused_mut))]
            let mut cmd = Command::new(exe);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const DETACHED_PROCESS: u32 = 0x0000_0008;
                cmd.creation_flags(DETACHED_PROCESS);
            }
            cmd
        }
    };
    cmd.env_remove(PRETEND_ENV).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = cmd.spawn().context("could not start the new version")?;
    // reap it if this process lives on (it normally quits right away)
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// `sh -c` that waits for this process to exit, then runs `program [arg]`.
fn wait_then(program: &Path, arg: Option<&Path>) -> Command {
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c")
        .arg(r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done; shift; exec "$@""#)
        .arg("sh")
        .arg(std::process::id().to_string())
        .arg(program);
    if let Some(a) = arg {
        cmd.arg(a);
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(Version::parse("v0.3.1"), Some(Version(0, 3, 1)));
        assert_eq!(Version::parse("1.2"), Some(Version(1, 2, 0)));
        assert_eq!(Version::parse("1.2.3-beta.1"), Some(Version(1, 2, 3)));
        assert_eq!(Version::parse("1.2.3.4"), None);
        assert_eq!(Version::parse("x"), None);
        assert!(Version::parse("0.10.0") > Version::parse("0.9.9"));
        assert!(Version::parse("1.0.0") > Version::parse("0.99.0"));
    }

    #[test]
    fn release_json() {
        let json = serde_json::json!({
            "tag_name": "v9.0.0", "draft": false, "prerelease": false,
            "html_url": "https://example.invalid/r",
            "assets": [
                {"name": asset_name("v9.0.0").unwrap(), "browser_download_url": "https://example.invalid/a", "size": 3, "digest": "sha256:ABCD"},
                {"name": "other.zip", "browser_download_url": "https://example.invalid/b", "size": 1},
            ]
        });
        let r = parse_release(&json).unwrap();
        assert_eq!(r.version, Version(9, 0, 0));
        let a = r.asset.unwrap();
        assert_eq!(a.url, "https://example.invalid/a");
        assert_eq!(a.sha256.as_deref(), Some("abcd"));
        assert!(parse_release(&serde_json::json!({"tag_name": "v9.0.0", "prerelease": true})).is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_names() {
        assert_eq!(asset_name("v0.3.1").as_deref(), Some(format!("gitgud-0.3.1-linux-{}.tar.gz", std::env::consts::ARCH).as_str()));
    }

    /// Unpacks and installs a real release package into a fake install dir:
    /// `GITGUD_TEST_PACKAGE=/path/gitgud-<v>-linux-x86_64.tar.gz cargo test updater`
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_replace_from_package() {
        let Some(pkg) = std::env::var_os("GITGUD_TEST_PACKAGE") else { return };
        let base = std::env::temp_dir().join(format!("gitgud-updater-test-{}", std::process::id()));
        let dir = base.join("opt/gitgud");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("gitgud"), b"old").unwrap();
        let target = Target::LinuxDir(dir.clone());
        let work = target.work_dir().unwrap();
        fs::create_dir_all(work.join("unpacked")).unwrap();
        unpack(Path::new(&pkg), &work.join("unpacked")).unwrap();
        replace(&target, &work.join("unpacked"), &work).unwrap();
        cleanup(&target);
        let bin = fs::metadata(dir.join("gitgud")).unwrap();
        assert!(bin.len() > 1_000_000);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(bin.permissions().mode() & 0o111, 0o111);
        assert!(dir.join("licenses").is_dir() && dir.join("dev.gitgud.GitGud.desktop").is_file());
        assert!(!work.exists());
        fs::remove_dir_all(base).unwrap();
    }
}

#[cfg(all(test, target_os = "linux"))]
mod online_tests {
    use super::*;

    /// Whole path against GitHub: check (pretending to be 0.0.1), download
    /// with SHA-256 check, unpack and replace in a temporary install dir.
    /// `cargo test online -- --ignored`
    #[test]
    #[ignore = "needs network"]
    fn online_check_and_install() {
        // SAFETY: only this ignored test touches the variable
        unsafe { std::env::set_var(PRETEND_ENV, "0.0.1") };
        let release = check().unwrap().expect("a release newer than 0.0.1");
        let asset = release.asset.clone().expect("package for this platform");
        assert!(asset.sha256.is_some());
        let base = std::env::temp_dir().join(format!("gitgud-updater-online-{}", std::process::id()));
        let dir = base.join("opt/gitgud");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("gitgud"), b"old").unwrap();
        let progress = Progress::default();
        install(&release, &Target::LinuxDir(dir.clone()), &progress).unwrap();
        assert_eq!(progress.percent(), Some(100));
        assert!(fs::metadata(dir.join("gitgud")).unwrap().len() > 1_000_000);
        assert!(!base.join("opt").join(WORK_DIR).exists());
        fs::remove_dir_all(base).unwrap();
    }
}
