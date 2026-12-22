use std::collections::BTreeMap;
use std::sync::Arc;

use veyxon_diag::{Diagnostic, Span};
use veyxon_ir::IrConst;
use veyxon_runtime::Value;
use veyxon_std::NetworkPolicy;

use crate::bytecode::{BcInterpPart, BytecodeModule, Op};
use crate::validate::validate_bytecode;

#[derive(Debug, Clone, Copy)]
pub struct VmConfig {
    pub max_call_depth: usize,
    pub max_instructions: u64,
}

impl Default for VmConfig {
    fn default() -> Self {
        Self {
            max_call_depth: 256,
            max_instructions: 1_000_000,
        }
    }
}

struct Frame {
    func_idx: usize,
    pc: usize,
    regs: Vec<Value>,
    slots: Vec<Value>,
    return_dst: Option<u16>,
}

/// Safe register-based virtual machine for validated VEYXON bytecode.
pub struct Vm {
    config: VmConfig,
    net_policy: Arc<NetworkPolicy>,
    output: Vec<String>,
    executed_instructions: u64,
}

impl Vm {
    pub fn new(config: VmConfig) -> Self {
        Self {
            config,
            net_policy: NetworkPolicy::arc_default_deny(),
            output: Vec::new(),
            executed_instructions: 0,
        }
    }

    pub fn with_net_policy(mut self, policy: NetworkPolicy) -> Self {
        self.net_policy = Arc::new(policy);
        self
    }

    pub fn with_net_policy_arc(mut self, policy: Arc<NetworkPolicy>) -> Self {
        self.net_policy = policy;
        self
    }

    pub fn with_defaults() -> Self {
        Self::new(VmConfig::default())
    }

    pub fn output(&self) -> &[String] {
        &self.output
    }

    pub fn take_output(&mut self) -> Vec<String> {
        std::mem::take(&mut self.output)
    }

    pub fn executed_instructions(&self) -> u64 {
        self.executed_instructions
    }

