# VEYXON Performance & Optimization Report (Milestone 7.6)

> **Status:** Milestone 7.6 (`PROPOSED` engineering optimizations — **verified on Windows 11 x86-64 and Ubuntu 24.04 Linux x86-64 CI run `49725566777`**).  
> **Scope Notice:** Performance numbers below reflect exact local measurements of the M7.6 VEYXON prototype and must **not** be read as claims that VEYXON outperforms Rust or C++.

---

## 1. Test Environments & Hardware

### Windows 11 x86-64 (Local Test Machine)
- **CPU:** 8 cores / 16 threads, x86-64
- **OS:** Windows 11 (`x86_64-pc-windows-gnu`)
- **LLVM Toolchain:** LLVM `23.1.7` (`llvm-as`, `opt`, `llc`)
- **Linker / C Runtime:** MinGW-w64 GCC `16.2.0` + `libveyxon_rt_native.a`
- **Rust Toolchain:** Local Rust toolchain (`rustc` GNU host `x86_64-pc-windows-gnu`)

### Ubuntu 24.04 Linux x86-64 (GitHub Actions Runner)
- **OS / Kernel:** `ubuntu-24.04` (`Linux x86_64`)
- **LLVM Toolchain:** Ubuntu LLVM `18.1.3` (`llvm-as`, `opt`, `llc`)
- **Linker / C Runtime:** GNU GCC `13.3.0` + glibc + `libveyxon_rt_native.a` (`-lm -lpthread -ldl`)
- **Script:** `bash benchmarks/run_bench.sh 10 2` (2 warm-ups, 10 measured iterations; 1 warm-up + 5 iterations for heavy native benchmarks; verified in CI run `49725566777`)

### Measurement Methodology
- **Script:** `powershell -ExecutionPolicy Bypass -File benchmarks\run_bench.ps1 -Runs 10 -Warmups 2`
- **Process Startup Isolation:** `veyxon run` and `veyxon vm` support `--bench-timing` (prints `VEYXON_EXEC_MS=<ms>` on stderr covering execution only, excluding CLI argument parsing, file I/O, lexing, parsing, semantic analysis, IR lowering, and bytecode compilation).
- **Warmups & Repeats:** 2 warm-ups + 10 measured iterations per suite (1 warm-up + 5 measured iterations for heavy native compute benchmarks).
- **Parity Gate:** Every benchmark asserts identical trimmed stdout across all 4 engines (`Interpreter`, `Bytecode VM`, `Native --debug`, `Native --release`).
- **Peak Working Set:** Measured via dedicated `PeakWorkingSet64` probe so wall-clock timing runs (`Stopwatch` + `Process.WaitForExit()`) incur zero `Start-Sleep` timer-tick quantization.

---

## 2. Benchmark Suite Overview

| Suite | Category | Workload Summary | Verifiable Checksum Output |
| --- | --- | --- | --- |
| `examples/native/hello_native.vy` | Startup Baseline | Minimal variable binding + `show` + function call | `Hello from native VEYXON!, Piyush, 70` |
| `benchmarks/workloads/arith_mix.vy` | Arithmetic & Loops | Integer loops, checked ops, modular reductions, float accumulation | `270604, 956250, true` |
| `benchmarks/workloads/funcs_fib.vy` | Functions & Recursion | Tight helper calls, recursive `fib(26)`, bounded stack chain | `498750, 121393, 328000` |
| `benchmarks/workloads/strings_work.vy` | Strings & UTF-8 | ASCII/UTF-8 concatenation, `{var}` interpolation, `string.length`/`contains`/`upper` | `70890, 64890, 1111` |
| `benchmarks/workloads/collections_work.vy` | Lists, Maps & COW | `List<i32>` creation, indexing, `push`/`pop`/`remove`, `Map<String, i32>` updates/lookups, `COW` isolation | `515730, true, 515730, 244055, 131, 8000, 988000, 750, 750` |
| `benchmarks/workloads/mixed_workload.vy` | Mixed End-to-End | Functions + loops + strings + lists + maps + `math.*` / `string.*` stdlib | `291, 2115, 1500, 222` |
| `benchmarks/native_heavy/heavy_arith_fib.vy` | Heavy Native Compute | Deep integer loop + `fib(35)` + IEEE-754 `math.sqrt`/`min`/`max`/`abs` loop | `463697, 9227465, true` |
| `benchmarks/native_heavy/heavy_strings.vy` | Heavy Native Strings | Dense `{var}` interpolation, UTF-8 `string.length`, `string.contains` | `6080000, 81012` |
| `benchmarks/native_heavy/heavy_collections.vy` | Heavy Native Collections | 10k-element `List<i32>` ops, `Map<String, i32>` inserts/updates/lookups/deletes, COW detach | `323580, true, 200000, 500000` |

