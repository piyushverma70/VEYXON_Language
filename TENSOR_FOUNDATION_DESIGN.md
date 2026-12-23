# VEYXON CPU Tensor Foundation Design (Milestone 8.11)

**Status:** `PROPOSED` implementation complete (Milestone 8.11)  
**Scope:** Dependency-free CPU tensors (`Tensor<i32>`, `Tensor<f32>`, `Tensor<f64>`), `use tensor` standard library API, native C ABI, Interpreter/VM/native/WASI execution, and explicit browser rejection.

> **Non-goals (explicitly excluded in M8.11):** GPU/BLAS/external numeric libraries, autograd/training/serving, ONNX/Python/NumPy/PyTorch interop, raw-pointer FFI from VEYXON source, general scalar `f32`, broadcasting/views/slicing/transpose, in-place tensor mutation, tensor equality, and browser tensor kernels. VEYXON remains an early prototype, not production-ready.

---

## 1. Language API (`use tensor`)

| Item | Signature / behavior |
| --- | --- |
| Types | `Tensor<i32>`, `Tensor<f32>`, `Tensor<f64>`. No rank-0 tensors and no general scalar `f32`. |
| Constructors | `zeros(shape)`, `ones(shape)`, `full(shape, value)`, `from_list(data, shape)`. Require a `Tensor<dtype>` annotation/result context. |
| Conversions | `to_f32(t)` (`Tensor<f64> -> Tensor<f32>`, the only rounding path, IEEE round-to-nearest ties-to-even), `to_f64(t)` (`Tensor<f32> -> Tensor<f64>`, exact widening). |
| Arithmetic | `add(a, b)`, `sub(a, b)`, `mul(a, b)`, `div(a, b)`, `matmul(a, b)` (2-D only). |
| Shape / reduction | `reshape(t, shape)`, `sum(t)`, `shape(t)` (`List<i32>`), `rank(t)`, `numel(t)`, `dtype(t)` (`String`: `"i32"`, `"f32"`, `"f64"`), `at(t, indices)`. |
| Results | Every operation returns a new tensor/value. There is no in-place mutation, slicing, view, or transpose API. |
| Display | `show tensor` prints `Tensor(shape=[...], dtype=..., [...])`; string interpolation of a tensor uses the same display text. |

### Shape and dtype rules

- Rank is 1 through 8 (`MAX_RANK = 8`); rank 0 and rank > 8 are rejected with `R031`.
- Every dimension must be in `1..=i32::MAX`; zero/negative dims are rejected with `R031`.
- Element count and byte size are computed with checked arithmetic; per-tensor max is 512 MiB (`512 * 1024 * 1024` bytes).
- Tensor equality (`==`/`!=`) is rejected statically (`S004`). Unannotated tensor constructors are rejected statically (`S016`).

### Numerical semantics

- `Tensor<i32>`: `add`/`sub`/`mul`/`sum`/`matmul` are checked; overflow traps with `R005`. Division truncates toward zero; division by zero traps with `R006`; `i32::MIN / -1` traps with `R005`.
- `Tensor<f32>` / `Tensor<f64>`: strict IEEE-754 arithmetic (no rounding surprises, NaN/Inf preserved).
- `full`/`from_list` for `Tensor<f32>` reject non-exact values with `R032`; `from_list` with `List<i32>` cannot construct `Tensor<f32>` (`R032`); `from_list` with `List<f64>` constructs `Tensor<f64>` only (`R032`).
- `at` returns `i32` for `Tensor<i32>` and `f64` for `Tensor<f32>`/`Tensor<f64>`.
- Tensors are contiguous row-major, strides in element units, `byte_offset == 0`.

### Error codes

