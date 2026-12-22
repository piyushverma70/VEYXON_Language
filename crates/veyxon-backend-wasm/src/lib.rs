//! WebAssembly backend for VEYXON targeting `wasm32-unknown-unknown` (Milestone 8.1).

pub mod builder;
pub mod codegen;
pub mod host;
pub mod runtime_ir;
pub mod target;
pub mod toolchain;
pub mod validate;

pub use builder::{
    build_wasm, build_wasm_with_progress, default_wasm_output_path, WasmBuildArtifacts,
    WasmBuildOptions,
};
pub use codegen::{
    emit_wasm_llvm_ir, emit_wasm_llvm_ir_for_target, wasm_llvm_type_name, WasmLlvmModule,
};
pub use host::{generate_browser_html, generate_host_js, HOST_ABI_VERSION};
pub use target::{wasm_target_registry_summary, WasmTarget};
pub use toolchain::{
    find_optional_wasm_tools, find_optional_wasmtime, WasiToolchainPaths, WasmToolchainPaths,
};
pub use validate::{
    validate_wasm_binary, validate_wasm_component, validate_wasm_component_magic_and_version,
    validate_wasm_magic_and_version, WasmExecutionResult, WasmValidatorKind,
};
