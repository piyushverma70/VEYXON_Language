# VEYXON Language Server Protocol (LSP) Design

> **Status:** Implemented in Milestone 8.7 (`crates/veyxon-lsp`, `veyxon lsp`, `editors/veyxon-language-support/`, `PROPOSED` under `P-027`).

## 1. Architecture

`crates/veyxon-lsp` implements an LSP 3.17 server over stdio (`stdin`/`stdout` JSON-RPC with `Content-Length` framing, logs on `stderr` only) using `lsp-server` (`0.10.0`), `lsp-types` (`0.97.0`), and `serde_json`. It reuses `veyxon-syntax`, `veyxon-sema` (`Checker::check_for_lsp`), `veyxon-diag`, and `veyxon-std` directly—no duplicate parser or type checker is maintained.

## 2. CLI Command

```powershell
veyxon lsp
```

Starts the language server over stdio, exits `0` after `shutdown` -> `exit` (detaching the `stdin` reader thread so Windows parents that keep `stdin` open do not hang), and exits `1` if `exit` is received without `shutdown`.

## 3. Supported Protocol Capabilities

- **Document Sync:** `TextDocumentSyncKind::FULL` (`didOpen`, `didChange`, `didClose`) with stale-version filtering (`version < existing.version` ignored) and unchanged-buffer skip.
- **Diagnostics:** `textDocument/publishDiagnostics` mapping 1-based `char` `Span`s to 0-based UTF-16 `Range`s (tested with ASCII, Hindi, and surrogate-pair emoji).
- **Completion:** `textDocument/completion` (trigger `.` for `math`, `string`, `time`, `list`, `map`, `fs`, `env` stdlib functions, plus scope-visible variables, parameters, functions, types, and keywords).
- **Hover:** `textDocument/hover` showing declared/inferred variable types, parameter types, function signatures (`function name(a: T1, b: T2) -> Ret`), and stdlib signatures.
- **Go to Definition:** `textDocument/definition` for local variables, parameters, functions, and cross-file `use "*.ve"` module functions.
- **Document Symbols:** `textDocument/documentSymbol` (`Module`, `Function`, `Variable`).

## 4. VS Code / Antigravity Extension

Located at [editors/veyxon-language-support/](./editors/veyxon-language-support/) (kept separate from `extensions/veyxon-icon-theme/`):
- Registers `.ve` (`veyxon`), TextMate grammar, snippets, and `veyxon.serverPath` (defaults to `veyxon` on `PATH`).
- Packaged via [package-vsix.ps1](./editors/veyxon-language-support/package-vsix.ps1) into `veyxon-language-support-0.1.0.vsix`.

## 5. Verification Scope

- **Rust unit & protocol tests (`cargo test -p veyxon-lsp`):** 4/4 passed (`Connection::memory()` + UTF-16 Hindi/emoji + cross-file definition + 300-line/20-edit stress).
- **Real OS stdio E2E (`node editors/veyxon-language-support/test_lsp_stdio.mjs`):** Passed against `veyxon.exe lsp` (diagnostics, completion, hover, definition, diagnostic clearing, open-stdin & closed-stdin shutdown).
- **VSIX packaging:** Verified `veyxon-language-support-0.1.0.vsix` (6,639 bytes, 8 entries).
- **Live GUI IDE (VS Code / Antigravity):** Not automated in headless CI; manual installation via `Extensions: Install from VSIX...` is documented in [editors/veyxon-language-support/README.md](./editors/veyxon-language-support/README.md).
