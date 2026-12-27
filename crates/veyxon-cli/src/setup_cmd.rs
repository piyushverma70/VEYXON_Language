//! `veyxon setup` — guided, optional toolchain setup for the native,
//! browser WASM, WASI and Android targets.
//!
//! Privacy/consent rules (DPDP-aligned, by design):
//! - No telemetry and no personal data is collected or sent, ever.
//! - Nothing is downloaded and no command is run before explicit consent:
//!   an interactive yes/no prompt, or the `--yes` flag. `--dry-run` only
//!   prints the plan. In a non-interactive shell without `--yes`, setup
//!   prints the plan and stops.
//! - PATH is never modified silently (or at all): the exact step is printed
//!   for the user to run themselves.
//! - Commands needing administrator rights (`sudo apt-get ...`) are printed
//!   for the user to run, never executed by setup. The only commands setup
//!   runs itself are user-level `rustup target add ...` invocations, and
//!   only after consent.

use std::env;
use std::io::{self, IsTerminal, Write};
use std::process::{self, Command};

use crate::doctor::{collect_components, path_setup_hint, veyxon_on_path, Components};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupTarget {
    Native,
    Wasm,
    Wasi,
    Android,
}

impl SetupTarget {
    pub fn id(self) -> &'static str {
        match self {
            SetupTarget::Native => "native",
            SetupTarget::Wasm => "wasm",
            SetupTarget::Wasi => "wasi",
            SetupTarget::Android => "android",
        }
    }

    pub const ALL: &'static [SetupTarget] = &[
        SetupTarget::Native,
        SetupTarget::Wasm,
        SetupTarget::Wasi,
        SetupTarget::Android,
    ];
}

/// What setup would do about one missing component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// User-level command setup may run itself after consent (network use).
    Run { program: String, args: Vec<String> },
    /// Command/step printed for the user to run (needs admin, a browser
    /// download, or a PATH change — setup never does these itself).
    Manual { instructions: String },
}

/// One component in the setup plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanItem {
    pub target: SetupTarget,
    pub component: String,
    pub why: String,
    /// Approximate download/install size, labelled as an estimate.
    pub approx_size: String,
    pub present: bool,
    /// `None` when already present.
    pub action: Option<Action>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupOptions {
    pub targets: Vec<SetupTarget>,
    pub yes: bool,
    pub dry_run: bool,
}

pub fn print_setup_usage() {
    print_setup_usage_to(&mut std::io::stderr());
}

pub fn print_setup_usage_stdout() {
    print_setup_usage_to(&mut std::io::stdout());
}

fn print_setup_usage_to(out: &mut dyn std::io::Write) {
    use std::io::Write as _;
    let _ = writeln!(out, "Usage:");
    let _ = writeln!(
        out,
        "  veyxon setup [native|wasm|wasi|android|all] [--yes] [--dry-run]"
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Guided, optional toolchain setup. Detects what is missing, explains"
    );
    let _ = writeln!(
        out,
        "what/why/approx. size, and asks before any download or command."
    );
    let _ = writeln!(
        out,
        "No telemetry, no personal data, no silent PATH changes (the exact"
    );
    let _ = writeln!(
        out,
        "PATH step is printed for you to run). Default target: all."
    );
    let _ = writeln!(out, "Options:");
    let _ = writeln!(
        out,
        "  --yes      Consent in advance (skip the interactive prompt)"
    );
    let _ = writeln!(
        out,
        "  --dry-run  Print the plan only; download and run nothing"
    );
}