| Code | Meaning |
| --- | --- |
| `R030` | Shape mismatch in elementwise operations. |
| `R031` | Invalid shape/rank/limits, integer overflow in shape/byte size, allocation failure, or aggregate/per-tensor budget exceeded. |
| `R032` | Dtype mismatch/invalid dtype code or non-exact f32 value/conversion. |
| `R033` | Invalid `matmul` operands (not 2-D or inner dimension mismatch). |
| `R034` | Invalid `reshape` element count or out-of-range/invalid `at` index. |
| `R035` | Null tensor handle where a valid handle is required. |

---

## 2. Core Crate (`crates/veyxon-tensor`)

`veyxon-tensor` has **no external dependencies** and owns all tensor logic:

- `Dtype { I32, F32, F64 }` with stable ABI codes `0`, `1`, `2` and little-endian target compile guard.
- `Tensor` wraps `Arc<TensorInner>`; derived/converted tensors allocate new data buffers; cloning shares storage only through ARC reference counting.
- Data buffers are typed `Vec<i32>`, `Vec<f32>`, or `Vec<f64>` with natural alignment (4 bytes for `i32`/`f32`, 8 bytes for `f64`) and little-endian byte order.
- Allocation uses fallible `Vec::try_reserve_exact`; data-buffer accounting is atomic and process/instance-wide:
  - `LIVE_BYTES` counts each distinct tensor data buffer once.
  - `LIVE_TENSORS` counts live tensor values.
  - `Reservation` atomically reserves bytes with CAS before allocation, rolls back on allocation/wrapping failure, and `TensorInner` releases the exact reserved byte count on final drop.
- Budget defaults: Windows/Linux **1 GiB**, Android **256 MiB**, WASI **256 MiB**.
  - `VEYXON_TENSOR_BUDGET_BYTES` overrides the default when valid: native max **4 GiB** (64-bit) / **1 GiB** (32-bit), Android max **1 GiB**, WASI max **1 GiB** only when the host grants the env var (`wasmtime --env VEYXON_TENSOR_BUDGET_BYTES=...`).
  - Invalid, zero, or out-of-range values trap with `R031`.
- Known limitation: the shared `Arc<TensorInner>` header allocation is infallible (Rust allocator abort on true OOM); data buffers are checked and budgeted.

---

## 3. Stable Native C ABI (`crates/veyxon-rt-native/src/tensors.rs`)

Opaque handle `VeyxonTensor`; owned results start with reference count 1; inputs are borrowed and never released by runtime calls; `release(null)` is a no-op; a null handle where a handle is required traps with `R035`. Double-release, use-after-release, and forged pointers are caller contract violations. There is no runtime registry/lookup table.

### Fixed layouts

```c
typedef struct VeyxonErrCtx {          // offsets on 32-bit and 64-bit: 0 / 8 / 16 / 20
    const unsigned char *file_ptr;
    uint64_t file_len;
    uint32_t line;
    uint32_t col;
} VeyxonErrCtx;

typedef struct VeyxonScalar {
    int32_t dtype;      // 0=i32, 1=f32, 2=f64
    int32_t reserved;   // 0
    uint64_t bits;      // i32 low 32 bits zero-extended; f32/f64 IEEE bits
} VeyxonScalar;

typedef struct VeyxonTensorView {
    const unsigned char *data;
    int32_t dtype;
    int32_t rank;
    int64_t numel;
    int64_t byte_len;
    const int64_t *shape;
    const int64_t *strides; // element units
    int64_t byte_offset;    // 0
} VeyxonTensorView;
```

### Exported C symbols (selected; see `tensors.rs` for exact parameter lists)

