# VEYXON Language Specification

**Status:** v1.2.4 Specification (v1.0.0 Stable published 21 December 2026; Easy Setup line adds ranges, nested lists, `i64`/`f32`, return annotations, block comments, `io`/`convert`/`json`, and sandboxed native `fs`/`env`)  
**Labels:** `CONFIRMED` | `PROPOSED` | `OPEN` | `PENDING_FOUNDER_APPROVAL`

> This specification documents the VEYXON programming language as actually implemented and verified across the workspace compiler, interpreter, bytecode VM, LLVM native backend, browser WebAssembly backend, WASI 0.2 backend, and test suite at Milestone 9.5. Unapproved proposals and open design questions are explicitly marked and are **not** frozen without founder approval.

---

## 1. Overview & Platform Scope

- **Core Vision (`CONFIRMED`, `D-001`–`D-010`):** Simple, readable, English-like syntax with static typing, automatic type inference, automatic memory management by default, security-first design, and a modular standard library, implemented in Rust.
- **Target Platforms (`CONFIRMED`, `D-009`):** Windows (`x86_64-pc-windows-gnu`), Linux (`x86_64-unknown-linux-gnu`), Android (`aarch64-linux-android` ELF executables via NDK r30; APK/JNI deferred), and Web (`wasm32-web` browser/Node and `wasm32-wasip2` WASI 0.2 Component Model).
- **Excluded Platforms (`CONFIRMED`, `D-009`):** macOS and iOS are explicitly excluded.

---

## 2. Lexical Conventions & Source Files

- **File Extension (`CONFIRMED`, `D-021`):** VEYXON source files use the `.ve` extension (`load_project`, `veyxon-cli`). Other extensions are rejected (`M002`).
- **Encoding:** Source files are UTF-8 text. A leading UTF-8 byte-order mark (U+FEFF), as written by some Windows editors, is accepted and ignored. `veyxon-lsp` maps UTF-8 offsets accurately to LSP UTF-16 line/character positions.
- **Comments (`CONFIRMED`, `D-019`):** `#` starts a single-line comment extending to the end of the line. `#= ... =#` is a block comment that may span multiple lines and may nest; an unclosed block comment is error `L007`.
- **Statement Termination (`PROPOSED`, `PENDING_FOUNDER_APPROVAL`):** Statements are newline-terminated; newlines inside `()`, `[]` continue expressions across lines. Semicolons `;` are not part of the implemented grammar.
- **Reserved Keywords (`PROPOSED`, `veyxon-syntax/src/token.rs`):**
  `show`, `if`, `else`, `end`, `repeat`, `times`, `while`, `for`, `in`, `break`, `continue`, `function`, `return`, `var`, `use`, `true`, `false`, `and`, `or`, `not`.
- **String Literals & Interpolation (`CONFIRMED` `{var}`, `PROPOSED` escapes):**
  - Double-quoted strings (`"..."`) support `{expr}` interpolation (`D-018`) and escape sequences `\n`, `\t`, `\r`, `\"`, `\\`, `\{`, `\}` (`lexer.rs`).

---

## 3. Grammar & Block Structure

- **Blocks (`CONFIRMED`, `D-014`):** All compound blocks (`if`, `repeat`, `while`, `for`, `function`) are closed with `end`.
- **Output (`CONFIRMED`, `D-015`):** `show <expr>` prints a single expression followed by a newline.
- **Variables (`CONFIRMED`, `D-016`):**
  - Immutable by default: `name = "Piyush"` or `age: i32 = 22`. Reassignment emits `S003`/`R002`.
  - Mutable with `var`: `var count = 0` or `var nums: List<i32> = []`.
- **Functions (`CONFIRMED`, `D-020`):**
  - Declared with `function name(param1, param2)` (optional `: Type` annotations per parameter) and closed with `end`.
  - Values are returned explicitly with `return <expr>` (or bare `return` / falling off the end for `Unit`).
  - Optional explicit return type annotation: `function add(a, b) -> i32`. Return values are checked against it (`S010`/`R003`); a non-`Unit` annotated function must return a value. Numeric returns widen implicitly (e.g. `i32` value for `-> f64`).
