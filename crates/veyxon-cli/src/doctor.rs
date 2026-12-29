//! `veyxon doctor` — read-only health check of the CLI installation and the
//! optional build toolchains (native / browser WASM / WASI / Android).
//!
//! Doctor never downloads anything, never changes PATH, and sends no
//! telemetry. It only probes tools that are already on the machine, reusing
//! the same discovery logic as `veyxon build` so its verdicts match what a
//! build would actually find.

use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process;

use veyxon_backend_llvm::target::TargetCheckStatus;
use veyxon_backend_llvm::toolchain::{find_tool, probe_tool_version};

/// Outcome of a single doctor check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Present / healthy.
    Pass,
    /// Optional piece missing; core CLI still works.
    Warn,
    /// Required piece missing or broken.
    Fail,
}

impl Status {
    pub fn symbol(self) -> &'static str {
        match self {
            Status::Pass => "✓",
            Status::Warn => "⚠",
            Status::Fail => "✗",
        }
    }
}

/// One line of the doctor report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub status: Status,
    pub detail: String,
    pub hint: Option<String>,
}

impl Check {
    fn new(name: &str, status: Status, detail: String) -> Self {
        Self {
            name: name.to_string(),
            status,
            detail,
            hint: None,
        }
    }

    fn with_hint(mut self, hint: String) -> Self {
        self.hint = Some(hint);
        self
    }
}

/// A probed external tool: where it was found and its `--version` first line.
#[derive(Debug, Clone)]
pub struct ToolProbe {
    pub found: Option<(PathBuf, String)>,
}

impl ToolProbe {
    pub fn is_present(&self) -> bool {
        // A tool that exists but cannot run (e.g. bundled llvm-as whose
        // libLLVM.so is missing) is NOT present: its --version probe
        // fails and leaves an empty version. Doctor must not report
        // native readiness for a toolchain that cannot load.
        matches!(&self.found, Some((_, version)) if !version.is_empty())
    }
}

/// Snapshot of every toolchain component doctor/setup care about. Collected
/// once so `veyxon setup` plans from exactly what `veyxon doctor` reports.
#[derive(Debug, Clone)]
pub struct Components {
    pub llvm_as: ToolProbe,
    pub opt: ToolProbe,
    pub llc: ToolProbe,
    pub wasm_ld: ToolProbe,
    pub clang: ToolProbe,
    /// Host native linker driver (MinGW gcc on Windows, gcc/cc/clang on Linux).
    pub native_linker: ToolProbe,
    pub node: ToolProbe,
    pub rustc: ToolProbe,
    pub rustup: ToolProbe,
    pub wasm_tools: ToolProbe,
    pub wasmtime: ToolProbe,
    pub android_ndk_root: Option<PathBuf>,
    /// `WasmToolchainPaths::discover` verdict (includes the llc wasm32 check).
    pub wasm_ready: Result<(), String>,
    /// `WasiToolchainPaths::discover` verdict (rustc + wasm32-wasip2 std).
    pub wasi_ready: Result<(), String>,
    /// Missing prerequisites for the host native target, if any.
    pub native_missing: Vec<String>,
    /// Missing prerequisites for `android-arm64`, if any.
    pub android_missing: Vec<String>,
}

impl Components {
    pub fn llvm_complete(&self) -> bool {
        self.llvm_as.is_present() && self.opt.is_present() && self.llc.is_present()
    }
}

fn probe(names: &[&str], env_dir: Option<&OsStr>) -> ToolProbe {
    let fallbacks = [Path::new("/usr/bin"), Path::new("/usr/local/bin")];
    let found = find_tool(names, env_dir, &fallbacks).map(|path| {
        let raw = probe_tool_version(&path, "--version");
        // probe_tool_version returns the exe path itself when the tool
        // fails to run; that means broken, not present.
        let version = if raw == path.display().to_string() {
            String::new()
        } else {
            first_line(&raw)
        };
        (path, version)
    });
    ToolProbe { found }
}

fn probe_path(path: Option<PathBuf>) -> ToolProbe {
    let found = path.map(|p| {
        let raw = probe_tool_version(&p, "--version");
        let version = if raw == p.display().to_string() {
            String::new()
        } else {
            first_line(&raw)
        };
        (p, version)
    });
    ToolProbe { found }
}

/// First non-empty line of a `--version` banner, trimmed.
/// `probe_tool_version` joins up to two lines with " | "; keep only the first.
pub fn first_line(text: &str) -> String {
    text.lines()
        .flat_map(|l| l.split('|'))
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string()
}

