# VEYXON User Guide & Beginner Tutorial

> **Status:** v1.3.0 (Easy Setup line; v1.0.0 Stable published 21 December 2026) — See [INSTALL.md](./INSTALL.md) for prebuilt Windows (`.exe`/`.msi`) and Linux (`.deb`/`.tar.gz`) installation, IDE extension setup (`veyxon-extension-1.3.0.vsix`), and optional compiler prerequisites.

---

## 1. Installing or Building VEYXON

For prebuilt v1.3.0 Windows and Linux packages, see [INSTALL.md](./INSTALL.md). The Windows installer is graphical; Linux installation is command-based.

To build from source (`1.100.1` Rust toolchain pinned in CI):

```powershell
# Clone and build the release CLI and native static runtime
cargo build --release --locked -p veyxon-rt-native -p veyxon-cli
# Binary output: target/release/veyxon (or target/release/veyxon.exe on Windows)
```

- **Native compilation (`veyxon build`)** uses LLVM (`llvm-as`, `opt`, `llc`) and a target C linker. Release packages bundle the LLVM tools (and, on Windows, the MinGW-w64 linker subset) under `<install>/tools/` when they are available at packaging time, and `veyxon doctor` checks the bundled tools first — so a separate install is usually not needed. Building from source uses:
  - Windows x64: MinGW-w64 `gcc`
  - Linux x64: `gcc` / `cc` / `clang` + `libc6-dev`
  - Android ARM64 (`--target android-arm64`): Android NDK r30+ + Rust `aarch64-linux-android` target
  - Web (`--target wasm32-web`): `wasm-ld` (plus Node.js or browser to run)
  - WASI 0.2 (`--target wasm32-wasip2`): Rust `wasm32-wasip2` target + `wasm-component-ld` + `wasm-tools` / `wasmtime`

---

## 2. Hello World & Starter Program

Create `hello.ve`:

```veyxon
name = "World"
show "Hello, {name}"

function add(a: i32, b: i32)
    return a + b
end

show add(10, 20)
```

Or start a whole project folder in one command (new in v1.2.2): `veyxon new myapp` creates `myapp/` with a starter `main.ve`, a `README.md`, and a `veyxon.toml` holding the project name and version. It refuses to overwrite an existing non-empty folder, so your files are never replaced by accident.

Run it directly with the interpreter, static checker, bytecode VM, or native builder:

```powershell
veyxon check hello.ve
veyxon hello.ve
veyxon vm hello.ve
```

AI tools: `llms.txt` (repo root) teaches the whole language in one file, and `veyxon check --json hello.ve` prints machine-readable results (code, message, file, line, column, hint) so an AI can fix errors in one try. `veyxon check` also infers per-function labels (`needs` file/network/env, `fails`) transitively and verifies optional `# needs: file` / `# fails: no` comment labels above functions — a false label is an error (SEC001/SEC002). If code needs network but `veyxon.toml` does not grant it, check fails (SEC003); `--json` includes `effects` and `permissions`.

Format your code with the built-in formatter (v1.3): `veyxon fmt hello.ve` rewrites the file with standard 4-space indentation, and `veyxon fmt --check hello.ve` only reports whether it is already formatted (useful in CI). Comments are preserved. `veyxon fmt --compact hello.ve` writes the compact canonical form (no indentation or blank lines, minimal spacing, same meaning, comments kept) for token-efficient AI reading/writing; plain `veyxon fmt` restores the readable form. `--compact` works with `--check`.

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

Nested lists such as `[[1, 2], [3, 4]]` are supported (since v1.1.0), as are ranges `1..10` / `1..=10`, `i64` and `f32` types, return-type annotations (`-> i32`), and multi-line comments `#= ... =#`.

---

## 7. Input, Conversion, JSON & Files

Ask the user and convert the answer:

```veyxon
use io
use convert

name = io.input("Your name: ")
age = convert.to_int(io.input("Your age: "))
show "Hello, {name}. Next year you will be {age + 1}."
show convert.to_number("42.5") * 2
show convert.to_string(42)
```

Invalid number text stops the program with a clear error (`R037`); end-of-input on `io.input` reports `R036`.

JSON (values are kept as text, nested values as compact JSON text; input limit 1 MiB, depth limit 32):

```veyxon
use json
use map

data = json.parse("\{\"name\": \"Piyush\", \"age\": 25}")
show map.get(data, "name")
show json.is_valid("\{\"ok\": true}")
show json.stringify(data)
```

Files and environment are safe by default: `fs` only works **inside the program folder** (the current directory, or `VEYXON_FS_ROOT` when set) — paths outside it are rejected (`R021`). `env` only reads names listed in `VEYXON_ALLOW_ENV` (comma-separated).

```veyxon
use fs

fs.write_text("notes.txt", "Hello from VEYXON")
show fs.read_text("notes.txt")
show fs.exists("notes.txt")
```

---

### Your first website (v1.3)

```veyxon
use web
use map

web.listen(8080)

while true
    req = web.next()
    if map.get(req, "path") == "/"
        web.html("<h1>Hello from VEYXON</h1>")
    else
        web.not_found()
    end
end
```

Run it with `veyxon run website.ve`, then open `http://127.0.0.1:8080/`.
`web.next()` waits for one browser request and gives a map with `method`,
`path`, `query`, and `body` — route with normal `if` / `else if` on the path.
Answer each request exactly once: `web.html(text)`, `web.text(text)`,
`web.json(map)`, `web.file("public/style.css")` for static files (inside the
program folder only), `web.respond(status, content_type, body)` for full
control, or `web.not_found()`. `web.port()` returns the listening port and
`web.close()` stops the server. Full example: `examples/web/website.ve`.

