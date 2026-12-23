use std::collections::{HashMap, HashSet};

use veyxon_diag::{Diagnostic, Span};
use veyxon_std::{is_std_module, lookup_signature, StdFnSig, StdType};
use veyxon_tensor::Dtype as TensorDtype;

use crate::ir::{
    FuncId, IrBinOp, IrFunction, IrInstKind, IrInterpPart, IrProgram, IrTerminator, IrType,
    IrUnaryOp, ValueId, VarId,
};

/// Expected result type for a standard library signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdReturnExpectation {
    /// The result type is fully determined by the signature and argument types.
    Exact(IrType),
    /// The signature returns an empty map whose concrete `Map<K, V>` type is contextual.
    MapContext,
    /// The signature returns a tensor whose concrete `Tensor<dtype>` type is contextual.
    TensorContext,
}

/// Check whether an actual IR argument type satisfies a standard library parameter type.
pub fn std_param_accepts(expected: StdType, actual: IrType, arg0: Option<IrType>) -> bool {
    match expected {
        StdType::I32 => actual == IrType::I32,
        StdType::F64 => actual == IrType::F64,
        StdType::String => actual == IrType::String,
        StdType::Bool => actual == IrType::Bool,
        StdType::Unit => actual == IrType::Unit,
        StdType::Number => actual.is_numeric(),
        StdType::AnyList => matches!(actual, IrType::List(_)),
        StdType::AnyMap => matches!(actual, IrType::Map(_, _)),
        StdType::StringMap => {
            actual
                == IrType::Map(
                    crate::ir::IrMapKeyType::String,
                    crate::ir::IrElemType::String,
                )
        }
        StdType::ListElem => match arg0 {
            Some(IrType::List(el)) => actual == el.to_ir_type(),
            _ => false,
        },
        StdType::MapKey => match arg0 {
            Some(IrType::Map(k, _)) => actual == k.to_ir_type(),
            _ => false,
        },
        StdType::MapVal => match arg0 {
            Some(IrType::Map(_, v)) => actual == v.to_ir_type(),
            _ => false,
        },
        StdType::ListKeys
        | StdType::ListVals
        | StdType::StringList
        | StdType::EmptyMap
        | StdType::EmptyTensor => false,
        StdType::I32List => actual == IrType::List(crate::ir::IrElemType::I32),
        StdType::TensorDataList => {
            actual == IrType::List(crate::ir::IrElemType::I32)
                || actual == IrType::List(crate::ir::IrElemType::F64)
        }
        StdType::AnyTensor => matches!(actual, IrType::Tensor(_)),
        StdType::TensorI32 => actual == IrType::Tensor(TensorDtype::I32),
        StdType::TensorF32 => actual == IrType::Tensor(TensorDtype::F32),
        StdType::TensorF64 => actual == IrType::Tensor(TensorDtype::F64),
        StdType::TensorElem | StdType::TensorScalar => false,
    }
}

/// Resolve the expected result type of a standard library call from its argument types.
///
/// Contextual constructors (`map.new`, tensor constructors) return `MapContext` or
/// `TensorContext`, because their concrete type comes from an explicit annotation in IR.
pub fn std_return_expectation(
    sig: &StdFnSig,
    arg_types: &[IrType],
) -> Result<StdReturnExpectation, String> {
    let exact = |ty: IrType| Ok(StdReturnExpectation::Exact(ty));
    match sig.ret {
        None => match arg_types.first().copied() {
            Some(ty) if ty.is_numeric() => {
                exact(arg_types.get(1).and_then(|b| ty.promoted(*b)).unwrap_or(ty))
            }
            Some(other) => Err(format!(
                "matching numeric result type is not available for '{}'",
                other
            )),
            None => Err("missing first argument for context-dependent result type".to_string()),
        },
        Some(StdType::I32) => exact(IrType::I32),
        Some(StdType::F64) => exact(IrType::F64),
        Some(StdType::String) => exact(IrType::String),
        Some(StdType::Bool) => exact(IrType::Bool),
        Some(StdType::Unit) => exact(IrType::Unit),
        Some(StdType::ListElem) => match arg_types.first().copied() {
            Some(IrType::List(el)) => exact(el.to_ir_type()),
            _ => Err("cannot resolve List element return type".to_string()),
        },
        Some(StdType::MapVal) => match arg_types.first().copied() {
            Some(IrType::Map(_, v)) => exact(v.to_ir_type()),
            _ => Err("cannot resolve Map value return type".to_string()),
        },
        Some(StdType::ListKeys) => match arg_types.first().copied() {
            Some(IrType::Map(k, _)) => exact(IrType::List(k.to_elem_type())),
            _ => Err("cannot resolve Map key list return type".to_string()),
        },
        Some(StdType::ListVals) => match arg_types.first().copied() {
            Some(IrType::Map(_, v)) => exact(IrType::List(v)),
            _ => Err("cannot resolve Map value list return type".to_string()),
        },
        Some(StdType::StringList) => exact(IrType::List(crate::ir::IrElemType::String)),
        Some(StdType::StringMap) => exact(IrType::Map(
            crate::ir::IrMapKeyType::String,
            crate::ir::IrElemType::String,
        )),
        Some(StdType::I32List) => exact(IrType::List(crate::ir::IrElemType::I32)),
        Some(StdType::TensorI32) => exact(IrType::Tensor(TensorDtype::I32)),
        Some(StdType::TensorF32) => exact(IrType::Tensor(TensorDtype::F32)),
        Some(StdType::TensorF64) => exact(IrType::Tensor(TensorDtype::F64)),
        Some(StdType::TensorElem) => match arg_types.first().copied() {
            Some(IrType::Tensor(dt)) => exact(IrType::Tensor(dt)),
            _ => Err("cannot resolve Tensor element return type".to_string()),
        },
        Some(StdType::TensorScalar) => match arg_types.first().copied() {
            Some(IrType::Tensor(TensorDtype::I32)) => exact(IrType::I32),
            Some(IrType::Tensor(_)) => exact(IrType::F64),
            _ => Err("cannot resolve Tensor scalar return type".to_string()),
        },
        Some(StdType::EmptyMap) => Ok(StdReturnExpectation::MapContext),
        Some(StdType::EmptyTensor) => Ok(StdReturnExpectation::TensorContext),
        Some(StdType::MapKey)
        | Some(StdType::Number)
        | Some(StdType::AnyList)
        | Some(StdType::AnyMap)
        | Some(StdType::AnyTensor)
        | Some(StdType::TensorDataList) => Err(format!(
            "signature return type '{:?}' is not concrete",
            sig.ret
        )),
    }
}

