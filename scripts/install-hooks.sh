#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${REPO_ROOT}"

chmod +x .githooks/pre-commit
git config --local core.hooksPath .githooks
echo "Configured local Git hooks path to .githooks (pre-commit privacy check enabled)."
