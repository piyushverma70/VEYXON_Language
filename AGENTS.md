# AGENTS.md — VEYXON Developer Guidelines

Developer-facing guidelines for the public `VEYXON_Language` repository.

## Repository Scope

This repository contains the VEYXON programming language and the source, tooling, tests, examples, and documentation needed to build, test, learn, and use it. It is not a mirror of the maintainer's private development workspace.

Public commits must contain only VEYXON project materials prepared for developers. Do not add credentials, personal or private data, private audit evidence, unreleased vulnerability details, internal business plans, private AI-agent prompts or logs, scratch files, local machine details, or unrelated workspace data.

## Project Direction

- **Central vision:** Extremely simple syntax, very high performance, high memory efficiency, and powerful development capabilities.
- **Maintainer governance:** The maintainer sets project direction and approves major architectural decisions.
- **Decision discipline:** Do not independently finalize `OPEN` or `PROPOSED` architectural decisions (see [DECISIONS_AND_OPEN_QUESTIONS.md](./DECISIONS_AND_OPEN_QUESTIONS.md)) or change VEYXON's core philosophy.
- **Platforms:** Target Windows, Linux, Android, and Web. macOS and iOS are excluded (`CONFIRMED`).

## Development Rules

- **Inspect first:** Read the relevant files and check `git status` before editing code.
- **Preserve architecture and compatibility:** Keep existing crate boundaries, the `.ve` extension, CLI commands (`veyxon file.ve`, `run`, `vm`, `ir`, `bytecode`, `check`, `test`, `build`, `repl`), and backward compatibility.
- **Keep documentation accurate:** Synchronize project docs with actual behavior. Mark unapproved designs as `PROPOSED` or `OPEN`.
- **External contributions:** Public visibility does not open external code contributions. Follow [CONTRIBUTING.md](./CONTRIBUTING.md).
- **Licensing:** VEYXON is source-available under the VEYXON Custom Licence from v1.2.4 (versions up to v1.2.3 remain MIT OR Apache-2.0; see LICENSING_HISTORY.md). Preserve third-party license and attribution boundaries.

## Local Checks

Use the Rust toolchain documented by the project. The baseline checks are:

```sh
cargo fmt --all -- --check
cargo check --workspace
cargo test --workspace
```

Target-specific checks may need LLVM, a linker, Node.js, Wasmtime, wasm-tools, or the Android NDK. Follow the GitHub Actions workflows for the exact setup.

## Public-Release Safety Checklist

Run this checklist before every commit, tag, release, or artifact upload:

1. Inspect the staged file list and the complete staged diff.
2. Check for secrets, tokens, private keys, private data, and internal files.
3. Check that no generated build output, local workspace files, or unrelated files are staged.
4. Confirm third-party license and attribution requirements are met.
5. Confirm workflows do not expose credentials and use least-privilege permissions.
6. Review the final public commit before pushing.

`.gitignore` does not untrack committed files and does not remove files from Git history. If a credential is exposed, revoke or rotate it immediately; removing a file from the current tree does not invalidate the credential.

## Privacy & Hook Enforcement

- Never commit private AI-agent prompts, internal PRDs, internal operational notes, or private audit documents.
- Never commit personal local machine paths, credentials, `.env` files, or private local configuration.
- Enable the repository pre-commit privacy hook on every clone:
  - Windows (PowerShell): `.\scripts\install-hooks.ps1`
  - Linux / Git Bash: `bash scripts/install-hooks.sh`
- Run `python scripts/check-privacy.py --staged` (and `python scripts/test-privacy.py`) before submitting changes.
- Never bypass a failed privacy check (such as `--no-verify`) without investigating and resolving the reported violation.

## Security Reporting

Do not open public issues for unpatched vulnerabilities. Follow [SECURITY.md](./SECURITY.md).
