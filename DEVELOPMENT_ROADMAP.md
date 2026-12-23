# VEYXON Development Roadmap

**Status:** v1.0.0 Stable published 21 December 2026 (M0–M9.6.2 complete). Next target v1.1.0 Easy Setup. Paid legal/trademark review planned for a future phase.
**Note:** Milestones are sequenced by technical dependency and readiness, not arbitrary deadlines. Performance claims apply only after implementation and reproducible benchmarks.

---

## Milestone 0: Project Foundation *(Baseline)*
- **Status:** The original foundation documents are established and remain the design baseline. Current implementation progress is tracked in the later milestones below.
- **Deliverables:**
  - `README.md`, `PROJECT_CHARTER.md`, `LANGUAGE_SPECIFICATION.md`, `ARCHITECTURE.md`, `DEVELOPMENT_ROADMAP.md`, `DECISIONS_AND_OPEN_QUESTIONS.md`.
  - GitHub repository (`piyushverma70/VEYXON_Language`), public since 2026-12-19.
- **Exit Criteria:** Founder reviews and approves core open questions (block delimiters, `show` semantics, mutability, error model, initial type rules).

---

## Milestone 1: Grammar Freeze & Frontend Prototype
- **Objective:** Turn the draft syntax direction into a small, unambiguous core grammar and Rust frontend.
- **Deliverables:**
  - Minimal Rust workspace (`Cargo.toml`, `veyxon-diag`, `veyxon-syntax`, `veyxon-cli` skeleton).
  - Lexer and recursive-descent parser for core constructs (literals, variables, expressions, `if`/`else`/`end`, `repeat`/`while`, `function`, `return`).
  - Friendly syntax error messages with source spans.
  - Golden parser/AST test suite.
- **Exit Criteria:** Valid reference examples parse cleanly into ASTs; malformed programs emit readable diagnostics; `cargo test` passes.

---

## Milestone 2: Core Interpreter & REPL
- **Objective:** Execute core VEYXON programs directly via a Rust interpreter and interactive REPL.
- **Deliverables:**
  - Value representation and lexical environment.
  - Tree-walk interpreter executing core expressions, control flow, functions, closures, and basic collections.
  - `veyxon run <file.ve>` and `veyxon repl`.
  - Minimal built-in I/O (`show`, basic input/conversion).
- **Exit Criteria:** Reference examples and beginner scripts run reliably on Windows and Linux; clean runtime errors with stack traces.

---

## Milestone 3: Static Type System, Inference & Diagnostics
- **Objective:** Implement core static typing and automatic type inference before runtime execution.
- **Deliverables:**
  - `veyxon-sema` for scope resolution, symbol binding, and fixpoint function/variable type inference *(M3 + M5.3 complete)*.
  - `while`, `for ... in` (lists & `..`/`..=` integer ranges), `break`, and `continue` across interpreter, IR, and VM *(M6.2 prototype complete)*.
  - Optional type annotation syntax (once approved).
  - `veyxon check <file.ve>`.
  - Null safety (`Option` / `T?`) and `Result`-based error model prototype.
  - Actionable type-error diagnostics ("expected X, got Y, try ...").
- **Exit Criteria:** Type mismatches caught statically with friendly hints; valid unannotated programs infer cleanly.

---

## Milestone 4: Modules, Testing & Core Standard Library
- **Objective:** Make VEYXON practical for small multi-file projects and automation.
- **Deliverables:**
  - Module/import system with cycle detection *(M4.1 prototype complete)*.
  - Core modular stdlib: `math`, `string`, `time` *(M4.2)*, dynamic `list` + `List<T>` *(M6.1/M6.3)*, `map` + `Map<K, V>` *(M6.3)*; future: `collections` (`Set`), `fs`, `json`, `test`.
  - Built-in `veyxon test` runner *(M4.2 prototype complete)* and basic `veyxon fmt`.
  - Booleans (`true`/`false`), short-circuit logical operators (`and`/`or`/`not`), and `else if` chains *(M4.3 prototype complete)*.
  - Initial capability/permission checks for `fs` / `process` in sandbox mode.