- Construction: `veyxon_rt_tensor_zeros(dtype, shape, rank, err)`, `..._ones`, `..._full(dtype, shape, rank, scalar, err)`, `..._from_i32(data, len, dtype, shape, rank, err)`, `..._from_f64(...)`.
- Conversions: `veyxon_rt_tensor_to_f32(t, err)`, `veyxon_rt_tensor_to_f64(t, err)`.
- Ops: `veyxon_rt_tensor_add/sub/mul/div/matmul(a, b, err)`, `veyxon_rt_tensor_reshape(t, dims, rank, err)`, `veyxon_rt_tensor_sum(t, out, err)`, `veyxon_rt_tensor_at(t, indices, len, out, err)`.
- Metadata: `veyxon_rt_tensor_dtype(t, err)`, `..._rank`, `..._numel`, `..._view(t, out, err)`.
- Ownership/accounting: `veyxon_rt_tensor_retain(t)`, `veyxon_rt_tensor_release(t)`, `veyxon_rt_tensor_live_bytes()`, `veyxon_rt_tensor_live_tensors()`, `veyxon_rt_tensor_budget_bytes()`.
- LLVM adapters (list/scalar/display): `veyxon_rt_tensor_zeros_list`, `..._ones_list`, `..._full_list`, `..._from_list`, `..._reshape_list`, `..._at_list`, `..._shape_list`, `..._dtype_name`, `veyxon_rt_show_tensor`, `veyxon_rt_sb_push_tensor`.

The `VeyxonTensor` wrapper (handle refcount + tensor + cached `shape_abi`/`strides_abi` `[i64; 8]`) counts in the existing native `LIVE_ALLOCS` allocator accounting; tensor data buffers count through `veyxon_tensor::LIVE_BYTES`. Runtime calls use `catch_unwind` guards and report errors with `fatal_runtime_error` including source file/line/column.

---

## 4. Frontend, Runtime & Backend Matrix

- **Frontend/compiler:** `veyxon-sema` resolves `Tensor<i32|f32|f64>` annotations, enforces tensor typing/constructor annotation and rejects tensor equality; `veyxon-ir` adds `IrType::Tensor(dtype)`, constructor lowering with dtype hint, and std return resolution; `veyxon-interp` and `veyxon-vm` carry runtime dtype hints (`Op::StdCall.dtype_hint`) for context-driven constructor calls; `veyxon-pkg` reserves the `tensor` module; `veyxon-lsp` documents tensor types/functions.
- **Interpreter & Bytecode VM:** full API parity, identical traps and zero live tensor bytes after execution (`veyxon-runtime` includes `Value::Tensor`).
- **Native LLVM (`windows-x64`, `linux-x64`, `android-arm64`):** full API, display/interpolation, source-located runtime errors, debug/release parity, leak checks (`veyxon_rt_live_allocs() == 0` and `veyxon_rt_tensor_live_bytes() == 0`), Android ARM64 NDK cross-compiled ELF. Android runtime budget default is 256 MiB.
- **WASI 0.2 Component Model (`wasm32-wasip2`):** shared atomic `veyxon-tensor` compiles for `wasm32-wasip2`; the WASI runtime (`crates/veyxon-rt-wasi/src/tensor.rs`) wraps the same core behind WASI component extern functions using the existing `%VeyxonWasmList`/`%VeyxonWasmStr` WASM layouts, with the builder compiling/linking `libveyxon_tensor.rlib` + `libveyxon_rt_wasi.rlib` for the component. Full API, display/interpolation, runtime traps (`R005`/`R006`/`R030`–`R034`), and host-granted `VEYXON_TENSOR_BUDGET_BYTES` verified by `wasm-tools validate`, `wasm-tools component wit`, and Wasmtime execution parity with Interpreter/VM.
- **Browser WebAssembly (`wasm32-web`):** tensor types/operations/display/interpolation explicitly rejected at compile time with `WASM001`; no tensor kernels ship to browser builds.

---

## 5. Security, Safety & Verification Notes

