use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildProfile {
    Debug,
    Release,
}

impl BuildProfile {
    pub fn as_str(self) -> &'static str {
        match self {
            BuildProfile::Debug => "debug",
            BuildProfile::Release => "release",
        }
    }

    pub fn opt_flag(self) -> &'static str {
        match self {
            BuildProfile::Debug => "-O0",
            BuildProfile::Release => "-O2",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugFormat {
    Dwarf4,
    #[allow(dead_code)]
    CodeView,
}

impl DebugFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            DebugFormat::Dwarf4 => "dwarf-4",
            DebugFormat::CodeView => "codeview",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectFormat {
    Coff,
    Elf,
}

impl ObjectFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            ObjectFormat::Coff => "COFF",
            ObjectFormat::Elf => "ELF",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildTarget {
    WindowsX64,
    LinuxX64,
    WindowsArm64,
    LinuxArm64,
    AndroidArm64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetCheckStatus {
    Verified,
    MissingPrerequisites(Vec<String>),
    Unsupported(String),
}

impl BuildTarget {
    pub const ALL: &'static [BuildTarget] = &[
        BuildTarget::WindowsX64,
        BuildTarget::LinuxX64,
        BuildTarget::WindowsArm64,
        BuildTarget::LinuxArm64,
        BuildTarget::AndroidArm64,
    ];

    pub fn host_default() -> Self {
        if cfg!(target_os = "linux") {
            if cfg!(target_arch = "aarch64") {
                BuildTarget::LinuxArm64
            } else {
                BuildTarget::LinuxX64
            }
        } else if cfg!(target_arch = "aarch64") {
            BuildTarget::WindowsArm64
        } else {
            BuildTarget::WindowsX64
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "windows-x64" | "x86_64-pc-windows-gnu" => Some(BuildTarget::WindowsX64),
            "linux-x64" | "x86_64-unknown-linux-gnu" => Some(BuildTarget::LinuxX64),
            "windows-arm64" | "aarch64-pc-windows-gnullvm" => Some(BuildTarget::WindowsArm64),
            "linux-arm64" | "aarch64-unknown-linux-gnu" => Some(BuildTarget::LinuxArm64),
            "android-arm64" | "aarch64-linux-android" => Some(BuildTarget::AndroidArm64),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            BuildTarget::WindowsX64 => "windows-x64",
            BuildTarget::LinuxX64 => "linux-x64",
            BuildTarget::WindowsArm64 => "windows-arm64",
            BuildTarget::LinuxArm64 => "linux-arm64",
            BuildTarget::AndroidArm64 => "android-arm64",
        }
    }

    pub fn triple(self) -> &'static str {
        match self {
            BuildTarget::WindowsX64 => "x86_64-pc-windows-gnu",
            BuildTarget::LinuxX64 => "x86_64-unknown-linux-gnu",
            BuildTarget::WindowsArm64 => "aarch64-pc-windows-gnullvm",
            BuildTarget::LinuxArm64 => "aarch64-unknown-linux-gnu",
            BuildTarget::AndroidArm64 => "aarch64-linux-android",
        }
    }

    pub fn arch(self) -> &'static str {
        match self {
            BuildTarget::WindowsX64 | BuildTarget::LinuxX64 => "x86_64",
            BuildTarget::WindowsArm64 | BuildTarget::LinuxArm64 | BuildTarget::AndroidArm64 => {
                "aarch64"
            }
        }
    }

    pub fn abi(self) -> &'static str {
        match self {
            BuildTarget::WindowsX64 | BuildTarget::LinuxX64 | BuildTarget::LinuxArm64 => "gnu",
            BuildTarget::WindowsArm64 => "gnullvm",
            BuildTarget::AndroidArm64 => "android",
        }
    }

    pub fn object_format(self) -> ObjectFormat {
        match self {
            BuildTarget::WindowsX64 | BuildTarget::WindowsArm64 => ObjectFormat::Coff,
            BuildTarget::LinuxX64 | BuildTarget::LinuxArm64 | BuildTarget::AndroidArm64 => {
                ObjectFormat::Elf
            }
        }
    }

    pub fn requires_pic(self) -> bool {
        self.object_format() == ObjectFormat::Elf
    }

    pub fn runtime_archive_name(self) -> &'static str {
        "libveyxon_rt_native.a"
    }

    pub fn required_sysroot_desc(self) -> &'static str {
        match self {
            BuildTarget::WindowsX64 => "MinGW-w64 UCRT sysroot (x86_64)",
            BuildTarget::LinuxX64 => "Linux glibc/musl sysroot (x86_64)",
            BuildTarget::WindowsArm64 => "Windows ARM64 LLVM-MinGW sysroot (aarch64)",
            BuildTarget::LinuxArm64 => "Linux ARM64 glibc/musl sysroot (aarch64)",
            BuildTarget::AndroidArm64 => "Android NDK Bionic sysroot (aarch64-linux-android)",
        }
    }

    pub fn linker_name(self) -> &'static str {
        match self {
            BuildTarget::WindowsX64 => "gcc (MinGW-w64 GNU)",
            BuildTarget::LinuxX64 | BuildTarget::LinuxArm64 => "gcc / cc (GNU ELF)",
            BuildTarget::WindowsArm64 => "aarch64-w64-mingw32-clang / lld",
            BuildTarget::AndroidArm64 => "aarch64-linux-android-clang (Android NDK)",
        }
    }

    pub fn sys_libs(self) -> &'static [&'static str] {
        match self {
            BuildTarget::WindowsX64 | BuildTarget::WindowsArm64 => &[
                "-lkernel32",
                "-lntdll",
                "-luserenv",
                "-lws2_32",
                "-lbcrypt",
                "-ldbghelp",
                "-lsynchronization",
            ],
            BuildTarget::LinuxX64 | BuildTarget::LinuxArm64 => &["-lm", "-lpthread", "-ldl"],
            BuildTarget::AndroidArm64 => &["-lm", "-ldl", "-lc"],
        }
    }

    pub fn exe_extension(self) -> &'static str {
        match self {
            BuildTarget::WindowsX64 | BuildTarget::WindowsArm64 => "exe",
            BuildTarget::LinuxX64 | BuildTarget::LinuxArm64 | BuildTarget::AndroidArm64 => "",
        }
    }

    pub fn object_extension(self) -> &'static str {
        match self.object_format() {
            ObjectFormat::Coff => "obj",
            ObjectFormat::Elf => "o",
        }
    }

    pub fn debug_format(self) -> DebugFormat {
        // GNU / ELF targets emit DWARF v4; CodeView is reserved for future MSVC targets.
        DebugFormat::Dwarf4
    }

    pub fn check_host_support(self) -> TargetCheckStatus {
        match self {
            BuildTarget::WindowsX64 => {
                if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
                    TargetCheckStatus::Verified
                } else {
                    let missing = detect_windows_x64_missing_prerequisites();
                    if missing.is_empty() {
                        TargetCheckStatus::Verified
                    } else {
                        TargetCheckStatus::MissingPrerequisites(missing)
                    }
                }
            }
            BuildTarget::LinuxX64 => {
                let missing = detect_linux_x64_missing_prerequisites();
                if missing.is_empty() {
                    TargetCheckStatus::Verified
                } else {
                    TargetCheckStatus::MissingPrerequisites(missing)
                }
            }
            BuildTarget::WindowsArm64 => TargetCheckStatus::Unsupported(
                "Target 'windows-arm64' (aarch64-pc-windows-gnullvm) is an experimental/planned target and is not yet enabled (no verified ARM64 Windows runtime/linker on host)."
                    .to_string(),
            ),
            BuildTarget::LinuxArm64 => {
                if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
                    let missing = detect_linux_arm64_missing_prerequisites();
                    if missing.is_empty() {
                        TargetCheckStatus::Verified
                    } else {
                        TargetCheckStatus::MissingPrerequisites(missing)
                    }
                } else {
                    TargetCheckStatus::Unsupported(
                        "Target 'linux-arm64' (aarch64-unknown-linux-gnu) is only enabled on a native ARM64 Linux host; cross-building it from this host is not yet supported."
                            .to_string(),
                    )
                }
            }
            BuildTarget::AndroidArm64 => {
                let missing = detect_android_arm64_missing_prerequisites(default_android_api_level());
                if missing.is_empty() {
                    TargetCheckStatus::Verified
                } else {
                    TargetCheckStatus::MissingPrerequisites(missing)
                }
            }
        }
    }
}

