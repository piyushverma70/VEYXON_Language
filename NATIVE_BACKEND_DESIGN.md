# VEYXON Native Backend Architecture & Memory Model Design

**Status:** Milestone 7.1–7.6 — Architecture & Prototype Notes (`PROPOSED` / `OPEN`)  
**Labels:** `CONFIRMED` (founder-approved) | `PROPOSED` (recommended design pending approval) | `OPEN` (unresolved question requiring founder decision)

> **Scope Notice:** Milestone 7.1–7.3 established the LLVM backend (`crates/veyxon-rt-native`, `crates/veyxon-backend-llvm`), checked arithmetic, ARC+COW dynamic strings/lists/maps, and stdlib runtime. **Milestone 7.4** added DWARF v4 debug info generation (`--debug` verified with `llvm-dwarfdump` and GNU GDB `18.1` source breakpoints/stepping across multi-file builds), deterministic SHA-256 incremental caching inside `.veyxon-build/<target>/<profile>/<stem>/` (`--no-cache`, `.build.lock` concurrency guard, atomic staging), and the `--target` registry (`windows-x64` verified; `linux-x64`, `windows-arm64`, `linux-arm64` checked with actionable diagnostics). Linux `x86_64` native linking remains evaluated and deferred (no local Linux `rustup` target, glibc sysroot, or WSL installed on this Windows host). Existing `.ve` execution (`veyxon file.ve`, `veyxon run`, `veyxon vm`) remains unchanged.

---

## 1. Executive Summary & Design Goals

VEYXON's project charter confirms a hybrid execution model: Tree-walk Interpreter/REPL first (`CONFIRMED`), Native Compilation with LLVM planned (`CONFIRMED`), and WebAssembly subsequently (`CONFIRMED`), with core tooling written in Rust (`CONFIRMED`) across **Windows, Linux, Android, and Web** (excluding macOS/iOS, `CONFIRMED`).

Inspection of the current workspace (`veyxon-diag`, `veyxon-syntax`, `veyxon-sema`, `veyxon-ir`, `veyxon-vm`, `veyxon-runtime`, `veyxon-std`, `veyxon-interp`, `veyxon-cli`) confirms:
1. All 9 crates currently use Rust's standard library only (zero third-party dependencies in `Cargo.toml`).
2. `veyxon-sema` performs fixpoint call-site parameter/return inference and rejects conflicting polymorphic calls (`S014`).
3. `veyxon-ir` lowers statically resolved programs into typed CFG basic blocks (`IrProgram`, `IrFunction`, `ValueId` registers, `VarId` mutable slots), rejecting unannotated/ambiguous programs (`IR001`) rather than fabricating types.
4. `veyxon-runtime` (`M6.4`) stores `List<T>` and `Map<K, V>` in `Rc<TrackedCell<...>>` with isolated binding semantics (`into_detached()`, `O(1)` reuse when `Rc::strong_count == 1`).

**Recommended Architecture (`PROPOSED`):**
- **Primary Backend:** `crates/veyxon-backend-llvm` lowering `veyxon-ir` via **LLVM** to native object files (`.obj` / `.o`), linked against a small, modular Rust `staticlib` native runtime (`veyxon-rt-native`).
- **Native Memory Model:** **Hybrid (`PROPOSED` for `Q-007`)** — stack/register value types for primitives, **ARC + Copy-on-Write (COW)** for heap Strings/Lists/Maps preserving M6.4 isolated bindings (`P-018`), future cycle handling/weak references if cyclic objects arrive, and opt-in region/arena buffers for AI/game workloads.
- **Zero-Cost Development Reality:** Every component uses free, open-source tooling (`rustup`/Cargo, prebuilt WinLibs MinGW-w64 `gcc`/`ld` already on `F:`, and prebuilt LLVM/`lld`/`clang` binaries on `F:` without compiling LLVM from C++ source).

---

## 2. Native Compilation Pipeline — `PROPOSED`

Native compilation extends the existing validated IR pipeline without duplicating parsing or type checking:

```text
VEYXON Source (.ve)
        │
        ▼
[veyxon-syntax]   Lexer, recursive-descent AST, multi-file `use` loader
        │
        ▼
[veyxon-sema]     Scope/mutability checks, fixpoint call-site & return inference
        │
        ▼
[veyxon-ir]       Typed CFG IR lowering (`IrProgram`) + structural/type validator
        │
        ├──► [veyxon-interp]        AST interpreter & REPL (`veyxon file.ve`, `veyxon run`, `veyxon repl`)
        ├──► [veyxon-vm]            Register bytecode VM (`veyxon vm`, `veyxon bytecode`)
        ▼
[veyxon-backend-llvm]               LLVM IR emission, target optimization passes, object emission
        │
        ▼
Object Files (.obj / .o)  +  [veyxon-rt-native] (modular static runtime libraries)
        │
        ▼
Native Linker (`lld` / MinGW `ld` / `gcc` / system `cc`)
        │
        ▼
Native Executable (.exe on Windows, ELF binary on Linux)
```

- **Shared Frontend Guarantee:** Syntax, static type errors (`S001`–`S018`), and IR validation (`IR001`–`IR106`) remain identical across Interpreter, Bytecode VM, and Native builds.

---

## 3. Native Backend Comparison & Selection

