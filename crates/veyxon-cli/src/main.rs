use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process;

use veyxon_interp::Interpreter;
use veyxon_net_crypto::policy::{CliAllowNet, ManifestNetworkSpec, NetworkPolicy, ALLOW_ENV};
use veyxon_syntax::Stmt;

mod doctor;
mod pkg_cmd;
mod preview;
mod setup_cmd;

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        print_usage();
        process::exit(2);
    }

    let first = args[1].as_str();
    match first {
        "--help" | "-h" | "help" => {
            print_usage_stdout();
            return;
        }
        "--version" | "-V" | "version" => {
            println!("veyxon {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        "new" => {
            run_new(&args[2..]);
            return;
        }
        "repl" => {
            run_repl();
            return;
        }
        "lsp" => match veyxon_lsp::run_stdio_server() {
            Ok(code) => process::exit(code),
            Err(e) => {
                eprintln!("veyxon lsp error: {}", e);
                process::exit(1);
            }
        },
        "pkg" => {
            pkg_cmd::run_pkg(&args[2..]);
            return;
        }
        "build" => {
            run_build(&args[2..]);
            return;
        }
        "fmt" => {
            run_fmt(&args[2..]);
            return;
        }
        "doctor" => {
            doctor::run_doctor(&args[2..]);
            return;
        }
        "setup" => {
            setup_cmd::run_setup(&args[2..]);
            return;
        }
        "preview" => {
            preview::run_preview(&args[2..]);
            return;
        }
        "test" => {
            if args.len() < 3 {
                print_usage();
                process::exit(2);
            }
            let (target, allow_net) = parse_test_args(&args[2..]);
            run_tests(target, allow_net.as_ref());
        }
        "run" | "vm" => {
            if args.len() < 3 {
                print_usage();
                process::exit(2);
            }
            let (path, max_steps, bench_timing, allow_net) = parse_exec_args(&args[2..]);
            if first == "run" {
                run_file_opts(path, max_steps, bench_timing, allow_net.as_ref());
            } else {
                run_vm_opts(path, max_steps, bench_timing, allow_net.as_ref());
            }
        }
        "check" | "ir" | "bytecode" | "lex" | "parse" => {
            if args.len() < 3 {
                print_usage();
                process::exit(2);
            }
            let json = first == "check" && args[2..].iter().any(|a| a == "--json");
            let path = args[2..]
                .iter()
                .find(|a| a.as_str() != "--json")
                .map(String::as_str)
                .unwrap_or("");
            ensure_vy_extension(path);
            match first {
                "check" => run_check(path, json),
                "ir" => run_ir(path),
                "bytecode" => run_bytecode(path),
                "lex" => run_lex(path),
                "parse" => run_parse(path),
                _ => unreachable!(),
            }
        }
        _ if first.ends_with(".ve") => {
            let (path, max_steps, bench_timing, allow_net) = parse_exec_args(&args[1..]);
            run_file_opts(path, max_steps, bench_timing, allow_net.as_ref());
        }
        _ if first.contains('.') && !first.starts_with('-') => {
            eprintln!(
                "error: unsupported file extension for '{}'. VEYXON source files must use the '.ve' extension.",
                first
            );
            process::exit(2);
        }
        other => {
            eprintln!("error: unknown command '{}'.", other);
            if let Some(close) = veyxon_diag::did_you_mean(
                other,
                [
                    "new", "run", "vm", "check", "build", "test", "preview", "doctor", "setup",
                    "repl", "lsp", "pkg", "fmt", "lex", "parse", "ir", "bytecode", "help",
                    "version",
                ],
            ) {
                eprintln!("Did you mean '{}'?", close);
            }
            print_usage();
            process::exit(2);
        }
    }
}

fn run_fmt(args: &[String]) {
    let mut check = false;
    let mut compact = false;
    let mut files: Vec<&String> = Vec::new();
    for a in args {
        match a.as_str() {
            "--check" => check = true,
            "--compact" => compact = true,
            "--help" | "-h" => {
                println!("Usage: veyxon fmt [--check] [--compact] <file.ve>...");
                return;
            }
            _ => files.push(a),
        }
    }
    if files.is_empty() {
        eprintln!("error: 'veyxon fmt' needs at least one .ve file.");
        process::exit(2);
    }
    let mut failed = false;
    for path in files {
        ensure_vy_extension(path);
        let source = read_file_or_exit(path);
        match if compact {
            veyxon_syntax::format_source_compact(path, &source)
        } else {
            veyxon_syntax::format_source(path, &source)
        } {
            Ok(formatted) => {
                if check {
                    if formatted != source {
                        eprintln!("{}: not formatted", path);
                        failed = true;
                    }
                } else if formatted != source {
                    if let Err(e) = fs::write(path, &formatted) {
                        eprintln!("error: could not write '{}': {}", path, e);
                        process::exit(1);
                    }
                    println!("formatted {}", path);
                }
            }
            Err(diags) => {
                for d in &diags {
                    eprint!("{}", d.format_with_source(&source));
                }
                failed = true;
            }
        }
    }
    if failed {
        process::exit(1);
    }
}

fn ensure_vy_extension(path: &str) {
    if !path.ends_with(".ve") {
        eprintln!(
            "error: unsupported file extension for '{}'. VEYXON source files must use the '.ve' extension.",
            path
        );
        process::exit(2);
    }
}

