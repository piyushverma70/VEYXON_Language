use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use veyxon_backend_llvm::toolchain::{find_tool, probe_tool_version};
use veyxon_diag::{Diagnostic, Span};

#[derive(Debug, Clone)]
pub struct WasmToolchainPaths {
    pub llvm_as: PathBuf,
    pub opt: PathBuf,
    pub llc: PathBuf,
    pub wasm_ld: PathBuf,
    pub llvm_version: String,
    pub wasm_ld_version: String,
}

impl WasmToolchainPaths {
    pub fn discover(entry_file: &str) -> Result<Self, Vec<Diagnostic>> {
        let span = Span::new(1, 1, 1);
        let env_dir = env::var_os("VEYXON_LLVM_BIN").or_else(|| env::var_os("VYRON_LLVM_BIN"));
        let fallbacks = [Path::new("/usr/bin"), Path::new("/usr/bin")];

        let llvm_as = find_tool(
            &[
                "llvm-as.exe",
                "llvm-as",
                "llvm-as-20",
                "llvm-as-19",
                "llvm-as-18",
            ],
            env_dir.as_deref(),
            &fallbacks,
        )
        .ok_or_else(|| missing_wasm_tool(entry_file, span, "llvm-as"))?;

        let opt = find_tool(
            &["opt.exe", "opt", "opt-20", "opt-19", "opt-18"],
            env_dir.as_deref(),
            &fallbacks,
        )
        .ok_or_else(|| missing_wasm_tool(entry_file, span, "opt"))?;

        let llc = find_tool(
            &["llc.exe", "llc", "llc-20", "llc-19", "llc-18"],
            env_dir.as_deref(),
            &fallbacks,
        )
        .ok_or_else(|| missing_wasm_tool(entry_file, span, "llc"))?;

        let llc_out = Command::new(&llc).arg("--version").output().map_err(|e| {
            vec![Diagnostic::error(
                "WASM002",
                entry_file,
                span,
                format!("Failed to execute '{}': {}.", llc.display(), e),
                "Verify LLVM 'llc' installation on F:PATH or PATH.",
            )]
        })?;
        let llc_text = String::from_utf8_lossy(&llc_out.stdout);
        if !llc_out.status.success() || !llc_text.contains("wasm32") {
            return Err(vec![Diagnostic::error(
                "WASM002",
                entry_file,
                span,
                format!(
                    "Installed LLVM 'llc' ({}) does not report the 'wasm32' WebAssembly target.",
                    llc.display()
                ),
                "Use an LLVM toolchain with WebAssembly target support enabled.",
            )]);
        }

        let wasm_ld = find_tool(
            &[
                "wasm-ld.exe",
                "wasm-ld",
                "wasm-ld-20",
                "wasm-ld-19",
                "wasm-ld-18",
            ],
            env_dir.as_deref(),
            &fallbacks,
        )
        .ok_or_else(|| missing_wasm_tool(entry_file, span, "wasm-ld"))?;

        let llvm_version = format!(
            "as={} | opt={} | llc={}",
            probe_tool_version(&llvm_as, "--version"),
            probe_tool_version(&opt, "--version"),
            probe_tool_version(&llc, "--version")
        );
        let wasm_ld_version = probe_tool_version(&wasm_ld, "--version");

        Ok(Self {
            llvm_as,
            opt,
            llc,
            wasm_ld,
            llvm_version,
            wasm_ld_version,
        })
    }
}

pub fn find_optional_wasm_tools() -> Option<PathBuf> {
    find_tool(
        &["wasm-tools.exe", "wasm-tools"],
        None,
        &[Path::new("/usr/bin"), Path::new("/usr/bin")],
    )
}

pub fn find_optional_wasmtime() -> Option<PathBuf> {
    find_tool(
        &["wasmtime.exe", "wasmtime"],
        None,
        &[Path::new("/usr/bin"), Path::new("/usr/bin")],
    )
}

#[derive(Debug, Clone)]
pub struct WasiToolchainPaths {
    pub rustc: PathBuf,
    pub rustc_version: String,
    pub wasm_tools: Option<PathBuf>,
}

impl WasiToolchainPaths {
    pub fn discover(entry_file: &str) -> Result<Self, Vec<Diagnostic>> {
        let span = Span::new(1, 1, 1);
        let env_rust = env::var_os("CARGO_HOME").map(|p| PathBuf::from(p).join("bin"));
        let rust_fallbacks = [Path::new("/usr/bin"), Path::new("/usr/bin")];
        let rustc = find_tool(
            &["rustc.exe", "rustc"],
            env_rust.as_deref().map(|p| p.as_os_str()),
            &rust_fallbacks,
        )
        .ok_or_else(|| {
            vec![Diagnostic::error(
                "WASM002",
                entry_file,
                span,
                "Required Rust compiler 'rustc' for WASI 0.2 component linking was not found.",
                "Ensure 'rustc' is on PATH or F:PATH.",
            )]
        })?;

        let libdir_out = Command::new(&rustc)
            .args(["--print", "target-libdir", "--target", "wasm32-wasip2"])
            .output()
            .map_err(|e| {
                vec![Diagnostic::error(
                    "WASM002",
                    entry_file,
                    span,
                    format!("Failed to query 'rustc' wasm32-wasip2 sysroot: {}.", e),
                    "Verify Rust toolchain installation.",
                )]
            })?;
        let libdir = PathBuf::from(String::from_utf8_lossy(&libdir_out.stdout).trim());
        let has_std = libdir_out.status.success()
            && libdir.is_dir()
            && std::fs::read_dir(&libdir)
                .map(|rd| {
                    rd.filter_map(Result::ok).any(|e| {
                        let name = e.file_name();
                        let s = name.to_string_lossy();
                        s.starts_with("libstd-") && s.ends_with(".rlib")
                    })
                })
                .unwrap_or(false);
        if !has_std {
            return Err(vec![Diagnostic::error(
                "WASM002",
                entry_file,
                span,
                "Rust target 'wasm32-wasip2' standard library is not installed.",
                "Install it with 'rustup target add wasm32-wasip2'.",
            )]);
        }

        let rustc_version = probe_tool_version(&rustc, "--version");
        let wasm_tools = find_optional_wasm_tools();
        Ok(Self {
            rustc,
            rustc_version,
            wasm_tools,
        })
    }
}

pub fn find_optional_node() -> Option<PathBuf> {
    find_tool(
        &["node.exe", "node"],
        None,
        &[
            Path::new("/usr/bin"),
            Path::new("/usr/bin"),
            Path::new("/usr/local/bin"),
        ],
    )
}

fn missing_wasm_tool(file: &str, span: Span, tool: &str) -> Vec<Diagnostic> {
    vec![Diagnostic::error(
        "WASM002",
        file,
        span,
        format!(
            "Required WebAssembly toolchain component '{}' was not found.",
            tool
        ),
        "Ensure LLVM WebAssembly tools (llvm-as, opt, llc, wasm-ld) are installed on PATH or F:PATH.",
    )]
}