| Criterion | LLVM Backend *(Recommended)* | C Codegen + GCC/MinGW | Cranelift Backend |
| --- | --- | --- | --- |
| **Peak Code Performance** | Highest; mature loop vectorization, inlining, LTO, SIMD, PGO | High (`-O3`), but constrained by C ABI aliasing/UB avoidance rules | Good (~15–30% slower peak than LLVM on heavy loops/SIMD) |
| **Compile Speed** | Moderate–slow in `--release`; acceptable with `-O0`/`-O1` in `--debug` | Slowest (`parse C` + `cc1` + `as` extra pass per build) | Very fast (designed for JIT / fast debug builds) |
| **Debug Info & Diagnostics** | First-class DWARF (Linux/Android) & CodeView/PDB (Windows) | `#line` directives map back coarsely; debugging C macros is noisy | Improving DWARF support; weaker Windows PDB maturity |
| **Target Coverage** | Windows (`x86_64`, `aarch64`), Linux (`x86_64`, `aarch64`), **Android NDK**, **WASM** | Windows (MinGW), Linux, Android (via NDK `clang` instead of GCC anyway) | `x86_64`, `aarch64`, WASM; weaker Windows/Android NDK packaging |
| **Runtime Error Handling** | Direct intrinsics (`llvm.sadd.with.overflow`) emit tight conditional traps | Must emulate overflow safely without signed C UB (`__builtin_*_overflow`) | Manual overflow checks in CLIF |
| **Implementation Complexity** | Medium–high (`llvm-sys`/`inkwell` OR textual `.ll` IR + `clang`/`llc`) | Lowest initial prototype, high long-term pain (C UB, stack walking, async/closures) | Medium (pure Rust `cranelift-*` crates, zero C++ toolchain install) |
| **Toolchain Weight** | Heavy if built from source; manageable with a prebuilt LLVM / `clang` binary | Lightest now (`gcc 16.2.0` in a local MinGW-w64 toolchain) | Pure Cargo crate (`cargo build` takes modest RAM/disk) |

### Decision Proposal
1. **Primary Backend (`PROPOSED`):** **LLVM (`crates/veyxon-backend-llvm`)** — directly fulfills `ARCHITECTURE.md` / `D-011`, gives intrinsic signed-overflow traps without C undefined behavior, first-class SIMD/vectorization for AI/game goals, Android NDK alignment, and Windows/Linux native parity.
2. **Pragmatic Toolchain Binding Strategy for M7.2 (`PROPOSED`):** Avoid compiling LLVM from C++ source on Windows machines. Evaluate two zero-cost LLVM integration paths in M7.2:
   - **Option A (Prebuilt LLVM + `inkwell`/`llvm-sys`):** Link against an official prebuilt LLVM binary archive placed in a local tool directory on `PATH`.
   - **Option B (Typed `.ll` LLVM IR emitter + `clang`/`llc` on `F:`):** Emit verified textual LLVM IR directly from `veyxon-backend-llvm` (zero C++ FFI build fragility in Cargo!) and invoke prebuilt `clang`/`llc`/`lld` on `F:` until an `inkwell` direct-API pass is warranted.
   Option B decouples Cargo builds cleanly during early compiler bring-up while still targeting real LLVM IR/passes; migrating to in-process `inkwell` later keeps the exact same lowering design.
3. **Future Fast-Dev Option (`OPEN` — `Q-013`):** Keep backend crate boundaries abstract behind an `IrProgram` backend trait so **Cranelift** can optionally be added later for fast `--debug` builds if LLVM `--debug` compile times bottleneck developer iteration.

---

## 4. `crates/veyxon-backend-llvm` Detailed Architecture — `PROPOSED`

### 4.1 Mapping `veyxon-ir` (`IrProgram`) to LLVM IR

Current `crates/veyxon-ir/src/ir.rs` constructs map cleanly to LLVM IR because `IrInstKind` separates single-definition `ValueId` expressions from mutable local `VarId` slots (`DeclVar`/`LoadVar`/`StoreVar`):

| VEYXON IR Construct | LLVM IR Representation | Notes |
| --- | --- | --- |
| `IrType::I32` | `i32` | Signed 32-bit integer (`D-017`) |
| `IrType::F64` | `double` | IEEE-754 64-bit float |
| `IrType::Bool` | `i1` | Extended to `i8` across C FFI boundaries (`veyxon_rt_*`) |
| `IrType::Unit` | `void` (returns) / zero-sized omit | Statements/Unit returns compile to `ret void` |
| `IrType::String` | `%VeyxonString*` (opaque `ptr`) | Pointer to heap RC UTF-8 string (or SSO struct `{ptr, len_cap}`) |
| `IrType::List(elem)` | `%VeyxonList*` (`ptr`) | Opaque handle to type-tagged native `VeyxonList` |
| `IrType::Map(k, v)` | `%VeyxonMap*` (`ptr`) | Opaque handle to native `VeyxonMap` (`k`, `v` tags) |
| `VarId` (`IrVarInfo`) | `alloca` in entry block | Emit `store` on `DeclVar`/`StoreVar`, `load` on `LoadVar`; LLVM `mem2reg` promotes non-escaped locals to SSA registers automatically |
| `ValueId` | Named/numbered LLVM SSA `%vN` | Defined once per instruction (`IR101` invariant) |
| `IrFunction` | `define internal` / `define @vy_fn_<name>` | Entry `__main` wrapped by C `main(i32 argc, ptr argv)` startup stub calling `veyxon_rt_init` / `__veyxon_main` / `veyxon_rt_shutdown` |
| `IrBasicBlock` | LLVM basic block `bbN:` | 1-to-1 correspondence; `entry` block runs all `VarId` `alloca`s |
| `IrTerminator::Jump` | `br label %bbN` | Direct unconditional branch |
| `IrTerminator::Branch` | `br i1 %cond, label %then, label %else` | Direct conditional branch (short-circuit `and`/`or`, `if`/`else if`, `while`, `for`, `repeat`) |
| `IrTerminator::Return` | Retain/release cleanup + `ret <ty> %v` | Releases owned frame collection handles before `ret` (except moved return value!) |