fn run_lex(path: &str) {
    let source = read_file_or_exit(path);
    match veyxon_syntax::tokenize(path, &source) {
        Ok(tokens) => {
            for tok in tokens {
                println!("{}:{}\t{:?}", tok.span.line, tok.span.column, tok.kind);
            }
        }
        Err(diags) => {
            for d in diags {
                eprint!("{}", d.format_with_source(&source));
            }
            process::exit(1);
        }
    }
}

fn run_parse(path: &str) {
    let source = read_file_or_exit(path);
    match veyxon_syntax::parse(path, &source) {
        Ok(program) => {
            println!("{:#?}", program);
        }
        Err(diags) => {
            for d in diags {
                eprint!("{}", d.format_with_source(&source));
            }
            process::exit(1);
        }
    }
}

/// v1.4 step 3+4: one check answer = types + security labels + permissions.
fn check_effects(
    loaded: &veyxon_syntax::LoadedProject,
    path: &str,
) -> (String, Vec<String>, Vec<veyxon_diag::Diagnostic>, String) {
    use veyxon_sema::effects::{analyze_effects, parse_declared_labels, verify_labels};
    let effects = analyze_effects(&loaded.program);
    let mut declared = std::collections::HashMap::new();
    for source in loaded.sources.values() {
        declared.extend(parse_declared_labels(source));
    }
    let mut diags = verify_labels(&effects, &declared, &loaded.entry_file);

    let needs_network = effects.iter().any(|f| f.needs.contains("network"));
    let canon = fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
    let manifest_dir = veyxon_pkg::find_manifest_dir(&canon);
    let mut net_status = "not-needed";
    if needs_network {
        match &manifest_dir {
            None => net_status = "undeclared-no-manifest",
            Some(dir) => match veyxon_pkg::Manifest::load_from_dir(dir) {
                Ok(m) => {
                    let granted = m.permissions.network.as_ref().is_some_and(|n| {
                        n.policy.eq_ignore_ascii_case("allow") && !n.allow.is_empty()
                    });
                    if granted {
                        net_status = "granted-by-manifest";
                    } else {
                        net_status = "denied-by-manifest";
                        diags.push(veyxon_diag::Diagnostic::error(
                            "SEC003",
                            loaded.entry_file.clone(),
                            veyxon_diag::Span::new(1, 1, 1),
                            "Code needs network, but veyxon.toml does not grant it",
                            "Add [permissions.network] with policy = \"allow\" and an allow list, or remove the network code.",
                        ));
                    }
                }
                Err(e) => {
                    net_status = "manifest-error";
                    diags.push(veyxon_diag::Diagnostic::error(
                        "SEC003",
                        loaded.entry_file.clone(),
                        veyxon_diag::Span::new(1, 1, 1),
                        format!("Cannot read veyxon.toml permissions: {}", e.message),
                        e.hint.clone(),
                    ));
                }
            },
        }
    }
    let all_needs: std::collections::BTreeSet<&String> =
        effects.iter().flat_map(|f| f.needs.iter()).collect();
    let needs_json = all_needs
        .iter()
        .map(|n| format!("\"{}\"", n))
        .collect::<Vec<_>>()
        .join(",");
    let permissions_json = format!(
        "{{\"needs\":[{}],\"network\":\"{}\",\"manifest\":{}}}",
        needs_json,
        net_status,
        manifest_dir.is_some()
    );
    let effects_json = effects
        .iter()
        .map(|f| {
            let needs = f
                .needs
                .iter()
                .map(|n| format!("\"{}\"", n))
                .collect::<Vec<_>>()
                .join(",");
            format!(
                "{{\"function\":\"{}\",\"needs\":[{}],\"fails\":{}}}",
                veyxon_diag::json_escape(&f.name),
                needs,
                f.fails
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let mut lines = Vec::new();
    for f in &effects {
        if !f.needs.is_empty() || f.fails {
            lines.push(format!(
                "  label {}: needs [{}]{}",
                f.name,
                f.needs.iter().cloned().collect::<Vec<_>>().join(", "),
                if f.fails { ", fails" } else { "" }
            ));
        }
    }
    if needs_network {
        lines.push(format!("  permission network: {}", net_status));
    }
    (
        format!("[{}]", effects_json),
        lines,
        diags,
        permissions_json,
    )
}

fn run_check(path: &str, json: bool) {
    let loaded = match veyxon_syntax::load_project(Path::new(path)) {
        Ok(p) => p,
        Err((diags, sources)) => {
            if json {
                println!(
                    "{{\"ok\":false,\"file\":\"{}\",\"diagnostics\":{}}}",
                    veyxon_diag::json_escape(path),
                    veyxon_diag::diagnostics_to_json(&diags)
                );
            } else {
                print_diagnostics(&diags, &sources);
            }
            process::exit(1);
        }
    };
    match veyxon_sema::Checker::new(&loaded.entry_file).check(&loaded.program) {
        Ok(summary) => {
            let (effects_json, label_lines, sec_diags, permissions_json) =
                check_effects(&loaded, path);
            if !sec_diags.is_empty() {
                if json {
                    println!(
                        "{{\"ok\":false,\"file\":\"{}\",\"effects\":{},\"permissions\":{},\"diagnostics\":{}}}",
                        veyxon_diag::json_escape(path),
                        effects_json,
                        permissions_json,
                        veyxon_diag::diagnostics_to_json(&sec_diags)
                    );
                } else {
                    print_diagnostics(&sec_diags, &loaded.sources);
                }
                process::exit(1);
            }
            if json {
                println!(
                    "{{\"ok\":true,\"file\":\"{}\",\"modules\":{},\"unresolved_sites\":{},\"effects\":{},\"permissions\":{},\"diagnostics\":[]}}",
                    veyxon_diag::json_escape(path),
                    loaded.module_files.len(),
                    summary.unresolved_sites,
                    effects_json,
                    permissions_json
                );
                return;
            }
            for line in &label_lines {
                println!("{}", line);
            }
            if summary.is_fully_resolved() {
                println!(
                    "ok: '{}' ({} module(s)) passed static checks.",
                    path,
                    loaded.module_files.len()
                );
            } else {
                println!(
                    "ok (partial): '{}' ({} module(s)) passed known static checks ({} site(s) unresolved statically; runtime checks remain active).",
                    path,
                    loaded.module_files.len(),
                    summary.unresolved_sites
                );
            }
        }
        Err(diags) => {
            if json {
                println!(
                    "{{\"ok\":false,\"file\":\"{}\",\"diagnostics\":{}}}",
                    veyxon_diag::json_escape(path),
                    veyxon_diag::diagnostics_to_json(&diags)
                );
            } else {
                print_diagnostics(&diags, &loaded.sources);
            }
            process::exit(1);
        }
    }
}

fn run_ir(path: &str) {
    let loaded = match veyxon_syntax::load_project(Path::new(path)) {
        Ok(p) => p,
        Err((diags, sources)) => {
            print_diagnostics(&diags, &sources);
            process::exit(1);
        }
    };
    match veyxon_ir::compile_to_ir(&loaded.entry_file, &loaded.program) {
        Ok(ir) => {
            print!("{}", veyxon_ir::format_ir(&ir));
        }
        Err(diags) => {
            print_diagnostics(&diags, &loaded.sources);
            process::exit(1);
        }
    }
}

fn run_bytecode(path: &str) {
    let loaded = match veyxon_syntax::load_project(Path::new(path)) {
        Ok(p) => p,
        Err((diags, sources)) => {
            print_diagnostics(&diags, &sources);
            process::exit(1);
        }
    };
    let ir = match veyxon_ir::compile_to_ir(&loaded.entry_file, &loaded.program) {
        Ok(ir) => ir,
        Err(diags) => {
            print_diagnostics(&diags, &loaded.sources);
            process::exit(1);
        }
    };
    match veyxon_vm::compile_ir_to_bytecode(&ir) {
        Ok(module) => {
            print!("{}", veyxon_vm::format_bytecode(&module));
        }
        Err(diags) => {
            print_diagnostics(&diags, &loaded.sources);
            process::exit(1);
        }
    }
}

fn parse_allow_net_flag(arg: &str) -> Option<Result<CliAllowNet, String>> {
    if arg == "--allow-net" {
        return Some(Ok(CliAllowNet::AllPublic));
    }
    if let Some(rest) = arg.strip_prefix("--allow-net=") {
        let trimmed = rest.trim();
        if trimmed.is_empty() {
            return Some(Err(
                "error: '--allow-net=' requires a comma-separated list of hosts or host:port entries."
                    .to_string(),
            ));
        }
        let hosts: Vec<String> = trimmed.split(',').map(|s| s.trim().to_string()).collect();
        if hosts.iter().any(|h| h.is_empty()) {
            return Some(Err(
                "error: '--allow-net=' contains an empty host entry.".to_string()
            ));
        }
        return Some(Ok(CliAllowNet::Hosts(hosts)));
    }
    None
}

fn resolve_execution_policy(
    entry_path: &Path,
    cli_allow_net: Option<&CliAllowNet>,
    intersect_runtime_env: bool,
) -> Result<NetworkPolicy, String> {
    let canon = fs::canonicalize(entry_path).unwrap_or_else(|_| entry_path.to_path_buf());
    let base = if let Some(root_dir) = veyxon_pkg::find_manifest_dir(&canon) {
        let manifest = veyxon_pkg::Manifest::load_from_dir(&root_dir)
            .map_err(|e| format!("error[{}]: {}\n  hint: {}", e.code, e.message, e.hint))?;
        let base_manifest = match manifest.permissions.network {
            Some(ref net) => {
                let spec = ManifestNetworkSpec {
                    policy: net.policy.clone(),
                    allow: net.allow.clone(),
                    deny: net.deny.clone(),
                    allow_private: net.allow_private,
                    allow_dns: net.allow_dns,
                    allow_http: net.allow_http,
                    allow_tcp: net.allow_tcp,
                    allow_udp: net.allow_udp,
                    allow_redirects: net.allow_redirects,
                    allow_wildcards: net.allow_wildcards,
                };
                NetworkPolicy::from_manifest_spec(&spec)
                    .map_err(|e| format!("error[{}]: {}\n  hint: {}", e.code, e.message, e.hint))?
            }
            None => NetworkPolicy::default_deny(),
        };
        base_manifest
            .narrow_with_cli_allow(cli_allow_net)
            .map_err(|e| format!("error[{}]: {}\n  hint: {}", e.code, e.message, e.hint))?
    } else if intersect_runtime_env {
        let env_allow = match env::var(ALLOW_ENV) {
            Ok(v) => Some(v),
            Err(env::VarError::NotPresent) => None,
            Err(env::VarError::NotUnicode(_)) => {
                return Err(format!(
                    "error[R024]: Environment variable {} is not valid UTF-8.",
                    ALLOW_ENV
                ));
            }
        };
        NetworkPolicy::from_standalone(cli_allow_net, env_allow.as_deref())
            .map_err(|e| format!("error[{}]: {}\n  hint: {}", e.code, e.message, e.hint))?
    } else {
        NetworkPolicy::from_standalone(cli_allow_net, None)
            .map_err(|e| format!("error[{}]: {}\n  hint: {}", e.code, e.message, e.hint))?
    };

    if intersect_runtime_env {
        base.intersect_env()
            .map_err(|e| format!("error[{}]: {}\n  hint: {}", e.code, e.message, e.hint))
    } else {
        Ok(base)
    }
}

fn parse_exec_args(args: &[String]) -> (&str, Option<u64>, bool, Option<CliAllowNet>) {
    let mut file_arg: Option<&str> = None;
    let mut max_steps: Option<u64> = None;
    let mut bench_timing = false;
    let mut allow_net: Option<CliAllowNet> = None;
    let mut i = 0;
    while i < args.len() {
        let cur = args[i].as_str();
        if let Some(res) = parse_allow_net_flag(cur) {
            match res {
                Ok(v) => allow_net = Some(v),
                Err(msg) => {
                    eprintln!("{}", msg);
                    process::exit(2);
                }
            }
            i += 1;
            continue;
        }
        match cur {
            "--max-steps" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("error: '--max-steps' requires a positive integer.");
                    process::exit(2);
                }
                match args[i].parse::<u64>() {
                    Ok(n) if n > 0 => max_steps = Some(n),
                    _ => {
                        eprintln!("error: invalid '--max-steps' value '{}'.", args[i]);
                        process::exit(2);
                    }
                }
            }
            "--bench-timing" => bench_timing = true,
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown execution option '{}'.", flag);
                process::exit(2);
            }
            path => {
                if file_arg.is_some() {
                    eprintln!("error: unexpected extra argument '{}'.", path);
                    process::exit(2);
                }
                file_arg = Some(path);
            }
        }
        i += 1;
    }
    let Some(path) = file_arg else {
        eprintln!("error: missing '.ve' source file.");
        process::exit(2);
    };
    ensure_vy_extension(path);
    (path, max_steps, bench_timing, allow_net)
}

