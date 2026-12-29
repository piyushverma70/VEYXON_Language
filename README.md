<div align="center">

<img src="assets/brand/veyxon-logo.svg" alt="VEYXON — Created by Piyush Verma" width="460">

### **One language. Multiple execution targets.**

Created by **Piyush Verma** · Version **`1.2.5` Stable**

[![Stable 1.2.5](https://img.shields.io/badge/STABLE-1.2.5-green?style=for-the-badge)](https://github.com/piyushverma70/VEYXON_Language/releases/tag/v1.2.5)
[![License: VEYXON Custom Licence](https://img.shields.io/badge/License-VEYXON%20Custom-blue?style=for-the-badge)](./LICENSE)

[GitHub Repository](https://github.com/piyushverma70/VEYXON_Language) ·
[Installation Guide](./INSTALL.md) ·
[Documentation](./LANGUAGE_SPECIFICATION.md) ·
[Release Notes](./RELEASE_NOTES.md)

</div>

---

**VEYXON** (*vey-xon*) is a general-purpose programming language implemented in Rust that pairs readable, English-like `.ve` syntax with static type checking, multi-backend execution (Interpreter, Bytecode VM, LLVM Native, Browser WebAssembly, and WASI 0.2), CPU tensors, and manifest-level network sandboxing.

> **Stable Release:** VEYXON **v1.2.5 Easy Setup**: [github.com/piyushverma70/VEYXON_Language/releases/tag/v1.2.5](https://github.com/piyushverma70/VEYXON_Language/releases/tag/v1.2.5). Windows binaries are currently unsigned (see [UNSIGNED_BINARY_POLICY.md](./UNSIGNED_BINARY_POLICY.md)); SHA-256 checksums verify file integrity against the manifest. Code-signing is planned for a future release.

> **Windows 11 verified** — installer GUI, repair, per-machine MSI, unicode profile paths, and PATH persistence after reboot tested on physical hardware and VM. 284 workspace tests passing, CI green.

> **Linux verified** — v1.2.5 (x86_64, glibc 2.35+) tested on Kali Rolling 2026.3 (physical dual-boot: clean DEB install, `veyxon doctor`, native `veyxon build --release`, fresh-shell PATH, uninstall with zero leftovers) and in clean CI containers on Ubuntu 24.04, Debian 12, Fedora 41, and Arch Linux (install, doctor, native build). Linux ARM64 is verified in CI on a native ARM runner (`ubuntu-22.04-arm`: DEB and tarball install, `veyxon doctor`, native build, uninstall).

> **Identity & Compatibility:** VEYXON is the official name of the language formerly developed as **VYRON**. The `.ve` source file extension is unchanged (`CONFIRMED`), Legacy names from the former name were removed in v1.1.0; only VEYXON names are supported.

---

## Key Features

- **Readable `.ve` Syntax:** Newline-terminated statements, `#` comments, `end`-delimited blocks, `show` output with `{expr}` interpolation, immutable-by-default bindings with `var` mutability, and explicit `return`.
- **Static Typing with Inference (`veyxon-sema`):** Lexical scope checking, strict explicit type validation (`i32`, `f64`, `Bool`, `String`, `Unit`, `List<T>`, `Map<K, V>`, `Tensor<i32/f32/f64>`), and bounded fixpoint function parameter/return type inference.
- **Multi-Backend Execution:** Tree-walk Interpreter, Typed CFG IR, Register Bytecode VM, LLVM Native (`x86_64` Windows/Linux & Android ARM64 ELF), Browser WebAssembly (`wasm32-web`), and WASI 0.2 Component Model (`wasm32-wasip2`).
- **Modular Standard Library & CPU Tensors:** `math`, `string`, `time`, `list`, `map`, `io` (keyboard input), `convert`, `json`, sandboxed `fs` & allowlisted `env`, sandboxed `net` / `http` / `crypto`, and dependency-free CPU `tensor` (`18` operations with live-byte budgets).
- **Manifest Network Sandbox (`D-024` / `D-025`):** Standalone `.ve` scripts default to deny-all; projects declare `[permissions.network]` in `veyxon.toml` with private-IP blocking and hop-by-hop redirect validation.
- **Developer Tooling:** Built-in test runner (`veyxon test`), package manager (`veyxon pkg`), and Language Server Protocol (`veyxon lsp`) with one combined VS Code / Antigravity extension (`veyxon-extension-1.2.5.vsix`).
- **New in v1.2.2, installer fix in v1.2.3:** `veyxon new myapp` project scaffolding (`main.ve`, `README.md`, `veyxon.toml`; refuses to overwrite a non-empty folder), "Did you mean ...?" suggestions for mistyped variables, functions, standard-library modules/functions, and CLI commands, new `string.trim` / `reverse` / `starts_with` / `ends_with` / `replace` and `list.reverse` / `contains` helpers (also in the online playground), and a Windows installer fix using the configured Glow/OpenGL renderer with a fixed 820×540 non-resizable viewport and a visible passive-install fallback if GUI initialization fails. See [CHANGELOG.md](./CHANGELOG.md).

---

## Why VEYXON Exists

Developers often have to choose between approachable scripting languages and statically typed compiled systems toolchains. VEYXON explores a middle ground: keeping everyday `.ve` code concise and beginner-friendly while lowering through a single typed IR pipeline to a fast bytecode VM, LLVM-compiled native executables, and capability-scoped WebAssembly/WASI modules—without exposing unnecessary boilerplate by default.

---

## `.ve` Syntax Demonstration

```veyxon
# Immutable by default; use 'var' for mutable bindings
name = "World"
var count: i32 = 1

show "Hello, {name}"

function add(a: i32, b: i32)
    return a + b
end

while count <= 3
    show "Sum step {count}: {add(count, 10)}"
    count = count + 1
end
```

---

## Installation, Downloads & Quick Start

Download the stable release from [GitHub Releases](https://github.com/piyushverma70/VEYXON_Language/releases/tag/v1.2.5) (packages listed below; see [INSTALL.md](./INSTALL.md) for full details and troubleshooting):

| Platform / Package | Release Asset | Notes |
| --- | --- | --- |
| Windows x64 EXE *(Recommended)* | `veyxon-1.2.5-windows-x64-setup.exe` | Beginner-friendly one-click installer; embeds MSI offline and offers optional VS Code / Antigravity integration |
| Windows x64 MSI | `veyxon-1.2.5-windows-x64.msi` | Standalone Windows Installer package for `msiexec /i` and IT deployment (shares one `UpgradeCode` with EXE) |
| Linux x86_64 DEB *(Recommended)* | `veyxon_1.2.5_amd64.deb` | Debian, Ubuntu, and Kali Linux package (`sudo apt install ./veyxon_1.2.5_amd64.deb`) |
| Linux x86_64 Portable | `veyxon-1.2.5-linux-x86_64.tar.gz` | Portable archive with user-local `install.sh` / `uninstall.sh` |
| Linux ARM64 DEB | `veyxon_1.2.5_arm64.deb` | Debian/Ubuntu ARM64 package (`sudo apt install ./veyxon_1.2.5_arm64.deb`) |
| Linux ARM64 Portable | `veyxon-1.2.5-linux-aarch64.tar.gz` | Portable ARM64 archive with user-local `install.sh` / `uninstall.sh` |
| Combined Editor Extension | `veyxon-extension-1.2.5.vsix` | One combined VS Code & Antigravity package (LSP + syntax + `.ve` icon + optional **VEYXON Icons** theme; also bundled inside installers) |
| Consolidated Checksums | `veyxon-1.2.5-SHA256SUMS.txt` | Single SHA-256 manifest covering all primary deliverables |

> [!NOTE]
> `1.2.5` candidate binaries are **unsigned** (no Authenticode or GPG digital signatures; see [UNSIGNED_BINARY_POLICY.md](./UNSIGNED_BINARY_POLICY.md)). Always download `veyxon-1.2.5-SHA256SUMS.txt` directly from the official release page and verify checksums before running downloaded files. A matching SHA-256 checksum verifies **file integrity**, not publisher identity.

### Verify Checksums

```bash
# Linux (Debian / Kali / Ubuntu)
sha256sum -c veyxon-1.2.5-SHA256SUMS.txt --ignore-missing
```

```powershell
# Windows PowerShell
Get-FileHash -Algorithm SHA256 .\veyxon-1.2.5-windows-x64-setup.exe
Get-FileHash -Algorithm SHA256 .\veyxon-1.2.5-windows-x64.msi
```

### Install & Run

**Windows (run `veyxon-1.2.5-windows-x64-setup.exe` or `msiexec /i .\veyxon-1.2.5-windows-x64.msi`):**

```powershell
veyxon --version
# veyxon 1.2.5 — Created by Piyush Verma
```

**Linux (`.deb` on Debian/Kali/Ubuntu, or portable `.tar.gz` with `./install.sh`):**

```bash
sudo apt install ./veyxon_1.2.5_amd64.deb
veyxon --version
```

**Check, Execute & Compile Native:**

```bash
veyxon check hello.ve
veyxon hello.ve
veyxon vm hello.ve
veyxon build hello.ve --release
```

> **Prerequisites:** Ordinary VEYXON usage (`veyxon --version`, `veyxon check`, `veyxon file.ve`, `veyxon vm`, `veyxon test`, `veyxon pkg`, and `veyxon lsp`) requires **no** Rust, Cargo, LLVM, MinGW, GCC, Python, or Node.js installation. Native and WebAssembly compilation (`veyxon build`) optionally requires user-installed LLVM (`23.1.7` on Windows CI / `18.1.3` on Ubuntu 24.04 CI) plus GCC/MinGW-w64, Android NDK r30 LTS, or Wasmtime/wasm-tools for the selected target (see [INSTALL.md](./INSTALL.md)).

---

## Supported Platform & Backend Matrix

| Target | Verification Scope | Core / `List` / `Map` | `tensor` | `net` / `http` / `crypto` | `fs` / `env` |
| --- | --- | --- | --- | --- | --- |
| **Windows x86_64** | **Native CI** (`windows-2025`) & local test | Interp / VM / Native | Yes | Yes (sandboxed) | Not on native (`R021`/`LLVM001`) |
| **Linux x86_64** | **Native CI** (`ubuntu-24.04`) & **Kali Linux Rolling** clean-user CI | Interp / VM / Native | Yes | Yes (sandboxed) | Not on native (`R021`/`LLVM001`) |
| **Android ARM64** (`android-arm64`) | **Cross-compilation CI** (`ubuntu-24.04` + NDK r30 LTS, API 21+); *no automated physical-device CI* | Native ELF | Yes | Yes (sandboxed) | Not on native (`LLVM001`) |
| **WebAssembly** (`wasm32-web`) | **CI** (`ubuntu-24.04` + headless Chrome / Node) | Yes | Rejected (`WASM001`) | Rejected (`WASM001`) | Rejected (`WASM001`); OPFS/Picker/Fetch via `VeyxonWasm.create` |
| **WASI 0.2** (`wasm32-wasip2`) | **CI** (`ubuntu-24.04` + Wasmtime `48.0.11`) | Yes | Yes | Rejected (`WASM001`) | Yes (`--dir` / `--env` preopens) |
| **macOS & iOS** | **Excluded (`CONFIRMED`)** | Not targeted | Not targeted | Not targeted | Not targeted |

---

## Compiler & Execution Architecture

```text
  .ve Source ─▶ Lexer & Parser (veyxon-syntax) ─▶ Static Type Checker (veyxon-sema)
                                                          │
                 ┌────────────────────────────────────────┴────────────────────────┐
                 ▼                                                                 ▼
      Tree-Walk Interpreter (veyxon-interp)                            Typed CFG IR (veyxon-ir)
                                                                                   │
         ┌──────────────────────┬───────────────────────┬──────────────────────────┤
         ▼                      ▼                       ▼                          ▼
   Bytecode VM             LLVM Native            Browser WASM                WASI 0.2 Component
   (veyxon-vm)        (veyxon-backend-llvm)     (veyxon-backend-wasm)         (veyxon-rt-wasi)
                       ├─ Windows/Linux x64      └─ wasm32-web + JS ABI        └─ wasm32-wasip2
                       └─ Android ARM64 ELF
```

- **Tree-Walk Interpreter (`veyxon-interp`):** Immediate execution (`veyxon file.ve`, `veyxon run`, `veyxon repl`) sharing `veyxon-runtime` values and built-in `veyxon test`.
- **Typed Intermediate Representation (`veyxon-ir`, `PROPOSED`):** SSA-like typed CFG IR with source-location preservation and lowering validation.
- **Register-Based Bytecode VM (`veyxon-vm`, `PROPOSED`):** Compact register bytecode compiler, disassembler (`veyxon bytecode`), and pooled-frame VM (`veyxon vm`).
- **LLVM Native Backend (`veyxon-backend-llvm` & `veyxon-rt-native`, `PROPOSED`):** Generates native executables with ARC+COW memory runtime, DWARF v4 debug info (`--debug`), and SHA-256 incremental build cache.
- **WebAssembly & WASI 0.2 Backends (`veyxon-backend-wasm`, `veyxon-rt-wasi`, `PROPOSED`):** Emits standalone `wasm32-web` modules with capability-gated `VeyxonWasm.create` host bindings, or `wasm32-wasip2` Component Model artifacts validated under Wasmtime.
- **Android ARM64 Cross-Compilation (`PROPOSED`):** Targets `aarch64-linux-android` (NDK r30 LTS, API 21+) for standalone Bionic ELF executables (`--target android-arm64`).
- **Language Server Protocol (`veyxon-lsp`, `PROPOSED`):** Powered by the real compiler frontend for diagnostics, completion, hover, Go to Definition, and document symbols.
- **Package Manager (`veyxon-pkg`, `PROPOSED`):** Manages `veyxon.toml`, `veyxon.lock`, SemVer resolution, SHA-256 integrity, Ed25519 signature verification, and hardened archive extraction.
- **Manifest Network Sandbox (`veyxon-net-crypto`, `CONFIRMED` `D-024`/`D-025`):** Enforces host allowlists, private-IP blocking, and redirect validation across Interpreter, VM, and Native builds.
- **CPU Tensor Foundation (`veyxon-tensor`, `PROPOSED`):** Provides `Tensor<i32/f32/f64>` (`use tensor`) with 18 core ops and tracked live-byte budgets across Interpreter, VM, Native, and WASI 0.2.

---

## AI-Development Capabilities & Tooling

- **CPU Tensor Engine (`use tensor`):** Typed `Tensor<i32>`, `Tensor<f32>`, and `Tensor<f64>` with shape validation, elementwise ops, `matmul`, `reshape`, reductions, and configurable live-byte memory budgets across Interpreter, VM, Native, and WASI 0.2. *(GPU and BLAS acceleration are deferred beyond V1.0.)*
- **Agent- & Developer-Friendly CLI:** Structured static diagnostics (`veyxon check`), IR/bytecode inspection (`veyxon ir`, `veyxon bytecode`), isolated test runs (`veyxon test`), deterministic lockfiles (`veyxon pkg`), and editor-wide semantic feedback (`veyxon lsp`).

---

## Network Security Sandbox & Limitations

Under founder-approved **`D-024`** and **`D-025`**:

- **Standalone Default Deny:** Running `veyxon script.ve` without a `veyxon.toml` denies all `net.*` and `http.*` calls (`R024`) unless `--allow-net[=HOSTS]` or `VEYXON_NET_ALLOW` is explicitly supplied.
- **Project Manifest Policy:** Projects configure `[permissions.network]` in the root `veyxon.toml` (inherited by modules and package dependencies, which cannot elevate privileges).
- **Safe Defaults:** `allow_private = false` (blocks loopback, RFC1918, link-local, cloud metadata, and IPv6 ULA/multicast), `allow_redirects = false` (and hop-by-hop validation without HTTPS-to-HTTP downgrade when enabled), `allow_wildcards = false`, and DNS pinning against post-resolution private-IP redirects.
- **Known Boundary:** The sandbox governs VEYXON-managed `net.*` and `http.*` APIs only; it is **not** an OS-level kernel sandbox against arbitrary external binaries, linked native C libraries, or direct OS syscalls.

---

## VS Code / Antigravity Extension Installation

1. During interactive Windows `setup.exe` installation, you can select detected **Visual Studio Code** or **Antigravity IDE** installations to install `veyxon-extension-1.2.5.vsix` automatically, or install it manually from [GitHub Releases](https://github.com/piyushverma70/VEYXON_Language/releases) (or `editors/` inside every Windows/Linux package):
   ```bash
   # VS Code
   code --install-extension veyxon-extension-1.2.5.vsix

   # Antigravity IDE (Windows default shim)
   "%LOCALAPPDATA%\Programs\Antigravity IDE\_\bin\antigravity-ide.cmd" --install-extension veyxon-extension-1.2.5.vsix
   ```
   *(Or use **Extensions → `...` → Install from VSIX...** in VS Code / Antigravity.)*
2. Your existing settings and global File Icon Theme are never overwritten automatically. To enable the bundled explorer icons explicitly, open **Preferences: File Icon Theme** and select **VEYXON Icons**.
3. If `veyxon` is not on your shell `PATH`, set `veyxon.serverPath` in Editor Settings to your `veyxon` executable path.

---

## Project Documentation Index

| Document | Focus |
| --- | --- |
| [USER_GUIDE.md](./USER_GUIDE.md) & [INSTALL.md](./INSTALL.md) | Getting started, CLI usage, installer options, checksums, and troubleshooting |
| [LANGUAGE_SPECIFICATION.md](./LANGUAGE_SPECIFICATION.md) | VEYXON `1.0` language specification, V1.0 scope, and compatibility contract |
| [ARCHITECTURE.md](./ARCHITECTURE.md) | Compiler, VM, native, WASM/WASI, and runtime crate architecture |
| [RELEASE_NOTES.md](./RELEASE_NOTES.md) & [CHANGELOG.md](./CHANGELOG.md) | `1.2.5` Stable release summary, compatibility matrix, and change history |
| [PROJECT_CHARTER.md](./PROJECT_CHARTER.md) & [DEVELOPMENT_ROADMAP.md](./DEVELOPMENT_ROADMAP.md) | Project vision, platform scope, and milestone progression (M0–V1.0) |
| [DECISIONS_AND_OPEN_QUESTIONS.md](./DECISIONS_AND_OPEN_QUESTIONS.md) | Ledger of `CONFIRMED`, `PROPOSED`, and `OPEN` architectural decisions |
| [NATIVE_BACKEND_DESIGN.md](./NATIVE_BACKEND_DESIGN.md) & [ANDROID_BACKEND_DESIGN.md](./ANDROID_BACKEND_DESIGN.md) | LLVM backend, ARC+COW runtime, DWARF debug info, and Android ARM64 ELF design |
| [WASM_RUNTIME_DESIGN.md](./WASM_RUNTIME_DESIGN.md), [WASI_BACKEND_DESIGN.md](./WASI_BACKEND_DESIGN.md), [WASI_CAPABILITY_STDLIB.md](./WASI_CAPABILITY_STDLIB.md), [BROWSER_CAPABILITY_DESIGN.md](./BROWSER_CAPABILITY_DESIGN.md) | Browser WASM (`wasm32-web`), WASI 0.2 (`wasm32-wasip2`), and capability host ABIs |
| [LSP_DESIGN.md](./LSP_DESIGN.md) & [PACKAGE_MANAGER_DESIGN.md](./PACKAGE_MANAGER_DESIGN.md) | `veyxon lsp` protocol design and `veyxon pkg` dependency/trust model |
| [NETWORK_RUNTIME_DESIGN.md](./NETWORK_RUNTIME_DESIGN.md), [HTTP_RUNTIME_DESIGN.md](./HTTP_RUNTIME_DESIGN.md), [CRYPTO_RUNTIME_DESIGN.md](./CRYPTO_RUNTIME_DESIGN.md), [TENSOR_FOUNDATION_DESIGN.md](./TENSOR_FOUNDATION_DESIGN.md) | Networking, TLS HTTP client, cryptography, and CPU tensor architecture |
| [LEGAL_AND_LICENSE_READINESS.md](./LEGAL_AND_LICENSE_READINESS.md), [OPEN_SOURCE_READINESS.md](./OPEN_SOURCE_READINESS.md), [ASSET_PROVENANCE.md](./ASSET_PROVENANCE.md) | License compliance audit, SBOM/provenance review, ownership & trademark gates |

---

## Performance Benchmarks (Methodology & Limitations)

- **Cross-Engine Prototype Benchmarks ([benchmarks/PERFORMANCE_REPORT.md](./benchmarks/PERFORMANCE_REPORT.md)):** Measured in Milestone 7.6 on Windows 11 x86-64 (`benchmarks/run_bench.ps1 -Runs 10 -Warmups 2`, LLVM `23.1.7` + MinGW-w64) and Ubuntu 24.04 CI (`benchmarks/run_bench.sh 10 2`, LLVM `18.1.3` + GCC `13.3.0`), using `--bench-timing` to isolate Interpreter/VM execution from process startup while verifying identical stdout across Interpreter, Bytecode VM, Native `--debug`, and Native `--release`. Example local Windows 11 averages: `funcs_fib` (`723.77 ms` Interpreter wall / `75.66 ms` VM wall / `8.19 ms` Native `--release` wall) and `arith_mix` (`120.91 ms` Interpreter wall / `44.85 ms` VM wall / `8.77 ms` Native `--release` wall).
- **CPU Tensor Prototype Benchmark ([benchmarks/TENSOR_BENCHMARK_REPORT.md](./benchmarks/TENSOR_BENCHMARK_REPORT.md)):** Measured end-to-end with `Measure-Command` on `tensor_work.ve` across Interpreter (`19.54 ms`), Bytecode VM (`19.76 ms`), Native release (`66.51 ms`, dominated by process startup/setup on a tiny workload), and Wasmtime WASI (`167.64 ms`) with verified output parity (`1228800`, `921600.0`).
- **Limitations:** These are **prototype** measurements on specific small workloads—**not** claims that VEYXON beats Rust, C++, or BLAS/NumPy.

---

## Roadmap & Current Development Status

- **Completed (M0–M9.6.1, merged on `main`):** Core syntax, static type checker, Interpreter, Typed IR, Bytecode VM, LLVM Native (Windows/Linux/Android ARM64), Browser WASM, WASI 0.2, `veyxon lsp` + VSIX, `veyxon pkg`, `net`/`http`/`crypto`, CPU `tensor`, and `[permissions.network]` sandbox.
- **Current (v1.2.5):** Custom source-available licence adoption (see `LICENSE`, `LICENSING_HISTORY.md`) on top of v1.2.3: keyboard input (`io.input`), type conversion, JSON module, sandboxed native file/environment access, bundled compiler tools in packages, and updated security/GUI dependencies on top of v1.1.1, with Windows EXE/MSI, Linux DEB/TAR.GZ, combined VSIX, and a consolidated SHA-256 manifest.
- **Deferred Beyond V1.0 (`D-023`):** `async`/`await`, WASI 0.3 `stream<T>`, OOP (`struct`/`class`/`trait`), `Result<T, E>` / exceptions, `Option<T>`, sized integers (`i8`–`u64`), and GPU/BLAS tensor acceleration.

---

## Contribution Guidelines

External code contributions are currently **closed** while the project stabilizes toward V1.0; please read [CONTRIBUTING.md](./CONTRIBUTING.md) before opening issues or proposals. Community participation follows [CODE_OF_CONDUCT.md](./CODE_OF_CONDUCT.md), and private security vulnerabilities must be reported via [SECURITY.md](./SECURITY.md) rather than public issues.

---

## License

VEYXON is **source-available** under the [VEYXON Custom Licence](./LICENSE)
from v1.2.4 (28 December 2026). Everyone except Anthropic may use VEYXON free
of charge, including commercially; programs you create with VEYXON belong to
you. Rebranding VEYXON or claiming it as your own is not permitted, and the
credit **"VEYXON — Created by Piyush Verma"** is required when VEYXON itself
is distributed. Selling VEYXON itself as a commercial hosted service, and
commercial AI training on VEYXON code or documentation, require written
permission.

Versions up to and including v1.2.3 remain under MIT OR Apache-2.0; see
[LICENSING_HISTORY.md](./LICENSING_HISTORY.md). Third-party dependencies
remain under their own licenses ([THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md)).

Licence questions and permission requests: Piyush Verma —
piyushverma5534@gmail.com

## Founder & Maintainer

**Piyush Verma** — Creator & Maintainer of VEYXON<br>
GitHub: [@piyushverma70](https://github.com/piyushverma70) · Email: `piyushverma5534@gmail.com` · Repository: [piyushverma70/VEYXON_Language](https://github.com/piyushverma70/VEYXON_Language)
