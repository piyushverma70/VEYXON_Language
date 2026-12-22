use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::time::{SystemTime, UNIX_EPOCH};

use veyxon_backend_llvm::cache::{
    copy_atomic, sha256_file, sha256_hex, verify_cached_build, write_atomic, BuildLock, CacheCheck,
    CacheFingerprint, CacheManifest,
};
use veyxon_backend_llvm::BuildProfile;
use veyxon_diag::{Diagnostic, Span};
use veyxon_ir::IrProgram;

use crate::codegen::emit_wasm_llvm_ir_for_target;
use crate::host::{generate_browser_html, generate_host_js, HOST_ABI_VERSION};
use crate::target::WasmTarget;
use crate::toolchain::{WasiToolchainPaths, WasmToolchainPaths};
use crate::validate::{validate_wasm_binary, validate_wasm_component, WasmValidatorKind};

#[derive(Debug, Clone)]
pub struct WasmBuildOptions {
    pub profile: BuildProfile,
    pub target: WasmTarget,
    pub build_root: PathBuf,
    pub output_wasm: PathBuf,
    pub no_cache: bool,
    pub source_inputs: Vec<(String, String)>,
}

impl WasmBuildOptions {
    pub fn new(
        profile: BuildProfile,
        target: WasmTarget,
        build_root: PathBuf,
        output_wasm: PathBuf,
    ) -> Self {
        Self {
            profile,
            target,
            build_root,
            output_wasm,
            no_cache: false,
            source_inputs: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct WasmBuildArtifacts {
    pub llvm_ir_path: PathBuf,
    pub bitcode_path: PathBuf,
    pub opt_bitcode_path: PathBuf,
    pub object_path: PathBuf,
    pub wasm_path: PathBuf,
    pub js_path: Option<PathBuf>,
    pub html_path: Option<PathBuf>,
    pub manifest_path: PathBuf,
    pub llvm_ir: String,
    pub opt_level: &'static str,
    pub cache_hit: bool,
    pub cache_reason: String,
    pub cache_key: String,
    pub validator: WasmValidatorKind,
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

/// Default output `.wasm` location: `<build_root>/wasm-web/<profile>/<stem>.wasm`.
pub fn default_wasm_output_path(
    build_root: &Path,
    target: WasmTarget,
    profile: BuildProfile,
    stem: &str,
) -> PathBuf {
    build_root
        .join(target.cache_dir_name())
        .join(profile.as_str())
        .join(format!("{}.wasm", stem))
}

pub fn build_wasm(
    program: &IrProgram,
    opts: &WasmBuildOptions,
) -> Result<WasmBuildArtifacts, Vec<Diagnostic>> {
    build_wasm_with_progress(program, opts, |_| {})
}

pub fn build_wasm_with_progress<F>(
    program: &IrProgram,
    opts: &WasmBuildOptions,
    mut on_progress: F,
) -> Result<WasmBuildArtifacts, Vec<Diagnostic>>
where
    F: FnMut(&str),
{
    let span = Span::new(1, 1, 1);
    let file = &program.entry_file;
    opts.target.ensure_supported(file, span)?;

    let is_wasi = opts.target == WasmTarget::Wasm32Wasip2;
    let tools = WasmToolchainPaths::discover(file)?;
    let wasi_tools = if is_wasi {
        Some(WasiToolchainPaths::discover(file)?)
    } else {
        None
    };
    let opt_flag = opts.profile.opt_flag();
    let opt_flags_desc = match (is_wasi, opts.profile) {
        (false, BuildProfile::Debug) => "wasm32 -O0 (debug)",
        (false, BuildProfile::Release) => "wasm32 -O2 --gc-sections --strip-all",
        (true, BuildProfile::Debug) => "wasm32-wasip2 -O0 (debug)",
        (true, BuildProfile::Release) => "wasm32-wasip2 -O2 (component)",
    };

    let Some(wasm_filename) = opts.output_wasm.file_name().and_then(|s| s.to_str()) else {
        return Err(vec![Diagnostic::error(
            "WASM003",
            file,
            span,
            format!(
                "Output WebAssembly path '{}' must end in a valid UTF-8 filename.",
                opts.output_wasm.display()
            ),
            "Specify a UTF-8 output filename such as '-o app.wasm'.",
        )]);
    };
    let wasm_filename = wasm_filename.to_string();

    let stem = opts
        .output_wasm
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("veyxon_app");

    let bundle_dir = opts
        .output_wasm
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    // Keep cache artifacts completely outside the publishable browser bundle directory.
    let cache_dir = opts
        .build_root
        .join(opts.target.cache_dir_name())
        .join(".cache")
        .join(opts.profile.as_str())
        .join(stem);

    let (js_path, html_path, host_js_text, host_html_text) = if is_wasi {
        (None, None, None, None)
    } else {
        let js_filename = format!("{}.js", stem);
        let jp = bundle_dir.join(&js_filename);
        let hp = bundle_dir.join("index.html");
        if opts.output_wasm == jp || opts.output_wasm == hp {
            return Err(vec![Diagnostic::error(
                "WASM003",
                file,
                span,
                format!(
                    "Output WebAssembly path '{}' collides with generated host file ('{}' or '{}').",
                    opts.output_wasm.display(),
                    jp.display(),
                    hp.display()
                ),
                "Choose a '.wasm' output filename such as '-o dist/app.wasm'.",
            )]);
        }
        let j_text = generate_host_js(&wasm_filename);
        let h_text = generate_browser_html(stem, &js_filename, &wasm_filename);
        (Some(jp), Some(hp), Some(j_text), Some(h_text))
    };

    fs::create_dir_all(&bundle_dir).map_err(|e| {
        vec![Diagnostic::error(
            "WASM003",
            file,
            span,
            format!(
                "Failed to create WebAssembly output directory '{}': {}.",
                bundle_dir.display(),
                e
            ),
            "Check directory write permissions.",
        )]
    })?;
    fs::create_dir_all(&cache_dir).map_err(|e| {
        vec![Diagnostic::error(
            "WASM003",
            file,
            span,
            format!(
                "Failed to create WebAssembly cache directory '{}': {}.",
                cache_dir.display(),
                e
            ),
            "Check directory write permissions for .veyxon-build.",
        )]
    })?;

    let llvm_mod = emit_wasm_llvm_ir_for_target(program, opts.target, opts.target.triple())?;
    let ir_sha256 = sha256_hex(llvm_mod.llvm_ir.as_bytes());

    let mut sources = if opts.source_inputs.is_empty() {
        let src_text = fs::read_to_string(file).unwrap_or_default();
        vec![(file.to_string(), src_text)]
    } else {
        opts.source_inputs.clone()
    };
    sources.push(("__veyxon_wasm_ir__".to_string(), ir_sha256));

    let wasi_rlib = if let Some(ref wt) = wasi_tools {
        Some(resolve_or_build_wasi_rlib(
            file,
            opts.profile,
            &opts.build_root,
            &wt.rustc,
            &wt.rustc_version,
        )?)
    } else {
        None
    };

    let (host_abi_hash, linker_version) =
        if let (Some(ref wt), Some(ref rlib)) = (&wasi_tools, &wasi_rlib) {
            let rlib_sha = sha256_file(rlib).unwrap_or_default();
            let abi = sha256_hex(format!("wasi-0.2-component-v1:{}", rlib_sha).as_bytes());
            (abi, wt.rustc_version.as_str())
        } else {
            let j_text = host_js_text.as_deref().unwrap_or("");
            let h_text = host_html_text.as_deref().unwrap_or("");
            let abi = sha256_hex(
                format!(
                    "{}:{}:{}:{}",
                    HOST_ABI_VERSION,
                    wasm_filename,
                    sha256_hex(j_text.as_bytes()),
                    sha256_hex(h_text.as_bytes())
                )
                .as_bytes(),
            );
            (abi, tools.wasm_ld_version.as_str())
        };

    let fp = CacheFingerprint::compute(
        env!("CARGO_PKG_VERSION"),
        opts.target.id(),
        opts.target.triple(),
        opts.profile.as_str(),
        opt_flags_desc,
        "wasm-none",
        &tools.llvm_version,
        linker_version,
        &host_abi_hash,
        &sources,
    );

    let ll_path = cache_dir.join(format!("{}.ll", stem));
    let bc_path = cache_dir.join(format!("{}.bc", stem));
    let opt_bc_path = cache_dir.join(format!("{}.opt.bc", stem));
    let obj_path = cache_dir.join(format!("{}.o", stem));
    let cached_wasm_path = cache_dir.join(format!("{}.cached.wasm", stem));
    let manifest_path = cache_dir.join("cache.manifest");

    let _lock = BuildLock::acquire(&cache_dir).map_err(|e| io_err(file, span, e))?;

    if !opts.no_cache {
        if let CacheCheck::Hit {
            cache_key,
            opt_level,
            ..
        } = verify_cached_build(
            &cache_dir,
            &ll_path,
            &bc_path,
            &opt_bc_path,
            &obj_path,
            &cached_wasm_path,
            &fp,
            opt_flag,
        ) {
            on_progress(&format!(
                "  [1/1] wasm cache hit ({}, key={}) — skipping compilation",
                opts.profile.as_str(),
                &cache_key[..12]
            ));
            let validator = if is_wasi {
                validate_wasm_component(file, &cached_wasm_path)?
            } else {
                validate_wasm_binary(file, &cached_wasm_path)?
            };
            copy_atomic(&cached_wasm_path, &opts.output_wasm).map_err(|e| io_err(file, span, e))?;
            if let (Some(ref jp), Some(ref hp), Some(ref jt), Some(ref ht)) =
                (&js_path, &html_path, &host_js_text, &host_html_text)
            {
                write_atomic(jp, jt.as_bytes()).map_err(|e| io_err(file, span, e))?;
                write_atomic(hp, ht.as_bytes()).map_err(|e| io_err(file, span, e))?;
            }
            let llvm_ir = fs::read_to_string(&ll_path).unwrap_or_default();
            return Ok(WasmBuildArtifacts {
                llvm_ir_path: ll_path,
                bitcode_path: bc_path,
                opt_bitcode_path: opt_bc_path,
                object_path: obj_path,
                wasm_path: opts.output_wasm.clone(),
                js_path,
                html_path,
                manifest_path,
                llvm_ir,
                opt_level,
                cache_hit: true,
                cache_reason: "cache hit".to_string(),
                cache_key,
                validator,
                target_triple: opts.target.triple().to_string(),
            });
        }
    }

    let miss_reason = if opts.no_cache {
        "cache bypassed (--no-cache)".to_string()
    } else {
        "cache miss".to_string()
    };

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let stage_dir = cache_dir.join(format!(".stage.{}.{}", process::id(), nonce));
    fs::create_dir_all(&stage_dir).map_err(|e| {
        vec![Diagnostic::error(
            "WASM003",
            file,
            span,
            format!("Failed to create staging dir: {}.", e),
            "Check write permissions in .veyxon-build.",
        )]
    })?;
    let _stage_guard = StageDirGuard {
        path: stage_dir.clone(),
    };

    on_progress(&format!(
        "  [1/6] generating wasm32 LLVM IR ({})",
        opts.target.triple()
    ));

    let stage_ll = stage_dir.join("module.ll");
    let stage_bc = stage_dir.join("module.bc");
    let stage_opt_bc = stage_dir.join("module.opt.bc");
    let stage_obj = stage_dir.join("module.o");
    let stage_wasm = stage_dir.join("module.wasm");
    let failed_ll_path = cache_dir.join(format!("{}.failed.ll", stem));

    write_atomic(&stage_ll, llvm_mod.llvm_ir.as_bytes()).map_err(|e| io_err(file, span, e))?;

    let run_stage = |exe: &Path, args: &[&OsStr], name: &str| -> Result<(), Vec<Diagnostic>> {
        if let Err(diags) = run_tool(exe, args, file, name, Some(&failed_ll_path)) {
            let _ = copy_atomic(&stage_ll, &failed_ll_path);
            return Err(diags);
        }
        Ok(())
    };

    on_progress("  [2/6] assembling LLVM bitcode (llvm-as)");
    run_stage(
        &tools.llvm_as,
        &[stage_ll.as_os_str(), OsStr::new("-o"), stage_bc.as_os_str()],
        "llvm-as",
    )?;

    on_progress(&format!("  [3/6] optimizing bitcode (opt {})", opt_flag));
    run_stage(
        &tools.opt,
        &[
            OsStr::new(opt_flag),
            stage_bc.as_os_str(),
            OsStr::new("-o"),
            stage_opt_bc.as_os_str(),
        ],
        "opt",
    )?;

    on_progress("  [4/6] emitting WebAssembly object (llc)");
    let mtriple_arg = format!("-mtriple={}", opts.target.triple());
    run_stage(
        &tools.llc,
        &[
            OsStr::new(&mtriple_arg),
            OsStr::new(opt_flag),
            OsStr::new("-filetype=obj"),
            stage_opt_bc.as_os_str(),
            OsStr::new("-o"),
            stage_obj.as_os_str(),
        ],
        "llc",
    )?;

    let validator = if let (Some(ref wt), Some(ref rlib)) = (&wasi_tools, &wasi_rlib) {
        on_progress("  [5/6] linking WASI 0.2 component (rustc + wasm-component-ld)");
        let stage_entry_rs = stage_dir.join("entry_shim.rs");
        let entry_src = concat!(
            "extern \"C\" { fn vy_main(); }\n",
            "fn main() {\n",
            "    veyxon_rt_wasi::veyxon_wasi_init();\n",
            "    unsafe { vy_main(); }\n",
            "}\n"
        );
        write_atomic(&stage_entry_rs, entry_src.as_bytes()).map_err(|e| io_err(file, span, e))?;

        let extern_arg = format!("veyxon_rt_wasi={}", rlib.display());
        let link_arg = format!("link-arg={}", stage_obj.display());
        let rt_dir = rlib.parent().map(Path::to_path_buf);
        let rt_dep_arg = rt_dir
            .as_ref()
            .filter(|d| d.join("libveyxon_tensor.rlib").is_file())
            .map(|d| format!("dependency={}", d.display()));
        let tensor_extern_arg = rt_dir
            .as_ref()
            .map(|d| d.join("libveyxon_tensor.rlib"))
            .filter(|p| p.is_file())
            .map(|p| format!("veyxon_tensor={}", p.display()));
        let mut rustc_args: Vec<&OsStr> = vec![
            OsStr::new("--edition"),
            OsStr::new("2021"),
            OsStr::new("--target"),
            OsStr::new("wasm32-wasip2"),
        ];
        if opts.profile == BuildProfile::Debug {
            rustc_args.push(OsStr::new("-C"));
            rustc_args.push(OsStr::new("opt-level=0"));
            rustc_args.push(OsStr::new("-C"));
            rustc_args.push(OsStr::new("debuginfo=2"));
        } else {
            rustc_args.push(OsStr::new("-O"));
        }
        rustc_args.push(stage_entry_rs.as_os_str());
        rustc_args.push(OsStr::new("--extern"));
        rustc_args.push(OsStr::new(&extern_arg));
        if let Some(ref a) = tensor_extern_arg {
            rustc_args.push(OsStr::new("--extern"));
            rustc_args.push(OsStr::new(a));
        }
        if let Some(ref a) = rt_dep_arg {
            rustc_args.push(OsStr::new("-L"));
            rustc_args.push(OsStr::new(a));
        }
        rustc_args.push(OsStr::new("-C"));
        rustc_args.push(OsStr::new(&link_arg));
        rustc_args.push(OsStr::new("-o"));
        rustc_args.push(stage_wasm.as_os_str());
        run_stage(&wt.rustc, &rustc_args, "rustc (wasm32-wasip2)")?;

        on_progress("  [6/6] validating WASI 0.2 component");
        validate_wasm_component(file, &stage_wasm)?
    } else {
        on_progress("  [5/6] linking .wasm module (wasm-ld)");
        let mut ld_args: Vec<&OsStr> = vec![
            OsStr::new("--no-entry"),
            OsStr::new("--export=vy_main"),
            OsStr::new("--export-if-defined=vy_alloc_str"),
            OsStr::new("--export-if-defined=vy_live_allocs"),
            OsStr::new("--export-if-defined=vy_alloc_count"),
            OsStr::new("--export-memory"),
            OsStr::new("--gc-sections"),
        ];
        if opts.profile == BuildProfile::Release {
            ld_args.push(OsStr::new("--strip-all"));
        }
        ld_args.push(stage_obj.as_os_str());
        ld_args.push(OsStr::new("-o"));
        ld_args.push(stage_wasm.as_os_str());
        run_stage(&tools.wasm_ld, &ld_args, "wasm-ld")?;

        on_progress("  [6/6] validating WebAssembly module & generating JS/HTML host");
        validate_wasm_binary(file, &stage_wasm)?
    };

    let ll_sha = sha256_file(&stage_ll).unwrap_or_default();
    let bc_sha = sha256_file(&stage_bc).unwrap_or_default();
    let opt_sha = sha256_file(&stage_opt_bc).unwrap_or_default();
    let obj_sha = sha256_file(&stage_obj).unwrap_or_default();
    let wasm_sha = sha256_file(&stage_wasm).unwrap_or_default();

    copy_atomic(&stage_ll, &ll_path).map_err(|e| io_err(file, span, e))?;
    copy_atomic(&stage_bc, &bc_path).map_err(|e| io_err(file, span, e))?;
    copy_atomic(&stage_opt_bc, &opt_bc_path).map_err(|e| io_err(file, span, e))?;
    copy_atomic(&stage_obj, &obj_path).map_err(|e| io_err(file, span, e))?;
    copy_atomic(&stage_wasm, &cached_wasm_path).map_err(|e| io_err(file, span, e))?;
    copy_atomic(&stage_wasm, &opts.output_wasm).map_err(|e| io_err(file, span, e))?;
    if let (Some(ref jp), Some(ref hp), Some(ref jt), Some(ref ht)) =
        (&js_path, &html_path, &host_js_text, &host_html_text)
    {
        write_atomic(jp, jt.as_bytes()).map_err(|e| io_err(file, span, e))?;
        write_atomic(hp, ht.as_bytes()).map_err(|e| io_err(file, span, e))?;
    }

    let manifest =
        CacheManifest::from_artifacts(&fp, &ll_sha, &bc_sha, &opt_sha, &obj_sha, &wasm_sha);
    write_atomic(&manifest_path, manifest.serialize().as_bytes())
        .map_err(|e| io_err(file, span, e))?;

    Ok(WasmBuildArtifacts {
        llvm_ir_path: ll_path,
        bitcode_path: bc_path,
        opt_bitcode_path: opt_bc_path,
        object_path: obj_path,
        wasm_path: opts.output_wasm.clone(),
        js_path,
        html_path,
        manifest_path,
        llvm_ir: llvm_mod.llvm_ir,
        opt_level: opt_flag,
        cache_hit: false,
        cache_reason: miss_reason,
        cache_key: fp.cache_key,
        validator,
        target_triple: opts.target.triple().to_string(),
    })
}

fn resolve_or_build_wasi_rlib(
    file: &str,
    profile: BuildProfile,
    build_root: &Path,
    rustc: &Path,
    rustc_version: &str,
) -> Result<PathBuf, Vec<Diagnostic>> {
    let span = Span::new(1, 1, 1);
    if let Some(env_path) =
        std::env::var_os("VEYXON_WASI_RT_LIB").or_else(|| std::env::var_os("VYRON_WASI_RT_LIB"))
    {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Ok(p);
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("libveyxon_rt_wasi.rlib");
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }

    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let src_candidates = [
        crate_root.join("veyxon-rt-wasi").join("src").join("lib.rs"),
        PathBuf::from("crates/veyxon-rt-wasi/src/lib.rs"),
    ];
    let lib_rs_opt = src_candidates.into_iter().find(|p| p.is_file());
    let tensor_mod_candidates = [
        crate_root
            .join("veyxon-rt-wasi")
            .join("src")
            .join("tensor.rs"),
        PathBuf::from("crates/veyxon-rt-wasi/src/tensor.rs"),
    ];
    let tensor_mod_opt = tensor_mod_candidates.into_iter().find(|p| p.is_file());
    let tensor_src_candidates = [
        crate_root.join("veyxon-tensor").join("src").join("lib.rs"),
        PathBuf::from("crates/veyxon-tensor/src/lib.rs"),
    ];
    let tensor_src_opt = tensor_src_candidates.into_iter().find(|p| p.is_file());

    #[cfg(windows)]
    {
        let fallback = Path::new("");
        if fallback.is_file() {
            let mut fallback_is_current = true;
            if let (Ok(fm), Some(src)) = (fs::metadata(fallback), lib_rs_opt.as_ref()) {
                if let (Ok(ft), Ok(sm)) =
                    (fm.modified(), fs::metadata(src).and_then(|m| m.modified()))
                {
                    fallback_is_current = ft >= sm;
                }
            }
            for extra in [tensor_mod_opt.as_ref(), tensor_src_opt.as_ref()]
                .into_iter()
                .flatten()
            {
                if let (Ok(fm), Ok(em)) = (fs::metadata(fallback), fs::metadata(extra)) {
                    if let (Ok(ft), Ok(et)) = (fm.modified(), em.modified()) {
                        if et > ft {
                            fallback_is_current = false;
                        }
                    }
                }
            }
            if fallback_is_current {
                return Ok(fallback.to_path_buf());
            }
        }
    }

    let Some(lib_rs) = lib_rs_opt else {
        return Err(vec![Diagnostic::error(
            "WASM004",
            file,
            span,
            "Could not locate WASI runtime library 'libveyxon_rt_wasi.rlib' or 'crates/veyxon-rt-wasi/src/lib.rs'.",
            "Set VEYXON_WASI_RT_LIB or build veyxon-rt-wasi for wasm32-wasip2.",
        )]);
    };
    let Some(tensor_src) = tensor_src_opt else {
        return Err(vec![Diagnostic::error(
            "WASM004",
            file,
            span,
            "Could not locate tensor runtime source 'crates/veyxon-tensor/src/lib.rs'.",
            "Set VEYXON_WASI_RT_LIB or build veyxon-rt-wasi with veyxon-tensor for wasm32-wasip2.",
        )]);
    };

    let rt_dir = build_root
        .join(WasmTarget::Wasm32Wasip2.cache_dir_name())
        .join(".rt")
        .join(profile.as_str());
    fs::create_dir_all(&rt_dir).map_err(|e| io_err(file, span, e))?;
    let _rt_lock = BuildLock::acquire(&rt_dir).map_err(|e| io_err(file, span, e))?;
    let rlib_path = rt_dir.join("libveyxon_rt_wasi.rlib");
    let tensor_rlib_path = rt_dir.join("libveyxon_tensor.rlib");
    let ver_stamp_path = rt_dir.join("rustc.version");

    let compiler_changed = fs::read_to_string(&ver_stamp_path)
        .map(|s| s.trim() != rustc_version.trim())
        .unwrap_or(true);

    let source_is_newer = |rlib: &Path, sources: &[&Path]| -> bool {
        let Ok(rm) = fs::metadata(rlib) else {
            return true;
        };
        let Ok(rt_mtime) = rm.modified() else {
            return true;
        };
        for src in sources {
            let Ok(sm) = fs::metadata(src) else {
                continue;
            };
            if let Ok(src_mtime) = sm.modified() {
                if src_mtime > rt_mtime {
                    return true;
                }
            }
        }
        false
    };

    let needs_tensor_rebuild =
        compiler_changed || source_is_newer(&tensor_rlib_path, &[&tensor_src]);
    if needs_tensor_rebuild {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp_rlib = rt_dir.join(format!(
            "libveyxon_tensor.rlib.tmp.{}.{}",
            process::id(),
            nonce
        ));
        let mut args: Vec<&OsStr> = vec![
            OsStr::new("--crate-name"),
            OsStr::new("veyxon_tensor"),
            OsStr::new("--crate-type"),
            OsStr::new("rlib"),
            OsStr::new("--edition"),
            OsStr::new("2021"),
            OsStr::new("--target"),
            OsStr::new("wasm32-wasip2"),
        ];
        if profile == BuildProfile::Debug {
            args.push(OsStr::new("-C"));
            args.push(OsStr::new("opt-level=0"));
            args.push(OsStr::new("-C"));
            args.push(OsStr::new("debuginfo=2"));
        } else {
            args.push(OsStr::new("-O"));
        }
        args.push(tensor_src.as_os_str());
        args.push(OsStr::new("-o"));
        args.push(tmp_rlib.as_os_str());
        if let Err(diags) = run_tool(rustc, &args, file, "rustc (veyxon-tensor)", None) {
            let _ = fs::remove_file(&tmp_rlib);
            return Err(diags);
        }
        fs::rename(&tmp_rlib, &tensor_rlib_path).map_err(|e| {
            let _ = fs::remove_file(&tmp_rlib);
            io_err(file, span, e)
        })?;
    }

    let mut rt_sources: Vec<&Path> = vec![&lib_rs, &tensor_src];
    if let Some(ref tm) = tensor_mod_opt {
        rt_sources.push(tm);
    }
    let needs_rebuild = compiler_changed || source_is_newer(&rlib_path, &rt_sources);

    if needs_rebuild {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp_rlib = rt_dir.join(format!(
            "libveyxon_rt_wasi.rlib.tmp.{}.{}",
            process::id(),
            nonce
        ));
        let extern_tensor = format!("veyxon_tensor={}", tensor_rlib_path.display());
        let dep_dir = format!("dependency={}", rt_dir.display());
        let mut args: Vec<&OsStr> = vec![
            OsStr::new("--crate-name"),
            OsStr::new("veyxon_rt_wasi"),
            OsStr::new("--crate-type"),
            OsStr::new("rlib"),
            OsStr::new("--edition"),
            OsStr::new("2021"),
            OsStr::new("--target"),
            OsStr::new("wasm32-wasip2"),
            OsStr::new("--extern"),
            OsStr::new(&extern_tensor),
            OsStr::new("-L"),
            OsStr::new(&dep_dir),
        ];
        if profile == BuildProfile::Debug {
            args.push(OsStr::new("-C"));
            args.push(OsStr::new("opt-level=0"));
            args.push(OsStr::new("-C"));
            args.push(OsStr::new("debuginfo=2"));
        } else {
            args.push(OsStr::new("-O"));
        }
        args.push(lib_rs.as_os_str());
        args.push(OsStr::new("-o"));
        args.push(tmp_rlib.as_os_str());
        if let Err(diags) = run_tool(rustc, &args, file, "rustc (veyxon-rt-wasi)", None) {
            let _ = fs::remove_file(&tmp_rlib);
            return Err(diags);
        }
        fs::rename(&tmp_rlib, &rlib_path).map_err(|e| {
            let _ = fs::remove_file(&tmp_rlib);
            io_err(file, span, e)
        })?;
    }
    if compiler_changed || needs_rebuild || needs_tensor_rebuild {
        write_atomic(&ver_stamp_path, rustc_version.as_bytes())
            .map_err(|e| io_err(file, span, e))?;
    }

    Ok(rlib_path)
}

fn io_err(file: &str, span: Span, e: std::io::Error) -> Vec<Diagnostic> {
    vec![Diagnostic::error(
        "WASM003",
        file,
        span,
        format!("WebAssembly filesystem error: {}.", e),
        "Check build permissions for .veyxon-build and output directory.",
    )]
}

fn run_tool(
    exe: &Path,
    args: &[&OsStr],
    file: &str,
    name: &str,
    failed_ll_path: Option<&Path>,
) -> Result<(), Vec<Diagnostic>> {
    let span = Span::new(1, 1, 1);
    let out = Command::new(exe).args(args).output().map_err(|e| {
        vec![Diagnostic::error(
            "WASM004",
            file,
            span,
            format!("Failed to launch WebAssembly tool '{}': {}.", name, e),
            "Verify LLVM/LLD installation on F:PATH or PATH.",
        )]
    })?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let hint = match failed_ll_path {
            Some(p) => format!("Inspect the generated LLVM IR at '{}'.", p.display()),
            None => "Inspect the generated LLVM IR in .veyxon-build for details.".to_string(),
        };
        return Err(vec![Diagnostic::error(
            "WASM004",
            file,
            span,
            format!(
                "{} failed (exit code: {}): {}",
                name,
                out.status.code().unwrap_or(-1),
                stderr
            ),
            hint,
        )]);
    }
    Ok(())
}