/// Probe names in preference order (name-major, unlike `find_tool`'s
/// directory-major search) so e.g. gcc wins over a clang in an earlier
/// PATH directory.
fn probe_first(names: &[&str], env_dir: Option<&OsStr>) -> ToolProbe {
    for name in names {
        let probe = probe(&[name], env_dir);
        if probe.is_present() {
            return probe;
        }
    }
    ToolProbe { found: None }
}

/// Probe every component. Read-only: runs `--version`-style queries only.
pub fn collect_components() -> Components {
    let llvm_bin = env::var_os("VEYXON_LLVM_BIN");
    let llvm_dir = llvm_bin.as_deref();
    let mingw_bin = env::var_os("VEYXON_MINGW_BIN");

    let native_linker = if cfg!(target_os = "windows") {
        probe_first(
            &["gcc.exe", "x86_64-w64-mingw32-gcc", "gcc"],
            mingw_bin.as_deref(),
        )
    } else {
        probe_first(&["gcc", "cc", "clang"], mingw_bin.as_deref())
    };

    let wasm_ready = veyxon_backend_wasm::WasmToolchainPaths::discover("<doctor>")
        .map(|_| ())
        .map_err(|diags| {
            diags
                .first()
                .map(|d| d.message.clone())
                .unwrap_or_else(|| "browser WASM toolchain is incomplete".to_string())
        });
    let wasi_ready = veyxon_backend_wasm::WasiToolchainPaths::discover("<doctor>")
        .map(|_| ())
        .map_err(|diags| {
            diags
                .first()
                .map(|d| d.message.clone())
                .unwrap_or_else(|| "WASI toolchain is incomplete".to_string())
        });

    let native_missing = match veyxon_backend_llvm::BuildTarget::host_default().check_host_support()
    {
        TargetCheckStatus::Verified => Vec::new(),
        TargetCheckStatus::MissingPrerequisites(missing) => missing,
        TargetCheckStatus::Unsupported(msg) => vec![msg],
    };

    Components {
        llvm_as: probe(
            &[
                "llvm-as.exe",
                "llvm-as",
                "llvm-as-20",
                "llvm-as-19",
                "llvm-as-18",
            ],
            llvm_dir,
        ),
        opt: probe(&["opt.exe", "opt", "opt-20", "opt-19", "opt-18"], llvm_dir),
        llc: probe(&["llc.exe", "llc", "llc-20", "llc-19", "llc-18"], llvm_dir),
        wasm_ld: probe(
            &[
                "wasm-ld.exe",
                "wasm-ld",
                "wasm-ld-20",
                "wasm-ld-19",
                "wasm-ld-18",
            ],
            llvm_dir,
        ),
        clang: probe(&["clang.exe", "clang"], llvm_dir),
        native_linker,
        node: probe_path(veyxon_backend_wasm::toolchain::find_optional_node()),
        rustc: probe(&["rustc.exe", "rustc"], None),
        rustup: probe(&["rustup.exe", "rustup"], None),
        wasm_tools: probe_path(veyxon_backend_wasm::find_optional_wasm_tools()),
        wasmtime: probe_path(veyxon_backend_wasm::find_optional_wasmtime()),
        android_ndk_root: veyxon_backend_llvm::find_android_ndk_root(),
        wasm_ready,
        wasi_ready,
        native_missing,
        android_missing: veyxon_backend_llvm::detect_android_arm64_missing_prerequisites(
            veyxon_backend_llvm::default_android_api_level(),
        ),
    }
}