Honest limits: one request at a time, localhost only, no HTTPS yet, and it
runs with `veyxon run` / `veyxon vm` (native `veyxon build` does not support
`web` yet and says so clearly).

---

## 8. Modules, Packages & Testing

Import functions from a local file:

```veyxon
use "math_utils.ve"
show add(2, 3)
```

Or manage dependencies with `veyxon pkg`:

```powershell
veyxon pkg init --name my_app
veyxon pkg add math_utils --path ../math_utils
veyxon pkg install
veyxon pkg verify
```

Install reads the official index from the public `veyxon-registry` repo by
default (SHA-256 verified). Publish into a clone of that registry repo
(official packages) or your own git repo (user packages), then commit:

```powershell
veyxon pkg publish --registry-dir registry
```

```toml
[registries.veyxon]
url = "https://raw.githubusercontent.com/piyushverma70/veyxon-registry/main"
require_signatures = false
```

Run tests in `*_test.ve` files (`test_*` zero-parameter functions using `assert` / `assert_eq`):

```powershell
veyxon test examples/stdlib/math_test.ve
```

---

## 9. Execution Targets & Limitations

- `veyxon file.ve` / `veyxon run file.ve` — Tree-walk interpreter.
- `veyxon vm file.ve` — Register bytecode VM.
- `veyxon build file.ve --release` — Native executable via LLVM.
- `veyxon build file.ve --target android-arm64 --release` — Android ARM64 ELF executable (CLI/ADB `/data/local/tmp` only; no APK/JNI yet).
- `veyxon build file.ve --target wasm32-web` — Browser/Node WebAssembly (`io`, `convert`, `json`, `fs`, `env`, `net`, `http`, `crypto`, `tensor` are disabled with `WASM001`).
- `veyxon build file.ve --target wasm32-wasip2` — WASI 0.2 Component Model (supports capability-scoped `fs` and `env` via Wasmtime `--dir` / `--env`, plus `tensor`).
- `veyxon lsp` — Language Server Protocol over stdio for IDE integration.
- `veyxon repl` — Interactive REPL.

---

## 10. Structs, Error Handling & Namespaced Imports (v1.2)

### Structs + methods

```veyxon
struct Point
    x: i32
    y: i32
    function sum(self)
        return self.x + self.y
    end
end

var p = Point(3, 4)
show p.x        # 3
show p.sum()    # 7
p.x = 10
show p.sum()    # 14
```

Field types: `i32`, `i64`, `f32`, `f64`, `String`, `Bool`. Methods take
`self` as the first parameter. A struct value can be passed to a function
with a struct-typed parameter (`function show_point(p: Point)`) and returned
from a function; annotate the receiving variable (`q: Point = make_point()`)
so field and method access know the type. There is no inheritance — use
composition (a struct field holding another value) instead.

### Error handling (Result-style, no exceptions)

```veyxon
function divide(a, b)
    if b == 0
        return error "Cannot divide by zero"
    end
    return a / b
end

result = divide(10, 0)
if result is error
    show result.message
else
    show result.value
end
```

A function that returns `error "..."` anywhere returns a result from every
path. Check it with `is error` / `is not error`, read the message with
`.message`, and the ok value with `.value` (text form — use
`convert.to_int(result.value)` / `convert.to_number(result.value)` for
arithmetic). Programs that never use `error` behave exactly as before.

### Namespaced imports

```veyxon
import math
import helpers

show math.abs(0 - 5)
show helpers.add(10, 20)
```

`import math` loads a standard-library module; `import helpers` loads
`helpers.ve` from the same folder and calls its functions through the
`helpers.` namespace. The older `use math` / `use "helpers.ve"` forms keep
working.

### Online playground

The `playground/` folder is a static page (no account, no server): open
`playground/index.html` in a browser, write VEYXON code, and press Run. It
covers the core language including structs, error handling, and
`import math`.

> Note: struct numeric-field reads and result-value conversion use the
> `convert` module, which is unavailable on the `wasm32-web` target
> (`WASM001`); struct/error programs run on the interpreter, VM, and native
> Windows/Linux/Android targets.

---

## 11. What's New in v1.2.2

### Friendlier errors: "Did you mean ...?"

When a name is mistyped, VEYXON now suggests the closest match in plain
English. This covers undefined variables and functions, unknown
standard-library modules and functions, and unknown CLI commands:

```text
veyxon chek hello.ve
# Unknown command 'chek'. Did you mean 'check'?
```

### New string and list helpers

```veyxon
use string
use list

show string.trim("  hello  ")            # hello
show string.reverse("veyxon")            # noxyev
show string.starts_with("veyxon", "vey") # true
show string.ends_with("veyxon", "xon")   # true
show string.replace("one two one", "one", "three") # three two three

var numbers = [1, 2, 3]
list.reverse(numbers)                    # reverses in place: [3, 2, 1]
show numbers
show list.contains(numbers, 2)           # true
```

Notes:

- `string.trim` removes spaces (and other whitespace) from both ends.
- `string.replace(text, from, to)` replaces every occurrence of `from`;
  if `from` is empty (`""`), the text is returned unchanged.
- `list.reverse` changes the list itself (like `list.push`), so the list
  must be declared with `var`. `list.contains` only reads the list.
- The same seven functions work in the online playground.

### Installer fix (Windows)

The graphical installer window no longer hangs or opens off-screen on
smaller displays: the window is smaller (it fits a 1024×768 screen), opens
visible and centered, and falls back to software rendering when GPU
rendering is unavailable.
