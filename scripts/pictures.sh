#!/bin/sh
# Makes the pictures in docs/images from the tapes in scripts/pictures.
# Usage: scripts/pictures.sh [NAME...], such as orders; all of them without one.
# Needs vhs (https://github.com/charmbracelet/vhs), Python 3 and the DejaVu Sans
# Mono font. The machine, the cluster and the website in the pictures
# are made up.
set -eu
cd "$(dirname "$0")/.."
command -v vhs >/dev/null || { echo "error: vhs is not installed" >&2; exit 1; }

if [ $# = 0 ]; then
    for tape in scripts/pictures/*.tape; do
        set -- "$@" "$(basename "$tape" .tape)"
    done
fi

cargo build --release -p consolier
target="${CARGO_TARGET_DIR:-target}"
PATH="$(pwd)/scripts/pictures/stand-ins:$(cd "$target/release" && pwd):$PATH"
export PATH

# Nothing of this computer's own settings, plugins or history is in a picture.
cluster=
TMP=$(mktemp -d)
trap 'kill "$cluster" 2>/dev/null || true; rm -rf "$TMP"' EXIT
trap 'exit 1' HUP INT TERM
export XDG_STATE_HOME="$TMP/state" XDG_DATA_HOME="$TMP/data" XDG_CONFIG_HOME="$TMP/config"

export KUBECONFIG="$TMP/kubeconfig"
python3 scripts/pictures/cluster.py "$KUBECONFIG" &
cluster=$!
while [ ! -e "$KUBECONFIG" ]; do
    kill -0 "$cluster" || { echo "error: the made-up cluster did not start" >&2; exit 1; }
    sleep 0.1
done

for name in "$@"; do
    # The orders deck remembers the last restart, and its story starts without.
    export XDG_RUNTIME_DIR="$TMP/$name"
    mkdir -m 700 "$XDG_RUNTIME_DIR"
    vhs "scripts/pictures/$name.tape"
done
ls -l docs/images