pub fn parse_setup_args(args: &[String]) -> Result<SetupOptions, String> {
    let mut targets: Vec<SetupTarget> = Vec::new();
    let mut yes = false;
    let mut dry_run = false;
    for arg in args {
        match arg.as_str() {
            "--yes" | "-y" => yes = true,
            "--dry-run" => dry_run = true,
            "all" => targets.extend_from_slice(SetupTarget::ALL),
            "native" => targets.push(SetupTarget::Native),
            "wasm" | "web" | "browser" => targets.push(SetupTarget::Wasm),
            "wasi" => targets.push(SetupTarget::Wasi),
            "android" => targets.push(SetupTarget::Android),
            other => {
                return Err(format!(
                    "error: unknown setup argument '{}'. Expected native, wasm, wasi, android, all, --yes or --dry-run.",
                    other
                ));
            }
        }
    }
    if targets.is_empty() {
        targets.extend_from_slice(SetupTarget::ALL);
    }
    targets.sort_by_key(|t| t.id());
    targets.dedup();
    // Keep the canonical native → wasm → wasi → android order.
    let ordered: Vec<SetupTarget> = SetupTarget::ALL
        .iter()
        .copied()
        .filter(|t| targets.contains(t))
        .collect();
    Ok(SetupOptions {
        targets: ordered,
        yes,
        dry_run,
    })
}

fn llvm_manual() -> Action {
    if cfg!(target_os = "windows") {
        Action::Manual {
            instructions: "Download LLVM for Windows from https://releases.llvm.org/ \
                           (or your package manager), install it, then either add its \
                           'bin' folder to PATH yourself or set VEYXON_LLVM_BIN to it."
                .to_string(),
        }
    } else {
        Action::Manual {
            instructions: "sudo apt-get install -y llvm clang lld binutils libc6-dev".to_string(),
        }
    }
}

fn item(
    target: SetupTarget,
    component: &str,
    why: &str,
    approx_size: &str,
    present: bool,
    action: Action,
) -> PlanItem {
    PlanItem {
        target,
        component: component.to_string(),
        why: why.to_string(),
        approx_size: approx_size.to_string(),
        present,
        action: if present { None } else { Some(action) },
    }
}

