# VEYXON — AI Guide

> Same content as `llms.txt` in the repo root, kept here for browsing.

VEYXON is a beginner-friendly programming language (files end in `.ve`).
A beginner learns it, an AI writes it, the compiler checks first.
This file is the whole language in one place. Only use features listed here;
do not invent syntax. Full guide: USER_GUIDE.md. Examples: examples/.

## Rules for writing VEYXON

- Blocks close with `end`. No braces, no semicolons.
- Variables are immutable by default; use `var` only when the value changes.
- Print with `show`. String interpolation: `"Hello, {name}"`.
- Comments: `# line` and `#= block =#`.
- After writing code, verify it: `veyxon check --json file.ve`
  (machine-readable errors: code, message, file, line, column, hint).
  Format with `veyxon fmt file.ve`.

## Basics

```veyxon
name = "World"
age: i32 = 22
var score = 100
score = score + 25
pi = 3.14159
is_ready = true
show "Hello, {name}. age={age} score={score}"
```

Types: `i32`, `i64`, `f32`, `f64`, `Bool`, `String`, `List<T>`, `Map<K, V>`.
Types are inferred when omitted.

## Conditions and loops

```veyxon
if age >= 18
    show "Adult"
else if age >= 13
    show "Teen"
else
    show "Minor"
end

var n = 1
while n <= 3
    show n
    n = n + 1
end

for i in 1..4
    show i
end

repeat 5 times
    show "Hello"
end
```

`1..4` is 1,2,3; `1..=4` is 1,2,3,4. `break` and `continue` work in loops.

## Functions

```veyxon
function add(a, b)
    return a + b
end

show add(10, 20)
```

Parameter/return types are inferred; annotations allowed: `function add(a: i32, b: i32) -> i32`.

## Collections

```veyxon
use list
use map

var nums: List<i32> = [10, 20, 30]
list.push(nums, 40)
show "length={list.length(nums)}, first={nums[0]}"

var ages: Map<String, i32> = map.new()
map.set(ages, "Alice", 25)
show map.get(ages, "Alice")
```

Assigning a collection copies it: mutating the copy never changes the original.

## Structs, errors, imports (v1.2)

```veyxon
struct Point
    x: i32
    y: i32
end

var p = Point(3, 4)
show p.x
```

Error handling is Result-style, no exceptions: `return error "message"`,
check with `if result is error`, read `result.message` / `result.value`.
Imports: `use "math_utils.ve"` (local file) or `import helpers` then
`helpers.add(...)`. Standard library modules are loaded with `use <name>`.

## Standard library (verified modules)

`io` (io.input), `convert` (to_int, to_number, to_string), `json`
(parse, stringify, is_valid), `fs` (read_text, write_text, exists — inside
the program folder only), `env` (only names in VEYXON_ALLOW_ENV), `list`,
`map`, `string`, `math`, `time`, `web`, `net`, `http`, `crypto`, `tensor`.
Network needs permission (manifest `[permissions.network]` or `--allow-net`).

## Website (v1.3)

```veyxon
use web
use map

web.listen(8080)
while true
    req = web.next()
    if map.get(req, "path") == "/"
        web.html("<h1>Hello from VEYXON</h1>")
    else if map.get(req, "path") == "/api/hello"
        web.json(data)
    else
        web.not_found()
    end
end
```

`web.next()` gives a map: method, path, query, body. Answer once per
request: `web.html`, `web.text`, `web.json`, `web.file` (static, program
folder only), `web.respond(status, content_type, body)`, `web.not_found()`.
Limits: one request at a time, localhost only, no HTTPS yet, runs via
`veyxon run`/`vm` (native `veyxon build` does not support `web` yet).

## AI models (v1.4)

```veyxon
use ai
answer = ai.ask("gpt-4o-mini", "Explain gravity in one simple line")
show answer
```

Key is the user's own, from env `VEYXON_AI_KEY` (never in code).
Endpoint defaults to OpenAI; `VEYXON_AI_URL` or
`ai.ask_at(url, model, prompt)` selects any OpenAI-compatible
provider. Network permission applies. Limits: one prompt, no
streaming/history, interpreter/VM only.

## Desktop UI (v1.4)

```veyxon
use ui
ui.window("Counter")
ui.label("count", "0")
ui.button("plus", "+1")
while true
    event = ui.next()
    if event == "close"
        ui.close()
    end
end
```

Widgets: `ui.label(id,text)`, `ui.button(id,text)`,
`ui.input(id,text)`, read/update `ui.get(id)`/`ui.set(id,text)`.
`ui.next()` returns clicked button id or "close". Tiny-app:
egui rendering, no browser engine. Limits: one window, vertical
stack, no images/layouts yet, interpreter/VM only.

## Commands

- `veyxon file.ve` / `veyxon run file.ve` — run (interpreter)
- `veyxon vm file.ve` — bytecode VM
- `veyxon check [--json] file.ve` — static checks + inferred `needs`/`fails` labels + manifest permission check; `--json` includes `effects`/`permissions`. Optional `# needs: file` / `# fails: no` label above a function is verified; false label = error
- `veyxon fmt [--check] [--compact] file.ve` — formatter (4-space, comments preserved); `--compact` = token-efficient canonical form, same meaning
- `veyxon build file.ve --release` — native binary via LLVM
- `veyxon new myapp` — new project
- `veyxon test file_test.ve` — run `test_*` functions with assert/assert_eq
- `veyxon pkg init|add|install|verify|publish` — packages; official index:
  https://github.com/piyushverma70/veyxon-registry (SHA-256 verified)
- `veyxon doctor` — check install and tools

## Honest limits

No ownership/borrow checker (runtime ARC/copy-on-write). No async/await.
Unsigned release binaries. Mobile APK is roadmap, not shipped.
