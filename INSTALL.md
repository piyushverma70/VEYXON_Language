# Installing VEYXON (v1.2.3 Stable)

**Version:** `1.2.3` Stable (Created by Piyush Verma)<br>
**Platforms Supported:** Windows x64, Linux x86_64 (`.deb` for Debian / Ubuntu / Kali Linux + portable `.tar.gz`), Android ARM64 (`android-arm64` ELF cross-compilation; mobile APK/JNI layer deferred), Browser WebAssembly (`wasm32-web`), and WASI 0.2 (`wasm32-wasip2`)<br>
**Excluded Platforms:** macOS and iOS (`CONFIRMED` excluded)

> **Trust Notice:** VEYXON **v1.2.3 Easy Setup**. Release packages are **not digitally code-signed** (no Authenticode or GPG signatures; see [UNSIGNED_BINARY_POLICY.md](./UNSIGNED_BINARY_POLICY.md)). Always download `veyxon-1.2.3-SHA256SUMS.txt` directly from the official release page (which also provides the common `veyxon-1.2.3-sbom-cargo.json` SBOM) and verify SHA-256 hashes before executing binaries. A matching SHA-256 checksum confirms file integrity against the manifest, **not** publisher identity.

---

## 1. Windows x64 Installation

Both Windows installers share a single canonical Windows Installer (`UpgradeCode`) database containing `veyxon.exe`, `vyron.exe`, `libveyxon_rt_native.a`, the combined `veyxon-extension-1.2.3.vsix`, examples, beginner documentation, `LICENSE-MIT`, `LICENSE-APACHE`, `THIRD_PARTY_NOTICES.md`, `third-party-notices/`, and clean uninstall support. Because both `.exe` and `.msi` share the same Windows Installer product registration, upgrades, transitions (`EXE <-> MSI`), and repairs never create duplicate installs.

### Option A: Recommended One-Click `.exe` Installer (`veyxon-1.2.3-windows-x64-setup.exe`)

Recommended for everyday Windows users: bundles the MSI offline (no internet download required) and offers interactive optional editor integration after installation.

> **Installer window (fixed in v1.2.3):** the installer window fits a 1024×768 screen, opens visible and centered using DirectX 12 rendering, and if the window cannot open it shows the error on screen and continues with a visible passive install instead of doing nothing.

1. Download `veyxon-1.2.3-windows-x64-setup.exe` and `veyxon-1.2.3-SHA256SUMS.txt`.
2. Verify the SHA-256 hash in PowerShell:

```powershell
Get-FileHash -Algorithm SHA256 .\veyxon-1.2.3-windows-x64-setup.exe
```

3. Run `veyxon-1.2.3-windows-x64-setup.exe`.
   - Choose per-user install (`%LOCALAPPDATA%\Programs\VEYXON`, default — no admin required) or all-users (`Program Files\VEYXON`, `--per-machine`).
   - Optionally select detected **Visual Studio Code** (`code.cmd`) and/or **Antigravity IDE** (`antigravity-ide.cmd`) installations to install `veyxon-extension-1.2.3.vsix` without touching your existing `settings.json` or `workbench.iconTheme`. If no editor is installed or you skip, the VSIX remains saved under `<install-dir>\editors\veyxon-extension-1.2.3.vsix`.
4. Open a **new** PowerShell window and verify:

```powershell
veyxon --version
```

**Silent / CLI flags (`setup.exe`):**

```powershell
.\veyxon-1.2.3-windows-x64-setup.exe /quiet
.\veyxon-1.2.3-windows-x64-setup.exe /uninstall /quiet
.\veyxon-1.2.3-windows-x64-setup.exe /repair /quiet
```

### Option B: Standalone Windows Installer (`.msi` — `veyxon-1.2.3-windows-x64.msi`)

1. Download and verify `veyxon-1.2.3-windows-x64.msi`.
2. Install per-user silently or interactively:

```powershell
msiexec /i .\veyxon-1.2.3-windows-x64.msi
msiexec /i .\veyxon-1.2.3-windows-x64.msi /qn
```

3. Explicit per-machine installation (elevated Administrator PowerShell):

```powershell
msiexec /i .\veyxon-1.2.3-windows-x64.msi ALLUSERS=1 MSIINSTALLPERUSER="" /qn
```

4. Uninstall from **Settings → Apps → Installed apps → VEYXON**, via `setup.exe /uninstall`, or via:

```powershell
msiexec /x .\veyxon-1.2.3-windows-x64.msi /qn
```

---

## 2. Linux x86_64 Installation (Debian / Ubuntu / Kali Linux)

No Rust, Cargo, LLVM, Python, or Node.js installation is required to install or run `veyxon`, `veyxon vm`, `veyxon check`, `veyxon test`, `veyxon pkg`, or `veyxon lsp`.

### Option A: Recommended Debian Package (`.deb` — Kali Linux, Debian, Ubuntu)

