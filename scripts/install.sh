#!/bin/sh
# consolier installer: fetches the latest GitHub release for this machine
# into ~/.local/bin. Set CONSOLIER_VERSION to pin, CONSOLIER_BIN_DIR to move.
# Installs nothing unless the sha256 matches and, when minisign is installed,
# the signature is valid.
set -eu

die() {
  echo "error: $1; nothing was installed" >&2
  exit 1
}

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

if command -v sha256sum >/dev/null 2>&1; then
  ACTUAL=$(sha256sum "$TMP/consolier.tar.gz")
elif command -v shasum >/dev/null 2>&1; then
  ACTUAL=$(shasum -a 256 "$TMP/consolier.tar.gz")
else
  die "cannot check the download: sha256sum or shasum is required"
fi
EXPECTED=$(curl -fsSL "$URL.sha256") || EXPECTED=
[ -n "$EXPECTED" ] || die "no sha256 checksum could be downloaded for this release"
# Both are "<hash>  <file name>"; only the hash is compared.
[ "${ACTUAL%% *}" = "${EXPECTED%% *}" ] || die "sha256 mismatch"

MINISIGN_PUB="RWRdK3kFAxrzQXq9OTTXSqw6if1IJ9HW2BXdKONDdTpPiWM3yX3nL30R"
if command -v minisign >/dev/null 2>&1; then
  curl -fsSL "$URL.minisig" -o "$TMP/consolier.tar.gz.minisig" \
    || die "no minisign signature could be downloaded for this release"
  minisign -Vm "$TMP/consolier.tar.gz" -x "$TMP/consolier.tar.gz.minisig" -P "$MINISIGN_PUB" >/dev/null \
    || die "minisign signature verification FAILED"
  echo "sha256 and minisign signature verified"
else
  echo "warning: sha256 verified, but signature NOT checked: minisign is not installed" >&2
fi

tar xzf "$TMP/consolier.tar.gz" -C "$TMP"
mkdir -p "$BIN_DIR"
install -m 0755 "$TMP/$ARTIFACT" "$BIN_DIR/consolier"
echo "installed $("$BIN_DIR/consolier" --version) to $BIN_DIR/consolier"
case ":$PATH:" in *":$BIN_DIR:"*) ;; *) echo "note: add $BIN_DIR to PATH" ;; esac
