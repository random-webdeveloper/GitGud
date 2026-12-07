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

`vendor/xattr` is a local patch: GPUI 0.2.2 pulls in `xattr 0.2.3`, which no
longer builds with current `libc` versions.

## Working copy and staging

The right panel shows the working copy with unstaged and staged files, the
commit message and an Amend switch.

In the diff of a working-copy file every hunk has **Stage hunk** / **Discard hunk**
(unstaged) or **Unstage hunk** (staged). Clicking a `+` / `−` line selects it,
Shift+click selects a range; the header then offers **Stage lines** /
**Unstage lines** / **Discard lines**. Discarding always asks first. Internally
GitGud generates a patch and runs `git apply --cached [--reverse]`. New and
deleted files can only be staged hunk by hunk.

## Conflicts

When a merge, rebase, cherry-pick or revert stops on conflicts, the working copy
shows a banner ("Merge in progress", with step x/y for rebases) with **Continue**,
**Skip** (rebase / cherry-pick / revert) and **Abort** (confirmed).
Conflicted files (`C`) offer **Take ours (HEAD)**, **Take theirs (incoming)** and
**Mark resolved** in their context menu and in the file view. The file view
highlights every `<<<<<<<` / `=======` / `>>>>>>>` block and offers
**Use ours / Use theirs / Use both** per block.

## Branches

Right-click a branch (sidebar or branch pill in the graph): check out, merge
into the current branch, push, **Force push (with lease)** (confirmed),
**Set upstream …**, **Create branch here …**, **Check out in new worktree …**,
**Rename …**, **Delete …** (warns when unmerged commits would be lost).
Remote branches: check out (creates a tracking branch), create branch here,
**Delete on remote …**. Commits also have "Create branch here …".

## Rebase

Drag a branch onto another one → **Merge** or **Rebase <target> onto <source>**
(confirmed). Right-click a commit → **Interactive rebase from here …**: all
commits from there up to HEAD, newest on top, each with Pick / Reword / Squash /
Fixup / Drop, reordered with the arrows. GitGud writes the todo list itself
(`GIT_SEQUENCE_EDITOR`); rewords run as `exec git commit --amend -F …`.
If the rebase stops on conflicts, the conflict banner takes over.

## Stashes

**Stash** (toolbar or Ctrl+S) asks for an optional message and whether untracked
files should be included. Clicking a stash in the sidebar shows its changes like
a commit (untracked files included); right-click: **Apply**, **Pop**,
**Drop …** (confirmed).

## Tags

Right-click a commit → **Create tag here …** (annotated with a message,
lightweight without one). Right-click a tag (sidebar or tag pill): **Push** to the
remote, **Push all tags**, **Delete …**, **Delete on remote …** (both confirmed).
Clicking a tag jumps to its commit.

## Undo / Redo

**Undo** and **Redo** in the toolbar work through the HEAD reflog; the tooltip
says what will happen ("Undo commit “Fix login”", "Undo rebase of feature",
"Undo checkout of main" …). A whole rebase counts as one step. Uncommitted
changes are never lost: commits and amends are undone with `--soft` (the changes
come back staged), resets with `--mixed`, everything else with `--keep`
(`--hard` only when the working copy is clean). GitGud asks first when an undo
takes several commits off the branch or reverts a rebase. Its own steps appear
as `gitgud undo` / `gitgud redo` in the reflog; any other action clears Redo.

## File view

Modes **Diff / File / Blame**. In diff mode two small toggles switch to
**side-by-side** (old left, new right) and **ignore whitespace** (hunk and line
staging are off meanwhile, because the patch would no longer match exactly).
Code is syntax-highlighted (syntect, up to 20,000 lines / 2 MB). **Blame** shows
commit, author and date per block; clicking the SHA opens the file at that commit.
Images get a visual before / after preview.

## Search

The search field finds commits by message, author and SHA prefix; matches stay
bright, everything else is dimmed. **Enter** or the ⌄ / ⌃ buttons jump to the
next / previous match ("2 / 17"). Two toggles in the field extend the search to
**changed file paths** and to **code** (`git log -S`, run in the background).

