use std::collections::HashMap;

use veyxon_diag::{Diagnostic, Span};
use veyxon_ir::{
    validate_program, BlockId, IrBinOp, IrConst, IrFunction, IrInstKind, IrInterpPart, IrProgram,
    IrTerminator, IrUnaryOp,
};

use crate::bytecode::{
    Addr, BcFunction, BcInst, BcInterpPart, BytecodeModule, ConstIdx, FnIdx, Op, Reg, Slot,
};

struct ConstPool {
    constants: Vec<IrConst>,
}

impl ConstPool {
    fn new() -> Self {
        Self {
            constants: Vec::new(),
        }
    }

    fn intern(&mut self, c: IrConst) -> ConstIdx {
        if let Some(pos) = self.constants.iter().position(|existing| existing == &c) {
            return ConstIdx(pos as u32);
        }
        let idx = ConstIdx(self.constants.len() as u32);
        self.constants.push(c);
        idx
    }
}

/// Compile a validated `IrProgram` into a `BytecodeModule`.
pub fn compile_ir(program: &IrProgram) -> Result<BytecodeModule, Vec<Diagnostic>> {
    validate_program(program)?;

    let mut pool = ConstPool::new();
    let mut func_map = HashMap::new();
    for (idx, f) in program.functions.iter().enumerate() {
        let fn_idx = u16::try_from(idx).map_err(|_| {
            vec![Diagnostic::error(
                "VM001",
                &program.entry_file,
                f.span,
                "Too many functions for bytecode module (exceeds u16).",
                "Split the program or reduce function count.",
            )]
        })?;
        func_map.insert(f.id, FnIdx(fn_idx));
    }

    let mut functions = Vec::with_capacity(program.functions.len());
    for f in &program.functions {
        functions.push(compile_function(
            &program.entry_file,
            f,
            &func_map,
            &mut pool,
        )?);
    }

    let entry_func = *func_map.get(&program.entry_func).ok_or_else(|| {
        vec![Diagnostic::error(
            "VM001",
            &program.entry_file,
            Span::new(1, 1, 1),
            "Entry function missing in IR program.",
            "Ensure IR lowering succeeded before bytecode compilation.",
        )]
    })?;

    Ok(BytecodeModule {
        entry_file: program.entry_file.clone(),
        std_modules: program.std_modules.clone(),
        constants: pool.constants,
        functions,
        entry_func,
    })
}

