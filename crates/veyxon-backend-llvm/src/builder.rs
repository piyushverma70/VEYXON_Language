use std::fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::time::{SystemTime, UNIX_EPOCH};

use veyxon_diag::{Diagnostic, Span};
use veyxon_ir::IrProgram;

use crate::cache::{
    copy_atomic, copy_executable_atomic, sha256_file, sha256_hex, verify_cached_build,
    write_atomic, BuildLock, CacheCheck, CacheFingerprint, CacheManifest,
};
use crate::codegen::{emit_llvm_ir_with_debug_and_policy, LlvmModule, DEFAULT_DENY_POLICY_WIRE};
use crate::target::{resolve_android_api_level, BuildProfile, BuildTarget};
use crate::toolchain::ToolchainPaths;

pub use crate::target::{
    default_android_api_level, detect_android_arm64_missing_prerequisites,
    detect_linux_x64_missing_prerequisites, detect_windows_x64_missing_prerequisites,
    find_android_ndk_root, format_exe_filename, target_registry_summary, DebugFormat, ObjectFormat,
    TargetCheckStatus, DEFAULT_ANDROID_API_LEVEL,
};

#[derive(Debug, Clone)]
pub struct BuildOptions {
    pub profile: BuildProfile,
    pub target: BuildTarget,
    pub build_root: PathBuf,
    pub output_exe: PathBuf,
    pub no_cache: bool,
    /// Optional Android minimum API level (defaults to `VEYXON_ANDROID_API` or `21`).
    pub android_api: Option<u32>,
    /// Pairs of `(file_label, file_content)` for the entry file and all transitively imported modules.
    pub source_inputs: Vec<(String, String)>,
    /// Optional override for deterministic toolchain-version testing without env mutation.
    pub llvm_version_override: Option<String>,
    /// Optional override for runtime static archive path (useful for invalidation tests).
    pub rt_lib_override: Option<PathBuf>,
    /// Canonical serialized `NetworkPolicy` wire string embedded into the native executable.
    /// Defaults to fail-closed `DEFAULT_DENY_POLICY_WIRE` when `None`.
    pub net_policy_blob: Option<String>,
}