- **Control Flow (`PROPOSED`):**
  - Conditionals: `if <bool_expr> ... [else if <bool_expr> ...]* [else ...] end` (`P-012`).
  - Counted loops: `repeat <i32_expr> times ... end` (negative/zero counts execute 0 iterations).
  - While loops: `while <bool_expr> ... end` (`P-017`).
  - For loops: `for <ident> in <list_expr> ... end` and integer ranges `for <ident> in <start>..<end>` (half-open/exclusive) or `<start>..=<end>` (inclusive) (`P-017`). Range bounds may be `i32` or `i64` (mixed bounds promote to `i64`); empty/reversed ranges run zero iterations. Loop variables are immutable (`S003`) and scoped to the loop body.
  - Loop control: `break` and `continue` target the nearest enclosing `repeat`/`while`/`for` loop.

---

## 4. Expressions & Operator Precedence (`PROPOSED`)

From **lowest** to **highest** precedence (`veyxon-syntax/src/parser.rs`):
1. Logical OR: `or` (short-circuit, `Bool -> Bool -> Bool`)
2. Logical AND: `and` (short-circuit, `Bool -> Bool -> Bool`)
3. Comparisons: `==`, `!=`, `<`, `<=`, `>`, `>=` (return `Bool`; ordering `<`/`<=`/`>`/`>=` apply to numeric types)
4. Additive: `+`, `-` (numeric; `+` also concatenates `String + String`)
5. Multiplicative: `*`, `/`, `%` (numeric)
6. Unary: `-` (numeric negation), `not` (`Bool` negation)
7. Postfix & Primary: calls `f(...)`, member calls `mod.fn(...)`, indexing `xs[i]`, literals, identifiers, `(...)`, `[...]`

Numeric promotion: int+int widens to the wider int, float+float to the wider float, and int+float takes the float operand's type (so `price * 2` works for `price: f64`). Comparisons/equality promote the same way. No implicit lossy coercions (`P-003`): `String + i32` is rejected (`S004`/`R003`); use `"{x}"` interpolation instead.

---

## 5. Type System

- **Confirmed Rules (`CONFIRMED`, `D-003`, `D-017`):**
  - Static typing with automatic type inference and optional `name: Type` annotations.
  - `i32` is a signed 32-bit integer only and rejects strings and decimals at check time.
- **Implemented Primitive Types (`PROPOSED`):**
  - `i32` (default integer literal type when it fits, checked arithmetic: overflow `R005`, div/mod by zero `R006`)
  - `i64` (integer literals beyond `i32` range infer `i64`; checked arithmetic, overflow `R005`)
  - `f32` (scalar single-precision float, e.g. `x: f32 = 1.5`; decimal literals are `f64` and narrow only where an `f32` type is expected)
  - `f64` (default decimal literal type, IEEE-754)
  - `Bool` (`true`, `false`)
  - `String` (UTF-8)
  - `Unit` (functions without a return value)
  - *(Other sized types `i8`/`i16`/`u8`–`u64`, `Char`, `Bytes`, and `Option<T>`/`Result<T, E>` are **not** yet implemented; `OPEN`.)*
- **Implemented Composite Types (`PROPOSED`):**
  - `List<T>` where `T` in `{i32, i64, f32, f64, String, Bool}` or a nested `List<T>` (`P-016`/`P-018`). Empty `[]` requires `List<T>` annotation (`S016`). Zero-based `i32` indexing; out-of-bounds traps with `R013`.
  - `Map<K, V>` where `K` in `{i32, i64, String, Bool}` and `V` is a scalar or `List<T>` (`P-018`). Deterministic sorted key order (`BTreeMap`). Empty maps require `var m: Map<K, V> = map.new()` (`S016`). Missing `map.get` traps with `R016`.
  - Nested lists (`List<List<T>>`, any depth) and list map values (`Map<K, List<V>>`) are supported. Lists/maps of maps or tensors remain rejected (`S015`).
  - `Tensor<i32>`, `Tensor<f32>`, `Tensor<f64>` (`P-031`): rank 1–8 contiguous row-major tensors (`use tensor`), max 512 MiB per tensor.
