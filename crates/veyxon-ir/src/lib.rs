pub mod fmt;
pub mod ir;
pub mod lower;
pub mod validate;

use std::collections::HashMap;

use veyxon_diag::Diagnostic;
use veyxon_sema::Checker;
use veyxon_syntax::Program;

pub use fmt::format_ir;
pub use ir::{
    BlockId, FuncId, IrBaseElem, IrBasicBlock, IrBinOp, IrConst, IrElemType, IrFunction, IrInst,
    IrInstKind, IrInterpPart, IrMapKeyType, IrParam, IrProgram, IrTerminator, IrType, IrUnaryOp,
    IrVarInfo, TensorDtype, ValueId, VarId,
};
pub use lower::{lower_checked_program, lower_checked_program_with_files};
pub use validate::{
    std_param_accepts, std_return_expectation, validate_program, StdReturnExpectation,
};

/// Semantically check, lower to typed IR, and validate a parsed VEYXON program.
pub fn compile_to_ir(file: &str, program: &Program) -> Result<IrProgram, Vec<Diagnostic>> {
    let empty_files = HashMap::new();
    compile_to_ir_with_files(file, program, &empty_files)
}

/// Semantically check, lower to typed IR, and validate a parsed multi-file VEYXON program.
pub fn compile_to_ir_with_files(
    file: &str,
    program: &Program,
    func_files: &HashMap<String, String>,
) -> Result<IrProgram, Vec<Diagnostic>> {
    let summary = Checker::new(file).check(program)?;
    let ir = lower_checked_program_with_files(file, program, &summary, func_files)?;
    validate_program(&ir)?;
    Ok(ir)
}
