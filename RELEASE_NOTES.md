# VEYXON Release Notes — v1.4.0

**Release Type:** v1.4.0<br>
**Release Date:** 2 January 2027<br>
**License:** VEYXON Custom Licence (source-available), effective v1.2.4.
Versions up to and including v1.2.3 remain under MIT OR Apache-2.0
(irrevocable); see [LICENSING_HISTORY.md](./LICENSING_HISTORY.md).

## v1.4.0 Highlights

Beginner seekhe, AI likhe, compiler pehle check kare.

- **AI docs:** `llms.txt` (repo root) + `docs/AI_GUIDE.md` — the whole
  language in one file for AI tools: rules, syntax, stdlib, website,
  commands, honest limits. Only verified features.
- **Machine-readable errors:** `veyxon check --json file.ve` returns
  structured diagnostics (code, severity, message, line, column, hint)
  with exit 0/1, so an AI can fix a mistake in one pass.
- **Security labels:** the compiler infers each function's `needs`
  (file/network/env) and `fails` labels itself, including through
  calls. A false `# needs:`/`# fails:` comment label is an error
  (SEC001/SEC002), and code needing network without a `veyxon.toml`
  grant fails check (SEC003). Honest limit: the permission gate covers
  network; file/env show in labels only (no manifest field yet).
- **Compact format:** `veyxon fmt --compact` writes the same code in a
  smaller canonical form; measured 13-15% fewer bytes on the examples,
  meaning unchanged, comments preserved. Plain `veyxon fmt` restores
  the readable form.
- **Desktop UI:** `use ui` — `ui.window/label/button/input/get/set/
  next/close`, beginner event-loop API, egui rendering (no browser
  engine), Windows/Linux desktop; other platforms get a clear error.
  Example `examples/ui/counter.ve`. Honest size/RAM numbers: whole
  `veyxon` binary 24.4 MB (Windows release 34.4 MB); a non-GUI program
  used 5.6 MB RAM; the counter window used 102.7 MB RAM measured on a
  real Windows PC — above our 50-60 MB target, not hidden. Reducing UI
  RAM is next work; no tiny-RAM claim is made yet.
- **AI models:** `use ai` — `ai.ask(model, prompt)` and
  `ai.ask_at(url, model, prompt)` for any OpenAI-compatible provider.
  The key is the user's own, read only from env `VEYXON_AI_KEY`, never
  from code; network permission and `needs [network]` label apply.
  Example `examples/ai/ask.ve`. Honest limits: one prompt at a time,
  no streaming/history, interpreter/VM only.

---

# VEYXON Release Notes — v1.3.0

**Release Type:** v1.3.0<br>
**Release Date:** 30 December 2026<br>
**License:** VEYXON Custom Licence (source-available), effective v1.2.4.
Versions up to and including v1.2.3 remain under MIT OR Apache-2.0
(irrevocable); see [LICENSING_HISTORY.md](./LICENSING_HISTORY.md).

## v1.3.0 Highlights

- **Formatter:** `veyxon fmt <file.ve>...` formats source to the standard
  4-space style, preserving comments; `veyxon fmt --check` verifies
  formatting (exit 1 if unformatted) for CI.
- **Website framework:** `use web` — `web.listen(port)`, `web.next()`
  request loop, `web.html` / `web.json` / `web.text` / `web.file`
  (sandbox-guarded static files) / `web.not_found`. Example in
  `examples/web/website.ve`. Honest limits: one request at a time,
  localhost only, no HTTPS yet, runs via `veyxon run`/`vm` (native
  `veyxon build` does not support `web` yet and says so clearly).
