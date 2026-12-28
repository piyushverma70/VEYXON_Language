# Changelog

This file records user-facing changes. VEYXON v1.2.4 follows v1.2.3, which follows v1.2.2, which follows v1.2.1, which follows v1.2.0, which follows v1.1.2, which follows v1.1.1, which follows v1.1.0 Easy Setup, which follows v1.0.0 Stable (published 21 December 2026).

## [1.2.4] — 2026-12-28

- **Licence:** VEYXON Custom Licence (source-available) applies from v1.2.4;
  versions up to and including v1.2.3 remain MIT OR Apache-2.0. See
  [LICENSING_HISTORY.md](./LICENSING_HISTORY.md) and [CLA.md](./CLA.md).

## [1.2.3]

- **Installer Window Fix:** The installer now uses the configured Glow/OpenGL renderer rather than the wgpu/DirectX 12 renderer used in an earlier v1.2.x attempt. The window uses a fixed 820×540, non-resizable viewport; if GUI initialization fails, the error is shown and setup continues with a visible passive install.

## [1.2.2]

- **Installer Window Fix:** The Windows installer window no longer hangs or opens off-screen on smaller displays: it now uses a smaller window that fits a 1024×768 screen, opens visible and centered, and falls back to software rendering when GPU rendering is unavailable.
- **"Did you mean ...?" Suggestions:** Mistyped names now get a helpful suggestion in plain English — for an undefined variable or function, an unknown standard-library module or function, and an unknown CLI command (for example, `veyxon chek` suggests `check`).
- **New Project Command:** `veyxon new myapp` creates a `myapp/` folder with a starter `main.ve`, a `README.md`, and a `veyxon.toml` (project name and version). It refuses to overwrite an existing non-empty folder.
- **New Standard Library Functions:** `string.trim`, `string.reverse`, `string.starts_with`, `string.ends_with`, and `string.replace` (an empty search text leaves the string unchanged), plus `list.reverse` (reverses in place) and `list.contains`. The online playground supports the same seven functions.

## [1.2.1] — Power Update

- **New File Extension `.ve`:** VEYXON source files now use `.ve` instead of `.vy` — compiler, editor extension, examples, docs and playground all updated. Rename existing files from `name.vy` to `name.ve`.

- **Structs + Methods:** `struct Point` with typed fields, constructor `Point(3, 4)`, field access/assignment, and methods taking `self`. No inheritance; composition instead.
- **Error Handling:** Result-style `return error "message"`, `if result is error`, `result.message`, `result.value`. No exceptions.
- **Namespaced Imports:** `import math`, `import helpers` with `helpers.add(...)` calls. Legacy `use` forms keep working.
- **Online Playground:** Static no-login playground in `playground/` — write and run VEYXON in the browser.
- **Smaller Windows Setup:** Packaging now bundles only the tools and DLLs the native build actually needs (PE import closure for LLVM/MinGW, linker-only MinGW subset, debug-symbol stripping), instead of whole tool folders.

## [1.1.2]

- **Input & Conversion:** New `io` module (`io.input(prompt)` reads one line from the keyboard, `R036` on end-of-input) and `convert` module (`to_number`, `to_int`, `to_string`) with clear errors on invalid number text (`R037`). Interpreter, VM, and native behave the same.
- **JSON:** New `json` module (`parse` to `Map<String, String>`, `stringify`, `is_valid`) with 1 MiB input and depth-32 limits (`R038`).
- **Files & Environment Everywhere:** `fs` and `env` now work in the interpreter, VM, and native Windows/Linux programs, safe by default: `fs` is confined to the program folder (`VEYXON_FS_ROOT` or the current directory; outside paths are rejected with `R021`), and `env` only reads names listed in `VEYXON_ALLOW_ENV`.
- **Bundled Tools in Packages:** Packaging now auto-stages the LLVM tools (and the MinGW-w64 linker subset on Windows) into `<install>/tools/` when they are available at packaging time, with a `TOOLS_LICENSE.txt` note, so new users need no separate LLVM/MinGW install or PATH editing for native builds.
- **Dependency Updates:** webpki-roots 1.0, ed25519-dalek 3.0, sha2 0.11, hmac 0.13, and egui/eframe 0.38, with code adapted to the new APIs.
- **Docs Sync:** User guide, language specification, README, and INSTALL updated to v1.1.2 (nested lists, ranges, block comments, new modules).