/// Build the plan for the requested targets from a component snapshot.
/// Pure: no I/O, so consent/plan logic is unit-testable.
pub fn build_plan(targets: &[SetupTarget], c: &Components) -> Vec<PlanItem> {
    let mut plan = Vec::new();
    let llvm_present = c.llvm_complete();

    for target in targets {
        match target {
            SetupTarget::Native => {
                plan.push(item(
                    *target,
                    "LLVM tools (llvm-as, opt, llc)",
                    "VEYXON lowers programs to LLVM IR; these tools assemble, optimize and compile it for 'veyxon build'",
                    "approx. 400-800 MB installed",
                    llvm_present,
                    llvm_manual(),
                ));
                if cfg!(target_os = "windows") {
                    plan.push(item(
                        *target,
                        "MinGW-w64 GCC",
                        "links the native Windows .exe produced by 'veyxon build'",
                        "approx. 300-600 MB installed",
                        c.native_linker.is_present(),
                        Action::Manual {
                            instructions: "Install MinGW-w64 (e.g. via MSYS2: 'pacman -S \
                                           mingw-w64-x86_64-gcc'), then add its 'bin' folder \
                                           to PATH yourself or set VEYXON_MINGW_BIN to it."
                                .to_string(),
                        },
                    ));
                } else {
                    plan.push(item(
                        *target,
                        "C compiler/linker (gcc/clang) + libc headers",
                        "links the native Linux binary produced by 'veyxon build'",
                        "approx. 100-300 MB installed",
                        c.native_linker.is_present(),
                        Action::Manual {
                            instructions: "sudo apt-get install -y clang libc6-dev".to_string(),
                        },
                    ));
                }
            }
            SetupTarget::Wasm => {
                plan.push(item(
                    *target,
                    "LLVM tools (llvm-as, opt, llc with wasm32 target)",
                    "compiles VEYXON programs to WebAssembly for 'veyxon preview' and '--target wasm32-web'",
                    "approx. 400-800 MB installed (shared with native)",
                    llvm_present,
                    llvm_manual(),
                ));
                plan.push(item(
                    *target,
                    "wasm-ld (LLVM lld)",
                    "links the browser .wasm module",
                    "included with LLVM/lld above",
                    c.wasm_ld.is_present(),
                    llvm_manual(),
                ));
                plan.push(item(
                    *target,
                    "Node.js >= 20 (optional)",
                    "validates the .wasm outside a browser; not needed for 'veyxon preview'",
                    "approx. 90 MB installed",
                    c.node.is_present(),
                    Action::Manual {
                        instructions: "Download Node.js LTS from https://nodejs.org/ and \
                                       install it (optional)."
                            .to_string(),
                    },
                ));
            }
            SetupTarget::Wasi => {
                plan.push(item(
                    *target,
                    "LLVM tools (llvm-as, opt, llc)",
                    "compiles VEYXON programs for the WASI 0.2 component target",
                    "approx. 400-800 MB installed (shared with native)",
                    llvm_present,
                    llvm_manual(),
                ));
                let wasi_std_present = c.wasi_ready.is_ok();
                let rust_action = if c.rustup.is_present() {
                    Action::Run {
                        program: "rustup".to_string(),
                        args: vec![
                            "target".to_string(),
                            "add".to_string(),
                            "wasm32-wasip2".to_string(),
                        ],
                    }
                } else {
                    Action::Manual {
                        instructions: "Install Rust from https://rustup.rs/ first, then run: \
                                       rustup target add wasm32-wasip2"
                            .to_string(),
                    }
                };
                plan.push(item(
                    *target,
                    "Rust + wasm32-wasip2 standard library",
                    "links the WASI 0.2 component runtime ('--target wasm32-wasip2')",
                    "approx. 100-200 MB download for the target (plus Rust itself if absent)",
                    wasi_std_present,
                    rust_action,
                ));
                plan.push(item(
                    *target,
                    "wasm-tools (optional)",
                    "validates WASI components",
                    "approx. 20-50 MB",
                    c.wasm_tools.is_present(),
                    Action::Manual {
                        instructions: "Download wasm-tools from \
                                       https://github.com/bytecodealliance/wasm-tools/releases \
                                       and put it on PATH yourself (optional)."
                            .to_string(),
                    },
                ));
                plan.push(item(
                    *target,
                    "wasmtime (optional)",
                    "runs WASI 0.2 components",
                    "approx. 30-60 MB",
                    c.wasmtime.is_present(),
                    Action::Manual {
                        instructions: "Download wasmtime from https://wasmtime.dev/ and put \
                                       it on PATH yourself (optional)."
                            .to_string(),
                    },
                ));
            }
            SetupTarget::Android => {
                plan.push(item(
                    *target,
                    "LLVM tools (llvm-as, opt, llc)",
                    "compiles VEYXON programs for android-arm64",
                    "approx. 400-800 MB installed (shared with native)",
                    llvm_present,
                    llvm_manual(),
                ));
                plan.push(item(
                    *target,
                    "Android NDK r30+",
                    "provides the Bionic sysroot and clang linker for '--target android-arm64'",
                    "approx. 700 MB-1 GB download, 2-3 GB installed",
                    c.android_ndk_root.is_some(),
                    Action::Manual {
                        instructions: "Download the Android NDK (r30 LTS or newer) from \
                                       https://developer.android.com/ndk/downloads, unzip it, \
                                       and set ANDROID_NDK_HOME to its folder yourself."
                            .to_string(),
                    },
                ));
                let android_rt_present = c.android_missing.is_empty();
                let rust_action = if c.rustup.is_present() {
                    Action::Run {
                        program: "rustup".to_string(),
                        args: vec![
                            "target".to_string(),
                            "add".to_string(),
                            "aarch64-linux-android".to_string(),
                        ],
                    }
                } else {
                    Action::Manual {
                        instructions: "Install Rust from https://rustup.rs/ first, then run: \
                                       rustup target add aarch64-linux-android"
                            .to_string(),
                    }
                };
                plan.push(item(
                    *target,
                    "Rust aarch64-linux-android target",
                    "builds the Android native runtime library",
                    "approx. 100-200 MB download",
                    android_rt_present,
                    rust_action,
                ));
            }
        }
    }
    plan
}