---

## 3. Bottlenecks Diagnosed & Optimizations Implemented

1. **Bytecode VM Call-Frame & Temporary `Vec` Churn (`crates/veyxon-vm/src/vm.rs`, `crates/veyxon-runtime/src/lib.rs`):**
   - *Before:* Every `Op::Call` allocated 3 heap `Vec`s (`arg_vals`, `regs`, `slots`), every `Op::Ret` dropped those allocations, `Op::StdCall` allocated a temporary `Vec<Value>`, and `Op::Interpolate` allocated a temporary `String` per formatted value via `display_text()`.
   - *After:* Added pooled `Frame` reuse (`free_frames`, capped at 64 cached frames, clearing heap slots before pooling), direct argument binding into the callee frame (zero `arg_vals` `Vec`), reusable `arg_scratch: Vec<Value>` for `Op::StdCall`, `std::mem::replace` move-out on `Op::Ret`, and zero-temp `Value::write_display(&mut String)` shared by both Interpreter and VM.
2. **Map Lookup & Update Key Allocation (`crates/veyxon-rt-native/src/maps.rs`):**
   - *Before:* `NativeKey::from_raw` cloned an owned `String` on **every** `map.get`, `map.contains`, `map.remove`, and updating `map.set`, plus allocated `Vec<String>` during display formatting.
   - *After:* Replaced `BTreeMap<NativeKey, NativeMapVal>` with typed `MapEntries::{I32, Str, Bool}`, enabling zero-allocation `&str` lookups via `BTreeMap<String, NativeMapVal>::get(ks.as_ref())`, `contains_key`, `remove`, and in-place value updates on existing keys (`get_mut`).
3. **Interpolation Builder Pooling, ASCII Length Fast Path & Direct Output Formatting (`crates/veyxon-rt-native`, `crates/veyxon-std`):**
   - *Before:* Every `"..."` interpolation boxed a fresh `VeyxonStrBuilder` (`Box::into_raw`), allocated unpooled `String` capacity, allocated temporary `String`s in `veyxon_rt_sb_push_f64` and `veyxon_rt_show_{i32,f64}`, ran O(n) `.chars().count()` on ASCII strings, and wrapped non-panicking `retain` / `str_eq` leaves in `catch_unwind`.
   - *After:* Added thread-local `SB_POOL` reuse for `VeyxonStrBuilder` buffers (`LIVE_ALLOCS` still tracks exact `VeyxonStrObj` objects at `0` live allocations on exit), `alloc_heap_str_bytes`, `str::is_ascii()` O(1) length fast paths in both `veyxon-rt-native` and `veyxon-std`, pointer/length fast paths in `veyxon_rt_str_eq`, direct `BufWriter<Stdout>` integer/float formatting in `mem.rs`, and lock-free atomic leaves on `retain` / `str_eq`.
4. **LLVM IR Inlining Visibility & Intrinsic Math Lowering (`crates/veyxon-backend-llvm/src/codegen.rs`):**
   - *Before:* User functions were emitted with external linkage (limiting `--release` IPO/inlining) and `math.{abs,min,max,sqrt}` lowered through external C-ABI calls instead of LLVM instructions/intrinsics.
   - *After:* Emits `define internal ... nounwind` on `@vy_entry` / `@vy_fn_*`, annotates trap declarations with `cold noreturn`, and lowers `math.min`/`math.max` (`i32` `icmp`/`select`, `f64` `@llvm.minnum.f64`/`@llvm.maxnum.f64`), `math.abs` (`i32` `i32::MIN` cold trap + branchless select, `f64` `@llvm.fabs.f64`), and `math.sqrt` (domain check + cold `R005` trap + `@llvm.sqrt.f64`) directly in LLVM IR while retaining 100% checked semantics.

---

## 4. Measured Results (Windows 11 x86-64)

### A. Cross-Engine Comparison (Post-Optimization: `Warmups=2, Runs=10`)

Process startup baseline (`hello_native`): `~7.9–8.3 ms` wall clock across all 4 executables (`Interpreter` `exec = 0.03 ms`, `Bytecode VM` `exec = 0.03 ms`). Memory column (`ws`) shows Peak Working Set KB.

