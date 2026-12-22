use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

use veyxon_diag::{Diagnostic, Span};
use veyxon_ir::{std_param_accepts, std_return_expectation, IrConst, IrType, StdReturnExpectation};
use veyxon_std::{is_std_module, lookup_signature};

use crate::bytecode::{
    Addr, BcFunction, BcInterpPart, BytecodeModule, ConstIdx, FnIdx, Op, Reg, Slot,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RegState {
    Uninit,
    Known(IrType),
    Conflict,
    Poisoned,
}

impl RegState {
    fn join(self, other: RegState) -> RegState {
        match (self, other) {
            (RegState::Poisoned, _) | (_, RegState::Poisoned) => RegState::Poisoned,
            (RegState::Conflict, _) | (_, RegState::Conflict) => RegState::Conflict,
            (RegState::Uninit, _) | (_, RegState::Uninit) => RegState::Uninit,
            (RegState::Known(a), RegState::Known(b)) => {
                if a == b {
                    RegState::Known(a)
                } else {
                    RegState::Conflict
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FlowState {
    regs: BTreeMap<u16, RegState>,
    slots: BTreeSet<u16>,
}

impl FlowState {
    fn new() -> Self {
        Self {
            regs: BTreeMap::new(),
            slots: BTreeSet::new(),
        }
    }
}

fn join_states(a: &FlowState, b: &FlowState) -> FlowState {
    let mut regs = BTreeMap::new();
    let keys: BTreeSet<u16> = a.regs.keys().chain(b.regs.keys()).copied().collect();
    for key in keys {
        let state = RegState::join(
            a.regs.get(&key).copied().unwrap_or(RegState::Uninit),
            b.regs.get(&key).copied().unwrap_or(RegState::Uninit),
        );
        if state != RegState::Uninit {
            regs.insert(key, state);
        }
    }
    FlowState {
        regs,
        slots: a.slots.intersection(&b.slots).copied().collect(),
    }
}

fn push_once(diagnostics: &mut Vec<Diagnostic>, diagnostic: Diagnostic) {
    if !diagnostics.contains(&diagnostic) {
        diagnostics.push(diagnostic);
    }
}

fn is_printable(ty: IrType) -> bool {
    !matches!(ty, IrType::Unit)
}

/// Validate structural, register, slot, jump, call, type-dataflow, and return invariants of bytecode.
pub fn validate_bytecode(module: &BytecodeModule) -> Result<(), Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    let file = &module.entry_file;

    if module.functions.is_empty() {
        diagnostics.push(Diagnostic::error(
            "VM101",
            file,
            Span::new(1, 1, 1),
            "Bytecode module contains no functions.",
            "Ensure at least an entry function is compiled.",
        ));
        return Err(diagnostics);
    }

    if (module.entry_func.0 as usize) >= module.functions.len() {
        diagnostics.push(Diagnostic::error(
            "VM101",
            file,
            Span::new(1, 1, 1),
            format!("Invalid entry function index '{}'.", module.entry_func),
            "Set entry_func to a valid function index.",
        ));
    }

    for constant in &module.constants {
        let non_finite = match constant {
            IrConst::F64(n) => !n.is_finite(),
            IrConst::F32(n) => !n.is_finite(),
            _ => false,
        };
        if non_finite {
            diagnostics.push(Diagnostic::error(
                "VM101",
                file,
                Span::new(1, 1, 1),
                format!("Invalid non-finite floating-point constant '{}'.", constant),
                "Only finite floating-point constants are valid bytecode constants.",
            ));
        }
    }

    let mut seen_names = HashSet::new();
    let mut seen_std = HashSet::new();
    for module_name in &module.std_modules {
        if !is_std_module(module_name) {
            diagnostics.push(Diagnostic::error(
                "VM101",
                file,
                Span::new(1, 1, 1),
                format!(
                    "Unknown stdlib module '{}' in bytecode module.",
                    module_name
                ),
                "Use a supported standard library module.",
            ));
        }
        if !seen_std.insert(module_name.as_str()) {
            diagnostics.push(Diagnostic::error(
                "VM101",
                file,
                Span::new(1, 1, 1),
                format!(
                    "Duplicate stdlib module '{}' in bytecode module.",
                    module_name
                ),
                "List each imported standard library module once.",
            ));
        }
    }
    let imported_std: HashSet<&str> = module.std_modules.iter().map(String::as_str).collect();

    for (func_idx, func) in module.functions.iter().enumerate() {
        if !seen_names.insert(func.name.clone()) {
            diagnostics.push(Diagnostic::error(
                "VM101",
                file,
                func.span,
                format!(
                    "Duplicate function name '{}' in bytecode module.",
                    func.name
                ),
                "Each compiled function must have a unique name.",
            ));
        }
        if module.entry_func.0 as usize == func_idx && func.arity != 0 {
            diagnostics.push(Diagnostic::error(
                "VM101",
                file,
                func.span,
                format!(
                    "Entry function '{}' must not declare parameters (arity {}).",
                    func.name, func.arity
                ),
                "Execute the entry function with zero arguments.",
            ));
        }
        if func.arity as usize != func.param_types.len()
            || func.arity as usize != func.param_slots.len()
        {
            diagnostics.push(Diagnostic::error(
                "VM101",
                file,
                func.span,
                format!(
                    "Inconsistent parameter metadata in function '{}'.",
                    func.name
                ),
                "Ensure arity matches param_types and param_slots lengths.",
            ));
        }
        if func.slot_types.len() != func.slot_count as usize {
            diagnostics.push(Diagnostic::error(
                "VM101",
                file,
                func.span,
                format!("Inconsistent slot metadata in function '{}'.", func.name),
                "Ensure slot_types length matches slot_count.",
            ));
        }
        let mut seen_param_slots = HashSet::new();
        for (idx, &ps) in func.param_slots.iter().enumerate() {
            if !seen_param_slots.insert(ps) {
                diagnostics.push(Diagnostic::error(
                    "VM101",
                    file,
                    func.span,
                    format!(
                        "Duplicate parameter slot '{}' in function '{}'.",
                        ps, func.name
                    ),
                    "Allocate a distinct local slot for each parameter.",
                ));
            }
            if ps.0 >= func.slot_count {
                diagnostics.push(Diagnostic::error(
                    "VM102",
                    file,
                    func.span,
                    format!(
                        "Parameter slot '{}' out of bounds (slot_count={}) in '{}'.",
                        ps, func.slot_count, func.name
                    ),
                    "Allocate valid local slots for all parameters.",
                ));
            } else if let (Some(slot_ty), Some(param_ty)) = (
                func.slot_types.get(ps.0 as usize),
                func.param_types.get(idx),
            ) {
                if slot_ty != param_ty {
                    diagnostics.push(Diagnostic::error(
                        "VM101",
                        file,
                        func.span,
                        format!(
                            "Parameter slot '{}' has type '{}', expected '{}' in '{}'.",
                            ps, slot_ty, param_ty, func.name
                        ),
                        "Ensure param_slots point to slots with matching param_types.",
                    ));
                }
            }
        }

        validate_function(file, module, func, &imported_std, &mut diagnostics);
    }

    if diagnostics.is_empty() {
        Ok(())
    } else {
        Err(diagnostics)
    }
}

fn validate_function(
    file: &str,
    module: &BytecodeModule,
    func: &BcFunction,
    imported_std: &HashSet<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if func.code.is_empty() {
        diagnostics.push(Diagnostic::error(
            "VM106",
            file,
            func.span,
            format!("Function '{}' has an empty instruction stream.", func.name),
            "Every function must contain at least a Ret instruction.",
        ));
        return;
    }

    let check_reg = |r: Reg, span: Span, diags: &mut Vec<Diagnostic>| {
        if r.0 >= func.reg_count {
            diags.push(Diagnostic::error(
                "VM102",
                file,
                span,
                format!(
                    "Register '{}' out of bounds (reg_count={}) in '{}'.",
                    r, func.reg_count, func.name
                ),
                "Ensure all register operands are below reg_count.",
            ));
        }
    };

    let check_slot = |s: Slot, span: Span, diags: &mut Vec<Diagnostic>| {
        if s.0 >= func.slot_count {
            diags.push(Diagnostic::error(
                "VM102",
                file,
                span,
                format!(
                    "Local slot '{}' out of bounds (slot_count={}) in '{}'.",
                    s, func.slot_count, func.name
                ),
                "Ensure all slot operands are below slot_count.",
            ));
        }
    };

    let check_addr = |a: Addr, span: Span, diags: &mut Vec<Diagnostic>| {
        if (a.0 as usize) >= func.code.len() {
            diags.push(Diagnostic::error(
                "VM103",
                file,
                span,
                format!(
                    "Jump target address '{}' out of bounds (code len={}) in '{}'.",
                    a,
                    func.code.len(),
                    func.name
                ),
                "Ensure all jump/branch targets point inside function code.",
            ));
        }
    };

    // Structural validation (bounds, call targets, arity, terminator placement).
    for inst in &func.code {
        let span = inst.span;
        match &inst.op {
            Op::LoadConst { dst, k } => {
                check_reg(*dst, span, diagnostics);
                if (k.0 as usize) >= module.constants.len() {
                    diagnostics.push(Diagnostic::error(
                        "VM102",
                        file,
                        span,
                        format!("Constant index '{}' out of bounds.", k),
                        "Reference an existing constant in module.constants.",
                    ));
                }
            }
            Op::Move { dst, src }
            | Op::Neg { dst, src }
            | Op::Not { dst, src }
            | Op::Convert { dst, src, .. } => {
                check_reg(*dst, span, diagnostics);
                check_reg(*src, span, diagnostics);
            }
            Op::LoadSlot { dst, slot } => {
                check_reg(*dst, span, diagnostics);
                check_slot(*slot, span, diagnostics);
            }
            Op::StoreSlot { slot, src, .. } => {
                check_slot(*slot, span, diagnostics);
                check_reg(*src, span, diagnostics);
            }
            Op::Add { dst, a, b }
            | Op::Sub { dst, a, b }
            | Op::Mul { dst, a, b }
            | Op::Div { dst, a, b }
            | Op::Mod { dst, a, b }
            | Op::Eq { dst, a, b }
            | Op::NotEq { dst, a, b }
            | Op::Lt { dst, a, b }
            | Op::LtEq { dst, a, b }
            | Op::Gt { dst, a, b }
            | Op::GtEq { dst, a, b } => {
                check_reg(*dst, span, diagnostics);
                check_reg(*a, span, diagnostics);
                check_reg(*b, span, diagnostics);
            }
            Op::Interpolate { dst, parts } => {
                check_reg(*dst, span, diagnostics);
                for p in parts {
                    if let BcInterpPart::Reg(r) = p {
                        check_reg(*r, span, diagnostics);
                    }
                }
            }
            Op::Call {
                dst,
                func: target,
                args,
            } => {
                check_reg(*dst, span, diagnostics);
                for a in args {
                    check_reg(*a, span, diagnostics);
                }
                if (*target).0 as usize >= module.functions.len() {
                    diagnostics.push(Diagnostic::error(
                        "VM104",
                        file,
                        span,
                        format!("Invalid function index '{}' in Call.", target),
                        "Call an existing function in the module.",
                    ));
                } else {
                    let target_fn = &module.functions[target.0 as usize];
                    if args.len() != target_fn.arity as usize {
                        diagnostics.push(Diagnostic::error(
                            "VM104",
                            file,
                            span,
                            format!(
                                "Call to '{}' passes {} arg(s), expected {}.",
                                target_fn.name,
                                args.len(),
                                target_fn.arity
                            ),
                            "Match argument count to function arity.",
                        ));
                    }
                }
            }
            Op::StdCall {
                dst, name, args, ..
            } => {
                check_reg(*dst, span, diagnostics);
                for a in args {
                    check_reg(*a, span, diagnostics);
                }
                match name.split_once('.') {
                    Some((m, _)) if is_std_module(m) => {
                        if !imported_std.contains(m) {
                            diagnostics.push(Diagnostic::error(
                                "VM104",
                                file,
                                span,
                                format!("StdCall '{}' used without importing '{}'.", name, m),
                                format!("Add 'use {}' before calling '{}'.", m, name),
                            ));
                        } else if let Some(sig) = lookup_signature(name) {
                            if args.len() != sig.params.len() {
                                diagnostics.push(Diagnostic::error(
                                    "VM104",
                                    file,
                                    span,
                                    format!(
                                        "StdCall '{}' passes {} arg(s), expected {}.",
                                        name,
                                        args.len(),
                                        sig.params.len()
                                    ),
                                    "Match argument count to standard library signature.",
                                ));
                            }
                        } else {
                            diagnostics.push(Diagnostic::error(
                                "VM104",
                                file,
                                span,
                                format!("Unknown standard library function '{}'.", name),
                                "Use a valid standard library function.",
                            ));
                        }
                    }
                    _ => {
                        diagnostics.push(Diagnostic::error(
                            "VM104",
                            file,
                            span,
                            format!("Invalid standard library call target '{}'.", name),
                            "Use 'module.function' for standard library calls.",
                        ));
                    }
                }
            }
            Op::Show { src } => {
                check_reg(*src, span, diagnostics);
            }
            Op::MakeList { dst, elements, .. } => {
                check_reg(*dst, span, diagnostics);
                for el in elements {
                    check_reg(*el, span, diagnostics);
                }
            }
            Op::MakeMap { dst, .. } => {
                check_reg(*dst, span, diagnostics);
            }
            Op::IndexGet { dst, list, index } => {
                check_reg(*dst, span, diagnostics);
                check_reg(*list, span, diagnostics);
                check_reg(*index, span, diagnostics);
            }
            Op::IndexSet { slot, index, value } => {
                check_slot(*slot, span, diagnostics);
                check_reg(*index, span, diagnostics);
                check_reg(*value, span, diagnostics);
            }
            Op::ListLen { dst, list } => {
                check_reg(*dst, span, diagnostics);
                check_reg(*list, span, diagnostics);
            }
            Op::Jump { target } => {
                check_addr(*target, span, diagnostics);
            }
            Op::Branch {
                cond,
                then_addr,
                else_addr,
            } => {
                check_reg(*cond, span, diagnostics);
                check_addr(*then_addr, span, diagnostics);
                check_addr(*else_addr, span, diagnostics);
            }
            Op::Ret { src } => {
                if let Some(r) = src {
                    check_reg(*r, span, diagnostics);
                }
                match (src, func.return_type) {
                    (None, IrType::Unit) => {}
                    (Some(_), IrType::Unit) => {
                        diagnostics.push(Diagnostic::error(
                            "VM105",
                            file,
                            span,
                            format!("Ret with value in Unit function '{}'.", func.name),
                            "Use Ret without a register for Unit functions.",
                        ));
                    }
                    (Some(_), _) => {}
                    (None, ty) => {
                        diagnostics.push(Diagnostic::error(
                            "VM105",
                            file,
                            span,
                            format!("Empty Ret in function '{}' returning '{}'.", func.name, ty),
                            "Return a register holding the return value.",
                        ));
                    }
                }
            }
        }
    }

    let last = func.code.last().expect("checked non-empty");
    if !matches!(
        last.op,
        Op::Jump { .. } | Op::Branch { .. } | Op::Ret { .. }
    ) {
        diagnostics.push(Diagnostic::error(
            "VM106",
            file,
            last.span,
            format!(
                "Function '{}' does not end with a terminator instruction.",
                func.name
            ),
            "End every code sequence with Jump, Branch, or Ret.",
        ));
    }

    // Definite-assignment and type dataflow over reachable basic blocks.
    // Fallthrough within a block mutates one running state; states are stored
    // and joined only at block leaders, avoiding O(n^2) state copies in long
    // straight-line functions.
    let mut entry_state = FlowState::new();
    for &ps in &func.param_slots {
        if ps.0 < func.slot_count && (ps.0 as usize) < func.slot_types.len() {
            entry_state.slots.insert(ps.0);
        }
    }
    let is_terminator =
        |op: &Op| matches!(op, Op::Jump { .. } | Op::Branch { .. } | Op::Ret { .. });
    let mut leaders: BTreeSet<usize> = BTreeSet::new();
    leaders.insert(0);
    for (pc, inst) in func.code.iter().enumerate() {
        match &inst.op {
            Op::Jump { target } => {
                leaders.insert(target.0 as usize);
            }
            Op::Branch {
                then_addr,
                else_addr,
                ..
            } => {
                leaders.insert(then_addr.0 as usize);
                leaders.insert(else_addr.0 as usize);
            }
            _ => {}
        }
        if is_terminator(&inst.op) && pc + 1 < func.code.len() {
            leaders.insert(pc + 1);
        }
    }
    let mut in_states: Vec<Option<FlowState>> = vec![None; func.code.len()];
    in_states[0] = Some(entry_state);
    let mut worklist = VecDeque::new();
    worklist.push_back(0usize);

    while let Some(block_start) = worklist.pop_front() {
        let Some(mut state) = in_states[block_start].clone() else {
            continue;
        };
        let mut pc = block_start;
        let successors;
        loop {
            let inst = &func.code[pc];
            let span = inst.span;
            let step_successors =
                validate_step(file, module, func, &inst.op, span, &mut state, diagnostics);
            if is_terminator(&inst.op) {
                successors = step_successors;
                break;
            }
            let next = pc + 1;
            if next >= func.code.len() {
                successors = Vec::new();
                break;
            }
            if leaders.contains(&next) {
                successors = vec![next];
                break;
            }
            pc = next;
        }
        for succ in successors {
            if succ >= func.code.len() || !leaders.contains(&succ) {
                continue;
            }
            let changed = match &in_states[succ] {
                None => {
                    in_states[succ] = Some(state.clone());
                    true
                }
                Some(previous) => {
                    let joined = join_states(previous, &state);
                    if joined != *previous {
                        in_states[succ] = Some(joined);
                        true
                    } else {
                        false
                    }
                }
            };
            if changed {
                worklist.push_back(succ);
            }
        }
    }
}

fn reg_is_in_bounds(func: &BcFunction, reg: Reg) -> bool {
    reg.0 < func.reg_count
}

fn set_known(state: &mut FlowState, func: &BcFunction, dst: Reg, ty: IrType) {
    if reg_is_in_bounds(func, dst) {
        state.regs.insert(dst.0, RegState::Known(ty));
    }
}

fn set_poisoned(state: &mut FlowState, func: &BcFunction, dst: Reg) {
    if reg_is_in_bounds(func, dst) {
        state.regs.insert(dst.0, RegState::Poisoned);
    }
}

fn read_reg(
    state: &FlowState,
    func: &BcFunction,
    reg: Reg,
    file: &str,
    span: Span,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<IrType> {
    if !reg_is_in_bounds(func, reg) {
        return None;
    }
    match state.regs.get(&reg.0).copied().unwrap_or(RegState::Uninit) {
        RegState::Known(ty) => Some(ty),
        RegState::Poisoned => None,
        RegState::Uninit => {
            push_once(
                diagnostics,
                Diagnostic::error(
                    "VM105",
                    file,
                    span,
                    format!(
                        "Register '{}' is used before assignment in function '{}'.",
                        reg, func.name
                    ),
                    "Assign every register before it is read on every control-flow path.",
                ),
            );
            None
        }
        RegState::Conflict => {
            push_once(
                diagnostics,
                Diagnostic::error(
                    "VM105",
                    file,
                    span,
                    format!(
                        "Register '{}' has incompatible types across control-flow paths in '{}'.",
                        reg, func.name
                    ),
                    "Ensure every path defines the register with the same type.",
                ),
            );
            None
        }
    }
}

fn read_slot(
    state: &FlowState,
    func: &BcFunction,
    slot: Slot,
    file: &str,
    span: Span,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<IrType> {
    if slot.0 >= func.slot_count {
        return None;
    }
    let Some(ty) = func.slot_types.get(slot.0 as usize).copied() else {
        return None;
    };
    if !state.slots.contains(&slot.0) {
        push_once(
            diagnostics,
            Diagnostic::error(
                "VM105",
                file,
                span,
                format!(
                    "Local slot '{}' is read before assignment in function '{}'.",
                    slot, func.name
                ),
                "Assign every slot before reading it on every control-flow path.",
            ),
        );
        return None;
    }
    Some(ty)
}

fn require_same_type(
    file: &str,
    span: Span,
    func: &BcFunction,
    what: &str,
    actual: IrType,
    expected: IrType,
    diagnostics: &mut Vec<Diagnostic>,
) -> bool {
    if actual == expected {
        true
    } else {
        push_once(
            diagnostics,
            Diagnostic::error(
                "VM105",
                file,
                span,
                format!(
                    "Type mismatch in {}, expected '{}', found '{}' in '{}'.",
                    what, expected, actual, func.name
                ),
                "Ensure bytecode operand and result types match the instruction.",
            ),
        );
        false
    }
}

fn validate_step(
    file: &str,
    module: &BytecodeModule,
    func: &BcFunction,
    op: &Op,
    span: Span,
    state: &mut FlowState,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<usize> {
    match op {
        Op::LoadConst { dst, k } => {
            if let Some(constant) = module.constants.get(k.0 as usize) {
                let non_finite = match constant {
                    IrConst::F64(n) => !n.is_finite(),
                    IrConst::F32(n) => !n.is_finite(),
                    _ => false,
                };
                if non_finite {
                    set_poisoned(state, func, *dst);
                    return vec![];
                }
                set_known(state, func, *dst, constant.ty());
            } else {
                set_poisoned(state, func, *dst);
            }
            vec![]
        }
        Op::Move { dst, src } => {
            if let Some(ty) = read_reg(state, func, *src, file, span, diagnostics) {
                set_known(state, func, *dst, ty);
            } else {
                set_poisoned(state, func, *dst);
            }
            vec![]
        }
        Op::LoadSlot { dst, slot } => {
            if let Some(ty) = read_slot(state, func, *slot, file, span, diagnostics) {
                set_known(state, func, *dst, ty);
            } else {
                set_poisoned(state, func, *dst);
            }
            vec![]
        }
        Op::StoreSlot { slot, src, take } => {
            let src_ty = read_reg(state, func, *src, file, span, diagnostics);
            if slot.0 < func.slot_count {
                if let Some(ty) = func.slot_types.get(slot.0 as usize).copied() {
                    if let Some(actual) = src_ty {
                        require_same_type(
                            file,
                            span,
                            func,
                            &format!("StoreSlot '{}'", slot),
                            actual,
                            ty,
                            diagnostics,
                        );
                    }
                    state.slots.insert(slot.0);
                }
            }
            if *take && reg_is_in_bounds(func, *src) {
                state.regs.remove(&src.0);
            }
            vec![]
        }
        Op::Neg { dst, src } => {
            if let Some(ty) = read_reg(state, func, *src, file, span, diagnostics) {
                if ty.is_numeric() {
                    set_known(state, func, *dst, ty);
                } else {
                    push_once(
                        diagnostics,
                        Diagnostic::error(
                            "VM105",
                            file,
                            span,
                            format!(
                                "Neg requires a numeric operand, found '{}' in '{}'.",
                                ty, func.name
                            ),
                            "Use unary negation only with numeric values.",
                        ),
                    );
                    set_poisoned(state, func, *dst);
                }
            } else {
                set_poisoned(state, func, *dst);
            }
            vec![]
        }
        Op::Convert { dst, src, to } => {
            match read_reg(state, func, *src, file, span, diagnostics) {
                Some(ty) if ty.can_convert_to(*to) && ty != *to => {
                    set_known(state, func, *dst, *to);
                }
                Some(ty) => {
                    push_once(
                        diagnostics,
                        Diagnostic::error(
                            "VM105",
                            file,
                            span,
                            format!(
                                "Invalid numeric conversion '{}' -> '{}' in '{}'.",
                                ty, to, func.name
                            ),
                            "Convert only between numeric types with an implicit conversion.",
                        ),
                    );
                    set_poisoned(state, func, *dst);
                }
                None => set_poisoned(state, func, *dst),
            }
            vec![]
        }
        Op::Not { dst, src } => {
            if let Some(ty) = read_reg(state, func, *src, file, span, diagnostics) {
                if ty == IrType::Bool {
                    set_known(state, func, *dst, IrType::Bool);
                } else {
                    push_once(
                        diagnostics,
                        Diagnostic::error(
                            "VM105",
                            file,
                            span,
                            format!(
                                "Not requires Bool operand, found '{}' in '{}'.",
                                ty, func.name
                            ),
                            "Use 'not' only with Bool values.",
                        ),
                    );
                    set_poisoned(state, func, *dst);
                }
            } else {
                set_poisoned(state, func, *dst);
            }
            vec![]
        }
        Op::Add { dst, a, b }
        | Op::Sub { dst, a, b }
        | Op::Mul { dst, a, b }
        | Op::Div { dst, a, b }
        | Op::Mod { dst, a, b } => {
            let left = read_reg(state, func, *a, file, span, diagnostics);
            let right = read_reg(state, func, *b, file, span, diagnostics);
            match (left, right) {
                (Some(lt), Some(rt)) => {
                    let is_add = matches!(op, Op::Add { .. });
                    let numeric = lt.is_numeric();
                    let valid = lt == rt && (numeric || (is_add && lt == IrType::String));
                    if !valid {
                        push_once(
                            diagnostics,
                            Diagnostic::error(
                                "VM105",
                                file,
                                span,
                                format!(
                                    "Invalid operand types '{}' and '{}' for arithmetic in '{}'.",
                                    lt, rt, func.name
                                ),
                                "Use matching numeric operands (or String for '+').",
                            ),
                        );
                        set_poisoned(state, func, *dst);
                    } else {
                        set_known(state, func, *dst, lt);
                    }
                }
                _ => set_poisoned(state, func, *dst),
            }
            vec![]
        }
        Op::Eq { dst, a, b } | Op::NotEq { dst, a, b } => {
            let left = read_reg(state, func, *a, file, span, diagnostics);
            let right = read_reg(state, func, *b, file, span, diagnostics);
            match (left, right) {
                (Some(lt), Some(rt)) => {
                    let comparable = matches!(
                        lt,
                        IrType::I32
                            | IrType::I64
                            | IrType::F32
                            | IrType::F64
                            | IrType::String
                            | IrType::Bool
                            | IrType::List(_)
                            | IrType::Map(_, _)
                    );
                    if lt != rt || !comparable {
                        push_once(
                            diagnostics,
                            Diagnostic::error(
                                "VM105",
                                file,
                                span,
                                format!(
                                    "Invalid comparison types '{}' and '{}' in '{}'.",
                                    lt, rt, func.name
                                ),
                                "Compare compatible printable/value types.",
                            ),
                        );
                        set_poisoned(state, func, *dst);
                    } else {
                        set_known(state, func, *dst, IrType::Bool);
                    }
                }
                _ => set_poisoned(state, func, *dst),
            }
            vec![]
        }
        Op::Lt { dst, a, b }
        | Op::LtEq { dst, a, b }
        | Op::Gt { dst, a, b }
        | Op::GtEq { dst, a, b } => {
            let left = read_reg(state, func, *a, file, span, diagnostics);
            let right = read_reg(state, func, *b, file, span, diagnostics);
            match (left, right) {
                (Some(lt), Some(rt)) => {
                    if lt != rt || !lt.is_numeric() {
                        push_once(
                            diagnostics,
                            Diagnostic::error(
                                "VM105",
                                file,
                                span,
                                format!(
                                    "Ordering comparison requires matching numeric types, found '{}' and '{}' in '{}'.",
                                    lt, rt, func.name
                                ),
                                "Use numeric operands of the same type (mixed numerics promote before the VM).",
                            ),
                        );
                        set_poisoned(state, func, *dst);
                    } else {
                        set_known(state, func, *dst, IrType::Bool);
                    }
                }
                _ => set_poisoned(state, func, *dst),
            }
            vec![]
        }
        Op::Interpolate { dst, parts } => {
            for part in parts {
                if let BcInterpPart::Reg(reg) = part {
                    if let Some(ty) = read_reg(state, func, *reg, file, span, diagnostics) {
                        if !is_printable(ty) {
                            push_once(
                                diagnostics,
                                Diagnostic::error(
                                    "VM105",
                                    file,
                                    span,
                                    format!(
                                        "Interpolate part type '{}' cannot be displayed in '{}'.",
                                        ty, func.name
                                    ),
                                    "Interpolate printable values only.",
                                ),
                            );
                        }
                    }
                }
            }
            set_known(state, func, *dst, IrType::String);
            vec![]
        }
        Op::Call {
            dst,
            func: target,
            args,
        } => {
            let arg_types: Vec<Option<IrType>> = args
                .iter()
                .map(|a| read_reg(state, func, *a, file, span, diagnostics))
                .collect();
            if let Some(target_fn) = module.functions.get(target.0 as usize) {
                for (idx, arg_ty) in arg_types.iter().enumerate() {
                    if let (Some(actual), Some(expected)) = (arg_ty, target_fn.param_types.get(idx))
                    {
                        require_same_type(
                            file,
                            span,
                            func,
                            &format!("Call to '{}' argument {}", target_fn.name, idx + 1),
                            *actual,
                            *expected,
                            diagnostics,
                        );
                    }
                }
                set_known(state, func, *dst, target_fn.return_type);
            } else {
                set_poisoned(state, func, *dst);
            }
            vec![]
        }
        Op::StdCall {
            dst,
            name,
            args,
            result_ty,
        } => {
            let arg_types: Vec<Option<IrType>> = args
                .iter()
                .map(|a| read_reg(state, func, *a, file, span, diagnostics))
                .collect();
            let Some(sig) = lookup_signature(name) else {
                set_poisoned(state, func, *dst);
                return vec![];
            };
            if args.len() != sig.params.len() {
                set_known(state, func, *dst, *result_ty);
                return vec![];
            }
            let mut concrete = Vec::with_capacity(arg_types.len());
            let mut all_typed = true;
            for arg_ty in &arg_types {
                match arg_ty {
                    Some(t) => concrete.push(*t),
                    None => all_typed = false,
                }
            }
            if all_typed {
                let arg0 = concrete.first().copied();
                for (idx, (actual, expected)) in concrete.iter().zip(sig.params.iter()).enumerate()
                {
                    if !std_param_accepts(*expected, *actual, arg0) {
                        push_once(
                            diagnostics,
                            Diagnostic::error(
                                "VM105",
                                file,
                                span,
                                format!(
                                    "Invalid argument {} type '{}' for StdCall '{}' in '{}'.",
                                    idx + 1,
                                    actual,
                                    name,
                                    func.name
                                ),
                                "Check standard library argument types.",
                            ),
                        );
                    }
                }
                if sig.matching_args && concrete.len() > 1 {
                    let first = concrete[0];
                    if concrete.iter().any(|t| *t != first) {
                        push_once(
                            diagnostics,
                            Diagnostic::error(
                                "VM105",
                                file,
                                span,
                                format!(
                                    "Arguments to StdCall '{}' must have matching types in '{}'.",
                                    name, func.name
                                ),
                                "Pass values of the same type to this standard library function.",
                            ),
                        );
                    }
                }
                match std_return_expectation(&sig, &concrete) {
                    Ok(StdReturnExpectation::Exact(expected)) => {
                        require_same_type(
                            file,
                            span,
                            func,
                            &format!("StdCall '{}' result", name),
                            *result_ty,
                            expected,
                            diagnostics,
                        );
                    }
                    Ok(StdReturnExpectation::MapContext) => {
                        if !matches!(result_ty, IrType::Map(_, _)) {
                            push_once(
                                diagnostics,
                                Diagnostic::error(
                                    "VM105",
                                    file,
                                    span,
                                    format!(
                                        "StdCall '{}' requires Map<K, V> result type, found '{}' in '{}'.",
                                        name, result_ty, func.name
                                    ),
                                    "Annotate the map variable with Map<K, V>.",
                                ),
                            );
                        }
                    }
                    Ok(StdReturnExpectation::TensorContext) => {
                        if !matches!(result_ty, IrType::Tensor(_)) {
                            push_once(
                                diagnostics,
                                Diagnostic::error(
                                    "VM105",
                                    file,
                                    span,
                                    format!(
                                        "StdCall '{}' requires Tensor<dtype> result type, found '{}' in '{}'.",
                                        name, result_ty, func.name
                                    ),
                                    "Annotate the tensor variable with Tensor<i32>, Tensor<f32>, or Tensor<f64>.",
                                ),
                            );
                        }
                    }
                    Err(reason) => {
                        push_once(
                            diagnostics,
                            Diagnostic::error(
                                "VM105",
                                file,
                                span,
                                format!(
                                    "Cannot resolve result type for StdCall '{}': {} in '{}'.",
                                    name, reason, func.name
                                ),
                                "Ensure arguments and result annotation determine a concrete type.",
                            ),
                        );
                    }
                }
            }
            set_known(state, func, *dst, *result_ty);
            vec![]
        }
        Op::MakeList {
            dst,
            elem_ty,
            elements,
        } => {
            let expected = elem_ty.to_ir_type();
            for el in elements {
                if let Some(actual) = read_reg(state, func, *el, file, span, diagnostics) {
                    require_same_type(
                        file,
                        span,
                        func,
                        "MakeList element",
                        actual,
                        expected,
                        diagnostics,
                    );
                }
            }
            set_known(state, func, *dst, IrType::List(*elem_ty));
            vec![]
        }
        Op::MakeMap {
            dst,
            key_ty,
            val_ty,
        } => {
            set_known(state, func, *dst, IrType::Map(*key_ty, *val_ty));
            vec![]
        }
        Op::IndexGet { dst, list, index } => {
            let list_ty = read_reg(state, func, *list, file, span, diagnostics);
            let index_ty = read_reg(state, func, *index, file, span, diagnostics);
            if let Some(it) = index_ty {
                require_same_type(
                    file,
                    span,
                    func,
                    "IndexGet index",
                    it,
                    IrType::I32,
                    diagnostics,
                );
            }
            match list_ty {
                Some(IrType::List(elem)) => {
                    set_known(state, func, *dst, elem.to_ir_type());
                }
                Some(other) => {
                    push_once(
                        diagnostics,
                        Diagnostic::error(
                            "VM105",
                            file,
                            span,
                            format!(
                                "IndexGet requires List<T>, found '{}' in '{}'.",
                                other, func.name
                            ),
                            "Index only List values.",
                        ),
                    );
                    set_poisoned(state, func, *dst);
                }
                None => set_poisoned(state, func, *dst),
            }
            vec![]
        }
        Op::IndexSet { slot, index, value } => {
            let slot_ty = if slot.0 < func.slot_count {
                func.slot_types.get(slot.0 as usize).copied()
            } else {
                None
            };
            let index_ty = read_reg(state, func, *index, file, span, diagnostics);
            let value_ty = read_reg(state, func, *value, file, span, diagnostics);
            if let Some(it) = index_ty {
                require_same_type(
                    file,
                    span,
                    func,
                    "IndexSet index",
                    it,
                    IrType::I32,
                    diagnostics,
                );
            }
            match slot_ty {
                Some(IrType::List(elem)) => {
                    if let Some(vt) = value_ty {
                        require_same_type(
                            file,
                            span,
                            func,
                            &format!("IndexSet value for '{}'", slot),
                            vt,
                            elem.to_ir_type(),
                            diagnostics,
                        );
                    }
                }
                Some(other) => {
                    push_once(
                        diagnostics,
                        Diagnostic::error(
                            "VM105",
                            file,
                            span,
                            format!(
                                "IndexSet requires List<T> slot, found '{}' in '{}'.",
                                other, func.name
                            ),
                            "Assign elements only to List slots.",
                        ),
                    );
                }
                None => {}
            }
            if slot.0 < func.slot_count && !state.slots.contains(&slot.0) {
                push_once(
                    diagnostics,
                    Diagnostic::error(
                        "VM105",
                        file,
                        span,
                        format!(
                            "Local slot '{}' is modified before assignment in function '{}'.",
                            slot, func.name
                        ),
                        "Assign every slot before modifying it.",
                    ),
                );
            }
            vec![]
        }
        Op::ListLen { dst, list } => {
            if let Some(ty) = read_reg(state, func, *list, file, span, diagnostics) {
                if !matches!(ty, IrType::List(_)) {
                    push_once(
                        diagnostics,
                        Diagnostic::error(
                            "VM105",
                            file,
                            span,
                            format!(
                                "ListLen requires List<T>, found '{}' in '{}'.",
                                ty, func.name
                            ),
                            "Pass a List<T> value to ListLen.",
                        ),
                    );
                }
            }
            set_known(state, func, *dst, IrType::I32);
            vec![]
        }
        Op::Show { src } => {
            if let Some(ty) = read_reg(state, func, *src, file, span, diagnostics) {
                if !is_printable(ty) {
                    push_once(
                        diagnostics,
                        Diagnostic::error(
                            "VM105",
                            file,
                            span,
                            format!(
                                "Show cannot display value of type '{}' in '{}'.",
                                ty, func.name
                            ),
                            "Display i32, f64, String, Bool, List, Map, or Tensor values.",
                        ),
                    );
                }
            }
            vec![]
        }
        Op::Jump { target } => vec![target.0 as usize],
        Op::Branch {
            cond,
            then_addr,
            else_addr,
        } => {
            if let Some(ty) = read_reg(state, func, *cond, file, span, diagnostics) {
                require_same_type(
                    file,
                    span,
                    func,
                    "Branch condition",
                    ty,
                    IrType::Bool,
                    diagnostics,
                );
            }
            vec![then_addr.0 as usize, else_addr.0 as usize]
        }
        Op::Ret { src } => {
            if let Some(reg) = src {
                if let Some(ty) = read_reg(state, func, *reg, file, span, diagnostics) {
                    if func.return_type != IrType::Unit && ty != func.return_type {
                        push_once(
                            diagnostics,
                            Diagnostic::error(
                                "VM105",
                                file,
                                span,
                                format!(
                                    "Ret value type '{}' does not match function '{}' return type '{}'.",
                                    ty, func.name, func.return_type
                                ),
                                "Return a value matching the function's return type.",
                            ),
                        );
                    }
                }
            }
            vec![]
        }
    }
}

pub fn format_const_idx(k: ConstIdx) -> String {
    k.to_string()
}

pub fn format_fn_idx(f: FnIdx) -> String {
    f.to_string()
}
