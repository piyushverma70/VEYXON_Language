use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use veyxon_diag::{Diagnostic, Span};

use crate::target::{
    android_ndk_host_tag, default_android_api_level, find_android_ndk_root, BuildProfile,
    BuildTarget, TargetCheckStatus,
};

#[derive(Debug, Clone)]
pub struct ToolchainPaths {
    pub llvm_as: PathBuf,
    pub opt: PathBuf,
    pub llc: PathBuf,
    pub linker_gcc: PathBuf,
    pub rt_lib: PathBuf,
    pub llvm_version: String,
    pub linker_version: String,
    pub android_ndk_bin: Option<PathBuf>,
}

impl ToolchainPaths {
    pub fn discover(entry_file: &str, profile: BuildProfile) -> Result<Self, Vec<Diagnostic>> {
        Self::discover_for_target(entry_file, profile, BuildTarget::host_default())
    }

    pub fn discover_for_target(
        entry_file: &str,
        profile: BuildProfile,
        target: BuildTarget,
    ) -> Result<Self, Vec<Diagnostic>> {
        let span = Span::new(1, 1, 1);

        match target.check_host_support() {
            TargetCheckStatus::Verified => {}
            TargetCheckStatus::MissingPrerequisites(missing) => {
                return Err(vec![Diagnostic::error(
                    "LLVM005",
                    entry_file,
                    span,
                    format!(
                        "Target '{}' ({}) is not ready on this host:\n  - {}",
                        target.id(),
                        target.triple(),
                        missing.join("\n  - ")
                    ),
                    format!(
                        "Use '--target {}' on this host, or supply {}.",
                        BuildTarget::host_default().id(),
                        target.required_sysroot_desc()
                    ),
                )]);
            }
            TargetCheckStatus::Unsupported(msg) => {
                return Err(vec![Diagnostic::error(
                    "LLVM005",
                    entry_file,
                    span,
                    msg,
                    format!(
                        "Use '--target {}' for verified native builds on this host.",
                        BuildTarget::host_default().id()
                    ),
                )]);
            }
        }

        let llvm_bin_env = env::var_os("VEYXON_LLVM_BIN");
        let llvm_as = find_tool(
            &[
                "llvm-as.exe",
                "llvm-as",
                "llvm-as-20",
                "llvm-as-19",
                "llvm-as-18",
            ],
            llvm_bin_env.as_deref(),
            &[Path::new("/usr/bin"), Path::new("/usr/bin")],
        )
        .ok_or_else(|| {
            vec![missing_tool_diag(
                entry_file,
                span,
                "llvm-as",
                "Run 'veyxon setup' — it will guide you step by step. Nothing is downloaded without your consent.",
            )]
        })?;

        let opt = find_tool(
            &["opt.exe", "opt", "opt-20", "opt-19", "opt-18"],
            llvm_bin_env.as_deref(),
            &[Path::new("/usr/bin"), Path::new("/usr/bin")],
        )
        .ok_or_else(|| {
            vec![missing_tool_diag(
                entry_file,
                span,
                "opt",
                "Run 'veyxon setup' — it will guide you step by step. Nothing is downloaded without your consent.",
            )]
        })?;

        let llc = find_tool(
            &["llc.exe", "llc", "llc-20", "llc-19", "llc-18"],
            llvm_bin_env.as_deref(),
            &[Path::new("/usr/bin"), Path::new("/usr/bin")],
        )
        .ok_or_else(|| {
            vec![missing_tool_diag(
                entry_file,
                span,
                "llc",
                "Run 'veyxon setup' — it will guide you step by step. Nothing is downloaded without your consent.",
            )]
        })?;

        let mut android_ndk_bin: Option<PathBuf> = None;
        let linker_gcc = if target == BuildTarget::AndroidArm64 {
            let ndk_root = find_android_ndk_root().ok_or_else(|| {
                vec![missing_tool_diag(
                    entry_file,
                    span,
                    target.linker_name(),
                    "Run 'veyxon setup android' — it will guide you step by step.",
                )]
            })?;
            let ndk_bin = ndk_root
                .join("toolchains")
                .join("llvm")
                .join("prebuilt")
                .join(android_ndk_host_tag())
                .join("bin");
            let clang_name = if cfg!(target_os = "windows") {
                "clang.exe"
            } else {
                "clang"
            };
            let clang = ndk_bin.join(clang_name);
            if !clang.is_file() {
                return Err(vec![missing_tool_diag(
                    entry_file,
                    span,
                    target.linker_name(),
                    "Android NDK clang was not found inside the prebuilt toolchain bin directory.",
                )]);
            }
            android_ndk_bin = Some(ndk_bin);
            clang
        } else {
            let (linker_names, linker_fallbacks): (&[&str], &[&Path]) = match target {
                BuildTarget::WindowsX64 => (
                    &["gcc.exe", "x86_64-w64-mingw32-gcc", "gcc"],
                    &[Path::new("/usr/bin"), Path::new("/usr/bin")],
                ),
                BuildTarget::LinuxX64 => (
                    &["gcc", "cc", "clang", "x86_64-linux-gnu-gcc"],
                    &[Path::new("/usr/bin"), Path::new("/bin")],
                ),
                _ => (&["gcc", "clang"], &[Path::new("/usr/bin")]),
            };

            find_tool(
                linker_names,
                env::var_os("VEYXON_MINGW_BIN").as_deref(),
                linker_fallbacks,
            )
            .ok_or_else(|| {
                vec![missing_tool_diag(
                    entry_file,
                    span,
                    target.linker_name(),
                    "Run 'veyxon setup' — it will guide you step by step. Nothing is downloaded without your consent.",
                )]
            })?
        };

        let rt_lib = find_or_build_rt_lib(
            entry_file,
            span,
            profile,
            target,
            android_ndk_bin.as_deref(),
        )?;
        let llvm_version = probe_tool_version(&llvm_as, "--version");
        let linker_version = probe_tool_version(&linker_gcc, "--version");

        Ok(Self {
            llvm_as,
            opt,
            llc,
            linker_gcc,
            rt_lib,
            llvm_version,
            linker_version,
            android_ndk_bin,
        })
    }
}