fn parse_test_args(args: &[String]) -> (&str, Option<CliAllowNet>) {
    let mut target: Option<&str> = None;
    let mut allow_net: Option<CliAllowNet> = None;
    for arg in args {
        if let Some(res) = parse_allow_net_flag(arg.as_str()) {
            match res {
                Ok(v) => allow_net = Some(v),
                Err(msg) => {
                    eprintln!("{}", msg);
                    process::exit(2);
                }
            }
        } else if arg.starts_with('-') {
            eprintln!("error: unknown test option '{}'.", arg);
            process::exit(2);
        } else if target.is_some() {
            eprintln!("error: unexpected extra test argument '{}'.", arg);
            process::exit(2);
        } else {
            target = Some(arg.as_str());
        }
    }
    let Some(t) = target else {
        eprintln!("error: 'veyxon test' requires a file or directory path.");
        process::exit(2);
    };
    (t, allow_net)
}

fn run_vm_opts(
    path: &str,
    max_steps: Option<u64>,
    bench_timing: bool,
    cli_allow_net: Option<&CliAllowNet>,
) {
    let loaded = match veyxon_syntax::load_project(Path::new(path)) {
        Ok(p) => p,
        Err((diags, sources)) => {
            print_diagnostics(&diags, &sources);
            process::exit(1);
        }
    };
    let net_policy = match resolve_execution_policy(Path::new(path), cli_allow_net, true) {
        Ok(p) => p,
        Err(msg) => {
            eprintln!("{}", msg);
            process::exit(1);
        }
    };
    let ir = match veyxon_ir::compile_to_ir_with_files(
        &loaded.entry_file,
        &loaded.program,
        &loaded.func_files,
    ) {
        Ok(ir) => ir,
        Err(diags) => {
            print_diagnostics(&diags, &loaded.sources);
            process::exit(1);
        }
    };
    let module = match veyxon_vm::compile_ir_to_bytecode(&ir) {
        Ok(m) => m,
        Err(diags) => {
            print_diagnostics(&diags, &loaded.sources);
            process::exit(1);
        }
    };
    let mut cfg = veyxon_vm::VmConfig::default();
    if let Some(limit) = max_steps {
        cfg.max_instructions = limit;
    }
    let mut vm = veyxon_vm::Vm::new(cfg).with_net_policy(net_policy);
    let t0 = std::time::Instant::now();
    match vm.execute(&module) {
        Ok(_) => {
            let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
            for line in vm.take_output() {
                println!("{}", line);
            }
            if bench_timing {
                eprintln!("VEYXON_EXEC_MS={:.4}", elapsed_ms);
            }
        }
        Err(diags) => {
            print_diagnostics(&diags, &loaded.sources);
            process::exit(1);
        }
    }
}

