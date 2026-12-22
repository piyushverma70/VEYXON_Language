# VEYXON Release Notes — v1.0.0 Stable

**Release Type:** v1.0.0 Stable (published 21 December 2026)<br>
**Maintainer / Author:** Piyush Verma ([@piyushverma70](https://github.com/piyushverma70))  
**License (VEYXON-authored project materials):** Dual-licensed under `MIT OR Apache-2.0` (third-party dependencies remain under their respective licenses; see [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md))

> **Release Notice:** This document describes the published v1.0.0 Stable release (21 December 2026). Windows binaries are currently unsigned; SHA-256 checksums verify file integrity against the manifest. Code-signing is planned for a future release.

---

## 1. Unified Distribution Highlights (v1.0.0 Stable)

- **Single Combined Editor Extension (`veyxon-extension-1.0.0.vsix`):** Merges `veyxon-language-support` and `veyxon-icon-theme` into one `.vsix` contributing `.vy` syntax/LSP support, `.vy` SVG file icon, and the optional **VEYXON Icons** theme (without overwriting existing global icon themes or user settings).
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

- Clean `.vy` syntax (`end` blocks, `show {expr}`, immutable-by-default with `var`, `function`/`return`, `while`/`for..in`/`repeat`), static type checker (`veyxon-sema`), Interpreter, Typed IR, Register VM, LLVM Native (`x86_64` Windows/Linux & `android-arm64` ELF), Browser WASM (`wasm32-web`), WASI 0.2 (`wasm32-wasip2`), CPU `tensor`, package manager (`veyxon pkg`), and manifest-level network sandbox (`[permissions.network]` / `--allow-net`).
- Temporary deprecated compatibility preserved for `vyron` CLI shim, `vyron.toml`/`vyron.lock`, `VYRON_*`, and `VyronWasm`. macOS and iOS remain explicitly excluded (`CONFIRMED`).

---

## 4. Known Limitations

- Release binaries are currently unsigned ([UNSIGNED_BINARY_POLICY.md](./UNSIGNED_BINARY_POLICY.md)); verify `veyxon-1.0.0-SHA256SUMS.txt` from the official release page (checksums verify integrity, not publisher signatures).
- `veyxon-1.0.0-sbom-cargo.json` covers Rust workspace and `Cargo.lock` dependencies only, not external user-installed compilers (LLVM, MinGW/GCC, NDK, Wasmtime) or external IDEs.
- Native compilation (`veyxon build`), WASM, WASI, and Android ARM64 ELF cross-compilation (no mobile APK/JNI layer yet) require the optional external toolchains documented in [INSTALL.md](./INSTALL.md).
- `[permissions.network]` governs VEYXON-managed `net.*` and `http.*` calls only and is not an OS-level kernel sandbox against arbitrary linked C libraries or direct OS syscalls.
- Real-world I/O gaps in V1.0: no `stdin` input, no CLI `args` inside `.vy` programs, host `fs.*`/`env.*` are WASI 0.2 (`wasm32-wasip2`) only, no `json` stdlib, and no `async`/`await` or `Result<T, E>` yet.
