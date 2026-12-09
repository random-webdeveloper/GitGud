# GitGud

A Git client written in Rust with [GPUI](https://gpui.rs), for Windows, Linux and macOS.
Material 3 (dark or light), compact, with its own window frame.

All write operations go through the installed `git`, so hooks, commit signing and
credential helpers (GitHub / GitLab tokens, SSH agent) behave exactly like in the
terminal. Fetch, pull, push and clone run with `--progress`; phase, percentage and
rate ("Fetch · Receiving objects 45% · 1.2 MiB | 800 KiB/s") show live in the
status bar, or on the start page while cloning.

## Building

```bash
cargo run
```

Release build (optimised, a single self-contained binary with embedded fonts and icons):

```bash
./build-release.sh            # → dist/gitgud-<version>-<os>-<arch>/ + .tar.gz
./build-release.sh --install  # also install to ~/.local (Linux, with a menu entry)
```

On Windows (PowerShell, Rust with the MSVC toolchain):

```powershell
.\build-release.ps1            # → dist\gitgud-<version>-windows-<arch>\ + .zip
.\build-release.ps1 -Install   # also install to %LOCALAPPDATA%\Programs\GitGud + Start menu
```

On macOS the script also creates `dist/GitGud.app`. At runtime the binary only
needs standard libraries (libc, libz, xcb/xkbcommon on Linux) and an installed
`git` for fetch / pull / push / commit.

Linux needs the development packages for `libxcb`, `libxkbcommon` and
`libxkbcommon-x11` (Debian/Ubuntu: `libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev`).

### Automatic releases

Releases are built by `.github/workflows/release.yml` on GitHub Actions for
Linux (x86_64, built in a Fedora container, so it matches Fedora and Fedora
Atomic), Windows (x86_64) and macOS (Apple Silicon), using the release scripts.

To publish a release, raise `version` in `Cargo.toml` and push to `main`
(optionally with a tag `v<version>`). The workflow starts when `Cargo.toml`
changes or a `v*` tag is pushed, and only builds when there is no release
`v<version>` yet; it then publishes the release `v<version>` with the
packages (Linux `.tar.gz`, Windows `.zip`, and `GitGud.app` zipped for macOS). The
"Run workflow" button in the Actions tab releases the current version by hand if
it isn't released yet. The macOS app is only ad-hoc signed (no Apple Developer ID), so
macOS refuses the first launch: open System Settings → Privacy & Security and
click "Open Anyway" next to GitGud (or run
`xattr -dr com.apple.quarantine /Applications/GitGud.app`).

`vendor/xattr` is a local patch: GPUI 0.2.2 pulls in `xattr 0.2.3`, which no
longer builds with current `libc` versions.

## Worktrees, Git LFS, signatures

- **Worktrees**: when the repository has linked worktrees, the sidebar shows a
  section with each folder and its checked-out branch (current one in bold,
  "locked" / "missing" marked). Double-click opens a worktree in a new tab;
  right-click: Open in new tab, **Remove …** (confirmed), Prune.
  On branches: **Check out in new worktree …** (suggests a folder next to the
  repository and opens it in a tab afterwards).
- **Git LFS**: if the repository uses LFS (`filter=lfs` in `.gitattributes` or
  `.git/lfs`), an "LFS" chip appears in the status bar; clicking it runs
  `git lfs pull`. LFS pointer files are labelled in the file view.
- **Signatures**: signed commits (GPG or SSH) show "Good signature" /
  "Bad signature" / "can't verify" with the signer in the commit details
  (`git log --format=%G?`); unsigned commits cost no gpg call.

## Author pictures

Commits show the author's picture in the graph and the commit details:

- **GitHub noreply addresses** (`12345+name@users.noreply.github.com`) always
  show the GitHub picture – only the image is downloaded, no API call.
- **Gravatar** is off by default: it sends a hash of every author's e-mail to
  gravatar.com. Turn it on in Settings → Author pictures.
- Everyone else gets their initials.

Pictures are cached in `~/.cache/gitgud/avatars` (one week; a missing picture
is asked for again after a day).

## Keyboard shortcuts

| Action | Linux / Windows | macOS |
|---|---|---|
| Reload | F5 | ⌘R |
| Show working copy | Ctrl+1 | ⌘1 |
| Show history / graph | Ctrl+2 | ⌘2 |
| Expand stashes | Ctrl+3 | ⌘3 |
| Jump to HEAD commit | Ctrl+0 | ⌘0 |
| Focus commit message | Ctrl+Shift+C | ⌘⇧C |
| Commit | Ctrl+Enter | ⌘↩ |
| Stage all | Ctrl+Shift+A | ⌘⇧E |
| Unstage all | Ctrl+Alt+Shift+A | ⌥⌘⇧E |
| Stash (dialog) | Ctrl+S | ⌘⇧S |
| Apply latest stash | Ctrl+Shift+S | ⌥⌘⇧S |
| Fetch | Ctrl+F | ⌘⇧F |
| Pull | Ctrl+P | ⌘⇧P |
| Push | Ctrl+U | ⌘⇧U |
| New branch | Ctrl+B | ⌘B |
| Stage / unstage the open file (or selected lines) | Space | Space |
| Discard changes of the open file (or selected lines) | Delete | ⌘⇧⌫ |
| Copy commit SHA | Ctrl+C | ⌘C |
| Previous / next commit in the graph | ↑ / ↓ | ↑ / ↓ |
| Previous / next branch (after clicking one in the sidebar) | ↑ / ↓ | ↑ / ↓ |
| Previous / next changed file (while a file is open) | ↑ / ↓ | ↑ / ↓ |
| First / last commit | Home / End | Home / End |
| Open first changed file | Enter | ↩ |
| Close menu / dialog / file view | Esc | Esc |

Repository tabs can be reordered by dragging them in the titlebar; a tab
dropped on the free titlebar moves to the end. The order is remembered.


## Project layout

| File | Contents |
|---|---|
| `src/main.rs` | Window (without system chrome), font selection |
| `src/avatars.rs` | Commit author pictures (GitHub noreply, Gravatar) with disk cache |
| `src/theme.rs` | Material 3 colours (dark / light), sizes, runtime text size |
| `src/highlight.rs` | Syntax highlighting (syntect, pure-Rust regex) |
| `src/git/mod.rs` | Reading via libgit2: branches, remotes, tags, submodules, stashes, worktrees, commits, status, commit details, undo state |
| `src/git/graph.rs` | Lane layout of the commit graph |
| `src/git/diff.rs` | Per-file diff, history, blame, conflict blocks, partial-staging patches |
| `src/git/ops.rs` | Writing via the `git` CLI (stage, commit, pull / fetch, push, rebase, stash, tags, remotes …) and progress parsing |
| `src/git/watch.rs` | File system watcher for live refresh |
| `src/ui/workspace.rs` | Titlebar with project tabs and window buttons, Linux resize border, start page (open / clone) |
| `src/ui/repo_view.rs` | Toolbar, search, status bar, loading |
| `src/ui/sidebar.rs` | Worktrees, branches (local / remote), tags, submodules, stashes – collapsible |
| `src/ui/graph_view.rs` | Commit list with graph, WIP row on top |
| `src/ui/panel.rs` | Right panel: working copy (stage / unstage / commit, conflict banner) or commit details |
| `src/ui/file_view.rs` | Diff / file / blame view, hunk and line staging, conflict blocks |
| `src/ui/context_menu.rs` | Context menus for commits, files, branches, tags, stashes, remotes … |
| `src/ui/rebase_dialog.rs` | Interactive rebase dialog |
| `src/ui/overlay.rs` | Tooltips, confirmation and input dialogs |
| `src/ui/settings.rs` | Settings (theme, text size, Gravatar, per-repository git identity) |
| `src/ui/text_input.rs` | Single- and multi-line text field |