- **Exit Criteria:** Multi-file VEYXON applications run with tests and permission enforcement on Windows and Linux.

---

## Milestone 5: Intermediate Representation, Concurrency & Execution Hardening
- **Objective:** Prepare the compiler architecture for native/WASM backends and safe concurrency.
- **Deliverables:**
  - Typed IR (`veyxon-ir`) lowered from checked AST with explicit CFG blocks and validation pass *(M5.1 prototype complete, inspectable via `veyxon ir`)*.
  - Finalized memory management prototype & native strategy evaluation (`veyxon-runtime`, M6.4: isolated collection bindings, `O(1)` unique-handle moves, zero-leak stress parity, and Hybrid RC/ARC+COW recommendation for M6).
  - Nested collections (`List<List<T>>`, `Map<K, List<V>>`) architecture evaluated and tracked in `ARCHITECTURE.md` / `Q-020`.
  - Optional bytecode VM for faster execution and embedding *(M5.2 register-based VM prototype complete via `veyxon vm` / `veyxon bytecode`)*.
  - Initial async/await and safe message-passing concurrency prototype.
- **Exit Criteria:** IR passes verification; memory strategy selected; reproducible baseline benchmarks recorded.

---

## Milestone 6–7: Native Backend (LLVM) & Packaging
- **Objective:** Design and compile VEYXON programs to native executables via LLVM and a lightweight static runtime (`veyxon-rt-native`).
- **M7.1 Status (Complete — Architecture):** Detailed backend, ARC+COW memory model, runtime ABI, platform, and `veyxon build` specification documented in [NATIVE_BACKEND_DESIGN.md](./NATIVE_BACKEND_DESIGN.md).
- **M7.2 Status (Complete — LLVM Foundation Prototype):** Created `crates/veyxon-rt-native` (`staticlib`) and `crates/veyxon-backend-llvm` (LLVM `23.1.7` textual IR → `llvm-as`/`opt`/`llc` → MinGW `gcc`), added `veyxon build [--debug|--release]` for `x86_64-pc-windows-gnu`, verified 3-way Interpreter/VM/Native parity for primitives, checked arithmetic, functions/recursion, conditionals, loops, and string constants/equality, and recorded baseline `benchmarks/run_bench.ps1` measurements.
- **M7.3 Status (Complete on Windows x86-64 — Strings, Collections & Stdlib Runtime):** Extended `veyxon-ir` (`IrType::is_heap_ref()`, `IrInstKind::dest_and_type()`, `StdCall.arg_types` & `mut_var` metadata), built immortal/ARC UTF-8 `VeyxonStrObj` (`concat`, interpolation `"Hello, {name}"`, equality, `string.*`), unboxed COW `ListStorage` (`list.*`, indexing, `for` loops), deterministic `BTreeMap` COW `MapStorage` (`map.*`), `math.*`, and `time.now()` in `veyxon-rt-native` + `veyxon-backend-llvm` with FFI `catch_unwind` and leak tests (`veyxon_rt_live_allocs() == 0`).
- **M7.4 Status (Complete on Windows x86-64 — Debug Info, Incremental Cache & Target Registry):** Added multi-file `func_files` provenance in `veyxon-syntax`/`veyxon-ir`, DWARF v4 debug info generation (`--debug` verified via `llvm-dwarfdump` and GNU `gdb 18.1` source breakpoints/stepping), pure-Rust SHA-256 build cache in `.veyxon-build/<target>/<profile>/<stem>/` (`--no-cache`, `.build.lock`, atomic staging, 4.9x–6.0x cached rebuild speedup), and `--target` registry.
- **M7.5 Status (Complete — Verified on Windows x86-64 & Ubuntu 24.04 Linux x86-64 CI run `49721830834`):** Added full target descriptors (`ObjectFormat::Elf`, PIC emission, `-lm -lpthread -ldl`, Unix `+x` cache materialization, `BuildTarget::host_default()`, `android-arm64` planned entry), `@llvm.dbg.declare` LLVM 18/23 compatibility, portable Linux `veyxon-rt-native` & tests, `benchmarks/run_bench.sh`, `.github/workflows/linux-native.yml` (`ubuntu-24.04`), and ARM64/Android evaluation. Both Windows and Linux pass 86/86 workspace tests and full Interpreter/VM/Native parity.
- **M7.6 Status (Complete on Windows x86-64 & Ubuntu 24.04 Linux x86-64 CI run `49725566777` — Performance Engineering & Optimization):** Added reproducible cross-engine benchmark suites (`benchmarks/workloads/`, `benchmarks/native_heavy/`), VM `--max-steps` / `--bench-timing` compute isolation, VM `Frame` & `arg_scratch` pooling (`funcs_fib` VM execution **2.03x** faster on Windows), zero-allocation `&str` map lookups/updates in `MapEntries` (`heavy_collections` **-36.3%** wall on Windows; `45.48 ms` on Linux), pooled `VeyxonStrBuilder` + `.is_ascii()` O(1) length + direct `BufWriter` show paths (`heavy_strings` **-22.7%** wall on Windows; `15.93 ms` on Linux), and LLVM `internal nounwind` linkage + inline `math.{abs,min,max,sqrt}` intrinsics (`1.47 ms` native release `funcs_fib` on Linux, `~333–425 KB` release ELF), documented in [benchmarks/PERFORMANCE_REPORT.md](./benchmarks/PERFORMANCE_REPORT.md) with `86/86` passing workspace tests on both platforms while keeping `Q-007` and `Q-020` `OPEN`.
- **Exit Criteria:** Representative test suite and parity programs produce identical outputs under Interpreter, Bytecode VM, and native binaries on Windows and Linux.