## Remotes

In the "Remote" branch view, right-click a remote → **Fetch**, **Edit URL …**,
**Rename …**, **Remove …** (confirmed), Copy URL. **Add remote …** below the list
adds a new one (optionally fetching it right away).

## Submodules

The sidebar shows each submodule's commit, "not initialized" or "outdated"
(checked-out commit ≠ recorded commit) and a dot for local changes.
**Double-click** opens a submodule in a new tab; right-click: Open in new tab,
**Initialize and update** / **Update**, Update all submodules,
Sync URLs from .gitmodules.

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

## Keyboard shortcuts

Same layout as [Git Tower](https://www.git-tower.com/help/faq-and-tips/keyboard-shortcuts):
Mac keys on macOS, Windows keys on Linux and Windows.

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
| First / last commit | Home / End | Home / End |
| Open first changed file | Enter | ↩ |
| Close menu / dialog / file view | Esc | Esc |

Space, Delete, Ctrl+C and the arrow / Enter navigation only act when the focus is
in the centre column (graph or file view), never inside a text field.

## Settings

Gear icon in the top right: **Theme** Dark / Light (Material 3 tokens for both),
**Text size** Small / Default / Large / Larger (all text sizes and the file view
line height scale with it). Both apply immediately and are saved in
`~/.config/gitgud/state.json`. **Git identity**: `user.name` / `user.email` for
the repository in the active tab only (`git config --local`); empty fields remove
the local values so the global configuration applies again.

## Fonts

On startup all `.ttf` / `.otf` files from `assets/fonts/` are loaded. The
preferred UI font is **Google Sans Flex** (OFL, closest to Product Sans), then
Figtree, Inter and system fonts. Code and SHAs use Google Sans Code,
JetBrains Mono, Fira Code …

## GitHub and GitLab accounts

Click the **profile picture** in the top right to manage accounts:
"Connect GitHub …", "Add GitLab server …", connected accounts with their real
avatar, and "Disconnect".

**GitLab** (gitlab.com or self-hosted) uses a **personal access token**: enter
the server, "Create token …" opens the token page with the required scopes
(`read_user`, `read_api`, `read_repository`, `write_repository`), paste the
token, done.

**GitHub** uses the OAuth **device flow**: GitGud shows a code, opens the browser
(the code is already in the clipboard) and you confirm there – no password ever
goes through GitGud. The token is stored in the system keyring (KWallet / Secret
Service, macOS Keychain, Windows Credential Manager);
`~/.config/gitgud/accounts.json` only holds name, host and client ID.

Several accounts can be connected at once (GitHub, gitlab.com, self-hosted GitLab).
Each repository automatically uses the account whose host matches its remote –
for fetch / pull / push / clone over HTTPS and for the repository list on the
start page. SSH remotes keep using your SSH key.

### OAuth apps

GitGud's own client IDs are built in (`src/accounts.rs`; client IDs of
device-flow apps are public, there is no secret):

- **GitHub:** built in – users don't need to configure anything.
- **GitLab OAuth** exists in the code but is hidden in the menu until GitGud has
  its own gitlab.com application; until then GitLab uses tokens.

GitGud's GitHub app itself is managed at <https://github.com/settings/developers>
→ OAuth Apps, with "Enable Device Flow". Custom builds can override the IDs:

```bash
GITGUD_GITHUB_CLIENT_ID=Ov23li… GITGUD_GITLAB_CLIENT_ID=abc… ./build-release.sh
```

(PowerShell: `$env:GITGUD_GITHUB_CLIENT_ID = "Ov23li…"` before `.\build-release.ps1`.)

## Project layout

| File | Contents |
|---|---|
| `src/main.rs` | Window (without system chrome), font selection |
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
| `src/ui/settings.rs` | Settings (theme, text size, per-repository git identity) |
| `src/ui/text_input.rs` | Single- and multi-line text field |