| Workload | Engine | Wall Avg / Med / Min (ms) | Pure Exec Avg / Med / Min (ms) | Peak WS (KB) |
| --- | --- | --- | --- | --- |
| `arith_mix` | Interpreter | 120.91 / 117.99 / 112.41 | 112.43 / 109.44 / 104.37 | 4,848.0 |
| `arith_mix` | Bytecode VM | 44.85 / 44.45 / 43.64 | 36.31 / 35.90 / 35.54 | 5,040.0 |
| `arith_mix` | Native `--debug` | 8.40 / 8.30 / 7.85 | — | 3,248.0 |
| `arith_mix` | Native `--release` | 8.77 / 8.72 / 8.02 | — | 3,416.0 |
| `funcs_fib` | Interpreter | 723.77 / 724.90 / 709.09 | 715.51 / 716.68 / 700.73 | 5,088.0 |
| `funcs_fib` | Bytecode VM | 75.66 / 75.63 / 74.68 | 67.06 / 67.04 / 66.21 | 5,056.0 |
| `funcs_fib` | Native `--debug` | 8.54 / 8.58 / 8.28 | — | 3,368.0 |
| `funcs_fib` | Native `--release` | 8.19 / 8.22 / 7.87 | — | 3,340.0 |
| `strings_work` | Interpreter | 28.00 / 26.19 / 24.54 | 19.01 / 17.53 / 16.67 | 4,852.0 |
| `strings_work` | Bytecode VM | 16.22 / 15.97 / 15.29 | 8.01 / 7.77 / 7.29 | 3,260.0 |
| `strings_work` | Native `--debug` | 11.15 / 11.15 / 10.82 | — | 3,256.0 |
| `strings_work` | Native `--release` | 11.43 / 11.03 / 10.83 | — | 3,236.0 |
| `collections_work` | Interpreter | 30.26 / 29.10 / 28.35 | 21.62 / 20.54 / 20.16 | 5,484.0 |
| `collections_work` | Bytecode VM | 18.51 / 17.93 / 17.30 | 9.93 / 9.32 / 9.28 | 3,408.0 |
| `collections_work` | Native `--debug` | 13.54 / 13.61 / 13.05 | — | 3,212.0 |
| `collections_work` | Native `--release` | 14.99 / 14.50 / 12.58 | — | 3,340.0 |
| `mixed_workload` | Interpreter | 14.87 / 14.00 / 13.52 | 6.26 / 5.56 / 5.20 | 3,424.0 |
| `mixed_workload` | Bytecode VM | 10.03 / 10.02 / 9.62 | 1.71 / 1.66 / 1.59 | 4,404.0 |
| `mixed_workload` | Native `--debug` | 8.82 / 8.65 / 7.98 | — | 3,212.0 |
| `mixed_workload` | Native `--release` | 8.41 / 8.39 / 8.14 | — | 3,408.0 |

> **Note:** On `arith_mix`, `funcs_fib`, and `mixed_workload`, native execution time (`~0.1–1 ms` compute) sits inside Windows ~8 ms process creation overhead, whereas `funcs_fib` completes ~88x faster end-to-end than the Interpreter (`8.19 ms` vs `723.77 ms` wall) and **10.7x** faster in the Bytecode VM pure execution (`67.06 ms` vs `715.51 ms`).

### B. Before vs. After M7.6 Optimization Deltas (Measured Windows Speedups)

#### Bytecode VM Pure Execution (`--bench-timing`, `VEYXON_EXEC_MS`, excluding startup & compilation)
| Workload | Before (`avg / med / min` ms) | After (`avg / med / min` ms) | Speedup (Avg) |
| --- | --- | --- | --- |
| `arith_mix` | 42.33 / 40.92 / 38.29 | 36.31 / 35.90 / 35.54 | **1.17x** (-14.2%) |
| `funcs_fib` | 136.45 / 127.95 / 120.65 | 67.06 / 67.04 / 66.21 | **2.03x** (-50.9%) |
| `strings_work` | 11.94 / 10.58 / 9.38 | 8.01 / 7.77 / 7.29 | **1.49x** (-32.9%) |
| `collections_work` | 13.00 / 12.96 / 12.06 | 9.93 / 9.32 / 9.28 | **1.31x** (-23.6%) |
| `mixed_workload` | 2.02 / 2.03 / 1.87 | 1.71 / 1.66 / 1.59 | **1.18x** (-15.3%) |

#### Heavy Native Workloads (`Native --release -O2`, 1 warmup, 5 runs, clean wall timing without `Start-Sleep` overhead)
*(Baseline heavy numbers before clean wall timing included Windows ~8ms spawn + 15.6ms timer polling overhead; clean wall comparisons below show both pre-M7.6 `-O2` wall and post-M7.6 `-O2` clean wall.)*

