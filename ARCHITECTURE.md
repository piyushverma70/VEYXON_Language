# VEYXON Architecture

**Status:** Implemented v1.0.0 Stable architecture (M0–M9.6.2 complete; 18 workspace crates). Experimental design choices and release guarantees remain marked `PROPOSED` or `OPEN`; see `DEVELOPMENT_ROADMAP.md` and `RELEASE_NOTES.md`.  
**Labels:** `CONFIRMED` | `PROPOSED` | `OPEN`

## 1. High-Level Architectural Direction

- **Implementation language for core tooling:** Rust (`CONFIRMED`).
- **Execution strategy:** Hybrid execution architecture (`CONFIRMED`):
  1. **Interpreter / REPL** — First execution target (`CONFIRMED`).
  2. **Native compilation (LLVM backend implemented as a prototype)** — Next major target (`CONFIRMED`).
  3. **WebAssembly (WASM)** — Subsequent target (`CONFIRMED`).
- **Design philosophy (`PROPOSED`):** Modular workspace of small, decoupled Rust crates so syntax, type checking, IR, runtime, and backends can evolve independently without rewrites.

## 2. Compilation & Execution Pipeline — `PROPOSED`

```text
Source (.ve)
   │
   ▼
[veyxon-lexer]   Token stream with source spans
   │
   ▼
[veyxon-parser]  Syntax tree (AST) + parse error recovery
   │
   ▼
[veyxon-sema]    Name resolution, type inference, static checks, safety checks
   │
   ├──► [veyxon-interp]   Direct AST or bytecode interpreter + REPL (implemented prototype)
   │
   ▼
[veyxon-ir]      Typed intermediate representation (MIR/HIR-lite)
   │
   ├──► [veyxon-vm]            Register bytecode compiler, validator & VM (M5.2 prototype)
   ├──► [veyxon-backend-llvm]  Native codegen: Windows, Linux, Android (implemented prototype; verification varies by target)
   └──► [veyxon-backend-wasm]  WASM codegen: Browser WebAssembly and WASI 0.2 (implemented prototype; capabilities differ by target)
```

All stages emit structured diagnostics through a shared `veyxon-diag` crate to ensure consistent, beginner-friendly error messages with source snippets and fix hints.

## 3. Planned Modular Crate Layout — `PROPOSED`

Keeping the workspace small at first (grow only when a crate has a clear boundary):