1. Download `veyxon_1.2.3_amd64.deb` and `veyxon-1.2.3-SHA256SUMS.txt`.
2. Verify checksum integrity:

```bash
sha256sum -c veyxon-1.2.3-SHA256SUMS.txt --ignore-missing
```

3. Install cleanly with `apt` (or `dpkg`):

```bash
sudo apt install ./veyxon_1.2.3_amd64.deb
veyxon --version
```

Installed layout:
- `/usr/lib/veyxon/veyxon`, `/usr/lib/veyxon/vyron`, and `/usr/lib/veyxon/libveyxon_rt_native.a`
- `/usr/bin/veyxon` and `/usr/bin/vyron`
- `/usr/share/veyxon/examples/` and `/usr/share/veyxon/editors/veyxon-extension-1.2.3.vsix`
- `/usr/share/doc/veyxon/` (documentation, MIT/Apache licenses, `THIRD_PARTY_NOTICES.md`, `ASSET_PROVENANCE.md`, and `third-party-notices/`)

Uninstall cleanly without removing user `.ve` projects:

```bash
sudo apt remove veyxon
```

### Option B: Portable Linux Archive (`.tar.gz`)

```bash
sha256sum -c veyxon-1.2.3-SHA256SUMS.txt --ignore-missing
tar -xzf veyxon-1.2.3-linux-x86_64.tar.gz
cd veyxon-1.2.3-linux-x86_64
./install.sh
# Optional custom path: ./install.sh --prefix "$HOME/.local/veyxon" --no-modify-path
```

Uninstall with `$HOME/.local/veyxon/uninstall.sh` (or pass a custom install directory as a positional argument: `./uninstall.sh "$HOME/.local/veyxon"`). Removes only the `# >>> VEYXON PATH >>>` block while preserving unrelated shell configuration.

---

## 3. Unified IDE Extension (`veyxon-extension-1.2.3.vsix`)

One combined extension provides `.ve` language registration, syntax highlighting, snippets, `veyxon lsp` features (diagnostics, autocomplete, hover, Go to Definition, document symbols), built-in `.ve` SVG language icon, and optional **VEYXON Icons** theme:

```bash
# VS Code
code --install-extension veyxon-extension-1.2.3.vsix

# Antigravity IDE (Windows default shim example)
"%LOCALAPPDATA%\Programs\Antigravity IDE\_\bin\antigravity-ide.cmd" --install-extension veyxon-extension-1.2.3.vsix
```

- Your global File Icon Theme is **never** overwritten automatically. To enable the bundled explorer icon theme explicitly, open **Preferences: File Icon Theme** and pick **VEYXON Icons**.
- If `veyxon` is not on your shell `PATH`, set `veyxon.serverPath` in Editor Settings.

---

## 4. Basic Verification & Optional Compiler Prerequisites

Run immediately after installation—**no** Rust, Cargo, LLVM, MinGW, GCC, Python, or Node.js installation is required for ordinary `veyxon` CLI, interpreter, VM, checker, test runner, package manager, or LSP usage:

```bash
veyxon --version
veyxon check hello.ve
veyxon hello.ve
veyxon vm hello.ve
```

From v1.2.3, `veyxon new myapp` creates a starter project folder (`myapp/main.ve`, `myapp/README.md`, `myapp/veyxon.toml`) and refuses to overwrite an existing non-empty folder.

### Optional Prerequisites for `veyxon build` (Native, WebAssembly, WASI, Android)

Release packages bundle the LLVM tools (and, on Windows, the MinGW-w64 linker subset) under `<install>/tools/` when they are available at packaging time; `veyxon doctor` and native builds look there first, so no separate install or PATH editing is usually needed. On Linux the C linker (`gcc`) still comes from the system. The tools below are only needed for compiling executables or WASM targets when the bundle is absent (for example, building from source):
- **Windows native:** LLVM (`llvm-as`, `opt`, `llc` — CI-verified with LLVM `23.1.7`) + MinGW-w64 GCC (`gcc.exe`)
- **Linux native (Debian/Ubuntu/Kali):** `sudo apt-get install -y llvm clang lld binutils libc6-dev`
- **Browser WebAssembly (`--target wasm32-web`):** LLVM + `wasm-ld` (`lld`) + Node.js (`>= 20`) or browser
- **WASI 0.2 (`--target wasm32-wasip2`):** LLVM + Rust `1.100.1` (`wasm32-wasip2`) + `wasm-component-ld` + `wasm-tools` + `wasmtime`
- **Android ARM64 ELF (`--target android-arm64`):** LLVM + Android NDK r30 LTS (`ANDROID_NDK_HOME`)

> **Windows non-ASCII build path note:** External MinGW-w64 `ld.exe` uses the Windows ANSI codepage rather than UTF-8. For `veyxon build`, place native projects in ASCII/codepage-compatible paths (for example `D:\Projects`). `veyxon`, `veyxon vm`, `veyxon check`, `veyxon test`, `veyxon pkg`, and `veyxon lsp` support Unicode paths.
