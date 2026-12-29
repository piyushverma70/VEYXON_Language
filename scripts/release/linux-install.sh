#!/usr/bin/env bash
set -euo pipefail

PREFIX="${HOME}/.local/veyxon"
NO_MODIFY_PATH=0
SRC_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --prefix)
      PREFIX="$2"
      shift 2
      ;;
    --no-modify-path)
      NO_MODIFY_PATH=1
      shift
      ;;
    --help|-h)
      echo "Usage: ./install.sh [--prefix <dir>] [--no-modify-path]"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 2
      ;;
  esac
done

if [[ ! -x "${SRC_DIR}/bin/veyxon" ]] || [[ ! -f "${SRC_DIR}/bin/libveyxon_rt_native.a" ]]; then
  echo "error: invalid VEYXON package layout in ${SRC_DIR}" >&2
  exit 1
fi

echo "Installing VEYXON 1.2.4 — Created by Piyush Verma"
echo "Target directory: ${PREFIX}"

mkdir -p "${PREFIX}"
for d in bin editors examples docs third-party-notices tools; do
  if [[ -d "${SRC_DIR}/${d}" ]]; then
    rm -rf "${PREFIX:?}/${d}"
    cp -a "${SRC_DIR}/${d}" "${PREFIX}/${d}"
  fi
done
for f in LICENSE LICENSING_HISTORY.md THIRD_PARTY_NOTICES.md ASSET_PROVENANCE.md README.md INSTALL.md RELEASE_NOTES.md; do
  if [[ -f "${SRC_DIR}/${f}" ]]; then
    cp -f "${SRC_DIR}/${f}" "${PREFIX}/${f}"
  fi
done
if [[ -f "${SRC_DIR}/uninstall.sh" ]]; then
  cp -f "${SRC_DIR}/uninstall.sh" "${PREFIX}/uninstall.sh"
  chmod +x "${PREFIX}/uninstall.sh"
fi
chmod +x "${PREFIX}/bin/veyxon"

if [[ "${NO_MODIFY_PATH}" -eq 0 ]]; then
  START_MARK="# >>> VEYXON PATH >>>"
  END_MARK="# <<< VEYXON PATH <<<"
  EXPORT_LINE="export PATH=\"${PREFIX}/bin:\$PATH\""
  for rc in "${HOME}/.profile" "${HOME}/.bashrc"; do
    touch "${rc}"
    if ! grep -Fq "${START_MARK}" "${rc}"; then
      printf '\n%s\n%s\n%s\n' "${START_MARK}" "${EXPORT_LINE}" "${END_MARK}" >> "${rc}"
      echo "Updated ${rc} with ${PREFIX}/bin"
    fi
  done
fi

"${PREFIX}/bin/veyxon" --version
if ! command -v llvm-as >/dev/null 2>&1 || ! command -v gcc >/dev/null 2>&1; then
  echo "Note: Interpreter, VM, check, test, pkg, and LSP are ready."
  echo "      Native 'veyxon build' requires llvm, clang/gcc, and lld (see INSTALL.md)."
fi