fn run_file_opts(
    path: &str,
    max_steps: Option<u64>,
    bench_timing: bool,
    cli_allow_net: Option<&CliAllowNet>,
) {
    let loaded = match veyxon_syntax::load_project(Path::new(path)) {
        Ok(p) => p,
        Err((diags, sources)) => {
            print_diagnostics(&diags, &sources);
            process::exit(1);
        }
    };
    let net_policy = match resolve_execution_policy(Path::new(path), cli_allow_net, true) {
        Ok(p) => p,
        Err(msg) => {
            eprintln!("{}", msg);
            process::exit(1);
        }
    };
    if let Err(diags) = veyxon_sema::Checker::new(&loaded.entry_file).check(&loaded.program) {
        print_diagnostics(&diags, &loaded.sources);
        process::exit(1);
    }
    let mut interp = Interpreter::new(&loaded.entry_file).with_net_policy(net_policy);
    if let Some(limit) = max_steps {
        interp = interp.with_max_steps(limit);
    }
    let t0 = std::time::Instant::now();
    match interp.execute(&loaded.program) {
        Ok(()) => {
            let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
            for line in interp.output() {
                println!("{}", line);
            }
            if bench_timing {
                eprintln!("VEYXON_EXEC_MS={:.4}", elapsed_ms);
            }
        }
        Err(d) => {
            print_diagnostics(&[d], &loaded.sources);
            process::exit(1);
        }
    }
}