## [1.1.1]

- **Block Comments:** `#= ... =#` multi-line comments (nesting allowed) alongside `#` line comments; unclosed block comments report `L007`. Editor syntax highlighting and block-comment toggling updated.
- **Bundled Tools:** `veyxon doctor`, native builds, and WASM builds now look for compiler tools inside the install folder (`<install>/tools/`, including `tools/llvm/bin` and `tools/mingw/bin`) before the environment and PATH, and the packaging scripts can bundle tools via `VEYXON_BUNDLE_TOOLS_DIR`. Missing-tool hints now point to `veyxon setup` in plain language.
- **Extension Logo Fix:** The extension `icon.png` was stored as base64 text instead of a real PNG, so editors showed the default icon. VSIX packaging now always writes the real 128×128 PNG (decoding the stored form when needed) and fails if the icon is not a valid PNG.

## [1.1.0] — Easy Setup

- **Graphical Windows Installer:** Five-step installer (Welcome, Options, Editors, Installing, Finish) with square VEYXON logo, VS Code / Antigravity detection and tick-box selection, install-location picker, existing-install detection (Upgrade/Repair/Uninstall), and no personal-data collection, telemetry, or network calls. Linux installation remains command-based.
- **Extension Logo:** The combined VS Code / Antigravity extension now carries the square VEYXON icon.
- **`veyxon doctor`:** Checks CLI version, PATH registration, compiler tools, and target prerequisites with clear pass/fail output.
- **`veyxon setup`:** Guided optional toolchain setup for native, WebAssembly, WASI, and Android targets; explicit consent before any download and no silent PATH changes.
- **`veyxon preview`:** Builds browser WebAssembly, starts a local server, and opens the browser in one command.
- **Language:** Range expressions `1..10` (exclusive) and `1..=10` (inclusive), nested lists, return-type annotations (`-> i32`), `i64` and scalar `f32` types, int-to-float promotion in arithmetic, checked overflow with a clear error everywhere, a raised/configurable VM instruction limit, and faster native string concatenation. Interpreter, VM, and native behaviour match, covered by conformance tests.
- **Legacy Name Cleanup:** The deprecated `vyron` CLI shim, `vyron.toml`/`vyron.lock` recognition, and `VYRON_*` environment-variable fallbacks were removed; only VEYXON names remain in code. Historical records are unchanged.

## [1.0.0] — Stable (2026-12-21)