---

## Milestone 7: WebAssembly Target & Sandbox Runtime
- **Objective:** Bring VEYXON to the Web and sandboxed environments.
- **M8.1 Status (Complete — Browser/Node `wasm32-unknown-unknown` Foundation):** Created `crates/veyxon-backend-wasm` targeting `wasm32-unknown-unknown` (`--target wasm32-web`) via `llvm-as` -> `opt` -> `llc` -> `wasm-ld --no-entry`; implemented types (`i32`, `f64`, `Bool`, `Unit`, UTF-8 `String` literals/concat/equality/interpolation), checked overflow/div-zero host traps, variables, recursion, loops (`while`/`for`/`break`/`continue`), SHA-256 caching, zero-dependency JS + `index.html` host generation, `examples/wasm/hello_web.ve`, 3-way Interpreter/VM/WASM parity tests (`Node.js` + `WebAssembly.validate`), and `.github/workflows/wasm-web.yml` (`ubuntu-24.04`). Collections (`List`/`Map`), full `veyxon-std`, and `wasm32-wasi` remain deferred with explicit `WASM001`/`WASM005` diagnostics.
- **M8.2 Status (Complete — WebAssembly Runtime Expansion & WASI Evaluation):** Expanded `veyxon-backend-wasm` with a linear-memory free-list allocator + ARC+COW memory lifecycle (`vy_live_allocs() == 0`), UTF-8 `String` (`string.*`), dynamic homogeneous `List<T>` (`list.*`, `R013` traps), open-addressed `Map<K, V>` (`map.*`, collision/rehash growth, sorted `keys`/`values`, `R016` traps), `math.*` and `time.now()`, `examples/wasm/collections_web.ve`, 4-way Interpreter/VM/Native/WASM parity tests, reproducible `benchmarks/run_wasm_bench.ps1` measurements, updated `.github/workflows/wasm-web.yml`, and [WASM_RUNTIME_DESIGN.md](./WASM_RUNTIME_DESIGN.md) (evaluating WASI 0.2 `wasm32-wasip2` vs WASI 0.3 `wasm32-wasip3` as design-only).
- **M8.3 Status (Complete — WASI Component Model Evaluation & Prototype):** Provisioned `wasm32-wasip2` / `wasm32-wasip3` (`rustc 1.100.1`), `wasmtime 48.0.11`, and `wasm-tools 1.264.0` on `F:`; built, validated, and executed isolated WASI 0.2 (`169,866 B`) and WASI 0.3 (`187,729 B`, `-S p3`) components in `tools/wasi-probe/`; verified deny-by-default and `--dir` preopen filesystem sandboxing; and recorded the M8.4+ `wasm32-wasip2` integration design in [WASI_COMPONENT_MODEL_DESIGN.md](./WASI_COMPONENT_MODEL_DESIGN.md) (`wasm32-web` unchanged; `--target wasm32-wasi` remains `WASM005`).
- **M8.4 Status (Complete — WASI 0.2 Component Model Backend):** Added `crates/veyxon-rt-wasi` (`std::alloc` heap isolation, `show_*`/`fmt_*`/`trap`, `math`/`string`/`time`) and `--target wasm32-wasip2` in `veyxon-backend-wasm` + `veyxon build` (`rustc` + `wasm-component-ld` component linking, `wasm-tools validate`, SHA-256 caching), `examples/wasi/{hello_wasi,collections_wasi}.ve`, 5-way Interpreter/VM/Native/`wasm32-web`/`wasm32-wasip2` parity tests, `benchmarks/run_wasi_bench.ps1`, `.github/workflows/wasi.yml`, and [WASI_BACKEND_DESIGN.md](./WASI_BACKEND_DESIGN.md) (`wasm32-web` preserved; `--target wasm32-wasi` remains `WASM005`, `Q-022` `OPEN`).
- **M8.5 Status (Complete — Capability-Scoped WASI `fs` & `env`):** Added `fs.{read_text,write_text,exists,list_dir,size}` and `env.{exists,get}` across `veyxon-std`, `veyxon-sema`, `veyxon-ir`, `veyxon-rt-wasi`, and `veyxon-backend-wasm` (`wasm32-wasip2` only; `R021`/`WASM001`/`LLVM001` on unrestricted/non-WASI targets), `examples/wasi/{filesystem,environment}.ve`, Wasmtime `--dir` / `--env` isolation & traversal tests, `.github/workflows/wasi.yml` checks, and [WASI_CAPABILITY_STDLIB.md](./WASI_CAPABILITY_STDLIB.md).
- **M8.6 Status (Complete — Browser Capability Controls):** Extended `veyxon-backend-wasm/src/host.rs` (`veyxon-wasm-web-host-v3`) with deny-by-default `VeyxonWasm.create({ capabilities })` (`storage` OPFS, `fileAccess` user-picker, `network` restricted `fetch`), `veyxon_cap` WASM imports, `examples/wasm/{browser_storage,browser_fetch}.ve`, Node.js & real headless Google Chrome capability/CORS/OPFS tests (`tests/browser_chrome_test.mjs`), and [BROWSER_CAPABILITY_DESIGN.md](./BROWSER_CAPABILITY_DESIGN.md).
- **M8.7 Status (Complete — LSP Foundation & IDE Integration):** Added `crates/veyxon-lsp` (`veyxon lsp` over stdio using `lsp-server` + `lsp-types`, UTF-16 Unicode mapping, live diagnostics, completion, hover, cross-file Go to Definition, document symbols), `editors/veyxon-language-support/` (`veyxon-language-support-0.1.0.vsix`), Rust + stdio E2E tests (`test_lsp_stdio.mjs`), and [LSP_DESIGN.md](./LSP_DESIGN.md).
- **Remaining Deliverables:**
  - Async/await WASM & WASI 0.3 `stream<T>` integration once VEYXON syntax supports `async`/`await`.
  - Capability-scoped WASI `net` module.
