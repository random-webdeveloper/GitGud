#!/usr/bin/env bash
# Build (if needed) and start GitGud. Safe to launch by double-click:
# no terminal needed, errors show up as a desktop notification.
set -u
cd "$(dirname "$(readlink -f "$0")")" || exit 1

# GUI launches don't read your shell profile, so add the usual cargo locations
export PATH="$HOME/.cargo/bin:/home/linuxbrew/.linuxbrew/bin:$PATH"

notify() {
    if command -v notify-send >/dev/null; then
        notify-send -a GitGud -i "$PWD/assets/logo/gitgud.svg" "GitGud" "$1"
    else
        echo "$1" >&2
    fi
}

if ! command -v cargo >/dev/null; then
    notify "cargo not found – install Rust (https://rustup.rs)"
    exit 1
fi

LOG="$PWD/target/start-gitgud.log"
mkdir -p target

# First build takes minutes; later ones only recompile what changed
if [ ! -x target/debug/gitgud ]; then
    notify "Building GitGud – this takes a few minutes the first time …"
fi
if ! cargo build >"$LOG" 2>&1; then
    notify "Build failed – see target/start-gitgud.log"
    exit 1
fi

exec target/debug/gitgud "$@"
