# VEYXON WebAssembly Runtime Design (Milestone 8.2)

**Status:** Milestone 8.2 — `PROPOSED` (Browser/Node `wasm32-web` Expansion + `OPEN` WASI Architecture Evaluation)  
**Target Triple (Active):** `wasm32-unknown-unknown` (`--target wasm32-web`)  
**Deferred WASI Target:** `wasm32-wasip2` / `wasm32-wasip3` (`WASM005` until M8.3+)

---

## 1. Linear Memory Layout & Heap Allocator

### Memory Layout (`wasm32-unknown-unknown`, 64 KiB pages)
- **Target Data Layout:** `"e-m:e-p:32:32-p10:8:8-p20:8:8-i64:64-n32:64-S128-ni:1:10:20"` (4-byte pointers, 8-byte stack/heap alignment).
- **Static Data & Stack:** Managed by `wasm-ld` below `@__heap_base`.
- **Dynamic Heap (`>= align8(@__heap_base)`):** Grows upward via `@llvm.wasm.memory.grow.i32(0, pages)` when the free list cannot satisfy an allocation.

### Free-List Allocator (`@vy_alloc` / `@vy_free`)
- **Block Header (8 bytes at `payload - 8`):**
  - `[+0..+4]` `i32 size`: 8-byte aligned payload size (`>= 8` bytes).
  - `[+4..+8]` `i32 tag`: `1` = allocated, `0` = free.
  - When free, `[+8..+12]` (first 4 bytes of payload) holds `ptr next_free` in the singly-linked free list (`@vy_free_head`).
- **Allocation (`@vy_alloc(size)`):**
  1. Clamp minimum payload size to `8` bytes and round up to 8-byte alignment using `@llvm.uadd.with.overflow.i32` (traps `R005` on overflow).
  2. First-fit scan of `@vy_free_head`; if `blk_size >= needed`, unlink and optionally split when `blk_size >= needed + 16`.
  3. Otherwise bump `@vy_heap_cur` (checked `uadd`), growing linear memory in 64 KiB pages as needed (traps `R005` on OOM or 4 GiB limit).
- **Deallocation (`@vy_free(ptr p)`):**
  - Null-safe; validates `tag == 1`, `size >= 8`, 8-byte alignment, and extent `<= @vy_heap_cur` before mutating state (traps `R010` on corrupt header or double-free).
  - Sets `tag = 0`, decrements `@vy_live_allocs`, inserts into `@vy_free_head` in **address order**, coalesces adjacent left/right free blocks, and shrinks `@vy_heap_cur` when the rightmost free block reaches the heap frontier.
- **Runtime Diagnostics & Leak Instrumentation:**
  - Exported `vy_live_allocs() -> i32` and `vy_alloc_count() -> i32` allow tests and benchmarks to verify zero leaks (`vy_live_allocs() == 0`) at program exit; `@vy_alloc` and `@vy_free` update these counters unconditionally on every allocation/free. Traps (`R005`/`R010`/`R013`/`R016`) terminate the active WASM execution via `veyxon.trap` (`noreturn`).

---

## 2. UTF-8 String Representation (`%VeyxonWasmStr`)

- **Layout:** `{ i32 rc, i32 len, [len x i8] }`:
  - `rc == -1`: Immortal static string literal in read-only data (never retained or freed).
  - `rc >= 1`: Heap-allocated dynamic string (`1` single allocation of `8 + len` bytes; `data_ptr = obj + 8`).
- **Byte Length vs. Character Count:**
  - `len` stores exact **UTF-8 byte length**, preserving embedded `\0` bytes and empty strings (`@.str_obj_empty`).
  - `string.length(s)` calls `@vy_str_char_len(s)` which counts UTF-8 leading bytes `(b & 0xC0) != 0x80` to match Rust `s.chars().count()` across ASCII and multi-byte Unicode.
