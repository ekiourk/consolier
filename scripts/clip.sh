#!/bin/sh
# Makes assets/orders.gif, the clip in the README, from assets/orders.tape.
# Needs vhs (https://github.com/charmbracelet/vhs) and the DejaVu Sans Mono font.
set -eu
cd "$(dirname "$0")/.."
command -v vhs >/dev/null || { echo "error: vhs is not installed" >&2; exit 1; }

cargo build --release -p consolier

# The deck remembers the last restart, and the story starts without one.
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
trap 'exit 1' INT TERM
export XDG_RUNTIME_DIR="$TMP" XDG_STATE_HOME="$TMP/state" XDG_DATA_HOME="$TMP/data"
export XDG_CONFIG_HOME="$TMP/config"
target="${CARGO_TARGET_DIR:-target}"
PATH="$(cd "$target/release" && pwd):$PATH"
export PATH
vhs assets/orders.tape
ls -l assets/orders.gif
