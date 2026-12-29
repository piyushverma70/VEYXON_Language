use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::thread;

use veyxon_backend_llvm::cache::sha256_file;
use veyxon_backend_llvm::{
    build_native, emit_llvm_ir_with_debug, format_exe_filename, BuildOptions, BuildProfile,
    BuildTarget, DebugFormat, ObjectFormat, TargetCheckStatus, ToolchainPaths,
};
use veyxon_diag::Span;
use veyxon_ir::{
    compile_to_ir, compile_to_ir_with_files, BlockId, FuncId, IrBasicBlock, IrFunction, IrInst,
    IrInstKind, IrProgram, IrType, ValueId, VarId,
};
use veyxon_syntax::{load_project, parse};

fn m74_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("veyxon_m74_tests").join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create m74 test dir");
    dir
}

/// Run a freshly built executable, retrying briefly on ETXTBSY
/// ("Text file busy"): on Linux a just-written binary can still be
/// open for writing in a parallel test thread's forked child, which
/// makes exec fail transiently.
fn run_exe(path: &Path) -> std::process::Output {
    for attempt in 0..50 {
        match Command::new(path).output() {
            Ok(out) => return out,
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 49 => {
                thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(e) => panic!("run {}: {e}", path.display()),
        }
    }
    unreachable!()
}

fn find_bin(candidates: &[&str], fallback_dirs: &[&str]) -> PathBuf {
    for dir in fallback_dirs {
        for name in candidates {
            let cand = Path::new(dir).join(name);
            if cand.is_file() {
                return cand;
            }
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            for name in candidates {
                let cand = dir.join(name);
                if cand.is_file() {
                    return cand;
                }
            }
        }
    }
    PathBuf::from(candidates[0])
}

#[test]
fn debug_metadata_generation_multi_file_dwarf_and_gdb() {
    let target = BuildTarget::host_default();
    let dir = m74_dir("dwarf_gdb");
    let helper_path = dir.join("math_help.ve");
    let main_path = dir.join("app.ve");

    fs::write(
        &helper_path,
        "function double_add(a: i32, b: i32)\n    var sum: i32 = a + b\n    return sum * 2\nend\n",
    )
    .unwrap();
    fs::write(
        &main_path,
        "use \"math_help.ve\"\n\nvar x: i32 = 10\nvar res: i32 = double_add(x, 5)\nshow res\n",
    )
    .unwrap();

    let loaded = load_project(&main_path).expect("load multi-file project");
    let ir = compile_to_ir_with_files(&loaded.entry_file, &loaded.program, &loaded.func_files)
        .expect("ir ok");

    // 1. Verify debug vs release LLVM IR emission flags
    let dbg_mod = emit_llvm_ir_with_debug(&ir, target.triple(), true).expect("emit debug ir");
    assert!(dbg_mod.debug_info);
    assert!(dbg_mod.llvm_ir.contains("!llvm.dbg.cu = !{!0}"));
    assert!(dbg_mod.llvm_ir.contains("!\"Dwarf Version\", i32 4"));
    assert!(!dbg_mod.llvm_ir.contains("CodeView"));
    assert!(dbg_mod.llvm_ir.contains("!DICompileUnit("));
    assert!(dbg_mod
        .llvm_ir
        .contains("!DISubprogram(name: \"double_add\""));
    assert!(dbg_mod.llvm_ir.contains("math_help.ve"));
    assert!(dbg_mod.llvm_ir.contains("app.ve"));
    assert!(dbg_mod.llvm_ir.contains("@llvm.dbg.declare("));
    assert!(dbg_mod.llvm_ir.contains("!DILocalVariable(name: \"res\""));
    assert!(dbg_mod.llvm_ir.contains("!DILocation(line:"));

    let rel_mod = emit_llvm_ir_with_debug(&ir, target.triple(), false).expect("emit release ir");
    assert!(!rel_mod.debug_info);
    assert!(!rel_mod.llvm_ir.contains("!llvm.dbg.cu"));
    assert!(!rel_mod.llvm_ir.contains("@llvm.dbg.declare"));

    // 2. Build both Debug and Release profiles into shared .veyxon-build root
    let build_root = dir.join(".veyxon-build");
    let source_inputs: Vec<(String, String)> = loaded
        .sources
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();

    let dbg_exe = dir.join(format_exe_filename("app_dbg", target));
    let mut dbg_opts = BuildOptions::new(
        BuildProfile::Debug,
        target,
        build_root.clone(),
        dbg_exe.clone(),
    );
    dbg_opts.source_inputs = source_inputs.clone();
    let dbg_art = build_native(&ir, &dbg_opts).expect("debug build ok");
    assert!(dbg_art.debug_info);
    assert_eq!(dbg_art.opt_level, "-O0");

    let rel_exe = dir.join(format_exe_filename("app_rel", target));
    let mut rel_opts = BuildOptions::new(
        BuildProfile::Release,
        target,
        build_root.clone(),
        rel_exe.clone(),
    );
    rel_opts.source_inputs = source_inputs;
    let rel_art = build_native(&ir, &rel_opts).expect("release build ok");
    assert!(!rel_art.debug_info);
    assert_eq!(rel_art.opt_level, "-O2");
    assert_ne!(dbg_art.object_path.parent(), rel_art.object_path.parent());

    // Execute both binaries and verify parity
    let dbg_run = run_exe(&dbg_exe);
    let rel_run = run_exe(&rel_exe);
    assert!(dbg_run.status.success() && rel_run.status.success());
    assert_eq!(String::from_utf8_lossy(&dbg_run.stdout).trim(), "30");
    assert_eq!(String::from_utf8_lossy(&rel_run.stdout).trim(), "30");

    // 3. Inspect object format (COFF or ELF) & DWARF sections
    let readobj = find_bin(
        &[
            "llvm-readobj.exe",
            "llvm-readobj",
            "llvm-readobj-18",
            "llvm-readobj-19",
        ],
        &[r"PATH", "/usr/bin"],
    );
    let obj_sec_out = Command::new(&readobj)
        .args([
            "--file-headers",
            "--sections",
            dbg_art.object_path.to_str().unwrap(),
        ])
        .output()
        .expect("run llvm-readobj on obj");
    assert!(obj_sec_out.status.success());
    let obj_sec_str = String::from_utf8_lossy(&obj_sec_out.stdout);
    match target.object_format() {
        ObjectFormat::Coff => assert!(obj_sec_str.contains("COFF")),
        ObjectFormat::Elf => assert!(
            obj_sec_str.contains("elf64-x86-64") || obj_sec_str.contains("ELF64"),
            "expected ELF object header: {}",
            obj_sec_str
        ),
    }
    assert!(
        obj_sec_str.contains(".debug_info") && obj_sec_str.contains(".debug_line"),
        "expected DWARF sections in debug object: {}",
        obj_sec_str
    );

    if target.object_format() == ObjectFormat::Elf {
        let ldd = Command::new("ldd").arg(&rel_exe).output();
        if let Ok(out) = ldd {
            assert!(out.status.success());
            let s = String::from_utf8_lossy(&out.stdout);
            assert!(
                s.contains("libc.so"),
                "expected standard glibc runtime dependency in ldd output: {}",
                s
            );
        }
    }

    let objdump = find_bin(
        &["objdump.exe", "objdump", "llvm-objdump"],
        &[r"PATH", "/usr/bin"],
    );
    let rel_sec_out = Command::new(&objdump)
        .args(["-h", rel_exe.to_str().unwrap()])
        .output()
        .expect("run objdump on release exe");
    assert!(rel_sec_out.status.success());
    assert!(
        !String::from_utf8_lossy(&rel_sec_out.stdout).contains(".debug_info"),
        "release executable should strip .debug_info"
    );

    let dwarfdump = find_bin(
        &[
            "llvm-dwarfdump.exe",
            "llvm-dwarfdump",
            "llvm-dwarfdump-18",
            "llvm-dwarfdump-19",
        ],
        &[r"PATH", "/usr/bin"],
    );
    let dwarf_out = Command::new(&dwarfdump)
        .args(["--debug-line", "--debug-info", dbg_exe.to_str().unwrap()])
        .output()
        .expect("run llvm-dwarfdump");
    assert!(dwarf_out.status.success());
    let dwarf_str = String::from_utf8_lossy(&dwarf_out.stdout);
    assert!(dwarf_str.contains("app.ve"), "missing app.ve in DWARF");
    assert!(
        dwarf_str.contains("math_help.ve"),
        "missing math_help.ve in DWARF"
    );
    assert!(
        dwarf_str.contains("double_add"),
        "missing double_add subprogram in DWARF"
    );

    // 4. Perform real GDB source-level breakpoint & stepping verification
    let gdb = find_bin(&["gdb.exe", "gdb"], &[r"PATH", "/usr/bin"]);
    let gdb_exe_arg = dbg_exe.to_string_lossy().replace('\\', "/");
    let gdb_script = dir.join("verify.gdb");
    fs::write(
        &gdb_script,
        format!(
            "file \"{}\"\nbreak app.ve:4\nrun\nprint x\nstep\nbacktrace\ncontinue\n",
            gdb_exe_arg
        ),
    )
    .expect("write gdb command script");
    let gdb_out = Command::new(&gdb)
        .arg("-batch")
        .arg("-x")
        .arg(&gdb_script)
        .output()
        .expect("run gdb batch test");
    assert!(
        gdb_out.status.success(),
        "gdb failed: {}",
        String::from_utf8_lossy(&gdb_out.stderr)
    );
    let gdb_str = String::from_utf8_lossy(&gdb_out.stdout);
    assert!(
        gdb_str.contains("Breakpoint 1")
            && gdb_str.contains("at app.ve:4")
            && gdb_str.contains("$1 = 10")
            && gdb_str.contains("double_add")
            && gdb_str.contains("30"),
        "unexpected gdb session output:\n{}",
        gdb_str
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn build_cache_hit_miss_dependency_toolchain_and_archive_invalidation() {
    let target = BuildTarget::host_default();
    let dir = m74_dir("cache_invalidation");
    let mod_path = dir.join("helper.ve");
    let entry_path = dir.join("main.ve");
    let build_root = dir.join(".veyxon-build");
    let exe_path = dir.join(format_exe_filename("main", target));

    fs::write(&mod_path, "function bonus(n: i32)\n    return n + 5\nend\n").unwrap();
    fs::write(&entry_path, "use \"helper.ve\"\nshow bonus(10)\n").unwrap();

    let load_and_opts = |profile: BuildProfile, no_cache: bool| {
        let loaded = load_project(&entry_path).expect("load ok");
        let ir = compile_to_ir_with_files(&loaded.entry_file, &loaded.program, &loaded.func_files)
            .expect("ir ok");
        let mut opts = BuildOptions::new(profile, target, build_root.clone(), exe_path.clone());
        opts.no_cache = no_cache;
        opts.source_inputs = loaded
            .sources
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        (ir, opts)
    };

    // 1. First build -> miss
    let (ir1, opts1) = load_and_opts(BuildProfile::Release, false);
    let a1 = build_native(&ir1, &opts1).expect("first build ok");
    assert!(!a1.cache_hit);
    assert_eq!(
        String::from_utf8_lossy(&Command::new(&exe_path).output().unwrap().stdout).trim(),
        "15"
    );

    // 2. Unchanged second build -> cache hit
    let a2 = build_native(&ir1, &opts1).expect("second build ok");
    assert!(a2.cache_hit);
    assert_eq!(a2.cache_key, a1.cache_key);

    // 3. Explicit --no-cache forces rebuild
    let (ir_nc, opts_nc) = load_and_opts(BuildProfile::Release, true);
    let a_nc = build_native(&ir_nc, &opts_nc).expect("no-cache build ok");
    assert!(!a_nc.cache_hit);
    assert!(a_nc.cache_reason.contains("--no-cache"));

    // 4. Editing imported module invalidates cache and updates binary output
    fs::write(
        &mod_path,
        "function bonus(n: i32)\n    return n + 20\nend\n",
    )
    .unwrap();
    let (ir_mod, opts_mod) = load_and_opts(BuildProfile::Release, false);
    let a_mod = build_native(&ir_mod, &opts_mod).expect("rebuild after module edit");
    assert!(!a_mod.cache_hit);
    assert_ne!(a_mod.cache_key, a2.cache_key);
    assert_eq!(
        String::from_utf8_lossy(&Command::new(&exe_path).output().unwrap().stdout).trim(),
        "30"
    );

    // 5. Editing entry file invalidates cache
    fs::write(&entry_path, "use \"helper.ve\"\nshow bonus(100)\n").unwrap();
    let (ir_ent, opts_ent) = load_and_opts(BuildProfile::Release, false);
    let a_ent = build_native(&ir_ent, &opts_ent).expect("rebuild after entry edit");
    assert!(!a_ent.cache_hit);
    assert_eq!(
        String::from_utf8_lossy(&Command::new(&exe_path).output().unwrap().stdout).trim(),
        "120"
    );

    // 6. Debug profile does not hit Release cache
    let (ir_dbg, opts_dbg) = load_and_opts(BuildProfile::Debug, false);
    let a_dbg = build_native(&ir_dbg, &opts_dbg).expect("debug build ok");
    assert!(!a_dbg.cache_hit);
    assert_ne!(a_dbg.cache_key, a_ent.cache_key);

    // 7. LLVM toolchain version change invalidates cache
    let mut opts_llvm = opts_ent.clone();
    opts_llvm.llvm_version_override = Some("LLVM 99.0.0-test".to_string());
    let a_llvm = build_native(&ir_ent, &opts_llvm).expect("llvm version rebuild ok");
    assert!(!a_llvm.cache_hit);
    assert_ne!(a_llvm.cache_key, a_ent.cache_key);

    // 8. Native runtime archive change invalidates cache
    let tools =
        ToolchainPaths::discover_for_target(&ir_ent.entry_file, BuildProfile::Release, target)
            .unwrap();
    let rt_copy = dir.join("libveyxon_rt_native_copy.a");
    let mut rt_bytes = fs::read(&tools.rt_lib).unwrap();
    // Append a harmless AR comment padding newline after archive bytes so hash differs while linker still accepts it?
    // Even safer: test via valid archive copy first (different path doesn't change hash!), then test cache key mismatch vs modified copy!
    fs::write(&rt_copy, &rt_bytes).unwrap();
    let mut opts_rt = opts_ent.clone();
    opts_rt.rt_lib_override = Some(rt_copy.clone());
    // Wait: a_llvm overwrote the manifest with llvm=99.0.0, so restore normal cache first:
    let restored = build_native(&ir_ent, &opts_ent).unwrap();
    assert!(!restored.cache_hit);
    // Identical archive bytes at another path STILL hits cache (content-based, not path-based!):
    let hit_same_rt = build_native(&ir_ent, &opts_rt).unwrap();
    assert!(hit_same_rt.cache_hit);
    // Append a trailing zero-byte padding (ar ignores trailing newline padding -> valid archive, new SHA-256)
    rt_bytes.extend_from_slice(b"\n");
    fs::write(&rt_copy, &rt_bytes).unwrap();
    let miss_new_rt = build_native(&ir_ent, &opts_rt).unwrap();
    assert!(!miss_new_rt.cache_hit);
    assert_ne!(miss_new_rt.cache_key, restored.cache_key);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cache_corruption_failed_build_isolation_and_concurrency() {
    let target = BuildTarget::host_default();
    let dir = m74_dir("cache_safety");
    let build_root = dir.join(".veyxon-build");
    let exe_path = dir.join(format_exe_filename("app", target));
    let prog = parse("safe.ve", "show 42\n").unwrap();
    let ir = compile_to_ir("safe.ve", &prog).unwrap();

    let mut opts = BuildOptions::new(
        BuildProfile::Debug,
        target,
        build_root.clone(),
        exe_path.clone(),
    );
    opts.source_inputs = vec![("safe.ve".into(), "show 42\n".into())];

    let ok1 = build_native(&ir, &opts).expect("initial build ok");
    assert!(!ok1.cache_hit);

    // 1. Corrupt manifest -> cache miss & clean recovery
    fs::write(
        &ok1.manifest_path,
        "corrupted=invalid_manifest_without_schema\n",
    )
    .unwrap();
    let ok2 = build_native(&ir, &opts).expect("recover from bad manifest");
    assert!(!ok2.cache_hit);

    // 2. Corrupt cached object file -> checksum mismatch -> clean recovery
    fs::write(&ok2.object_path, b"not_a_valid_coff_object").unwrap();
    let ok3 = build_native(&ir, &opts).expect("recover from corrupted object");
    assert!(!ok3.cache_hit);
    assert!(
        build_native(&ir, &opts)
            .expect("hit after recovery")
            .cache_hit
    );

    let good_manifest = fs::read_to_string(&ok3.manifest_path).unwrap();
    let good_exe_hash = sha256_file(&exe_path).unwrap();

    // 3. Failed subsequent build must NOT corrupt previous valid cache manifest or output_exe
    let bad_ir = IrProgram {
        entry_file: "safe.ve".into(),
        std_modules: vec![],
        entry_func: FuncId(0),
        func_files: HashMap::new(),
        functions: vec![IrFunction {
            id: FuncId(0),
            name: "__main".into(),
            params: vec![],
            return_type: IrType::Unit,
            vars: vec![],
            entry: BlockId(0),
            span: Span::new(1, 1, 1),
            blocks: vec![IrBasicBlock {
                id: BlockId(0),
                label: "entry".into(),
                insts: vec![IrInst {
                    kind: IrInstKind::LoadVar {
                        dest: ValueId(0),
                        var: VarId(77),
                        ty: IrType::I32,
                    },
                    span: Span::new(1, 1, 1),
                }],
                terminator: None,
            }],
        }],
    };
    let mut bad_opts = opts.clone();
    bad_opts.source_inputs = vec![("safe.ve".into(), "broken source".into())];
    assert!(build_native(&bad_ir, &bad_opts).is_err());
    assert_eq!(
        fs::read_to_string(&ok3.manifest_path).unwrap(),
        good_manifest
    );
    assert_eq!(sha256_file(&exe_path).unwrap(), good_exe_hash);
    assert!(
        build_native(&ir, &opts)
            .expect("prior cache still valid")
            .cache_hit
    );

    // 4. Concurrent threads compiling to the same cache directory must not corrupt artifacts
    let ir_arc = Arc::new(ir);
    let opts_arc = Arc::new(opts);
    let mut handles = Vec::new();
    for _ in 0..4 {
        let ir_c = Arc::clone(&ir_arc);
        let mut opts_c = (*opts_arc).clone();
        opts_c.no_cache = true; // exercise lock + staging writes concurrently
        handles.push(thread::spawn(move || build_native(&ir_c, &opts_c)));
    }
    for h in handles {
        let res = h
            .join()
            .expect("thread finished")
            .expect("concurrent build ok");
        let run = Command::new(&res.exe_path).output().unwrap();
        assert!(run.status.success());
        assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn target_registry_validation_and_deterministic_ll_reproducibility() {
    assert_eq!(
        BuildTarget::parse("windows-x64"),
        Some(BuildTarget::WindowsX64)
    );
    assert_eq!(
        BuildTarget::parse("x86_64-pc-windows-gnu"),
        Some(BuildTarget::WindowsX64)
    );
    assert_eq!(BuildTarget::parse("linux-x64"), Some(BuildTarget::LinuxX64));
    assert_eq!(
        BuildTarget::parse("windows-arm64"),
        Some(BuildTarget::WindowsArm64)
    );
    assert_eq!(
        BuildTarget::parse("linux-arm64"),
        Some(BuildTarget::LinuxArm64)
    );
    assert_eq!(
        BuildTarget::parse("android-arm64"),
        Some(BuildTarget::AndroidArm64)
    );
    assert_eq!(
        BuildTarget::parse("aarch64-linux-android"),
        Some(BuildTarget::AndroidArm64)
    );
    assert_eq!(BuildTarget::parse("unknown-cpu"), None);

    assert_eq!(BuildTarget::LinuxX64.arch(), "x86_64");
    assert_eq!(BuildTarget::LinuxX64.abi(), "gnu");
    assert_eq!(BuildTarget::LinuxX64.object_format(), ObjectFormat::Elf);
    assert_eq!(BuildTarget::LinuxX64.debug_format(), DebugFormat::Dwarf4);
    assert_eq!(
        BuildTarget::LinuxX64.runtime_archive_name(),
        "libveyxon_rt_native.a"
    );
    assert_eq!(BuildTarget::WindowsX64.object_format(), ObjectFormat::Coff);
    assert_eq!(BuildTarget::AndroidArm64.triple(), "aarch64-linux-android");

    assert_eq!(
        BuildTarget::host_default().check_host_support(),
        TargetCheckStatus::Verified
    );
    assert!(matches!(
        BuildTarget::WindowsArm64.check_host_support(),
        TargetCheckStatus::Unsupported(_)
    ));
    if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        assert!(matches!(
            BuildTarget::LinuxArm64.check_host_support(),
            TargetCheckStatus::Verified | TargetCheckStatus::MissingPrerequisites(_)
        ));
    } else {
        assert!(matches!(
            BuildTarget::LinuxArm64.check_host_support(),
            TargetCheckStatus::Unsupported(_)
        ));
    }
    assert!(matches!(
        BuildTarget::AndroidArm64.check_host_support(),
        TargetCheckStatus::Verified | TargetCheckStatus::MissingPrerequisites(_)
    ));

    let prog = parse("repro.ve", "a = 20\nb = 22\nshow a + b\n").unwrap();
    let ir = compile_to_ir("repro.ve", &prog).unwrap();

    // Verify unsupported cross-targets fail cleanly with actionable LLVM005 diagnostics
    if cfg!(not(target_os = "linux")) {
        let linux_err = build_native(
            &ir,
            &BuildOptions::new(
                BuildProfile::Release,
                BuildTarget::LinuxX64,
                m74_dir("linux_probe"),
                PathBuf::from("repro"),
            ),
        )
        .expect_err("linux-x64 must report missing prerequisites on Windows host");
        assert_eq!(linux_err[0].code, "LLVM005");
        assert!(linux_err[0].message.contains("linux-x64"));
    } else {
        let win_err = build_native(
            &ir,
            &BuildOptions::new(
                BuildProfile::Release,
                BuildTarget::WindowsX64,
                m74_dir("win_probe"),
                PathBuf::from("repro.exe"),
            ),
        )
        .expect_err("windows-x64 must report missing cross prerequisites on Linux host");
        assert_eq!(win_err[0].code, "LLVM005");
        assert!(win_err[0].message.contains("windows-x64"));
    }

    let mut unsupported_targets = vec![BuildTarget::WindowsArm64];
    if !cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        unsupported_targets.push(BuildTarget::LinuxArm64);
    }
    for unsupported in unsupported_targets {
        let err = build_native(
            &ir,
            &BuildOptions::new(
                BuildProfile::Release,
                unsupported,
                m74_dir(&format!("probe_{}", unsupported.id())),
                PathBuf::from(format_exe_filename("repro_arm", unsupported)),
            ),
        )
        .expect_err("planned target must fail cleanly");
        assert_eq!(err[0].code, "LLVM005");
    }

    let host = BuildTarget::host_default();
    let d1 = m74_dir("repro1");
    let d2 = m74_dir("repro2");
    let b1 = build_native(
        &ir,
        &BuildOptions::new(
            BuildProfile::Debug,
            host,
            d1.join(".veyxon-build"),
            d1.join(format_exe_filename("a", host)),
        ),
    )
    .unwrap();
    let b2 = build_native(
        &ir,
        &BuildOptions::new(
            BuildProfile::Debug,
            host,
            d2.join(".veyxon-build"),
            d2.join(format_exe_filename("b", host)),
        ),
    )
    .unwrap();
    assert_eq!(b1.cache_key, b2.cache_key);
    assert_eq!(b1.llvm_ir, b2.llvm_ir);
    assert_eq!(
        sha256_file(&b1.bitcode_path).unwrap(),
        sha256_file(&b2.bitcode_path).unwrap()
    );
    assert_eq!(
        sha256_file(&b1.opt_bitcode_path).unwrap(),
        sha256_file(&b2.opt_bitcode_path).unwrap()
    );
    let out1 = Command::new(&b1.exe_path).output().unwrap();
    let out2 = Command::new(&b2.exe_path).output().unwrap();
    assert!(out1.status.success() && out2.status.success());
    assert_eq!(out1.stdout, out2.stdout);

    // Verify cross-platform cache key isolation between WindowsX64 and LinuxX64
    let win_fp = veyxon_backend_llvm::cache::CacheFingerprint::compute(
        env!("CARGO_PKG_VERSION"),
        BuildTarget::WindowsX64.id(),
        BuildTarget::WindowsX64.triple(),
        "release",
        "-O2",
        "none",
        "LLVM 23.1.7",
        "gcc 16.2",
        "deadbeef",
        &[("app.ve".into(), "show 1".into())],
    );
    let lin_fp = veyxon_backend_llvm::cache::CacheFingerprint::compute(
        env!("CARGO_PKG_VERSION"),
        BuildTarget::LinuxX64.id(),
        BuildTarget::LinuxX64.triple(),
        "release",
        "-O2",
        "none",
        "LLVM 23.1.7",
        "gcc 16.2",
        "deadbeef",
        &[("app.ve".into(), "show 1".into())],
    );
    assert_ne!(win_fp.cache_key, lin_fp.cache_key);

    let _ = fs::remove_dir_all(&d1);
    let _ = fs::remove_dir_all(&d2);
}
