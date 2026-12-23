use std::collections::{HashMap, HashSet};

use veyxon_diag::{Diagnostic, Span};
use veyxon_sema::{CheckSummary, Type};
use veyxon_std::{lookup_signature, StdType};
use veyxon_syntax::{BinOp, Expr, ForTarget, Program, Stmt, StringPart, UnaryOp};
use veyxon_tensor::Dtype as TensorDtype;

use crate::ir::{
    BlockId, FuncId, IrBasicBlock, IrBinOp, IrConst, IrElemType, IrFunction, IrInst, IrInstKind,
    IrInterpPart, IrMapKeyType, IrParam, IrProgram, IrTerminator, IrType, IrUnaryOp, IrVarInfo,
    ValueId, VarId,
};

struct FuncSignature {
    id: FuncId,
    params: Vec<IrType>,
    return_type: IrType,
}

#[derive(Clone)]
struct LocalVar {
    id: VarId,
    ty: IrType,
    mutable: bool,
}

struct FuncBuilder {
    file: String,
    id: FuncId,
    name: String,
    params: Vec<IrParam>,
    return_type: IrType,
    vars: Vec<IrVarInfo>,
    blocks: Vec<IrBasicBlock>,
    current_block: BlockId,
    next_value: u32,
    scopes: Vec<HashMap<String, LocalVar>>,
    loop_stack: Vec<(BlockId, BlockId)>,
    func_sigs: HashMap<String, FuncSignature>,
    diagnostics: Vec<Diagnostic>,
    span: Span,
}

impl FuncBuilder {
    fn new(
        file: String,
        id: FuncId,
        name: String,
        return_type: IrType,
        func_sigs: HashMap<String, FuncSignature>,
        span: Span,
    ) -> Self {
        let entry = BlockId(0);
        let entry_bb = IrBasicBlock {
            id: entry,
            label: "entry".to_string(),
            insts: Vec::new(),
            terminator: None,
        };
        Self {
            file,
            id,
            name,
            params: Vec::new(),
            return_type,
            vars: Vec::new(),
            blocks: vec![entry_bb],
            current_block: entry,
            next_value: 0,
            scopes: vec![HashMap::new()],
            loop_stack: Vec::new(),
            func_sigs,
            diagnostics: Vec::new(),
            span,
        }
    }

    fn err(
        &mut self,
        code: &'static str,
        span: Span,
        msg: impl Into<String>,
        hint: impl Into<String>,
    ) {
        self.diagnostics
            .push(Diagnostic::error(code, &self.file, span, msg, hint));
    }

    fn new_value(&mut self) -> ValueId {
        let id = ValueId(self.next_value);
        self.next_value += 1;
        id
    }

    fn new_var(&mut self, name: String, mutable: bool, ty: IrType, span: Span) -> VarId {
        let id = VarId(self.vars.len() as u32);
        self.vars.push(IrVarInfo {
            id,
            name,
            mutable,
            ty,
            span,
        });
        id
    }

    fn new_block(&mut self, label: impl Into<String>) -> BlockId {
        let id = BlockId(self.blocks.len() as u32);
        self.blocks.push(IrBasicBlock {
            id,
            label: label.into(),
            insts: Vec::new(),
            terminator: None,
        });
        id
    }

    fn switch_to(&mut self, bb: BlockId) {
        self.current_block = bb;
    }

    fn is_terminated(&self) -> bool {
        self.blocks[self.current_block.0 as usize]
            .terminator
            .is_some()
    }

    fn emit(&mut self, kind: IrInstKind, span: Span) {
        let bb = &mut self.blocks[self.current_block.0 as usize];
        if bb.terminator.is_none() {
            bb.insts.push(IrInst { kind, span });
        }
    }

    fn terminate(&mut self, term: IrTerminator) {
        let bb = &mut self.blocks[self.current_block.0 as usize];
        if bb.terminator.is_none() {
            bb.terminator = Some(term);
        }
    }

