# VEYXON WASI 0.2 Component Model Backend Design

> **Status:** Implemented in Milestone 8.4 (`--target wasm32-wasip2`, `PROPOSED` under `P-024`; `Q-022` remains `OPEN`).

## 1. Overview

VEYXON compiles Typed IR (`veyxon-ir`) into standalone WebAssembly Component Model binaries targeting WASI 0.2 (`wasm32-wasip2`) via `--target wasm32-wasip2`. Unlike `wasm32-web`, which emits a raw core WebAssembly module paired with a browser/Node.js JavaScript host, `wasm32-wasip2` produces a single self-contained `.wasm` component exporting `wasi:cli/run@0.2.x` (`wasi:cli/command` world) executable directly on compliant WASI runtimes such as Wasmtime.

## 2. Compilation Pipeline

LLVM does **not** directly emit a WebAssembly Component Model binary. VEYXON uses a two-stage core-to-component pipeline:

```text
VEYXON Source (.ve)
  -> veyxon-syntax / veyxon-sema / veyxon-ir (Typed IR)
  -> veyxon-backend-wasm::codegen (target = Wasm32Wasip2, triple = "wasm32-wasip2")
  -> llvm-as -> opt (-O0 | -O2) -> llc (-mtriple=wasm32-wasip2 -filetype=obj) -> module.o
  -> rustc --target wasm32-wasip2 entry_shim.rs --extern veyxon_rt_wasi=libveyxon_rt_wasi.rlib -C link-arg=module.o
     (internally invokes wasm-ld + wasm-component-ld + WASI 0.2 component adapter)
  -> wasm-tools validate -> Standalone WASI 0.2 Component (.wasm)
```

### Why Rust `rustc` + `wasm-component-ld`?
- `rustc --target wasm32-wasip2` bundles the `wasi:cli/command` startup glue, Rust `std` WASI 0.2 bindings, and `wasm-component-ld` in the official Rust toolchain.
- `veyxon-rt-wasi` (`crates/veyxon-rt-wasi`) is compiled as a `wasm32-wasip2` `rlib` and cached under `.veyxon-build/wasm-wasip2/.rt/<profile>/libveyxon_rt_wasi.rlib` (or loaded from `VEYXON_WASI_RT_LIB` / next to `veyxon.exe`).

## 3. Heap & Allocator Isolation

In `wasm32-web`, VEYXON's LLVM IR manages linear memory directly from `@__heap_base` via `llvm.wasm.memory.size/grow`. On `wasm32-wasip2`, Rust's `std` (`dlmalloc`) owns linear memory above `@__heap_base`. To prevent dual-allocator heap corruption:
- `veyxon-backend-wasm` emits WASI allocator shims (`@vy_alloc` -> `@veyxon_wasi_alloc`, `@vy_free` -> `@veyxon_wasi_free`, `@vy_live_allocs` -> `@veyxon_wasi_live_allocs`, `@vy_alloc_count` -> `@veyxon_wasi_alloc_count`).
- `veyxon-rt-wasi` backs these C-ABI entry points with `std::alloc::{alloc, dealloc}` using an 8-byte `(size, magic)` header (`0x5659_524E`) and atomic `LIVE_ALLOCS` / `ALLOC_COUNT` counters.
- String case conversion (`string.upper`, `string.lower`) uses `@veyxon_host_str_upper_alloc(ptr, len, @vy_alloc_str)` / `@veyxon_host_str_lower_alloc(ptr, len, @vy_alloc_str)` so returned `%VeyxonWasmStr` objects are allocated with RC=1 through `@vy_alloc_str`.

## 4. C-ABI Runtime Surface (`veyxon-rt-wasi`)

`veyxon-rt-wasi` implements the exact runtime semantics of `veyxon-runtime` / `veyxon-backend-wasm`:
- **Output:** `veyxon_host_show_{i32,f64,bool,str,list,map}` -> stdout (`std::io::stdout`).
- **Formatting:** `veyxon_host_fmt_{i32,f64}` -> caller-provided buffer (matching `veyxon` formatting, including `-0.0` and `.0` suffix on whole floats).
- **Diagnostics / Traps:** `veyxon_host_trap(code_num, file, file_len, line, col, msg, msg_len)` -> prints `error[RXXX]: ...` to stderr and exits with code 1.
- **Math & Time:** `veyxon_host_{fmod,pow,time_now}` using `libm`/`f64::powf` and `SystemTime::now().duration_since(UNIX_EPOCH)`.
- **UTF-8 Strings:** `veyxon_host_str_{upper,lower}_alloc` using Rust `str::to_uppercase()` / `to_lowercase()`.

## 5. Capability-Based Security Model

- VEYXON WASI components run in Wasmtime's default zero-capability sandbox: **no filesystem, network, or host environment access** is granted unless the host explicitly passes `--dir` or `--env`.
- Milestone 8.5 adds capability-scoped `use fs` (`read_text`, `write_text`, `exists`, `list_dir`, `size`) and `use env` (`exists`, `get`) backed by WASI 0.2 preopens and CLI environment bindings; see [WASI_CAPABILITY_STDLIB.md](./WASI_CAPABILITY_STDLIB.md).
- No networking (`net`/`http`) or `async`/`await` is exposed (`Q-022` remains `OPEN`).

## 6. Component Size & Known Limitations

- Release WASI 0.2 components are ~2.8–2.9 MB because `rustc --target wasm32-wasip2` links Rust `std` + WASI 0.2 preview adapter into the component.
- Generic `--target wasm32-wasi` remains explicitly rejected (`WASM005`) while `Q-022` stays `OPEN`.
- WASI 0.3 native `async`/`stream`/`future` integration remains deferred until VEYXON implements `async`/`await`.