### 4.2 Arithmetic, Overflow & Boolean Operations
To preserve strict parity with `veyxon-interp` and `veyxon-vm` (`P-008`, `R005`, `R006`):
- **Checked `i32` `+`, `-`, `*`:** Lower via `@llvm.sadd.with.overflow.i32`, `@llvm.ssub.with.overflow.i32`, `@llvm.smul.with.overflow.i32`. If overflow bit `== 1`, branch to a cold `trap_overflow` block calling `veyxon_rt_trap_overflow(file, line, col)` with `cold`/`noreturn` attributes so normal fast paths stay branch-predicted.
- **Checked `i32` `/` and `%`:** Emit explicit zero check (`icmp eq i32 %r, 0`) and `INT32_MIN / -1` overflow check before `sdiv`/`srem`, trapping with `R006`/`R005` on failure.
- **Unary `Neg` on `i32`:** Check `icmp eq i32 %x, -2147483648` -> trap `R005`, else `sub i32 0, %x`.
- **Float `f64` `/`, `%`, `cmp`:** Check `fcmp oeq double %r, 0.0` for `R006`; emit `fadd`/`fsub`/`fmul`/`fdiv`/`frem` and `fcmp olt/ole/ogt/oge/oeq/one`. Note: IEEE `0.0` checks match `Interpreter`/`Vm` (`b == 0.0`).
- **String `+`:** Lower directly to runtime helper `veyxon_rt_str_concat(ptr a, ptr b) -> ptr`.
- **Boolean & comparisons:** `i1` comparisons (`icmp`/`fcmp`), `xor i1 %x, true` for `not`; short-circuit `and`/`or` are already lowered into CFG branches by `veyxon-ir`.
- **List/Map `==` / `!=`:** Lower to `veyxon_rt_list_eq(ptr a, ptr b, i8 elem_tag)` / `veyxon_rt_map_eq(ptr a, ptr b, i8 k_tag, i8 v_tag)`.

### 4.3 Collections, Interpolation, Standard Library & Functions
- **`MakeList` / `IndexGet` / `IndexSet` / `ListLen`:** Lower to specialized C-ABI runtime helpers carrying compile-time element kind tags (`ElemTag::I32/F64/String/Bool`) so primitive lists avoid boxing overhead (`Vec<i32>`, `Vec<f64>`, `Vec<u8>`) or store unboxed 64-bit slots without runtime type-name strings!
- **`MakeMap` & `StdCall` (`list.*`, `map.*`, `math.*`, `string.*`, `time.*`):**
  - Simple `math.*` primitives (`abs`, `min`, `max`, `sqrt`) can lower directly to LLVM intrinsics (`@llvm.fabs.f64`, `@llvm.sqrt.f64`, branchless `select`) with domain checks (`sqrt` < 0 -> `R005`).
  - `list.*`, `map.*`, `string.*`, `time.now()`, `Show`, and `Interpolate` lower to modular C-ABI calls in `veyxon-rt-native`.
- **Calling Conventions:** Internal VEYXON functions use standard target C calling convention initially (moving to `fastcc` for non-exported helpers if helpful), enabling straightforward debugging and FFI interop.

### 4.4 Debug Info, Error Handling & Object/Linker Output
- **Debug Info (`--debug`):** Emit LLVM `DIFile`, `DISubprogram`, `DILocalVariable`, and `!dbg` `!DILocation(line, column)` attached from `IrInst.span` / `IrFunction.span` — emitting DWARF on Linux and PDB/CodeView on Windows (`lld-link` / clang).
- **Runtime Errors:** Fatal runtime diagnostics (`R005` overflow, `R006` div/zero, `R010` contained internal panic, `R013` list OOB, `R016` missing map key, `R031` allocation/shape/budget limit, `R035` null required handle) invoke `veyxon_rt_panic(code, file_ptr, file_len, line, col, msg_ptr, msg_len)`, formatting structured diagnostics matching `veyxon-diag` and exiting non-zero cleanly after freeing arena/process handles as needed (`Result<T, E>` recoverable errors remain `OPEN` under `Q-005`). M9.2 makes user-size-driven string/list/map/handle buffers fallible where practical; remaining infallible allocation boundaries are documented honestly in [TENSOR_FOUNDATION_DESIGN.md](./TENSOR_FOUNDATION_DESIGN.md) Section 6.
- **Object Generation & Linking:** Compile LLVM module to `.obj` (Windows COFF) or `.o` (Linux ELF), then invoke platform linker (`lld` / MinGW `gcc`) with `veyxon-rt-native` static archives.

### 4.5 Required `veyxon-ir` Extensions Before Native Codegen (Audit Findings)
Inspection of `ir.rs` and `lower.rs` identifies four concrete IR additions needed before M7.2 codegen:
1. **Multi-file source table (`FileId` -> file path):** Currently `IrProgram` stores only `entry_file: String`, losing module filenames when functions imported via `use "mod.ve"` raise runtime diagnostics. Attach `FileId(u32)` to `IrFunction`/`IrInst` for accurate native error messages and DWARF/CodeView file records.
2. **Literal pool / constant string interning metadata:** Explicit module-level string table in `IrProgram` simplifies global read-only `.rodata` / `.rdata` constant generation in LLVM IR.
3. **Explicit element/key-value tags on `StdCall` collection ops:** Currently `list.push`, `map.set`, `map.get`, etc., do not store the resolved `IrElemType`/`IrMapKeyType` directly on `IrInstKind::StdCall`; carrying resolved argument/collection type metadata on `StdCall` lets native codegen select monomorphized unboxed helpers without re-deriving types.
4. **Drop/lifetime cleanup hooks or frame scope boundaries:** Explicit variable scope end or block-drop metadata simplifies emitting `veyxon_rt_release` calls for owned strings, lists, and maps at block exits and before `Return` / loop `break`/`continue`.

---

## 5. Memory Management Architecture (`Q-007` Evaluation & Proposal)

### Strategy Evaluation