enum SelectedTarget {
    Native(veyxon_backend_llvm::BuildTarget),
    Wasm(veyxon_backend_wasm::WasmTarget),
}

fn run_build(args: &[String]) {
    let mut file_arg: Option<&str> = None;
    let mut profile = veyxon_backend_llvm::BuildProfile::Debug;
    let mut target = SelectedTarget::Native(veyxon_backend_llvm::BuildTarget::host_default());
    let mut out_arg: Option<&str> = None;
    let mut no_cache = false;
    let mut android_api: Option<u32> = None;
    let mut allow_net: Option<CliAllowNet> = None;

    let mut i = 0;
    while i < args.len() {
        let cur = args[i].as_str();
        if let Some(res) = parse_allow_net_flag(cur) {
            match res {
                Ok(v) => allow_net = Some(v),
                Err(msg) => {
                    eprintln!("{}", msg);
                    process::exit(2);
                }
            }
            i += 1;
            continue;
        }
        match cur {
            "--debug" => profile = veyxon_backend_llvm::BuildProfile::Debug,
            "--release" => profile = veyxon_backend_llvm::BuildProfile::Release,
            "--no-cache" => no_cache = true,
            "--android-api" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("error: '--android-api' requires a numeric API level (e.g., 21).");
                    process::exit(2);
                }
                let parsed: u32 = args[i].parse().unwrap_or_else(|_| {
                    eprintln!("error: invalid '--android-api' value '{}'.", args[i]);
                    process::exit(2);
                });
                android_api = Some(parsed);
            }
            "--target" => {
                i += 1;
                if i >= args.len() {
                    eprintln!(
                        "error: '--target' requires a target identifier (available: {}; {}).",
                        veyxon_backend_llvm::target_registry_summary(),
                        veyxon_backend_wasm::wasm_target_registry_summary()
                    );
                    process::exit(2);
                }
                if let Some(wasm_target) = veyxon_backend_wasm::WasmTarget::parse(args[i].as_str())
                {
                    target = SelectedTarget::Wasm(wasm_target);
                } else if let Some(native_target) =
                    veyxon_backend_llvm::BuildTarget::parse(args[i].as_str())
                {
                    target = SelectedTarget::Native(native_target);
                } else {
                    eprintln!(
                        "error: unknown build target '{}'. Registered targets: {}; {}.",
                        args[i],
                        veyxon_backend_llvm::target_registry_summary(),
                        veyxon_backend_wasm::wasm_target_registry_summary()
                    );
                    process::exit(2);
                }
            }
            "-o" | "--out" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("error: '-o' requires an output file path.");
                    process::exit(2);
                }
                out_arg = Some(args[i].as_str());
            }
            "--help" | "-h" => {
                print_build_usage_stdout();
                return;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown build option '{}'.", flag);
                print_build_usage();
                process::exit(2);
            }
            path => {
                if file_arg.is_some() {
                    eprintln!("error: unexpected extra build input '{}'.", path);
                    process::exit(2);
                }
                file_arg = Some(path);
            }
        }
        i += 1;
    }

    let Some(path) = file_arg else {
        eprintln!("error: 'veyxon build' requires a '.ve' source file.");
        print_build_usage();
        process::exit(2);
    };
    ensure_vy_extension(path);

    let loaded = match veyxon_syntax::load_project(Path::new(path)) {
        Ok(p) => p,
        Err((diags, sources)) => {
            print_diagnostics(&diags, &sources);
            process::exit(1);
        }
    };
    let build_net_policy =
        match resolve_execution_policy(Path::new(path), allow_net.as_ref(), false) {
            Ok(p) => p,
            Err(msg) => {
                eprintln!("{}", msg);
                process::exit(1);
            }
        };
    let ir = match veyxon_ir::compile_to_ir_with_files(
        &loaded.entry_file,
        &loaded.program,
        &loaded.func_files,
    ) {
        Ok(ir) => ir,
        Err(diags) => {
            print_diagnostics(&diags, &loaded.sources);
            process::exit(1);
        }
    };

    let stem = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("veyxon_app");
    let mut source_inputs: Vec<(String, String)> = loaded
        .sources
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    source_inputs.sort_by(|a, b| a.0.cmp(&b.0));

    match target {
        SelectedTarget::Native(native_target) => {
            let output_exe = match out_arg {
                Some(p) => PathBuf::from(p),
                None => veyxon_backend_llvm::format_exe_filename(stem, native_target),
            };
            let mut opts = veyxon_backend_llvm::BuildOptions::new(
                profile,
                native_target,
                PathBuf::from(".veyxon-build"),
                output_exe,
            );
            opts.no_cache = no_cache;
            opts.android_api = android_api;
            opts.source_inputs = source_inputs;
            opts.net_policy_blob = Some(build_net_policy.encode_wire());

            match veyxon_backend_llvm::build_native_with_progress(&ir, &opts, |msg| {
                println!("{}", msg)
            }) {
                Ok(artifacts) => {
                    let dbg_tag = if artifacts.debug_info {
                        "dwarf-4"
                    } else {
                        "stripped"
                    };
                    let cache_tag = if artifacts.cache_hit {
                        "cached"
                    } else if no_cache {
                        "rebuilt (--no-cache)"
                    } else {
                        "rebuilt"
                    };
                    println!(
                        "built '{}' ({}, {}, opt={}, debug={}, {}) [artifacts in .veyxon-build]",
                        artifacts.exe_path.display(),
                        artifacts.target_triple,
                        profile.as_str(),
                        artifacts.opt_level,
                        dbg_tag,
                        cache_tag
                    );
                }
                Err(diags) => {
                    print_diagnostics(&diags, &loaded.sources);
                    process::exit(1);
                }
            }
        }
        SelectedTarget::Wasm(wasm_target) => {
            let output_wasm = match out_arg {
                Some(p) => PathBuf::from(p),
                None => veyxon_backend_wasm::default_wasm_output_path(
                    Path::new(".veyxon-build"),
                    wasm_target,
                    profile,
                    stem,
                ),
            };
            let mut opts = veyxon_backend_wasm::WasmBuildOptions::new(
                profile,
                wasm_target,
                PathBuf::from(".veyxon-build"),
                output_wasm,
            );
            opts.no_cache = no_cache;
            opts.source_inputs = source_inputs;

            match veyxon_backend_wasm::build_wasm_with_progress(&ir, &opts, |msg| {
                println!("{}", msg)
            }) {
                Ok(artifacts) => {
                    let cache_tag = if artifacts.cache_hit {
                        "cached"
                    } else if no_cache {
                        "rebuilt (--no-cache)"
                    } else {
                        "rebuilt"
                    };
                    let val_tag = match artifacts.validator {
                        veyxon_backend_wasm::WasmValidatorKind::WasmTools => "wasm-tools",
                        veyxon_backend_wasm::WasmValidatorKind::NodeWebAssembly => {
                            "node-WebAssembly.validate"
                        }
                        veyxon_backend_wasm::WasmValidatorKind::HeaderOnly => "wasm-header",
                    };
                    match (&artifacts.js_path, &artifacts.html_path) {
                        (Some(js), Some(html)) => {
                            println!(
                                "built '{}' ({}, {}, opt={}, validator={}, {}) [host: {}, {}]",
                                artifacts.wasm_path.display(),
                                artifacts.target_triple,
                                profile.as_str(),
                                artifacts.opt_level,
                                val_tag,
                                cache_tag,
                                js.display(),
                                html.display()
                            );
                        }
                        _ => {
                            println!(
                                "built '{}' ({}, {}, opt={}, validator={}, {}) [component: wasi:cli/command]",
                                artifacts.wasm_path.display(),
                                artifacts.target_triple,
                                profile.as_str(),
                                artifacts.opt_level,
                                val_tag,
                                cache_tag
                            );
                        }
                    }
                }
                Err(diags) => {
                    print_diagnostics(&diags, &loaded.sources);
                    process::exit(1);
                }
            }
        }
    }
}

