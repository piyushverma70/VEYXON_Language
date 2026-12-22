# VEYXON WASI Component Model Design & Evaluation (Milestone 8.3)

**Status:** Milestone 8.3 — `OPEN` / `PROPOSED` (Toolchain Evaluation + Isolated Prototype `tools/wasi-probe/`)  
**Scope:** Architecture evaluation and minimal working prototype only (`wasm32-web` remains unchanged; full WASI CLI backend deferred to M8.4+).

---

## 1. WASI 0.2 (`wasm32-wasip2`) vs. WASI 0.3 (`wasm32-wasip3`) Comparison

| Area | WASI 0.2 (`wasm32-wasip2`) | WASI 0.3 (`wasm32-wasip3`) |
|---|---|---|
| **Component Model** | Required (`wasi:cli/command@0.2.12`) | Required (`wasi:cli/command@0.3.0`) |
| **WIT Interfaces** | Supported (`wasi:io`, `wasi:cli`, `wasi:clocks`, `wasi:filesystem`) | Supported (`wasi:cli`, `wasi:clocks`, `wasi:filesystem`; `wasi:io` removed) |
| **Native Async** | No (uses `wasi:io/poll` pollables + streams) | Yes (`async func`, `future<T>`, `stream<T>` in Canonical ABI) |
| **Streams / Futures** | Resource-based `input-stream` / `output-stream` | Native `stream<u8>` and `future<result<_, error-code>>` |
| **Rust `rustc` 1.100.1** | Tier 2 (`rustup target add wasm32-wasip2`) | Tier 2 (`rustup target add wasm32-wasip3`, added in Rust 1.100.0) |
| **Wasmtime 48.0.11** | Runs by default (`wasmtime run <file.wasm>`) | Enabled by default when built with `component-model-async` (observed with `wasmtime run -S p3`) |
| **Runtime Compatibility** | Mature; polyfilled on WASI 0.3 runtimes (`wasmtime`, `jco`) | Newer ecosystem; requires P3-enabled host runtime |

### Authoritative Sources Checked
- `wasi.dev/releases` & `wasi.dev/roadmap`: WASI 0.3.0 shipped in June 2026 (`0.3.1` in August 2026) with native Component Model async, removing `wasi:io`.
- `doc.rust-lang.org/rustc/platform-support/{wasm32-wasip2,wasm32-wasip3}.html`: Both targets hold Tier 2 status in `rustc 1.100.1` with prebuilt `std`.
- `bytecodealliance/wasmtime` (`v48.0.11`) & `bytecodealliance/jco`: Wasmtime 46+ supports WASI 0.3 alongside WASI 0.2 compatibility; `jco` provides JS/Node bindings (`preview3-shim`), though `jco` is not installed locally (`npm` package).

---

## 2. Verified Windows Toolchain

| Tool | Version | Location / Status |
|---|---|---|
| `rustc` / `cargo` | `1.100.1` (`20ddd0171 2026-11-25`) | Installed via rustup (`wasm32-wasip2`, `wasm32-wasip3` targets) |
| `LLVM` / `LLD` | `23.1.7` | Installed and on `PATH` |
| `wasmtime` | `48.0.11` (`4a166e807 2026-12-04`) | On `PATH` (SHA-256 verified) |
| `wasm-tools` | `1.264.0` (`9929c14cf 2026-12-02`) | On `PATH` (SHA-256 verified) |
| `Node.js` | `v26.15.0` | Installed; `jco` not installed locally |

---

## 3. Isolated Prototype Results (`tools/wasi-probe/`)

Reproducible build & test script: [tools/wasi-probe/run_probe.ps1](./tools/wasi-probe/run_probe.ps1).

### WASI 0.2 (`wasm32-wasip2`)
- **Build:** `cargo build --release --target wasm32-wasip2` -> `169,866` bytes (`wasi:cli/run@0.2.12`).
- **Validation:** `wasm-tools validate` passed (`P2_VALIDATE=OK`); `wasm-tools component wit` confirmed `wasi:cli/{environment,exit,stdin,stdout,stderr}@0.2.12`, `wasi:clocks/{monotonic-clock,wall-clock}@0.2.12`, `wasi:filesystem/{types,preopens}@0.2.12`.
- **Execution (`wasmtime run`):**
  - Printed `Hello from VEYXON WASI probe!`, `Arithmetic: 21 * 2 = 42`, CLI args `["veyxon-wasi-probe.wasm", "arg1", "arg2"]`, `Env(VEYXON_PROBE_ENV)=<unset>` (by default), `Env(VEYXON_PROBE_ENV)=sandbox-ok` (with `--env`), and `ClockUnixSecs`.