- **Operations:**
  - `concat` / `Interpolate`: checked `uadd` length calculation -> single `@vy_alloc(8 + tot)` -> `@vy_memcpy` (`no-builtin-memcpy`).
  - `Eq` / `NotEq`: pointer fast-path + length check + byte-for-byte comparison (`@vy_str_eq`).
  - `string.contains(h, n)`: pure WASM byte-slice search (`@vy_str_contains`).
  - `string.upper(s)` / `string.lower(s)`: host-backed UTF-8 case conversion (`veyxon.str_upper` / `veyxon.str_lower`) writing directly into a freshly allocated `%VeyxonWasmStr` via exported `vy_alloc_str(byte_len)`.

---

## 3. Homogeneous List Representation (`%VeyxonWasmList`)

- **Layout (16 bytes):** `{ i32 rc, i32 len, i32 cap, ptr data }`
- **Supported Element Types (`IrElemType`):** `i32` (4 B), `f64` (8 B), `Bool` (1 B `i8`), `String` (4 B `ptr` with element retain/release). Nested lists remain rejected (`S015`).
- **Ownership & Copy-on-Write (`ARC + COW`):**
  - Bindings, arguments, and returns retain (`rc += 1`).
  - Mutating ops (`IndexSet`, `list.push`, `list.pop`, `list.remove`) call `@vy_list_ensure_unique`: if `rc == 1`, mutates in place; if `rc > 1`, decrements `rc`, allocates a fresh buffer (`rc = 1`, retaining `String` elements), and stores the detached pointer back into the mutable `var` slot (`mut_var`).
- **Growth & Safety:**
  - Initial non-empty push capacity = `max(len, 4)`, doubling (`cap * 2`) with checked `uadd`/`umul` overflow (`R005`).
  - Negative or `>= len` indexes and empty `list.pop()` trap with `R013`.

---

## 4. Typed Hash Map Representation (`%VeyxonWasmMap`)

- **Layout (20 bytes):** `{ i32 rc, i32 len, i32 cap, i32 tombstones, ptr buckets }`
- **Bucket Layout (24 bytes, 8-byte aligned):** `{ i8 state, [7 x i8] pad, i64 key, i64 val }`
  - `state`: `0 = EMPTY`, `1 = OCCUPIED`, `2 = TOMBSTONE`.
  - `key`: `i32` (zext), `Bool` (`0/1`), or `String` `ptr` (zext).
  - `val`: `i32` (zext), `Bool` (zext), `String` `ptr` (zext), or `f64` (`bitcast double to i64`).
- **Hashing & Collision Resolution:**
  - Open addressing with linear probing; resizes/rehashes (clearing tombstones) when `(len + tombstones) * 4 >= cap * 3` (75% load factor), starting at `cap = 8`.
  - Type-aware hashes: splitmix32 for `i32`, bit mask for `Bool`, FNV-1a over UTF-8 bytes for `String`; equality uses exact integer/bool equality or `@vy_str_eq`.
- **Deterministic Ordering (`map.keys` / `map.values`):**
  - Collects occupied entries and sorts by key (`i32` signed `<`, `Bool` `false < true`, `String` lexicographical byte comparison) so WASM matches `BTreeMap` order in Interpreter, VM, and Native.
- **ARC + COW & Errors:**
  - Retains `String` keys/values on insert and COW clone; releases overwritten/removed/dropped `String` keys and values; missing `map.get` traps with `R016`.

---

## 5. Host ABI (`"veyxon"` Import Namespace, `veyxon-wasm-web-host-v2`)

