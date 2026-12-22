#!/usr/bin/env python3
"""Automated unit & integration tests for scripts/check-privacy.py."""

from __future__ import annotations

import pathlib
import subprocess
import sys
import tempfile

REPO_ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(REPO_ROOT / "scripts"))

import importlib.util

_SPEC = importlib.util.spec_from_file_location("check_privacy", REPO_ROOT / "scripts" / "check-privacy.py")
assert _SPEC and _SPEC.loader
cp = importlib.util.module_from_spec(_SPEC)
sys.modules["check_privacy"] = cp
_SPEC.loader.exec_module(cp)


def test_prohibited_agents_file_blocked() -> None:
    findings = cp.scan_content(".agents/ralph/new_prompt.md", b"# internal")
    assert findings, "Expected .agents/ file to be blocked"


def test_prohibited_paths_case_insensitive() -> None:
    blocked_paths = (
        ".AGENTS/hidden/notes.txt",
        "nested/.ClInE/prompt.txt",
        "config/CLAUDE.md",
        "notes/FEATURE_PROMPT.MD",
        "local/.ENV.LOCAL",
    )
    for rel_path in blocked_paths:
        findings = cp.scan_content(rel_path, b"private content")
        assert findings, f"Expected case-insensitive privacy block for {rel_path}"


def test_private_prompt_and_audit_blocked() -> None:
    f1 = cp.scan_content("notes/feature_prompt.md", b"prompt text")
    f2 = cp.scan_content("M9_STABILIZATION_AUDIT.md", b"audit")
    assert f1 and f2, "Expected *_prompt.md and M9_STABILIZATION_AUDIT.md to be blocked"


def test_personal_windows_path_blocked() -> None:
    sample_a = ("Build path: F:\\" + "ANTI" + "GRAVITY\\secret\\file.txt\n").encode("utf-8")
    sample_b = ("User dir: C:\\" + "Users\\Alice\\Desktop\\notes.txt\n").encode("utf-8")
    f1 = cp.scan_content("docs/guide.md", sample_a)
    f2 = cp.scan_content("crates/veyxon-cli/src/main.rs", sample_b)
    assert len(f1) == 1 and f1[0].line == 1
    assert len(f2) == 1 and f2[0].line == 1


def test_audited_intentional_references_allowed() -> None:
    for rel in ("OPEN_SOURCE_READINESS.md", "scripts/release/package-windows.ps1"):
        p = REPO_ROOT / rel
        findings = cp.scan_content(rel, p.read_bytes())
        assert not findings, f"Expected audited reference in {rel} to pass, got {findings}"


def test_normal_rust_and_markdown_pass() -> None:
    for rel in ("README.md", "AGENTS.md", "crates/veyxon-cli/src/main.rs"):
        p = REPO_ROOT / rel
        if p.is_file():
            findings = cp.scan_content(rel, p.read_bytes())
            assert not findings, f"Expected {rel} to pass, got {findings}"


def test_git_staged_clean_and_blocked() -> None:
    scanner = str(REPO_ROOT / "scripts" / "check-privacy.py")
    with tempfile.TemporaryDirectory() as tmp:
        repo = pathlib.Path(tmp)
        subprocess.run(["git", "init"], cwd=repo, check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["git", "config", "user.name", "Test User"], cwd=repo, check=True)
        subprocess.run(["git", "config", "user.email", "test@example.com"], cwd=repo, check=True)

        # 1. Clean Rust, Markdown, and dotfile paths pass --staged
        (repo / "src").mkdir()
        (repo / ".githooks").mkdir()
        (repo / "src" / "lib.rs").write_text("pub fn add(a: i32, b: i32) -> i32 { a + b }\n", encoding="utf-8")
        (repo / "README.md").write_text("# Public Docs\n", encoding="utf-8")
        (repo / ".githooks" / "pre-commit").write_text("#!/usr/bin/env sh\n", encoding="utf-8")
        subprocess.run(["git", "add", "src/lib.rs", "README.md", ".githooks/pre-commit"], cwd=repo, check=True)
        res_ok = subprocess.run([sys.executable, scanner, "--staged"], cwd=repo, capture_output=True, text=True)
        assert res_ok.returncode == 0, f"Expected clean staged commit to pass: {res_ok.stderr}"

        # 2. Staged personal path fails --staged
        (repo / "bad.md").write_text("Path: F:\\" + "VYRON" + "_TOOLS\\bin\n", encoding="utf-8")
        subprocess.run(["git", "add", "bad.md"], cwd=repo, check=True)
        res_bad = subprocess.run([sys.executable, scanner, "--staged"], cwd=repo, capture_output=True, text=True)
        assert res_bad.returncode != 0, "Expected personal Windows path in staged file to fail"


def main() -> int:
    tests = [
        test_prohibited_agents_file_blocked,
        test_prohibited_paths_case_insensitive,
        test_private_prompt_and_audit_blocked,
        test_personal_windows_path_blocked,
        test_audited_intentional_references_allowed,
        test_normal_rust_and_markdown_pass,
        test_git_staged_clean_and_blocked,
    ]
    for t in tests:
        t()
        print(f"PASS {t.__name__}")
    print(f"All {len(tests)} privacy tests PASSED.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