| Heavy Native Workload | Before M7.6 `--release` (`avg / min` ms) | After M7.6 `--debug` (`avg / min` ms) | After M7.6 `--release` (`avg / min` ms) | Notes |
| --- | --- | --- | --- | --- |
| `heavy_arith_fib` | 53.66 / 51.02 | 78.69 / 75.81 | **51.36 / 48.83** | `-O2` cuts `--debug` by **35%** (`~43 ms` compute + `~8 ms` Windows spawn; `fib(35)` = 29.86M checked calls) |
| `heavy_strings` | 36.21 / 35.48 | 31.62 / 28.30 | **27.98 / 27.66** | `-22.7%` wall (`SB_POOL` + `alloc_heap_str_bytes` + `.is_ascii()` fast path) |
| `heavy_collections` | 103.70 / 95.82 | 68.28 / 66.69 | **66.07 / 65.42** | **`-36.3%` wall (~1.65x faster compute)** via zero-alloc `MapEntries` lookups/updates |

### C. Compilation Time, Incremental Cache & Binary Sizes (Windows x64)

| Benchmark Metric | Measured Value | Notes |
| --- | --- | --- |
| First `--debug` build (cold) | 789.05 ms | LLVM IR -> `llvm-as` -> `llc -O0` -> MinGW `gcc` + DWARF v4 |
| Cached `--debug` build (hit) | 132.39 ms | **6.0x** speedup (SHA-256 manifest + cached `.exe` copy) |
| First `--release` build (cold) | 490.95 ms | LLVM IR -> `llvm-as` -> `opt -O2` -> `llc -O2` -> `gcc -Wl,--gc-sections -s` |
| Cached `--release` build (hit) | 102.57 ms | **4.8x** speedup |
| Multi-file first build (`examples/modules/main.vy`) | 517.11 ms | 3 `.vy` files + module dependency graph |
| Multi-file cached build (hit) | 99.48 ms | **5.2x** speedup |
| Multi-file entry edit rebuild | 443.62 ms | Invalidates cache cleanly on entry edit |
| Multi-file import edit rebuild | 460.94 ms | Invalidates cache cleanly on transitive import edit |

| Example / Workload | `--debug` Binary Size (Bytes) | `--release` Binary Size (Bytes) | Release Reduction |
| --- | --- | --- | --- |
| `hello_native` | 5,291,035 | 1,018,368 | **-80.8%** |
| `arith_mix` | 5,280,457 | 1,008,128 | **-80.9%** |
| `funcs_fib` | 5,280,592 | 1,006,592 | **-80.9%** |
| `strings_work` | 5,293,595 | 1,019,392 | **-80.8%** |
| `collections_work` | 5,298,221 | 1,020,416 | **-80.7%** |
| `mixed_workload` | 5,296,194 | 1,019,904 | **-80.7%** |

---

## 5. Known Limitations & Next Engineering Opportunities

1. **`Map` / `List` Runtime-ABI Boundary (`Q-020` / Future):** While `Map` lookups no longer allocate `String` keys and `heavy_collections` improved by 36%, `veyxon_rt_list_*` / `veyxon_rt_map_*` calls remain out-of-line C-ABI staticlib calls (cannot inline directly into LLVM loops without LTO across Rust `staticlib` and LLVM IR) and retain checked `AtomicUsize` ARC ops rather than thread-local non-atomic refcounts.
2. **Checked `i32` Overflow Inside Tight Loops:** LLVM enforces signed overflow traps (`@llvm.sadd.with.overflow.i32`) on every `i32` `+`, `-`, `*` operation inside recursive/looping code (`heavy_arith_fib`), trading a small branch check per op for safety (unless bounded range-analysis proves no-overflow in a future milestone).
3. **`windows-x64` Release Size Floor (~1.0 MB):** Even with `-Wl,--gc-sections -s`, linking Rust `std` panicking/formatting + Windows MinGW CRT keeps minimal native `.exe` sizes around ~995 KB–1.0 MB; Linux ELF stripped binaries are tracked separately on `ubuntu-24.04`.
4. **`Q-007` & `Q-020` Remain `OPEN`:** Thread-safe ARC+COW (`ArcBox`), cycle-free restricted nesting (`S015`), and isolated binding semantics continue cleanly without committing final long-term architecture decisions prematurely.

---

## 6. Measured Results (Ubuntu 24.04 Linux x86-64 — CI Run `49725566777`)