| Import / Export | Signature | Purpose & Bounds Safety |
|---|---|---|
| `veyxon.show_i32` / `show_f64` / `show_bool` | `(i32 \| f64 \| i32) -> ()` | Formatted scalar output (`formatF64` parity) |
| `veyxon.show_str` | `(ptr, i32) -> ()` | Bounds-checked UTF-8 `TextDecoder` read |
| `veyxon.show_list` | `(ptr, i32) -> ()` | Formats `%VeyxonWasmList` using `elem_kind` (`0=i32, 1=f64, 2=String, 3=Bool`) |
| `veyxon.show_map` | `(ptr, ptr, i32, i32) -> ()` | Formats `%VeyxonWasmMap` from parallel sorted key/value lists + `key_elem_kind`, `val_elem_kind` |
| `veyxon.fmt_i32` / `fmt_f64` | `(val, ptr, cap) -> i32` | Formats number into WASM scratch buffer (`R005` on overflow) |
| `veyxon.fmod` / `veyxon.pow` | `(f64, f64) -> f64` | IEEE-754 `%` and `Math.pow` without `libm` |
| `veyxon.time_now` | `() -> f64` | Host wall-clock Unix seconds (`Date.now() / 1000.0`) |
| `veyxon.str_upper` / `str_lower` | `(ptr, len) -> ptr` | Unicode case transform; calls exported `vy_alloc_str` |
| `veyxon.trap` | `(code, fptr, flen, line, col, mptr, mlen)` | Raises `error[R0xx]` with source span & terminates |
| `vy_main` *(export)* | `() -> ()` | Entry point |
| `vy_alloc_str` *(export)* | `(i32) -> ptr` | Host-safe dynamic string allocator (`rc = 1`) |
| `vy_live_allocs` / `vy_alloc_count` *(exports)* | `() -> i32` | Heap leak & allocation-count instrumentation |

---

## 6. Standard Library Compatibility Matrix

| Module / Function | Interpreter | Bytecode VM | Native (LLVM) | WASM (`wasm32-web`) | Notes |
|---|---|---|---|---|---|
| `math.abs`, `min`, `max`, `sqrt` | Yes | Yes | Yes | Yes | `sqrt(<0\|NaN)` & `abs(i32::MIN)` trap `R005` |
| `math.pow` | Yes | Yes | Yes | Yes | Host `Math.pow`; `NaN` traps `R005` |
| `string.length`, `contains` | Yes | Yes | Yes | Yes | Pure WASM UTF-8 scalar count & byte search |
| `string.upper`, `lower` | Yes | Yes | Yes | Yes | Host UTF-8 `toUpperCase`/`toLowerCase` |
| `time.now` | Yes | Yes | Yes | Yes | Host `Date.now() / 1000.0` |
| `list.length`, `push`, `pop`, `remove` | Yes | Yes | Yes | Yes | ARC+COW; `R013` bounds/empty-pop |
| `map.new`, `set`, `get`, `contains`, `remove`, `length`, `keys`, `values` | Yes | Yes | Yes | Yes | Open-addressed hash + sorted `keys`/`values`; `R016` missing key |
| Future OS/IO (`fs`, `net`, `env`) | N/A | N/A | N/A | Rejected (`WASM001`) | Requires capability sandbox / WASI |

---

## 7. WASI Architecture Evaluation (Phase F — `OPEN`, Design-Only)

### Ecosystem Findings (2026 Authoritative Sources: `wasi.dev`, Bytecode Alliance)
1. **WASI 0.1 (Preview 1 / `wasm32-wasip1`):** Legacy core-module ABI (`wasi_snapshot_preview1`); stable in older tools, lacks Component Model / WIT composability and is superseded.
2. **WASI 0.2 (Preview 2 / `wasm32-wasip2`):** Component Model + WIT interfaces (`wasi:cli`, `wasi:io`, `wasi:filesystem`, `wasi:http`); widely supported in `wasmtime`, `jco`, and LLVM/Rust toolchains (`wasm32-wasip2`).
3. **WASI 0.3 (Released June 2026, `0.3.0` / `0.3.1`):** Rebased onto native Component Model async (`async func`, `future<T>`, `stream<T>`) in the Canonical ABI, removing `wasi:io` pollables. Supported natively in current Wasmtime (46+) and `jco` (`preview3-shim`), while `wasm32-wasip3` compiler/LLVM target tooling is newer and still stabilizing across standard distributions.