/// Render the plan. Sizes are estimates and are labelled as such.
pub fn render_plan(plan: &[PlanItem]) -> String {
    let mut out = String::new();
    let mut current: Option<SetupTarget> = None;
    for item in plan {
        if current != Some(item.target) {
            current = Some(item.target);
            out.push_str(&format!("\n[{}]\n", item.target.id()));
        }
        if item.present {
            out.push_str(&format!("  ✓ {} — already present\n", item.component));
        } else {
            out.push_str(&format!(
                "  ✗ {} — missing\n      why: {}\n      size: {} (estimate, varies by version/platform)\n",
                item.component, item.why, item.approx_size
            ));
            match &item.action {
                Some(Action::Run { program, args }) => {
                    out.push_str(&format!(
                        "      setup can run (after your consent): {} {}\n",
                        program,
                        args.join(" ")
                    ));
                }
                Some(Action::Manual { instructions }) => {
                    out.push_str(&format!("      you run: {}\n", instructions));
                }
                None => {}
            }
        }
    }
    out
}

/// Commands setup would execute itself for this plan (consent-gated).
pub fn runnable_actions(plan: &[PlanItem]) -> Vec<(String, Vec<String>)> {
    plan.iter()
        .filter_map(|item| match &item.action {
            Some(Action::Run { program, args }) => Some((program.clone(), args.clone())),
            _ => None,
        })
        .collect()
}

