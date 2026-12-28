# Public Repository & Open-Source Readiness

This checklist tracks the remaining work for VEYXON's public language repository and future alpha/release readiness. **The public product is the VEYXON programming language and the source and tooling required to use, build, test, and develop with it, not the maintainer's private operational workspace or personal data.**

Public visibility and dual licensing do not mean the prototype is production-ready, security-audited, or open to outside code contributions.

**Last repository check:** 2026-12-21
**Repository:** `piyushverma70/VEYXON_Language`<br>
**Visibility:** Public (confirmed on 2026-12-19)  
**Development baseline:** M9.6.2 complete; v1.0.0 Stable published 21 December 2026 after founder Windows/IDE testing and explicit founder approval (founder gate).

## Public/private boundary

### Intended public content

Keep only material that is useful and safe for developers to adopt VEYXON:

- VEYXON compiler, interpreter, VM, IR, runtime, standard-library, backend, LSP, package-manager, and other language/tooling source code.
- Public language specification, API and architecture documentation, examples, tests, compatibility information, and user-facing release notes.
- Build and CI configuration necessary to verify public source code and without privileged credentials or private infrastructure.
- Licenses, third-party notices, security policy, contribution status, and other project-governance information meant for users.

The public repository must not become a mirror of the maintainer's entire development workspace.

### Keep private; never commit to the public repository

- API keys, access tokens, passwords, cookies, OAuth credentials, SSH keys, TLS/signing private keys, recovery codes, and release/publishing credentials.
- Personal or confidential information: private email addresses, phone numbers, home addresses, identity documents, account identifiers, private user data, and private correspondence.
- Cloud, hosting, billing, deployment, package-registry, and infrastructure configuration that reveals credentials or grants access.
- Internal AI-agent prompts and logs, scratch files, internal working notes, private code-review notes, private audit evidence, and unreleased security findings or exploit details.
- Local machine details and private environment files that are not required by VEYXON users.
- Any third-party material that is not licensed for redistribution.

Use a separate private workspace or private repository for internal project operations. Do not rely on a dot-prefixed directory name or `.gitignore` as a privacy boundary. Do not put secrets in source files, issues, discussions, Actions logs, caches, or artifacts. Store required CI/release credentials only in appropriately scoped GitHub secrets or supported short-lived identity mechanisms.

### Public-release review rule

Before every public commit, tag, release, or artifact upload, review the exact staged diff and generated outputs for private data, credentials, unrelated workspace files, and licensing restrictions. Review the complete tracked tree and relevant history during readiness audits. A file being ignored by Git does not make it private if it is already tracked or present in public history.

If a credential is exposed, revoke or rotate it immediately. Removing the current file alone does not invalidate a leaked credential or erase historical exposure. Any history cleanup must be planned carefully and must not replace credential rotation. Do not rewrite published history without explicit maintainer approval.

## Verified current state

