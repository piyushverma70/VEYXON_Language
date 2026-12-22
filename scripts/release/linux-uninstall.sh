#!/usr/bin/env bash
set -euo pipefail

PREFIX="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)}"
START_MARK="# >>> VEYXON PATH >>>"
END_MARK="# <<< VEYXON PATH <<<"

for rc in "${HOME}/.profile" "${HOME}/.bashrc"; do
  if [[ -f "${rc}" ]] && grep -Fq "${START_MARK}" "${rc}"; then
    tmp="$(mktemp)"
    awk -v s="${START_MARK}" -v e="${END_MARK}" '
      $0 == s { skip = 1; next }
      $0 == e { skip = 0; next }
      !skip { print }
    ' "${rc}" > "${tmp}"
    mv "${tmp}" "${rc}"
  fi
done

if [[ -d "${PREFIX}" ]] && [[ -x "${PREFIX}/bin/veyxon" ]]; then
  rm -rf "${PREFIX}"
  echo "Uninstalled VEYXON from ${PREFIX}"
else
  echo "No VEYXON installation found at ${PREFIX}" >&2
  exit 1
fi