| Strategy | Runtime Cost & Overhead | Safety & Cycles | Complexity | Native & Concurrency Fit |
| --- | --- | --- | --- | --- |
| **A. Reference Counting (`RC`/`ARC`)** | Deterministic deallocation at `refcount == 0`; atomic inc/dec overhead for `ARC` (~1–3 ns/touch) | Leaks self-referential cycles unless paired with weak refs or cycle collector; zero stop-the-world pauses | Medium (compiler emits retain/release pairs + unwind drops) | Excellent for CLI/desktop/C FFI/LLVM; predictable frame times |
| **B. Ownership & Borrow Checking** | Zero runtime tracking overhead on stack/moves | Compile-time prevention of aliasing mutations & dangling refs; still no free cycles without `Rc` | Very High — steep beginner barrier, conflicts with English-like simplicity (`D-001`) | Best theoretical speed and data-race safety, high UX friction |
| **C. Copy-on-Write (`COW`)** | `O(1)` assignment/parameter sharing; clones buffer lazily **only** if mutated while `refcount > 1` | Matches VEYXON's independent-binding model (`P-018`) completely; avoids unnecessary clones on read-heavy code | Low–Medium (check `strong_count > 1` before in-place mutation) | Ideal with `ARC` across single/multi-threaded immutable shares |
| **D. Region / Arena Allocation** | Fast bump allocation + bulk `O(1)` reset; no per-object free cost | Safe while bounded to frame/tensor lifetime; cannot retain pointers escaping arena | Low–Medium for scoped blocks / explicit arenas | Critical for AI tensor scratchpads, compilers, & per-frame game loops |