| Crate / Module | Responsibility | Phase |
| --- | --- | --- |
| `veyxon-diag` | Error codes, source spans, colored snippets, suggested fixes | M1 |
| `veyxon-syntax` | Lexer, parser, AST definitions, span tracking | M1 |
| `veyxon-sema` | Scopes, symbol table, fixpoint call-site & return type inference, static checks | M3 / M5.3 |
| `veyxon-runtime` | Value representation, memory manager interface, permission checks, core builtins | M2 |
| `veyxon-interp` | Interpreter and interactive REPL | M2 |
| `veyxon-std` | Opt-in modular standard library (`math`, `string`, `time`, `list`, `map`, `fs`, `env`, `net`, `http`, `crypto`, `tensor`) with shared static signatures & runtime impls | M4.2 / M8.11 |
| `veyxon-tensor` | Dependency-free CPU tensor core: `Tensor<i32>`, `Tensor<f32>`, `Tensor<f64>`, checked shape/byte arithmetic, ARC shared storage, atomic live-byte accounting/budgets, deterministic `R030`–`R035`/`R005`/`R006` errors | M8.11 prototype |
| `veyxon-net-crypto` | Shared synchronous `net` (TCP/UDP/DNS + policy), `http` (`ureq` + `rustls` TLS 1.2/1.3), and `crypto` (`sha2`, `hmac`, `getrandom`, `ed25519-dalek`, `subtle`) core | M8.10 prototype |
| `veyxon-ir` | Typed IR (`IrProgram`, `func_files` multi-file provenance, CFG basic blocks, values, `List<T>`/`Map<K, V>`, `StdCall` metadata, loop lowering, validation, pretty-printer) | M5.1 / M7.4 |
| `veyxon-vm` | Register-based bytecode compiler, validator, disassembler, and pooled-frame VM (`veyxon vm`, `veyxon bytecode`, `--max-steps`, `--bench-timing`) | M5.2 / M7.6 |
| `veyxon-rt-native` | C-ABI `staticlib` native runtime: immortal/ARC `VeyxonStrObj` strings w/ `.is_ascii()` len & thread-local pooled `VeyxonStrBuilder`, unboxed COW `ListStorage`, typed deterministic `BTreeMap` COW `MapStorage` (zero-alloc `&str` lookups/updates), opaque refcounted CPU tensor C ABI (`VeyxonTensor`, `VeyxonErrCtx`, `VeyxonScalar`, `VeyxonTensorView`, `R030`–`R035`), `math`/`string`/`time` helpers, FFI `catch_unwind` guard (non-panicking atomic leaves bypass unwind), `LIVE_ALLOCS` counter, direct `BufWriter` `show_*`, `R005`/`R006`/`R010`/`R013`/`R016` traps | M7.2–M8.11 prototype |
| `veyxon-backend-llvm` | Textual LLVM IR codegen (`internal nounwind` functions, DWARF v4 debug info for `--debug`, inline `math.{abs,min,max,sqrt}` intrinsics w/ `cold` traps, ARC/COW management, checked overflow intrinsics, tensor codegen/display/interpolation), SHA-256 incremental build cache (`.veyxon-build/<target>/<profile>/<stem>/` w/ `.build.lock`), target registry (`windows-x64`, `linux-x64`, `windows-arm64`, `linux-arm64`, `android-arm64`), and `llvm-as`/`opt`/`llc`/linker pipeline | M7.2–M8.11 prototype |
| `veyxon-backend-wasm` | LLVM `wasm32-unknown-unknown`/`wasm32-wasip2` codegen (`vy_alloc`/`vy_free` free-list + ARC+COW UTF-8 Strings, `List<T>`, `Map<K, V>`, `veyxon-std` `math`/`string`/`time`/`list`/`map`/`fs`/`env`/`tensor`), WASI tensor runtime linking (`libveyxon_tensor.rlib` + `libveyxon_rt_wasi.rlib`), browser `WASM001` rejection for tensor types/ops/display/interpolation, `wasm-ld`/`rustc`+`wasm-component-ld` linking, `.wasm` validation (`wasm-tools`/`WebAssembly.validate`), lightweight JS/HTML host emission (`veyxon-wasm-web-host-v3`), and SHA-256 cache (`--target wasm32-web` / `--target wasm32-wasip2`); generic `wasm32-wasi` remains rejected (`WASM005`) | M8.1–M8.11 prototype |
| `veyxon-rt-wasi` | WASI 0.2 Component Model C-ABI runtime: `std::alloc` heap isolation, `show_*`/`fmt_*`/trap, `math`/`string`/`time`, capability-scoped `fs`/`env`, and `veyxon-tensor`-backed tensor runtime using `%VeyxonWasmList`/`%VeyxonWasmStr` layouts | M8.4–M8.11 prototype |
| `veyxon-lsp` | Language Server Protocol 3.17 server (`veyxon lsp`) over stdio (`lsp-server`/`lsp-types`) reusing `veyxon-syntax`, `veyxon-sema`, `veyxon-diag`, and `veyxon-std` | M8.7 prototype |
| `veyxon-pkg` | Package manager foundation: strict `veyxon.toml` manifest, deterministic SemVer resolver, `veyxon.lock`, content-addressed cache, SHA-256 + Ed25519 local registry trust, hardened `.tar.gz` extraction, and `use <package>` resolution | M8.8 prototype |
| `veyxon-cli` | Unified `veyxon` `1.0.0` binary (`file.ve`, `run`, `repl`, `check`, `ir`, `bytecode`, `vm`, `build`, `test`, `lsp`, `pkg`, `--allow-net[=HOSTS]`) | M2+ / M9.6.2 |