pub fn probe_tool_version(exe: &Path, flag: &str) -> String {
    Command::new(exe)
        .arg(flag)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .take(2)
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(" | ")
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| exe.display().to_string())
}

fn missing_tool_diag(file: &str, span: Span, tool: &str, hint: &str) -> Diagnostic {
    Diagnostic::error(
        "LLVM002",
        file,
        span,
        format!(
            "Required native toolchain component '{}' was not found.",
            tool
        ),
        hint,
    )
}

/// Directories inside the VEYXON install folder where bundled tools live.
///
/// The installer can ship tools under `<install>/tools/` so a new user does
/// not need to install LLVM/MinGW separately or edit PATH. The `veyxon`
/// binary usually sits in `<install>/bin/`, so both `<exe_dir>/tools` and
/// `<exe_dir>/../tools` are checked, including common sub-layouts.
pub fn bundled_tool_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            for base in [exe_dir.join("tools"), exe_dir.join("..").join("tools")] {
                for sub in ["", "bin", "llvm/bin", "mingw/bin", "llvm", "mingw"] {
                    let dir = if sub.is_empty() {
                        base.clone()
                    } else {
                        base.join(sub)
                    };
                    if !dirs.contains(&dir) {
                        dirs.push(dir);
                    }
                }
            }
        }
    }
    dirs
}

