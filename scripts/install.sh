#!/bin/sh
# consolier installer: fetches the latest GitHub release for this machine
# into ~/.local/bin. Set CONSOLIER_VERSION to pin, CONSOLIER_BIN_DIR to move.
set -eu

REPO="${CONSOLIER_REPO:-ekiourk/consolier}"
BIN_DIR="${CONSOLIER_BIN_DIR:-$HOME/.local/bin}"

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)   ARTIFACT="consolier-x86_64-linux" ;;
  Darwin-arm64)   ARTIFACT="consolier-aarch64-macos" ;;
  *) echo "no prebuilt binary for $(uname -s)-$(uname -m); use: cargo install --git https://github.com/$REPO consolier" >&2; exit 1 ;;
esac

if [ -n "${CONSOLIER_VERSION:-}" ]; then
  URL="https://github.com/$REPO/releases/download/$CONSOLIER_VERSION/$ARTIFACT.tar.gz"
else
  URL="https://github.com/$REPO/releases/latest/download/$ARTIFACT.tar.gz"
fi

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
echo "fetching $URL"
curl -fsSL "$URL" -o "$TMP/consolier.tar.gz"
curl -fsSL "$URL.sha256" -o "$TMP/expected.sha256" || true
if [ -s "$TMP/expected.sha256" ]; then
  ( cd "$TMP" && awk '{print $1"  consolier.tar.gz"}' expected.sha256 | sha256sum -c - >/dev/null ) \
    || { echo "sha256 mismatch" >&2; exit 1; }
fi
MINISIGN_PUB="RWRdK3kFAxrzQXq9OTTXSqw6if1IJ9HW2BXdKONDdTpPiWM3yX3nL30R"
if command -v minisign >/dev/null 2>&1; then
  if curl -fsSL "$URL.minisig" -o "$TMP/consolier.tar.gz.minisig" 2>/dev/null; then
    minisign -Vm "$TMP/consolier.tar.gz" -x "$TMP/consolier.tar.gz.minisig" -P "$MINISIGN_PUB" >/dev/null \
      || { echo "minisign verification FAILED" >&2; exit 1; }
    echo "minisign signature verified"
  else
    echo "note: no signature published for this release; sha256 checked only" >&2
  fi
fi
tar xzf "$TMP/consolier.tar.gz" -C "$TMP"
mkdir -p "$BIN_DIR"
install -m 0755 "$TMP/$ARTIFACT" "$BIN_DIR/consolier"
echo "installed $("$BIN_DIR/consolier" --version) to $BIN_DIR/consolier"
case ":$PATH:" in *":$BIN_DIR:"*) ;; *) echo "note: add $BIN_DIR to PATH" ;; esac