- **Function Inference (`PROPOSED`, `P-015`):**
  - `veyxon-sema` infers unannotated parameter and return types via bounded fixpoint propagation from call sites and bodies. Conflicting call-site types emit `S014`. Uncalled unannotated functions whose parameter or return types cannot be inferred are rejected statically with `S019` across `check`, `run`, `vm`, and `build` (and `veyxon-ir` independently enforces `IR001` on unresolved types).

---

## 6. Memory & Collection Semantics (`PROPOSED`, `Q-007`, `Q-020`)

- **Automatic Memory Management (`CONFIRMED`, `D-004`):** Managed automatically by default; exact long-term native strategy (`Q-007`) is `OPEN` (currently Hybrid ARC+COW in `veyxon-rt-native` and `veyxon-backend-wasm`, `Rc<TrackedCell<...>>` in Interpreter/VM).
- **Independent Collection Bindings (`P-018`, `Q-020`):** Assigning (`b = a`), reassigning, or passing a `List` or `Map` produces an isolated binding; mutating `b` (`b[0] = v`, `list.push`, `map.set`, etc.) requires `var` and never mutates `a`.
- **Tensors (`P-031`):** All tensor operations are immutable and return new tensors, bounded by atomic live-buffer budgets (`VEYXON_TENSOR_BUDGET_BYTES`).

---

## 7. Modules, Packages & Standard Library (`PROPOSED`)

- **Relative File Imports (`P-010`):** `use "relative.ve"` resolves relative to the importing file within the entry project root, loads each module once (dependency-first), rejects cycles (`M004`) and duplicate top-level functions (`M005`), and imports `function` declarations only.
- **Package Imports (`P-028`):** `use <pkg_name>` resolves dependencies declared in the nearest `veyxon.toml` / `veyxon.lock` (`crates/veyxon-pkg`).
- **Standard Library (`use <module>`):**

| Module | Functions | Target Availability |
| --- | --- | --- |
| `math` | `abs`, `min`, `max`, `sqrt`, `pow` | All backends |
| `string` | `length`, `upper`, `lower`, `contains`, `trim`, `reverse`, `starts_with`, `ends_with`, `replace` (last five since v1.2.2) | All backends |
| `time` | `now` | All backends |
| `list` | `length`, `push`, `pop`, `remove`, `reverse`, `contains` (last two since v1.2.2) | All backends |
| `map` | `new`, `set`, `get`, `contains`, `remove`, `length`, `keys`, `values` | All backends |
| `io` | `input` | Native (Win/Linux/Android), Interpreter, VM (`WASM001` on Web/WASI) |
| `convert` | `to_number`, `to_int`, `to_string` | Native (Win/Linux/Android), Interpreter, VM (`WASM001` on Web/WASI) |
| `json` | `parse`, `stringify`, `is_valid` | Native (Win/Linux/Android), Interpreter, VM (`WASM001` on Web/WASI) |
| `fs` | `read_text`, `write_text`, `exists`, `list_dir`, `size` | Native (Win/Linux/Android), Interpreter, VM — sandboxed to the program folder (`VEYXON_FS_ROOT` or cwd; outside paths `R021`); `wasm32-wasip2` via Wasmtime `--dir`; `WASM001` on Web |
| `env` | `get`, `exists` | Native (Win/Linux/Android), Interpreter, VM — allowlist only (`VEYXON_ALLOW_ENV`; otherwise `R021`); `wasm32-wasip2` via Wasmtime `--env`; `WASM001` on Web |
| `net` | `resolve`, `tcp_send`, `udp_send` | Native (Win/Linux/Android), Interpreter, VM (`WASM001` on Web/WASI) |
| `http` | `get`, `get_status`, `get_with_timeout`, `post`, `post_status` | Native (Win/Linux/Android), Interpreter, VM (`WASM001` on Web/WASI) |
| `crypto` | `sha256_hex`, `sha512_hex`, `hmac_sha256_hex`, `random_hex`, `ed25519_verify`, `constant_time_eq` | Native (Win/Linux/Android), Interpreter, VM (`WASM001` on Web/WASI) |
| `tensor` | `zeros`, `ones`, `full`, `from_list`, `to_f32`, `to_f64`, `add`, `sub`, `mul`, `div`, `matmul`, `reshape`, `sum`, `shape`, `rank`, `numel`, `dtype`, `at` | Native (Win/Linux/Android), Interpreter, VM, `wasm32-wasip2` (`WASM001` on `wasm32-web`) |