fn is_printable(ty: IrType) -> bool {
    !matches!(ty, IrType::Unit)
}

/// Validate structural, control-flow, reference, stdlib, display, and type invariants of an `IrProgram`.
pub fn validate_program(program: &IrProgram) -> Result<(), Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    let file = &program.entry_file;

    // 1. Check unique function IDs and names, and build signature table.
    let mut seen_func_ids = HashSet::new();
    let mut seen_func_names = HashSet::new();
    let mut func_sigs: HashMap<FuncId, (String, Vec<IrType>, IrType)> = HashMap::new();

    for func in &program.functions {
        if !seen_func_ids.insert(func.id) {
            diagnostics.push(Diagnostic::error(
                "IR101",
                file,
                func.span,
                format!("Duplicate function ID '{}' in IR.", func.id),
                "Each IR function must have a unique FuncId.",
            ));
        }
        if !seen_func_names.insert(func.name.clone()) {
            diagnostics.push(Diagnostic::error(
                "IR101",
                file,
                func.span,
                format!("Duplicate function name '{}' in IR.", func.name),
                "Each IR function must have a unique name.",
            ));
        }
        if program.entry_func == func.id && !func.params.is_empty() {
            diagnostics.push(Diagnostic::error(
                "IR106",
                file,
                func.span,
                format!(
                    "Entry function '{}' must not declare parameters (found {}).",
                    func.name,
                    func.params.len()
                ),
                "Compile the entry function with zero parameters.",
            ));
        }
        let param_tys = func.params.iter().map(|p| p.ty).collect();
        func_sigs.insert(func.id, (func.name.clone(), param_tys, func.return_type));
    }

    if !func_sigs.contains_key(&program.entry_func) {
        diagnostics.push(Diagnostic::error(
            "IR106",
            file,
            Span::new(1, 1, 1),
            format!("Invalid entry function ID '{}'.", program.entry_func),
            "Set entry_func to an existing IrFunction.",
        ));
    }

    let mut imported_std: HashSet<&str> = HashSet::new();
    for module in &program.std_modules {
        if !is_std_module(module) {
            diagnostics.push(Diagnostic::error(
                "IR106",
                file,
                Span::new(1, 1, 1),
                format!("Unknown stdlib module '{}' in IR std_modules.", module),
                "Use a supported standard library module.",
            ));
        }
        if !imported_std.insert(module.as_str()) {
            diagnostics.push(Diagnostic::error(
                "IR101",
                file,
                Span::new(1, 1, 1),
                format!("Duplicate stdlib module '{}' in IR std_modules.", module),
                "List each imported standard library module once.",
            ));
        }
    }

    for func in &program.functions {
        validate_function(file, func, &func_sigs, &imported_std, &mut diagnostics);
    }

    if diagnostics.is_empty() {
        Ok(())
    } else {
        Err(diagnostics)
    }
}