### Comparison & Trade-Offs
- **Core Module vs. Component Model:** Core `wasm32-unknown-unknown` with explicit `"veyxon"` imports is ideal for `wasm32-web` (zero adapter weight, ~1–4 KB bundles, instant browser/Node loading). Server/CLI WASI targets benefit from the Component Model + WIT so future `fs`/`net`/`http` capabilities compose cleanly with capability sandboxing.
- **WASI 0.2 vs. WASI 0.3:** WASI 0.3 is the long-term target (especially once VEYXON adds `async`/`await` and streaming I/O), whereas WASI 0.2 (`wasm32-wasip2`) currently has the most mature, uniformly packaged `rustc`/LLVM/Ubuntu CI linker and adapter support, and Wasmtime/jco run 0.2 components seamlessly atop 0.3 runtimes.

### Documented Recommendation (`Q-022` — `OPEN`)
- **Recommended Initial WASI Target:** `wasm32-wasip2` (WASI 0.2 Component Model) for M8.3+ CLI/server sandboxing, keeping WIT interfaces designed so async `future<T>`/`stream<T>` can adopt WASI 0.3 (`wasm32-wasip3`) cleanly once VEYXON's `async`/`await` syntax lands and Ubuntu LTS LLVM packages stabilize `wasip3`.
- **Toolchain/Runtime Requirements:** `wasm-tools` (componentization + WIT validation), `wasi-preview1`-to-component adapter or `wasm32-wasip2` sysroot, `wasmtime` (CI execution), and `jco` (browser/Node component transpilation).
- **Status in M8.2:** **Design-only.** `wasm32-web` remains the active target; `--target wasm32-wasi` continues to emit `WASM005` cleanly.

---

## 8. Security Considerations & Trade-Offs
- **Bounds & Pointer Safety:** Host `readUtf8`/`writeUtf8` validate `uPtr + uLen <= memory.buffer.byteLength`; `@vy_free` validates allocation header tag (`R010`); integer/capacity multiplications and additions use checked overflow (`R005`).
- **Trade-Offs:** Emitting internal LLVM IR helpers avoids requiring `wasm32-unknown-unknown` Rust std/libc sysroots on Windows and Ubuntu CI, at the cost of maintaining LLVM IR allocator/collection helpers inside `veyxon-backend-wasm`.
- **Deferred:** Nested collections (`List<List<T>>`) and `async`/`await` (WASI 0.3). Browser capability controls (`OPFS`, File System Access API, and restricted `fetch` via `VeyxonWasm.create`) were added in M8.6; see [BROWSER_CAPABILITY_DESIGN.md](./BROWSER_CAPABILITY_DESIGN.md).

---

## 9. Verified M8.2 Benchmark Snapshot (Windows 11, 10 runs, `benchmarks/run_wasm_bench.ps1`)

*(WASM timings measure pure in-process `vy_main()` execution in Node `v26.15.0`; VM timings use `--bench-timing`; Interpreter and Native Release timings include Windows process spawn overhead.)*

| Workload | WASM Size (Release) | Allocations / Live | WASM Median (Min) | VM Median | Interpreter Wall | Native Release Wall | Output |
|---|---|---|---|---|---|---|---|
| `bench_strings` | `2,935 B` | `801` / `0` | `0.224 ms` (`0.163 ms`) | `0.210 ms` | `8.23 ms` | `7.32 ms` | `1236:13` |
| `bench_lists` | `3,183 B` | `12` / `0` | `0.051 ms` (`0.044 ms`) | `1.003 ms` | `11.72 ms` | `7.68 ms` | `8626250:1500` |
| `bench_maps` | `4,127 B` | `10` / `0` | `0.049 ms` (`0.043 ms`) | `0.387 ms` | `8.53 ms` | `7.11 ms` | `873250:300` |
| `bench_mixed` | `7,014 B` | `318` / `0` | `0.150 ms` (`0.125 ms`) | `0.443 ms` | `8.90 ms` | `7.33 ms` | `91690:300:300` |

*Note on `bench_lists`:* Releasing dead same-block RHS `LoadVar` borrows before `IndexSet` `ensure_unique` keeps unaliased read-modify-write loops (`xs[i] = xs[i] + 1`) at `12` total allocations (`0.051 ms`, `live = 0`).