/// Find the first of `names` inside the directories of a PATH-style variable.
/// Pure apart from the injected `is_file` predicate, so it is unit-testable.
pub fn find_in_path_var(
    path_var: Option<&OsStr>,
    names: &[&str],
    is_file: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let path_var = path_var?;
    for dir in env::split_paths(path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        for name in names {
            let candidate = dir.join(name);
            if is_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// Is `veyxon` itself resolvable from PATH? Returns the resolved path.
pub fn veyxon_on_path() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(target_os = "windows") {
        &["veyxon.exe", "veyxon"]
    } else {
        &["veyxon"]
    };
    find_in_path_var(env::var_os("PATH").as_deref(), names, |p| p.is_file())
}

/// Exact, copy-pasteable step to add `dir` to PATH. Doctor/setup only ever
/// print this — they never modify PATH or shell profiles themselves.
pub fn path_setup_hint(dir: &Path) -> String {
    if cfg!(target_os = "windows") {
        format!(
            "add it to your user PATH (PowerShell, then open a new terminal):\n    \
             [Environment]::SetEnvironmentVariable('Path', \"{};\" + \
             [Environment]::GetEnvironmentVariable('Path','User'), 'User')",
            dir.display()
        )
    } else {
        format!(
            "add it to your PATH (then open a new terminal):\n    \
             echo 'export PATH=\"{}:$PATH\"' >> ~/.profile",
            dir.display()
        )
    }
}

fn tool_check(name: &str, probe: &ToolProbe, missing_status: Status, hint: &str) -> Check {
    match &probe.found {
        Some((path, version)) if version.is_empty() => Check::new(
            name,
            missing_status,
            format!("found at {} but failed to run (--version probe failed; shared libraries may be missing)", path.display()),
        )
        .with_hint(hint.to_string()),
        Some((path, version)) => {
            Check::new(name, Status::Pass, format!("{} ({})", version, path.display()))
        }
        None => {
            Check::new(name, missing_status, "not found".to_string()).with_hint(hint.to_string())
        }
    }
}

fn target_check(
    name: &str,
    ready: bool,
    missing_status: Status,
    ready_detail: &str,
    missing_detail: String,
) -> Check {
    if ready {
        Check::new(name, Status::Pass, ready_detail.to_string())
    } else {
        Check::new(name, missing_status, missing_detail)
            .with_hint("run 'veyxon setup' for guided, optional installation".to_string())
    }
}

/// Build the full doctor report from a component snapshot.
pub fn build_checks(components: &Components) -> Vec<Check> {
    let mut checks = Vec::new();

    // --- CLI itself -------------------------------------------------------
    let exe = env::current_exe().ok();
    let exe_detail = exe
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "unknown path".to_string());
    checks.push(Check::new(
        "veyxon version",
        Status::Pass,
        format!("{} ({})", env!("CARGO_PKG_VERSION"), exe_detail),
    ));

    match veyxon_on_path() {
        Some(found) => {
            let same = match (&exe, std::fs::canonicalize(&found)) {
                (Some(current), Ok(resolved)) => std::fs::canonicalize(current)
                    .map(|c| c == resolved)
                    .unwrap_or(false),
                _ => false,
            };
            if same {
                checks.push(Check::new(
                    "veyxon on PATH",
                    Status::Pass,
                    found.display().to_string(),
                ));
            } else {
                checks.push(
                    Check::new(
                        "veyxon on PATH",
                        Status::Warn,
                        format!(
                            "'veyxon' resolves to {} which is not this binary",
                            found.display()
                        ),
                    )
                    .with_hint(
                        "another VEYXON install shadows this one; check your PATH order"
                            .to_string(),
                    ),
                );
            }
        }
        None => {
            let dir = exe
                .as_ref()
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .unwrap_or_else(|| PathBuf::from("."));
            checks.push(
                Check::new(
                    "veyxon on PATH",
                    Status::Fail,
                    "not found on PATH (running via a direct path still works)".to_string(),
                )
                .with_hint(path_setup_hint(&dir)),
            );
        }
    }

    // --- Compiler tools ---------------------------------------------------
    let llvm_hint = "run 'veyxon setup' — it will guide you step by step \
                     (nothing is downloaded without your consent)";
    checks.push(tool_check(
        "llvm-as",
        &components.llvm_as,
        Status::Fail,
        llvm_hint,
    ));
    checks.push(tool_check("opt", &components.opt, Status::Fail, llvm_hint));
    checks.push(tool_check("llc", &components.llc, Status::Fail, llvm_hint));
    checks.push(tool_check(
        "clang",
        &components.clang,
        Status::Warn,
        "optional; used by some native/Android flows",
    ));
    let linker_name = if cfg!(target_os = "windows") {
        "MinGW-w64 gcc (native linker)"
    } else {
        "gcc/cc/clang (native linker)"
    };
    checks.push(tool_check(
        linker_name,
        &components.native_linker,
        Status::Fail,
        "run 'veyxon setup' — it will guide you step by step",
    ));
    checks.push(tool_check(
        "wasm-ld",
        &components.wasm_ld,
        Status::Warn,
        "needed for browser WASM ('veyxon preview' / --target wasm32-web); part of LLVM lld",
    ));
    checks.push(tool_check(
        "node",
        &components.node,
        Status::Warn,
        "optional; validates browser WASM outside a browser",
    ));
    checks.push(tool_check(
        "rustc",
        &components.rustc,
        Status::Warn,
        "needed for WASI 0.2 component linking and Android runtime builds",
    ));
    checks.push(tool_check(
        "wasm-tools",
        &components.wasm_tools,
        Status::Warn,
        "optional; validates WASI components",
    ));
    checks.push(tool_check(
        "wasmtime",
        &components.wasmtime,
        Status::Warn,
        "optional; runs WASI 0.2 components",
    ));
    match &components.android_ndk_root {
        Some(root) => checks.push(Check::new(
            "Android NDK",
            Status::Pass,
            root.display().to_string(),
        )),
        None => checks.push(
            Check::new("Android NDK", Status::Warn, "not found".to_string()).with_hint(
                "needed only for --target android-arm64; run 'veyxon setup android' for guidance"
                    .to_string(),
            ),
        ),
    }

    // --- Target readiness ---------------------------------------------------
    let host = veyxon_backend_llvm::BuildTarget::host_default();
    let native_ready = components.native_missing.is_empty() && components.llvm_complete();
    let mut native_missing = components.native_missing.clone();
    if !components.llvm_complete() {
        native_missing.push("LLVM tools (llvm-as, opt, llc) are incomplete".to_string());
    }
    checks.push(target_check(
        &format!("target native ({})", host.id()),
        native_ready,
        Status::Fail,
        "ready for 'veyxon build'",
        format!("missing: {}", native_missing.join("; ")),
    ));

    let wasm_ready = components.wasm_ready.is_ok();
    checks.push(target_check(
        "target browser WASM (wasm32-web)",
        wasm_ready,
        Status::Warn,
        "ready for 'veyxon preview' and 'veyxon build --target wasm32-web'",
        format!(
            "missing: {}",
            components
                .wasm_ready
                .as_ref()
                .err()
                .cloned()
                .unwrap_or_default()
        ),
    ));

    let wasi_ready = components.wasi_ready.is_ok() && components.llvm_complete();
    let wasi_detail = match &components.wasi_ready {
        Err(msg) => format!("missing: {}", msg),
        Ok(()) => "missing: LLVM tools (llvm-as, opt, llc) are incomplete".to_string(),
    };
    checks.push(target_check(
        "target WASI (wasm32-wasip2)",
        wasi_ready,
        Status::Warn,
        "ready for 'veyxon build --target wasm32-wasip2'",
        wasi_detail,
    ));

    let android_ready = components.android_missing.is_empty() && components.llvm_complete();
    let mut android_missing = components.android_missing.clone();
    if !components.llvm_complete() {
        android_missing.push("LLVM tools (llvm-as, opt, llc) are incomplete".to_string());
    }
    checks.push(target_check(
        "target Android (android-arm64)",
        android_ready,
        Status::Warn,
        "ready for 'veyxon build --target android-arm64'",
        format!("missing: {}", android_missing.join("; ")),
    ));

    checks
}

/// (passed, warnings, failed) counts for a report.
pub fn summarize(checks: &[Check]) -> (usize, usize, usize) {
    let mut counts = (0, 0, 0);
    for check in checks {
        match check.status {
            Status::Pass => counts.0 += 1,
            Status::Warn => counts.1 += 1,
            Status::Fail => counts.2 += 1,
        }
    }
    counts
}

/// Healthy means no required piece failed; optional warnings still exit 0.
pub fn exit_code_for(checks: &[Check]) -> i32 {
    if summarize(checks).2 == 0 {
        0
    } else {
        1
    }
}

/// Render the human-readable report.
pub fn render(checks: &[Check]) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "VEYXON doctor — veyxon {} ({} {})\n\n",
        env!("CARGO_PKG_VERSION"),
        env::consts::OS,
        env::consts::ARCH
    ));
    for check in checks {
        out.push_str(&format!(
            "{} {}: {}\n",
            check.status.symbol(),
            check.name,
            check.detail
        ));
        if check.status != Status::Pass {
            if let Some(hint) = &check.hint {
                out.push_str(&format!("    hint: {}\n", hint));
            }
        }
    }
    let (passed, warnings, failed) = summarize(checks);
    out.push_str(&format!(
        "\nSummary: {} passed, {} warning(s), {} failed\n",
        passed, warnings, failed
    ));
    if failed == 0 && warnings == 0 {
        out.push_str("Everything is ready. Happy building!\n");
    } else if failed == 0 {
        out.push_str(
            "Core CLI is healthy. Warnings are optional toolchains; \
             run 'veyxon setup' if you want them.\n",
        );
    } else {
        out.push_str(
            "Some required pieces are missing. Run 'veyxon setup' for guided, \
             optional installation (nothing is downloaded without your consent).\n",
        );
    }
    out
}