fn compile_function(
    file: &str,
    func: &IrFunction,
    func_map: &HashMap<veyxon_ir::FuncId, FnIdx>,
    pool: &mut ConstPool,
) -> Result<BcFunction, Vec<Diagnostic>> {
    let mut code = Vec::new();
    let mut block_addrs: HashMap<BlockId, Addr> = HashMap::new();
    let mut patch_jumps: Vec<(usize, BlockId)> = Vec::new();
    let mut patch_branches: Vec<(usize, BlockId, BlockId)> = Vec::new();
    let mut max_reg: u32 = 0;

    let mut reg_of = |id: veyxon_ir::ValueId, span: Span| -> Result<Reg, Vec<Diagnostic>> {
        let r = u16::try_from(id.0).map_err(|_| {
            vec![Diagnostic::error(
                "VM001",
                file,
                span,
                format!(
                    "Function '{}' exceeds VM register capacity (u16).",
                    func.name
                ),
                "Simplify the function or break it into smaller helpers.",
            )]
        })?;
        max_reg = max_reg.max(id.0 + 1);
        Ok(Reg(r))
    };

    let slot_of = |id: veyxon_ir::VarId, span: Span| -> Result<Slot, Vec<Diagnostic>> {
        let s = u16::try_from(id.0).map_err(|_| {
            vec![Diagnostic::error(
                "VM001",
                file,
                span,
                format!(
                    "Function '{}' exceeds VM variable slot capacity (u16).",
                    func.name
                ),
                "Reduce local variables in this function.",
            )]
        })?;
        Ok(Slot(s))
    };

    // Compute basic-block definitions and total ValueId use counts so single-use
    // same-block temporaries stored into variable slots can be moved directly.
    let mut def_block: HashMap<veyxon_ir::ValueId, BlockId> = HashMap::new();
    let mut use_counts: HashMap<veyxon_ir::ValueId, usize> = HashMap::new();
    let mut record_use = |v: veyxon_ir::ValueId| {
        *use_counts.entry(v).or_insert(0) += 1;
    };
    for bb in &func.blocks {
        for inst in &bb.insts {
            match &inst.kind {
                IrInstKind::Const { dest, .. }
                | IrInstKind::LoadVar { dest, .. }
                | IrInstKind::MakeMap { dest, .. } => {
                    def_block.insert(*dest, bb.id);
                }
                IrInstKind::DeclVar { init, .. } => record_use(*init),
                IrInstKind::StoreVar { value, .. } => record_use(*value),
                IrInstKind::Unary { dest, operand, .. }
                | IrInstKind::Convert {
                    dest, src: operand, ..
                } => {
                    def_block.insert(*dest, bb.id);
                    record_use(*operand);
                }
                IrInstKind::Binary {
                    dest, left, right, ..
                } => {
                    def_block.insert(*dest, bb.id);
                    record_use(*left);
                    record_use(*right);
                }
                IrInstKind::Interpolate { dest, parts } => {
                    def_block.insert(*dest, bb.id);
                    for p in parts {
                        if let IrInterpPart::Value(v) = p {
                            record_use(*v);
                        }
                    }
                }
                IrInstKind::Call { dest, args, .. } | IrInstKind::StdCall { dest, args, .. } => {
                    def_block.insert(*dest, bb.id);
                    for a in args {
                        record_use(*a);
                    }
                }
                IrInstKind::MakeList { dest, elements, .. } => {
                    def_block.insert(*dest, bb.id);
                    for el in elements {
                        record_use(*el);
                    }
                }
                IrInstKind::IndexGet {
                    dest, list, index, ..
                } => {
                    def_block.insert(*dest, bb.id);
                    record_use(*list);
                    record_use(*index);
                }
                IrInstKind::IndexSet { index, value, .. } => {
                    record_use(*index);
                    record_use(*value);
                }
                IrInstKind::ListLen { dest, list } => {
                    def_block.insert(*dest, bb.id);
                    record_use(*list);
                }
                IrInstKind::Show { value } => record_use(*value),
            }
        }
        if let Some(term) = &bb.terminator {
            match term {
                IrTerminator::Branch { cond, .. } => record_use(*cond),
                IrTerminator::Return { value: Some(v), .. } => record_use(*v),
                _ => {}
            }
        }
    }

    // Place entry block first, then any remaining blocks in order.
    let mut ordered_blocks = Vec::with_capacity(func.blocks.len());
    if let Some(entry_bb) = func.blocks.iter().find(|b| b.id == func.entry) {
        ordered_blocks.push(entry_bb);
    }
    for bb in &func.blocks {
        if bb.id != func.entry {
            ordered_blocks.push(bb);
        }
    }

    for bb in ordered_blocks {
        block_addrs.insert(bb.id, Addr(code.len() as u32));

        for inst in &bb.insts {
            let span = inst.span;
            let op = match &inst.kind {
                IrInstKind::Const { dest, value, .. } => {
                    let dst = reg_of(*dest, span)?;
                    let k = pool.intern(value.clone());
                    Op::LoadConst { dst, k }
                }
                IrInstKind::DeclVar { var, init, .. } => {
                    let slot = slot_of(*var, span)?;
                    let src = reg_of(*init, span)?;
                    let take = use_counts.get(init).copied() == Some(1)
                        && def_block.get(init) == Some(&bb.id);
                    Op::StoreSlot { slot, src, take }
                }
                IrInstKind::LoadVar { dest, var, .. } => {
                    let dst = reg_of(*dest, span)?;
                    let slot = slot_of(*var, span)?;
                    Op::LoadSlot { dst, slot }
                }
                IrInstKind::StoreVar { var, value } => {
                    let slot = slot_of(*var, span)?;
                    let src = reg_of(*value, span)?;
                    let take = use_counts.get(value).copied() == Some(1)
                        && def_block.get(value) == Some(&bb.id);
                    Op::StoreSlot { slot, src, take }
                }
                IrInstKind::Unary {
                    dest, op, operand, ..
                } => {
                    let dst = reg_of(*dest, span)?;
                    let src = reg_of(*operand, span)?;
                    match op {
                        IrUnaryOp::Neg => Op::Neg { dst, src },
                        IrUnaryOp::Not => Op::Not { dst, src },
                    }
                }
                IrInstKind::Convert { dest, src, to, .. } => {
                    let dst = reg_of(*dest, span)?;
                    let src = reg_of(*src, span)?;
                    Op::Convert { dst, src, to: *to }
                }
                IrInstKind::Binary {
                    dest,
                    op,
                    left,
                    right,
                    ..
                } => {
                    let dst = reg_of(*dest, span)?;
                    let a = reg_of(*left, span)?;
                    let b = reg_of(*right, span)?;
                    match op {
                        IrBinOp::Add => Op::Add { dst, a, b },
                        IrBinOp::Sub => Op::Sub { dst, a, b },
                        IrBinOp::Mul => Op::Mul { dst, a, b },
                        IrBinOp::Div => Op::Div { dst, a, b },
                        IrBinOp::Mod => Op::Mod { dst, a, b },
                        IrBinOp::Eq => Op::Eq { dst, a, b },
                        IrBinOp::NotEq => Op::NotEq { dst, a, b },
                        IrBinOp::Lt => Op::Lt { dst, a, b },
                        IrBinOp::LtEq => Op::LtEq { dst, a, b },
                        IrBinOp::Gt => Op::Gt { dst, a, b },
                        IrBinOp::GtEq => Op::GtEq { dst, a, b },
                    }
                }
                IrInstKind::Interpolate { dest, parts } => {
                    let dst = reg_of(*dest, span)?;
                    let mut bc_parts = Vec::with_capacity(parts.len());
                    for p in parts {
                        match p {
                            IrInterpPart::Text(t) => bc_parts.push(BcInterpPart::Text(t.clone())),
                            IrInterpPart::Value(v) => {
                                bc_parts.push(BcInterpPart::Reg(reg_of(*v, span)?));
                            }
                        }
                    }
                    Op::Interpolate {
                        dst,
                        parts: bc_parts,
                    }
                }
                IrInstKind::Call {
                    dest,
                    func: target,
                    args,
                    ..
                } => {
                    let dst = reg_of(*dest, span)?;
                    let fn_idx = *func_map.get(target).ok_or_else(|| {
                        vec![Diagnostic::error(
                            "VM002",
                            file,
                            span,
                            format!(
                                "Unknown function ID '{}' during bytecode compilation.",
                                target
                            ),
                            "Ensure all called functions exist in IrProgram.",
                        )]
                    })?;
                    let mut bc_args = Vec::with_capacity(args.len());
                    for a in args {
                        bc_args.push(reg_of(*a, span)?);
                    }
                    Op::Call {
                        dst,
                        func: fn_idx,
                        args: bc_args,
                    }
                }
                IrInstKind::StdCall {
                    dest,
                    module,
                    func: fn_name,
                    args,
                    ty,
                    ..
                } => {
                    let dst = reg_of(*dest, span)?;
                    let mut bc_args = Vec::with_capacity(args.len());
                    for a in args {
                        bc_args.push(reg_of(*a, span)?);
                    }
                    Op::StdCall {
                        dst,
                        name: format!("{}.{}", module, fn_name),
                        args: bc_args,
                        result_ty: *ty,
                    }
                }
                IrInstKind::MakeList {
                    dest,
                    elem_ty,
                    elements,
                } => {
                    let dst = reg_of(*dest, span)?;
                    let mut bc_els = Vec::with_capacity(elements.len());
                    for el in elements {
                        bc_els.push(reg_of(*el, span)?);
                    }
                    Op::MakeList {
                        dst,
                        elem_ty: *elem_ty,
                        elements: bc_els,
                    }
                }
                IrInstKind::MakeMap {
                    dest,
                    key_ty,
                    val_ty,
                } => {
                    let dst = reg_of(*dest, span)?;
                    Op::MakeMap {
                        dst,
                        key_ty: *key_ty,
                        val_ty: *val_ty,
                    }
                }
                IrInstKind::IndexGet {
                    dest, list, index, ..
                } => {
                    let dst = reg_of(*dest, span)?;
                    let list_reg = reg_of(*list, span)?;
                    let idx_reg = reg_of(*index, span)?;
                    Op::IndexGet {
                        dst,
                        list: list_reg,
                        index: idx_reg,
                    }
                }
                IrInstKind::IndexSet {
                    var, index, value, ..
                } => {
                    let slot = slot_of(*var, span)?;
                    let idx_reg = reg_of(*index, span)?;
                    let val_reg = reg_of(*value, span)?;
                    Op::IndexSet {
                        slot,
                        index: idx_reg,
                        value: val_reg,
                    }
                }
                IrInstKind::ListLen { dest, list } => {
                    let dst = reg_of(*dest, span)?;
                    let list_reg = reg_of(*list, span)?;
                    Op::ListLen {
                        dst,
                        list: list_reg,
                    }
                }
                IrInstKind::Show { value } => {
                    let src = reg_of(*value, span)?;
                    Op::Show { src }
                }
            };
            code.push(BcInst { op, span });
        }

        let term = bb.terminator.as_ref().ok_or_else(|| {
            vec![Diagnostic::error(
                "VM002",
                file,
                func.span,
                format!("Basic block '{}' missing terminator.", bb.id),
                "Run IR validation before bytecode compilation.",
            )]
        })?;

        match term {
            IrTerminator::Jump { target, span } => {
                let idx = code.len();
                code.push(BcInst {
                    op: Op::Jump { target: Addr(0) },
                    span: *span,
                });
                patch_jumps.push((idx, *target));
            }
            IrTerminator::Branch {
                cond,
                then_bb,
                else_bb,
                span,
            } => {
                let cond_reg = reg_of(*cond, *span)?;
                let idx = code.len();
                code.push(BcInst {
                    op: Op::Branch {
                        cond: cond_reg,
                        then_addr: Addr(0),
                        else_addr: Addr(0),
                    },
                    span: *span,
                });
                patch_branches.push((idx, *then_bb, *else_bb));
            }
            IrTerminator::Return { value, span } => {
                let src = match value {
                    Some(v) => Some(reg_of(*v, *span)?),
                    None => None,
                };
                code.push(BcInst {
                    op: Op::Ret { src },
                    span: *span,
                });
            }
        }
    }

    for (idx, target_bb) in patch_jumps {
        let addr = *block_addrs.get(&target_bb).ok_or_else(|| {
            vec![Diagnostic::error(
                "VM002",
                file,
                code[idx].span,
                format!("Jump targets unknown block '{}'.", target_bb),
                "Ensure IR blocks are valid.",
            )]
        })?;
        if let Op::Jump { ref mut target } = code[idx].op {
            *target = addr;
        }
    }

    for (idx, then_bb, else_bb) in patch_branches {
        let t_addr = *block_addrs.get(&then_bb).ok_or_else(|| {
            vec![Diagnostic::error(
                "VM002",
                file,
                code[idx].span,
                format!("Branch targets unknown block '{}'.", then_bb),
                "Ensure IR blocks are valid.",
            )]
        })?;
        let e_addr = *block_addrs.get(&else_bb).ok_or_else(|| {
            vec![Diagnostic::error(
                "VM002",
                file,
                code[idx].span,
                format!("Branch targets unknown block '{}'.", else_bb),
                "Ensure IR blocks are valid.",
            )]
        })?;
        if let Op::Branch {
            ref mut then_addr,
            ref mut else_addr,
            ..
        } = code[idx].op
        {
            *then_addr = t_addr;
            *else_addr = e_addr;
        }
    }

    let arity = u16::try_from(func.params.len()).map_err(|_| {
        vec![Diagnostic::error(
            "VM001",
            file,
            func.span,
            format!("Function '{}' has too many parameters.", func.name),
            "Reduce parameter count.",
        )]
    })?;

    let slot_count = u16::try_from(func.vars.len()).map_err(|_| {
        vec![Diagnostic::error(
            "VM001",
            file,
            func.span,
            format!("Function '{}' has too many local variables.", func.name),
            "Reduce local variable count.",
        )]
    })?;

    let mut param_slots = Vec::with_capacity(func.params.len());
    for p in &func.params {
        param_slots.push(slot_of(p.var, p.span)?);
    }

    Ok(BcFunction {
        name: func.name.clone(),
        arity,
        param_types: func.params.iter().map(|p| p.ty).collect(),
        param_slots,
        return_type: func.return_type,
        reg_count: max_reg as u16,
        slot_count,
        slot_types: func.vars.iter().map(|v| v.ty).collect(),
        code,
        span: func.span,
    })
}