pub fn format_exe_filename(stem: &str, target: BuildTarget) -> PathBuf {
    let ext = target.exe_extension();
    if ext.is_empty() {
        PathBuf::from(stem)
    } else {
        PathBuf::from(format!("{}.{}", stem, ext))
    }
}

pub fn target_registry_summary() -> &'static str {
    "windows-x64 (verified on Windows), linux-x64 (verified on Linux x64), android-arm64 (aarch64-linux-android, Android NDK), windows-arm64 (experimental/planned), linux-arm64 (native ARM64 Linux host)"
}

pub const DEFAULT_ANDROID_API_LEVEL: u32 = 21;

pub fn default_android_api_level() -> u32 {
    env::var("VEYXON_ANDROID_API")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|&api| api >= 21)
        .unwrap_or(DEFAULT_ANDROID_API_LEVEL)
}

pub fn resolve_android_api_level(explicit: Option<u32>) -> Result<u32, String> {
    let api = explicit.unwrap_or_else(default_android_api_level);
    if api < 21 {
        return Err(format!(
            "Android ARM64 (arm64-v8a) requires minimum API level 21 (got {}).",
            api
        ));
    }
    Ok(api)
}

pub fn android_ndk_host_tag() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows-x86_64"
    } else {
        "linux-x86_64"
    }
}

