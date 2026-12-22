pub mod bytecode;
pub mod compiler;
pub mod disasm;
pub mod validate;
pub mod vm;

use veyxon_diag::Diagnostic;
use veyxon_ir::{compile_to_ir, IrProgram};
use veyxon_syntax::Program;

pub use bytecode::{
    Addr, BcFunction, BcInst, BcInterpPart, BytecodeModule, ConstIdx, FnIdx, Op, Reg, Slot,
};
pub use compiler::compile_ir;
pub use disasm::format_bytecode;
pub use validate::validate_bytecode;
pub use vm::{Vm, VmConfig, DEFAULT_MAX_INSTRUCTIONS};

/// Compile a validated `IrProgram` into validated bytecode.
pub fn compile_ir_to_bytecode(ir: &IrProgram) -> Result<BytecodeModule, Vec<Diagnostic>> {
    let module = compile_ir(ir)?;
    validate_bytecode(&module)?;
    Ok(module)
}

/// Compile a parsed program through IR -> bytecode -> validation -> VM execution.
pub fn run_program_in_vm(file: &str, program: &Program) -> Result<Vec<String>, Vec<Diagnostic>> {
    run_program_in_vm_with_config(file, program, VmConfig::default())
}

/// Compile a parsed program through IR -> bytecode -> validation -> VM execution with explicit limits.
pub fn run_program_in_vm_with_config(
    file: &str,
    program: &Program,
    config: VmConfig,
) -> Result<Vec<String>, Vec<Diagnostic>> {
    run_program_in_vm_with_policy(
        file,
        program,
        config,
        veyxon_std::NetworkPolicy::default_deny(),
    )
}

/// Compile a parsed program through IR -> bytecode -> validation -> VM execution
/// with explicit limits and an immutable `NetworkPolicy`.
pub fn run_program_in_vm_with_policy(
    file: &str,
    program: &Program,
    config: VmConfig,
    policy: veyxon_std::NetworkPolicy,
) -> Result<Vec<String>, Vec<Diagnostic>> {
    let ir = compile_to_ir(file, program)?;
    let module = compile_ir_to_bytecode(&ir)?;
    let mut vm = Vm::new(config).with_net_policy(policy);
    vm.execute(&module)?;
    Ok(vm.take_output())
}
