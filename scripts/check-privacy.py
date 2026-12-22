#!/usr/bin/env python3
"""Cross-platform privacy and local-path scanner for VEYXON public commits and CI."""

from __future__ import annotations

import argparse
import pathlib
import re
import subprocess
import sys
from dataclasses import dataclass

PROHIBITED_DIR_PREFIXES = (
    ".agents/",
    ".freebuff/",
    ".cline/",
    ".cursor/",
    ".veyxon-local/",
)

PROHIBITED_EXACT_NAMES = {
    ".clinerules",
    ".cursorrules",
    ".windsurfrules",
    "CLAUDE.md",
    "M9_STABILIZATION_AUDIT.md",
    "HISTORICAL_CLEANUP_PLAN.md",
    "HISTORICAL_CONSOLIDATION_PLAN.md",
}

PROHIBITED_NAME_PATTERNS = (
    re.compile(r"^.*_prompt\.md$", re.IGNORECASE),
    re.compile(r"^.*_PRD\.md$", re.IGNORECASE),
    re.compile(r"^.*_progress\.txt$", re.IGNORECASE),
    re.compile(r"^PRIVATE_.*\.md$", re.IGNORECASE),
    re.compile(r"^INTERNAL_.*\.md$", re.IGNORECASE),
    re.compile(r"^.*_PRIVATE_NOTES\.md$", re.IGNORECASE),
    re.compile(r"^\.env(\..+)?$", re.IGNORECASE),
    re.compile(r"^.*\.(pem|key|p12|pfx)$", re.IGNORECASE),
)

# Construct sensitive path patterns dynamically so this file does not self-trigger.
_P_WIN_BASE = r"[A-Za-z]:(?:\\+|/)"
_P_WS_DIRS = "(?:" + "|".join([
    "ANTI" + "GRAVITY",
    "VYRON" + "_TOOLS",
    "VEYXON_PRIVATE" + "_BACKUPS",
    "VYRON_INTERNAL" + "_PRIVATE",
    "01_GIT" + "_WORKSPACES",
    "03_" + "RELEASES",
    "04_DOCUMENTATION" + "_AND_REPORTS",
]) + ")"

PERSONAL_PATH_PATTERNS = (
    ("personal workspace or toolchain drive path", re.compile(_P_WIN_BASE + _P_WS_DIRS, re.IGNORECASE)),
    ("personal Windows user profile path", re.compile(r"C:(?:\\+|/)Users(?:\\+|/)(?!(?:Public|Default|<user>|username|runneradmin)\b)[A-Za-z0-9._ -]+(?:\\+|/)", re.IGNORECASE)),
    ("personal macOS user home path", re.compile(r"/Users/(?!(?:Shared|<user>|username|runner)\b)[A-Za-z0-9._-]+/")),
    ("personal Linux user home path", re.compile(r"/home/(?!(?:runner|ubuntu|user|<user>|username)\b)[A-Za-z0-9._-]+/")),
)

# Audited intentional references ONLY (narrowly scoped to specific files & lines).
_VT = "VYRON" + "_TOOLS"
AUDITED_ALLOWLIST = {
    "OPEN_SOURCE_READINESS.md": (
        re.compile(r"HISTORICAL_CLEANUP_PLAN\.md"),
        re.compile(r"Removed `F:\\\\" + _VT + r"` hardcoded paths"),
    ),
    "scripts/release/package-windows.ps1": (
        re.compile(r"^\s*\$candidates\s*\+=\s*'F:\\" + _VT + r"\\wix314'\s*$"),
    ),
}


@dataclass(frozen=True)
class Finding:
    path: str
    line: int
    message: str


def normalize_rel(path: str) -> str:
    norm = path.replace("\\", "/")
    while norm.startswith("./"):
        norm = norm[2:]
    return norm