pub fn find_android_ndk_root() -> Option<PathBuf> {
    for var in ["ANDROID_NDK_HOME", "ANDROID_NDK_ROOT", "NDK_HOME"] {
        if let Some(val) = env::var_os(var) {
            let p = PathBuf::from(val);
            if is_valid_ndk_root(&p) {
                return Some(p);
            }
        }
    }

    let r30_default = Path::new("");
    if is_valid_ndk_root(r30_default) {
        return Some(r30_default.to_path_buf());
    }

    for base in [
        Path::new(""),
        Path::new("/opt/android-ndk"),
        Path::new("/usr/local/android-ndk"),
    ] {
        if is_valid_ndk_root(base) {
            return Some(base.to_path_buf());
        }
        if let Ok(entries) = std::fs::read_dir(base) {
            let mut dirs: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|x| x.path()))
                .filter(|p| is_valid_ndk_root(p))
                .collect();
            dirs.sort();
            if let Some(found) = dirs.pop() {
                return Some(found);
            }
        }
    }

    None
}

fn is_valid_ndk_root(root: &Path) -> bool {
    let prebuilt = root
        .join("toolchains")
        .join("llvm")
        .join("prebuilt")
        .join(android_ndk_host_tag());
    let clang_name = if cfg!(target_os = "windows") {
        "clang.exe"
    } else {
        "clang"
    };
    prebuilt.join("bin").join(clang_name).is_file() && prebuilt.join("sysroot").is_dir()
}

pub fn detect_android_arm64_missing_prerequisites(api_level: u32) -> Vec<String> {
    let mut missing = Vec::new();

    let Some(ndk_root) = find_android_ndk_root() else {
        missing.push(
            "Android NDK r30+ was not found (checked ANDROID_NDK_HOME, ANDROID_NDK_ROOT)"
                .to_string(),
        );
        return missing;
    };

    let sysroot_libc = ndk_root
        .join("toolchains")
        .join("llvm")
        .join("prebuilt")
        .join(android_ndk_host_tag())
        .join("sysroot")
        .join("usr")
        .join("lib")
        .join("aarch64-linux-android")
        .join(api_level.to_string())
        .join("libc.so");
    if !sysroot_libc.is_file() {
        missing.push(format!(
            "Android NDK Bionic sysroot for API {} ('{}') was not found",
            api_level,
            sysroot_libc.display()
        ));
    }

    let has_android_rt = env::var_os("VEYXON_ANDROID_RT_LIB")
        .map(PathBuf::from)
        .is_some_and(|p| p.is_file());
    if !has_android_rt {
        let rustup = if Path::new("rustup").is_file() {
            r"PATH\rustup.exe"
        } else {
            "rustup"
        };
        let has_rust_target = Command::new(rustup)
            .args(["target", "list", "--installed"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .any(|l| l.trim() == "aarch64-linux-android")
            })
            .unwrap_or(false);
        if !has_rust_target {
            missing
                .push("Rust target 'aarch64-linux-android' is not installed in rustup".to_string());
        }
    }

    missing
}

/// Probe host tooling for `windows-x64` when running on a non-Windows host.
pub fn detect_windows_x64_missing_prerequisites() -> Vec<String> {
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        return Vec::new();
    }
    let mut missing = Vec::new();
    let has_mingw_gcc = tool_exists_in_path_or_dir("x86_64-w64-mingw32-gcc", "/usr/bin");
    if !has_mingw_gcc {
        missing.push(
            "MinGW-w64 cross-linker ('x86_64-w64-mingw32-gcc') is not installed on this host"
                .to_string(),
        );
    }
    let has_win_rt = env::var_os("VEYXON_WINDOWS_RT_LIB")
        .map(PathBuf::from)
        .is_some_and(|p| p.is_file());
    if !has_win_rt {
        missing.push(
            "Windows `libveyxon_rt_native.a` compiled for `x86_64-pc-windows-gnu` is missing (set VEYXON_WINDOWS_RT_LIB)"
                .to_string(),
        );
    }
    missing
}