fn print_build_usage() {
    print_build_usage_to(&mut std::io::stderr());
}

fn print_build_usage_stdout() {
    print_build_usage_to(&mut std::io::stdout());
}

fn print_build_usage_to(out: &mut dyn std::io::Write) {
    use std::io::Write as _;
    let _ = writeln!(out, "Usage:");
    let _ = writeln!(
        out,
        "  veyxon fmt <file.ve>...  Format .ve files in place (--check verify, --compact token-efficient)"
    );
    let _ = writeln!(out, "  veyxon build <file.ve> [options]");
    let _ = writeln!(out, "Options:");
    let _ = writeln!(
        out,
        "  --debug              Compile unoptimized (-O0) with DWARF debug symbols (default)"
    );
    let _ = writeln!(
        out,
        "  --release            Compile optimized (-O2) and strip symbols"
    );
    let _ = writeln!(
        out,
        "  --android-api <N>    Minimum Android API level for android-arm64 (default: 21)"
    );
    let _ = writeln!(
        out,
        "  --target <id>        Target platform: {}; {}",
        veyxon_backend_llvm::target_registry_summary(),
        veyxon_backend_wasm::wasm_target_registry_summary()
    );
    let _ = writeln!(
        out,
        "  --no-cache           Bypass incremental cache and force a clean rebuild"
    );
    let _ = writeln!(out, "  --allow-net[=HOSTS]  Opt in to public network access for standalone files (cannot widen veyxon.toml)");
    let _ = writeln!(
        out,
        "  -o, --out <path>     Write output binary (.exe/.elf/.wasm) to <path>"
    );
}

