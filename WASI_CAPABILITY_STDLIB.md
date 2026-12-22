# VEYXON WASI Capability-Scoped Standard Library (`fs` & `env`)

> **Status:** Implemented in Milestone 8.5 (`--target wasm32-wasip2`, `PROPOSED` under `P-025`; `Q-022` remains `OPEN`).

## 1. Overview

VEYXON's `fs` and `env` standard library modules provide **capability-scoped** filesystem and environment access exclusively on targets that enforce host-granted permissions (`--target wasm32-wasip2` / WASI 0.2). Host execution targets without a capability sandbox (`veyxon run`, `veyxon vm`, `veyxon build` native, and `wasm32-web`) reject `fs.*` and `env.*` rather than silently leaking unrestricted host access.

## 2. API Signatures (`PROPOSED`)

### `use fs`
| Function | Signature | Behavior & Errors |
| --- | --- | --- |
| `fs.read_text` | `(path: String) -> String` | Reads UTF-8 file in a preopened directory; traps `R021` (permission/invalid path) or `R022` (not found / invalid UTF-8 / I/O). |
| `fs.write_text` | `(path: String, content: String) -> Unit` | Writes/truncates UTF-8 text in a writable preopened directory; traps `R021` / `R022` on denial or I/O error. |
| `fs.exists` | `(path: String) -> Bool` | Returns `true` if `path` is accessible in a preopened directory, `false` otherwise; traps `R021` on empty/NUL/invalid UTF-8 paths. |
| `fs.list_dir` | `(path: String) -> List<String>` | Returns lexicographically sorted entry names in `path`; traps `R021` / `R022` on denial or I/O error. |
| `fs.size` | `(path: String) -> i32` | Returns file byte size as `i32`; traps `R005` if `> i32::MAX` or `R021` / `R022` on denial or I/O error. |

### `use env`
| Function | Signature | Behavior & Errors |
| --- | --- | --- |
| `env.exists` | `(name: String) -> Bool` | Returns `true` if `name` was explicitly granted to the WASI runtime (including empty `""`), `false` otherwise. |
| `env.get` | `(name: String) -> String` | Returns UTF-8 value of `name`; traps `R023` if not set/permitted or invalid UTF-8. |

## 3. Permission Model & Wasmtime Execution

Wasmtime enforces deny-by-default isolation:
- **Zero grants by default:** Running `wasmtime run app.wasm` grants **no** directories and **no** host environment variables.
- **Explicit directory preopens (`--dir`):**
  ```powershell
  wasmtime run --dir "./wasi-test::/sandbox" app.wasm
  ```
  Path traversal (`/sandbox/../secret.txt`) and host absolute paths (`C:\Windows\...`, `/etc/passwd`) are blocked by WASI's preopen capability boundary (`R021`/`R022`).
- **Explicit environment passing (`--env`):**
  ```powershell
  wasmtime run --env VEYXON_TEST=hello --env VEYXON_EMPTY= app.wasm
  ```
  Unlisted host environment variables remain invisible to the component (`env.exists` returns `false`, `env.get` traps `R023`).

## 4. Backend Compatibility Matrix

| Backend | `fs.*` / `env.*` Behavior | Diagnostic |
| --- | --- | --- |
| `wasm32-wasip2` (WASI 0.2) | **Supported** (capability-scoped via Wasmtime `--dir` / `--env`) | `R021`/`R022`/`R023` on runtime denial/missing |
| `wasm32-web` (Browser/Node) | **Rejected at compile time** | `WASM001` |
| Native LLVM (`windows-x64` / `linux-x64`) | **Rejected at compile time** | `LLVM001` |
| Tree-walk Interpreter | **Rejected safely** | `R021` |
| Bytecode VM | **Rejected safely** | `R021` |

## 5. Limitations & Future Work

- No networking, HTTP, `async`/`await`, or WASI 0.3 `stream<T>` support yet.
- `fs.size` returns `i32` (files `> 2 GiB` trap with `R005` until `i64` / `Result<T, E>` lands).
- Future `wasm32-web` `fs` support would require an explicit OPFS / File System Access API capability bridge.