    /// Jump from a fallthrough `if` branch to the shared merge block,
    /// creating that block only when some branch actually falls through.
    /// When every branch returns (or breaks/continues), no merge block is
    /// created, so no unreachable unterminated block can make `finish`
    /// report a false missing-return (`IR005`) error.
    fn jump_to_if_merge(&mut self, merge_bb: &mut Option<BlockId>, span: Span) {
        if self.is_terminated() {
            return;
        }
        let target = match *merge_bb {
            Some(bb) => bb,
            None => {
                let bb = self.new_block("if_merge");
                *merge_bb = Some(bb);
                bb
            }
        };
        self.terminate(IrTerminator::Jump { target, span });
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
        }
    }

    fn lookup_var(&self, name: &str) -> Option<LocalVar> {
        self.scopes.iter().rev().find_map(|s| s.get(name)).cloned()
    }

    fn emit_const(&mut self, val: IrConst, span: Span) -> (ValueId, IrType) {
        let ty = val.ty();
        let dest = self.new_value();
        self.emit(
            IrInstKind::Const {
                dest,
                ty,
                value: val,
            },
            span,
        );
        (dest, ty)
    }

    /// Emit a numeric `Convert` when `from` implicitly converts to `to`.
    fn convert_if_needed(
        &mut self,
        id: ValueId,
        from: IrType,
        to: IrType,
        span: Span,
    ) -> (ValueId, IrType) {
        if from == to || !from.can_convert_to(to) {
            return (id, from);
        }
        // Nested-list element conversion is handled by expected-type
        // lowering of the literal itself, not by a scalar Convert.
        if matches!(from, IrType::List(_)) {
            return (id, from);
        }
        let dest = self.new_value();
        self.emit(
            IrInstKind::Convert {
                dest,
                src: id,
                from,
                to,
            },
            span,
        );
        (dest, to)
    }

    /// Best-effort static type of an expression without emitting code.
    /// Used to pick a unified element type before lowering list literals
    /// so nested/mixed numeric elements convert correctly.
    fn peek_type(&self, expr: &Expr) -> Option<IrType> {
        match expr {
            Expr::Int { value, .. } => match value.parse::<i64>() {
                Ok(n) if i32::try_from(n).is_ok() => Some(IrType::I32),
                Ok(_) => Some(IrType::I64),
                Err(_) => None,
            },
            Expr::Field { .. } | Expr::ErrorValue { .. } | Expr::IsError { .. } => None,
            Expr::Float { .. } => Some(IrType::F64),
            Expr::Bool { .. } => Some(IrType::Bool),
            Expr::String { .. } | Expr::InterpolatedString { .. } => Some(IrType::String),
            Expr::Ident { name, .. } => self.lookup_var(name).map(|v| v.ty),
            Expr::List { elements, .. } => {
                if elements.is_empty() {
                    return None;
                }
                let mut unified = self.peek_type(&elements[0])?;
                for e in &elements[1..] {
                    let ty = self.peek_type(e)?;
                    unified = unify_ir_types(unified, ty)?;
                }
                IrElemType::from_ir_type(unified).map(IrType::List)
            }
            Expr::Index { target, .. } => match self.peek_type(target)? {
                IrType::List(elem) => Some(elem.to_ir_type()),
                _ => None,
            },
            Expr::Unary { op, expr, .. } => match op {
                UnaryOp::Not => Some(IrType::Bool),
                UnaryOp::Neg => self.peek_type(expr),
            },
            Expr::Binary {
                left, op, right, ..
            } => match op {
                BinOp::Eq
                | BinOp::NotEq
                | BinOp::Lt
                | BinOp::LtEq
                | BinOp::Gt
                | BinOp::GtEq
                | BinOp::And
                | BinOp::Or => Some(IrType::Bool),
                BinOp::Add
                    if self.peek_type(left) == Some(IrType::String)
                        && self.peek_type(right) == Some(IrType::String) =>
                {
                    Some(IrType::String)
                }
                _ => self.peek_type(left)?.promoted(self.peek_type(right)?),
            },
            Expr::Call { callee, args, .. } => {
                if let Some((_, _)) = callee.split_once('.') {
                    let sig = lookup_signature(callee)?;
                    return match sig.ret {
                        Some(StdType::I32) => Some(IrType::I32),
                        Some(StdType::F64) => Some(IrType::F64),
                        Some(StdType::String) => Some(IrType::String),
                        Some(StdType::Bool) => Some(IrType::Bool),
                        Some(StdType::Unit) => Some(IrType::Unit),
                        Some(StdType::ListElem) => match self.peek_type(args.first()?)? {
                            IrType::List(el) => Some(el.to_ir_type()),
                            _ => None,
                        },
                        Some(StdType::MapVal) => match self.peek_type(args.first()?)? {
                            IrType::Map(_, v) => Some(v.to_ir_type()),
                            _ => None,
                        },
                        Some(StdType::StringMap) => Some(IrType::Map(
                            crate::ir::IrMapKeyType::String,
                            IrElemType::String,
                        )),
                        None => {
                            let a = self.peek_type(args.first()?)?;
                            match args.get(1) {
                                Some(b) => a.promoted(self.peek_type(b)?),
                                None => Some(a),
                            }
                        }
                        _ => None,
                    };
                }
                self.func_sigs.get(callee).map(|s| s.return_type)
            }
        }
    }

    fn lower_stmts(&mut self, stmts: &[Stmt]) {
        for stmt in stmts {
            if self.is_terminated() {
                break;
            }
            self.lower_stmt(stmt);
        }
    }

    fn lower_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Use { .. }
            | Stmt::UseStd { .. }
            | Stmt::Function { .. }
            | Stmt::StructDecl { .. }
            | Stmt::FieldAssign { .. }
            | Stmt::Import { .. } => {}
            Stmt::VarDecl {
                mutable,
                name,
                ty,
                value,
                span,
            } => {
                // Handle contextual tensor constructors when annotated with `Tensor<dtype>`.
                if let (
                    Some(ann),
                    Expr::Call {
                        callee,
                        args,
                        span: call_span,
                    },
                ) = (ty.as_ref(), value)
                {
                    if matches!(
                        callee.as_str(),
                        "tensor.zeros" | "tensor.ones" | "tensor.full" | "tensor.from_list"
                    ) {
                        let Some(IrType::Tensor(dtype)) = type_from_annotation(ann) else {
                            self.err(
                                "IR001",
                                ann.span,
                                format!(
                                    "Unsupported tensor type '{}' for IR lowering.",
                                    ann.display_name()
                                ),
                                "Use Tensor<i32>, Tensor<f32>, or Tensor<f64>.",
                            );
                            return;
                        };
                        let mut arg_ids = Vec::with_capacity(args.len());
                        let mut arg_tys = Vec::with_capacity(args.len());
                        let mut args_ok = true;
                        for a in args {
                            match self.lower_expr(a) {
                                Some((id, t)) => {
                                    arg_ids.push(id);
                                    arg_tys.push(t);
                                }
                                None => {
                                    args_ok = false;
                                    break;
                                }
                            }
                        }
                        if !args_ok {
                            return;
                        }
                        let Some((module, tfunc)) = callee.split_once('.') else {
                            return;
                        };
                        let dest = self.new_value();
                        let var_ty = IrType::Tensor(dtype);
                        self.emit(
                            IrInstKind::StdCall {
                                dest,
                                module: module.to_string(),
                                func: tfunc.to_string(),
                                args: arg_ids,
                                arg_types: arg_tys,
                                mut_var: None,
                                ty: var_ty,
                            },
                            *call_span,
                        );
                        let var = self.new_var(name.clone(), *mutable, var_ty, *span);
                        self.emit(
                            IrInstKind::DeclVar {
                                var,
                                name: name.clone(),
                                mutable: *mutable,
                                ty: var_ty,
                                init: dest,
                            },
                            *span,
                        );
                        self.scopes.last_mut().unwrap().insert(
                            name.clone(),
                            LocalVar {
                                id: var,
                                ty: var_ty,
                                mutable: *mutable,
                            },
                        );
                        return;
                    }
                }

                // Handle empty `map.new()` directly when annotated with `Map<K, V>`.
                if let (
                    Some(ann),
                    Expr::Call {
                        callee,
                        args,
                        span: call_span,
                    },
                ) = (ty.as_ref(), value)
                {
                    if callee == "map.new" && args.is_empty() {
                        let Some(IrType::Map(key_ty, val_ty)) = type_from_annotation(ann) else {
                            self.err(
                                "IR001",
                                ann.span,
                                format!(
                                    "Unsupported map type '{}' for IR lowering.",
                                    ann.display_name()
                                ),
                                "Use Map<K, V> where K is i32/i64/String/Bool and V is a scalar or List<T>.",
                            );
                            return;
                        };
                        let val_id = self.new_value();
                        self.emit(
                            IrInstKind::MakeMap {
                                dest: val_id,
                                key_ty,
                                val_ty,
                            },
                            *call_span,
                        );
                        let var_ty = IrType::Map(key_ty, val_ty);
                        let var = self.new_var(name.clone(), *mutable, var_ty, *span);
                        self.emit(
                            IrInstKind::DeclVar {
                                var,
                                name: name.clone(),
                                mutable: *mutable,
                                ty: var_ty,
                                init: val_id,
                            },
                            *span,
                        );
                        self.scopes.last_mut().unwrap().insert(
                            name.clone(),
                            LocalVar {
                                id: var,
                                ty: var_ty,
                                mutable: *mutable,
                            },
                        );
                        return;
                    }
                }

                // Handle empty list literal `x: List<T> = []` directly when annotated.
                if let (
                    Some(ann),
                    Expr::List {
                        elements,
                        span: list_span,
                    },
                ) = (ty.as_ref(), value)
                {
                    if elements.is_empty() {
                        let Some(IrType::List(elem_ty)) = type_from_annotation(ann) else {
                            self.err(
                                "IR001",
                                ann.span,
                                format!(
                                    "Unsupported empty list type '{}' for IR lowering.",
                                    ann.display_name()
                                ),
                                "Use List<T> where T is a scalar or nested List<T>.",
                            );
                            return;
                        };
                        let val_id = self.new_value();
                        self.emit(
                            IrInstKind::MakeList {
                                dest: val_id,
                                elem_ty,
                                elements: Vec::new(),
                            },
                            *list_span,
                        );
                        let var_ty = IrType::List(elem_ty);
                        let var = self.new_var(name.clone(), *mutable, var_ty, *span);
                        self.emit(
                            IrInstKind::DeclVar {
                                var,
                                name: name.clone(),
                                mutable: *mutable,
                                ty: var_ty,
                                init: val_id,
                            },
                            *span,
                        );
                        self.scopes.last_mut().unwrap().insert(
                            name.clone(),
                            LocalVar {
                                id: var,
                                ty: var_ty,
                                mutable: *mutable,
                            },
                        );
                        return;
                    }
                }

                let expected_ty = ty.as_ref().and_then(type_from_annotation);
                let Some((val_id, val_ty)) = self.lower_expr_expected(value, expected_ty) else {
                    return;
                };
                let (val_id, val_ty) = match expected_ty {
                    Some(exp) => self.convert_if_needed(val_id, val_ty, exp, *span),
                    None => (val_id, val_ty),
                };
                if *mutable {
                    let var_ty = if let Some(ann) = ty {
                        match type_from_annotation(ann) {
                            Some(t) => t,
                            None => {
                                self.err(
                                    "IR001",
                                    ann.span,
                                    format!(
                                        "Unsupported type '{}' for IR lowering.",
                                        ann.display_name()
                                    ),
                                    "Supported IR types are: i32, i64, f32, f64, String, Bool, Unit, List<T>, Map<K, V>.",
                                );
                                return;
                            }
                        }
                    } else {
                        val_ty
                    };
                    let var = self.new_var(name.clone(), true, var_ty, *span);
                    self.emit(
                        IrInstKind::DeclVar {
                            var,
                            name: name.clone(),
                            mutable: true,
                            ty: var_ty,
                            init: val_id,
                        },
                        *span,
                    );
                    self.scopes.last_mut().unwrap().insert(
                        name.clone(),
                        LocalVar {
                            id: var,
                            ty: var_ty,
                            mutable: true,
                        },
                    );
                } else if ty.is_none() {
                    if let Some(existing) = self.lookup_var(name) {
                        if existing.mutable {
                            let (val_id, _) =
                                self.convert_if_needed(val_id, val_ty, existing.ty, *span);
                            self.emit(
                                IrInstKind::StoreVar {
                                    var: existing.id,
                                    value: val_id,
                                },
                                *span,
                            );
                            return;
                        }
                    }
                    let var = self.new_var(name.clone(), false, val_ty, *span);
                    self.emit(
                        IrInstKind::DeclVar {
                            var,
                            name: name.clone(),
                            mutable: false,
                            ty: val_ty,
                            init: val_id,
                        },
                        *span,
                    );
                    self.scopes.last_mut().unwrap().insert(
                        name.clone(),
                        LocalVar {
                            id: var,
                            ty: val_ty,
                            mutable: false,
                        },
                    );
                } else {
                    let ann = ty.as_ref().unwrap();
                    let Some(var_ty) = type_from_annotation(ann) else {
                        self.err(
                            "IR001",
                            ann.span,
                            format!("Unsupported type '{}' for IR lowering.", ann.display_name()),
                            "Supported IR types are: i32, i64, f32, f64, String, Bool, Unit, List<T>, Map<K, V>.",
                        );
                        return;
                    };
                    let var = self.new_var(name.clone(), false, var_ty, *span);
                    self.emit(
                        IrInstKind::DeclVar {
                            var,
                            name: name.clone(),
                            mutable: false,
                            ty: var_ty,
                            init: val_id,
                        },
                        *span,
                    );
                    self.scopes.last_mut().unwrap().insert(
                        name.clone(),
                        LocalVar {
                            id: var,
                            ty: var_ty,
                            mutable: false,
                        },
                    );
                }
            }
            Stmt::IndexAssign {
                target,
                index,
                value,
                span,
            } => {
                let Some(var) = self.lookup_var(target) else {
                    self.err(
                        "IR003",
                        *span,
                        format!("Undefined list variable '{}' during IR lowering.", target),
                        "Declare the list variable before assigning to an index.",
                    );
                    return;
                };
                let IrType::List(elem_ty) = var.ty else {
                    self.err(
                        "IR001",
                        *span,
                        format!("Cannot index-assign to non-List variable '{}'.", target),
                        "Target must be a mutable List<T>.",
                    );
                    return;
                };
                let Some((idx_id, _)) = self.lower_expr(index) else {
                    return;
                };
                let Some((val_id, val_ty)) =
                    self.lower_expr_expected(value, Some(elem_ty.to_ir_type()))
                else {
                    return;
                };
                let (val_id, _) =
                    self.convert_if_needed(val_id, val_ty, elem_ty.to_ir_type(), *span);
                self.emit(
                    IrInstKind::IndexSet {
                        var: var.id,
                        index: idx_id,
                        value: val_id,
                        elem_ty,
                    },
                    *span,
                );
            }
            Stmt::Show { value, span } => {
                if let Some((val_id, _)) = self.lower_expr(value) {
                    self.emit(IrInstKind::Show { value: val_id }, *span);
                }
            }
            Stmt::If {
                condition,
                then_body,
                else_ifs,
                else_body,
                span,
            } => {
                let Some((cond_id, _)) = self.lower_expr(condition) else {
                    return;
                };
                let then_bb = self.new_block("if_then");
                let mut next_else_bb = self.new_block("if_else");
                let mut merge_bb: Option<BlockId> = None;

                self.terminate(IrTerminator::Branch {
                    cond: cond_id,
                    then_bb,
                    else_bb: next_else_bb,
                    span: *span,
                });

                self.switch_to(then_bb);
                self.push_scope();
                self.lower_stmts(then_body);
                self.pop_scope();
                self.jump_to_if_merge(&mut merge_bb, *span);

                for (idx, (elif_cond, elif_body)) in else_ifs.iter().enumerate() {
                    self.switch_to(next_else_bb);
                    let Some((elif_cond_id, _)) = self.lower_expr(elif_cond) else {
                        return;
                    };
                    let elif_then_bb = self.new_block(format!("elif_then_{}", idx));
                    let after_elif_bb = self.new_block(format!("elif_else_{}", idx));
                    self.terminate(IrTerminator::Branch {
                        cond: elif_cond_id,
                        then_bb: elif_then_bb,
                        else_bb: after_elif_bb,
                        span: *span,
                    });

                    self.switch_to(elif_then_bb);
                    self.push_scope();
                    self.lower_stmts(elif_body);
                    self.pop_scope();
                    self.jump_to_if_merge(&mut merge_bb, *span);
                    next_else_bb = after_elif_bb;
                }

                self.switch_to(next_else_bb);
                if let Some(body) = else_body {
                    self.push_scope();
                    self.lower_stmts(body);
                    self.pop_scope();
                }
                self.jump_to_if_merge(&mut merge_bb, *span);

                // No merge block means every branch terminated (return /
                // break / continue); stay on the terminated final branch
                // block so following statements are unreachable, as in
                // the interpreter.
                if let Some(merge_bb) = merge_bb {
                    self.switch_to(merge_bb);
                }
            }
            Stmt::Repeat { count, body, span } => {
                let Some((count_id, _)) = self.lower_expr(count) else {
                    return;
                };
                let (zero_id, _) = self.emit_const(IrConst::I32(0), *span);
                let idx_var = self.new_var("__repeat_idx".to_string(), true, IrType::I32, *span);
                self.emit(
                    IrInstKind::DeclVar {
                        var: idx_var,
                        name: "__repeat_idx".to_string(),
                        mutable: true,
                        ty: IrType::I32,
                        init: zero_id,
                    },
                    *span,
                );

                let cond_bb = self.new_block("repeat_cond");
                let body_bb = self.new_block("repeat_body");
                let step_bb = self.new_block("repeat_step");
                let after_bb = self.new_block("repeat_after");

                self.terminate(IrTerminator::Jump {
                    target: cond_bb,
                    span: *span,
                });

                self.switch_to(cond_bb);
                let cur_idx = self.new_value();
                self.emit(
                    IrInstKind::LoadVar {
                        dest: cur_idx,
                        var: idx_var,
                        ty: IrType::I32,
                    },
                    *span,
                );
                let cond_val = self.new_value();
                self.emit(
                    IrInstKind::Binary {
                        dest: cond_val,
                        op: IrBinOp::Lt,
                        left: cur_idx,
                        right: count_id,
                        ty: IrType::Bool,
                    },
                    *span,
                );
                self.terminate(IrTerminator::Branch {
                    cond: cond_val,
                    then_bb: body_bb,
                    else_bb: after_bb,
                    span: *span,
                });

                self.switch_to(body_bb);
                self.push_scope();
                self.loop_stack.push((step_bb, after_bb));
                self.lower_stmts(body);
                self.loop_stack.pop();
                self.pop_scope();
                if !self.is_terminated() {
                    self.terminate(IrTerminator::Jump {
                        target: step_bb,
                        span: *span,
                    });
                }

                self.switch_to(step_bb);
                let step_idx = self.new_value();
                self.emit(
                    IrInstKind::LoadVar {
                        dest: step_idx,
                        var: idx_var,
                        ty: IrType::I32,
                    },
                    *span,
                );
                let (one_id, _) = self.emit_const(IrConst::I32(1), *span);
                let next_idx = self.new_value();
                self.emit(
                    IrInstKind::Binary {
                        dest: next_idx,
                        op: IrBinOp::Add,
                        left: step_idx,
                        right: one_id,
                        ty: IrType::I32,
                    },
                    *span,
                );
                self.emit(
                    IrInstKind::StoreVar {
                        var: idx_var,
                        value: next_idx,
                    },
                    *span,
                );
                self.terminate(IrTerminator::Jump {
                    target: cond_bb,
                    span: *span,
                });

                self.switch_to(after_bb);
            }
            Stmt::While {
                condition,
                body,
                span,
            } => {
                let cond_bb = self.new_block("while_cond");
                let body_bb = self.new_block("while_body");
                let after_bb = self.new_block("while_after");

                self.terminate(IrTerminator::Jump {
                    target: cond_bb,
                    span: *span,
                });

                self.switch_to(cond_bb);
                let Some((cond_id, _)) = self.lower_expr(condition) else {
                    return;
                };
                self.terminate(IrTerminator::Branch {
                    cond: cond_id,
                    then_bb: body_bb,
                    else_bb: after_bb,
                    span: *span,
                });

                self.switch_to(body_bb);
                self.push_scope();
                self.loop_stack.push((cond_bb, after_bb));
                self.lower_stmts(body);
                self.loop_stack.pop();
                self.pop_scope();
                if !self.is_terminated() {
                    self.terminate(IrTerminator::Jump {
                        target: cond_bb,
                        span: *span,
                    });
                }

                self.switch_to(after_bb);
            }
            Stmt::For {
                var_name,
                iter,
                body,
                span,
            } => match iter {
                ForTarget::Expr(list_expr) => {
                    let Some((list_id, list_ty)) = self.lower_expr(list_expr) else {
                        return;
                    };
                    let IrType::List(elem_ty) = list_ty else {
                        self.err(
                            "IR001",
                            *span,
                            format!("Cannot lower 'for' loop over non-List type '{}'.", list_ty),
                            "Iterate over a List<T> or integer range.",
                        );
                        return;
                    };
                    let list_len = self.new_value();
                    self.emit(
                        IrInstKind::ListLen {
                            dest: list_len,
                            list: list_id,
                        },
                        *span,
                    );
                    let list_var = self.new_var("__for_list".to_string(), false, list_ty, *span);
                    self.emit(
                        IrInstKind::DeclVar {
                            var: list_var,
                            name: "__for_list".to_string(),
                            mutable: false,
                            ty: list_ty,
                            init: list_id,
                        },
                        *span,
                    );
                    let (zero_id, _) = self.emit_const(IrConst::I32(0), *span);
                    let idx_var = self.new_var("__for_idx".to_string(), true, IrType::I32, *span);
                    self.emit(
                        IrInstKind::DeclVar {
                            var: idx_var,
                            name: "__for_idx".to_string(),
                            mutable: true,
                            ty: IrType::I32,
                            init: zero_id,
                        },
                        *span,
                    );

                    let cond_bb = self.new_block("for_cond");
                    let body_bb = self.new_block("for_body");
                    let step_bb = self.new_block("for_step");
                    let after_bb = self.new_block("for_after");

                    self.terminate(IrTerminator::Jump {
                        target: cond_bb,
                        span: *span,
                    });

                    self.switch_to(cond_bb);
                    let cur_idx = self.new_value();
                    self.emit(
                        IrInstKind::LoadVar {
                            dest: cur_idx,
                            var: idx_var,
                            ty: IrType::I32,
                        },
                        *span,
                    );
                    let cond_val = self.new_value();
                    self.emit(
                        IrInstKind::Binary {
                            dest: cond_val,
                            op: IrBinOp::Lt,
                            left: cur_idx,
                            right: list_len,
                            ty: IrType::Bool,
                        },
                        *span,
                    );
                    self.terminate(IrTerminator::Branch {
                        cond: cond_val,
                        then_bb: body_bb,
                        else_bb: after_bb,
                        span: *span,
                    });

                    self.switch_to(body_bb);
                    self.push_scope();
                    let loaded_list = self.new_value();
                    self.emit(
                        IrInstKind::LoadVar {
                            dest: loaded_list,
                            var: list_var,
                            ty: list_ty,
                        },
                        *span,
                    );
                    let body_idx = self.new_value();
                    self.emit(
                        IrInstKind::LoadVar {
                            dest: body_idx,
                            var: idx_var,
                            ty: IrType::I32,
                        },
                        *span,
                    );
                    let item_val = self.new_value();
                    self.emit(
                        IrInstKind::IndexGet {
                            dest: item_val,
                            list: loaded_list,
                            index: body_idx,
                            elem_ty,
                        },
                        *span,
                    );
                    let elem_ir_ty = elem_ty.to_ir_type();
                    let loop_var = self.new_var(var_name.clone(), false, elem_ir_ty, *span);
                    self.emit(
                        IrInstKind::DeclVar {
                            var: loop_var,
                            name: var_name.clone(),
                            mutable: false,
                            ty: elem_ir_ty,
                            init: item_val,
                        },
                        *span,
                    );
                    self.scopes.last_mut().unwrap().insert(
                        var_name.clone(),
                        LocalVar {
                            id: loop_var,
                            ty: elem_ir_ty,
                            mutable: false,
                        },
                    );
                    self.loop_stack.push((step_bb, after_bb));
                    self.lower_stmts(body);
                    self.loop_stack.pop();
                    self.pop_scope();
                    if !self.is_terminated() {
                        self.terminate(IrTerminator::Jump {
                            target: step_bb,
                            span: *span,
                        });
                    }

                    self.switch_to(step_bb);
                    let step_idx = self.new_value();
                    self.emit(
                        IrInstKind::LoadVar {
                            dest: step_idx,
                            var: idx_var,
                            ty: IrType::I32,
                        },
                        *span,
                    );
                    let (one_id, _) = self.emit_const(IrConst::I32(1), *span);
                    let next_idx = self.new_value();
                    self.emit(
                        IrInstKind::Binary {
                            dest: next_idx,
                            op: IrBinOp::Add,
                            left: step_idx,
                            right: one_id,
                            ty: IrType::I32,
                        },
                        *span,
                    );
                    self.emit(
                        IrInstKind::StoreVar {
                            var: idx_var,
                            value: next_idx,
                        },
                        *span,
                    );
                    self.terminate(IrTerminator::Jump {
                        target: cond_bb,
                        span: *span,
                    });

                    self.switch_to(after_bb);
                }
                ForTarget::Range {
                    start,
                    end,
                    inclusive,
                } => {
                    let Some((start_id, start_ty)) = self.lower_expr(start) else {
                        return;
                    };
                    let Some((end_id, end_ty)) = self.lower_expr(end) else {
                        return;
                    };
                    let range_ty = if start_ty == IrType::I64 || end_ty == IrType::I64 {
                        IrType::I64
                    } else {
                        IrType::I32
                    };
                    let (start_id, _) = self.convert_if_needed(start_id, start_ty, range_ty, *span);
                    let (end_id, _) = self.convert_if_needed(end_id, end_ty, range_ty, *span);
                    let cur_var = self.new_var("__range_cur".to_string(), true, range_ty, *span);
                    self.emit(
                        IrInstKind::DeclVar {
                            var: cur_var,
                            name: "__range_cur".to_string(),
                            mutable: true,
                            ty: range_ty,
                            init: start_id,
                        },
                        *span,
                    );

                    let cond_bb = self.new_block("range_cond");
                    let body_bb = self.new_block("range_body");
                    let step_bb = self.new_block("range_step");
                    let inc_bb = self.new_block("range_inc");
                    let after_bb = self.new_block("range_after");

                    self.terminate(IrTerminator::Jump {
                        target: cond_bb,
                        span: *span,
                    });

                    self.switch_to(cond_bb);
                    let cur_val = self.new_value();
                    self.emit(
                        IrInstKind::LoadVar {
                            dest: cur_val,
                            var: cur_var,
                            ty: range_ty,
                        },
                        *span,
                    );
                    let cond_val = self.new_value();
                    self.emit(
                        IrInstKind::Binary {
                            dest: cond_val,
                            op: if *inclusive {
                                IrBinOp::LtEq
                            } else {
                                IrBinOp::Lt
                            },
                            left: cur_val,
                            right: end_id,
                            ty: IrType::Bool,
                        },
                        *span,
                    );
                    self.terminate(IrTerminator::Branch {
                        cond: cond_val,
                        then_bb: body_bb,
                        else_bb: after_bb,
                        span: *span,
                    });

                    self.switch_to(body_bb);
                    self.push_scope();
                    let iter_val = self.new_value();
                    self.emit(
                        IrInstKind::LoadVar {
                            dest: iter_val,
                            var: cur_var,
                            ty: range_ty,
                        },
                        *span,
                    );
                    let loop_var = self.new_var(var_name.clone(), false, range_ty, *span);
                    self.emit(
                        IrInstKind::DeclVar {
                            var: loop_var,
                            name: var_name.clone(),
                            mutable: false,
                            ty: range_ty,
                            init: iter_val,
                        },
                        *span,
                    );
                    self.scopes.last_mut().unwrap().insert(
                        var_name.clone(),
                        LocalVar {
                            id: loop_var,
                            ty: range_ty,
                            mutable: false,
                        },
                    );
                    self.loop_stack.push((step_bb, after_bb));
                    self.lower_stmts(body);
                    self.loop_stack.pop();
                    self.pop_scope();
                    if !self.is_terminated() {
                        self.terminate(IrTerminator::Jump {
                            target: step_bb,
                            span: *span,
                        });
                    }

                    // Overflow-safe step: only increment if cur < end_id
                    self.switch_to(step_bb);
                    let step_cur = self.new_value();
                    self.emit(
                        IrInstKind::LoadVar {
                            dest: step_cur,
                            var: cur_var,
                            ty: range_ty,
                        },
                        *span,
                    );
                    let can_inc = self.new_value();
                    self.emit(
                        IrInstKind::Binary {
                            dest: can_inc,
                            op: IrBinOp::Lt,
                            left: step_cur,
                            right: end_id,
                            ty: IrType::Bool,
                        },
                        *span,
                    );
                    self.terminate(IrTerminator::Branch {
                        cond: can_inc,
                        then_bb: inc_bb,
                        else_bb: after_bb,
                        span: *span,
                    });

                    self.switch_to(inc_bb);
                    let (one_id, _) = self.emit_const(
                        if range_ty == IrType::I64 {
                            IrConst::I64(1)
                        } else {
                            IrConst::I32(1)
                        },
                        *span,
                    );
                    let next_cur = self.new_value();
                    self.emit(
                        IrInstKind::Binary {
                            dest: next_cur,
                            op: IrBinOp::Add,
                            left: step_cur,
                            right: one_id,
                            ty: range_ty,
                        },
                        *span,
                    );
                    self.emit(
                        IrInstKind::StoreVar {
                            var: cur_var,
                            value: next_cur,
                        },
                        *span,
                    );
                    self.terminate(IrTerminator::Jump {
                        target: cond_bb,
                        span: *span,
                    });

                    self.switch_to(after_bb);
                }
            },
            Stmt::Break { span } => {
                if let Some(&(_, break_bb)) = self.loop_stack.last() {
                    self.terminate(IrTerminator::Jump {
                        target: break_bb,
                        span: *span,
                    });
                } else {
                    self.err(
                        "IR006",
                        *span,
                        "'break' used outside of a loop during IR lowering.",
                        "Place 'break' inside a 'while', 'for', or 'repeat' loop.",
                    );
                }
            }
            Stmt::Continue { span } => {
                if let Some(&(cont_bb, _)) = self.loop_stack.last() {
                    self.terminate(IrTerminator::Jump {
                        target: cont_bb,
                        span: *span,
                    });
                } else {
                    self.err(
                        "IR006",
                        *span,
                        "'continue' used outside of a loop during IR lowering.",
                        "Place 'continue' inside a 'while', 'for', or 'repeat' loop.",
                    );
                }
            }
            Stmt::Return { value, span } => {
                let ret_val = match value {
                    Some(expr) => match self.lower_expr_expected(expr, Some(self.return_type)) {
                        Some((v, v_ty)) => {
                            let (v, _) = self.convert_if_needed(v, v_ty, self.return_type, *span);
                            Some(v)
                        }
                        None => return,
                    },
                    None => None,
                };
                self.terminate(IrTerminator::Return {
                    value: ret_val,
                    span: *span,
                });
            }
            Stmt::Expr { expr, .. } => {
                let _ = self.lower_expr(expr);
            }
        }
    }

    /// Lower with an expected type context: empty/nested list literals
    /// take their element type from the expectation.
    fn lower_expr_expected(
        &mut self,
        expr: &Expr,
        expected: Option<IrType>,
    ) -> Option<(ValueId, IrType)> {
        if let (Some(IrType::List(elem_ty)), Expr::List { elements, span }) = (expected, expr) {
            let elem_ir_ty = elem_ty.to_ir_type();
            let mut elem_ids = Vec::with_capacity(elements.len());
            for elem in elements {
                let (id, ty) = self.lower_expr_expected(elem, Some(elem_ir_ty))?;
                let (id, _) = self.convert_if_needed(id, ty, elem_ir_ty, *span);
                elem_ids.push(id);
            }
            let dest = self.new_value();
            self.emit(
                IrInstKind::MakeList {
                    dest,
                    elem_ty,
                    elements: elem_ids,
                },
                *span,
            );
            return Some((dest, IrType::List(elem_ty)));
        }
        self.lower_expr(expr)
    }

    fn lower_expr(&mut self, expr: &Expr) -> Option<(ValueId, IrType)> {
        match expr {
            // Desugared away at parse time (v1.2); never reaches IR.
            Expr::Field { .. } | Expr::ErrorValue { .. } | Expr::IsError { .. } => None,
            Expr::Int { value, span } => {
                let n = match value.parse::<i64>() {
                    Ok(v) => v,
                    Err(_) => {
                        self.err(
                            "IR002",
                            *span,
                            format!("Integer literal '{}' is out of i64 range.", value),
                            "Use a signed 64-bit integer.",
                        );
                        return None;
                    }
                };
                match i32::try_from(n) {
                    Ok(v) => Some(self.emit_const(IrConst::I32(v), *span)),
                    Err(_) => Some(self.emit_const(IrConst::I64(n), *span)),
                }
            }
            Expr::Float { value, span } => {
                let n = match value.parse::<f64>() {
                    Ok(v) => v,
                    Err(_) => {
                        self.err(
                            "IR002",
                            *span,
                            format!("Invalid decimal literal '{}'.", value),
                            "Check the decimal number format.",
                        );
                        return None;
                    }
                };
                Some(self.emit_const(IrConst::F64(n), *span))
            }
            Expr::Bool { value, span } => Some(self.emit_const(IrConst::Bool(*value), *span)),
            Expr::List { elements, span } => {
                if elements.is_empty() {
                    self.err(
                        "IR001",
                        *span,
                        "Cannot lower untyped empty list '[]' to typed IR.",
                        "Bind empty lists to an explicitly typed variable, e.g.: nums: List<i32> = []",
                    );
                    return None;
                }
                // Unified element type first (numeric promotion, nested
                // lists), so elements lower with the right expectation.
                let mut unified: Option<IrType> = None;
                for elem in elements {
                    if let Some(ty) = self.peek_type(elem) {
                        unified = Some(match unified {
                            None => ty,
                            Some(u) => unify_ir_types(u, ty).unwrap_or(u),
                        });
                    }
                }
                let mut elem_ids = Vec::with_capacity(elements.len());
                let mut first_elem_ty = None;
                for elem in elements {
                    let (id, ty) = self.lower_expr_expected(elem, unified)?;
                    let (id, ty) = match unified {
                        Some(u) => self.convert_if_needed(id, ty, u, *span),
                        None => (id, ty),
                    };
                    if first_elem_ty.is_none() {
                        first_elem_ty = IrElemType::from_ir_type(ty);
                    }
                    elem_ids.push(id);
                }
                let Some(elem_ty) = first_elem_ty else {
                    self.err(
                        "IR001",
                        *span,
                        "Unsupported list element type for IR lowering.",
                        "List elements must be i32, i64, f32, f64, String, Bool, or a nested List<T>.",
                    );
                    return None;
                };
                let dest = self.new_value();
                self.emit(
                    IrInstKind::MakeList {
                        dest,
                        elem_ty,
                        elements: elem_ids,
                    },
                    *span,
                );
                Some((dest, IrType::List(elem_ty)))
            }
            Expr::Index {
                target,
                index,
                span,
            } => {
                let (list_id, list_ty) = self.lower_expr(target)?;
                let (idx_id, _) = self.lower_expr(index)?;
                let IrType::List(elem_ty) = list_ty else {
                    self.err(
                        "IR001",
                        *span,
                        format!("Cannot lower index into non-List type '{}'.", list_ty),
                        "Indexing is only supported on List<T>.",
                    );
                    return None;
                };
                let dest = self.new_value();
                self.emit(
                    IrInstKind::IndexGet {
                        dest,
                        list: list_id,
                        index: idx_id,
                        elem_ty,
                    },
                    *span,
                );
                Some((dest, elem_ty.to_ir_type()))
            }
            Expr::String { value, span } => {
                Some(self.emit_const(IrConst::String(value.clone()), *span))
            }
            Expr::InterpolatedString { parts, span } => {
                let mut ir_parts = Vec::with_capacity(parts.len());
                for part in parts {
                    match part {
                        StringPart::Text(t) => ir_parts.push(IrInterpPart::Text(t.clone())),
                        StringPart::Expr(e) => {
                            let (v, _) = self.lower_expr(e)?;
                            ir_parts.push(IrInterpPart::Value(v));
                        }
                    }
                }
                let dest = self.new_value();
                self.emit(
                    IrInstKind::Interpolate {
                        dest,
                        parts: ir_parts,
                    },
                    *span,
                );
                Some((dest, IrType::String))
            }
            Expr::Ident { name, span } => {
                let Some(var) = self.lookup_var(name) else {
                    self.err(
                        "IR003",
                        *span,
                        format!("Undefined variable '{}' during IR lowering.", name),
                        "Declare the variable before referencing it.",
                    );
                    return None;
                };
                let dest = self.new_value();
                self.emit(
                    IrInstKind::LoadVar {
                        dest,
                        var: var.id,
                        ty: var.ty,
                    },
                    *span,
                );
                Some((dest, var.ty))
            }
            Expr::Unary { op, expr, span } => {
                let (operand, ty) = self.lower_expr(expr)?;
                let ir_op = match op {
                    UnaryOp::Neg => IrUnaryOp::Neg,
                    UnaryOp::Not => IrUnaryOp::Not,
                };
                let dest = self.new_value();
                self.emit(
                    IrInstKind::Unary {
                        dest,
                        op: ir_op,
                        operand,
                        ty,
                    },
                    *span,
                );
                Some((dest, ty))
            }
            Expr::Binary {
                left,
                op: BinOp::And,
                right,
                span,
            } => self.lower_short_circuit(left, right, true, *span),
            Expr::Binary {
                left,
                op: BinOp::Or,
                right,
                span,
            } => self.lower_short_circuit(left, right, false, *span),
            Expr::Binary {
                left,
                op,
                right,
                span,
            } => {
                let (l_id, l_ty) = self.lower_expr(left)?;
                let (r_id, r_ty) = self.lower_expr(right)?;
                // Numeric promotion: convert both operands to the common type.
                let (l_id, r_id, operand_ty) = match l_ty.promoted(r_ty) {
                    Some(common) => {
                        let (l_id, _) = self.convert_if_needed(l_id, l_ty, common, *span);
                        let (r_id, _) = self.convert_if_needed(r_id, r_ty, common, *span);
                        (l_id, r_id, common)
                    }
                    None => (l_id, r_id, l_ty),
                };
                let (ir_op, out_ty) = match op {
                    BinOp::Add => (IrBinOp::Add, operand_ty),
                    BinOp::Sub => (IrBinOp::Sub, operand_ty),
                    BinOp::Mul => (IrBinOp::Mul, operand_ty),
                    BinOp::Div => (IrBinOp::Div, operand_ty),
                    BinOp::Mod => (IrBinOp::Mod, operand_ty),
                    BinOp::Eq => (IrBinOp::Eq, IrType::Bool),
                    BinOp::NotEq => (IrBinOp::NotEq, IrType::Bool),
                    BinOp::Lt => (IrBinOp::Lt, IrType::Bool),
                    BinOp::LtEq => (IrBinOp::LtEq, IrType::Bool),
                    BinOp::Gt => (IrBinOp::Gt, IrType::Bool),
                    BinOp::GtEq => (IrBinOp::GtEq, IrType::Bool),
                    BinOp::And | BinOp::Or => unreachable!(),
                };
                let dest = self.new_value();
                self.emit(
                    IrInstKind::Binary {
                        dest,
                        op: ir_op,
                        left: l_id,
                        right: r_id,
                        ty: out_ty,
                    },
                    *span,
                );
                Some((dest, out_ty))
            }
            Expr::Call { callee, args, span } => {
                // Expected argument types (user params; list/map element
                // types) so nested list literals lower with context.
                let mut expected_tys: Vec<Option<IrType>> = vec![None; args.len()];
                if let Some(sig) = self.func_sigs.get(callee) {
                    for (i, ty) in sig.params.iter().enumerate() {
                        if i < expected_tys.len() {
                            expected_tys[i] = Some(*ty);
                        }
                    }
                } else if callee == "list.push" && args.len() == 2 {
                    if let Some(IrType::List(elem)) = self.peek_type(&args[0]) {
                        expected_tys[1] = Some(elem.to_ir_type());
                    }
                } else if callee == "map.set" && args.len() == 3 {
                    if let Some(IrType::Map(k, v)) = self.peek_type(&args[0]) {
                        expected_tys[1] = Some(k.to_ir_type());
                        expected_tys[2] = Some(v.to_ir_type());
                    }
                }
                let mut arg_ids = Vec::with_capacity(args.len());
                let mut arg_tys = Vec::with_capacity(args.len());
                for (a, expected) in args.iter().zip(expected_tys.iter()) {
                    let (id, ty) = self.lower_expr_expected(a, *expected)?;
                    arg_ids.push(id);
                    arg_tys.push(ty);
                }

                if let Some((module, func)) = callee.split_once('.') {
                    let Some(sig) = lookup_signature(callee) else {
                        self.err(
                            "IR004",
                            *span,
                            format!(
                                "Unknown standard library function '{}' during IR lowering.",
                                callee
                            ),
                            "Check the standard library module and function name.",
                        );
                        return None;
                    };
                    let ret_ty = match sig.ret {
                        Some(StdType::I32) => IrType::I32,
                        Some(StdType::F64) => IrType::F64,
                        Some(StdType::String) => IrType::String,
                        Some(StdType::Bool) => IrType::Bool,
                        Some(StdType::Unit) => IrType::Unit,
                        Some(StdType::ListElem) => {
                            match arg_tys.first() {
                                Some(IrType::List(el)) => el.to_ir_type(),
                                _ => {
                                    self.err(
                                    "IR001",
                                    *span,
                                    format!("Cannot resolve List element return type for '{}'.", callee),
                                    "Ensure the list argument has a statically known List<T> type.",
                                );
                                    return None;
                                }
                            }
                        }
                        Some(StdType::MapVal) => match arg_tys.first() {
                            Some(IrType::Map(_, v)) => v.to_ir_type(),
                            _ => {
                                self.err(
                                    "IR001",
                                    *span,
                                    format!("Cannot resolve Map value return type for '{}'.", callee),
                                    "Ensure the map argument has a statically known Map<K, V> type.",
                                );
                                return None;
                            }
                        },
                        Some(StdType::ListKeys) => match arg_tys.first() {
                            Some(IrType::Map(k, _)) => IrType::List(k.to_elem_type()),
                            _ => {
                                self.err(
                                    "IR001",
                                    *span,
                                    "Cannot resolve key type for 'map.keys'.",
                                    "Ensure the map has a statically known Map<K, V> type.",
                                );
                                return None;
                            }
                        },
                        Some(StdType::ListVals) => match arg_tys.first() {
                            Some(IrType::Map(_, v)) => IrType::List(*v),
                            _ => {
                                self.err(
                                    "IR001",
                                    *span,
                                    "Cannot resolve value type for 'map.values'.",
                                    "Ensure the map has a statically known Map<K, V> type.",
                                );
                                return None;
                            }
                        },
                        Some(StdType::StringList) => IrType::List(IrElemType::String),
                        Some(StdType::StringMap) => {
                            IrType::Map(crate::ir::IrMapKeyType::String, IrElemType::String)
                        }
                        Some(StdType::I32List) => IrType::List(IrElemType::I32),
                        Some(StdType::TensorI32) => IrType::Tensor(TensorDtype::I32),
                        Some(StdType::TensorF32) => IrType::Tensor(TensorDtype::F32),
                        Some(StdType::TensorF64) => IrType::Tensor(TensorDtype::F64),
                        Some(StdType::TensorElem) => match arg_tys.first() {
                            Some(IrType::Tensor(dt)) => IrType::Tensor(*dt),
                            _ => {
                                self.err(
                                    "IR001",
                                    *span,
                                    format!("Cannot resolve tensor dtype for '{}'.", callee),
                                    "Ensure the tensor argument has a statically known Tensor<dtype> type.",
                                );
                                return None;
                            }
                        },
                        Some(StdType::TensorScalar) => match arg_tys.first() {
                            Some(IrType::Tensor(TensorDtype::I32)) => IrType::I32,
                            Some(IrType::Tensor(_)) => IrType::F64,
                            _ => {
                                self.err(
                                    "IR001",
                                    *span,
                                    format!("Cannot resolve scalar type for '{}'.", callee),
                                    "Ensure the tensor argument has a statically known Tensor<dtype> type.",
                                );
                                return None;
                            }
                        },
                        Some(StdType::EmptyMap) | Some(StdType::MapKey) => {
                            self.err(
                                "IR001",
                                *span,
                                format!("Cannot lower untyped '{}' without an explicit Map<K, V> annotation.", callee),
                                "Annotate the map variable, e.g.: var m: Map<String, i32> = map.new()",
                            );
                            return None;
                        }
                        Some(StdType::EmptyTensor) => {
                            self.err(
                                "IR001",
                                *span,
                                format!("Cannot lower tensor constructor '{}' without an explicit Tensor<dtype> annotation.", callee),
                                "Annotate the tensor variable, e.g.: x: Tensor<f32> = tensor.zeros([2, 3])",
                            );
                            return None;
                        }
                        Some(StdType::Number)
                        | Some(StdType::AnyList)
                        | Some(StdType::AnyMap)
                        | Some(StdType::AnyTensor)
                        | Some(StdType::TensorDataList) => {
                            arg_tys.first().copied().unwrap_or(IrType::F64)
                        }
                        None => match (arg_tys.first(), arg_tys.get(1)) {
                            (Some(a), Some(b)) => a.promoted(*b).unwrap_or(*a),
                            (Some(a), None) => *a,
                            _ => IrType::F64,
                        },
                    };
                    // Implicit conversions for std calls: numeric promotion
                    // for matching-arg math, element/value/key widening for
                    // list/map mutation and lookup.
                    {
                        let convert_arg =
                            |this: &mut Self,
                             idx: usize,
                             to: IrType,
                             arg_ids: &mut Vec<ValueId>,
                             arg_tys: &mut Vec<IrType>| {
                                if let (Some(id), Some(ty)) =
                                    (arg_ids.get(idx).copied(), arg_tys.get(idx).copied())
                                {
                                    let (converted, new_ty) =
                                        this.convert_if_needed(id, ty, to, *span);
                                    arg_ids[idx] = converted;
                                    arg_tys[idx] = new_ty;
                                }
                            };
                        match callee.as_str() {
                            "math.min" | "math.max" | "math.pow" => {
                                if let (Some(a), Some(b)) =
                                    (arg_tys.first().copied(), arg_tys.get(1).copied())
                                {
                                    if let Some(common) = a.promoted(b) {
                                        convert_arg(self, 0, common, &mut arg_ids, &mut arg_tys);
                                        convert_arg(self, 1, common, &mut arg_ids, &mut arg_tys);
                                    }
                                }
                            }
                            "list.push" => {
                                if let Some(IrType::List(elem)) = arg_tys.first().copied() {
                                    let to = elem.to_ir_type();
                                    // Nested-list element: re-lower is not
                                    // possible here; scalar conversion only.
                                    if !matches!(to, IrType::List(_)) {
                                        convert_arg(self, 1, to, &mut arg_ids, &mut arg_tys);
                                    }
                                }
                            }
                            "map.set" => {
                                if let Some(IrType::Map(k, v)) = arg_tys.first().copied() {
                                    convert_arg(
                                        self,
                                        1,
                                        k.to_ir_type(),
                                        &mut arg_ids,
                                        &mut arg_tys,
                                    );
                                    let to = v.to_ir_type();
                                    if !matches!(to, IrType::List(_)) {
                                        convert_arg(self, 2, to, &mut arg_ids, &mut arg_tys);
                                    }
                                }
                            }
                            "map.get" | "map.contains" | "map.remove" => {
                                if let Some(IrType::Map(k, _)) = arg_tys.first().copied() {
                                    convert_arg(
                                        self,
                                        1,
                                        k.to_ir_type(),
                                        &mut arg_ids,
                                        &mut arg_tys,
                                    );
                                }
                            }
                            _ => {}
                        }
                    }
                    let mut_var = if sig.mutates_first_arg {
                        match args.first() {
                            Some(Expr::Ident { name, .. }) => self.lookup_var(name).map(|v| v.id),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    let dest = self.new_value();
                    self.emit(
                        IrInstKind::StdCall {
                            dest,
                            module: module.to_string(),
                            func: func.to_string(),
                            args: arg_ids,
                            arg_types: arg_tys,
                            mut_var,
                            ty: ret_ty,
                        },
                        *span,
                    );
                    return Some((dest, ret_ty));
                }

                // Convert arguments to the callee's parameter types.
                let param_tys = self
                    .func_sigs
                    .get(callee)
                    .map(|s| s.params.clone())
                    .unwrap_or_default();
                for (i, (id, ty)) in arg_ids.iter_mut().zip(arg_tys.iter()).enumerate() {
                    if let Some(&param_ty) = param_tys.get(i) {
                        let (converted, _) = self.convert_if_needed(*id, *ty, param_ty, *span);
                        *id = converted;
                    }
                }
                let Some(sig) = self.func_sigs.get(callee) else {
                    self.err(
                        "IR003",
                        *span,
                        format!("Undefined function '{}' during IR lowering.", callee),
                        "Declare the function before calling it.",
                    );
                    return None;
                };
                let ret_ty = sig.return_type;
                let func_id = sig.id;
                let dest = self.new_value();
                self.emit(
                    IrInstKind::Call {
                        dest,
                        func: func_id,
                        callee: callee.clone(),
                        args: arg_ids,
                        ty: ret_ty,
                    },
                    *span,
                );
                Some((dest, ret_ty))
            }
        }
    }

    fn lower_short_circuit(
        &mut self,
        left: &Expr,
        right: &Expr,
        is_and: bool,
        span: Span,
    ) -> Option<(ValueId, IrType)> {
        let (l_id, _) = self.lower_expr(left)?;
        let default_bool = !is_and; // `and` defaults to false; `or` defaults to true
        let (init_val, _) = self.emit_const(IrConst::Bool(default_bool), span);
        let tmp_var = self.new_var("__sc".to_string(), true, IrType::Bool, span);
        self.emit(
            IrInstKind::DeclVar {
                var: tmp_var,
                name: "__sc".to_string(),
                mutable: true,
                ty: IrType::Bool,
                init: init_val,
            },
            span,
        );

        let rhs_bb = self.new_block(if is_and { "and_rhs" } else { "or_rhs" });
        let merge_bb = self.new_block(if is_and { "and_merge" } else { "or_merge" });

        if is_and {
            self.terminate(IrTerminator::Branch {
                cond: l_id,
                then_bb: rhs_bb,
                else_bb: merge_bb,
                span,
            });
        } else {
            self.terminate(IrTerminator::Branch {
                cond: l_id,
                then_bb: merge_bb,
                else_bb: rhs_bb,
                span,
            });
        }

        self.switch_to(rhs_bb);
        let (r_id, _) = self.lower_expr(right)?;
        self.emit(
            IrInstKind::StoreVar {
                var: tmp_var,
                value: r_id,
            },
            span,
        );
        self.terminate(IrTerminator::Jump {
            target: merge_bb,
            span,
        });

        self.switch_to(merge_bb);
        let dest = self.new_value();
        self.emit(
            IrInstKind::LoadVar {
                dest,
                var: tmp_var,
                ty: IrType::Bool,
            },
            span,
        );
        Some((dest, IrType::Bool))
    }

    fn finish(mut self) -> Result<IrFunction, Vec<Diagnostic>> {
        if !self.is_terminated() {
            let span = self.span;
            if self.return_type == IrType::Unit {
                self.terminate(IrTerminator::Return { value: None, span });
            } else {
                // Non-Unit function lacking a return on a fallthrough path cannot produce a valid IR return.
                self.err(
                    "IR005",
                    span,
                    format!(
                        "Function '{}' returns '{}' but does not return a value on all paths.",
                        self.name, self.return_type
                    ),
                    "Ensure every control-flow path ends with an explicit 'return'.",
                );
            }
        }

        if self.diagnostics.is_empty() {
            Ok(IrFunction {
                id: self.id,
                name: self.name,
                params: self.params,
                return_type: self.return_type,
                vars: self.vars,
                blocks: self.blocks,
                entry: BlockId(0),
                span: self.span,
            })
        } else {
            Err(self.diagnostics)
        }
    }
}

/// Lower a parsed and semantically checked program into typed IR.
pub fn lower_checked_program(
    file: &str,
    program: &Program,
    summary: &CheckSummary,
) -> Result<IrProgram, Vec<Diagnostic>> {
    let empty_files = HashMap::new();
    lower_checked_program_with_files(file, program, summary, &empty_files)
}

/// Lower a parsed and semantically checked program into typed IR with per-function file provenance.
pub fn lower_checked_program_with_files(
    file: &str,
    program: &Program,
    summary: &CheckSummary,
    func_files: &HashMap<String, String>,
) -> Result<IrProgram, Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    let mut std_modules = Vec::new();
    let mut seen_std = HashSet::new();
    let mut func_sigs = HashMap::new();
    let mut func_defs = Vec::new();

    for stmt in &program.statements {
        match stmt {
            Stmt::UseStd { module, .. } => {
                if seen_std.insert(module.clone()) {
                    std_modules.push(module.clone());
                }
            }
            Stmt::Function {
                name,
                params,
                body,
                span,
                ..
            } => {
                let Some(sema_sig) = summary.function_sigs.get(name) else {
                    diagnostics.push(Diagnostic::error(
                        "IR001",
                        file,
                        *span,
                        format!("Missing semantic signature for function '{}'.", name),
                        "Run static type checking before IR lowering.",
                    ));
                    continue;
                };

                let mut ir_params = Vec::with_capacity(params.len());
                for (param, p_ty) in params.iter().zip(sema_sig.param_types.iter()) {
                    match to_ir_type(p_ty) {
                        Some(t) => ir_params.push((param.name.clone(), t, param.span)),
                        None => {
                            diagnostics.push(Diagnostic::error(
                                "IR001",
                                file,
                                param.span,
                                format!(
                                    "Cannot lower function '{}' to typed IR: parameter '{}' has an unresolved type.",
                                    name, param.name
                                ),
                                format!(
                                    "Add an explicit type annotation, e.g., '{}: i32'.",
                                    param.name
                                ),
                            ));
                        }
                    }
                }

                let ret_ty = match to_ir_type(&sema_sig.return_type) {
                    Some(t) => t,
                    None => {
                        diagnostics.push(Diagnostic::error(
                            "IR001",
                            file,
                            *span,
                            format!(
                                "Cannot lower function '{}' to typed IR: return type could not be determined statically.",
                                name
                            ),
                            "Annotate function parameters so return type inference resolves.",
                        ));
                        continue;
                    }
                };

                let id = FuncId(func_defs.len() as u32);
                let param_types: Vec<IrType> = ir_params.iter().map(|(_, t, _)| *t).collect();
                func_sigs.insert(
                    name.clone(),
                    FuncSignature {
                        id,
                        params: param_types,
                        return_type: ret_ty,
                    },
                );
                func_defs.push((id, name.clone(), ir_params, ret_ty, body.as_slice(), *span));
            }
            _ => {}
        }
    }

    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }

    let mut functions = Vec::with_capacity(func_defs.len() + 1);
    for (id, name, ir_params, ret_ty, body, span) in func_defs {
        let mut sig_map = HashMap::new();
        for (k, v) in &func_sigs {
            sig_map.insert(
                k.clone(),
                FuncSignature {
                    id: v.id,
                    params: v.params.clone(),
                    return_type: v.return_type,
                },
            );
        }
        let fn_file = func_files
            .get(&name)
            .cloned()
            .unwrap_or_else(|| file.to_string());
        let mut builder = FuncBuilder::new(fn_file, id, name, ret_ty, sig_map, span);
        for (p_name, p_ty, p_span) in ir_params {
            let var = builder.new_var(p_name.clone(), false, p_ty, p_span);
            builder.params.push(IrParam {
                name: p_name.clone(),
                var,
                ty: p_ty,
                span: p_span,
            });
            builder.scopes[0].insert(
                p_name,
                LocalVar {
                    id: var,
                    ty: p_ty,
                    mutable: false,
                },
            );
        }
        builder.lower_stmts(body);
        match builder.finish() {
            Ok(f) => functions.push(f),
            Err(mut errs) => diagnostics.append(&mut errs),
        }
    }

    // Lower top-level entry statements into synthesized `__main` function.
    let main_id = FuncId(functions.len() as u32);
    let mut main_builder = FuncBuilder::new(
        file.to_string(),
        main_id,
        "__main".to_string(),
        IrType::Unit,
        func_sigs,
        Span::new(1, 1, 1),
    );
    main_builder.lower_stmts(&program.statements);
    match main_builder.finish() {
        Ok(f) => functions.push(f),
        Err(mut errs) => diagnostics.append(&mut errs),
    }

    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }

    Ok(IrProgram {
        entry_file: file.to_string(),
        std_modules,
        functions,
        entry_func: main_id,
        func_files: func_files.clone(),
    })
}

