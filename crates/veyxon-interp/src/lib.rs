use std::collections::HashSet;
use std::sync::Arc;

use veyxon_diag::{Diagnostic, Span};
use veyxon_runtime::{
    numeric_arith, numeric_cmp, promoted_numeric_type_name, ArithError, Environment, FunctionValue,
    Value,
};
use veyxon_std::{call_std_with_policy, is_std_module, lookup_signature, NetworkPolicy};
use veyxon_syntax::{BinOp, Expr, ForTarget, Program, Stmt, StringPart, UnaryOp};

enum ControlFlow {
    None,
    Break,
    Continue,
    Return(Value),
}

/// Tree-walk AST interpreter for VEYXON.
pub struct Interpreter {
    file: String,
    env: Environment,
    imported_std: HashSet<String>,
    net_policy: Arc<NetworkPolicy>,
    test_mode: bool,
    output: Vec<String>,
    call_depth: usize,
    steps: u64,
    max_steps: u64,
}

const MAX_CALL_DEPTH: usize = 256;
/// Default interpreter step limit (configurable via `with_max_steps` /
/// CLI `--max-steps`); high enough for fib(25), still bounds infinite loops.
const DEFAULT_MAX_STEPS: u64 = 100_000_000;

fn tensor_dtype_from_annotation(
    ann: &veyxon_syntax::TypeAnnotation,
) -> Option<veyxon_std::TensorDtypeExport> {
    if ann.name != "Tensor" || ann.type_args.len() != 1 {
        return None;
    }
    let dt = &ann.type_args[0];
    if !dt.type_args.is_empty() {
        return None;
    }
    veyxon_std::TensorDtypeExport::from_name(&dt.name)
}