- **Exit Criteria:** Core VEYXON programs and stdlib subset compile and run in standard WASM runtimes and modern browsers.

---

## Milestone 8: Ecosystem, Tooling & Domain Foundations
- **Objective:** Expand toward full-stack, Android, AI/ML, and authorized security workflows.
- **Deliverables:**
  - `veyxon lsp` for IDE autocomplete, hover types, and inline diagnostics *(M8.7 complete: `crates/veyxon-lsp`, `veyxon-language-support-0.1.0.vsix`, [LSP_DESIGN.md](./LSP_DESIGN.md))*.
  - `veyxon pkg` package manager with lockfiles, checksums, and signature verification *(M8.8 prototype complete: `crates/veyxon-pkg`, `veyxon.toml`, `veyxon.lock`, SHA-256 + Ed25519 verification, hardened extraction, local/fixture registry, [PACKAGE_MANAGER_DESIGN.md](./PACKAGE_MANAGER_DESIGN.md))*.
  - Android build/cross-compilation pathway (NDK/LLVM) *(M8.9 cross-compile prototype complete: `--target android-arm64`, NDK r30 LTS, API 21+ Bionic ELF, [ANDROID_BACKEND_DESIGN.md](./ANDROID_BACKEND_DESIGN.md); APK/JNI deferred)*.
  - Networking & audited cryptography modules (`net`, `http`, `crypto`) and initial AI/ML tensor interop bindings *(M8.10 `net`/`http`/`crypto` foundation + Android ARM64 real-device ADB verification complete: `crates/veyxon-net-crypto`, `use net`/`http`/`crypto` on Native/Interp/VM; higher-level AI/ML interop remains deferred).*
  - Dependency-free CPU tensor foundation *(M8.11 complete: `crates/veyxon-tensor` + `use tensor` with `Tensor<i32>`, `Tensor<f32>`, `Tensor<f64>` and 18 operations; opaque refcounted native C ABI with atomic live-byte budgets; Interpreter/VM/Windows/Linux/Android native parity; WASI 0.2 tensor runtime; explicit browser `wasm32-web` `WASM001` rejection; [TENSOR_FOUNDATION_DESIGN.md](./TENSOR_FOUNDATION_DESIGN.md), [benchmarks/TENSOR_BENCHMARK_REPORT.md](./benchmarks/TENSOR_BENCHMARK_REPORT.md))*.