    pub fn execute(&mut self, module: &BytecodeModule) -> Result<Value, Vec<Diagnostic>> {
        validate_bytecode(module)?;

        let file = &module.entry_file;
        let entry_idx = module.entry_func.0 as usize;
        let mut free_frames: Vec<Frame> = Vec::with_capacity(32);
        let mut arg_scratch: Vec<Value> = Vec::with_capacity(8);
        let mut frames = vec![acquire_frame(&mut free_frames, module, entry_idx, None)];

        while !frames.is_empty() {
            if self.executed_instructions >= self.config.max_instructions {
                let top = frames.last().unwrap();
                let f = &module.functions[top.func_idx];
                let span = f.code.get(top.pc).map(|i| i.span).unwrap_or(f.span);
                return Err(vec![Diagnostic::error(
                    "VM201",
                    file,
                    span,
                    format!(
                        "Execution limit ({} instructions) exceeded.",
                        self.config.max_instructions
                    ),
                    "Check for an infinite loop or increase the VM instruction limit.",
                )]);
            }

            let frame_idx = frames.len() - 1;
            let func_idx = frames[frame_idx].func_idx;
            let pc = frames[frame_idx].pc;
            let inst = &module.functions[func_idx].code[pc];
            let span = inst.span;
            self.executed_instructions += 1;

            match &inst.op {
                Op::LoadConst { dst, k } => {
                    let val = const_to_value(&module.constants[k.0 as usize]);
                    frames[frame_idx].regs[dst.0 as usize] = val;
                    frames[frame_idx].pc += 1;
                }
                Op::Move { dst, src } => {
                    let val = frames[frame_idx].regs[src.0 as usize].clone();
                    frames[frame_idx].regs[dst.0 as usize] = val;
                    frames[frame_idx].pc += 1;
                }
                Op::LoadSlot { dst, slot } => {
                    let val = frames[frame_idx].slots[slot.0 as usize].clone();
                    frames[frame_idx].regs[dst.0 as usize] = val;
                    frames[frame_idx].pc += 1;
                }
                Op::StoreSlot { slot, src, take } => {
                    let val = if *take {
                        std::mem::replace(&mut frames[frame_idx].regs[src.0 as usize], Value::Unit)
                            .into_detached()
                    } else {
                        frames[frame_idx].regs[src.0 as usize].detach_for_binding()
                    };
                    frames[frame_idx].slots[slot.0 as usize] = val;
                    frames[frame_idx].pc += 1;
                }
                Op::Neg { dst, src } => {
                    let val = match &frames[frame_idx].regs[src.0 as usize] {
                        Value::Int(n) => n.checked_neg().map(Value::Int).ok_or_else(|| {
                            vec![Diagnostic::error(
                                "R005",
                                file,
                                span,
                                format!("Integer overflow while negating '{}'.", n),
                                "The value exceeds the signed 32-bit integer range.",
                            )]
                        })?,
                        Value::Float(n) => Value::Float(-n),
                        other => {
                            return Err(vec![Diagnostic::error(
                                "R003",
                                file,
                                span,
                                format!("Cannot negate value of type '{}'.", other.type_name()),
                                "Unary '-' can only be used with numbers.",
                            )]);
                        }
                    };
                    frames[frame_idx].regs[dst.0 as usize] = val;
                    frames[frame_idx].pc += 1;
                }
                Op::Not { dst, src } => {
                    let val = match &frames[frame_idx].regs[src.0 as usize] {
                        Value::Bool(b) => Value::Bool(!b),
                        other => {
                            return Err(vec![Diagnostic::error(
                                "R003",
                                file,
                                span,
                                format!("Cannot apply 'not' to type '{}'.", other.type_name()),
                                "Use 'not' only with Bool values.",
                            )]);
                        }
                    };
                    frames[frame_idx].regs[dst.0 as usize] = val;
                    frames[frame_idx].pc += 1;
                }
                Op::Add { dst, a, b } => {
                    let l = &frames[frame_idx].regs[a.0 as usize];
                    let r = &frames[frame_idx].regs[b.0 as usize];
                    let res = match (l, r) {
                        (Value::Int(x), Value::Int(y)) => {
                            x.checked_add(*y).map(Value::Int).ok_or_else(|| {
                                vec![Diagnostic::error(
                                    "R005",
                                    file,
                                    span,
                                    format!("Integer overflow in '{} + {}'.", x, y),
                                    "Result exceeds the signed 32-bit integer range (i32).",
                                )]
                            })?
                        }
                        (Value::Float(x), Value::Float(y)) => Value::Float(x + y),
                        (Value::String(x), Value::String(y)) => {
                            Value::String(format!("{}{}", x, y))
                        }
                        _ => return Err(vec![type_err(file, span, "+", l, r)]),
                    };
                    frames[frame_idx].regs[dst.0 as usize] = res;
                    frames[frame_idx].pc += 1;
                }
                Op::Sub { dst, a, b } => {
                    let l = &frames[frame_idx].regs[a.0 as usize];
                    let r = &frames[frame_idx].regs[b.0 as usize];
                    let res = match (l, r) {
                        (Value::Int(x), Value::Int(y)) => {
                            x.checked_sub(*y).map(Value::Int).ok_or_else(|| {
                                vec![Diagnostic::error(
                                    "R005",
                                    file,
                                    span,
                                    format!("Integer overflow in '{} - {}'.", x, y),
                                    "Result exceeds the signed 32-bit integer range (i32).",
                                )]
                            })?
                        }
                        (Value::Float(x), Value::Float(y)) => Value::Float(x - y),
                        _ => return Err(vec![type_err(file, span, "-", l, r)]),
                    };
                    frames[frame_idx].regs[dst.0 as usize] = res;
                    frames[frame_idx].pc += 1;
                }
                Op::Mul { dst, a, b } => {
                    let l = &frames[frame_idx].regs[a.0 as usize];
                    let r = &frames[frame_idx].regs[b.0 as usize];
                    let res = match (l, r) {
                        (Value::Int(x), Value::Int(y)) => {
                            x.checked_mul(*y).map(Value::Int).ok_or_else(|| {
                                vec![Diagnostic::error(
                                    "R005",
                                    file,
                                    span,
                                    format!("Integer overflow in '{} * {}'.", x, y),
                                    "Result exceeds the signed 32-bit integer range (i32).",
                                )]
                            })?
                        }
                        (Value::Float(x), Value::Float(y)) => Value::Float(x * y),
                        _ => return Err(vec![type_err(file, span, "*", l, r)]),
                    };
                    frames[frame_idx].regs[dst.0 as usize] = res;
                    frames[frame_idx].pc += 1;
                }
                Op::Div { dst, a, b } => {
                    let l = &frames[frame_idx].regs[a.0 as usize];
                    let r = &frames[frame_idx].regs[b.0 as usize];
                    let res = match (l, r) {
                        (Value::Int(x), Value::Int(y)) => {
                            if *y == 0 {
                                return Err(vec![Diagnostic::error(
                                    "R006",
                                    file,
                                    span,
                                    format!("Division by zero in '{} / 0'.", x),
                                    "Ensure the divisor is not zero before dividing.",
                                )]);
                            }
                            x.checked_div(*y).map(Value::Int).ok_or_else(|| {
                                vec![Diagnostic::error(
                                    "R005",
                                    file,
                                    span,
                                    format!("Integer overflow in '{} / {}'.", x, y),
                                    "Result exceeds the signed 32-bit integer range (i32).",
                                )]
                            })?
                        }
                        (Value::Float(x), Value::Float(y)) => {
                            if *y == 0.0 {
                                return Err(vec![Diagnostic::error(
                                    "R006",
                                    file,
                                    span,
                                    format!("Division by zero in '{} / 0.0'.", x),
                                    "Ensure the divisor is not zero before dividing.",
                                )]);
                            }
                            Value::Float(x / y)
                        }
                        _ => return Err(vec![type_err(file, span, "/", l, r)]),
                    };
                    frames[frame_idx].regs[dst.0 as usize] = res;
                    frames[frame_idx].pc += 1;
                }
                Op::Mod { dst, a, b } => {
                    let l = &frames[frame_idx].regs[a.0 as usize];
                    let r = &frames[frame_idx].regs[b.0 as usize];
                    let res = match (l, r) {
                        (Value::Int(x), Value::Int(y)) => {
                            if *y == 0 {
                                return Err(vec![Diagnostic::error(
                                    "R006",
                                    file,
                                    span,
                                    format!("Remainder by zero in '{} % 0'.", x),
                                    "Ensure the divisor is not zero before using '%'.",
                                )]);
                            }
                            x.checked_rem(*y).map(Value::Int).ok_or_else(|| {
                                vec![Diagnostic::error(
                                    "R005",
                                    file,
                                    span,
                                    format!("Integer overflow in '{} % {}'.", x, y),
                                    "Result exceeds the signed 32-bit integer range (i32).",
                                )]
                            })?
                        }
                        (Value::Float(x), Value::Float(y)) => {
                            if *y == 0.0 {
                                return Err(vec![Diagnostic::error(
                                    "R006",
                                    file,
                                    span,
                                    format!("Remainder by zero in '{} % 0.0'.", x),
                                    "Ensure the divisor is not zero before using '%'.",
                                )]);
                            }
                            Value::Float(x % y)
                        }
                        _ => return Err(vec![type_err(file, span, "%", l, r)]),
                    };
                    frames[frame_idx].regs[dst.0 as usize] = res;
                    frames[frame_idx].pc += 1;
                }
                Op::Eq { dst, a, b }
                | Op::NotEq { dst, a, b }
                | Op::Lt { dst, a, b }
                | Op::LtEq { dst, a, b }
                | Op::Gt { dst, a, b }
                | Op::GtEq { dst, a, b } => {
                    let l = &frames[frame_idx].regs[a.0 as usize];
                    let r = &frames[frame_idx].regs[b.0 as usize];
                    let res = eval_cmp(&inst.op, l, r, file, span)?;
                    frames[frame_idx].regs[dst.0 as usize] = Value::Bool(res);
                    frames[frame_idx].pc += 1;
                }
                Op::Interpolate { dst, parts } => {
                    let mut s = String::with_capacity(parts.len() * 16);
                    let cur = &frames[frame_idx];
                    for p in parts {
                        match p {
                            BcInterpPart::Text(t) => s.push_str(t),
                            BcInterpPart::Reg(r) => {
                                cur.regs[r.0 as usize].write_display(&mut s);
                            }
                        }
                    }
                    frames[frame_idx].regs[dst.0 as usize] = Value::String(s);
                    frames[frame_idx].pc += 1;
                }
                Op::Call { dst, func, args } => {
                    if frames.len() >= self.config.max_call_depth {
                        let target_name = &module.functions[func.0 as usize].name;
                        return Err(vec![Diagnostic::error(
                            "R009",
                            file,
                            span,
                            format!(
                                "Maximum call depth ({}) exceeded calling '{}'.",
                                self.config.max_call_depth, target_name
                            ),
                            "Check for infinite recursion or missing base case.",
                        )]);
                    }
                    let callee_idx = func.0 as usize;
                    let target_fn = &module.functions[callee_idx];
                    let mut new_frame =
                        acquire_frame(&mut free_frames, module, callee_idx, Some(dst.0));
                    let caller = &mut frames[frame_idx];
                    caller.pc += 1;
                    for (slot, r) in target_fn.param_slots.iter().zip(args.iter()) {
                        new_frame.slots[slot.0 as usize] =
                            caller.regs[r.0 as usize].detach_for_binding();
                    }
                    frames.push(new_frame);
                }
                Op::StdCall {
                    dst,
                    name,
                    args,
                    result_ty,
                } => {
                    arg_scratch.clear();
                    let cur_regs = &frames[frame_idx].regs;
                    for r in args {
                        arg_scratch.push(cur_regs[r.0 as usize].clone());
                    }
                    let hint = match result_ty {
                        veyxon_ir::IrType::Tensor(dt) => {
                            veyxon_std::TensorDtypeExport::from_code(dt.code())
                        }
                        _ => None,
                    };
                    let res = veyxon_std::call_std_with_policy(
                        file,
                        name,
                        &arg_scratch,
                        hint,
                        &self.net_policy,
                        span,
                    )
                    .map_err(|d| vec![d])?;
                    arg_scratch.clear();
                    frames[frame_idx].regs[dst.0 as usize] = res;
                    frames[frame_idx].pc += 1;
                }
                Op::MakeList { dst, elements, .. } => {
                    let items: Vec<Value> = elements
                        .iter()
                        .map(|r| frames[frame_idx].regs[r.0 as usize].clone())
                        .collect();
                    frames[frame_idx].regs[dst.0 as usize] = Value::list(items);
                    frames[frame_idx].pc += 1;
                }
                Op::MakeMap { dst, .. } => {
                    frames[frame_idx].regs[dst.0 as usize] = Value::map(BTreeMap::new());
                    frames[frame_idx].pc += 1;
                }
                Op::IndexGet { dst, list, index } => {
                    let idx = match &frames[frame_idx].regs[index.0 as usize] {
                        Value::Int(n) => *n,
                        other => {
                            return Err(vec![Diagnostic::error(
                                "R003",
                                file,
                                span,
                                format!("List index must be 'i32', got '{}'.", other.type_name()),
                                "Use an integer index such as numbers[0].",
                            )]);
                        }
                    };
                    let Value::List(rc) = &frames[frame_idx].regs[list.0 as usize] else {
                        let actual = frames[frame_idx].regs[list.0 as usize].type_name();
                        return Err(vec![Diagnostic::error(
                            "R003",
                            file,
                            span,
                            format!("Cannot index into type '{}'.", actual),
                            "Indexing is only supported on List values.",
                        )]);
                    };
                    if idx < 0 {
                        return Err(vec![Diagnostic::error(
                            "R013",
                            file,
                            span,
                            format!("Negative list index '{}' is not supported.", idx),
                            "Use a zero-based non-negative index (0 or greater).",
                        )]);
                    }
                    let items = rc.borrow();
                    let u_idx = idx as usize;
                    let val = items.get(u_idx).cloned().ok_or_else(|| {
                        vec![Diagnostic::error(
                            "R013",
                            file,
                            span,
                            format!(
                                "List index {} is out of bounds for list of length {}.",
                                idx,
                                items.len()
                            ),
                            if items.is_empty() {
                                "The list is empty; no valid indexes exist.".to_string()
                            } else {
                                format!("Use an index between 0 and {}.", items.len() - 1)
                            },
                        )]
                    })?;
                    drop(items);
                    frames[frame_idx].regs[dst.0 as usize] = val;
                    frames[frame_idx].pc += 1;
                }
                Op::IndexSet { slot, index, value } => {
                    let idx = match &frames[frame_idx].regs[index.0 as usize] {
                        Value::Int(n) => *n,
                        other => {
                            return Err(vec![Diagnostic::error(
                                "R003",
                                file,
                                span,
                                format!("List index must be 'i32', got '{}'.", other.type_name()),
                                "Use an integer index such as numbers[0].",
                            )]);
                        }
                    };
                    let new_val = frames[frame_idx].regs[value.0 as usize].clone();
                    let rc = match &frames[frame_idx].slots[slot.0 as usize] {
                        Value::List(rc) => rc.clone(),
                        other => {
                            let actual = other.type_name();
                            return Err(vec![Diagnostic::error(
                                "R003",
                                file,
                                span,
                                format!("Cannot index into type '{}'.", actual),
                                "Index assignment is only supported on List values.",
                            )]);
                        }
                    };
                    let mut items = rc.borrow_mut();
                    if idx < 0 {
                        return Err(vec![Diagnostic::error(
                            "R013",
                            file,
                            span,
                            format!("Negative list index '{}' is not supported.", idx),
                            "Use a zero-based non-negative index (0 or greater).",
                        )]);
                    }
                    let u_idx = idx as usize;
                    if u_idx >= items.len() {
                        return Err(vec![Diagnostic::error(
                            "R013",
                            file,
                            span,
                            format!(
                                "List index {} is out of bounds for list of length {}.",
                                idx,
                                items.len()
                            ),
                            if items.is_empty() {
                                "The list is empty; no valid indexes exist.".to_string()
                            } else {
                                format!("Use an index between 0 and {}.", items.len() - 1)
                            },
                        )]);
                    }
                    items[u_idx] = new_val;
                    frames[frame_idx].pc += 1;
                }
                Op::ListLen { dst, list } => {
                    let Value::List(rc) = &frames[frame_idx].regs[list.0 as usize] else {
                        let actual = frames[frame_idx].regs[list.0 as usize].type_name();
                        return Err(vec![Diagnostic::error(
                            "R003",
                            file,
                            span,
                            format!("ListLen requires List, got '{}'.", actual),
                            "Use a List value.",
                        )]);
                    };
                    let len = i32::try_from(rc.borrow().len()).map_err(|_| {
                        vec![Diagnostic::error(
                            "R005",
                            file,
                            span,
                            "List length exceeds i32 range.",
                            "Use a shorter list.",
                        )]
                    })?;
                    frames[frame_idx].regs[dst.0 as usize] = Value::Int(len);
                    frames[frame_idx].pc += 1;
                }
                Op::Show { src } => {
                    let text = frames[frame_idx].regs[src.0 as usize].display_text();
                    self.output.push(text);
                    frames[frame_idx].pc += 1;
                }
                Op::Jump { target } => {
                    frames[frame_idx].pc = target.0 as usize;
                }
                Op::Branch {
                    cond,
                    then_addr,
                    else_addr,
                } => {
                    let b = match &frames[frame_idx].regs[cond.0 as usize] {
                        Value::Bool(b) => *b,
                        other => {
                            return Err(vec![Diagnostic::error(
                                "R003",
                                file,
                                span,
                                format!(
                                    "Branch condition must be Bool, got '{}'.",
                                    other.type_name()
                                ),
                                "Use a boolean condition for branches.",
                            )]);
                        }
                    };
                    frames[frame_idx].pc = if b {
                        then_addr.0 as usize
                    } else {
                        else_addr.0 as usize
                    };
                }
                Op::Ret { src } => {
                    let ret_val = match src {
                        Some(r) => std::mem::replace(
                            &mut frames[frame_idx].regs[r.0 as usize],
                            Value::Unit,
                        ),
                        None => Value::Unit,
                    };
                    let mut popped = frames.pop().unwrap();
                    let ret_dst = popped.return_dst;
                    popped.regs.clear();
                    popped.slots.clear();
                    if free_frames.len() < 64 {
                        free_frames.push(popped);
                    }
                    if let Some(caller) = frames.last_mut() {
                        if let Some(dst_reg) = ret_dst {
                            caller.regs[dst_reg as usize] = ret_val;
                        }
                    } else {
                        return Ok(ret_val);
                    }
                }
            }
        }

        Ok(Value::Unit)
    }
}