pub fn print_doctor_usage() {
    print_doctor_usage_to(&mut std::io::stderr());
}

pub fn print_doctor_usage_stdout() {
    print_doctor_usage_to(&mut std::io::stdout());
}

fn print_doctor_usage_to(out: &mut dyn std::io::Write) {
    use std::io::Write as _;
    let _ = writeln!(out, "Usage:");
    let _ = writeln!(
        out,
        "  veyxon doctor    Check CLI version, PATH, compiler tools and target readiness"
    );
    let _ = writeln!(
        out,
        "                   Exit code 0 when healthy (optional warnings allowed), 1 otherwise."
    );
    let _ = writeln!(
        out,
        "                   Read-only: no downloads, no PATH changes, no telemetry."
    );
}

pub fn run_doctor(args: &[String]) {
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => {
                print_doctor_usage_stdout();
                return;
            }
            other => {
                eprintln!("error: unknown doctor option '{}'.", other);
                print_doctor_usage();
                process::exit(2);
            }
        }
    }
    let components = collect_components();
    let checks = build_checks(&components);
    print!("{}", render(&checks));
    process::exit(exit_code_for(&checks));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn check(status: Status) -> Check {
        Check::new("x", status, "d".to_string())
    }

    #[test]
    fn broken_tool_is_not_present() {
        // Bundled llvm-as that cannot load libLLVM.so: file exists,
        // --version probe fails, version empty -> not present.
        let broken = ToolProbe {
            found: Some((PathBuf::from("/x/tools/llvm/bin/llvm-as"), String::new())),
        };
        assert!(!broken.is_present());
        let ok = ToolProbe {
            found: Some((PathBuf::from("/x/llvm-as"), "LLVM version 18".to_string())),
        };
        assert!(ok.is_present());
        let check = tool_check("llvm-as", &broken, Status::Warn, "hint");
        assert_eq!(check.status, Status::Warn);
    }

    #[test]
    fn summarize_counts_each_status() {
        let checks = vec![
            check(Status::Pass),
            check(Status::Pass),
            check(Status::Warn),
            check(Status::Fail),
        ];
        assert_eq!(summarize(&checks), (2, 1, 1));
        assert_eq!(summarize(&[]), (0, 0, 0));
    }

    #[test]
    fn exit_code_zero_with_only_warnings() {
        assert_eq!(
            exit_code_for(&[check(Status::Pass), check(Status::Warn)]),
            0
        );
        assert_eq!(exit_code_for(&[check(Status::Fail)]), 1);
        assert_eq!(exit_code_for(&[]), 0);
    }

    #[test]
    fn find_in_path_var_searches_dirs_in_order() {
        let sep = if cfg!(target_os = "windows") {
            ";"
        } else {
            ":"
        };
        let path_var = OsString::from(format!("/opt/a{sep}/opt/b"));
        let found = find_in_path_var(Some(&path_var), &["veyxon"], |p| {
            p == Path::new("/opt/b/veyxon")
        });
        assert_eq!(found, Some(PathBuf::from("/opt/b/veyxon")));
        let missing = find_in_path_var(Some(&path_var), &["veyxon"], |_| false);
        assert_eq!(missing, None);
        assert_eq!(find_in_path_var(None, &["veyxon"], |_| true), None);
    }

    #[test]
    fn first_line_trims_and_skips_blanks() {
        assert_eq!(
            first_line("\n  LLVM version 20.1  \nmore"),
            "LLVM version 20.1"
        );
        assert_eq!(first_line(""), "");
        assert_eq!(
            first_line("Ubuntu LLVM version 23.1.8 | Optimized build."),
            "Ubuntu LLVM version 23.1.8"
        );
    }

    #[test]
    fn render_shows_symbols_summary_and_hints() {
        let checks = vec![
            Check::new("veyxon version", Status::Pass, "1.1.0".to_string()),
            Check::new("llvm-as", Status::Fail, "not found".to_string())
                .with_hint("install LLVM".to_string()),
        ];
        let text = render(&checks);
        assert!(text.contains("✓ veyxon version: 1.1.0"));
        assert!(text.contains("✗ llvm-as: not found"));
        assert!(text.contains("hint: install LLVM"));
        assert!(text.contains("Summary: 1 passed, 0 warning(s), 1 failed"));
    }

    #[test]
    fn path_hint_mentions_the_directory() {
        let hint = path_setup_hint(Path::new("/opt/veyxon/bin"));
        assert!(hint.contains("/opt/veyxon/bin") || hint.contains("\\opt\\veyxon\\bin"));
    }
}