fn run_tests(target: &str, cli_allow_net: Option<&CliAllowNet>) {
    let target_path = Path::new(target);
    let mut files = Vec::new();

    if target_path.is_file() {
        ensure_vy_extension(target);
        files.push(target_path.to_path_buf());
    } else if target_path.is_dir() {
        collect_test_files(target_path, &mut files);
        files.sort();
    } else {
        eprintln!("error: test path '{}' was not found.", target);
        process::exit(1);
    }

    if files.is_empty() {
        println!("No '*_test.ve' files found in '{}'.", target);
        return;
    }

    let mut passed = 0usize;
    let mut failed = 0usize;

    for file in &files {
        let display = file.display().to_string();
        let loaded = match veyxon_syntax::load_project(file) {
            Ok(p) => p,
            Err((diags, sources)) => {
                failed += 1;
                println!("FAIL {}", display);
                print_diagnostics(&diags, &sources);
                continue;
            }
        };

        if let Err(diags) = veyxon_sema::Checker::new(&loaded.entry_file)
            .with_test_builtins()
            .check(&loaded.program)
        {
            failed += 1;
            println!("FAIL {}", display);
            print_diagnostics(&diags, &loaded.sources);
            continue;
        }

        let mut test_fns = Vec::new();
        for stmt in &loaded.program.statements {
            if let Stmt::Function {
                name, params, span, ..
            } = stmt
            {
                if name.starts_with("test_") {
                    test_fns.push((name.clone(), params.len(), *span));
                }
            }
        }

        if test_fns.is_empty() {
            println!("SKIP {} (no 'test_*' functions found)", display);
            continue;
        }

        for (name, arity, span) in test_fns {
            if arity != 0 {
                failed += 1;
                println!(
                    "FAIL {}::{} (test functions must take 0 parameters, found {})",
                    display, name, arity
                );
                continue;
            }

            let net_policy = match resolve_execution_policy(file, cli_allow_net, true) {
                Ok(p) => p,
                Err(msg) => {
                    failed += 1;
                    println!("FAIL {}::{}\n{}", display, name, msg);
                    continue;
                }
            };
            let mut interp = Interpreter::new(&loaded.entry_file)
                .with_test_builtins()
                .with_net_policy(net_policy);
            if let Err(d) = interp.execute(&loaded.program) {
                failed += 1;
                println!("FAIL {}::{}", display, name);
                print_diagnostics(&[d], &loaded.sources);
                continue;
            }
            match interp.call_named_zero_arg(&name, span) {
                Ok(_) => {
                    passed += 1;
                    println!("PASS {}::{}", display, name);
                }
                Err(d) => {
                    failed += 1;
                    println!("FAIL {}::{}", display, name);
                    print_diagnostics(&[d], &loaded.sources);
                }
            }
        }
    }

    println!("\nTest summary: {} passed, {} failed", passed, failed);
    if failed > 0 {
        process::exit(1);
    }
}

fn collect_test_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|x| x.path())).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_test_files(&path, out);
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with("_test.ve"))
        {
            out.push(path);
        }
    }
}

fn read_file_or_exit(path: &str) -> String {
    match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) => {
            eprintln!("error: could not read '{}': {}", path, err);
            process::exit(1);
        }
    }
}

fn print_diagnostics(diags: &[veyxon_diag::Diagnostic], sources: &HashMap<String, String>) {
    for d in diags {
        let src = sources.get(&d.file).map(String::as_str).unwrap_or("");
        eprint!("{}", d.format_with_source(src));
    }
}

fn run_repl() {
    println!("VEYXON REPL (prototype). Type 'exit' or 'quit' to leave.");
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    let mut interp = Interpreter::new("<repl>");
    let mut buffer = String::new();
    let mut block_depth: usize = 0;

    loop {
        let prompt = if block_depth == 0 {
            "veyxon> "
        } else {
            "   ... "
        };
        print!("{}", prompt);
        let _ = stdout.flush();

        let mut line = String::new();
        match stdin.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(err) => {
                eprintln!("error: failed to read input: {}", err);
                break;
            }
        }

        let trimmed = line.trim();
        if block_depth == 0 && (trimmed == "exit" || trimmed == "quit") {
            break;
        }
        if block_depth == 0 && trimmed.is_empty() {
            continue;
        }

        if let Some(first) = trimmed.split_whitespace().next() {
            match first {
                "if" | "repeat" | "while" | "for" | "function" => block_depth += 1,
                "end" => block_depth = block_depth.saturating_sub(1),
                _ => {}
            }
        }

        buffer.push_str(&line);
        if block_depth > 0 {
            continue;
        }

        match veyxon_syntax::parse("<repl>", &buffer) {
            Ok(program) => match interp.execute(&program) {
                Ok(()) => {
                    for out in interp.take_output() {
                        println!("{}", out);
                    }
                }
                Err(d) => eprint!("{}", d.format_with_source(&buffer)),
            },
            Err(diags) => {
                for d in diags {
                    eprint!("{}", d.format_with_source(&buffer));
                }
            }
        }
        buffer.clear();
    }
}