fn validate_function(
    file: &str,
    func: &IrFunction,
    func_sigs: &HashMap<FuncId, (String, Vec<IrType>, IrType)>,
    imported_std: &HashSet<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut valid_blocks = HashSet::new();
    for bb in &func.blocks {
        if !valid_blocks.insert(bb.id) {
            diagnostics.push(Diagnostic::error(
                "IR101",
                file,
                func.span,
                format!(
                    "Duplicate block ID '{}' in function '{}'.",
                    bb.id, func.name
                ),
                "Ensure every basic block has a unique BlockId.",
            ));
        }
    }

    if !valid_blocks.contains(&func.entry) {
        diagnostics.push(Diagnostic::error(
            "IR103",
            file,
            func.span,
            format!(
                "Entry block '{}' does not exist in function '{}'.",
                func.entry, func.name
            ),
            "Ensure entry points to a valid block in the function.",
        ));
    }

    // Track variable declarations and types.
    let mut var_types: HashMap<VarId, (IrType, bool)> = HashMap::new();
    let mut declared_vars: HashSet<VarId> = HashSet::new();
    for v in &func.vars {
        if var_types.insert(v.id, (v.ty, v.mutable)).is_some() {
            diagnostics.push(Diagnostic::error(
                "IR101",
                file,
                v.span,
                format!(
                    "Duplicate variable ID '{}' in function '{}'.",
                    v.id, func.name
                ),
                "Assign a unique VarId to each variable.",
            ));
        }
    }
    let mut seen_param_vars: HashSet<VarId> = HashSet::new();
    for p in &func.params {
        if !seen_param_vars.insert(p.var) {
            diagnostics.push(Diagnostic::error(
                "IR101",
                file,
                p.span,
                format!(
                    "Duplicate parameter VarId '{}' in function '{}'.",
                    p.var, func.name
                ),
                "Assign a unique VarId to each parameter.",
            ));
        }
        match var_types.get(&p.var) {
            None => {
                diagnostics.push(Diagnostic::error(
                    "IR104",
                    file,
                    p.span,
                    format!(
                        "Parameter '{}' references missing VarId '{}'.",
                        p.name, p.var
                    ),
                    "Register parameter variables in IrFunction.vars.",
                ));
            }
            Some((var_ty, mutable)) => {
                if *var_ty != p.ty {
                    diagnostics.push(Diagnostic::error(
                        "IR105",
                        file,
                        p.span,
                        format!(
                            "Parameter '{}' type '{}' mismatches VarInfo type '{}'.",
                            p.name, p.ty, var_ty
                        ),
                        "Ensure IrParam and IrVarInfo share the same type.",
                    ));
                }
                if *mutable {
                    diagnostics.push(Diagnostic::error(
                        "IR105",
                        file,
                        p.span,
                        format!(
                            "Parameter '{}' VarId '{}' must not be mutable.",
                            p.name, p.var
                        ),
                        "Declare function parameters immutable in IrVarInfo.",
                    ));
                }
                declared_vars.insert(p.var);
            }
        }
    }

    // Collect all ValueId definitions and check for duplicates across the function.
    let mut value_types: HashMap<ValueId, IrType> = HashMap::new();
    let mut load_var_sources: HashMap<ValueId, VarId> = HashMap::new();
    for bb in &func.blocks {
        for inst in &bb.insts {
            if let Some((dest, ty)) = inst.kind.dest_and_type() {
                if value_types.insert(dest, ty).is_some() {
                    diagnostics.push(Diagnostic::error(
                        "IR101",
                        file,
                        inst.span,
                        format!("Duplicate value ID '{}' in function '{}'.", dest, func.name),
                        "Each IR instruction producing a value must allocate a fresh ValueId.",
                    ));
                }
                if let IrInstKind::LoadVar { var, .. } = &inst.kind {
                    load_var_sources.insert(dest, *var);
                }
            }
        }
    }

    // Validate instructions and terminators block by block.
    for bb in &func.blocks {
        for inst in &bb.insts {
            match &inst.kind {
                IrInstKind::Const { ty, value, .. } => {
                    if *ty != value.ty() {
                        diagnostics.push(Diagnostic::error(
                            "IR105",
                            file,
                            inst.span,
                            format!("Constant type '{}' does not match value '{}'.", ty, value),
                            "Match Const type with the constant payload.",
                        ));
                    }
                    let non_finite = match value {
                        crate::ir::IrConst::F64(n) => !n.is_finite(),
                        crate::ir::IrConst::F32(n) => !n.is_finite(),
                        _ => false,
                    };
                    if non_finite {
                        diagnostics.push(Diagnostic::error(
                            "IR105",
                            file,
                            inst.span,
                            format!("Non-finite floating-point constant '{}' is invalid.", value),
                            "Use a finite floating-point literal.",
                        ));
                    }
                }
                IrInstKind::DeclVar {
                    var,
                    mutable,
                    ty,
                    init,
                    ..
                } => {
                    if declared_vars.contains(var) {
                        diagnostics.push(Diagnostic::error(
                            "IR104",
                            file,
                            inst.span,
                            format!(
                                "DeclVar redeclares already declared VarId '{}' in '{}'.",
                                var, func.name
                            ),
                            "Declare each VarId once with a fresh ID.",
                        ));
                    } else {
                        declared_vars.insert(*var);
                    }
                    match var_types.get(var) {
                        Some((expected_ty, expected_mutable)) => {
                            if expected_ty != ty {
                                diagnostics.push(Diagnostic::error(
                                    "IR105",
                                    file,
                                    inst.span,
                                    format!(
                                        "DeclVar type '{}' mismatches VarInfo type '{}'.",
                                        ty, expected_ty
                                    ),
                                    "Ensure DeclVar and IrVarInfo share the same type.",
                                ));
                            }
                            if expected_mutable != mutable {
                                diagnostics.push(Diagnostic::error(
                                    "IR105",
                                    file,
                                    inst.span,
                                    format!(
                                        "DeclVar mutability '{}' mismatches VarInfo mutability '{}'.",
                                        mutable, expected_mutable
                                    ),
                                    "Ensure DeclVar and IrVarInfo agree on mutability.",
                                ));
                            }
                        }
                        None => {
                            diagnostics.push(Diagnostic::error(
                                "IR104",
                                file,
                                inst.span,
                                format!("DeclVar references unknown VarId '{}'.", var),
                                "Register the variable in IrFunction.vars.",
                            ));
                        }
                    }
                    check_value_type(file, &value_types, *init, *ty, inst.span, diagnostics);
                }
                IrInstKind::LoadVar { var, ty, .. } => {
                    if !declared_vars.contains(var) {
                        diagnostics.push(Diagnostic::error(
                            "IR104",
                            file,
                            inst.span,
                            format!("LoadVar references undeclared VarId '{}'.", var),
                            "Declare variables with DeclVar or as a parameter before loading.",
                        ));
                    } else if let Some((expected, _)) = var_types.get(var) {
                        if expected != ty {
                            diagnostics.push(Diagnostic::error(
                                "IR105",
                                file,
                                inst.span,
                                format!(
                                    "LoadVar type '{}' mismatches variable type '{}'.",
                                    ty, expected
                                ),
                                "Match LoadVar type with the variable's declared type.",
                            ));
                        }
                    }
                }
                IrInstKind::StoreVar { var, value } => {
                    if !declared_vars.contains(var) {
                        diagnostics.push(Diagnostic::error(
                            "IR104",
                            file,
                            inst.span,
                            format!("StoreVar references undeclared VarId '{}'.", var),
                            "Declare variable before storing to it.",
                        ));
                    } else if let Some((expected, mutable)) = var_types.get(var) {
                        if !*mutable {
                            diagnostics.push(Diagnostic::error(
                                "IR105",
                                file,
                                inst.span,
                                format!("StoreVar writes to immutable variable '{}'.", var),
                                "Only mutable variables may be targeted by StoreVar.",
                            ));
                        }
                        check_value_type(
                            file,
                            &value_types,
                            *value,
                            *expected,
                            inst.span,
                            diagnostics,
                        );
                    }
                }
                IrInstKind::Unary {
                    op, operand, ty, ..
                } => {
                    if let Some(op_ty) =
                        lookup_val(file, &value_types, *operand, inst.span, diagnostics)
                    {
                        let valid = match op {
                            IrUnaryOp::Neg => op_ty.is_numeric() && *ty == op_ty,
                            IrUnaryOp::Not => op_ty == IrType::Bool && *ty == IrType::Bool,
                        };
                        if !valid {
                            diagnostics.push(Diagnostic::error(
                                "IR105",
                                file,
                                inst.span,
                                format!(
                                    "Invalid operand type '{}' for unary '{}' -> '{}'.",
                                    op_ty, op, ty
                                ),
                                "Use matching numeric type for 'neg' and Bool for 'not'.",
                            ));
                        }
                    }
                }
                IrInstKind::Convert { src, from, to, .. } => {
                    if let Some(src_ty) =
                        lookup_val(file, &value_types, *src, inst.span, diagnostics)
                    {
                        if src_ty != *from || !from.can_convert_to(*to) || from == to {
                            diagnostics.push(Diagnostic::error(
                                "IR105",
                                file,
                                inst.span,
                                format!(
                                    "Invalid numeric conversion '{}' -> '{}' from value of type '{}'.",
                                    from, to, src_ty
                                ),
                                "Convert only between numeric types with an implicit conversion.",
                            ));
                        }
                    }
                }
                IrInstKind::Binary {
                    op,
                    left,
                    right,
                    ty,
                    ..
                } => {
                    let l = lookup_val(file, &value_types, *left, inst.span, diagnostics);
                    let r = lookup_val(file, &value_types, *right, inst.span, diagnostics);
                    if let (Some(lt), Some(rt)) = (l, r) {
                        let ok = match op {
                            IrBinOp::Add => {
                                lt == rt && (lt.is_numeric() || lt == IrType::String) && *ty == lt
                            }
                            IrBinOp::Sub | IrBinOp::Mul | IrBinOp::Div | IrBinOp::Mod => {
                                lt == rt && lt.is_numeric() && *ty == lt
                            }
                            IrBinOp::Lt | IrBinOp::LtEq | IrBinOp::Gt | IrBinOp::GtEq => {
                                lt == rt && lt.is_numeric() && *ty == IrType::Bool
                            }
                            IrBinOp::Eq | IrBinOp::NotEq => {
                                lt == rt
                                    && matches!(
                                        lt,
                                        IrType::I32
                                            | IrType::I64
                                            | IrType::F32
                                            | IrType::F64
                                            | IrType::String
                                            | IrType::Bool
                                            | IrType::List(_)
                                            | IrType::Map(_, _)
                                    )
                                    && *ty == IrType::Bool
                            }
                        };
                        if !ok {
                            diagnostics.push(Diagnostic::error(
                                "IR105",
                                file,
                                inst.span,
                                format!("Invalid types '{}' {} '{}' -> '{}'.", lt, op, rt, ty),
                                "Check operand and result types for binary IR instruction.",
                            ));
                        }
                    }
                }
                IrInstKind::Interpolate { parts, .. } => {
                    for part in parts {
                        if let IrInterpPart::Value(v) = part {
                            if let Some(vt) =
                                lookup_val(file, &value_types, *v, inst.span, diagnostics)
                            {
                                if !is_printable(vt) {
                                    diagnostics.push(Diagnostic::error(
                                        "IR105",
                                        file,
                                        inst.span,
                                        format!(
                                            "Interpolate part type '{}' cannot be displayed.",
                                            vt
                                        ),
                                        "Interpolate printable values only.",
                                    ));
                                }
                            }
                        }
                    }
                }
                IrInstKind::Call {
                    func: target_id,
                    callee,
                    args,
                    ty,
                    ..
                } => {
                    let Some((_, expected_params, expected_ret)) = func_sigs.get(target_id) else {
                        diagnostics.push(Diagnostic::error(
                            "IR106",
                            file,
                            inst.span,
                            format!("Call to unknown FuncId '{}' ('{}').", target_id, callee),
                            "Ensure target function exists in IrProgram.",
                        ));
                        continue;
                    };
                    if args.len() != expected_params.len() {
                        diagnostics.push(Diagnostic::error(
                            "IR106",
                            file,
                            inst.span,
                            format!(
                                "IR call to '{}' has {} args, expected {}.",
                                callee,
                                args.len(),
                                expected_params.len()
                            ),
                            "Match call arguments to function signature.",
                        ));
                    } else {
                        for (arg, exp_ty) in args.iter().zip(expected_params.iter()) {
                            check_value_type(
                                file,
                                &value_types,
                                *arg,
                                *exp_ty,
                                inst.span,
                                diagnostics,
                            );
                        }
                    }
                    if ty != expected_ret {
                        diagnostics.push(Diagnostic::error(
                            "IR105",
                            file,
                            inst.span,
                            format!(
                                "Call result type '{}' does not match '{}' return type '{}'.",
                                ty, callee, expected_ret
                            ),
                            "Match Call dest type with target function return type.",
                        ));
                    }
                }
                IrInstKind::StdCall {
                    module,
                    func: fn_name,
                    args,
                    arg_types,
                    mut_var,
                    ty,
                    ..
                } => {
                    let qualified = format!("{}.{}", module, fn_name);
                    if !is_std_module(module) {
                        diagnostics.push(Diagnostic::error(
                            "IR106",
                            file,
                            inst.span,
                            format!("Unknown stdlib module '{}' in StdCall.", module),
                            "Use a supported standard library module.",
                        ));
                        continue;
                    }
                    if !imported_std.contains(module.as_str()) {
                        diagnostics.push(Diagnostic::error(
                            "IR106",
                            file,
                            inst.span,
                            format!(
                                "StdCall '{}' used without importing '{}' in std_modules.",
                                qualified, module
                            ),
                            format!("Add 'use {}' before calling '{}'.", module, qualified),
                        ));
                    }
                    let Some(sig) = lookup_signature(&qualified) else {
                        diagnostics.push(Diagnostic::error(
                            "IR106",
                            file,
                            inst.span,
                            format!("Unknown stdlib function '{}' in StdCall.", qualified),
                            "Use a valid standard library function.",
                        ));
                        continue;
                    };

                    let mut actual_arg_types = Vec::with_capacity(args.len());
                    let mut all_args_typed = true;
                    for a in args {
                        match lookup_val(file, &value_types, *a, inst.span, diagnostics) {
                            Some(t) => actual_arg_types.push(t),
                            None => all_args_typed = false,
                        }
                    }
                    if arg_types.len() != args.len() {
                        diagnostics.push(Diagnostic::error(
                            "IR105",
                            file,
                            inst.span,
                            format!(
                                "StdCall '{}' has {} arg_types for {} args.",
                                qualified,
                                arg_types.len(),
                                args.len()
                            ),
                            "Keep StdCall arg_types synchronized with args.",
                        ));
                    } else {
                        for (a, declared_arg_ty) in args.iter().zip(arg_types.iter()) {
                            if let Some(actual) = value_types.get(a) {
                                if actual != declared_arg_ty {
                                    diagnostics.push(Diagnostic::error(
                                        "IR105",
                                        file,
                                        inst.span,
                                        format!(
                                            "StdCall '{}' arg_types declares '{}' for '{}', found '{}'.",
                                            qualified, declared_arg_ty, a, actual
                                        ),
                                        "Keep StdCall arg_types synchronized with argument value types.",
                                    ));
                                }
                            }
                        }
                    }

                    // Validate mutating-call target consistency.
                    match (sig.mutates_first_arg, mut_var) {
                        (true, None) => {
                            diagnostics.push(Diagnostic::error(
                                "IR105",
                                file,
                                inst.span,
                                format!(
                                    "StdCall '{}' mutates its first argument but has no mut_var.",
                                    qualified
                                ),
                                "Set mut_var to the mutable collection variable passed as argument 1.",
                            ));
                        }
                        (false, Some(mv)) => {
                            diagnostics.push(Diagnostic::error(
                                "IR105",
                                file,
                                inst.span,
                                format!(
                                    "StdCall '{}' does not mutate its first argument but sets mut_var '{}'.",
                                    qualified, mv
                                ),
                                "Clear mut_var for non-mutating standard library calls.",
                            ));
                        }
                        (true, Some(mv)) => {
                            if !declared_vars.contains(mv) {
                                diagnostics.push(Diagnostic::error(
                                    "IR104",
                                    file,
                                    inst.span,
                                    format!(
                                        "StdCall '{}' targets undeclared VarId '{}'.",
                                        qualified, mv
                                    ),
                                    "Ensure mutated variable exists.",
                                ));
                            } else if let Some((var_ty, mutable)) = var_types.get(mv) {
                                if !*mutable {
                                    diagnostics.push(Diagnostic::error(
                                        "IR105",
                                        file,
                                        inst.span,
                                        format!(
                                            "StdCall '{}' targets immutable variable '{}'.",
                                            qualified, mv
                                        ),
                                        "Declare the mutated collection with 'var'.",
                                    ));
                                }
                                if let Some(first_ty) = actual_arg_types.first() {
                                    if first_ty != var_ty {
                                        diagnostics.push(Diagnostic::error(
                                            "IR105",
                                            file,
                                            inst.span,
                                            format!(
                                                "StdCall '{}' mut_var '{}' has type '{}', but first argument has type '{}'.",
                                                qualified, mv, var_ty, first_ty
                                            ),
                                            "Pass the mutable collection variable as the first argument.",
                                        ));
                                    }
                                }
                            }
                            if let Some(first_arg) = args.first() {
                                if load_var_sources.get(first_arg) != Some(mv) {
                                    diagnostics.push(Diagnostic::error(
                                        "IR105",
                                        file,
                                        inst.span,
                                        format!(
                                            "StdCall '{}' first argument is not loaded from mut_var '{}'.",
                                            qualified, mv
                                        ),
                                        "Pass the mutable collection variable directly as argument 1.",
                                    ));
                                }
                            }
                        }
                        (false, None) => {}
                    }

                    if args.len() != sig.params.len() {
                        diagnostics.push(Diagnostic::error(
                            "IR106",
                            file,
                            inst.span,
                            format!(
                                "StdCall '{}' expects {} arg(s), found {}.",
                                qualified,
                                sig.params.len(),
                                args.len()
                            ),
                            "Match argument count to stdlib signature.",
                        ));
                    } else if all_args_typed {
                        let arg0 = actual_arg_types.first().copied();
                        for (idx, (actual, expected_st)) in
                            actual_arg_types.iter().zip(sig.params.iter()).enumerate()
                        {
                            if !std_param_accepts(*expected_st, *actual, arg0) {
                                diagnostics.push(Diagnostic::error(
                                    "IR105",
                                    file,
                                    inst.span,
                                    format!(
                                        "Invalid argument {} type '{}' for StdCall '{}'.",
                                        idx + 1,
                                        actual,
                                        qualified
                                    ),
                                    "Check standard library argument types.",
                                ));
                            }
                        }
                        if sig.matching_args && actual_arg_types.len() > 1 {
                            let first = actual_arg_types[0];
                            if actual_arg_types.iter().any(|t| *t != first) {
                                diagnostics.push(Diagnostic::error(
                                    "IR105",
                                    file,
                                    inst.span,
                                    format!(
                                        "Arguments to StdCall '{}' must have matching types.",
                                        qualified
                                    ),
                                    "Pass values of the same type to this standard library function.",
                                ));
                            }
                        }
                        match std_return_expectation(&sig, &actual_arg_types) {
                            Ok(StdReturnExpectation::Exact(expected)) => {
                                if *ty != expected {
                                    diagnostics.push(Diagnostic::error(
                                        "IR105",
                                        file,
                                        inst.span,
                                        format!(
                                            "StdCall '{}' result type '{}' does not match expected '{}'.",
                                            qualified, ty, expected
                                        ),
                                        "Match StdCall result type with the standard library signature.",
                                    ));
                                }
                            }
                            Ok(StdReturnExpectation::MapContext) => {
                                if !matches!(ty, IrType::Map(_, _)) {
                                    diagnostics.push(Diagnostic::error(
                                        "IR105",
                                        file,
                                        inst.span,
                                        format!(
                                            "StdCall '{}' requires a concrete Map<K, V> result type, found '{}'.",
                                            qualified, ty
                                        ),
                                        "Annotate the map variable with Map<K, V>.",
                                    ));
                                }
                            }
                            Ok(StdReturnExpectation::TensorContext) => {
                                if !matches!(ty, IrType::Tensor(_)) {
                                    diagnostics.push(Diagnostic::error(
                                        "IR105",
                                        file,
                                        inst.span,
                                        format!(
                                            "StdCall '{}' requires a concrete Tensor<dtype> result type, found '{}'.",
                                            qualified, ty
                                        ),
                                        "Annotate the tensor variable with Tensor<i32>, Tensor<f32>, or Tensor<f64>.",
                                    ));
                                }
                            }
                            Err(reason) => {
                                diagnostics.push(Diagnostic::error(
                                    "IR105",
                                    file,
                                    inst.span,
                                    format!(
                                        "Cannot resolve result type for StdCall '{}': {}.",
                                        qualified, reason
                                    ),
                                    "Ensure arguments and the result annotation determine a concrete type.",
                                ));
                            }
                        }
                    }
                }
                IrInstKind::MakeList {
                    dest,
                    elem_ty,
                    elements,
                } => {
                    let expected = elem_ty.to_ir_type();
                    if value_types.get(dest) != Some(&IrType::List(*elem_ty)) {
                        diagnostics.push(Diagnostic::error(
                            "IR105",
                            file,
                            inst.span,
                            format!("MakeList result '{}' has inconsistent list type.", dest),
                            "Keep MakeList dest type synchronized with elem_ty.",
                        ));
                    }
                    for el in elements {
                        check_value_type(file, &value_types, *el, expected, inst.span, diagnostics);
                    }
                }
                IrInstKind::MakeMap {
                    dest,
                    key_ty,
                    val_ty,
                } => {
                    let expected = IrType::Map(*key_ty, *val_ty);
                    if value_types.get(dest) != Some(&expected) {
                        diagnostics.push(Diagnostic::error(
                            "IR105",
                            file,
                            inst.span,
                            format!(
                                "MakeMap result '{}' has inconsistent key/value type '{}'.",
                                dest, expected
                            ),
                            "Keep MakeMap dest type synchronized with key_ty and val_ty.",
                        ));
                    }
                }
                IrInstKind::IndexGet {
                    list,
                    index,
                    elem_ty,
                    ..
                } => {
                    check_value_type(
                        file,
                        &value_types,
                        *list,
                        IrType::List(*elem_ty),
                        inst.span,
                        diagnostics,
                    );
                    check_value_type(
                        file,
                        &value_types,
                        *index,
                        IrType::I32,
                        inst.span,
                        diagnostics,
                    );
                }
                IrInstKind::IndexSet {
                    var,
                    index,
                    value,
                    elem_ty,
                } => {
                    if !declared_vars.contains(var) {
                        diagnostics.push(Diagnostic::error(
                            "IR104",
                            file,
                            inst.span,
                            format!("IndexSet references undeclared VarId '{}'.", var),
                            "Declare list variable before assigning an element.",
                        ));
                    } else if let Some((var_ty, mutable)) = var_types.get(var) {
                        if !*mutable {
                            diagnostics.push(Diagnostic::error(
                                "IR105",
                                file,
                                inst.span,
                                format!("IndexSet writes to immutable list variable '{}'.", var),
                                "Only mutable lists declared with 'var' can be modified.",
                            ));
                        }
                        if *var_ty != IrType::List(*elem_ty) {
                            diagnostics.push(Diagnostic::error(
                                "IR105",
                                file,
                                inst.span,
                                format!(
                                    "IndexSet variable type '{}' does not match 'List<{}>'.",
                                    var_ty, elem_ty
                                ),
                                "Match IndexSet element type with the list variable's type.",
                            ));
                        }
                    }
                    check_value_type(
                        file,
                        &value_types,
                        *index,
                        IrType::I32,
                        inst.span,
                        diagnostics,
                    );
                    check_value_type(
                        file,
                        &value_types,
                        *value,
                        elem_ty.to_ir_type(),
                        inst.span,
                        diagnostics,
                    );
                }
                IrInstKind::ListLen { list, .. } => {
                    if let Some(lt) = lookup_val(file, &value_types, *list, inst.span, diagnostics)
                    {
                        if !matches!(lt, IrType::List(_)) {
                            diagnostics.push(Diagnostic::error(
                                "IR105",
                                file,
                                inst.span,
                                format!("ListLen requires List<T>, found '{}'.", lt),
                                "Pass a List<T> value to ListLen.",
                            ));
                        }
                    }
                }
                IrInstKind::Show { value } => {
                    if let Some(vt) = lookup_val(file, &value_types, *value, inst.span, diagnostics)
                    {
                        if !is_printable(vt) {
                            diagnostics.push(Diagnostic::error(
                                "IR105",
                                file,
                                inst.span,
                                format!("Show cannot display value of type '{}'.", vt),
                                "Display i32, f64, String, Bool, List, Map, or Tensor values.",
                            ));
                        }
                    }
                }
            }
        }

        match &bb.terminator {
            None => {
                diagnostics.push(Diagnostic::error(
                    "IR102",
                    file,
                    func.span,
                    format!(
                        "Basic block '{}' ({}) in function '{}' is missing a terminator.",
                        bb.id, bb.label, func.name
                    ),
                    "Every basic block must end with Jump, Branch, or Return.",
                ));
            }
            Some(IrTerminator::Jump { target, span }) => {
                if !valid_blocks.contains(target) {
                    diagnostics.push(Diagnostic::error(
                        "IR103",
                        file,
                        *span,
                        format!(
                            "Jump targets nonexistent block '{}' in '{}'.",
                            target, func.name
                        ),
                        "Ensure jump targets exist within the same function.",
                    ));
                }
            }
            Some(IrTerminator::Branch {
                cond,
                then_bb,
                else_bb,
                span,
            }) => {
                check_value_type(file, &value_types, *cond, IrType::Bool, *span, diagnostics);
                for target in [then_bb, else_bb] {
                    if !valid_blocks.contains(target) {
                        diagnostics.push(Diagnostic::error(
                            "IR103",
                            file,
                            *span,
                            format!(
                                "Branch targets nonexistent block '{}' in '{}'.",
                                target, func.name
                            ),
                            "Ensure branch targets exist within the same function.",
                        ));
                    }
                }
            }
            Some(IrTerminator::Return { value, span }) => match (value, func.return_type) {
                (None, IrType::Unit) => {}
                (Some(v), IrType::Unit) => {
                    let actual = lookup_val(file, &value_types, *v, *span, diagnostics);
                    diagnostics.push(Diagnostic::error(
                        "IR107",
                        file,
                        *span,
                        format!(
                            "Return with value ({:?}) in Unit function '{}'.",
                            actual, func.name
                        ),
                        "Remove the return value or match function return type.",
                    ));
                }
                (Some(v), expected) => {
                    check_value_type(file, &value_types, *v, expected, *span, diagnostics);
                }
                (None, expected) => {
                    diagnostics.push(Diagnostic::error(
                        "IR107",
                        file,
                        *span,
                        format!(
                            "Empty return in function '{}' expecting '{}'.",
                            func.name, expected
                        ),
                        "Return a value matching the function's return type.",
                    ));
                }
            },
        }
    }
}

fn lookup_val(
    file: &str,
    value_types: &HashMap<ValueId, IrType>,
    id: ValueId,
    span: Span,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<IrType> {
    if let Some(ty) = value_types.get(&id) {
        Some(*ty)
    } else {
        diagnostics.push(Diagnostic::error(
            "IR104",
            file,
            span,
            format!("Reference to undefined value '{}'.", id),
            "Ensure every used ValueId is defined in the function.",
        ));
        None
    }
}

fn check_value_type(
    file: &str,
    value_types: &HashMap<ValueId, IrType>,
    id: ValueId,
    expected: IrType,
    span: Span,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if let Some(actual) = lookup_val(file, value_types, id, span, diagnostics) {
        if actual != expected {
            diagnostics.push(Diagnostic::error(
                "IR105",
                file,
                span,
                format!(
                    "Type mismatch for '{}': expected '{}', found '{}'.",
                    id, expected, actual
                ),
                "Ensure IR operand type matches the instruction requirement.",
            ));
        }
    }
}