### A. Cross-Engine Comparison (`Warmups=2, Runs=10`)

Process startup baseline (`hello_native`): `0.87 ms` Interpreter (`exec 0.00 ms`), `0.90 ms` VM (`exec 0.00 ms`), `0.74 ms` Native `--debug`, **`0.70 ms`** (`min 0.66 ms`) Native `--release`. Memory (`maxrss`) spans `~12,748–13,004 KB` (`ru_maxrss` high-water mark across Python child processes).

| Workload | Engine | Wall Avg / Med / Min (ms) | Pure Exec Avg / Med / Min (ms) |
| --- | --- | --- | --- |
| `arith_mix` | Interpreter | 101.51 / 101.33 / 101.07 | 99.99 / 99.79 / 99.55 |
| `arith_mix` | Bytecode VM | 45.28 / 45.10 / 44.94 | 43.65 / 43.46 / 43.34 |
| `arith_mix` | Native `--debug` | 1.65 / 1.63 / 1.59 | — |
| `arith_mix` | Native `--release` | **1.24 / 1.24 / 1.21** | — |
| `funcs_fib` | Interpreter | 420.04 / 419.81 / 415.97 | 418.46 / 418.25 / 414.44 |
| `funcs_fib` | Bytecode VM | 81.90 / 81.64 / 80.66 | 80.23 / 79.99 / 78.99 |
| `funcs_fib` | Native `--debug` | 1.88 / 1.87 / 1.80 | — |
| `funcs_fib` | Native `--release` | **1.47 / 1.45 / 1.42** | — |
| `strings_work` | Interpreter | 13.91 / 13.91 / 13.70 | 12.46 / 12.45 / 12.34 |
| `strings_work` | Bytecode VM | 6.33 / 6.29 / 6.16 | 5.10 / 5.03 / 4.98 |
| `strings_work` | Native `--debug` | 3.09 / 3.04 / 3.01 | — |
| `strings_work` | Native `--release` | **2.85 / 2.83 / 2.80** | — |
| `collections_work` | Interpreter | 19.26 / 19.26 / 19.13 | 17.64 / 17.62 / 17.51 |
| `collections_work` | Bytecode VM | 10.30 / 10.20 / 10.13 | 8.70 / 8.61 / 8.47 |
| `collections_work` | Native `--debug` | 5.83 / 5.79 / 5.72 | — |
| `collections_work` | Native `--release` | **5.64 / 5.65 / 5.56** | — |
| `mixed_workload` | Interpreter | 4.97 / 4.95 / 4.86 | 3.76 / 3.72 / 3.69 |
| `mixed_workload` | Bytecode VM | 2.71 / 2.69 / 2.65 | 1.52 / 1.51 / 1.50 |
| `mixed_workload` | Native `--debug` | 1.51 / 1.50 / 1.46 | — |
| `mixed_workload` | Native `--release` | **1.44 / 1.43 / 1.40** | — |

On Linux (`ubuntu-24.04`), Native `--release` is **81.9x** faster than Interpreter on `arith_mix` and **285.7x** faster than Interpreter (**55.7x** faster than Bytecode VM) on recursive `funcs_fib`.

### B. Heavy Native Workloads, Compilation & ELF Binary Sizes (Ubuntu 24.04)

- `heavy_arith_fib`: `--debug` `72.72 ms` (`min 72.42`) -> `--release` **`47.76 ms`** (`min 47.71`, `-34.3%`); ELF size `5,572,792 B` -> **`345,088 B`**
- `heavy_strings`: `--debug` `15.29 ms` (`min 15.04`), `--release` **`15.93 ms`** (`min 15.79`); ELF size `5,582,640 B` -> **`357,400 B`**
- `heavy_collections`: `--debug` `46.81 ms` (`min 46.23`), `--release` **`45.48 ms`** (`min 44.94`); ELF size `5,583,040 B` -> **`390,168 B`**
- Compilation / Cache: `--debug` cold `386.96 ms` -> cached `169.10 ms`; `--release` cold `215.82 ms` -> cached `122.14 ms`; multi-file first `263.33 ms` -> cached `117.63 ms` (entry edit `224.12 ms`, import edit `225.51 ms`).
- Workload ELF `--release` sizes: `hello_native` **340,992 B**, `arith_mix` **345,088 B**, `funcs_fib` **340,992 B**, `strings_work` **365,592 B**, `collections_work` **435,224 B**, `mixed_workload` **394,264 B** (`~333–425 KB`, **-92% to -94%** vs ~5.58 MB debug ELF).
