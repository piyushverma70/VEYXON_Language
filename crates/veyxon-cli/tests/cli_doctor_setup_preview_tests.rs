//! Integration tests for the v1.1.0 `doctor` / `setup` / `preview`
//! subcommands. These must pass on machines with or without the optional
//! toolchains installed, so they assert on shape and consent behaviour,
//! never on a specific toolchain being present. `preview`'s full build is
//! covered by unit tests for the server; here only argument handling runs,
//! since a real WASM build needs LLVM.

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

fn veyxon_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_veyxon"))
}

fn run(args: &[&str]) -> Output {
    Command::new(veyxon_bin())
        .args(args)
        // Non-interactive stdin: setup must not prompt or download.
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn doctor_reports_version_path_tools_targets_and_summary() {
    let out = run(&["doctor"]);
    // Healthy (0) or required pieces missing (1) — never a usage error.
    assert!(
        matches!(out.status.code(), Some(0) | Some(1)),
        "unexpected doctor exit: {:?}\n{}",
        out.status.code(),
        stderr(&out)
    );
    let text = stdout(&out);
    for needle in [
        "VEYXON doctor",
        "veyxon version:",
        "veyxon on PATH:",
        "llvm-as:",
        "target native",
        "target browser WASM (wasm32-web):",
        "target WASI (wasm32-wasip2):",
        "target Android (android-arm64):",
        "Summary:",
    ] {
        assert!(
            text.contains(needle),
            "doctor output missing {:?}:\n{}",
            needle,
            text
        );
    }
    assert!(text.contains('✓') || text.contains('✗'));
}

#[test]
fn doctor_rejects_unknown_option() {
    let out = run(&["doctor", "--bogus"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn setup_dry_run_prints_plan_and_downloads_nothing() {
    let out = run(&["setup", "wasm", "--dry-run"]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("no telemetry"), "{}", text);
    assert!(text.contains("[wasm]"), "{}", text);
    assert!(text.contains("wasm-ld"), "{}", text);
    // Either everything is present, or the dry-run notice is printed.
    assert!(
        text.contains("--dry-run: nothing was downloaded")
            || text.contains("already installed")
            || text.contains("Nothing for setup to download"),
        "{}",
        text
    );
}

#[test]
fn setup_without_consent_in_non_interactive_shell_downloads_nothing() {
    // No --yes and stdin is not a terminal: must print the plan and stop
    // before any download, whatever is missing on this machine.
    let out = run(&["setup", "wasi"]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(
        !text.contains("Running:"),
        "setup ran a command without consent:\n{}",
        text
    );
}

#[test]
fn setup_rejects_unknown_target() {
    let out = run(&["setup", "bogus-target"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn preview_help_and_argument_errors() {
    let out = run(&["preview", "--help"]);
    assert!(out.status.success());
    assert!(stderr(&out).contains("veyxon preview <file.ve>"));

    let out = run(&["preview"]);
    assert_eq!(out.status.code(), Some(2));

    let out = run(&["preview", "app.txt"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains(".ve"));

    let out = run(&["preview", "--port", "not-a-port", "app.ve"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn top_level_help_lists_new_commands() {
    let out = run(&["--help"]);
    let text = stderr(&out);
    for needle in ["veyxon doctor", "veyxon setup", "veyxon preview"] {
        assert!(
            text.contains(needle),
            "help missing {:?}:\n{}",
            needle,
            text
        );
    }
}
