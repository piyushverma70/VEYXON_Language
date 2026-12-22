//! LLVM native backend for VEYXON (Milestone 7.2-7.5).

pub mod builder;
pub mod cache;
pub mod codegen;
pub mod target;
pub mod toolchain;

pub use builder::{build_native, build_native_with_progress, BuildArtifacts, BuildOptions};
pub use codegen::{
    emit_llvm_ir, emit_llvm_ir_with_debug, emit_llvm_ir_with_debug_and_policy, llvm_type_name,
    LlvmModule, DEFAULT_DENY_POLICY_WIRE,
};
pub use target::{
    android_ndk_host_tag, default_android_api_level, detect_android_arm64_missing_prerequisites,
    detect_linux_x64_missing_prerequisites, detect_windows_x64_missing_prerequisites,
    find_android_ndk_root, format_exe_filename, resolve_android_api_level, target_registry_summary,
    BuildProfile, BuildTarget, DebugFormat, ObjectFormat, TargetCheckStatus,
    DEFAULT_ANDROID_API_LEVEL,
};
pub use toolchain::ToolchainPaths;