fn unify_ir_types(a: IrType, b: IrType) -> Option<IrType> {
    if a == b {
        return Some(a);
    }
    match (a, b) {
        (IrType::List(x), IrType::List(y)) => {
            let u = unify_ir_types(x.to_ir_type(), y.to_ir_type())?;
            IrElemType::from_ir_type(u).map(IrType::List)
        }
        _ => a.promoted(b),
    }
}

fn to_ir_type(ty: &Type) -> Option<IrType> {
    match ty {
        Type::I32 => Some(IrType::I32),
        Type::I64 => Some(IrType::I64),
        Type::F32 => Some(IrType::F32),
        Type::F64 => Some(IrType::F64),
        Type::String => Some(IrType::String),
        Type::Bool => Some(IrType::Bool),
        Type::Tensor(dt) => Some(IrType::Tensor(*dt)),
        Type::List(inner) => match to_ir_type(inner) {
            Some(it) => IrElemType::from_ir_type(it).map(IrType::List),
            None => None,
        },
        Type::Map(k, v) => {
            let kt = to_ir_type(k).and_then(IrMapKeyType::from_ir_type)?;
            let vt = to_ir_type(v).and_then(IrElemType::from_ir_type)?;
            Some(IrType::Map(kt, vt))
        }
        Type::Unit => Some(IrType::Unit),
        Type::EmptyList | Type::EmptyMap | Type::EmptyTensor | Type::Unknown => None,
    }
}