- **Compiler Stabilization (`S019` Parity):** `veyxon-sema` now rejects uncalled unannotated functions whose parameter or return types cannot be inferred (`S019`), aligning `veyxon check`, `veyxon run`, `veyxon vm`, and `veyxon build` (`veyxon-ir`'s `IR001` guard remains intact).
- **Stdlib Test Fix:** Corrected `examples/stdlib/string_test.ve::test_length` (`"VEYXON"` = `6` Unicode scalar values) and added multi-byte Unicode scalar test coverage.
- **Governance & Release Documentation:** Added draft ownership, IP provenance, contributor, trademark, unsigned-binary, and static-runtime review policies; synchronized v1.0.0 Stable release notes and installation docs.

## [1.0.0-rc.2] — Release Candidate (2026-12-20)

- Unified RC2 distribution: Windows EXE+MSI, Linux DEB+TAR.GZ (incl. Kali CI), combined VSIX with bundled icon theme, consolidated SHA-256 checksums and SBOM (PR #17); RC2 README/INSTALL documentation (PR #18).
- Workspace now has 18 crates (added `veyxon-setup`).

## [1.0.0-rc.1] — Release Candidate (2026-12-20)

### Milestone 9.6.2 — Release Readiness, VEYXON Rebrand & Packaging
- Adopted **VEYXON** (`vey-xon`, **VEYXON — Created by Piyush Verma**) as the official product identity (formerly VYRON), keeping the `.ve` source file extension unchanged.
- Renamed workspace crates (`veyxon-*`), primary CLI (`veyxon`), project manifest/lockfile (`veyxon.toml` / `veyxon.lock`), runtime ABI (`veyxon_rt_*`, `Veyxon*`), environment variables (`VEYXON_*`), and caches (`.veyxon-build`), while retaining temporary deprecated compatibility shims/fallbacks for `vyron`, `vyron.toml`, `vyron.lock`, `VYRON_*`, and `VyronWasm`.
- Bumped workspace crate version to `1.0.0` across all 17 crates and updated CLI banner (`veyxon 1.0.0 — Created by Piyush Verma`), LLVM DWARF producer string, and [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md).
- Updated `veyxon-language-support` extension to `1.0.0` with `resolveServerCommand()` fallback resolution (`veyxon.serverPath` quote stripping, `PATH`, and standard Windows/Linux install paths), bundled license texts, cross-platform VSIX packaging (`package-vsix.py`), and LSP stdio tests covering space-containing paths.
- Added Windows x64 (`veyxon-1.0.0-rc.1-windows-x64-setup.exe`, `.zip`, `install.ps1`/`uninstall.ps1`), Linux x86_64 (`veyxon-1.0.0-rc.1-linux-x86_64.tar.gz`, `veyxon_1.0.0-rc.1_amd64.deb`, `install.sh`/`uninstall.sh`), checksum/SBOM generation (`*-SHA256SUMS.txt`, `*-sbom-cargo.json`), and `.github/workflows/release-rc.yml`.
- Added [INSTALL.md](./INSTALL.md), [RELEASE_NOTES.md](./RELEASE_NOTES.md), and synchronized V1.0 documentation across `README.md`, `USER_GUIDE.md`, `LANGUAGE_SPECIFICATION.md`, `ARCHITECTURE.md`, `DEVELOPMENT_ROADMAP.md`, and `OPEN_SOURCE_READINESS.md`.

### Milestone 9.6.1 — Manifest-Level Network Permission Sandbox (`30b11ea`, PR #13)
- Enforced `[permissions.network]` manifest rules (`veyxon.toml`), standalone default-deny (`--allow-net[=HOSTS]` / `VEYXON_NET_ALLOW`), `allow_private = false`, `allow_redirects = false` with hop-by-hop redirect validation, `allow_wildcards = false`, root-manifest dependency inheritance, most-restrictive `VEYXON_NET_*` intersection, and compiled-in Native startup policy embedding across Interpreter, VM, Windows, Linux, and Android ARM64.

### Milestone 9.5 — Documentation & Specification Freeze (`831c62e`, PR #12)
- Recorded founder-approved `D-023` (V1.0 scope & compatibility policy), `D-024` (Option B: mandatory V1.0 network sandbox), and `D-025` (network policy defaults).

### Milestone 9.3–9.4 — Compiler Correctness & Cross-Platform CI (`08f3ea6`, `0f76de4`, `bafc530`)
- Hardened compiler frontend/backend parity, added pinned Windows Native CI, pinned Rust `1.100.1` + SHA-pinned GitHub Actions across all workflows, and completed physical Android ARM64 device validation via ADB.

### Milestone 9.2 — Runtime, FFI, Memory and Network Hardening (`56fa8ed`)

- Hardened HTTP requests with per-hop DNS resolution validation and address pinning, including redirect re-validation while preserving hostname-based TLS verification.
- Tightened network policy parsing, host/port matching, deny precedence, and restricted-address classification.
- Added checked arithmetic and fallible allocation handling for additional native and WASI runtime buffers where practical.
- Added panic containment and required-handle null checks at native/WASI FFI boundaries.
- Documented remaining allocation, handle-lifetime, and process-wide network-policy limitations.

See [RELEASE_NOTES.md](./RELEASE_NOTES.md) and [LANGUAGE_SPECIFICATION.md](./LANGUAGE_SPECIFICATION.md) for the supported target matrix and V1.0 compatibility policy.