/// Probe host tooling for `linux-x64` linking and runtime execution without mutating host state.
pub fn detect_linux_x64_missing_prerequisites() -> Vec<String> {
    let mut missing = Vec::new();

    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        let has_linux_linker = tool_exists_in_path_or_dir("gcc", "/usr/bin")
            || tool_exists_in_path_or_dir("cc", "/usr/bin")
            || tool_exists_in_path_or_dir("clang", "/usr/bin");
        if !has_linux_linker {
            missing
                .push("Linux C linker driver ('gcc', 'cc', or 'clang') was not found".to_string());
        }
        let has_sysroot = Path::new("/usr/include").is_dir()
            && (Path::new("/usr/lib/x86_64-linux-gnu").is_dir()
                || Path::new("/lib/x86_64-linux-gnu").is_dir()
                || Path::new("/usr/lib64").is_dir());
        if !has_sysroot {
            missing.push(
                "Linux C development headers/libraries (`libc6-dev`) were not found".to_string(),
            );
        }
        return missing;
    }

    // 1. Check installed rustup target for building `veyxon-rt-native`.
    let has_rust_target = Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .any(|l| l.trim() == "x86_64-unknown-linux-gnu")
        })
        .unwrap_or(false);
    if !has_rust_target {
        missing
            .push("Rust target 'x86_64-unknown-linux-gnu' is not installed in rustup".to_string());
    }

    // 2. Check Linux C runtime sysroot (glibc/musl + crt1.o/libc.so).
    let has_linux_sysroot = env::var_os("VEYXON_LINUX_SYSROOT")
        .map(PathBuf::from)
        .is_some_and(|p| p.join("lib").is_dir() || p.join("usr/lib").is_dir());
    if !has_linux_sysroot {
        missing.push(
            "Linux C runtime sysroot (glibc/musl crt1.o, libc) is missing (set VEYXON_LINUX_SYSROOT or build on Linux)"
                .to_string(),
        );
    }

    // 3. Check Linux cross-capable linker (`x86_64-linux-gnu-gcc` or LLVM `ld.lld`).
    let has_lld = tool_exists_in_path_or_dir("ld.lld.exe", r"PATH")
        || tool_exists_in_path_or_dir("ld.lld", "/usr/bin");
    let has_linux_gcc = tool_exists_in_path_or_dir("x86_64-linux-gnu-gcc.exe", "")
        || tool_exists_in_path_or_dir("x86_64-linux-gnu-gcc", "/usr/bin");
    if !has_linux_gcc && (!has_lld || !has_linux_sysroot) {
        missing.push(
            "Linux-capable linker + CRT driver (`x86_64-linux-gnu-gcc` or `ld.lld` paired with a Linux sysroot) is missing"
                .to_string(),
        );
    }

    // 4. Check Linux `libveyxon_rt_native.a` runtime archive.
    let has_linux_rt = env::var_os("VEYXON_LINUX_RT_LIB")
        .map(PathBuf::from)
        .is_some_and(|p| p.is_file());
    if !has_linux_rt {
        missing.push(
            "Linux `libveyxon_rt_native.a` compiled for `x86_64-unknown-linux-gnu` is missing"
                .to_string(),
        );
    }

    // 5. On Windows, check whether WSL/Linux host is available to execute verified binaries.
    let wsl_ok = Command::new("wsl")
        .args(["--status"])
        .output()
        .ok()
        .is_some_and(|o| o.status.success());
    if !wsl_ok {
        missing.push(
            "No Linux host, container, or WSL environment is installed on this Windows host"
                .to_string(),
        );
    }

    missing
}

/// Probe host tooling for native `linux-arm64` linking (ARM64 Linux host).
pub fn detect_linux_arm64_missing_prerequisites() -> Vec<String> {
    let mut missing = Vec::new();
    let has_linker = tool_exists_in_path_or_dir("gcc", "/usr/bin")
        || tool_exists_in_path_or_dir("cc", "/usr/bin")
        || tool_exists_in_path_or_dir("clang", "/usr/bin");
    if !has_linker {
        missing.push("Linux C linker driver ('gcc', 'cc', or 'clang') was not found".to_string());
    }
    let has_sysroot = Path::new("/usr/include").is_dir()
        && (Path::new("/usr/lib/aarch64-linux-gnu").is_dir()
            || Path::new("/lib/aarch64-linux-gnu").is_dir()
            || Path::new("/usr/lib64").is_dir());
    if !has_sysroot {
        missing
            .push("Linux C development headers/libraries (`libc6-dev`) were not found".to_string());
    }
    missing
}

fn tool_exists_in_path_or_dir(name: &str, fallback_dir: &str) -> bool {
    if !fallback_dir.is_empty() && Path::new(fallback_dir).join(name).is_file() {
        return true;
    }
    if let Some(paths) = env::var_os("PATH") {
        for dir in env::split_paths(&paths) {
            if dir.join(name).is_file() {
                return true;
            }
        }
    }
    false
}