impl BuildOptions {
    pub fn new(
        profile: BuildProfile,
        target: BuildTarget,
        build_root: PathBuf,
        output_exe: PathBuf,
    ) -> Self {
        Self {
            profile,
            target,
            build_root,
            output_exe,
            no_cache: false,
            android_api: None,
            source_inputs: Vec::new(),
            llvm_version_override: None,
            rt_lib_override: None,
            net_policy_blob: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BuildArtifacts {
    pub llvm_ir_path: PathBuf,
    pub bitcode_path: PathBuf,
    pub opt_bitcode_path: PathBuf,
    pub object_path: PathBuf,
    pub exe_path: PathBuf,
    pub manifest_path: PathBuf,
    pub llvm_ir: String,
    pub opt_level: &'static str,
    pub cache_hit: bool,
    pub cache_reason: String,
    pub cache_key: String,
    pub debug_info: bool,
    pub target_triple: String,
}

struct StageDirGuard {
    path: PathBuf,
}

impl Drop for StageDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Compile a validated `IrProgram` via LLVM IR -> bitcode -> object -> native executable.
pub fn build_native(
    program: &IrProgram,
    opts: &BuildOptions,
) -> Result<BuildArtifacts, Vec<Diagnostic>> {
    build_native_with_progress(program, opts, |_| {})
}

/// Compile a validated `IrProgram` with stage-by-stage progress reporting.
pub fn build_native_with_progress<F>(
    program: &IrProgram,
    opts: &BuildOptions,
    mut on_progress: F,
) -> Result<BuildArtifacts, Vec<Diagnostic>>
where
    F: FnMut(&str),
{
    let span = Span::new(1, 1, 1);
    let file = &program.entry_file;
    let android_api = if opts.target == BuildTarget::AndroidArm64 {
        Some(resolve_android_api_level(opts.android_api).map_err(|msg| {
            vec![Diagnostic::error(
                "LLVM005",
                file,
                span,
                msg,
                "Pass '--android-api 21' (or higher) for Android ARM64 builds.",
            )]
        })?)
    } else {
        None
    };

    let mut tools = ToolchainPaths::discover_for_target(file, opts.profile, opts.target)?;
    if let Some(ref rt_override) = opts.rt_lib_override {
        tools.rt_lib = rt_override.clone();
    }

    let effective_triple = match android_api {
        Some(api) => format!("{}{}", opts.target.triple(), api),
        None => opts.target.triple().to_string(),
    };

    let emit_debug = opts.profile == BuildProfile::Debug;
    let opt_flag = opts.profile.opt_flag();
    let opt_flags_desc = match opts.profile {
        BuildProfile::Debug => "-O0 -g dwarf-4 (no strip)",
        BuildProfile::Release => "-O2 -function-sections -data-sections -Wl,--gc-sections -s",
    };

    let stem = Path::new(file)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("veyxon_app");

    let work_dir = opts
        .build_root
        .join(opts.target.id())
        .join(opts.profile.as_str())
        .join(stem);

    fs::create_dir_all(&work_dir).map_err(|e| {
        vec![Diagnostic::error(
            "LLVM003",
            file,
            span,
            format!(
                "Failed to create build directory '{}': {}.",
                work_dir.display(),
                e
            ),
            "Check filesystem write permissions for .veyxon-build.",
        )]
    })?;

    let rt_sha256 = sha256_file(&tools.rt_lib).map_err(|e| {
        vec![Diagnostic::error(
            "LLVM002",
            file,
            span,
            format!(
                "Failed to read native runtime archive '{}': {}.",
                tools.rt_lib.display(),
                e
            ),
            "Rebuild veyxon-rt-native or verify VEYXON_RT_LIB.",
        )]
    })?;

    let policy_blob = opts
        .net_policy_blob
        .as_deref()
        .unwrap_or(DEFAULT_DENY_POLICY_WIRE);

    // If caller passed no explicit source_inputs (e.g., synthetic IR tests), lower IR now so the cache key reflects the IR.
    let mut pre_emitted_ir: Option<LlvmModule> = None;
    let mut effective_sources: Vec<(String, String)> = if opts.source_inputs.is_empty() {
        let emitted = emit_llvm_ir_with_debug_and_policy(
            program,
            opts.target.triple(),
            emit_debug,
            policy_blob,
        )?;
        let res = vec![(file.clone(), emitted.llvm_ir.clone())];
        pre_emitted_ir = Some(emitted);
        res
    } else {
        opts.source_inputs.clone()
    };
    effective_sources.push(("<veyxon:net_policy>".to_string(), policy_blob.to_string()));

    let llvm_ver = opts
        .llvm_version_override
        .as_deref()
        .unwrap_or(&tools.llvm_version);

    let fp = CacheFingerprint::compute(
        env!("CARGO_PKG_VERSION"),
        opts.target.id(),
        &effective_triple,
        opts.profile.as_str(),
        opt_flags_desc,
        if emit_debug {
            opts.target.debug_format().as_str()
        } else {
            "none"
        },
        llvm_ver,
        &tools.linker_version,
        &rt_sha256,
        &effective_sources,
    );

    let llvm_ir_path = work_dir.join(format!("{}.ll", stem));
    let bitcode_path = work_dir.join(format!("{}.bc", stem));
    let opt_bitcode_path = work_dir.join(format!("{}.opt.bc", stem));
    let object_path = work_dir.join(format!("{}.{}", stem, opts.target.object_extension()));
    let cached_exe_name = match opts.target.exe_extension() {
        "" => format!("{}.cached", stem),
        ext => format!("{}.cached.{}", stem, ext),
    };
    let cached_exe_path = work_dir.join(cached_exe_name);
    let manifest_path = work_dir.join("cache.manifest");

    let _lock = BuildLock::acquire(&work_dir).map_err(|e| {
        vec![Diagnostic::error(
            "LLVM003",
            file,
            span,
            format!("Failed to acquire build cache lock: {}.", e),
            "Ensure no hung build process is holding .build.lock inside .veyxon-build.",
        )]
    })?;

    if !opts.no_cache {
        on_progress("Checking build cache...");
        match verify_cached_build(
            &work_dir,
            &llvm_ir_path,
            &bitcode_path,
            &opt_bitcode_path,
            &object_path,
            &cached_exe_path,
            &fp,
            opt_flag,
        ) {
            CacheCheck::Hit {
                cache_key,
                exe_sha256,
                ..
            } => {
                let needs_copy = !opts.output_exe.is_file()
                    || sha256_file(&opts.output_exe).ok().as_ref() != Some(&exe_sha256);
                if needs_copy {
                    copy_executable_atomic(&cached_exe_path, &opts.output_exe).map_err(|e| {
                        vec![Diagnostic::error(
                            "LLVM003",
                            file,
                            span,
                            format!(
                                "Failed to materialize cached executable '{}': {}.",
                                opts.output_exe.display(),
                                e
                            ),
                            "Check filesystem permissions for the output path.",
                        )]
                    })?;
                }
                let llvm_ir = fs::read_to_string(&llvm_ir_path).unwrap_or_default();
                on_progress("All inputs unchanged.");
                on_progress("Using cached build artifacts.");
                on_progress("Build completed.");
                return Ok(BuildArtifacts {
                    llvm_ir_path,
                    bitcode_path,
                    opt_bitcode_path,
                    object_path,
                    exe_path: opts.output_exe.clone(),
                    manifest_path,
                    llvm_ir,
                    opt_level: opt_flag,
                    cache_hit: true,
                    cache_reason: "cache hit (all inputs unchanged)".to_string(),
                    cache_key,
                    debug_info: emit_debug,
                    target_triple: effective_triple.clone(),
                });
            }
            CacheCheck::Miss { reason, .. } => {
                on_progress(&format!("Compiling {} ({})...", file, reason));
            }
        }
    } else {
        on_progress(&format!("Compiling {} (cache bypassed)...", file));
    }

    let miss_reason = if opts.no_cache {
        "cache bypassed (--no-cache)".to_string()
    } else {
        "rebuilt".to_string()
    };

    // Stage all intermediate outputs inside a temporary subdirectory so failed builds never corrupt prior cache entries.
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let stage_dir = work_dir.join(format!(".stage.{}.{}", process::id(), stamp));
    fs::create_dir_all(&stage_dir).map_err(|e| {
        vec![Diagnostic::error(
            "LLVM003",
            file,
            span,
            format!(
                "Failed to create staging directory '{}': {}.",
                stage_dir.display(),
                e
            ),
            "Check disk space and permissions inside .veyxon-build.",
        )]
    })?;
    let _stage_guard = StageDirGuard {
        path: stage_dir.clone(),
    };

    let stage_ll = stage_dir.join("module.ll");
    let stage_bc = stage_dir.join("module.bc");
    let stage_opt_bc = stage_dir.join("module.opt.bc");
    let stage_obj = stage_dir.join(format!("module.{}", opts.target.object_extension()));
    let stage_exe = stage_dir.join(match opts.target.exe_extension() {
        "" => "module_out".to_string(),
        ext => format!("module_out.{}", ext),
    });

    let llvm_mod = match pre_emitted_ir {
        Some(m) => m,
        None => emit_llvm_ir_with_debug_and_policy(
            program,
            opts.target.triple(),
            emit_debug,
            policy_blob,
        )?,
    };

    on_progress("Generating LLVM IR...");
    fs::write(&stage_ll, &llvm_mod.llvm_ir).map_err(|e| {
        vec![Diagnostic::error(
            "LLVM003",
            file,
            span,
            format!(
                "Failed to write staged LLVM IR '{}': {}.",
                stage_ll.display(),
                e
            ),
            "Check disk space and write permissions.",
        )]
    })?;

    // 1. Validate & assemble textual LLVM IR into bitcode using `llvm-as`.
    run_tool(
        file,
        span,
        "llvm-as",
        &tools.llvm_as,
        [stage_ll.as_os_str(), "-o".as_ref(), stage_bc.as_os_str()],
    )?;

    // 2. Optimize bitcode with `opt` (-O0 preserves debug info cleanly; -O2 optimizes release).
    run_tool(
        file,
        span,
        "opt",
        &tools.opt,
        [
            opt_flag.as_ref(),
            stage_bc.as_os_str(),
            "-o".as_ref(),
            stage_opt_bc.as_os_str(),
        ],
    )?;

    // 3. Emit native object file (COFF on Windows, PIC ELF on Linux) using `llc`.
    on_progress("Generating object file...");
    let mut llc_args: Vec<std::ffi::OsString> = vec![
        "-filetype=obj".into(),
        opt_flag.into(),
        format!("-mtriple={}", opts.target.triple()).into(),
    ];
    if opts.target.requires_pic() {
        llc_args.push("-relocation-model=pic".into());
    }
    if opts.profile == BuildProfile::Release {
        llc_args.push("-function-sections".into());
        llc_args.push("-data-sections".into());
    }
    llc_args.push(stage_opt_bc.clone().into());
    llc_args.push("-o".into());
    llc_args.push(stage_obj.clone().into());
    run_tool(file, span, "llc", &tools.llc, llc_args)?;

    // 4. Link object + static native runtime with target C linker driver + OS system libs.
    on_progress("Linking executable...");
    let mut link_args: Vec<std::ffi::OsString> = Vec::new();
    if let Some(api) = android_api {
        link_args.push(format!("--target=aarch64-linux-android{}", api).into());
        link_args.push("-pie".into());
    }
    if opts.target == BuildTarget::WindowsX64 {
        // The slim Windows bundle omits liblto_plugin.dll, but some MinGW
        // gcc builds enable -fuse-linker-plugin by default and then fail
        // to link at all. No LTO objects are linked, so opt out.
        link_args.push("-fno-use-linker-plugin".into());
    }
    link_args.push(stage_obj.clone().into());
    link_args.push(tools.rt_lib.clone().into());
    link_args.push("-o".into());
    link_args.push(stage_exe.clone().into());
    if opts.profile == BuildProfile::Release {
        link_args.push("-Wl,--gc-sections".into());
        link_args.push("-s".into());
    }
    if matches!(
        opts.target,
        BuildTarget::WindowsX64 | BuildTarget::WindowsArm64
    ) {
        // Built executables must run in a clean shell: statically link the
        // MinGW runtimes so no libwinpthread-1.dll / libgcc / libstdc++
        // DLL has to be found on PATH at run time.
        for flag in [
            "-static-libgcc",
            "-static-libstdc++",
            "-Wl,-Bstatic",
            "-lwinpthread",
            "-Wl,-Bdynamic",
        ] {
            link_args.push(flag.into());
        }
    }
    for sys_lib in opts.target.sys_libs() {
        link_args.push((*sys_lib).into());
    }
    run_tool(
        file,
        span,
        opts.target.linker_name(),
        &tools.linker_gcc,
        link_args,
    )?;

    // Compute artifact hashes BEFORE committing into the shared build cache.
    let ll_sha256 = sha256_hex(llvm_mod.llvm_ir.as_bytes());
    let bc_sha256 = sha256_file(&stage_bc).map_err(|e| io_err_diag(file, span, &stage_bc, e))?;
    let opt_bc_sha256 =
        sha256_file(&stage_opt_bc).map_err(|e| io_err_diag(file, span, &stage_opt_bc, e))?;
    let obj_sha256 = sha256_file(&stage_obj).map_err(|e| io_err_diag(file, span, &stage_obj, e))?;
    let exe_sha256 = sha256_file(&stage_exe).map_err(|e| io_err_diag(file, span, &stage_exe, e))?;

    // Commit cache artifacts and output executable atomically, writing `cache.manifest` last.
    copy_atomic(&stage_ll, &llvm_ir_path).map_err(|e| io_err_diag(file, span, &llvm_ir_path, e))?;
    copy_atomic(&stage_bc, &bitcode_path).map_err(|e| io_err_diag(file, span, &bitcode_path, e))?;
    copy_atomic(&stage_opt_bc, &opt_bitcode_path)
        .map_err(|e| io_err_diag(file, span, &opt_bitcode_path, e))?;
    copy_atomic(&stage_obj, &object_path).map_err(|e| io_err_diag(file, span, &object_path, e))?;
    copy_executable_atomic(&stage_exe, &cached_exe_path)
        .map_err(|e| io_err_diag(file, span, &cached_exe_path, e))?;
    copy_executable_atomic(&stage_exe, &opts.output_exe)
        .map_err(|e| io_err_diag(file, span, &opts.output_exe, e))?;

    let manifest = CacheManifest::from_artifacts(
        &fp,
        &ll_sha256,
        &bc_sha256,
        &opt_bc_sha256,
        &obj_sha256,
        &exe_sha256,
    );
    write_atomic(&manifest_path, manifest.serialize().as_bytes())
        .map_err(|e| io_err_diag(file, span, &manifest_path, e))?;

    on_progress("Build completed.");

    Ok(BuildArtifacts {
        llvm_ir_path,
        bitcode_path,
        opt_bitcode_path,
        object_path,
        exe_path: opts.output_exe.clone(),
        manifest_path,
        llvm_ir: llvm_mod.llvm_ir,
        opt_level: opt_flag,
        cache_hit: false,
        cache_reason: miss_reason,
        cache_key: fp.cache_key,
        debug_info: emit_debug,
        target_triple: effective_triple,
    })
}

fn io_err_diag(file: &str, span: Span, path: &Path, err: std::io::Error) -> Vec<Diagnostic> {
    vec![Diagnostic::error(
        "LLVM003",
        file,
        span,
        format!(
            "Failed to write build artifact '{}': {}.",
            path.display(),
            err
        ),
        "Verify disk space and permissions for the build/output paths.",
    )]
}

fn run_tool<I, S>(
    file: &str,
    span: Span,
    label: &str,
    exe: &Path,
    args: I,
) -> Result<(), Vec<Diagnostic>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let output = Command::new(exe).args(args).output().map_err(|e| {
        vec![Diagnostic::error(
            "LLVM004",
            file,
            span,
            format!("Failed to invoke {} ('{}'): {}.", label, exe.display(), e),
            "Verify the LLVM/MinGW installation on F: drive.",
        )]
    })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else {
            stdout.trim().to_string()
        };
        return Err(vec![Diagnostic::error(
            "LLVM004",
            file,
            span,
            format!("{} failed ({}): {}", label, output.status, detail),
            "Inspect the generated LLVM IR in .veyxon-build for details.",
        )]);
    }

    Ok(())
}