- **Package registry:** `veyxon pkg publish` and install from the public
  registry index at
  [piyushverma70/veyxon-registry](https://github.com/piyushverma70/veyxon-registry)
  (official packages there; community packages stay in their authors'
  own git repositories, listed in the index). Downloads are SHA-256
  verified before install. Honest limits: no hosted server or accounts
  yet, index entries are unsigned.

---

# VEYXON Release Notes — v1.2.5

**Release Type:** v1.2.5<br>
**Release Date:** 29 December 2026<br>
**License:** VEYXON Custom Licence (source-available), effective v1.2.4.
Versions up to and including v1.2.3 remain under MIT OR Apache-2.0
(irrevocable); see [LICENSING_HISTORY.md](./LICENSING_HISTORY.md).

## v1.2.5 Highlights

- **Linux native build fix:** Linux packages now bundle `libLLVM` with the
  bundled LLVM tools, so `veyxon build --release` works out of the box
  without a system LLVM install (found by the Kali Linux audit).
- **`veyxon doctor` honesty:** tools that fail to run are no longer
  reported as ready.
- Tarball `install.sh` now installs the bundled `tools/` directory.
- **Linux ARM64 packages:** `veyxon_1.2.5_arm64.deb` and
  `veyxon-1.2.5-linux-aarch64.tar.gz` are now part of the release
  (verified in CI on a native ARM runner: install, doctor, native build).

---

# VEYXON Release Notes — v1.2.4

**Release Type:** v1.2.4<br>
**Release Date:** 28 December 2026<br>
**License:** VEYXON Custom Licence (source-available), effective v1.2.4.
Versions up to and including v1.2.3 remain under MIT OR Apache-2.0
(irrevocable); see [LICENSING_HISTORY.md](./LICENSING_HISTORY.md).
Third-party dependencies remain under their respective licenses; see
[THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md).

## v1.2.4 Highlights

- **Licence change:** VEYXON moves from dual MIT OR Apache-2.0 to the
  [VEYXON Custom Licence](./LICENSE). Everyone except Anthropic may use
  VEYXON free of charge, including commercially, and programs created with
  VEYXON belong to their creators. No rebranding; credit
  "VEYXON — Created by Piyush Verma" is required when VEYXON itself is
  distributed. Commercial hosted VEYXON services and commercial AI training
  on VEYXON code/docs require written permission
  (piyushverma5534@gmail.com).
- **Contributor agreement:** [CLA.md](./CLA.md) added; contributors keep
  their copyright and grant the project the rights it needs.
- No language or runtime changes in this release; it is the licence-change
  release on top of v1.2.3.

---

# VEYXON Release Notes — v1.2.3

**Release Type:** v1.2.3<br>
**Maintainer / Author:** Piyush Verma ([@piyushverma70](https://github.com/piyushverma70))  
**License (VEYXON-authored project materials):** Dual-licensed under `MIT OR Apache-2.0` (third-party dependencies remain under their respective licenses; see [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md))

> **Release Notice:** Windows binaries are currently unsigned; SHA-256 checksums verify file integrity against the manifest. Code-signing is planned for a future release. The installer collects no personal data, sends no telemetry, and makes no network calls.

---

## v1.2.3 Highlights

- **Installer Window Fix:** The Windows installer uses the configured Glow/OpenGL renderer, not wgpu/DirectX 12. Its 820×540 viewport is non-resizable; if GUI initialization fails, setup displays the error and continues with a visible passive install.

- **Asset provenance:** The v1.2.3 tag points to commit `2dbe2ab` and has not
  been moved. The current release assets were rebuilt and republished on
  2026-12-28 from main commit `922efa7` (PR #42) via Release Candidate
  Verification workflow run 52304696050, to ship same-version Windows
  installer and lexer fixes without a version bump. Rule for future same-version
  republishes: the release notes must state the exact source commit the
  assets were built from, and the tag must never be silently rewritten.

- **Assets:** `veyxon-1.2.3-windows-x64-setup.exe`, `veyxon-1.2.3-windows-x64.msi`, `veyxon_1.2.3_amd64.deb`, `veyxon-1.2.3-linux-x86_64.tar.gz`, `veyxon-extension-1.2.3.vsix`, and `veyxon-1.2.3-SHA256SUMS.txt`.

---

## v1.2.2 Highlights

- **Installer Window Fix:** The Windows installer window no longer hangs or opens off-screen on smaller displays: it fits a 1024x768 screen, opens visible and centered, uses software rendering so old graphics drivers cannot block it, and falls back to a visible passive install if the window cannot open.
- **"Did you mean ...?" Suggestions:** Mistyped variable, function, standard-library module/function, and CLI command names now get a helpful suggestion in plain English.
- **New Project Command:** `veyxon new myapp` creates a ready project folder with `main.ve`, `README.md`, and `veyxon.toml`. It refuses to overwrite an existing non-empty folder.
- **New Standard Library Functions:** `string.trim`, `string.reverse`, `string.starts_with`, `string.ends_with`, `string.replace`, `list.reverse`, and `list.contains` — also available in the online playground.
- **Assets:** `veyxon-1.2.2-windows-x64-setup.exe`, `veyxon-1.2.2-windows-x64.msi`, `veyxon_1.2.2_amd64.deb`, `veyxon-1.2.2-linux-x86_64.tar.gz`, `veyxon-extension-1.2.2.vsix`, and `veyxon-1.2.2-SHA256SUMS.txt`.

---

## v1.2.1 Highlights

- **New File Extension `.ve`:** Source files are now `name.ve` instead of `name.vy`, everywhere — compiler, editor, examples, docs, playground.
- **Structs + Methods:** `struct Point` with typed fields, constructor `Point(3, 4)`, field access/assignment, and methods taking `self`. No inheritance; composition instead.
- **Error Handling:** Result-style `return error "message"`, `if result is error`, `result.message`, `result.value`. No exceptions.
- **Namespaced Imports:** `import math`, `import helpers` with `helpers.add(...)` calls. Legacy `use` forms keep working.
- **Online Playground:** Write and run VEYXON in the browser, no login or install: https://veyxon.vybronx.online/
- **Smaller Windows Setup:** Only the tools and DLLs the native build actually needs are bundled, instead of whole tool folders.
- **Quieter Installer:** No Windows Installer popup during setup; circular loader with percentage, green tick per completed step, and the real VEYXON logo throughout.
- **Assets:** `veyxon-1.2.1-windows-x64-setup.exe`, `veyxon-1.2.1-windows-x64.msi`, `veyxon_1.2.1_amd64.deb`, `veyxon-1.2.1-linux-x86_64.tar.gz`, `veyxon-extension-1.2.1.vsix`, and `veyxon-1.2.1-SHA256SUMS.txt`.

---

## Previous Release — v1.2.1 (historical)

## v1.1.1 Highlights

- **Extension Logo Fix:** The combined editor extension (`veyxon-extension-1.1.1.vsix`) now packages the real square VEYXON PNG icon, so editors show the VEYXON logo instead of the default icon.
- **Bundled Tools:** `veyxon doctor`, native builds, and WASM builds look for compiler tools inside the install folder (`<install>/tools/`) before the environment and PATH; packaging can bundle tools with the installer.
- **Multi-line Comments:** `#= ... =#` block comments (nesting allowed) alongside `#` line comments.
- **Actions Updates:** CI actions updated (checkout, upload-artifact, download-artifact).
- **Assets:** `veyxon-1.1.1-windows-x64-setup.exe`, `veyxon-1.1.1-windows-x64.msi`, `veyxon_1.1.1_amd64.deb`, `veyxon-1.1.1-linux-x86_64.tar.gz`, `veyxon-extension-1.1.1.vsix`, and `SHA256SUMS`.

---

## Previous Release — v1.1.0 Easy Setup (historical)

## v1.1.0 Easy Setup Highlights

- **Graphical Windows Installer:** Five-step installer (Welcome, Options, Editors, Installing, Finish) with the square VEYXON logo, editor detection with tick-box selection for Visual Studio Code and Antigravity IDE, install-location picker, and existing-install detection (Upgrade/Repair/Uninstall). Linux installation remains command-based.
- **Extension Logo:** The combined editor extension (`veyxon-extension-1.1.0.vsix`) now carries the square VEYXON icon.
- **`veyxon doctor`:** Checks CLI version, PATH registration, compiler tools, and target prerequisites.
- **`veyxon setup`:** Guided optional toolchain setup with explicit consent before downloads and no silent PATH changes.
- **`veyxon preview`:** One command builds browser WebAssembly, starts a local server, and opens the browser.
- **Language Improvements:** Ranges `1..10` / `1..=10`, nested lists, return-type annotations, `i64` and scalar `f32`, int-to-float promotion, checked overflow errors, raised VM instruction limit, and faster native string concatenation — identical across interpreter, VM, and native.
- **Assets:** `veyxon-1.1.0-windows-x64-setup.exe`, `veyxon-1.1.0-windows-x64.msi`, `veyxon_1.1.0_amd64.deb`, `veyxon-1.1.0-linux-x86_64.tar.gz`, `veyxon-extension-1.1.0.vsix`, and `SHA256SUMS`.

---

## Previous Release — v1.0.0 Stable (historical)

**Release Type:** v1.0.0 Stable (published 21 December 2026)<br>
**Maintainer / Author:** Piyush Verma ([@piyushverma70](https://github.com/piyushverma70))  
**License (VEYXON-authored project materials):** Dual-licensed under `MIT OR Apache-2.0` (third-party dependencies remain under their respective licenses; see [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md))

> **Release Notice:** This document describes the published v1.0.0 Stable release (21 December 2026). Windows binaries are currently unsigned; SHA-256 checksums verify file integrity against the manifest. Code-signing is planned for a future release.

---

## 1. Unified Distribution Highlights (v1.0.0 Stable)

- **Single Combined Editor Extension (`veyxon-extension-1.0.0.vsix`):** Merges `veyxon-language-support` and `veyxon-icon-theme` into one `.vsix` contributing `.ve` syntax/LSP support, `.ve` SVG file icon, and the optional **VEYXON Icons** theme (without overwriting existing global icon themes or user settings).
- **Canonical Windows MSI + Self-Contained EXE Bootstrapper:**
  - `veyxon-1.0.0-windows-x64.msi` compiled with WiX Toolset `3.14.1` (`UpgradeCode` unified across per-user default and explicit `ALLUSERS=1` per-machine scopes, clean repair, upgrade, and PATH cleanup).
  - `veyxon-1.0.0-windows-x64-setup.exe` self-contained Rust bootstrapper embedding the canonical MSI offline and offering interactive VS Code (`code.cmd`) and Antigravity IDE (`antigravity-ide.cmd`) integration without blocking silent `/quiet` installs.
- **Linux Packages:** `veyxon_1.0.0_amd64.deb` (Debian, Ubuntu, Kali) and `veyxon-1.0.0-linux-x86_64.tar.gz` verified without requiring Rust, Cargo, LLVM, Python, or Node.js for everyday `veyxon`, `veyxon check`, and `veyxon vm` execution.
- **Simplified 7-Asset Release Bundle:** Consolidated `veyxon-1.0.0-SHA256SUMS.txt` + common `veyxon-1.0.0-sbom-cargo.json` with zero per-asset `.sha256` sidecars or separate docs tarballs.

---

## 2. Primary Release Assets (v1.0.0 Stable)

| Asset | Purpose |
| --- | --- |
| `veyxon-1.0.0-windows-x64-setup.exe` | **Recommended Windows installer** (embeds MSI offline + optional interactive VS Code / Antigravity setup) |
| `veyxon-1.0.0-windows-x64.msi` | Canonical Windows Installer package (`msiexec /i`, `/qn`, `ALLUSERS=1`) |
| `veyxon_1.0.0_amd64.deb` | **Recommended Linux package** (Debian, Ubuntu, Kali Linux) |
| `veyxon-1.0.0-linux-x86_64.tar.gz` | Portable Linux archive with user-local `install.sh` / `uninstall.sh` |
| `veyxon-extension-1.0.0.vsix` | Single combined VS Code & Antigravity extension (also bundled inside all installers) |
| `veyxon-1.0.0-SHA256SUMS.txt` | Consolidated SHA-256 verification manifest |
| `veyxon-1.0.0-sbom-cargo.json` | Common Cargo dependency SBOM (`Cargo.lock`, workspace + external crates) |

---

## 3. Core Language, Compiler & Sandbox Capabilities (Since `1.0.0-rc.1`)

- Clean `.ve` syntax (`end` blocks, `show {expr}`, immutable-by-default with `var`, `function`/`return`, `while`/`for..in`/`repeat`), static type checker (`veyxon-sema`), Interpreter, Typed IR, Register VM, LLVM Native (`x86_64` Windows/Linux & `android-arm64` ELF), Browser WASM (`wasm32-web`), WASI 0.2 (`wasm32-wasip2`), CPU `tensor`, package manager (`veyxon pkg`), and manifest-level network sandbox (`[permissions.network]` / `--allow-net`).
- Temporary deprecated compatibility preserved for `vyron` CLI shim, `vyron.toml`/`vyron.lock`, `VYRON_*`, and `VyronWasm`. macOS and iOS remain explicitly excluded (`CONFIRMED`).

---

## 4. Known Limitations

- Release binaries are currently unsigned ([UNSIGNED_BINARY_POLICY.md](./UNSIGNED_BINARY_POLICY.md)); verify `veyxon-1.0.0-SHA256SUMS.txt` from the official release page (checksums verify integrity, not publisher signatures).
- `veyxon-1.0.0-sbom-cargo.json` covers Rust workspace and `Cargo.lock` dependencies only, not external user-installed compilers (LLVM, MinGW/GCC, NDK, Wasmtime) or external IDEs.
- Native compilation (`veyxon build`), WASM, WASI, and Android ARM64 ELF cross-compilation (no mobile APK/JNI layer yet) require the optional external toolchains documented in [INSTALL.md](./INSTALL.md).
- `[permissions.network]` governs VEYXON-managed `net.*` and `http.*` calls only and is not an OS-level kernel sandbox against arbitrary linked C libraries or direct OS syscalls.
- Real-world I/O gaps in V1.0: no `stdin` input, no CLI `args` inside `.ve` programs, host `fs.*`/`env.*` are WASI 0.2 (`wasm32-wasip2`) only, no `json` stdlib, and no `async`/`await` or `Result<T, E>` yet.