impl Interpreter {
    pub fn new(file: impl Into<String>) -> Self {
        let file = file.into();
        let env = Environment::new(file.clone());
        Self {
            file,
            env,
            imported_std: HashSet::new(),
            net_policy: NetworkPolicy::arc_default_deny(),
            test_mode: false,
            output: Vec::new(),
            call_depth: 0,
            steps: 0,
            max_steps: DEFAULT_MAX_STEPS,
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

    pub fn with_max_steps(mut self, max_steps: u64) -> Self {
        self.max_steps = max_steps;
        self
    }

    pub fn with_test_builtins(mut self) -> Self {
        self.test_mode = true;
        self
    }

    /// Call a zero-parameter function by name (used by the built-in test runner).
    pub fn call_named_zero_arg(&mut self, name: &str, span: Span) -> Result<Value, Diagnostic> {
        self.eval_call(name, &[], span)
    }

    pub fn execute(&mut self, program: &Program) -> Result<(), Diagnostic> {
        for stmt in &program.statements {
            match self.exec_stmt(stmt)? {
                ControlFlow::None => {}
                ControlFlow::Break => {
                    return Err(Diagnostic::error(
                        "R014",
                        &self.file,
                        stmt_span(stmt),
                        "'break' can only be used inside a loop.",
                        "Remove 'break' or place it inside a 'while', 'for', or 'repeat' loop.",
                    ));
                }
                ControlFlow::Continue => {
                    return Err(Diagnostic::error(
                        "R014",
                        &self.file,
                        stmt_span(stmt),
                        "'continue' can only be used inside a loop.",
                        "Remove 'continue' or place it inside a 'while', 'for', or 'repeat' loop.",
                    ));
                }
                ControlFlow::Return(_) => {
                    return Err(Diagnostic::error(
                        "R008",
                        &self.file,
                        stmt_span(stmt),
                        "'return' can only be used inside a function.",
                        "Remove 'return' here or move this code inside a 'function ... end' block.",
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn output(&self) -> &[String] {
        &self.output
    }

    pub fn take_output(&mut self) -> Vec<String> {
        std::mem::take(&mut self.output)
    }

    fn tick_step(&mut self, span: Span) -> Result<(), Diagnostic> {
        self.steps += 1;
        if self.steps > self.max_steps {
            return Err(Diagnostic::error(
                "R015",
                &self.file,
                span,
                format!("Execution limit ({} steps) exceeded.", self.max_steps),
                "Check for an infinite loop or increase the interpreter step limit.",
            ));
        }
        Ok(())
    }

    fn eval_var_initializer(
        &mut self,
        ty: Option<&veyxon_syntax::TypeAnnotation>,
        value: &Expr,
    ) -> Result<Value, Diagnostic> {
        if let (
            Some(ann),
            Expr::Call {
                callee,
                args,
                span: call_span,
            },
        ) = (ty, value)
        {
            if matches!(
                callee.as_str(),
                "tensor.zeros" | "tensor.ones" | "tensor.full" | "tensor.from_list"
            ) {
                if let Some(dt) = tensor_dtype_from_annotation(ann) {
                    let mut vals = Vec::with_capacity(args.len());
                    for a in args {
                        vals.push(self.eval_expr(a)?);
                    }
                    return call_std_with_policy(
                        &self.file,
                        callee,
                        &vals,
                        Some(dt),
                        &self.net_policy,
                        *call_span,
                    );
                }
            }
        }
        self.eval_expr(value)
    }

    fn exec_stmt(&mut self, stmt: &Stmt) -> Result<ControlFlow, Diagnostic> {
        self.tick_step(stmt_span(stmt))?;
        match stmt {
            // Desugared away at parse time (v1.2); never reaches the interpreter.
            Stmt::StructDecl { .. } | Stmt::FieldAssign { .. } | Stmt::Import { .. } => {
                Ok(ControlFlow::None)
            }
            Stmt::VarDecl {
                mutable,
                name,
                ty,
                value,
                span,
            } => {
                let val = self.eval_var_initializer(ty.as_ref(), value)?;
                if *mutable {
                    let ty_name = ty.as_ref().map(|t| t.display_name());
                    self.env
                        .define_var(name.clone(), val, true, ty_name, *span)?;
                } else if ty.is_none() && self.env.exists(name) {
                    self.env.assign(name, val, *span)?;
                } else {
                    let ty_name = ty.as_ref().map(|t| t.display_name());
                    self.env
                        .define_var(name.clone(), val, false, ty_name, *span)?;
                }
                Ok(ControlFlow::None)
            }
            Stmt::IndexAssign {
                target,
                index,
                value,
                span,
            } => {
                let idx_val = self.eval_expr(index)?;
                let idx = match idx_val {
                    Value::Int(n) => n,
                    other => {
                        return Err(Diagnostic::error(
                            "R003",
                            &self.file,
                            *span,
                            format!("List index must be 'i32', got '{}'.", other.type_name()),
                            "Use an integer index such as numbers[0].",
                        ));
                    }
                };
                let new_val = self.eval_expr(value)?;
                self.env.update_list_index(target, idx, new_val, *span)?;
                Ok(ControlFlow::None)
            }
            Stmt::Show { value, .. } => {
                let val = self.eval_expr(value)?;
                self.output.push(val.display_text());
                Ok(ControlFlow::None)
            }
            Stmt::If {
                condition,
                then_body,
                else_ifs,
                else_body,
                span,
            } => {
                let flag = self.eval_bool_condition(condition, "if", *span)?;
                if flag {
                    return self.exec_block(then_body);
                }
                for (elif_cond, elif_body) in else_ifs {
                    if self.eval_bool_condition(elif_cond, "else if", *span)? {
                        return self.exec_block(elif_body);
                    }
                }
                if let Some(body) = else_body {
                    self.exec_block(body)
                } else {
                    Ok(ControlFlow::None)
                }
            }
            Stmt::Repeat { count, body, span } => {
                let val = self.eval_expr(count)?;
                let times = match val {
                    Value::Int(n) if n >= 0 => n,
                    Value::Int(n) => {
                        return Err(Diagnostic::error(
                            "R003",
                            &self.file,
                            *span,
                            format!("'repeat' count cannot be negative (got {}).", n),
                            "Use 0 or a positive integer for the repeat count.",
                        ));
                    }
                    other => {
                        return Err(Diagnostic::error(
                            "R003",
                            &self.file,
                            *span,
                            format!(
                                "'repeat' count must be an i32 integer, got '{}' ({}).",
                                other.type_name(),
                                other.display_text()
                            ),
                            "Use an integer like: repeat 5 times ... end",
                        ));
                    }
                };
                for _ in 0..times {
                    match self.exec_block(body)? {
                        ControlFlow::None | ControlFlow::Continue => {}
                        ControlFlow::Break => break,
                        ControlFlow::Return(v) => return Ok(ControlFlow::Return(v)),
                    }
                }
                Ok(ControlFlow::None)
            }
            Stmt::While {
                condition,
                body,
                span,
            } => {
                while self.eval_bool_condition(condition, "while", *span)? {
                    self.tick_step(*span)?;
                    match self.exec_block(body)? {
                        ControlFlow::None | ControlFlow::Continue => {}
                        ControlFlow::Break => break,
                        ControlFlow::Return(v) => return Ok(ControlFlow::Return(v)),
                    }
                }
                Ok(ControlFlow::None)
            }
            Stmt::For {
                var_name,
                iter,
                body,
                span,
            } => {
                match iter {
                    ForTarget::Expr(expr) => {
                        let list_val = self.eval_expr(expr)?;
                        if !matches!(list_val, Value::List(_)) {
                            return Err(Diagnostic::error(
                                "R003",
                                &self.file,
                                *span,
                                format!(
                                    "Cannot iterate over type '{}' in 'for' loop.",
                                    list_val.type_name()
                                ),
                                "Use a List or integer range (e.g., '1..5') in 'for'.",
                            ));
                        }
                        let Value::List(rc) = list_val.into_detached() else {
                            unreachable!();
                        };
                        let len = rc.borrow().len();
                        for idx in 0..len {
                            let item = rc.borrow()[idx].clone();
                            self.tick_step(*span)?;
                            self.env.push_scope();
                            if let Err(e) =
                                self.env
                                    .define_var(var_name.clone(), item, false, None, *span)
                            {
                                self.env.pop_scope();
                                return Err(e);
                            }
                            let flow = self.exec_block(body);
                            self.env.pop_scope();
                            match flow? {
                                ControlFlow::None | ControlFlow::Continue => {}
                                ControlFlow::Break => break,
                                ControlFlow::Return(v) => return Ok(ControlFlow::Return(v)),
                            }
                        }
                    }
                    ForTarget::Range {
                        start,
                        end,
                        inclusive,
                    } => {
                        let s_val = self.eval_expr(start)?;
                        let e_val = self.eval_expr(end)?;
                        // Bounds promote to i64 when either side is i64;
                        // the loop variable keeps that type.
                        let wide =
                            matches!(s_val, Value::Int64(_)) || matches!(e_val, Value::Int64(_));
                        let to_i64 = |v: &Value| match v {
                            Value::Int(n) => Some(i64::from(*n)),
                            Value::Int64(n) => Some(*n),
                            _ => None,
                        };
                        let (Some(mut cur), Some(end_n)) = (to_i64(&s_val), to_i64(&e_val)) else {
                            return Err(Diagnostic::error(
                                "R003",
                                &self.file,
                                *span,
                                "Range bounds must be i32 or i64 integers.",
                                "Use integer expressions like 'for i in 1..5'.",
                            ));
                        };
                        loop {
                            let in_range = if *inclusive {
                                cur <= end_n
                            } else {
                                cur < end_n
                            };
                            if !in_range {
                                break;
                            }
                            self.tick_step(*span)?;
                            self.env.push_scope();
                            let iter_val = if wide {
                                Value::Int64(cur)
                            } else {
                                Value::Int(cur as i32)
                            };
                            if let Err(e) =
                                self.env
                                    .define_var(var_name.clone(), iter_val, false, None, *span)
                            {
                                self.env.pop_scope();
                                return Err(e);
                            }
                            let flow = self.exec_block(body);
                            self.env.pop_scope();
                            match flow? {
                                ControlFlow::None | ControlFlow::Continue => {}
                                ControlFlow::Break => break,
                                ControlFlow::Return(v) => return Ok(ControlFlow::Return(v)),
                            }
                            if cur < end_n {
                                cur += 1;
                            } else {
                                break;
                            }
                        }
                    }
                }
                Ok(ControlFlow::None)
            }
            Stmt::Break { .. } => Ok(ControlFlow::Break),
            Stmt::Continue { .. } => Ok(ControlFlow::Continue),
            Stmt::Function {
                name,
                params,
                return_ty,
                body,
                ..
            } => {
                self.env.define_function(FunctionValue {
                    name: name.clone(),
                    params: params.clone(),
                    return_ty: return_ty.clone(),
                    body: body.clone(),
                });
                Ok(ControlFlow::None)
            }
            Stmt::Use { .. } => {
                // Imports are resolved by `veyxon_syntax::loader` before execution.
                Ok(ControlFlow::None)
            }
            Stmt::UseStd { module, span } => {
                if !is_std_module(module) {
                    return Err(Diagnostic::error(
                        "R011",
                        &self.file,
                        *span,
                        format!("Unknown standard library module '{}'.", module),
                        format!(
                            "Available standard library modules are: math, string, time, list, map, io, convert, json, fs, env, net, http, crypto, tensor. For a local file, use quotes: use \"{}.vy\".",
                            module
                        ),
                    ));
                }
                self.imported_std.insert(module.clone());
                Ok(ControlFlow::None)
            }
            Stmt::Return { value, span } => {
                if self.call_depth == 0 {
                    return Err(Diagnostic::error(
                        "R008",
                        &self.file,
                        *span,
                        "'return' can only be used inside a function.",
                        "Remove 'return' here or move this code inside a 'function ... end' block.",
                    ));
                }
                let val = match value {
                    Some(expr) => self.eval_expr(expr)?,
                    None => Value::Unit,
                };
                Ok(ControlFlow::Return(val))
            }
            Stmt::Expr { expr, .. } => {
                let _ = self.eval_expr(expr)?;
                Ok(ControlFlow::None)
            }
        }
    }

    fn exec_block(&mut self, stmts: &[Stmt]) -> Result<ControlFlow, Diagnostic> {
        self.env.push_scope();
        let mut flow = ControlFlow::None;
        for stmt in stmts {
            match self.exec_stmt(stmt) {
                Ok(ControlFlow::None) => {}
                Ok(other) => {
                    flow = other;
                    break;
                }
                Err(e) => {
                    self.env.pop_scope();
                    return Err(e);
                }
            }
        }
        self.env.pop_scope();
        Ok(flow)
    }

    fn eval_expr(&mut self, expr: &Expr) -> Result<Value, Diagnostic> {
        match expr {
            // Desugared away at parse time (v1.2); never reaches the interpreter.
            Expr::Field { span, .. }
            | Expr::ErrorValue { span, .. }
            | Expr::IsError { span, .. } => Err(Diagnostic::error(
                "R039",
                &self.file,
                *span,
                "Internal error: v1.2 syntax was not desugared.".to_string(),
                "Please report this as a VEYXON bug.".to_string(),
            )),
            Expr::Int { value, span } => match value.parse::<i64>() {
                Ok(n) => Ok(match i32::try_from(n) {
                    Ok(v) => Value::Int(v),
                    Err(_) => Value::Int64(n),
                }),
                Err(_) => Err(Diagnostic::error(
                    "R005",
                    &self.file,
                    *span,
                    format!(
                        "Integer literal '{}' is out of range for i64 ({}..={}).",
                        value,
                        i64::MIN,
                        i64::MAX
                    ),
                    "Use an integer within the signed 64-bit range.",
                )),
            },
            Expr::Float { value, span } => value.parse::<f64>().map(Value::Float).map_err(|_| {
                Diagnostic::error(
                    "R003",
                    &self.file,
                    *span,
                    format!("Invalid decimal literal '{}'.", value),
                    "Check the number format (e.g., 3.14).",
                )
            }),
            Expr::Bool { value, .. } => Ok(Value::Bool(*value)),
            Expr::List { elements, .. } => {
                let mut items = Vec::with_capacity(elements.len());
                for e in elements {
                    items.push(self.eval_expr(e)?);
                }
                Ok(Value::list(normalize_list_items(items)))
            }
            Expr::Index {
                target,
                index,
                span,
            } => {
                let list_val = self.eval_expr(target)?;
                let idx_val = self.eval_expr(index)?;
                let idx = match idx_val {
                    Value::Int(n) => n,
                    other => {
                        return Err(Diagnostic::error(
                            "R003",
                            &self.file,
                            *span,
                            format!("List index must be 'i32', got '{}'.", other.type_name()),
                            "Use an integer index such as numbers[0].",
                        ));
                    }
                };
                let Value::List(rc) = list_val else {
                    return Err(Diagnostic::error(
                        "R003",
                        &self.file,
                        *span,
                        format!("Cannot index into type '{}'.", list_val.type_name()),
                        "Indexing is only supported on List values.",
                    ));
                };
                if idx < 0 {
                    return Err(Diagnostic::error(
                        "R013",
                        &self.file,
                        *span,
                        format!("Negative list index '{}' is not supported.", idx),
                        "Use a zero-based non-negative index (0 or greater).",
                    ));
                }
                let items = rc.borrow();
                let u_idx = idx as usize;
                items.get(u_idx).cloned().ok_or_else(|| {
                    Diagnostic::error(
                        "R013",
                        &self.file,
                        *span,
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
                    )
                })
            }
            Expr::String { value, .. } => Ok(Value::String(value.clone())),
            Expr::InterpolatedString { parts, .. } => {
                let mut out = String::new();
                for part in parts {
                    match part {
                        StringPart::Text(t) => out.push_str(t),
                        StringPart::Expr(e) => {
                            let val = self.eval_expr(e)?;
                            out.push_str(&val.display_text());
                        }
                    }
                }
                Ok(Value::String(out))
            }
            Expr::Ident { name, span } => self.env.get(name, *span),
            Expr::Unary { op, expr, span } => {
                let val = self.eval_expr(expr)?;
                match op {
                    UnaryOp::Neg => match val {
                        Value::Int(n) => n.checked_neg().map(Value::Int).ok_or_else(|| {
                            Diagnostic::error(
                                "R005",
                                &self.file,
                                *span,
                                format!("Integer overflow while negating '{}'.", n),
                                "The value exceeds the signed 32-bit integer range.",
                            )
                        }),
                        Value::Int64(n) => n.checked_neg().map(Value::Int64).ok_or_else(|| {
                            Diagnostic::error(
                                "R005",
                                &self.file,
                                *span,
                                format!("Integer overflow while negating '{}'.", n),
                                "The value exceeds the signed 64-bit integer range (i64).",
                            )
                        }),
                        Value::Float32(n) => Ok(Value::Float32(-n)),
                        Value::Float(n) => Ok(Value::Float(-n)),
                        other => Err(Diagnostic::error(
                            "R003",
                            &self.file,
                            *span,
                            format!(
                                "Cannot negate value of type '{}' ({}).",
                                other.type_name(),
                                other.display_text()
                            ),
                            "Unary '-' can only be used with numbers.",
                        )),
                    },
                    UnaryOp::Not => match val {
                        Value::Bool(b) => Ok(Value::Bool(!b)),
                        other => Err(Diagnostic::error(
                            "R003",
                            &self.file,
                            *span,
                            format!(
                                "Cannot apply 'not' to type '{}' ({}).",
                                other.type_name(),
                                other.display_text()
                            ),
                            "Use 'not' only with Bool values.",
                        )),
                    },
                }
            }
            Expr::Binary {
                left,
                op: BinOp::And,
                right,
                span,
            } => {
                let l = self.eval_expr(left)?;
                let lb = match l {
                    Value::Bool(b) => b,
                    other => {
                        return Err(Diagnostic::error(
                            "R003",
                            &self.file,
                            *span,
                            format!(
                                "Left operand of 'and' must be Bool, got '{}' ({}).",
                                other.type_name(),
                                other.display_text()
                            ),
                            "Use Bool expressions on both sides of 'and'.",
                        ));
                    }
                };
                if !lb {
                    return Ok(Value::Bool(false)); // short-circuit
                }
                let r = self.eval_expr(right)?;
                match r {
                    Value::Bool(b) => Ok(Value::Bool(b)),
                    other => Err(Diagnostic::error(
                        "R003",
                        &self.file,
                        *span,
                        format!(
                            "Right operand of 'and' must be Bool, got '{}' ({}).",
                            other.type_name(),
                            other.display_text()
                        ),
                        "Use Bool expressions on both sides of 'and'.",
                    )),
                }
            }
            Expr::Binary {
                left,
                op: BinOp::Or,
                right,
                span,
            } => {
                let l = self.eval_expr(left)?;
                let lb = match l {
                    Value::Bool(b) => b,
                    other => {
                        return Err(Diagnostic::error(
                            "R003",
                            &self.file,
                            *span,
                            format!(
                                "Left operand of 'or' must be Bool, got '{}' ({}).",
                                other.type_name(),
                                other.display_text()
                            ),
                            "Use Bool expressions on both sides of 'or'.",
                        ));
                    }
                };
                if lb {
                    return Ok(Value::Bool(true)); // short-circuit
                }
                let r = self.eval_expr(right)?;
                match r {
                    Value::Bool(b) => Ok(Value::Bool(b)),
                    other => Err(Diagnostic::error(
                        "R003",
                        &self.file,
                        *span,
                        format!(
                            "Right operand of 'or' must be Bool, got '{}' ({}).",
                            other.type_name(),
                            other.display_text()
                        ),
                        "Use Bool expressions on both sides of 'or'.",
                    )),
                }
            }
            Expr::Binary {
                left,
                op,
                right,
                span,
            } => {
                let l = self.eval_expr(left)?;
                let r = self.eval_expr(right)?;
                self.eval_binary(l, *op, r, *span)
            }
            Expr::Call { callee, args, span } => self.eval_call(callee, args, *span),
        }
    }

    fn eval_binary(
        &self,
        left: Value,
        op: BinOp,
        right: Value,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        // Arithmetic with numeric promotion + checked integer overflow.
        if matches!(
            op,
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod
        ) {
            if let (Value::String(a), BinOp::Add, Value::String(b)) = (&left, op, &right) {
                let mut out = String::with_capacity(a.len() + b.len());
                out.push_str(a);
                out.push_str(b);
                return Ok(Value::String(out));
            }
            let op_char = op_symbol(op).chars().next().unwrap();
            return match numeric_arith(op_char, &left, &right) {
                Some(Ok(v)) => Ok(v),
                Some(Err(ArithError::Overflow)) => Err(Diagnostic::error(
                    "R005",
                    &self.file,
                    span,
                    format!(
                        "Integer overflow in '{} {} {}'.",
                        left.display_text(),
                        op_char,
                        right.display_text()
                    ),
                    format!("Result exceeds the {} integer range.", left.type_name()),
                )),
                Some(Err(ArithError::DivZero)) => Err(Diagnostic::error(
                    "R006",
                    &self.file,
                    span,
                    format!(
                        "{} by zero in '{} {} {}'.",
                        if op_char == '%' {
                            "Remainder"
                        } else {
                            "Division"
                        },
                        left.display_text(),
                        op_char,
                        right.display_text()
                    ),
                    "Ensure the divisor is not zero before dividing.",
                )),
                None => Err(Diagnostic::error(
                    "R003",
                    &self.file,
                    span,
                    format!(
                        "Cannot apply '{}' to '{}' and '{}'.",
                        op_symbol(op),
                        left.type_name(),
                        right.type_name()
                    ),
                    "Use numeric operands (mixed numerics promote), or two 'String' values for '+'.",
                )),
            };
        }

        // Comparisons with numeric promotion.
        if let Some(res) = numeric_cmp(op_symbol(op), &left, &right) {
            return Ok(Value::Bool(res));
        }

        match (left, op, right) {
            (Value::String(a), BinOp::Eq, Value::String(b)) => Ok(Value::Bool(a == b)),
            (Value::String(a), BinOp::NotEq, Value::String(b)) => Ok(Value::Bool(a != b)),
            (Value::Bool(a), BinOp::Eq, Value::Bool(b)) => Ok(Value::Bool(a == b)),
            (Value::Bool(a), BinOp::NotEq, Value::Bool(b)) => Ok(Value::Bool(a != b)),
            (Value::List(a), BinOp::Eq, Value::List(b)) => Ok(Value::Bool(a == b)),
            (Value::List(a), BinOp::NotEq, Value::List(b)) => Ok(Value::Bool(a != b)),
            (Value::Map(a), BinOp::Eq, Value::Map(b)) => Ok(Value::Bool(a == b)),
            (Value::Map(a), BinOp::NotEq, Value::Map(b)) => Ok(Value::Bool(a != b)),
            (l, op, r) => Err(Diagnostic::error(
                "R003",
                &self.file,
                span,
                format!(
                    "Cannot apply '{}' to '{}' and '{}'.",
                    op_symbol(op),
                    l.type_name(),
                    r.type_name()
                ),
                "Use matching, compatible types on both sides of the operator.",
            )),
        }
    }

    fn eval_bool_condition(
        &mut self,
        expr: &Expr,
        keyword: &str,
        span: Span,
    ) -> Result<bool, Diagnostic> {
        match self.eval_expr(expr)? {
            Value::Bool(b) => Ok(b),
            other => Err(Diagnostic::error(
                "R003",
                &self.file,
                span,
                format!(
                    "'{}' condition must be Bool, got '{}' ({}).",
                    keyword,
                    other.type_name(),
                    other.display_text()
                ),
                format!(
                    "Use a Bool value or comparison expression for '{}'.",
                    keyword
                ),
            )),
        }
    }

    fn eval_call(&mut self, callee: &str, args: &[Expr], span: Span) -> Result<Value, Diagnostic> {
        let mut evaluated_args = Vec::with_capacity(args.len());
        for arg in args {
            evaluated_args.push(self.eval_expr(arg)?);
        }

        if self.test_mode && (callee == "assert" || callee == "assert_eq") {
            return self.eval_test_builtin(callee, &evaluated_args, span);
        }

        if let Some((module, _)) = callee.split_once('.') {
            if !is_std_module(module) {
                return Err(Diagnostic::error(
                    "R011",
                    &self.file,
                    span,
                    format!("Unknown standard library module '{}'.", module),
                    "Available standard library modules are: math, string, time, list, map, io, convert, json, fs, env, net, http, crypto, tensor.",
                ));
            }
            if !self.imported_std.contains(module) {
                return Err(Diagnostic::error(
                    "R012",
                    &self.file,
                    span,
                    format!(
                        "Module '{}' is not imported. Add 'use {}' before calling '{}'.",
                        module, module, callee
                    ),
                    format!("Add 'use {}' at the top of the file.", module),
                ));
            }
            if lookup_signature(callee).is_some_and(|s| s.mutates_first_arg) {
                match args.first() {
                    Some(Expr::Ident { name, .. }) => {
                        if self.env.is_mutable(name) == Some(false) {
                            return Err(Diagnostic::error(
                                "R002",
                                &self.file,
                                span,
                                format!("Cannot mutate immutable collection '{}'.", name),
                                format!("Declare it as mutable using: var {} = ...", name),
                            ));
                        }
                    }
                    _ => {
                        return Err(Diagnostic::error(
                            "R003",
                            &self.file,
                            span,
                            format!(
                                "First argument to '{}' must be a mutable collection variable.",
                                callee
                            ),
                            "Store the collection in a 'var' variable before mutating it.",
                        ));
                    }
                }
            }
            return call_std_with_policy(
                &self.file,
                callee,
                &evaluated_args,
                None,
                &self.net_policy,
                span,
            );
        }

        let func = self.env.get_function(callee, span)?;
        if evaluated_args.len() != func.params.len() {
            return Err(Diagnostic::error(
                "R007",
                &self.file,
                span,
                format!(
                    "Function '{}' expects {} argument(s), but {} were provided.",
                    callee,
                    func.params.len(),
                    evaluated_args.len()
                ),
                format!(
                    "Pass exactly {} argument(s) to '{}'.",
                    func.params.len(),
                    callee
                ),
            ));
        }

        if self.call_depth >= MAX_CALL_DEPTH {
            return Err(Diagnostic::error(
                "R009",
                &self.file,
                span,
                format!(
                    "Maximum call depth ({}) exceeded calling '{}'.",
                    MAX_CALL_DEPTH, callee
                ),
                "Check for infinite recursion or missing base case.",
            ));
        }

        self.call_depth += 1;
        self.env.push_scope();
        for (param, val) in func.params.iter().zip(evaluated_args) {
            let ty_name = param.ty.as_ref().map(|t| t.display_name());
            if let Err(e) = self
                .env
                .define_var(param.name.clone(), val, false, ty_name, param.span)
            {
                self.env.pop_scope();
                self.call_depth -= 1;
                return Err(e);
            }
        }

        let mut return_value = Value::Unit;
        for stmt in &func.body {
            match self.exec_stmt(stmt) {
                Ok(ControlFlow::None) => {}
                Ok(ControlFlow::Return(v)) => {
                    return_value = v;
                    break;
                }
                Ok(ControlFlow::Break) => {
                    self.env.pop_scope();
                    self.call_depth -= 1;
                    return Err(Diagnostic::error(
                        "R014",
                        &self.file,
                        stmt_span(stmt),
                        "'break' can only be used inside a loop.",
                        "Place 'break' inside a 'while', 'for', or 'repeat' loop.",
                    ));
                }
                Ok(ControlFlow::Continue) => {
                    self.env.pop_scope();
                    self.call_depth -= 1;
                    return Err(Diagnostic::error(
                        "R014",
                        &self.file,
                        stmt_span(stmt),
                        "'continue' can only be used inside a loop.",
                        "Place 'continue' inside a 'while', 'for', or 'repeat' loop.",
                    ));
                }
                Err(e) => {
                    self.env.pop_scope();
                    self.call_depth -= 1;
                    return Err(e);
                }
            }
        }

        self.env.pop_scope();
        self.call_depth -= 1;
        if let Some(ann) = &func.return_ty {
            let expected = ann.display_name();
            return match return_value.coerce_to_type_name(&expected) {
                Some(v) => Ok(v),
                None => Err(Diagnostic::error(
                    "R003",
                    &self.file,
                    span,
                    format!(
                        "Return type mismatch in '{}': annotated '-> {}', got '{}' ({}).",
                        callee,
                        expected,
                        return_value.type_name(),
                        return_value.display_text()
                    ),
                    format!(
                        "Return a value of type '{}', or change the annotation.",
                        expected
                    ),
                )),
            };
        }
        Ok(return_value)
    }

    fn eval_test_builtin(
        &self,
        callee: &str,
        args: &[Value],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        match callee {
            "assert" => match args {
                [Value::Bool(true)] => Ok(Value::Unit),
                [Value::Bool(false)] => Err(Diagnostic::error(
                    "T001",
                    &self.file,
                    span,
                    "Assertion failed: condition evaluated to false.",
                    "Check the expression passed to assert(...).",
                )),
                _ => Err(Diagnostic::error(
                    "R003",
                    &self.file,
                    span,
                    "assert() expects 1 Bool argument.",
                    "Call assert(condition) with a Bool expression.",
                )),
            },
            "assert_eq" => match args {
                [actual, expected] => {
                    if actual == expected {
                        Ok(Value::Unit)
                    } else {
                        Err(Diagnostic::error(
                            "T002",
                            &self.file,
                            span,
                            format!(
                                "Assertion failed: expected '{}' ({}), got '{}' ({}).",
                                expected.display_text(),
                                expected.type_name(),
                                actual.display_text(),
                                actual.type_name()
                            ),
                            "Verify the computed value matches the expected value.",
                        ))
                    }
                }
                _ => Err(Diagnostic::error(
                    "R003",
                    &self.file,
                    span,
                    "assert_eq() expects 2 arguments (actual, expected).",
                    "Call assert_eq(actual, expected).",
                )),
            },
            _ => unreachable!(),
        }
    }
}

/// Promote numeric list elements to a common type (recursing into nested
/// lists) so `[1, 2.5]` is `List<f64>` and `[[1], [2.5]]` is
/// `List<List<f64>>`, matching the typed IR/VM/native behavior.
fn normalize_list_items(items: Vec<Value>) -> Vec<Value> {
    fn unify_type_name(a: &str, b: &str) -> Option<String> {
        if a == b {
            return Some(a.to_string());
        }
        if a == "List" && b.starts_with("List<") {
            return Some(b.to_string());
        }
        if b == "List" && a.starts_with("List<") {
            return Some(a.to_string());
        }
        if let (Some(x), Some(y)) = (
            a.strip_prefix("List<").and_then(|s| s.strip_suffix('>')),
            b.strip_prefix("List<").and_then(|s| s.strip_suffix('>')),
        ) {
            return unify_type_name(x, y).map(|u| format!("List<{}>", u));
        }
        promoted_numeric_type_name(a, b).map(str::to_string)
    }

    let mut unified: Option<String> = None;
    for item in &items {
        let ty = item.type_name();
        unified = Some(match unified {
            None => ty,
            Some(u) => match unify_type_name(&u, &ty) {
                Some(n) => n,
                None => return items,
            },
        });
    }
    match unified {
        Some(target) if target != "List" => items
            .into_iter()
            .map(|item| item.coerce_to_type_name(&target).unwrap_or(item))
            .collect(),
        _ => items,
    }
}

fn stmt_span(stmt: &Stmt) -> Span {
    match stmt {
        Stmt::VarDecl { span, .. }
        | Stmt::IndexAssign { span, .. }
        | Stmt::Show { span, .. }
        | Stmt::If { span, .. }
        | Stmt::Repeat { span, .. }
        | Stmt::While { span, .. }
        | Stmt::For { span, .. }
        | Stmt::Break { span }
        | Stmt::Continue { span }
        | Stmt::Function { span, .. }
        | Stmt::Use { span, .. }
        | Stmt::UseStd { span, .. }
        | Stmt::Return { span, .. }
        | Stmt::Expr { span, .. }
        | Stmt::StructDecl { span, .. }
        | Stmt::FieldAssign { span, .. }
        | Stmt::Import { span, .. } => *span,
    }
}

fn op_symbol(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
        BinOp::Eq => "==",
        BinOp::NotEq => "!=",
        BinOp::Lt => "<",
        BinOp::LtEq => "<=",
        BinOp::Gt => ">",
        BinOp::GtEq => ">=",
        BinOp::And => "and",
        BinOp::Or => "or",
    }
}

/// Convenience helper: tokenize, parse, and execute a `.vy` source string.
pub fn run_source(file: &str, source: &str) -> Result<Vec<String>, Vec<Diagnostic>> {
    let program = veyxon_syntax::parse(file, source)?;
    let mut interp = Interpreter::new(file);
    interp.execute(&program).map_err(|e| vec![e])?;
    Ok(interp.take_output())
}