> **Network Permission Sandbox (M9.6.1, `D-024` / `D-025`):** Standalone `.ve` files and `veyxon.toml` projects without `[permissions.network]` default to **deny-all** (`R024`). Projects opt in via `[permissions.network]` in the entry project's root `veyxon.toml` (inherited by all modules and `use <pkg>` dependencies); standalone `.ve` scripts opt in via `--allow-net[=HOSTS]` or `VEYXON_NET_ALLOW`. By default `allow_private = false`, `allow_redirects = false`, and `allow_wildcards = false`, and `VEYXON_NET_*` env controls can only narrow (never widen) manifest policy. See [NETWORK_RUNTIME_DESIGN.md](./NETWORK_RUNTIME_DESIGN.md) for the exact threat boundary (VEYXON-managed APIs only, not OS-level isolation).

---

## 7A. Structs, Result-Style Errors & Namespaced Imports (v1.2)

- **Structs (`Q-006`):** `struct Name` declares typed fields (`i32`, `i64`, `f32`, `f64`, `String`, `Bool`) and methods (`function m(self, ...)`); no inheritance, composition instead. Values are created with the constructor `Name(args...)`, fields are read/written as `p.field`, methods called as `p.m(...)`. Implementation: desugared at parse time onto `Map<String, String>` plus plain functions, so interpreter, VM, and native behaviour are identical (conformance-tested). The receiving variable of a struct-returning call should be annotated (`q: Point = make()`) for field/method access.
- **Result-style errors (`Q-005`):** `return error "message"` returns an error result; a function returning an error anywhere returns a result from every path. Callers test `result is error` / `is not error`, read `result.message`, and read the ok value as text via `result.value` (convert with `convert.to_int` / `convert.to_number` for arithmetic). No exceptions; programs not using `error` are unchanged.
- **Namespaced imports (`Q-017`):** `import math` (standard library) and `import helpers` (loads `helpers.ve`, calls via `helpers.fn(...)`). Internals stay private by convention: only functions are imported, top-level statements in imported files do not run. The legacy `use` forms remain supported.
- **Playground:** `playground/index.html` is a static, no-login browser playground for the core language.

## 7B. v1.2.2 Additions

- **String helpers:** `string.trim(text)` removes leading/trailing whitespace; `string.reverse(text)` reverses the text; `string.starts_with(text, prefix)` and `string.ends_with(text, suffix)` return `Bool`; `string.replace(text, from, to)` replaces every occurrence of `from` with `to`, and an empty `from` returns `text` unchanged.
- **List helpers:** `list.reverse(xs)` reverses the list **in place** (a mutation, so `xs` must be a `var` binding, like `list.push`); `list.contains(xs, value)` returns `Bool` and does not modify the list.
- **Project scaffolding:** `veyxon new <name>` creates `<name>/` containing `main.ve`, `README.md`, and `veyxon.toml` (project name and version), and refuses to overwrite an existing non-empty folder.
- **Playground parity:** the browser playground implements the same seven new functions (`use string` / `import string` included).

## 8. Diagnostics & Error Model (`CONFIRMED` format, v1.2 Result-style errors)