- **Exit Criteria:** Verified end-to-end sample projects across CLI/automation, Web (WASM), and Android prototype.

---

## Milestone 9: Stabilization & Version 1.0
- **Objective:** Deliver a stable, documented, security-reviewed v1.0 release.
- **Deliverables:**
  - Frozen v1.0 language specification and compatibility guarantees.
  - Comprehensive security audit of runtime, sandbox, package manager, and crypto wrappers.
  - Complete user guide, beginner tutorial, API docs, and migration notes.
  - Public/release readiness review (Windows, Linux, Android, Web).
- **Exit Criteria:** All v1.0 conformance tests pass on supported platforms; no known critical security defects; founder signs off on v1.0 release.


### Current Milestone 9 Progress

- **M9.0 — Stabilization audit:** Complete; the internal audit record is kept in the maintainer's private workspace and is not published in this repository.
- **M9.1 — Package and supply-chain integrity:** Complete and pushed in commit [`cd675a2`](https://github.com/piyushverma70/VYRON_Language/commit/cd675a2581f8eba3ccff493b671283b70d04595b).
- **M9.2 — Runtime, FFI, memory and network security:** Complete and pushed in commit [`56fa8ed`](https://github.com/piyushverma70/VYRON_Language/commit/56fa8ed005b7e22933e48bb8734da9a618e86895). The implementation report records 157 passed, 0 failed, and 0 ignored in the local Windows workspace suite; the exact-SHA Linux Native, Android ARM64, WASI, and WebAssembly workflows all passed (run IDs `50453066026`, `50453066016`, `50453066024`, and `50453066055`). *Historical record:* M9.2 did not implement manifest-level network enforcement (`L-03`); per founder decision `D-024` (Option B), `L-03` is now a mandatory V1.0 security requirement in M9.6.
- **M9.3 — Compiler, frontend and backend correctness:** Complete and pushed in commit [`08f3ea6`](https://github.com/piyushverma70/VYRON_Language/commit/08f3ea6d5cf355e21a253b75a049a3d81ac4977c). The workspace suite records 178 passed, 0 failed, and 0 ignored; the exact-SHA Linux Native, Android ARM64, WASI, and WebAssembly workflows all passed (run IDs `50462781969`, `50462781878`, `50462781934`, and `50462781943`).
- **M9.4 — Cross-platform CI:** Complete; PR #10 merged into `main` on 2026-12-20 at merge commit [`0f76de4`](https://github.com/piyushverma70/VYRON_Language/commit/0f76de45a954b419c00d86e5eedf1ac8170af673). Added Windows x64 GNU native CI and hardened the Linux, Android ARM64, WebAssembly, and WASI workflows with pinned Rust 1.100.1, SHA-pinned Actions, checksum-pinned LLVM/Wasmtime/wasm-tools, and real headless Chrome tests. All six required workflows passed on the merge commit: Windows Native `50592729129`, Linux Native `50592729041`, Android ARM64 Native `50592729053`, WebAssembly `50592729180`, WASI `50592729051`, and Gitleaks `50592729132` (CodeQL `50592728731` also passed). Physical Android validation on a Xiaomi POCO `24066PC95I` (Android 16 / API 36, `arm64-v8a`) passed for six example executables built with NDK r30 for `aarch64-linux-android21`: release and debug `hello_android`, the M8.10 device test, collections, ranges, and native hello. Outputs matched host Interpreter and VM results, a divide-by-zero case exited with code 1, and no linker or runtime crashes occurred. Android remains executable cross-compilation only (no APK or JNI).
- **M9.5 — Documentation & specification freeze:** Complete and merged in PR #12 ([`831c62e`](https://github.com/piyushverma70/VYRON_Language/commit/831c62ea4dcc6436e0a77bc87b2e002fa0c8a1ab)). Recorded founder-approved `D-023` (V1.0 scope & compatibility), `D-024` (Option B: manifest-level network sandboxing required before V1.0), and `D-025` (network sandbox policy defaults).
- **M9.6.1 — Network Security Implementation:** Complete and merged into `main` in PR #13 ([`30b11ea`](https://github.com/piyushverma70/VYRON_Language/commit/30b11eaccbbc41808e3b8621bf4f7430568fcbfc)); all 7 post-merge GitHub Actions workflows (`Gitleaks`, `Android ARM64 Native CI`, `Linux Native CI`, `Windows Native CI`, `WebAssembly CI`, `WASI CI`, `Push on main`) passed. Implemented and verified `L-03` (`D-024` / `D-025`) in `veyxon-pkg`, `veyxon-net-crypto`, `veyxon-std`, `veyxon-interp`, `veyxon-vm`, `veyxon-rt-native`, `veyxon-backend-llvm`, and `veyxon-cli` (see [NETWORK_RUNTIME_DESIGN.md](./NETWORK_RUNTIME_DESIGN.md)):
  - Manifest enforcement (`[permissions.network]` in root `veyxon.toml`) and standalone default-deny (`--allow-net[=HOSTS]` / `VEYXON_NET_ALLOW` opt-in).
  - Private IP restrictions (`allow_private = false`), DNS safety (allowed hosts only, mixed/rebind rejection), HTTP redirects disabled by default with hop-by-hop validation, wildcards disabled by default with strict label-boundary opt-in.
  - Root-manifest dependency/module inheritance and most-restrictive-wins `VEYXON_NET_*` intersection.
  - Interpreter, VM, Windows/Linux/Android Native parity (`@veyxon_rt_init_net_policy` startup embedding), security regression tests, performance benchmark (`net_sandbox_bench`), and cross-platform CI.
- **M9.6.2 — VEYXON 1.0 release readiness and launch:** Prepared `1.0.0` workspace versioning, Windows (`.zip` + `setup.exe`), Linux (`.tar.gz` + `.deb`), `veyxon-language-support-1.0.0.vsix`, `INSTALL.md`, `RELEASE_NOTES.md`, `CHANGELOG.md`, SHA-256 checksums, Cargo SBOM, and `.github/workflows/release-rc.yml` initially for `1.0.0-rc.1`, superseded by published prerelease `1.0.0-rc.2`. Stable `v1.0.0` was published on 21 December 2026 after CI, install verification and founder Windows/IDE testing (paid legal/trademark/code-signing planned for a future phase). See [OPEN_SOURCE_READINESS.md](./OPEN_SOURCE_READINESS.md).
- **Repository status:** The maintainer keeps `piyushverma70/VEYXON_Language` public. The public tree contains only developer-facing language source, tooling, tests, examples, and documentation; internal working material is kept in a separate private workspace. Outstanding history, settings, licensing, and readiness items are tracked in `OPEN_SOURCE_READINESS.md`. No V1.0 release date is promised.
