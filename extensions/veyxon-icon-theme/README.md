# VEYXON File Icon Theme *(Legacy Standalone Package — Consolidated in `1.0.0-rc.2`)*

> **Notice:** Starting in VEYXON **`1.0.0-rc.2`**, the VEYXON language icon and optional `VEYXON Icons` file icon theme are bundled directly inside the unified [VEYXON Extension](../../editors/veyxon-language-support/README.md) (`veyxon-extension-1.0.0.vsix`). This directory is retained for `1.0.0-rc.1` provenance/archival reference only.

Lightweight, standalone VS Code / Antigravity IDE extension providing VEYXON (`.vy`) language recognition and a custom simplified VEYXON SVG icon.

## Contents

- `icons/veyxon.svg` — Simplified geometric VEYXON prism "V" icon (cyan-to-purple gradient, transparent background, readable at 16×16 and 24×24, no floating shapes).
- `icons/file.svg`, `icons/folder.svg`, `icons/folder-open.svg` — Neutral default file/folder icons for standalone theme mode.
- `language-configuration.json` — `#` line comments, bracket pairs, auto-closing brackets, and surrounding pairs for `.vy` files.
- `themes/veyxon-icon-theme.json` — VS Code-compatible File Icon Theme mapping `fileExtensions.vy` and `languageIds.veyxon` to `veyxon.svg`.
- `package.json` — Registers language ID `veyxon` (display name `VEYXON`, extension `.vy`) with `veyxon.svg` as the language default icon, plus the standalone `VEYXON Icons` file icon theme.
- `package-vsix.ps1` — Zero-dependency PowerShell packager that builds `veyxon-icon-theme-0.1.1.vsix`.
- `ASSET_PROVENANCE.md` and the VEYXON `MIT` / Apache-2.0 license texts are included in the VSIX.

## Packaging (No `npm` / `vsce` Required)

From PowerShell:

```powershell
powershell -ExecutionPolicy Bypass -File extensions\veyxon-icon-theme\package-vsix.ps1
```

This creates `extensions\veyxon-icon-theme\veyxon-icon-theme-0.1.1.vsix`.

## Installation & Activation

1. Open Antigravity IDE Command Palette (`Ctrl+Shift+P`), run **Extensions: Install from VSIX...**, and select `extensions\veyxon-icon-theme\veyxon-icon-theme-0.1.1.vsix`.
2. Reload Antigravity IDE (`Developer: Reload Window` or restart).
3. Open a `.vy` file (for example, `examples/hello.vy`).
4. Verify the language mode in the bottom-right status bar shows **VEYXON** instead of *Plain Text*.
5. If your current File Icon Theme does not display language default icons, select a compatible theme (such as **Seti**) so `.vy` displays `veyxon.svg` while keeping existing `.py`, `.rs`, and `.toml` icons unchanged. *(Not every third-party File Icon Theme honors language default icons.)*
6. **Standalone `VEYXON Icons` theme (optional):** Run **Preferences: File Icon Theme** → **VEYXON Icons**. Because VS Code only activates one `workbench.iconTheme` globally, selecting **VEYXON Icons** replaces your previous icon theme and displays the neutral `file.svg` / `folder.svg` fallback icons for non-`.vy` files.
