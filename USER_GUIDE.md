# VEYXON User Guide & Beginner Tutorial

> **Status:** v1.0.0 Stable (published 21 December 2026) — See [INSTALL.md](./INSTALL.md) for prebuilt Windows (`.exe`/`.msi`) and Linux (`.deb`/`.tar.gz`) installation, IDE extension setup (`veyxon-extension-1.0.0.vsix`), and optional compiler prerequisites.

---

## 1. Installing or Building VEYXON

For prebuilt v1.0.0 Stable Windows and Linux packages, see [INSTALL.md](./INSTALL.md).

To build from source (`1.100.1` Rust toolchain pinned in CI):

```powershell
# Clone and build the release CLI and native static runtime
cargo build --release --locked -p veyxon-rt-native -p veyxon-cli
# Binary output: target/release/veyxon (or target/release/veyxon.exe on Windows)
```

- **Native compilation (`veyxon build`)** additionally requires LLVM (`llvm-as`, `opt`, `llc`) and a target C linker:
  - Windows x64: MinGW-w64 `gcc`
  - Linux x64: `gcc` / `cc` / `clang` + `libc6-dev`
  - Android ARM64 (`--target android-arm64`): Android NDK r30+ + Rust `aarch64-linux-android` target
  - Web (`--target wasm32-web`): `wasm-ld` (plus Node.js or browser to run)
  - WASI 0.2 (`--target wasm32-wasip2`): Rust `wasm32-wasip2` target + `wasm-component-ld` + `wasm-tools` / `wasmtime`

---

## 2. Hello World & Starter Program

Create `hello.vy`:

```veyxon
name = "World"
show "Hello, {name}"

function add(a: i32, b: i32)
    return a + b
end

show add(10, 20)
```

Run it directly with the interpreter, static checker, bytecode VM, or native builder:

```powershell
veyxon check hello.vy
veyxon hello.vy
veyxon vm hello.vy
```

Expected output:

```text
Hello, World
30
```

---

## 3. Variables, Types & Mutability

Variables are **immutable by default**. Use `var` when a variable must change:

```veyxon
language = "VEYXON"          # String (inferred)
age: i32 = 22               # Explicit 32-bit signed integer
var score = 100             # Mutable i32
score = score + 25
pi = 3.14159                # f64
is_ready = true             # Bool

show "{language}: age={age}, score={score}, pi={pi}, ready={is_ready}"
```

---

## 4. Conditions & Loops

All blocks close with `end`:

```veyxon
var n = 1
while n <= 3
    if n == 2
        show "two"
    else if n == 3
        show "three"
    else
        show "one"
    end
    n = n + 1
end

for i in 1..4
    show i
end
```

`1..4` iterates `1, 2, 3` (half-open); `1..=4` iterates `1, 2, 3, 4` (inclusive). Use `break` and `continue` inside loops.

---

## 5. Functions & Type Inference

Functions use `function` and explicit `return`. Parameter and return types are inferred automatically from call sites when omitted:

```veyxon
function add(a, b)
    return a + b
end

show add(10, 20)
```

---

## 6. Collections (`List<T>` and `Map<K, V>`)

Collections have **independent binding semantics**: assigning `b = a` and mutating `b` never modifies `a`. Mutations require `var`:

```veyxon
use list
use map

var nums: List<i32> = [10, 20, 30]
list.push(nums, 40)
show "length={list.length(nums)}, first={nums[0]}"

var ages: Map<String, i32> = map.new()
map.set(ages, "Alice", 25)
show "alice={map.get(ages, "Alice")}"
```

*(Note: Nested collections like `List<List<i32>>` are not yet supported.)*

---

## 7. Modules, Packages & Testing

Import functions from a local file:

```veyxon
use "math_utils.vy"
show add(2, 3)
```

Or manage dependencies with `veyxon pkg`:

```powershell
veyxon pkg init --name my_app
veyxon pkg add math_utils --path ../math_utils
veyxon pkg install
veyxon pkg verify
```

Run tests in `*_test.vy` files (`test_*` zero-parameter functions using `assert` / `assert_eq`):

```powershell
veyxon test examples/stdlib/math_test.vy
```

---

## 8. Execution Targets & Limitations

- `veyxon file.vy` / `veyxon run file.vy` — Tree-walk interpreter (supports all non-WASI-exclusive modules).
- `veyxon vm file.vy` — Register bytecode VM.
- `veyxon build file.vy --release` — Native executable via LLVM.
- `veyxon build file.vy --target android-arm64 --release` — Android ARM64 ELF executable (CLI/ADB `/data/local/tmp` only; no APK/JNI yet).
- `veyxon build file.vy --target wasm32-web` — Browser/Node WebAssembly (`fs`, `env`, `net`, `http`, `crypto`, `tensor` are disabled with `WASM001`).
- `veyxon build file.vy --target wasm32-wasip2` — WASI 0.2 Component Model (supports capability-scoped `fs` and `env` via Wasmtime `--dir` / `--env`, plus `tensor`).
- `veyxon lsp` — Language Server Protocol over stdio for IDE integration.
- `veyxon repl` — Interactive REPL.