def is_prohibited_path(rel_path: str) -> str | None:
    norm = normalize_rel(rel_path)
    # Git paths are case-sensitive on some platforms, but privacy rules must
    # behave consistently across Windows, macOS, and Linux.
    norm_casefold = norm.casefold()
    for prefix in PROHIBITED_DIR_PREFIXES:
        prefix_casefold = prefix.casefold()
        if norm_casefold.startswith(prefix_casefold) or f"/{prefix_casefold}" in norm_casefold:
            return f"prohibited private directory '{prefix}'"
    name = pathlib.PurePosixPath(norm).name
    if name.casefold() in {item.casefold() for item in PROHIBITED_EXACT_NAMES}:
        return f"prohibited internal/private filename '{name}'"
    for pat in PROHIBITED_NAME_PATTERNS:
        if pat.match(name):
            return f"prohibited private/sensitive filename pattern '{name}'"
    return None


def is_allowed_line(norm_path: str, line_text: str) -> bool:
    patterns = AUDITED_ALLOWLIST.get(norm_path)
    if not patterns:
        return False
    return any(p.search(line_text) for p in patterns)


def scan_content(rel_path: str, data: bytes) -> list[Finding]:
    norm = normalize_rel(rel_path)
    findings: list[Finding] = []
    reason = is_prohibited_path(norm)
    if reason:
        findings.append(Finding(norm, 0, reason))
        return findings

    if b"\x00" in data[:8192]:
        return findings  # Skip binary files

    text = data.decode("utf-8", errors="replace")
    for idx, line_text in enumerate(text.splitlines(), 1):
        if is_allowed_line(norm, line_text):
            continue
        for label, pat in PERSONAL_PATH_PATTERNS:
            if pat.search(line_text):
                findings.append(Finding(norm, idx, f"detected {label}"))
    return findings


def git_output(args: list[str]) -> bytes:
    return subprocess.check_output(["git", *args])


def scan_staged() -> list[Finding]:
    raw = git_output(["diff", "--cached", "--name-only", "--diff-filter=ACMR", "-z"])
    paths = [p.decode("utf-8", errors="replace") for p in raw.split(b"\x00") if p]
    findings: list[Finding] = []
    for p in paths:
        norm = normalize_rel(p)
        reason = is_prohibited_path(norm)
        if reason:
            findings.append(Finding(norm, 0, reason))
            continue
        blob = git_output(["show", f":{norm}"])
        findings.extend(scan_content(norm, blob))
    return findings


def scan_diff(diff_range: str) -> list[Finding]:
    _, _, head_ref = diff_range.partition("..")
    head_ref = head_ref or "HEAD"
    raw = git_output(["diff", "--name-only", "--diff-filter=ACMR", "-z", diff_range])
    paths = [p.decode("utf-8", errors="replace") for p in raw.split(b"\x00") if p]
    findings: list[Finding] = []
    for p in paths:
        norm = normalize_rel(p)
        reason = is_prohibited_path(norm)
        if reason:
            findings.append(Finding(norm, 0, reason))
            continue
        blob = git_output(["show", f"{head_ref}:{norm}"])
        findings.extend(scan_content(norm, blob))
    return findings


def scan_files(paths: list[str]) -> list[Finding]:
    findings: list[Finding] = []
    for p in paths:
        norm = normalize_rel(p)
        reason = is_prohibited_path(norm)
        if reason:
            findings.append(Finding(norm, 0, reason))
            continue
        file_path = pathlib.Path(p)
        if file_path.is_file():
            findings.extend(scan_content(norm, file_path.read_bytes()))
    return findings


def main() -> int:
    parser = argparse.ArgumentParser(description="Scan repository changes for private files and local paths.")
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--staged", action="store_true", help="Scan staged Git changes.")
    group.add_argument("--diff", metavar="BASE..HEAD", help="Scan changed files in a Git diff range.")
    group.add_argument("--files", nargs="+", help="Scan specific file paths on disk.")
    args = parser.parse_args()

    if args.staged:
        findings = scan_staged()
    elif args.diff:
        findings = scan_diff(args.diff)
    else:
        findings = scan_files(args.files)

    if findings:
        for f in findings:
            loc = f"{f.path}:{f.line}" if f.line > 0 else f.path
            print(f"ERROR [privacy]: {loc}: {f.message}", file=sys.stderr)
        print(f"Privacy check FAILED ({len(findings)} issue(s) found).", file=sys.stderr)
        return 1

    print("Privacy check PASSED.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