### Recommended Native Memory Model (`PROPOSED` for `Q-007`)
Adopt a **Hybrid Memory Model** that scales smoothly from beginner scripts to native AI/game code while preserving M6.4 semantics (`P-018`):
1. **Primitives & small value types (`i32`, `f64`, `Bool`):** Stack/register values passed by value (zero heap allocation, zero RC traffic).
2. **Default Automatic Heap Management (`ARC + Copy-on-Write`):**
   - `String`, `List<T>`, and `Map<K, V>` live on the heap with a compact atomic reference-count header (`u64` / `AtomicUsize` for future multi-thread safety, optionally non-atomic fast path for single-threaded executables).
   - Variable copies (`b = a`), assignments, and function calls increment the refcount in `O(1)` (`retain`) rather than eagerly copying elements!
   - **Independent Bindings via COW:** Mutating operations (`xs[i] = v`, `list.push/pop/remove`, `map.set/remove`) inspect the refcount: if `count == 1`, mutate in place in `O(1)`; if `count > 1`, clone into a fresh `count == 1` buffer and decrement the old refcount! (Matches `Interpreter`/`VM` behavior identically — fixing M6.4's eager copy on aliased `var b = a` for read-only shares!)
   - **Static Elision:** Compiler drop/move analysis (`StoreSlot { take: true }` equivalent in LLVM lowering) transfers unique temporaries without `retain`/`release` churn.
3. **Future Cycle Handling & Advanced Control (`OPEN`):**
   - Today (`M6.4`), reference cycles cannot exist because nested/recursive heap objects are unsupported (`S015`). When structs/classes/nested collections are added, pair `ARC` with explicit `weak` references and/or an optional backup trial-deletion cycle collector.
   - Later milestones can expose opt-in **region/arena allocators** and explicit `@unsafe` / FFI buffers for AI/game developers without complicating default user code.
4. **Honest Safety Boundary:** This design guarantees absence of use-after-free and buffer overflows in safe VEYXON code **only when every compiler retain/release pair, bounds check, and runtime FFI boundary is verified and tested**; it does **not** claim compile-time Rust borrow-checker guarantees until/unless such static lifetime checks exist.

---

## 6. Native Runtime (`veyxon-rt-native`) Design — `PROPOSED`

Implement `crates/veyxon-rt-native` as a lightweight Rust crate compiled as a `staticlib` (`extern "C"` ABI), split into modular feature-gated components so small binaries stay small:

| Component | Compilation Strategy | Design Details |
| --- | --- | --- |
| **Primitives, Arithmetic, Control Flow** | **Compiled directly into LLVM IR** | Native CPU instructions + cold overflow trap branches; zero runtime call overhead |
| **Memory Allocator Hooks** | **Always linked (core runtime)** | Thin wrappers over system allocator (`malloc`/`realloc`/`free` / Rust `alloc`), `veyxon_rt_alloc`/`retain`/`release` |
| **Strings (`%VeyxonString*`)** | **Core runtime (`libveyxon_rt_core.a`)** | Immutable UTF-8 length-prefixed buffer with ARC header; `veyxon_rt_str_concat`, `veyxon_rt_str_eq`, `veyxon_rt_str_fmt_i32/f64/bool`, `string.*` |
| **Lists (`%VeyxonList*`)** | **Linked on use (`collections` module)** | Unboxed typed backing buffer (`{ arc_len_cap_ptr, elem_tag }`), COW detach on `push`/`pop`/`remove`/`set_idx`, bounds trap (`R013`) |
| **Maps (`%VeyxonMap*`)** | **Linked on use (`collections` module)** | Deterministic sorted-key storage (`BTreeMap` in Rust staticlib or sorted open-addressed/B-tree C struct) matching VM order (`keys`/`values`) + COW detach, `R016` panic on missing `get` |
| **Core I/O & Traps** | **Core runtime** | `veyxon_rt_show_*` (buffered stdout), `veyxon_rt_panic` (formatted diagnostic to stderr + `exit(1)`), `veyxon_rt_time_now` |
| **Optional Modules (`fs`, `net`, `crypto`, `async`)** | **Modular static libraries linked only when imported** | Keeps `hello.ve` executable free of TLS/socket/async runtime bloat; enforces capability/sandbox checks (`P-006`) before OS syscalls |

- **Executable Size Optimization:** Enable `-ffunction-sections` / `-fdata-sections` + linker `--gc-sections` (Linux) / `/OPT:REF` (Windows LLD) and ThinLTO so unused runtime functions are stripped cleanly.

---

## 7. Target Platform & Cross-Compilation Strategy — `PROPOSED`

| Platform | Target Triple | Tier / Status | Architecture / ABI / Obj / Linker / CRT Path |
| --- | --- | --- | --- |
| **Windows x86-64** | `x86_64-pc-windows-gnu` | **Verified** (M7.2–M7.5) | `x86_64`, `gnu`, `COFF` (`.obj`/`.exe`), `DWARF4`, MinGW-w64 `gcc` + `libveyxon_rt_native.a` (`-lkernel32 -lntdll -luserenv -lws2_32 -ldbghelp -lsynchronization`) |
| **Linux x86-64** | `x86_64-unknown-linux-gnu` | **Verified** (M7.5 CI run `49721830834`) | `x86_64`, `gnu`, `ELF` (`.o`, PIC `-relocation-model=pic`), `DWARF4` (`@llvm.dbg.declare`), GNU `gcc` `13.3.0` + glibc + `libveyxon_rt_native.a` (`-lm -lpthread -ldl`), verified on `ubuntu-24.04` (`.github/workflows/linux-native.yml`) |
| **Windows ARM64** | `aarch64-pc-windows-gnullvm` | **Experimental / Planned** | `aarch64`, `gnullvm`, `COFF`, LLVM `llc -mtriple=aarch64-pc-windows-gnullvm`, needs ARM64 LLVM-MinGW `clang`/`lld` + Windows ARM64 SDK/sysroot + `veyxon-rt-native` built for `aarch64-pc-windows-gnullvm` (or MSVC ABI `aarch64-pc-windows-msvc` w/ CodeView + `lld-link`) |
| **Linux ARM64** | `aarch64-unknown-linux-gnu` | **Experimental / Planned** | `aarch64`, `gnu`, `ELF` (PIC), `DWARF4`, needs `aarch64-linux-gnu-gcc` or native `ubuntu-24.04-arm` runner + glibc `crt1.o`/`libc.so.6` sysroot + `libveyxon_rt_native.a` for `aarch64-unknown-linux-gnu` |
| **Android ARM64** | `aarch64-linux-android` | **Cross-Compile Prototype** (M8.9) | `aarch64`, `android` (NDK r30 LTS, API 21+ via `--android-api`), `ELF` (PIC/PIE, `/system/bin/linker64`), Android NDK `clang` + Bionic (`libc.so`/`libm.so`/`libdl.so`), `aarch64-linux-android` Cargo target for `veyxon-rt-native` (see [ANDROID_BACKEND_DESIGN.md](./ANDROID_BACKEND_DESIGN.md)); `.so` JNI bridge / APK packaging deferred |
| **WebAssembly (Browser / Node)** | `wasm32-unknown-unknown` | **Verified Prototype** (M8.1) | `wasm32`, `unknown`, `WASM` (`.o`/`.wasm`), LLVM `llc -mtriple=wasm32-unknown-unknown` + `wasm-ld --no-entry --export=vy_main --export-memory` (`veyxon-backend-wasm` w/ `"veyxon"` host imports, UTF-8 linear-memory bump arena, `<stem>.js` + `index.html`); **separate from deferred `wasm32-wasi`** |
| **WebAssembly (WASI)** | `wasm32-wasip1` | **Planned (`WASM005`)** | System/CLI WebAssembly via WASI host interfaces (not mixed with browser `wasm32-unknown-unknown` imports) |
| **macOS & iOS** | — | **Excluded (`CONFIRMED`)** | **Not target platforms** (`D-009`) |

**Honest Platform Constraint:** Cross-platform executables require the target's C runtime/linker/sysroot (`windows-x64` verifies native Windows PE/COFF executables locally; `.github/workflows/linux-native.yml` on `ubuntu-24.04` verifies Linux ELF executables without requiring WSL on the Windows workstation). Experimental and planned ARM64/Android targets remain blocked with `LLVM005` diagnostics until compiled, linked, and executed end-to-end on real targets.

---

## 8. `veyxon build` CLI & Build System Design — `PROPOSED`

Future CLI interface integrating with existing `veyxon` subcommands:

| Command | Behavior |
| --- | --- |
| `veyxon build hello.ve` | Compiles `hello.ve` (and `use`d modules) with default **`--debug`** profile, emitting `./hello.exe` (Windows) |
| `veyxon build hello.ve --release` | Compiles with `-O2`, `-function-sections -data-sections`, `-Wl,--gc-sections -s` (stripped, no DWARF) |
| `veyxon build hello.ve --debug` | Compiles unoptimized (`-O0`) with DWARF v4 debug info (`!DICompileUnit`, `!DIFile`, `!DISubprogram`, `#dbg_declare`, `!DILocation`) and preserves debug sections |
| `veyxon build hello.ve --target <id>` | Selects registered native or WASM target (`windows-x64`, `linux-x64`, `wasm32-web`, planned `wasm32-wasi`/`*-arm64`; `wasm32-web` emits `<stem>.wasm`, `<stem>.js`, `index.html` under `.veyxon-build/wasm-web/<profile>/`) |
| `veyxon build hello.ve --no-cache` | Bypasses incremental cache lookup and performs a clean rebuild |

### Pipeline Details
- **Incremental Content-Based Cache (`PROPOSED`, M7.4):**
  - Cache directory layout: `.veyxon-build/<target>/<profile>/<stem>/` containing `<stem>.ll`, `<stem>.bc`, `<stem>.opt.bc`, `<stem>.obj`, `<stem>.cached.<ext>`, `cache.manifest`, and `.build.lock`.
  - Pure-Rust FIPS 180-4 SHA-256 fingerprint (`CacheFingerprint`) hashes compiler version, cache ABI tag, target ID/triple, profile/optimization/debug flags, LLVM version, GCC linker version, native runtime archive (`libveyxon_rt_native.a`) SHA-256, and sorted path+content hashes of the entry file and every transitively imported `.ve` module.
  - On build miss or `--no-cache`, all stages write into `.stage.<pid>.<ns>` and commit artifacts atomically (`cache.manifest` written last) under `.build.lock`, so failed builds never corrupt previous valid cache entries or output executables; corrupted manifests or checksum-mismatched artifacts are detected automatically and rebuilt.
- **Debug Information Strategy (`--debug` vs `--release`):**
  - `x86_64-pc-windows-gnu` (and future GNU targets) emit **DWARF v4** (`Dwarf Version 4`) without stripping sections in `--debug`, verified with `llvm-readobj --sections`, `llvm-dwarfdump --debug-line --debug-info`, `objdump -h`, and GNU `gdb 18.1`. **CodeView** is reserved exclusively for a future `windows-msvc` target and is not mixed with GNU DWARF builds.
- **Build Reproducibility Finding:** `.ll` IR text, `.bc` bitcode, and `.opt.bc` optimized bitcode are verified byte-for-byte deterministic (`sha256` identical across clean rebuilds). COFF `.obj` and PE `.exe` binaries currently embed Windows `TimeDateStamp` headers by default, so `.obj`/`.exe` bytes are not promised bit-identical across timestamps.
- **Static vs. Dynamic Linking (`PROPOSED`):** Statically links `veyxon-rt-native` (`libveyxon_rt_native.a`) into every native binary; links OS system libraries (`kernel32`/`ntdll`/`userenv`/`ws2_32`/`dbghelp`/`synchronization` on Windows GNU, `-lm -lpthread -ldl` on Linux ELF) via the target C linker driver (`gcc`/`cc`/`clang`) and preserves Unix `+x` file permissions atomically (`copy_executable_atomic`).

---

## 9. Performance & Quality Verification Strategy — `PROPOSED`

All performance claims require **reproducible measured benchmarks** after implementation (see [benchmarks/PERFORMANCE_REPORT.md](./benchmarks/PERFORMANCE_REPORT.md) for M7.6 measured Windows/Linux results, `--bench-timing` instrumentation, `run_bench.ps1` / `run_bench.sh`, and heavy native workloads). The harness (`benchmarks/`) compares four execution engines on identical algorithms:
- `Interpreter` (`veyxon run` / `veyxon file.ve`)
- `Bytecode VM` (`veyxon vm`)
- `Native LLVM` (`veyxon build --release`)
- `Reference Rust / C` (`rustc -O` / `gcc -O3` baseline)

### Representative Benchmark Workloads
1. **Arithmetic & tight loops:** Fibonacci (recursive & iterative), prime sieve / nested `for i in 1..N`, checked overflow overhead checks.
2. **Function call overhead:** Mutual/deep recursion and tight leaf calls (`add`/`mul`).
3. **List operations:** `list.push`, `list.pop`, `xs[i]` sequential scan, COW copy-and-mutate vs. read-only sharing.
4. **Map operations:** 10k–100k `map.set`, `map.get`, `map.contains`, `map.keys` deterministic sorting overhead.
5. **String processing:** Interpolation loops, `upper`/`lower`/`contains`, repeated concatenation.
6. **Memory-intensive workloads:** Churn of short-lived collections + large collection lifetimes (`Live RSS`, peak memory, zero leak verification).

**Quality Gates:**
- Every native binary must produce **byte-identical stdout and matching error codes** to `veyxon-interp` and `veyxon-vm` across the parity suite (`parity_tests`).
- CI / local verification runs Valgrind / AddressSanitizer (Linux) or Windows Heap Checks / runtime leak counters (`MemoryStats` parity) on `veyxon-rt-native` to validate ARC balance (zero double-frees or leaks).

---

## 10. Technical Decisions Ledger Alignment

| Open Question | Milestone 7.1 Proposal Summary | Current Status |
| --- | --- | --- |
| **Q-007** *(Memory Strategy)* | **Hybrid Model:** Stack primitives + **ARC with Copy-on-Write** for heap Strings/Lists/Maps (preserving M6.4 isolated bindings), optional cycle handling later, and future opt-in arenas (`P-019`). | `OPEN` *(Awaiting founder approval)* |
| **Q-010** *(VM + LLVM Coexistence)* | **Keep Interpreter + Bytecode VM + LLVM:** Interpreter/`repl` for instant script startup & unannotated dynamic/partial code; VM for portable sandboxed bytecode; LLVM for native performance binaries (`P-019`). | `OPEN` *(Awaiting founder approval)* |
| **Q-013** *(Backend: LLVM vs Cranelift)* | **LLVM primary**, abstract backend trait cleanly so optional Cranelift fast `--debug` backend can be evaluated later without coupling `veyxon-ir`. | `OPEN` *(Awaiting founder approval)* |
| **Q-019** *(IR Extensions)* | Keep mutable `VarId` local slots (`alloca` + LLVM `mem2reg`) rather than premature SSA `Phi` rewrite; add `FileId` provenance, string pool metadata, and resolved `StdCall` element/key tags before M7.2 codegen. | `OPEN` *(Awaiting founder approval)* |
| **Q-020** *(Collection Semantics)* | Transition native runtime from eager clone-on-bind to **ARC + Copy-on-Write** while maintaining identical isolated-binding semantics (`P-018`); defer nested collections until recursive `IrType` arena lands. | `OPEN` *(Awaiting founder approval)* |

---

## 11. Dependencies, Risks & Low-Resource Validation

### Low-Resource Hardware Feasibility (`Windows 11 x86-64, Open-Source Toolchain`)
- **Feasible with zero paid dependencies:** All required tools (Rust/Cargo, WinLibs MinGW-w64 `gcc`, LLVM/Clang/LLD) are free open-source distributions.
- **Constraint on low-memory machines:** Do **not** compile LLVM from C++ source locally (source builds consume significant disk and RAM). Use **official prebuilt LLVM windows-x64 archives** from a local tool directory or `PATH`, or emit LLVM `.ll` IR directly and invoke prebuilt `clang`/`llc`/`lld` binaries.

### Key Risks & Mitigations
1. **LLVM FFI / `llvm-sys` Windows build friction:** *Mitigation:* Prototype `.ll` IR emission + `llc`/`clang` CLI invocation first (zero C++ crate compilation issues), optionally wrapping `inkwell` behind a clean internal interface once stable.
2. **ARC retain/release imbalances on early `return`, `break`, or panic:** *Mitigation:* Implement explicit scope cleanup tables during LLVM lowering and test every branch/loop/early-return/trap path against leak counters & ASan.
3. **`i32` overflow traps hurting hot-loop performance:** *Mitigation:* Emit `@llvm.sadd.with.overflow` with cold trap blocks so LLVM vectorizes/hoists bounds and overflow checks cleanly across loops.
4. **Rust runtime binary bloat:** *Mitigation:* Split `veyxon-rt-native` into minimal `core` vs. `collections` vs. future `net`/`fs` archives with function sections + linker GC.

---

## 12. Phased Implementation Sequence & M7.4 Benchmark Snapshot

| Sub-Milestone | Scope & Status |
| --- | --- |
| **M7.2 — Minimal Native Backend Foundation (`x86_64-pc-windows-gnu`)** | **Implemented prototype:** Installed prebuilt official LLVM `23.1.7` (local tool directory, SHA-256 verified); created `veyxon-rt-native` (`staticlib`) and `veyxon-backend-llvm` (textual `.ll` → `llvm-as` → `opt -O0/-O2` → `llc -filetype=obj` → MinGW `gcc`, `.veyxon-build/` artifacts); wired `veyxon build [--debug\|--release]`; verified Interpreter/VM/Native parity on primitives, checked arithmetic, functions/recursion, `if`/`else if`/`else`, loops, and string literals/equality. |
| **M7.3 — Strings, Collections (`List<T>`, `Map<K, V>`), Stdlib & ARC+COW** | **Implemented on Windows x86-64:** Added `StdCall.arg_types` + `mut_var` and `IrInstKind::dest_and_type()` in `veyxon-ir`; built immortal/ARC `VeyxonStrObj` strings & builder, unboxed COW `ListStorage`, deterministic `BTreeMap` COW `MapStorage`, all `math.*`/`string.*`/`list.*`/`map.*`/`time.now` helpers, `catch_unwind` FFI guards, and `veyxon_rt_live_allocs() == 0` verification in `veyxon-rt-native` + `veyxon-backend-llvm`. Reproducible `--debug`/`--release` parity across all 14 workspace examples (`hello_native`, `bench_compute`, `collections_native`, `modules/main`, etc.). Known edge limitations: `f64` NaN equality uses IEEE `fcmp oeq` in native vs `veyxon-runtime` bitwise equality edge cases; `veyxon test` remains VM/Interpreter-only (`assert`/`assert_eq`). |
| **M7.4 — Debug Info, Build Caching & Target Registry** | **Implemented on Windows x86-64:** Added `LoadedProject.func_files` / `IrProgram.func_files` multi-file provenance, DWARF v4 debug emission (`--debug`) verified via `llvm-dwarfdump` + `llvm-readobj` + GNU `gdb 18.1` (`break` + `print` + `step` across imported files), pure-Rust SHA-256 cache (`--no-cache`, `.build.lock`, atomic staging, corruption/failure isolation), and initial target registry. |
| **M7.5 — Linux x64 Support & ARM64/Android Evaluation** | **Verified on Windows x64 & Ubuntu 24.04 CI (`49721830834`):** Full target descriptors (`arch`, `abi`, `ELF`/`COFF`, PIC, OS system libs, `host_default()`, `android-arm64`), Unix `+x` cache materialization, `@llvm.dbg.declare` compatibility (LLVM 18 & 23), `benchmarks/run_bench.sh`, `.github/workflows/linux-native.yml`, and ARM64/Android NDK evaluation. Both Windows (86/86) and Linux (86/86) test suites pass; Linux ELF PIE binaries (`hello_native` 340,992 B, `bench_compute` 340,992 B, `collections_native` 402,456 B) execute cleanly with `libm.so.6`, `libgcc_s.so.1`, `libc.so.6`. |

### Verified Linux Benchmark Snapshot (`ubuntu-24.04`, run `49721830834`, 5 runs each)
- **Toolchain:** Rust `1.100.1`, Ubuntu LLVM `18.1.3`, GCC `13.3.0`, GDB `15.1`
- **Compilation & Cache:** `--debug` cold `387.92 ms` → cached `148.18 ms`; `--release` cold `225.17 ms` → cached `116.11 ms`
- **Binary Sizes (stripped ELF PIE vs debug ELF):** `hello_native` `340,992 B` / `5,497,856 B`; `bench_compute` `340,992 B` / `5,484,280 B`; `collections_native` `402,456 B` / `5,498,168 B`
- **Execution (`bench_compute` `for 1..20000` + `fib(20)`):** Interpreter `avg=31.38 ms` (`med=31.30 ms`), Bytecode VM `avg=10.60 ms` (`med=10.61 ms`), Native `--debug` `avg=1.09 ms` (`med=1.03 ms`), Native `--release` `avg=0.99 ms` (`med=0.93 ms`, `min=0.89 ms`)
- **Execution (`hello_native` / `collections_native`):** Native `--release` `avg=0.89 ms` (`min=0.77 ms`)

### Reproducible M7.4 Benchmark Snapshot (`benchmarks/run_bench.ps1 -Runs 5`)
- **Hardware / Host:** Windows 11 x86-64, LLVM `23.1.7` + WinLibs MinGW-w64 `gcc 16.2.0` (`-O0` DWARF v4 debug vs `-O2 -function-sections -data-sections -Wl,--gc-sections -s` release).
- **Compilation & Cache Benchmarks:**
  - `hello_native.ve` (`--debug`): cold `839.80 ms` vs. cached hit `140.11 ms` (**6.0x faster**)
  - `hello_native.ve` (`--release`): cold `517.20 ms` vs. cached hit `106.03 ms` (**4.9x faster**)
  - `examples/modules/main.ve` (`--release`): first build `479.46 ms`, cached hit `97.24 ms` (**4.9x faster**), rebuild after entry edit `455.55 ms`, rebuild after imported `math_utils.ve` edit `480.98 ms`
- **Binary Sizes:**
  - `hello_native.ve`: `--debug` `5,201,527 bytes`; `--release` `963,584 bytes`
  - `bench_compute.ve`: `--debug` `5,190,124 bytes`; `--release` `953,344 bytes`
  - `collections_native.ve`: `--debug` `5,203,081 bytes`; `--release` `964,608 bytes`
- **Runtime Benchmarks (5 runs each, separate from compile time):**
  - **`hello_native.ve` (startup + 3 `show`s):** Interpreter `avg=24.97 ms` (`min=15.06 ms`), Bytecode VM `avg=17.46 ms` (`min=14.43 ms`), Native `--debug` `avg=42.83 ms` (`min=15.82 ms`), Native `--release` `avg=31.13 ms` (`min=15.13 ms`).
  - **`bench_compute.ve` (`for 1..20000` + `fib(20)`, output `[954114, 6765]`):** Interpreter `avg=77.70 ms` (`min=72.85 ms`, `peak_ws=4,975.2 KB`), Bytecode VM `avg=31.39 ms` (`min=30.06 ms`, `peak_ws=4,975.2 KB`), Native `--debug` `avg=40.21 ms` (`min=12.19 ms`, `peak_ws=2,471.2 KB`), Native `--release` `avg=27.65 ms` (`min=15.23 ms`, `peak_ws=3,064.0 KB`).
  - **`collections_native.ve` (string interp/concat, `List<i32>`, `Map<String, i32>`, `string.*`, `list.*`, `map.*`, `math.*`):** Interpreter `avg=15.46 ms` (`min=14.41 ms`, `peak_ws=3,298.4 KB`), Bytecode VM `avg=21.58 ms` (`min=14.61 ms`, `peak_ws=3,744.0 KB`), Native `--debug` `avg=40.23 ms` (`min=14.74 ms`, `peak_ws=3,056.8 KB`), Native `--release` `avg=34.03 ms` (`min=14.98 ms`, `peak_ws=3,010.4 KB`). *(Short process runs remain dominated by Windows process spawn overhead; longer native-only compute/collection benchmarks belong in M7.5.)*

---

## 13. WebAssembly Target (`wasm32-web` / M8.1 Prototype — `PROPOSED`)

- **Backend Crate (`crates/veyxon-backend-wasm`):** Reuses `veyxon-ir`, `veyxon-sema`, `veyxon-diag`, and `veyxon-backend-llvm`'s SHA-256 build cache utilities without duplicating compiler frontends. Compiles textual `wasm32-unknown-unknown` LLVM IR through `llvm-as` -> `opt (-O0/-O2)` -> `llc -mtriple=wasm32-unknown-unknown -filetype=obj` -> `wasm-ld --no-entry --export=vy_main --export-memory --gc-sections`.
- **Host Imports (`"veyxon"` namespace):**
  - `show_i32(i32)`, `show_f64(f64)`, `show_bool(i32)`
  - `show_str(ptr, len)` — bounds-checked UTF-8 read via `TextDecoder`
  - `fmt_i32(val, dstPtr, cap) -> len`, `fmt_f64(val, dstPtr, cap) -> len` — formats numbers into linear memory for `{var}` string interpolation (`format_f64` parity)
  - `fmod(a, b) -> f64` — IEEE-754 floating-point remainder (`%`) avoiding external `libm` dependency on `wasm32`
  - `trap(code, filePtr, fileLen, line, col, msgPtr, msgLen)` — raises formatted `error[R00<code>]` exceptions on division/remainder by zero or `i32` overflow / OOM.
- **Generated Browser & Node Host (`<stem>.wasm`, `<stem>.js`, `index.html`):** Dependency-free universal JS loader exposing `window.VeyxonWasm.run(...)` (with `WebAssembly.instantiateStreaming` / `fetch` fallback in browsers and direct execution under `node <stem>.js`), plus a standalone dark-theme HTML runner. Validates outputs with `wasm-tools validate` (when installed) or Node.js `WebAssembly.validate`.
- **WASM Build Cache & Multi-App Output:** Compiler intermediates and content hashes are stored under `.veyxon-build/wasm-web/.cache/<profile>/<stem>/` (outside the publishable `.veyxon-build/wasm-web/<profile>/` bundle directory). When emitting multiple HTML bundles side by side, pass distinct `-o dist/<app>/<app>.wasm` directories so generated `index.html` entry pages do not overwrite each other.
- **Supported vs. Unsupported in M8.1–M8.2:** M8.2 expands `wasm32-web` (`veyxon-wasm-web-host-v2`) with a linear-memory free-list allocator + ARC+COW (`vy_live_allocs() == 0`), UTF-8 Strings (`string.*`), dynamic homogeneous `List<T>` (`list.*`), open-addressed `Map<K, V>` (`map.*` with deterministic sorted `keys`/`values`), `math.*`, and `time.now()`. See [WASM_RUNTIME_DESIGN.md](./WASM_RUNTIME_DESIGN.md) for the complete M8.2 memory layout, host ABI, benchmarks, and WASI 0.2/0.3 evaluation (`wasm32-wasi` stays deferred with `WASM005`, `Q-022` `OPEN`).