fn type_from_annotation(ann: &veyxon_syntax::TypeAnnotation) -> Option<IrType> {
    if ann.name == "Tensor" {
        if ann.type_args.len() != 1 {
            return None;
        }
        let dt_ann = &ann.type_args[0];
        if !dt_ann.type_args.is_empty() {
            return None;
        }
        let dt = TensorDtype::from_name(&dt_ann.name)?;
        return Some(IrType::Tensor(dt));
    }
    if ann.name == "List" {
        if ann.type_args.len() != 1 {
            return None;
        }
        let inner_ty = type_from_annotation(&ann.type_args[0])?;
        return IrElemType::from_ir_type(inner_ty).map(IrType::List);
    }
    if ann.name == "Map" {
        if ann.type_args.len() != 2 {
            return None;
        }
        let k_ty = type_from_annotation(&ann.type_args[0]).and_then(IrMapKeyType::from_ir_type)?;
        let v_ty = type_from_annotation(&ann.type_args[1]).and_then(IrElemType::from_ir_type)?;
        return Some(IrType::Map(k_ty, v_ty));
    }
    if !ann.type_args.is_empty() {
        return None;
    }
    type_from_name(&ann.name)
}

fn type_from_name(name: &str) -> Option<IrType> {
    match name {
        "i32" => Some(IrType::I32),
        "i64" => Some(IrType::I64),
        "f32" => Some(IrType::F32),
        "f64" => Some(IrType::F64),
        "String" => Some(IrType::String),
        "Bool" => Some(IrType::Bool),
        "Unit" => Some(IrType::Unit),
        _ => None,
    }
}
