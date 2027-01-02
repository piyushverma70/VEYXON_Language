#!/usr/bin/env bash
# Distro smoke test: install a built VEYXON Linux package in a clean
# container and verify the new-user path end to end.
# Usage: distro-smoke.sh <deb|tarball> <package-file>
set -euo pipefail

KIND="${1:?usage: distro-smoke.sh <deb|tarball> <package-file>}"
PKG="$(cd "$(dirname "${2:?package file required}")" && pwd)/$(basename "$2")"
EXPECTED_VERSION="veyxon 1.4.0"

# Native builds need a system C linker (documented prerequisite).
if ! command -v cc >/dev/null 2>&1; then
  if command -v apt-get >/dev/null 2>&1; then
    apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq gcc >/dev/null
  elif command -v dnf >/dev/null 2>&1; then
    dnf install -y -q gcc
  elif command -v pacman >/dev/null 2>&1; then
    pacman -Sy --noconfirm --needed gcc >/dev/null
  fi
fi

case "$KIND" in
  deb)
    apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq "$PKG" >/dev/null
    ;;
  tarball)
    WORK="$(mktemp -d)"
    tar -xzf "$PKG" -C "$WORK"
    SRC=""
    for d in "$WORK"/*/; do [[ -f "${d}install.sh" ]] && SRC="${d%/}" && break; done
    [[ -n "$SRC" ]] || { echo "FAIL: install.sh not found in tarball" >&2; exit 1; }
    "$SRC/install.sh" --prefix /opt/veyxon-test --no-modify-path
    export PATH="/opt/veyxon-test/bin:$PATH"
    ;;
  *) echo "unknown kind: $KIND" >&2; exit 2 ;;
esac

echo "== version =="
OUT="$(veyxon --version)"
echo "$OUT"
[[ "$OUT" == "$EXPECTED_VERSION" ]] || { echo "FAIL: expected '$EXPECTED_VERSION'" >&2; exit 1; }

echo "== doctor =="
veyxon doctor

echo "== sample program =="
TMP="$(mktemp -d)"; cd "$TMP"
cat > hello.ve <<'VE'
name = "VEYXON"
show "Hello, {name}"
VE
veyxon check hello.ve
veyxon run hello.ve
veyxon vm hello.ve
veyxon build --release hello.ve
./hello

if [[ "$KIND" == "deb" ]]; then
  echo "== uninstall / leftovers =="
  DEBIAN_FRONTEND=noninteractive apt-get remove -y -qq veyxon >/dev/null
  [[ ! -e /usr/bin/veyxon ]] || { echo "FAIL: /usr/bin/veyxon left behind" >&2; exit 1; }
  [[ ! -e /usr/lib/veyxon ]] || { echo "FAIL: /usr/lib/veyxon left behind" >&2; exit 1; }
fi

echo "DISTRO SMOKE PASS ($KIND)"