> Early milestones (M1–M2) can start with even fewer crates (e.g., `veyxon-core` + `veyxon-cli`) and split along these boundaries only when code size justifies it.

## 4. Memory Management Architecture — `OPEN` (`Q-007`, M6.4 Evaluation)

VEYXON requires automatic memory management by default with optional advanced control (`CONFIRMED`). The runtime sits behind an internal value boundary so native backends can evolve empirically.

### Current Prototype Behavior (M6.4 VM/Interpreter & M7.3 Native — `PROPOSED`)
- **Interpreter / VM (M6.4 — `PROPOSED`):** `Value::List` (`Vec<Value>`) and `Value::Map` (`BTreeMap<MapKey, Value>`) store heap payloads in `Rc<TrackedCell<..., IS_MAP>>` (`RefCell` wrapper). Assignments (`b = a`), `var b = a`, reassignments, and function arguments produce **independent collection bindings** (`Value::into_detached()` moves unique handles `strong_count == 1` in `O(1)` and clones only aliased bindings; `Op::StoreSlot { take: true }` avoids dead temp retention).
- **Native Runtime (M7.3 — `PROPOSED`):** `veyxon-rt-native` uses **ARC + Copy-on-Write (`COW`)** (`ArcBox<T>` with `AtomicUsize` refcounts) for `ListStorage` and `MapStorage`, and `VeyxonStrObj` with an immortal refcount (`usize::MAX`) for static string literals and ARC `AtomicUsize` for dynamic strings. `DeclVar`/`StoreVar`/`LoadVar` retain/release in `O(1)`; `IndexSet` and `mut_var` stdlib ops release transient `LoadVar` refs before `ensure_unique` so unaliased variables mutate in place (`rc == 1`, zero clone) while aliased bindings clone lazily on mutation. `veyxon-backend-llvm` releases per-block temps before terminators and locals on `Return`, verified at `veyxon_rt_live_allocs() == 0` at program exit in M7.3 tests. Nested list types such as `List<List<i32>>` are accepted by the semantic checker. However, list elements cannot be `Map` or `Tensor` values (`S015`); backend support and parity for all nested forms must be assessed separately. These restrictions reduce some cycle constructions but are not a general proof of runtime cycle-freedom.
- **Interpreter vs. VM vs. Native Consistency:** All three backends preserve `var`-only mutation rules, isolated binding semantics, `i32` overflow / div-zero / `R013` OOB / `R016` missing-key traps, and inferred collection element types across empty collections.
- **Dev Instrumentation:** Thread-local `MemoryStats` (`veyxon-runtime`) in Interpreter/VM tests and atomic `LIVE_ALLOCS` / `veyxon_rt_live_allocs()` (`veyxon-rt-native`) verify zero leaks across unit and end-to-end native binary tests.

### Future Native Memory Strategy Evaluation (`OPEN` — `Q-007`)

| Strategy | Performance & Overhead | Safety & Cycles | Concurrency & Native Fit | Complexity |
| --- | --- | --- | --- | --- |
| **Reference Counting (RC/ARC)** | Deterministic drop; small atomic inc/dec cost on `ARC` | Cycle collector needed if self-referential objects are added | Predictable pauses; simple C FFI | Medium |
| **Ownership / Borrow Checking** | Zero runtime overhead on stack/moves | Compile-time cycle/aliasing prevention | Fearless concurrency, highest native speed | Very High (steep beginner curve) |
| **Region / Arena Allocation** | Bulk `O(1)` deallocation, zero per-object tracking | Safe with lifetime bounds; coarse reclamation inside long scopes | Great for frame/request/tensor scopes | Low–Medium (scoped) |
| **Copy-on-Write (COW)** | `O(1)` shares until mutated; lazy clone on `strong_count > 1` | Matches VEYXON's independent-binding model | Needs thread-safe refcounts across threads | Low–Medium |
| **Tracing GC** | Fast bump alloc, zero refcount churn | Handles arbitrary reference cycles | Stop-the-world pauses; heavier WASM/FFI story | High |
| **Hybrid (Recommended)** | Value types inline/stack; COW/RC for general collections; opt-in arenas | Deterministic cleanup + optional cycle breaker when nested/OOP arrives | Best match for beginner simplicity, games, AI tensors, and LLVM native targets | Medium |