### WASI 0.3 (`wasm32-wasip3`)
- **Build & Validation:** `cargo build --release --target wasm32-wasip3` succeeded (`187,729` bytes, `wasi:cli/run@0.3.0` with `async func()`), `wasm-tools validate` passed (`exit 0`).
- **Execution:** Executed cleanly on Wasmtime 48.0.11 (`wasmtime run -S p3`, `P3_RUN_EXIT=0`, identical output; Wasmtime 48 enables P3 by default when built with `component-model-async`).

---

## 4. Capability-Based Filesystem Security Findings (`wasmtime 48.0.11`)

| Test Case | Runtime Flags | Observed Result |
|---|---|---|
| **No FS Permissions** | `wasmtime run <p2.wasm> --probe-fs /sandbox/hello.txt` | Denied (`NotFound: No such file or directory (os error 44)`) |
| **Preopened Directory** | `wasmtime run --dir <allowed>::/sandbox <p2.wasm> --probe-fs /sandbox/hello.txt` | Allowed (`FS_OK(/sandbox/hello.txt)=inside-preopen-dir`) |
| **Path Traversal (`..`)** | `--dir <allowed>::/sandbox` + `--probe-fs /sandbox/../secret.txt` | Denied (`PermissionDenied: Operation not permitted (os error 63)`) |
| **Host Absolute Path** | `--dir <allowed>::/sandbox` + `--probe-fs <host-path>\\secret.txt` | Denied (`NotFound: No such file or directory (os error 44)`) |

- **Supported Capabilities Verified:** `stdout`, CLI `args`, opt-in `--env`, wall clock, and preopened `--dir` capability sandboxing.
- **Outside M8.3 Scope:** Networking (`wasi:sockets`/`wasi:http`), `jco` browser transpilation, and `async`/`await`.

---

## 5. VEYXON Integration Feasibility & Recommendation (`M8.4+`)

### How VEYXON Maps to a WASI Component
1. **Current `wasm32-web` Pipeline:** `veyxon-ir` -> `veyxon-backend-wasm` (`wasm32-unknown-unknown` LLVM IR) -> `llvm-as` -> `opt` -> `llc` -> `wasm-ld --no-entry` -> core `.wasm` + JS host.
2. **Recommended WASI Path (`wasm32-wasip2` first):**
   - **Recommended Initial Target:** `wasm32-wasip2` (WASI 0.2 Component Model) for M8.4+.
   - **Why `wasm32-wasip2` over `wasm32-wasip3` for M8.4:**
     1. VEYXON does not yet have `async`/`await`, `future<T>`, or `stream<T>` syntax; WASI 0.2 exposes synchronous `wasi:cli`/`wasi:filesystem`/`wasi:clocks` calls cleanly, whereas WASI 0.3 uses `async func` + Canonical ABI task/stream machinery.
     2. WASI 0.2 exposes synchronous `wasi:io/streams@0.2.12` calls cleanly without requiring `async func` / Canonical ABI stream state machines on VEYXON's synchronous IR, and WASI 0.3 runtimes (`wasmtime`, `jco`) maintain WASI 0.2 compatibility.
   - **Proposed M8.4 Compilation Architecture:**
     - Create a lightweight `veyxon-rt-wasi` Rust crate (`staticlib` compiled for `wasm32-wasip2` / `wasi:cli/command@0.2.12`) providing `show_*`, `fmt_*`, `time.now`, `trap`, and capability-gated `fs` shims, OR emit `wasm32-unknown-unknown` core modules + `wasm-tools component embed` (WIT) + `wasm-tools component new` with a WASI adapter.
     - **Preferred:** Compile VEYXON `IrProgram` to a `wasm32-wasip2` LLVM object (`llc -mtriple=wasm32-wasip2 -filetype=obj`) linking against `veyxon-rt-wasi` (or `wasm-tools component new`) so Rust's `std`/Canonical ABI bindings handle WIT lifting/lowering without hand-writing Canonical ABI tables in LLVM IR.
     - Validate output with `wasm-tools validate` and execute with `wasmtime run [--dir ...]`.
   - **Migration Path to WASI 0.3 (`wasm32-wasip3`):** Once VEYXON adds `async`/`await` and `stream` primitives, swap the `veyxon-rt-wasi` / WIT world from `@0.2.x` to `@0.3.0` (`wasm32-wasip3`) without changing `veyxon-ir` scalar/collection codegen.