fn run_new(args: &[String]) {
    if args.len() != 1 {
        eprintln!("error: usage: veyxon new <name>");
        process::exit(2);
    }
    let name = &args[0];
    let valid = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic());
    if !valid {
        eprintln!(
            "error: invalid project name '{}'. Use letters, numbers, '-' or '_', starting with a letter.",
            name
        );
        process::exit(2);
    }
    let dir = Path::new(name);
    if dir.exists() {
        let empty_dir = dir.is_dir()
            && fs::read_dir(dir)
                .map(|mut d| d.next().is_none())
                .unwrap_or(false);
        if !empty_dir {
            eprintln!(
                "error: '{}' already exists and is not an empty folder. Choose a different name.",
                name
            );
            process::exit(1);
        }
    } else if let Err(e) = fs::create_dir(dir) {
        eprintln!("error: could not create folder '{}': {}", name, e);
        process::exit(1);
    }
    let pkg_name = name.replace('-', "_");
    let files: [(&str, String); 3] = [
        (
            "main.ve",
            format!(
                "# {} — created with VEYXON\nshow \"Hello from {}!\"\n",
                name, name
            ),
        ),
        (
            "veyxon.toml",
            format!(
                "[package]\nname = \"{}\"\nversion = \"0.1.0\"\nedition = \"1\"\nentry = \"main.ve\"\n",
                pkg_name
            ),
        ),
        (
            "README.md",
            format!(
                "# {}\n\nA VEYXON project.\n\n## Run\n\n```sh\nveyxon main.ve\n```\n\n## Check\n\n```sh\nveyxon check main.ve\n```\n",
                name
            ),
        ),
    ];
    for (file, content) in &files {
        if let Err(e) = fs::write(dir.join(file), content) {
            eprintln!("error: could not write '{}/{}': {}", name, file, e);
            process::exit(1);
        }
    }
    println!("Created VEYXON project '{}'", name);
    println!("  {}/main.ve", name);
    println!("  {}/veyxon.toml", name);
    println!("  {}/README.md", name);
    println!("Run it with: cd {} && veyxon main.ve", name);
}

fn print_usage() {
    print_usage_to(&mut std::io::stderr());
}

fn print_usage_stdout() {
    print_usage_to(&mut std::io::stdout());
}

fn print_usage_to(out: &mut dyn std::io::Write) {
    use std::io::Write as _;
    let _ = writeln!(
        out,
        "VEYXON {} — Programming Language CLI",
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(out, "Usage:");
    let _ = writeln!(
        out,
        "  veyxon <file.ve>         Run a VEYXON program (--allow-net[=HOSTS] for standalone)"
    );
    let _ = writeln!(
        out,
        "  veyxon check [--json] <file.ve>  Run static checks (--json: machine-readable result for AI tools)"
    );
    let _ = writeln!(
        out,
        "  veyxon fmt <file.ve>...  Format .ve files in place (--check verify, --compact token-efficient)"
    );
    let _ = writeln!(out, "  veyxon build <file.ve>     Compile to native binary (--debug, --release, --target, --allow-net, --no-cache)");
    let _ = writeln!(
        out,
        "  veyxon ir <file.ve>        Lower, validate, and print typed IR"
    );
    let _ = writeln!(
        out,
        "  veyxon bytecode <file.ve>  Compile and disassemble bytecode"
    );
    let _ = writeln!(
        out,
        "  veyxon vm <file.ve>        Execute a VEYXON program in the VM (--allow-net[=HOSTS])"
    );
    let _ = writeln!(out, "  veyxon test <path>       Run '*_test.ve' tests in a file or directory (--allow-net[=HOSTS])");
    let _ = writeln!(out, "  veyxon preview <file.ve> Build browser WASM, serve it locally and open the browser (--port, --no-open)");
    let _ =
        writeln!(out,
        "  veyxon doctor            Check CLI version, PATH, compiler tools and target readiness"
    );
    let _ = writeln!(out, "  veyxon setup [target]    Guided optional toolchain setup (native, wasm, wasi, android; --yes, --dry-run)");
    let _ = writeln!(
        out,
        "  veyxon new <name>        Create a new VEYXON project folder"
    );
    let _ = writeln!(out, "  veyxon repl              Start interactive REPL");
    let _ = writeln!(
        out,
        "  veyxon lsp               Start Language Server Protocol server over stdio"
    );
    let _ = writeln!(
        out,
        "  veyxon pkg <cmd>         Manage VEYXON packages (init, add, install, verify, ...)"
    );
    let _ = writeln!(out, "  veyxon lex <file.ve>     Print tokens");
    let _ = writeln!(out, "  veyxon parse <file.ve>   Print AST");
    let _ = writeln!(out, "  veyxon --version         Print version");
    let _ = writeln!(out, "  veyxon --help            Print this help message");
}