**M6.4/M7.1 Recommendation (`OPEN`):** Adopt a **Hybrid native memory model** for `veyxon-backend-llvm` (detailed in [NATIVE_BACKEND_DESIGN.md](./NATIVE_BACKEND_DESIGN.md)): stack-allocated primitives/small value structs, **ARC + Copy-on-Write** for heap Strings/Lists/Maps (preserving VEYXON's isolated-binding semantics), cycle handling/weak refs if mutable nested objects/OOP land later, and opt-in **region/arena buffers** for AI/game workloads.

### Nested Collection Architecture Evaluation (`OPEN` — `Q-020`)
Collection nesting is supported selectively, not universally. The semantic tests accept `List<List<i32>>` (including inferred nested lists) and reject `List<Map<String, i32>>` with `S015`. Full backend parity for nested collection cases is not established by this audit. Additional nested forms or broader backend support may require:
1. Recursive `Type` / `IrType` representation (`IrType` can no longer remain a flat `Copy` enum; needs interned `TypeId` arena in `veyxon-ir`).
2. `Op::MakeMap` / nested literal lowering and deep-or-COW clone semantics in `Value::into_detached` / `detach_for_binding`.
3. `RefCell` / cycle-safety rules and multi-level type validation in `veyxon-runtime` (`matches_type`) and `veyxon-std` (`push`/`set`).

## 5. Backends & Target Platforms

| Platform | Target Path | Status |
| --- | --- | --- |
| Windows (x86_64/ARM64) | Rust CLI + Interpreter → LLVM native | `CONFIRMED` |
| Linux (x86_64/ARM64) | Rust CLI + Interpreter → LLVM native | `CONFIRMED` |
| Android | Cross-compiled native ELF executables (`--target android-arm64`, `aarch64-linux-android`, NDK r30 LTS, API 21+); APK/JNI deferred | `CONFIRMED` (`M8.9` cross-compile `PROPOSED`) |
| Web | Browser/Node WebAssembly (`wasm32-unknown-unknown`, M8.1–M8.2 & M8.6 capability host via `veyxon build --target wasm32-web`; M8.11 tensors rejected with `WASM001`) + WASI 0.2 Component Model (`wasm32-wasip2`, M8.4–M8.5 via `veyxon build --target wasm32-wasip2` + `veyxon-rt-wasi` w/ capability-scoped `fs` & `env` and M8.11 CPU tensors) | `CONFIRMED` (`wasm32-web` M8.2); `PROPOSED`/`OPEN` (`wasm32-wasip2` `P-024`/`P-025`/`P-031`, browser caps `P-026`, `Q-022`) |
| Servers, cloud, containers, IoT | Linux native / WASM | `OPEN` (future possibilities) |
| macOS, iOS | **Not supported / excluded** | `CONFIRMED` |

### Alternatives Considered & Trade-Offs
- **Native Build Details (`PROPOSED`, M7.1):** See [NATIVE_BACKEND_DESIGN.md](./NATIVE_BACKEND_DESIGN.md) for the complete LLVM vs. C/GCC vs. Cranelift evaluation, IR-to-LLVM mapping, `veyxon build` CLI specification, `veyxon-rt-native` layout, and Windows 11 toolchain plan.
- **LLVM vs Cranelift (`OPEN` detail):** LLVM offers strong peak optimization, intrinsic overflow traps, and Android NDK alignment (`veyxon-backend-llvm` primary target), while prebuilt LLVM / textual `.ll` IR + `clang`/`lld` avoids building LLVM from C++ source on low-memory machines. Keep backend trait boundaries clean if Cranelift is desired later for faster `--debug` builds.
- **Bytecode VM coexistence (`OPEN`, `Q-010`):** Retain the tree-walk interpreter (`REPL` / dynamic-partial fallback), bytecode VM (portable bytecode runtime), and LLVM native backend (`veyxon build`).

## 6. Security & Sandbox Architecture — `PROPOSED`

- **Capability-based network sandbox (`D-024` / `D-025`, implemented in M9.6.1):** Root `veyxon.toml` `[permissions.network]` (and default-deny standalone `.ve` with explicit `--allow-net[=HOSTS]` / `VEYXON_NET_ALLOW` opt-in) is validated once before execution, enforced per-execution in Interpreter/VM and embedded at startup (`@veyxon_rt_init_net_policy`) in compiled Native executables, intersected most-restrictively with `VEYXON_NET_*`, with `allow_private = false`, `allow_redirects = false`, `allow_wildcards = false`, and root-manifest dependency inheritance. See [NETWORK_RUNTIME_DESIGN.md](./NETWORK_RUNTIME_DESIGN.md).
- **Threat boundary & OS isolation:** VEYXON's manifest network policy governs VEYXON-managed APIs (`net.*`, `http.*`) only; it cannot prevent arbitrary native FFI, external linked libraries, subprocesses, or direct OS syscalls, which require OS-level sandboxing (AppContainer, seccomp-bpf/netns, SELinux, or WASI/browser host isolation).
- **Safe FFI boundary:** Native extensions/C bindings execute outside the sandbox and must be explicitly flagged and audited.
- **Package integrity:** The `veyxon pkg` prototype implements lockfiles, SHA-256 package integrity, Ed25519 registry verification, and hardened archive/cache handling. Public-registry publishing and a formal supply-chain security review are not claimed.
- **Memory safety by default:** Bounds checks, checked/explicit integer behavior (overflow policy `OPEN`), and no raw pointer arithmetic outside opt-in unsafe boundaries.
- **Non-guarantee:** Sandboxing reduces blast radius and enforces least privilege, but cannot prevent vulnerabilities inside explicitly granted permissions or application logic.

## 7. Developer Tooling Plan — `PROPOSED`

Unified under the single `veyxon` CLI to keep the UX simple:
- `veyxon repl` — Interactive session (M2)
- `veyxon run <file.ve>` — Execute script (M2)
- `veyxon check <file.ve>` — Parse & type-check without running (M3)
- `veyxon ir <file.ve>` — Lower, validate, and print typed IR (M5.1)
- `veyxon bytecode <file.ve>` — Compile and disassemble bytecode (M5.2)
- `veyxon vm <file.ve>` — Execute via the register-based bytecode VM (M5.2)
- `veyxon test <path>` — Built-in test runner (M4.2)
- `veyxon fmt` — Opinionated code formatter (M4–M5)
- `veyxon build <file.ve>` — Compile via LLVM to native executables (`--target windows-x64` / `linux-x64`) or browser/Node WebAssembly (`--target wasm32-web`, M8.1 emitting `<stem>.wasm`, `<stem>.js`, `index.html`) with `--debug` / `--release` / `--no-cache` and SHA-256 incremental caching
- `veyxon lsp` — Language Server Protocol for editor support (M8)
- `veyxon pkg` — Modular package manager with verification (M8)

## 8. AI-Assisted, Small-Team Realism

- Prefer **clear, testable Rust code** and small interfaces over clever macros or speculative frameworks.
- Maintain a **golden test suite** (input `.ve` programs → expected output or expected friendly error message) from M1 onward to prevent regressions.
- Avoid introducing heavy external dependencies (like LLVM) until the interpreter, type checker, and core spec are stable and tested.