/// Interpret a prompt answer. Only an explicit yes counts as consent.
pub fn consent_from_answer(answer: &str) -> bool {
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

pub fn run_setup(args: &[String]) {
    for arg in args {
        if arg == "--help" || arg == "-h" {
            print_setup_usage_stdout();
            return;
        }
    }
    let opts = match parse_setup_args(args) {
        Ok(o) => o,
        Err(msg) => {
            eprintln!("{}", msg);
            print_setup_usage();
            process::exit(2);
        }
    };

    println!("VEYXON setup — optional toolchains for: {}", {
        let ids: Vec<&str> = opts.targets.iter().map(|t| t.id()).collect();
        ids.join(", ")
    });
    println!(
        "Privacy: no telemetry, no personal data collected or sent. \
         Nothing is downloaded without your explicit consent, and PATH is \
         never changed for you."
    );

    let components = collect_components();
    let plan = build_plan(&opts.targets, &components);
    print!("{}", render_plan(&plan));

    // PATH step is always printed, never performed.
    if veyxon_on_path().is_none() {
        if let Some(dir) = env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        {
            println!(
                "\nNote: 'veyxon' is not on PATH yet. To fix that yourself, {}",
                path_setup_hint(&dir)
            );
        }
    }

    let runnable = runnable_actions(&plan);
    let manual_count = plan
        .iter()
        .filter(|i| matches!(i.action, Some(Action::Manual { .. })))
        .count();

    if runnable.is_empty() {
        if manual_count == 0 {
            println!("\nEverything requested is already installed. Run 'veyxon doctor' to verify.");
        } else {
            println!(
                "\nNothing for setup to download itself: run the step(s) above, \
                 then 'veyxon doctor' to verify."
            );
        }
        return;
    }

    if opts.dry_run {
        println!("\n--dry-run: nothing was downloaded or run.");
        return;
    }

    // Explicit consent gate before any network use.
    let consented = if opts.yes {
        println!("\n--yes given: proceeding with the command(s) above.");
        true
    } else if io::stdin().is_terminal() {
        print!(
            "\nDownload/run the {} command(s) marked 'setup can run' now? [y/N] ",
            runnable.len()
        );
        let _ = io::stdout().flush();
        let mut answer = String::new();
        match io::stdin().read_line(&mut answer) {
            Ok(_) => consent_from_answer(&answer),
            Err(_) => false,
        }
    } else {
        println!(
            "\nNon-interactive shell and no --yes: nothing was downloaded. \
             Re-run with --yes to consent, or run the command(s) above yourself."
        );
        return;
    };

    if !consented {
        println!("Not consented: nothing was downloaded or run.");
        return;
    }

    let mut failures = 0;
    for (program, cmd_args) in &runnable {
        println!("\nRunning: {} {}", program, cmd_args.join(" "));
        match Command::new(program).args(cmd_args).status() {
            Ok(status) if status.success() => println!("  ✓ done"),
            Ok(status) => {
                failures += 1;
                eprintln!("  ✗ '{}' exited with {}", program, status);
            }
            Err(e) => {
                failures += 1;
                eprintln!("  ✗ could not run '{}': {}", program, e);
            }
        }
    }

    println!("\nRe-checking with doctor logic...");
    let after = collect_components();
    let after_plan = build_plan(&opts.targets, &after);
    print!("{}", render_plan(&after_plan));
    if failures > 0 {
        process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doctor::ToolProbe;

    fn probe(present: bool) -> ToolProbe {
        ToolProbe {
            found: if present {
                Some((
                    std::path::PathBuf::from("/usr/bin/tool"),
                    "tool 1.0".to_string(),
                ))
            } else {
                None
            },
        }
    }

    fn components(all_present: bool) -> Components {
        Components {
            llvm_as: probe(all_present),
            opt: probe(all_present),
            llc: probe(all_present),
            wasm_ld: probe(all_present),
            clang: probe(all_present),
            native_linker: probe(all_present),
            node: probe(all_present),
            rustc: probe(all_present),
            rustup: probe(all_present),
            wasm_tools: probe(all_present),
            wasmtime: probe(all_present),
            android_ndk_root: if all_present {
                Some(std::path::PathBuf::from("/opt/ndk"))
            } else {
                None
            },
            wasm_ready: if all_present {
                Ok(())
            } else {
                Err("missing".to_string())
            },
            wasi_ready: if all_present {
                Ok(())
            } else {
                Err("missing".to_string())
            },
            native_missing: if all_present {
                Vec::new()
            } else {
                vec!["missing".to_string()]
            },
            android_missing: if all_present {
                Vec::new()
            } else {
                vec!["missing".to_string()]
            },
        }
    }

    #[test]
    fn parse_defaults_to_all_targets() {
        let opts = parse_setup_args(&[]).unwrap();
        assert_eq!(opts.targets, SetupTarget::ALL.to_vec());
        assert!(!opts.yes && !opts.dry_run);
    }

    #[test]
    fn parse_targets_flags_and_rejects_unknown() {
        let args: Vec<String> = ["wasi", "--yes", "native", "wasi"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let opts = parse_setup_args(&args).unwrap();
        assert_eq!(opts.targets, vec![SetupTarget::Native, SetupTarget::Wasi]);
        assert!(opts.yes);
        assert!(parse_setup_args(&["bogus".to_string()]).is_err());
    }

    #[test]
    fn consent_requires_explicit_yes() {
        assert!(consent_from_answer("y"));
        assert!(consent_from_answer(" Yes \n"));
        assert!(!consent_from_answer(""));
        assert!(!consent_from_answer("n"));
        assert!(!consent_from_answer("sure"));
    }

    #[test]
    fn plan_when_everything_present_has_no_actions() {
        let plan = build_plan(SetupTarget::ALL, &components(true));
        assert!(plan.iter().all(|i| i.present && i.action.is_none()));
        assert!(runnable_actions(&plan).is_empty());
    }

    #[test]
    fn plan_when_missing_explains_and_gates_downloads() {
        // rustup present, everything else missing: rustup target adds are
        // the only runnable (consent-gated) actions; admin/manual steps are
        // printed, never run.
        let mut c = components(false);
        c.rustup = probe(true);
        let plan = build_plan(&[SetupTarget::Wasi, SetupTarget::Android], &c);
        let runnable = runnable_actions(&plan);
        assert_eq!(runnable.len(), 2);
        assert!(runnable.iter().all(|(p, _)| p == "rustup"));
        let text = render_plan(&plan);
        assert!(text.contains("why:"));
        assert!(text.contains("estimate"));
        assert!(text.contains("after your consent"));
    }

    #[test]
    fn plan_without_rustup_never_runs_anything() {
        let plan = build_plan(SetupTarget::ALL, &components(false));
        assert!(runnable_actions(&plan).is_empty());
    }
}