pub fn find_tool(
    names: &[&str],
    env_dir: Option<&std::ffi::OsStr>,
    fallbacks: &[&Path],
) -> Option<PathBuf> {
    // Bundled tools first: if the installer shipped them, use them and the
    // user never has to install anything or touch PATH.
    for dir in bundled_tool_dirs() {
        for n in names {
            let p = dir.join(n);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    if let Some(dir) = env_dir {
        for n in names {
            let p = Path::new(dir).join(n);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            for n in names {
                let p = dir.join(n);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    for dir in fallbacks {
        for n in names {
            let p = dir.join(n);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn find_or_build_rt_lib(
    entry_file: &str,
    span: Span,
    profile: BuildProfile,
    target: BuildTarget,
    android_ndk_bin: Option<&Path>,
) -> Result<PathBuf, Vec<Diagnostic>> {
    let target_env_vars = match target {
        BuildTarget::LinuxX64 => Some("VEYXON_LINUX_RT_LIB"),
        BuildTarget::WindowsX64 => Some("VEYXON_WINDOWS_RT_LIB"),
        BuildTarget::AndroidArm64 => Some("VEYXON_ANDROID_RT_LIB"),
        _ => None,
    };
    if let Some(var) = target_env_vars {
        if let Some(p) = env::var_os(var) {
            let pb = PathBuf::from(p);
            if pb.is_file() {
                return Ok(pb);
            }
        }
    }
    if let Some(p) = env::var_os("VEYXON_RT_LIB") {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Ok(pb);
        }
    }

    let profile_dir = match profile {
        BuildProfile::Release => "release",
        BuildProfile::Debug => "debug",
    };

    if target == BuildTarget::AndroidArm64 {
        let android_triple = target.triple();
        if let Ok(exe) = env::current_exe() {
            if let Some(dir) = exe.parent() {
                let next_to_exe = dir.join("libveyxon_rt_native_android_arm64.a");
                if next_to_exe.is_file() {
                    return Ok(next_to_exe);
                }
                for ancestor in dir.ancestors().take(4) {
                    for sub in [profile_dir, "release", "debug"] {
                        let cand = ancestor
                            .join("target")
                            .join(android_triple)
                            .join(sub)
                            .join("libveyxon_rt_native.a");
                        if cand.is_file() {
                            return Ok(cand);
                        }
                    }
                }
            }
        }

        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        if let Some(workspace_root) = manifest_dir.parent().and_then(|p| p.parent()) {
            let target_dir_base = env::var_os("CARGO_TARGET_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| workspace_root.join("target"));
            for sub in [profile_dir, "release", "debug"] {
                let cand = target_dir_base
                    .join(android_triple)
                    .join(sub)
                    .join("libveyxon_rt_native.a");
                if cand.is_file() {
                    return Ok(cand);
                }
            }

            let cargo = find_tool(&["cargo.exe", "cargo"], None, &[Path::new("/usr/bin")])
                .unwrap_or_else(|| PathBuf::from("cargo"));

            let mut cmd = Command::new(&cargo);
            cmd.current_dir(workspace_root).args([
                "build",
                "-p",
                "veyxon-rt-native",
                "--target",
                android_triple,
                "--message-format=json",
            ]);
            if profile == BuildProfile::Release {
                cmd.arg("--release");
            }
            if let Some(ndk_bin) = android_ndk_bin {
                let api = default_android_api_level();
                let linker_name = if cfg!(target_os = "windows") {
                    format!("aarch64-linux-android{}-clang.cmd", api)
                } else {
                    format!("aarch64-linux-android{}-clang", api)
                };
                let ar_name = if cfg!(target_os = "windows") {
                    "llvm-ar.exe"
                } else {
                    "llvm-ar"
                };
                cmd.env(
                    "CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER",
                    ndk_bin.join(&linker_name),
                );
                cmd.env(
                    "CARGO_TARGET_AARCH64_LINUX_ANDROID_AR",
                    ndk_bin.join(&ar_name),
                );
                cmd.env("CC_aarch64_linux_android", ndk_bin.join(&linker_name));
                cmd.env("AR_aarch64_linux_android", ndk_bin.join(&ar_name));
            }
            let output = cmd.output().map_err(|e| {
                vec![Diagnostic::error(
                    "LLVM002",
                    entry_file,
                    span,
                    format!(
                        "Failed to build Android 'veyxon-rt-native' static library: {}.",
                        e
                    ),
                    "Run 'cargo build --release -p veyxon-rt-native --target aarch64-linux-android'.",
                )]
            })?;
            if output.status.success() {
                if let Some(artifact) =
                    extract_staticlib_path_from_cargo_json(&output.stdout, "libveyxon_rt_native.a")
                {
                    if artifact.is_file() {
                        return Ok(artifact);
                    }
                }
                let cand = target_dir_base
                    .join(android_triple)
                    .join(profile_dir)
                    .join("libveyxon_rt_native.a");
                if cand.is_file() {
                    return Ok(cand);
                }
            }
        }

        return Err(vec![Diagnostic::error(
            "LLVM002",
            entry_file,
            span,
            "Android native runtime archive 'libveyxon_rt_native.a' (aarch64-linux-android) was not found.",
            "Build it with 'cargo build --release -p veyxon-rt-native --target aarch64-linux-android' or set VEYXON_ANDROID_RT_LIB.",
        )]);
    }

    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            for name in ["libveyxon_rt_native.a", "veyxon_rt_native.lib"] {
                let next_to_exe = dir.join(name);
                if next_to_exe.is_file() {
                    return Ok(next_to_exe);
                }
            }
            for ancestor in dir.ancestors().take(4) {
                for sub in [profile_dir, "release", "debug"] {
                    for name in ["libveyxon_rt_native.a", "veyxon_rt_native.lib"] {
                        let cand = ancestor.join("target").join(sub).join(name);
                        if cand.is_file() {
                            return Ok(cand);
                        }
                        let direct = ancestor.join(sub).join(name);
                        if direct.is_file() {
                            return Ok(direct);
                        }
                    }
                }
            }
        }
    }

    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    if let Some(workspace_root) = manifest_dir.parent().and_then(|p| p.parent()) {
        for sub in [profile_dir, "release", "debug"] {
            for name in ["libveyxon_rt_native.a", "veyxon_rt_native.lib"] {
                let cand = workspace_root.join("target").join(sub).join(name);
                if cand.is_file() {
                    return Ok(cand);
                }
            }
        }

        // Fallback: compile `veyxon-rt-native` staticlib in the workspace.
        let cargo = find_tool(&["cargo.exe", "cargo"], None, &[Path::new("/usr/bin")])
            .unwrap_or_else(|| PathBuf::from("cargo"));

        let mut cmd = Command::new(&cargo);
        cmd.current_dir(workspace_root)
            .args(["build", "-p", "veyxon-rt-native"]);
        if profile == BuildProfile::Release {
            cmd.arg("--release");
        }
        let status = cmd.status().map_err(|e| {
            vec![Diagnostic::error(
                "LLVM002",
                entry_file,
                span,
                format!("Failed to build 'veyxon-rt-native' static library: {}.", e),
                "Run 'cargo build -p veyxon-rt-native' or place libveyxon_rt_native.a next to veyxon.exe.",
            )]
        })?;
        if status.success() {
            for name in ["libveyxon_rt_native.a", "veyxon_rt_native.lib"] {
                let cand = workspace_root.join("target").join(profile_dir).join(name);
                if cand.is_file() {
                    return Ok(cand);
                }
            }
        }
    }

    Err(vec![Diagnostic::error(
        "LLVM002",
        entry_file,
        span,
        "Native runtime static library 'libveyxon_rt_native.a' was not found.",
        "Build it with 'cargo build --release -p veyxon-rt-native' or set VEYXON_RT_LIB.",
    )])
}

fn extract_staticlib_path_from_cargo_json(stdout: &[u8], archive_name: &str) -> Option<PathBuf> {
    let text = std::str::from_utf8(stdout).ok()?;
    for line in text.lines() {
        if !line.contains("\"compiler-artifact\"") || !line.contains(archive_name) {
            continue;
        }
        let marker = "\"filenames\":[";
        let start = line.find(marker)? + marker.len();
        let rest = &line[start..];
        let end = rest.find(']')?;
        for raw in rest[..end].split(',') {
            let trimmed = raw.trim().trim_matches('"').replace("\\\\", "\\");
            if trimmed.ends_with(archive_name) {
                return Some(PathBuf::from(trimmed));
            }
        }
    }
    None
}