All stages emit structured diagnostics (`veyxon-diag`) with code, file, line/column, message, and fix hint:
- `L*`: Lexer errors | `P*`: Parser errors | `M*`: Module/import errors | `S*`: Semantic/type errors
- `IR*`: Typed IR errors | `VM*`: Bytecode VM errors | `LLVM*`: Native backend errors | `WASM*`: WebAssembly/WASI errors
- **"Did you mean ...?" suggestions (v1.2.2):** an undefined variable/function, an unknown standard-library module/function, or an unknown CLI command includes the closest known name as a suggestion in plain English, when one is close enough.
- `R*`: Runtime traps (`R005` overflow, `R006` div/mod zero, `R013` list OOB, `R016` missing map key, `R021`–`R023` capability traps (fs/env sandbox and allowlist), `R036` input end-of-file, `R037` conversion, `R038` JSON, `R024`–`R026` net/http/crypto errors, `R030`–`R035` tensor errors)

---

## 9. V1.0 Scope & Compatibility Contract (`CONFIRMED` policy `D-023` / `D-024`)

### V1.0 Feature Classification (`D-023`)
- **Supported in V1.0:** Core confirmed syntax (`D-014`–`D-021`), `i32`/`f64`/`Bool`/`String`/`Unit`, `if`/`else if`/`else`, `repeat`/`while`/`for` + ranges, `break`/`continue`, fixpoint function inference, `List<T>`, `Map<K, V>`, `math`/`string`/`time`/`list`/`map`, relative `.ve` modules, `veyxon {run, check, vm, build, test, lsp, pkg}`.
- **Supported with Documented Limitations:** `use <pkg>` flat top-level function import (`Q-017`), `android-arm64` ELF executable cross-compilation (no APK/JNI), `net`/`http`/`crypto` synchronous bounded APIs (enforced by M9.6.1 manifest/standalone network sandbox `D-024`/`D-025` for VEYXON-managed APIs; not OS-level isolation), `fs`/`env` (sandboxed/allowlisted on Native, Interpreter, and VM; capability-scoped on `wasm32-wasip2`), `tensor` (CPU rank 1–8 contiguous only). Platform capabilities are **not** identical across Windows, Linux, Android, and Web; each backend's verified limitations are documented in [ARCHITECTURE.md](./ARCHITECTURE.md).
- **Deferred Beyond V1.0:** `async`/`await`, WASI 0.3 `stream<T>`, OOP (`structs`/`classes`/`traits`, `Q-006`), `Result<T, E>` / exceptions (`Q-005`), `Option<T>` (`P-004`), sized integer types (`i8`–`u64`), Android APK/Gradle/JNI, GPU/BLAS tensors.
- **Not Supported:** macOS and iOS (`D-009`), dynamic `Any` (`Q-008`), inline `unsafe` FFI syntax.

### Compatibility Policy (`CONFIRMED`, `D-023`)
- **Source Compatibility:** V1.x minor releases preserve valid V1.0 `.ve` programs using `CONFIRMED` syntax and V1.0 stdlib APIs; `PROPOSED` modules may evolve until frozen, and future V1.x releases will continue adding libraries, language features, and platform improvements.
- **Compiler/Binary Compatibility:** Diagnostic wording and internal IR/bytecode formats (`veyxon ir`, `veyxon bytecode`) are not guaranteed stable across minor releases.
- **Target Runtime Compatibility:** Platform support is strictly per the verified target matrix in [ARCHITECTURE.md](./ARCHITECTURE.md) and [OPEN_SOURCE_READINESS.md](./OPEN_SOURCE_READINESS.md).
- **V1.0 Release Gate (`D-024` / `D-025`):** Manifest-level network sandboxing (`L-03`) is implemented and verified in M9.6.1 (`30b11ea`); M9.6.2 prepares `1.0.0-rc.1` distributables, and stable `v1.0.0` was published on 21 December 2026; deferred legal items are tracked in [OPEN_SOURCE_READINESS.md](./OPEN_SOURCE_READINESS.md).
