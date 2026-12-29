#!/bin/sh
# Runs install.sh against fake downloads. `curl`, `uname` and `minisign` are
# stubs, and PATH holds only the tools each case is meant to have.
# shellcheck disable=SC2016 # stub bodies are expanded when the stub runs
set -eu

INSTALLER="${1:-$(dirname "$0")/install.sh}"
ROOT=$(mktemp -d)
trap 'rm -rf "$ROOT"' EXIT
NAME=consolier-x86_64-linux
FAILED=0

# Start a case: a valid release, sha256sum available, no minisign.
setup() {
  CASE=$1
  DIR="$ROOT/case"
  rm -rf "$DIR"
  mkdir -p "$DIR/bin" "$DIR/release" "$DIR/home"
  for tool in sh awk cat cp gzip install mkdir mktemp rm tar; do
    ln -s "$(command -v "$tool")" "$DIR/bin/$tool"
  done
  stub uname 'case "$1" in -s) echo Linux ;; -m) echo x86_64 ;; esac'
  # Serves files from the release directory; anything else is a 404.
  stub curl 'while [ $# -gt 0 ]; do
  case "$1" in -o) out=$2; shift ;; https://*) url=$1 ;; esac
  shift
done
file="$RELEASE/${url##*/}"
[ -f "$file" ] || { echo "curl: 404 $url" >&2; exit 22; }
if [ -n "${out:-}" ]; then cp "$file" "$out"; else cat "$file"; fi'
  with_hash_tool sha256sum

  printf '#!/bin/sh\necho "consolier 9.9.9"\n' > "$DIR/$NAME"
  chmod +x "$DIR/$NAME"
  tar czf "$DIR/release/$NAME.tar.gz" -C "$DIR" "$NAME"
  hash_file "$DIR/release/$NAME.tar.gz" > "$DIR/release/$NAME.tar.gz.sha256"
  echo "signature" > "$DIR/release/$NAME.tar.gz.minisig"
}

stub() {
  printf '#!/bin/sh\n%s\n' "$2" > "$DIR/bin/$1"
  chmod +x "$DIR/bin/$1"
}

hash_file() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1"; else shasum -a 256 "$1"; fi
}

# Give the case one hashing tool, whichever one this machine really has.
with_hash_tool() {
  rm -f "$DIR/bin/sha256sum" "$DIR/bin/shasum"
  if real=$(command -v sha256sum); then run="exec $real"; else run="exec $(command -v shasum) -a 256"; fi
  case "$1" in
    sha256sum) stub sha256sum "$run \"\$@\"" ;;
    shasum) stub shasum "[ \"\$1 \$2\" = '-a 256' ] || exit 64; shift 2; $run \"\$@\"" ;;
    none) ;;
  esac
}

run_installer() {
  STATUS=0
  env -i HOME="$DIR/home" PATH="$DIR/bin" RELEASE="$DIR/release" \
    "$DIR/bin/sh" "$INSTALLER" > "$DIR/output" 2>&1 || STATUS=$?
}

report() {
  if [ -z "$1" ]; then
    echo "ok   $CASE"
  else
    echo "FAIL $CASE: $1"
    awk '{print "     | " $0}' "$DIR/output"
    FAILED=1
  fi
}

expect_installed() {
  run_installer
  why=
  [ "$STATUS" -eq 0 ] || why="exit $STATUS"
  [ -x "$DIR/home/.local/bin/consolier" ] || why="$why, nothing installed"
  grep -q "$1" "$DIR/output" || why="$why, output lacks '$1'"
  report "$why"
}

expect_refused() {
  run_installer
  why=
  [ "$STATUS" -ne 0 ] || why="exit 0"
  [ ! -e "$DIR/home/.local/bin/consolier" ] || why="$why, binary was installed"
  grep -q "$1" "$DIR/output" || why="$why, output lacks '$1'"
  report "$why"
}

setup "valid checksum and signature"
stub minisign 'exit 0'
expect_installed "signature verified"

setup "no minisign: installs and says the signature was not checked"
expect_installed "signature NOT checked"

setup "no sha256sum: uses shasum"
with_hash_tool shasum
expect_installed "installed consolier 9.9.9"

setup "no hashing tool"
with_hash_tool none
expect_refused "sha256sum or shasum"

setup "missing checksum"
rm "$DIR/release/$NAME.tar.gz.sha256"
expect_refused "no sha256 checksum"

setup "empty checksum"
: > "$DIR/release/$NAME.tar.gz.sha256"
expect_refused "no sha256 checksum"

setup "wrong checksum"
echo "0000  $NAME.tar.gz" > "$DIR/release/$NAME.tar.gz.sha256"
expect_refused "sha256 mismatch"

setup "missing signature with minisign installed"
stub minisign 'exit 0'
rm "$DIR/release/$NAME.tar.gz.minisig"
expect_refused "no minisign signature"

setup "invalid signature"
stub minisign 'exit 1'
expect_refused "signature verification FAILED"

exit $FAILED
