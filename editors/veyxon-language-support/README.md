# VEYXON Extension (`veyxon-extension`)

Unified VS Code and Antigravity IDE extension for VEYXON (`.vy`), combining `veyxon lsp` language support and optional VEYXON Explorer icons in a single VSIX (`veyxon-extension-1.0.0.vsix`).

## Features
- Live syntax and semantic diagnostics (`veyxon-syntax` + `veyxon-sema`)
- Autocomplete for keywords, types, standard library (`math`, `string`, `time`, `list`, `map`, `fs`, `env`, `tensor`, `net`, `http`, `crypto`), variables, parameters, and functions
- Hover signatures and inferred types
- Go to Definition (local variables, parameters, functions, and `use "*.vy"` cross-file modules)
- Document Symbols outline
- TextMate syntax highlighting & code snippets
- Built-in VEYXON language SVG icon for `.vy` files
- Optional **VEYXON Icons** File Icon Theme (users can explicitly activate it under **Preferences: File Icon Theme → VEYXON Icons** without overriding existing themes automatically)

## Configuration
- `veyxon.serverPath`: Optional path to the `veyxon` CLI executable. Leave empty to discover `veyxon` on `PATH` or standard Windows/Linux install paths.

## Packaging & Installation
1. Package the combined VSIX:
   ```bash
   python editors/veyxon-language-support/package-vsix.py
   ```
   Or on Windows:
   ```powershell
   powershell -ExecutionPolicy Bypass -File editors/veyxon-language-support/package-vsix.ps1
   ```
2. Install `veyxon-extension-1.0.0.vsix` via **Extensions: Install from VSIX...**, or via CLI (`code --install-extension veyxon-extension-1.0.0.vsix` / `antigravity-ide.cmd --install-extension veyxon-extension-1.0.0.vsix`).
