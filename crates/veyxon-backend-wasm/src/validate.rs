use std::fs;
use std::path::Path;
use std::process::Command;

use veyxon_diag::{Diagnostic, Span};

use crate::toolchain::{find_optional_node, find_optional_wasm_tools};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WasmValidatorKind {
    WasmTools,
    NodeWebAssembly,
    HeaderOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WasmExecutionResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

/// Check canonical WebAssembly binary magic (`\0asm`) and Component Model version (`[13, 0, 1, 0]`).
pub fn validate_wasm_component_magic_and_version(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 8 {
        return Err(format!(
            "WebAssembly component is too small ({} bytes; expected >= 8).",
            bytes.len()
        ));
    }
    if &bytes[0..4] != b"\0asm" {
        return Err("Invalid WebAssembly magic header (expected \\0asm).".to_string());
    }
    if bytes[4..8] != [0x0d, 0x00, 0x01, 0x00] {
        return Err(format!(
            "Unsupported WebAssembly Component Model version bytes {:?} (expected [13, 0, 1, 0]).",
            &bytes[4..8]
        ));
    }
    Ok(())
}

/// Validate a WASI 0.2 Component Model `.wasm` binary using component header checks and `wasm-tools validate`.
pub fn validate_wasm_component(
    entry_file: &str,
    wasm_path: &Path,
) -> Result<WasmValidatorKind, Vec<Diagnostic>> {
    let span = Span::new(1, 1, 1);
    let bytes = fs::read(wasm_path).map_err(|e| {
        vec![Diagnostic::error(
            "WASM004",
            entry_file,
            span,
            format!(
                "Failed to read generated WASI component '{}': {}.",
                wasm_path.display(),
                e
            ),
            "Inspect build permissions and rerun 'veyxon build --target wasm32-wasip2'.",
        )]
    })?;
    validate_wasm_component_magic_and_version(&bytes).map_err(|msg| {
        vec![Diagnostic::error(
            "WASM004",
            entry_file,
            span,
            msg,
            "Verify rustc/wasm-component-ld produced a valid WASI 0.2 component.",
        )]
    })?;

    if let Some(wasm_tools) = find_optional_wasm_tools() {
        let out = Command::new(&wasm_tools)
            .arg("validate")
            .arg(wasm_path)
            .output()
            .map_err(|e| {
                vec![Diagnostic::error(
                    "WASM004",
                    entry_file,
                    span,
                    format!("Failed to launch 'wasm-tools validate': {}.", e),
                    "Check wasm-tools installation.",
                )]
            })?;
        if !out.status.success() {
            return Err(vec![Diagnostic::error(
                "WASM004",
                entry_file,
                span,
                format!(
                    "Component validation via 'wasm-tools validate' failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ),
                "Inspect the generated LLVM IR or WASI component.",
            )]);
        }
        return Ok(WasmValidatorKind::WasmTools);
    }

    Ok(WasmValidatorKind::HeaderOnly)
}

/// Check canonical WebAssembly binary magic (`\0asm`) and version (`1`).
pub fn validate_wasm_magic_and_version(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 8 {
        return Err(format!(
            "WebAssembly module is too small ({} bytes; expected >= 8).",
            bytes.len()
        ));
    }
    if &bytes[0..4] != b"\0asm" {
        return Err("Invalid WebAssembly magic header (expected \\0asm).".to_string());
    }
    if bytes[4..8] != [1, 0, 0, 0] {
        return Err(format!(
            "Unsupported WebAssembly binary version bytes {:?} (expected [1, 0, 0, 0]).",
            &bytes[4..8]
        ));
    }
    Ok(())
}

/// Validate a `.wasm` file using `wasm-tools validate` or Node's `WebAssembly.validate`,
/// always checking header magic + version first.
pub fn validate_wasm_binary(
    entry_file: &str,
    wasm_path: &Path,
) -> Result<WasmValidatorKind, Vec<Diagnostic>> {
    let span = Span::new(1, 1, 1);
    let bytes = fs::read(wasm_path).map_err(|e| {
        vec![Diagnostic::error(
            "WASM004",
            entry_file,
            span,
            format!(
                "Failed to read generated WebAssembly module '{}': {}.",
                wasm_path.display(),
                e
            ),
            "Inspect build permissions and rerun 'veyxon build --target wasm32-web'.",
        )]
    })?;
    validate_wasm_magic_and_version(&bytes).map_err(|msg| {
        vec![Diagnostic::error(
            "WASM004",
            entry_file,
            span,
            msg,
            "Verify LLVM wasm-ld produced a valid wasm32 module.",
        )]
    })?;

    if let Some(wasm_tools) = find_optional_wasm_tools() {
        let out = Command::new(&wasm_tools)
            .arg("validate")
            .arg(wasm_path)
            .output()
            .map_err(|e| {
                vec![Diagnostic::error(
                    "WASM004",
                    entry_file,
                    span,
                    format!("Failed to launch 'wasm-tools validate': {}.", e),
                    "Check wasm-tools installation.",
                )]
            })?;
        if !out.status.success() {
            return Err(vec![Diagnostic::error(
                "WASM004",
                entry_file,
                span,
                format!(
                    "WebAssembly validation via 'wasm-tools validate' failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ),
                "Inspect the generated LLVM IR or wasm object.",
            )]);
        }
        return Ok(WasmValidatorKind::WasmTools);
    }

    if let Some(node) = find_optional_node() {
        let script = r#"
const fs = require("fs");
const bytes = fs.readFileSync(process.argv[1]);
if (!WebAssembly.validate(bytes)) {
  console.error("WebAssembly.validate returned false.");
  process.exit(1);
}
"#;
        let out = Command::new(&node)
            .args(["-e", script])
            .arg(wasm_path)
            .output()
            .map_err(|e| {
                vec![Diagnostic::error(
                    "WASM004",
                    entry_file,
                    span,
                    format!("Failed to launch Node.js WebAssembly validator: {}.", e),
                    "Ensure Node.js is accessible or install wasm-tools.",
                )]
            })?;
        if !out.status.success() {
            return Err(vec![Diagnostic::error(
                "WASM004",
                entry_file,
                span,
                format!(
                    "Node.js WebAssembly.validate rejected '{}': {}",
                    wasm_path.display(),
                    String::from_utf8_lossy(&out.stderr).trim()
                ),
                "Inspect the generated LLVM IR.",
            )]);
        }
        return Ok(WasmValidatorKind::NodeWebAssembly);
    }

    Ok(WasmValidatorKind::HeaderOnly)
}

/// Execute the generated `<stem>.js` + `<stem>.wasm` bundle under Node.js (if available).
pub fn execute_wasm_via_node(
    js_path: &Path,
    wasm_path: &Path,
) -> Result<WasmExecutionResult, String> {
    let node = find_optional_node()
        .ok_or_else(|| "Node.js binary was not found on PATH for WASM execution.".to_string())?;
    let out = Command::new(node)
        .arg(js_path)
        .arg(wasm_path)
        .output()
        .map_err(|e| format!("Failed to launch Node.js: {}", e))?;
    Ok(WasmExecutionResult {
        stdout: String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
        stderr: String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n"),
        exit_code: out.status.code().unwrap_or(-1),
    })
}