- [x] **Public visibility:** GitHub repository metadata reports `public`. The maintainer has chosen to keep it public.
- [x] **Project license selection:** From v1.2.4, VEYXON is source-available under the VEYXON Custom Licence (see `LICENSE`, `LICENSING_HISTORY.md`); versions up to v1.2.3 remain MIT OR Apache-2.0 (legacy texts in `docs/licenses/`). Q-011 is resolved.
- [x] **Governance files:** `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, and `SECURITY.md` are present. External code contributions remain closed until the maintainer explicitly opens them.
- [x] **Repository templates:** Bug report, feature request, and pull-request templates are present.
- [x] **Dependabot configuration:** Weekly Cargo and GitHub Actions update checks are configured in `.github/dependabot.yml`. Repository-level Dependabot alerts and security updates are enabled (verified through GitHub metadata).
- [x] **Workflow configuration:** Windows Native, Linux Native, Android ARM64, WASI, WebAssembly, and Gitleaks flow files define push, pull-request, and manual-dispatch triggers and declare read-only `contents` permissions. Checkout steps do not persist credentials. Linux, Android, WASI, WebAssembly, and Windows workflows pin Rust 1.100.1; WASI pins Wasmtime 48.0.11 and wasm-tools 1.264.0 with SHA-256 checksums.
- [x] **M9.2 and M9.3 exact-SHA CI:** Linux Native, Android ARM64, WASI, and WebAssembly passed on M9.2 (`56fa8ed005b7e22933e48bb8734da9a618e86895`) and M9.3 (`08f3ea6d5cf355e21a253b75a049a3d81ac4977c`; run IDs `50462781969`, `50462781878`, `50462781934`, and `50462781943`). On M9.4, all six required workflows passed on merge commit `0f76de45a954b419c00d86e5eedf1ac8170af673`: Windows Native `50592729129`, Linux Native `50592729041`, Android ARM64 Native `50592729053`, WebAssembly `50592729180`, WASI `50592729051`, and Gitleaks `50592729132`; CodeQL `50592728731` also passed.
- [x] **Physical Android device validation (2026-12-20):** Six ELF executables built with NDK r30 for `aarch64-linux-android21` were pushed to `/data/local/tmp`, executed on a connected Xiaomi POCO `24066PC95I` (Android 16 / API 36, `arm64-v8a`, 4 KB page size), and matched host Interpreter/VM output; a divide-by-zero case returned exit code 1. Android remains ELF executable cross-compilation only (no APK or JNI).
- [x] **Current-tree public/private classification:** Internal working material (agent milestone records and prompts, the original internal agent instructions, and the internal M9.0 stabilization audit) was copied to a separate private workspace outside this repository and removed from the current public tree. `AGENTS.md` is now a sanitized developer-facing guide. Built `.vsix` files were removed from the tree and are ignored.
- [x] **Current-tree secret scan:** Pattern scans of tracked text files found no private keys, API tokens, or credential files. Generated executables and archives are not tracked except for extension source assets. No submodules or Git LFS pointers are present.
- [x] **Git-history exposure review completed:** At the time of that earlier review, all reachable commits and remote branches (main plus Dependabot branches) were reviewed and no tags existed. Current state (checked 2026-12-21): two published prerelease tags exist, `v1.0.0-rc.1` (target `6aa06ac`) and `v1.0.0-rc.2` (target `1a667a8`); these tag objects/targets have not received a fresh full historical exposure audit. No private keys or known token patterns were found. Historical commits still contain the removed internal files (`.agents/`, earlier `AGENTS.md`, and the M9.0 audit report) and local machine path strings. These remain publicly accessible in Git history until a separately approved history cleanup is performed. No history rewrite has been performed.
- [x] **GitHub artifacts and releases:** Stable v1.0.0 published 21 December 2026 (7 assets); earlier prereleases v1.0.0-rc.1/rc.2 remain as history. Actions artifacts are short-retention build outputs from public source and do not contain repository secrets. Actions workflow files do not reference secrets.
- [x] **Profile README:** A VEYXON section is present in `piyushverma70/piyushverma70` and links to the public project repository.

## Remaining work and known exposure

- [x] **GitHub security settings:** Verified through repository metadata on 2026-12-19: secret scanning, push protection, and Dependabot security updates are enabled; Dependabot alerts enabled. Private vulnerability reporting enabled. CodeQL/code scanning configured via default setup (0 alerts). Secret scanning non-provider patterns and validity checks remain disabled (require GitHub UI manual action). Branch protection: force pushes blocked, deletions blocked, admins not enforced. Repository topics: 11 topics set.
- [x] **Historical cleanup decision:** Separate cleanup plan exists at `F:\\ANTIGRAVITY\\VYRON_INTERNAL_PRIVATE\\HISTORICAL_CLEANUP_PLAN.md` (draft, not executed). Requires explicit founder approval before any destructive history rewrite. Plan accounts for: `.agents/` files (34 internal PRD/prompt/progress files), original `AGENTS.md`, `M9_STABILIZATION_AUDIT.md`, local path strings. Historical Git consolidation plan also prepared at `HISTORICAL_CONSOLIDATION_PLAN.md`. Option A (leave history unchanged) or Option B (rewrite with approval) under founder review.
- [x] **Local Windows and Android crypto verification (2026-12-19):** `cargo fmt --all -- --check`, `cargo check --workspace`, and `cargo test --workspace` passed (178 passed, 0 failed, 0 ignored). The workspace test run passed after quoting the executable path in the GDB `file` command in `crates/veyxon-backend-llvm/tests/m74_tests.rs`. `cargo check -p veyxon-net-crypto --target x86_64-pc-windows-gnu` and `cargo check -p veyxon-net-crypto --target aarch64-linux-android` passed using the installed Android NDK and ARM64 sysroot. Full Android artifact/ELF CI validation also passed on PR #9 (run `50508639124`).
- [x] **Local path strings in compiler/test source:** Removed `F:\\VYRON_TOOLS` hardcoded paths from 5 source/test files: `crates/veyxon-backend-llvm/src/toolchain.rs`, `target.rs`, `tests/m74_tests.rs`, `crates/veyxon-backend-wasm/src/builder.rs`, `toolchain.rs`. Tools now discovered via env vars + PATH. Error messages updated to reference PATH/env vars.
- [x] **Commit author identity review:** Local Git config verified: `Piyush Verma <piyushverma5534@gmail.com>` (author and committer). GitHub authenticated push account: `piyushverma70`. Founder attestation recorded in OWNERSHIP.md (PR #20) that both historical Git identities are his own; history not rewritten and identities not consolidated.
- [x] **Third-party inventory and target notice packaging:** `scripts/verify-third-party-notices.py` checks all locked Cargo package/version/license/relationship rows. `scripts/package-third-party-notices.py` selects the normal runtime dependency graph for Linux, Windows GNU, Android ARM64, or WASI and collects license/copyright/NOTICE files from exact resolved crate sources. Linux, Android, and WASI workflows package these bundles and validate archive contents; browser WebAssembly bundles the VEYXON license texts and inventory summary. Local target packaging passed for Linux, Windows GNU, Android ARM64, and WASI. On PR #9, the Linux, Android, WASI, WebAssembly, and Gitleaks workflows passed for readiness commit `926f29e0798b9ab7c3f6d5f6fb96d7fccdb0ff69` (run IDs `50508639104`, `50508639124`, `50508639033`, `50508639102`, and `50508639137`). This is technical evidence, not legal clearance. The Windows Native workflow now packages and validates third-party notices (added in M9.4).
- [x] **Per-crate Cargo metadata:** All 18 workspace crates explicitly inherit the workspace license via `license.workspace = true`. Verified with `cargo metadata --format-version 1` (all show `MIT OR Apache-2.0`).
- [x] **rustls provider selection:** Native builds explicitly select AWS-LC and use `builder_with_provider()` with safe TLS 1.2/1.3 defaults. WASI retains Ring because the current workflow has no WASI C sysroot for AWS-LC; rustls 0.23.49 deprecates Ring's `default_provider()` because it lacks post-quantum algorithms. This upstream warning remains documented and non-blocking; do not change provider behavior solely to silence it.
- [x] **CI privilege hardening:** Third-party Actions are pinned to verified full commit SHAs (`actions/checkout`, `actions/upload-artifact`), workflows use read-only permissions and non-persistent checkout credentials, and explicit timeouts are set on all jobs. Gitleaks keeps full-history and working-tree scans with a SHA-pinned checkout and checksum-pinned CLI. Dependabot upgrade PRs remain subject to review.
- [x] **Pull-request trigger evidence:** Verified via draft PR #8 (temporary maintainer-controlled branch, closed after verification). All 4 workflows passed on PR event: Linux Native (run ID 50470776658, 5m24s), Android ARM64 (run ID 50470776698, 3m4s), WASI (run ID 50470776744, 9m34s), WebAssembly (run ID 50470776756, 6m44s). PR closed and branch cleaned up.
- [x] **GitHub About topics:** 11 topics configured and verified via GitHub API: android, compiler, interpreter, llvm, lsp, programming-language, rust, virtual-machine, wasi, wasm, webassembly.
- [ ] **Profile settings:** Review profile Bio and pinned repositories. The profile README is updated; Bio and pin state have not been verified here.
- [ ] **Contribution opening decision:** Keep external code contributions closed until the maintainer explicitly approves the process and review expectations.
- [x] **Manifest-level network sandboxing (`L-03` / `D-024` / `D-025` — implemented in M9.6.1):** Implemented and security-tested per-program `[permissions.network]` in `veyxon.toml`, standalone default-deny (`--allow-net[=HOSTS]` / `VEYXON_NET_ALLOW`), `allow_private = false`, `allow_redirects = false`, `allow_wildcards = false`, root-manifest dependency inheritance, most-restrictive `VEYXON_NET_*` intersection, and Native startup policy embedding across Interpreter, VM, Windows, Linux, and Android ARM64. Governs VEYXON-managed APIs (`net.*`, `http.*`) only; does not claim OS-level isolation against arbitrary native FFI, linked libraries, or direct OS syscalls.
- [ ] **Stable v1.0.0 preparation (M9.6.2):** RC2 installers, `INSTALL.md`, `RELEASE_NOTES.md`, `CHANGELOG.md`, VSIX, checksums, Cargo SBOM, and `release-rc.yml` are prepared. Final `v1.0.0` pending fresh candidate artifacts from latest verified main, candidate install/upgrade/uninstall verification, founder Windows + VS Code/Antigravity extension testing, and explicit founder approval. Paid legal review, trademark registration, and code-signing are planned for a future phase, not mandatory blockers.
- [ ] **Code signing & binary provenance:** Windows and Linux artifacts are unsigned (no Authenticode/GPG; planned for a future phase), so SmartScreen warnings may appear. SHA-256 checksums provide integrity checking, not publisher identity. The Cargo SBOM is a Cargo dependency inventory, not a complete inventory of external build tools.

## Current public-exposure warning

The repository has been public since 2026-12-19. Earlier commits, tracked files, artifacts, and repository surfaces may already be publicly accessible. The current tree has been reviewed for private material, but historical commits still contain removed internal files and local path strings. Do not claim that all historical content, internal working material, artifacts, dependencies, or repository settings have been security-cleared until the outstanding items above are resolved.

## Evidence of genuine maintenance

Build a genuine maintenance record through tested changes, reviewed commits, issue triage, transparent release notes, reproducible verification, and user feedback. Do not manufacture commits, stars, downloads, contributors, or project activity.

## Program applications

For maintainer or open-source program applications, use accurate public repository links and describe only responsibilities and project activity that can be independently verified. Program operators make their own selection decisions.

## Stable v1.0.0 readiness update (21 Dec 2026)

- Merged: PR #19 docs sync, #20 ownership record, #21 Windows cache-lock race, #22 conformance tests (9 tests, interpreter + VM), #23 build-lock timeout, #24 CI cargo cache, #25 Linux ETXTBSY test retry, #26 Ed25519 `verify_strict()` hardening, #27 WASM ETXTBSY test retry, #28 documentation/security/legal/roadmap synchronization (merge `e146c2e`).
- Linux RC2 install evidence: tarball SHA-256 matched published sums; clean-prefix install, interpreter + VM execution, reinstall/upgrade, and uninstall all passed (21 Dec 2026). Fresh 1.0.0 candidate package retest remains.
- Internal native FFI review (not independent certification): no Critical/High confirmed findings within the documented caller contract; Medium hardening items (refcount overflow guard, byte-size slice length checks, documented single-threaded handle assumption) recorded for follow-up.
- Pending: founder Windows EXE/MSI install test and VS Code/Antigravity extension test; fresh candidate artifacts; stable tag only on explicit founder approval. Historical Git exposure disclosure above remains in force.