- No VEYXON source-level raw pointers, no external numeric/BLAS libraries, no new third-party runtime dependencies; `veyxon-tensor` has zero dependencies.
- Unsafe code is confined to the C ABI boundary (`veyxon-rt-native/src/tensors.rs`, `veyxon-rt-wasi/src/tensor.rs`) and small pointer helpers already required by the existing string/list/map runtimes; all handle/pointer misuse outside the documented contract is caller responsibility.
- Tests cover core tensor semantics (7 focused tests), sema diagnostics, Interpreter/VM parity, native four-way debug/release parity, native C ABI layout/error probes (R030–R035, R005, R006, R032), leak/accounting zero checks, Android ARM64 cross-compilation, WASI tensor parity/traps/budget, and browser `WASM001` rejection.
- Benchmark workload: `benchmarks/workloads/tensor_work.ve`; runner: `benchmarks/run_tensor_bench.ps1`; recorded actual measurements: `benchmarks/TENSOR_BENCHMARK_REPORT.md`.

---

## 6. Allocation Failure & FFI Safety Contract (M9.2)

### Allocation failure policy

- **Tensor data buffers (fallible and budgeted):** allocations use checked shape/byte arithmetic, `Vec::try_reserve_exact`, atomic per-tensor/aggregate budget reservations, and rollback on failure. Capacity overflow or allocator failure returns `R031`; failed operations leave `LIVE_BYTES`, `LIVE_TENSORS`, and live buffers unchanged. The opaque tensor wrapper (`VeyxonTensor` native / `WasiTensor` WASI) uses fallible allocation and reports `R031` on handle-allocation failure, dropping the tensor and rolling back accounting.
- **Native runtime buffers (selected fallible paths):** heap string byte buffers and `VeyxonStrObj` headers use checked allocation (`std::alloc::alloc` null checks) and trap `R031` on failure; string concatenation, Unicode case conversion, and string-builder pushes use checked length addition plus `try_reserve` before growth; list initial capacity (`veyxon_rt_list_new`) and list element growth (`push`) use `Vec::try_reserve_exact` and trap `R031` on failure without updating refcounts/accounting; map key copies and `map.keys`/`map.values` output lists reserve fallibly and trap `R031`; `ArcBox` headers use fallible allocation with an `R031` trap on failure. Failed reservations do not mutate `LIVE_ALLOCS` or previously owned handles.
- **WASI runtime:** `veyxon_wasi_alloc` validates negative sizes, checked `size + 8` header arithmetic, layout alignment, and null allocator results, exiting with the existing `R005` diagnostic on failure; tensor shape/index lists use checked capacity and `try_reserve_exact`, and tensor handle wrappers allocate fallibly (`R031`).
- **Unavoidable infallible allocation boundaries (honest limitations):** Rust's `Arc::new` for the shared `TensorInner` header remains infallible (true OOM aborts); the global allocator/panic runtime itself, interpreter `Rc`/`Vec`/`String`/`BTreeMap` allocations and clones, native `BTreeMap` node growth and COW deep-clones, collection/formatting `String` construction (`format_display`, numeric formatting, `format_list_elem`, diagnostic/panic formatting), small pooled builder boxes, and OS/thread/runtime internals remain infallible or process-fatal. This milestone does **not** make every OOM recoverable and does not add an allocator fault-injection suite. Tests cover capacity-overflow reservations, tensor budget exhaustion, reservation rollback, runtime `R031` traps, and cleanup/no-leak counters.

### FFI and runtime safety

- Native panic-capable C-ABI entry points use `ffi_guard` (`catch_unwind`) and convert unexpected panics into fatal `R010` diagnostics; non-panicking atomic retain/release/equality leaves intentionally bypass unwind.
- WASI exports that format, allocate, access the filesystem/environment, or wrap tensors use `wasi_guard` (`catch_unwind`) and convert panics into `R010` traps instead of unwinding across `extern "C"`.
- Required non-null list/map/tensor handles are checked before dereferencing and trap `R035` when null; `release(null)` and `retain(null)` remain safe no-ops. Caller-contract violations such as forged pointers, double-release, and use-after-release are not detected by ownership state (no handle registry) and remain undefined behavior; the ABI layout and ownership semantics are unchanged.
- Map/list/tensor operations validate indices, ranks, pointer/length combinations, and output pointers before writes; allocation/counter updates occur only after validation.