fn acquire_frame(
    pool: &mut Vec<Frame>,
    module: &BytecodeModule,
    func_idx: usize,
    return_dst: Option<u16>,
) -> Frame {
    let f = &module.functions[func_idx];
    let reg_count = f.reg_count as usize;
    let slot_count = f.slot_count as usize;
    if let Some(mut frame) = pool.pop() {
        frame.func_idx = func_idx;
        frame.pc = 0;
        frame.regs.clear();
        frame.regs.resize(reg_count, Value::Unit);
        frame.slots.clear();
        frame.slots.resize(slot_count, Value::Unit);
        frame.return_dst = return_dst;
        frame
    } else {
        Frame {
            func_idx,
            pc: 0,
            regs: vec![Value::Unit; reg_count],
            slots: vec![Value::Unit; slot_count],
            return_dst,
        }
    }
}

fn const_to_value(c: &IrConst) -> Value {
    match c {
        IrConst::I32(n) => Value::Int(*n),
        IrConst::F64(n) => Value::Float(*n),
        IrConst::String(s) => Value::String(s.clone()),
        IrConst::Bool(b) => Value::Bool(*b),
        IrConst::Unit => Value::Unit,
    }
}

fn eval_cmp(
    op: &Op,
    l: &Value,
    r: &Value,
    file: &str,
    span: Span,
) -> Result<bool, Vec<Diagnostic>> {
    let res = match (l, r, op) {
        (Value::Int(a), Value::Int(b), Op::Eq { .. }) => a == b,
        (Value::Int(a), Value::Int(b), Op::NotEq { .. }) => a != b,
        (Value::Int(a), Value::Int(b), Op::Lt { .. }) => a < b,
        (Value::Int(a), Value::Int(b), Op::LtEq { .. }) => a <= b,
        (Value::Int(a), Value::Int(b), Op::Gt { .. }) => a > b,
        (Value::Int(a), Value::Int(b), Op::GtEq { .. }) => a >= b,

        (Value::Float(a), Value::Float(b), Op::Eq { .. }) => a == b,
        (Value::Float(a), Value::Float(b), Op::NotEq { .. }) => a != b,
        (Value::Float(a), Value::Float(b), Op::Lt { .. }) => a < b,
        (Value::Float(a), Value::Float(b), Op::LtEq { .. }) => a <= b,
        (Value::Float(a), Value::Float(b), Op::Gt { .. }) => a > b,
        (Value::Float(a), Value::Float(b), Op::GtEq { .. }) => a >= b,

        (Value::String(a), Value::String(b), Op::Eq { .. }) => a == b,
        (Value::String(a), Value::String(b), Op::NotEq { .. }) => a != b,

        (Value::Bool(a), Value::Bool(b), Op::Eq { .. }) => a == b,
        (Value::Bool(a), Value::Bool(b), Op::NotEq { .. }) => a != b,

        (Value::List(a), Value::List(b), Op::Eq { .. }) => a == b,
        (Value::List(a), Value::List(b), Op::NotEq { .. }) => a != b,
        (Value::Map(a), Value::Map(b), Op::Eq { .. }) => a == b,
        (Value::Map(a), Value::Map(b), Op::NotEq { .. }) => a != b,

        _ => return Err(vec![type_err(file, span, "comparison", l, r)]),
    };
    Ok(res)
}

fn type_err(file: &str, span: Span, op: &str, l: &Value, r: &Value) -> Diagnostic {
    Diagnostic::error(
        "R003",
        file,
        span,
        format!(
            "Cannot apply '{}' to '{}' and '{}'.",
            op,
            l.type_name(),
            r.type_name()
        ),
        "Use matching, compatible types on both sides.",
    )
}
