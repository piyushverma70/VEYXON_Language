# VEYXON M8.11 CPU Tensor Benchmark Report

> **Status:** Milestone 8.11 local prototype measurement — **not** a claim of production performance or of beating BLAS/NumPy/native SIMD libraries.  
> **Scope:** Reproducible end-to-end comparison of `use tensor` on Interpreter, Bytecode VM, Native LLVM release, and WASI 0.2 Component Model (Wasmtime) using the same `veyxon-tensor` core.

## Workload & Script

- **Workload:** [`benchmarks/workloads/tensor_work.vy`](./workloads/tensor_work.vy)
  - 100 iterations of:
    - `32x32` `Tensor<i32>`: `add(a, b)`, `mul(c, b)`, `sum(d)`
    - `16x16` `Tensor<f64>`: `matmul(e, e)`, `reshape(m, [256])`, `sum(r)`
  - Expected output: `1228800` and `921600.0`
- **Runner:** `benchmarks/run_tensor_bench.ps1` (builds release CLI + native tensor binary, checks output parity across engines, optionally builds/runs WASI when `wasmtime` is installed).
- **Methodology:** Each reported runtime value is a single end-to-end wall-clock measurement including process launch / Wasmtime startup, measured via PowerShell `Measure-Command`; it is **not** isolated kernel time. Compile times include the CLI build check (cached release build in the recorded run).

## Environment (Recorded Run)

- **OS / Arch:** Microsoft Windows NT 10.0.26300.0 / X64
- **Toolchain:** Rust `1.100.1`, LLVM `23.1.7`, MinGW-w64 GCC `16.2.0`
- **Wasmtime / wasm-tools:** `wasmtime 48.0.11` / `wasm-tools 1.264.0`
- **Command:** `powershell.exe -NoProfile -ExecutionPolicy Bypass -File benchmarks/run_tensor_bench.ps1`

## Actual Measurements (Recorded Output)

| Metric | Value |
| --- | --- |
| Native compile time (`--release --no-cache`, includes cached CLI build check) | `888.91 ms` |
| Native end-to-end (`tensor_work.exe`) | `66.51 ms` |
| Bytecode VM end-to-end (`veyxon vm tensor_work.vy`) | `19.76 ms` |
| Interpreter end-to-end (`veyxon run tensor_work.vy`) | `19.54 ms` |
| WASI compile time (`--target wasm32-wasip2 --release --no-cache`) | `2,137.66 ms` |
| WASI end-to-end (`wasmtime run tensor_work.wasm`) | `167.64 ms` |
| Output parity | `PASS` — Interpreter = VM = Native release = WASI (`1228800`, `921600.0`) |

**Interpretation limit:** The native process time is dominated by startup and allocator/runtime setup for this small workload; the table records the observed end-to-end numbers only. No speedup claim is made from a single small workload. Larger shapes (`[512, 512]` matmul etc.) and multi-tensor live-budget stress belong to future benchmark work, not M8.11.
