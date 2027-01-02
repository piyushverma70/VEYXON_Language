pub mod effects;

use std::collections::{HashMap, HashSet};
use std::fmt;

use veyxon_diag::{did_you_mean, Diagnostic, Span};
use veyxon_std::{is_std_module, lookup_signature, StdType, STD_FUNCTIONS, STD_MODULES};
use veyxon_syntax::{BinOp, Expr, ForTarget, Program, Stmt, StringPart, UnaryOp};
use veyxon_tensor::Dtype as TensorDtype;

/// Initial static type model for VEYXON.
///
/// `Unknown` is NOT dynamic typing / `Any`; it explicitly marks values whose
/// type could not yet be determined statically (e.g., uncalled functions with
/// unannotated parameters) so downstream stages reject ambiguous IR lowering
/// rather than fabricating types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    I32,
    I64,
    F32,
    F64,
    String,
    Bool,
    List(Box<Type>),
    Map(Box<Type>, Box<Type>),
    Tensor(TensorDtype),
    EmptyList,
    EmptyMap,
    EmptyTensor,
    Unit,
    Unknown,
}

impl Type {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "i32" => Some(Self::I32),
            "i64" => Some(Self::I64),
            "f32" => Some(Self::F32),
            "f64" => Some(Self::F64),
            "String" => Some(Self::String),
            "Bool" => Some(Self::Bool),
            "Unit" => Some(Self::Unit),
            _ => None,
        }
    }

    pub fn is_known(&self) -> bool {
        match self {
            Self::Unknown | Self::EmptyList | Self::EmptyMap | Self::EmptyTensor => false,
            Self::List(inner) => inner.is_known(),
            Self::Map(k, v) => k.is_known() && v.is_known(),
            _ => true,
        }
    }

    pub fn contains_empty_collection(&self) -> bool {
        match self {
            Self::EmptyList | Self::EmptyMap | Self::EmptyTensor => true,
            Self::List(inner) => inner.contains_empty_collection(),
            Self::Map(k, v) => k.contains_empty_collection() || v.contains_empty_collection(),
            _ => false,
        }
    }

    pub fn is_list(&self) -> bool {
        matches!(self, Self::List(_) | Self::EmptyList)
    }

    pub fn is_map(&self) -> bool {
        matches!(self, Self::Map(_, _) | Self::EmptyMap)
    }

    pub fn is_supported_list_elem(&self) -> bool {
        matches!(
            self,
            Self::I32 | Self::I64 | Self::F32 | Self::F64 | Self::String | Self::Bool
        ) || matches!(self, Self::List(inner) if inner.is_supported_list_elem())
    }

    pub fn is_supported_map_key(&self) -> bool {
        matches!(self, Self::I32 | Self::I64 | Self::String | Self::Bool)
    }

    pub fn is_numeric(&self) -> bool {
        matches!(self, Self::I32 | Self::I64 | Self::F32 | Self::F64)
    }

    /// Common type for binary numeric promotion: int+int widens to the
    /// wider int, float+float to the wider float, int+float takes the
    /// float operand's type (so `price * 2` with f64 price stays f64).
    pub fn promoted(&self, other: &Type) -> Option<Type> {
        let rank = |t: &Type| match t {
            Type::I32 => Some((0, 32)),
            Type::I64 => Some((0, 64)),
            Type::F32 => Some((1, 32)),
            Type::F64 => Some((1, 64)),
            _ => None,
        };
        let (a_float, a_bits) = rank(self)?;
        let (b_float, b_bits) = rank(other)?;
        Some(match (a_float.max(b_float), a_bits.max(b_bits)) {
            (0, 32) => Type::I32,
            (0, _) => Type::I64,
            (1, 32) => Type::F32,
            _ => Type::F64,
        })
    }

    /// Implicit conversion allowed where an expected type is known
    /// (annotation, parameter, return, list element): numeric widening,
    /// plus f64 -> f32 so `x: f32 = 1.5` works with f64 literals.
    pub fn can_convert_to(&self, expected: &Type) -> bool {
        if self == expected {
            return true;
        }
        match (self, expected) {
            (Type::I32, Type::I64 | Type::F32 | Type::F64) => true,
            (Type::I64, Type::F32 | Type::F64) => true,
            (Type::F32, Type::F64) => true,
            (Type::F64, Type::F32) => true,
            (Type::List(a), Type::List(b)) => a.can_convert_to(b),
            (Type::EmptyList, Type::List(_)) => true,
            _ => false,
        }
    }

    /// Unify two element types for a list literal, promoting numerics and
    /// recursing into nested lists. `None` means incompatible.
    pub fn unify(&self, other: &Type) -> Option<Type> {
        if self == other {
            return Some(self.clone());
        }
        match (self, other) {
            (Type::EmptyList, Type::List(_)) => Some(other.clone()),
            (Type::List(_), Type::EmptyList) => Some(self.clone()),
            (Type::List(a), Type::List(b)) => a.unify(b).map(|u| Type::List(Box::new(u))),
            _ => self.promoted(other),
        }
    }

    pub fn is_compatible_with(&self, expected: &Type) -> bool {
        match (self, expected) {
            (Type::Unknown, _) | (_, Type::Unknown) => true,
            (Type::EmptyList, Type::List(_)) | (Type::List(_), Type::EmptyList) => true,
            (Type::EmptyMap, Type::Map(_, _)) | (Type::Map(_, _), Type::EmptyMap) => true,
            (Type::EmptyTensor, Type::Tensor(_)) | (Type::Tensor(_), Type::EmptyTensor) => true,
            _ => self.can_convert_to(expected),
        }
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::I32 => write!(f, "i32"),
            Type::I64 => write!(f, "i64"),
            Type::F32 => write!(f, "f32"),
            Type::F64 => write!(f, "f64"),
            Type::String => write!(f, "String"),
            Type::Bool => write!(f, "Bool"),
            Type::List(inner) => write!(f, "List<{}>", inner),
            Type::Map(k, v) => write!(f, "Map<{}, {}>", k, v),
            Type::Tensor(dt) => write!(f, "Tensor<{}>", dt.name()),
            Type::EmptyList => write!(f, "List<?>"),
            Type::EmptyMap => write!(f, "Map<?, ?>"),
            Type::EmptyTensor => write!(f, "Tensor<?>"),
            Type::Unit => write!(f, "Unit"),
            Type::Unknown => write!(f, "<unknown>"),
        }
    }
}

#[derive(Debug, Clone)]
struct VarInfo {
    ty: Type,
    mutable: bool,
    annotated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FuncInfo {
    param_names: Vec<String>,
    param_types: Vec<Type>,
    param_annotated: Vec<bool>,
    return_type: Type,
    return_annotated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionSig {
    pub param_types: Vec<Type>,
    pub return_type: Type,
}

/// Variable/parameter symbol with its resolved static type for LSP hover/completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspVarSymbol {
    pub name: String,
    pub ty: Type,
    pub mutable: bool,
    pub is_param: bool,
    pub span: Span,
}

/// Function signature with parameter names for LSP hover/completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspFuncSig {
    pub param_names: Vec<String>,
    pub param_types: Vec<Type>,
    pub return_type: Type,
}

/// Combined diagnostics and semantic symbols returned by `Checker::check_for_lsp`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspCheckResult {
    pub diagnostics: Vec<Diagnostic>,
    pub function_sigs: HashMap<String, LspFuncSig>,
    pub var_symbols: Vec<LspVarSymbol>,
}

/// Summary returned when static analysis completes with zero errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckSummary {
    /// Number of sites whose type could not be determined statically.
    pub unresolved_sites: usize,
    /// Checked function signatures discovered in the program.
    pub function_sigs: HashMap<String, FunctionSig>,
}

impl CheckSummary {
    pub fn is_fully_resolved(&self) -> bool {
        self.unresolved_sites == 0
    }
}

const MAX_INFER_ITERATIONS: usize = 32;

pub struct Checker {
    file: String,
    scopes: Vec<HashMap<String, VarInfo>>,
    functions: HashMap<String, FuncInfo>,
    imported_std: HashSet<String>,
    test_mode: bool,
    loop_depth: usize,
    current_return_types: Vec<(Option<Type>, Option<Type>)>,
    unresolved_sites: usize,
    diagnostics: Vec<Diagnostic>,
    emit_diagnostics: bool,
    infer_changed: bool,
    collect_lsp: bool,
    lsp_vars: Vec<LspVarSymbol>,
}

impl Checker {
    pub fn new(file: impl Into<String>) -> Self {
        Self {
            file: file.into(),
            scopes: vec![HashMap::new()],
            functions: HashMap::new(),
            imported_std: HashSet::new(),
            test_mode: false,
            loop_depth: 0,
            current_return_types: Vec::new(),
            unresolved_sites: 0,
            diagnostics: Vec::new(),
            emit_diagnostics: true,
            infer_changed: false,
            collect_lsp: false,
            lsp_vars: Vec::new(),
        }
    }

    fn record_lsp_var(&mut self, name: &str, ty: &Type, mutable: bool, is_param: bool, span: Span) {
        if self.collect_lsp && self.emit_diagnostics {
            self.lsp_vars.push(LspVarSymbol {
                name: name.to_string(),
                ty: ty.clone(),
                mutable,
                is_param,
                span,
            });
        }
    }

    pub fn with_test_builtins(mut self) -> Self {
        self.test_mode = true;
        self
    }

    pub fn check(mut self, program: &Program) -> Result<CheckSummary, Vec<Diagnostic>> {
        // Pass 1: register function signatures from any explicit parameter annotations.
        self.emit_diagnostics = true;
        for stmt in &program.statements {
            if let Stmt::Function {
                name,
                params,
                return_ty,
                ..
            } = stmt
            {
                let mut param_names = Vec::with_capacity(params.len());
                let mut param_types = Vec::with_capacity(params.len());
                let mut param_annotated = Vec::with_capacity(params.len());
                for p in params {
                    param_names.push(p.name.clone());
                    if let Some(ty_ann) = &p.ty {
                        param_annotated.push(true);
                        let resolved = self.resolve_type_annotation(ty_ann, &p.name);
                        param_types.push(resolved);
                    } else {
                        param_annotated.push(false);
                        param_types.push(Type::Unknown);
                    }
                }
                let (return_type, return_annotated) = match return_ty {
                    Some(ann) => (self.resolve_type_annotation(ann, name), true),
                    None => (Type::Unknown, false),
                };
                self.functions.insert(
                    name.clone(),
                    FuncInfo {
                        param_names,
                        param_types,
                        param_annotated,
                        return_type,
                        return_annotated,
                    },
                );
            }
        }

        if !self.diagnostics.is_empty() {
            return Err(self.diagnostics);
        }

        // Pass 2: fixpoint constraint propagation across call sites and function bodies.
        self.emit_diagnostics = false;
        for _ in 0..MAX_INFER_ITERATIONS {
            self.reset_pass_state();
            let snapshot = self.functions.clone();
            for stmt in &program.statements {
                self.check_stmt(stmt);
            }
            if !self.infer_changed && self.functions == snapshot {
                break;
            }
        }

        // Pass 3: final diagnostic-emitting check with stabilized function signatures.
        self.reset_pass_state();
        self.emit_diagnostics = true;
        for stmt in &program.statements {
            self.check_stmt(stmt);
        }

        // Account for any parameters whose type remained unresolved after inference.
        for info in self.functions.values() {
            for p_ty in &info.param_types {
                if !p_ty.is_known() {
                    self.unresolved_sites += 1;
                }
            }
            if !info.return_type.is_known() {
                self.unresolved_sites += 1;
            }
        }

        self.emit_unresolved_function_diagnostics(program);

        if self.diagnostics.is_empty() {
            let function_sigs = self
                .functions
                .into_iter()
                .map(|(name, info)| {
                    (
                        name,
                        FunctionSig {
                            param_types: info.param_types,
                            return_type: info.return_type,
                        },
                    )
                })
                .collect();
            Ok(CheckSummary {
                unresolved_sites: self.unresolved_sites,
                function_sigs,
            })
        } else {
            Err(self.diagnostics)
        }
    }

    /// Run full semantic analysis for LSP, always returning collected symbols alongside diagnostics.
    pub fn check_for_lsp(mut self, program: &Program) -> LspCheckResult {
        self.collect_lsp = true;
        self.emit_diagnostics = true;
        for stmt in &program.statements {
            if let Stmt::Function {
                name,
                params,
                return_ty,
                ..
            } = stmt
            {
                let mut param_names = Vec::with_capacity(params.len());
                let mut param_types = Vec::with_capacity(params.len());
                let mut param_annotated = Vec::with_capacity(params.len());
                for p in params {
                    param_names.push(p.name.clone());
                    if let Some(ty_ann) = &p.ty {
                        param_annotated.push(true);
                        let resolved = self.resolve_type_annotation(ty_ann, &p.name);
                        param_types.push(resolved);
                    } else {
                        param_annotated.push(false);
                        param_types.push(Type::Unknown);
                    }
                }
                let (return_type, return_annotated) = match return_ty {
                    Some(ann) => (self.resolve_type_annotation(ann, name), true),
                    None => (Type::Unknown, false),
                };
                self.functions
                    .entry(name.clone())
                    .or_insert_with(|| FuncInfo {
                        param_names,
                        param_types,
                        param_annotated,
                        return_type,
                        return_annotated,
                    });
            }
        }

        self.emit_diagnostics = false;
        for _ in 0..MAX_INFER_ITERATIONS {
            self.reset_pass_state();
            let snapshot = self.functions.clone();
            for stmt in &program.statements {
                self.check_stmt(stmt);
            }
            if !self.infer_changed && self.functions == snapshot {
                break;
            }
        }

        self.reset_pass_state();
        self.lsp_vars.clear();
        self.emit_diagnostics = true;
        for stmt in &program.statements {
            self.check_stmt(stmt);
        }

        self.emit_unresolved_function_diagnostics(program);

        let function_sigs = self
            .functions
            .into_iter()
            .map(|(name, info)| {
                (
                    name,
                    LspFuncSig {
                        param_names: info.param_names,
                        param_types: info.param_types,
                        return_type: info.return_type,
                    },
                )
            })
            .collect();

        LspCheckResult {
            diagnostics: self.diagnostics,
            function_sigs,
            var_symbols: self.lsp_vars,
        }
    }

    fn reset_pass_state(&mut self) {
        self.scopes = vec![HashMap::new()];
        self.imported_std.clear();
        self.loop_depth = 0;
        self.current_return_types.clear();
        self.unresolved_sites = 0;
        self.infer_changed = false;
    }

    fn emit_unresolved_function_diagnostics(&mut self, program: &Program) {
        // Avoid cascading S019 errors when an earlier syntax/type diagnostic caused Type::Unknown.
        if !self.diagnostics.is_empty() {
            return;
        }
        for stmt in &program.statements {
            let Stmt::Function {
                name, params, span, ..
            } = stmt
            else {
                continue;
            };
            let Some(info) = self.functions.get(name).cloned() else {
                continue;
            };
            let mut has_unresolved_param = false;
            for (param, p_ty) in params.iter().zip(info.param_types.iter()) {
                if !p_ty.is_known() {
                    has_unresolved_param = true;
                    self.error(
                        "S019",
                        param.span,
                        format!(
                            "Cannot infer type of parameter '{}' in function '{}'.",
                            param.name, name
                        ),
                        format!(
                            "Add an explicit type annotation (e.g., '{}: i32') or call '{}(...)' with concrete arguments.",
                            param.name, name
                        ),
                    );
                }
            }
            if !has_unresolved_param && !info.return_type.is_known() {
                self.error(
                    "S019",
                    *span,
                    format!("Cannot infer return type of function '{}'.", name),
                    format!(
                        "Add a return annotation (e.g., 'function {}(...) -> i32') or ensure it returns a statically typed value.",
                        name
                    ),
                );
            }
        }
    }

    fn error(
        &mut self,
        code: &'static str,
        span: Span,
        message: impl Into<String>,
        suggestion: impl Into<String>,
    ) {
        if self.emit_diagnostics {
            self.diagnostics.push(Diagnostic::error(
                code, &self.file, span, message, suggestion,
            ));
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
        }
    }

    fn lookup_var(&self, name: &str) -> Option<&VarInfo> {
        self.scopes.iter().rev().find_map(|s| s.get(name))
    }

    fn var_hint(&self, name: &str) -> String {
        let names: Vec<&str> = self
            .scopes
            .iter()
            .flat_map(|s| s.keys().map(String::as_str))
            .collect();
        match did_you_mean(name, names) {
            Some(close) => format!("Did you mean '{}'?", close),
            None => format!(
                "Declare '{}' before using it, e.g., {} = <value>.",
                name, name
            ),
        }
    }

    fn lookup_var_current(&self, name: &str) -> Option<&VarInfo> {
        self.scopes.last().and_then(|s| s.get(name))
    }

    fn check_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::VarDecl {
                mutable,
                name,
                ty,
                value,
                span,
            } => {
                let val_ty = self.check_expr(value);

                if *mutable {
                    if self.lookup_var_current(name).is_some() {
                        self.error(
                            "S002",
                            *span,
                            format!("Variable '{}' is already declared in this scope.", name),
                            format!(
                                "Choose a different name or reassign '{}' without 'var'.",
                                name
                            ),
                        );
                        return;
                    }
                    let final_ty = self.resolve_declared_type(name, ty.as_ref(), val_ty, *span);
                    if final_ty.contains_empty_collection()
                        && matches!(final_ty, Type::EmptyList | Type::List(_))
                    {
                        self.error(
                            "S016",
                            *span,
                            format!(
                                "Cannot infer element type of empty list assigned to '{}'.",
                                name
                            ),
                            format!(
                                "Add an explicit type annotation, e.g.: var {}: List<i32> = []",
                                name
                            ),
                        );
                    } else if final_ty == Type::EmptyMap {
                        self.error(
                            "S016",
                            *span,
                            format!(
                                "Cannot infer key and value types of empty map assigned to '{}'.",
                                name
                            ),
                            format!(
                                "Add an explicit type annotation, e.g.: var {}: Map<String, i32> = map.new()",
                                name
                            ),
                        );
                    } else if final_ty == Type::EmptyTensor {
                        self.error(
                            "S016",
                            *span,
                            format!(
                                "Cannot infer tensor dtype for '{}'.",
                                name
                            ),
                            format!(
                                "Add an explicit type annotation, e.g.: var {}: Tensor<f32> = tensor.zeros([2, 3])",
                                name
                            ),
                        );
                    }
                    self.record_lsp_var(name, &final_ty, true, false, *span);
                    self.scopes.last_mut().unwrap().insert(
                        name.clone(),
                        VarInfo {
                            ty: final_ty,
                            mutable: true,
                            annotated: ty.is_some(),
                        },
                    );
                    return;
                }

                if ty.is_none() {
                    if let Some(existing) = self.lookup_var(name).cloned() {
                        if !existing.mutable {
                            self.error(
                                "S003",
                                *span,
                                format!("Cannot reassign immutable variable '{}'.", name),
                                format!("Declare it as mutable with: var {} = ...", name),
                            );
                            return;
                        }
                        if !val_ty.is_compatible_with(&existing.ty) {
                            self.error(
                                "S004",
                                *span,
                                format!(
                                    "Type mismatch reassigning '{}': expected '{}', found '{}'.",
                                    name, existing.ty, val_ty
                                ),
                                format!("Assign a value of type '{}' to '{}'.", existing.ty, name),
                            );
                        }
                        return;
                    }
                }

                if ty.is_some() && self.lookup_var_current(name).is_some() {
                    self.error(
                        "S002",
                        *span,
                        format!("Variable '{}' is already declared in this scope.", name),
                        format!(
                            "Use a different variable name or reassign '{}' if mutable.",
                            name
                        ),
                    );
                    return;
                }

                let final_ty = self.resolve_declared_type(name, ty.as_ref(), val_ty, *span);
                if final_ty.contains_empty_collection()
                    && matches!(final_ty, Type::EmptyList | Type::List(_))
                {
                    self.error(
                        "S016",
                        *span,
                        format!(
                            "Cannot infer element type of empty list assigned to '{}'.",
                            name
                        ),
                        format!(
                            "Add an explicit type annotation, e.g.: {}: List<i32> = []",
                            name
                        ),
                    );
                } else if final_ty == Type::EmptyMap {
                    self.error(
                        "S016",
                        *span,
                        format!(
                            "Cannot infer key and value types of empty map assigned to '{}'.",
                            name
                        ),
                        format!(
                            "Add an explicit type annotation, e.g.: {}: Map<String, i32> = map.new()",
                            name
                        ),
                    );
                } else if final_ty == Type::EmptyTensor {
                    self.error(
                        "S016",
                        *span,
                        format!("Cannot infer tensor dtype for '{}'.", name),
                        format!(
                            "Add an explicit type annotation, e.g.: {}: Tensor<f32> = tensor.zeros([2, 3])",
                            name
                        ),
                    );
                }
                self.record_lsp_var(name, &final_ty, false, false, *span);
                self.scopes.last_mut().unwrap().insert(
                    name.clone(),
                    VarInfo {
                        ty: final_ty,
                        mutable: false,
                        annotated: ty.is_some(),
                    },
                );
            }
            Stmt::IndexAssign {
                target,
                index,
                value,
                span,
            } => {
                let idx_ty = self.check_expr(index);
                if idx_ty.is_known() && idx_ty != Type::I32 {
                    self.error(
                        "S004",
                        *span,
                        format!("List index must have type 'i32', found '{}'.", idx_ty),
                        "Use an integer index such as numbers[0].",
                    );
                }
                let val_ty = self.check_expr(value);
                let Some(existing) = self.lookup_var(target).cloned() else {
                    self.error(
                        "S001",
                        *span,
                        format!("Undefined list variable '{}'.", target),
                        format!("Declare '{}' before indexing into it.", target),
                    );
                    return;
                };
                if !existing.mutable {
                    self.error(
                        "S003",
                        *span,
                        format!("Cannot modify elements of immutable list '{}'.", target),
                        format!("Declare the list as mutable using: var {} = ...", target),
                    );
                    return;
                }
                match existing.ty {
                    Type::List(elem_ty) => {
                        if !val_ty.is_compatible_with(&elem_ty) {
                            self.error(
                                "S004",
                                *span,
                                format!(
                                    "Type mismatch assigning into '{}': expected '{}', found '{}'.",
                                    target, elem_ty, val_ty
                                ),
                                format!("Assign a value of type '{}'.", elem_ty),
                            );
                        }
                    }
                    Type::Unknown => {
                        self.unresolved_sites += 1;
                    }
                    other => {
                        self.error(
                            "S004",
                            *span,
                            format!("Cannot index into '{}' of type '{}'.", target, other),
                            "Index assignment requires a List<T> variable.",
                        );
                    }
                }
            }
            Stmt::Show { value, span } => {
                let ty = self.check_expr(value);
                if ty == Type::Unit {
                    self.error(
                        "S011",
                        *span,
                        "Cannot display a 'Unit' value with 'show'.",
                        "Show a value of type i32, i64, f32, f64, String, Bool, List, Map, or Tensor.",
                    );
                }
            }
            Stmt::If {
                condition,
                then_body,
                else_ifs,
                else_body,
                span,
            } => {
                let cond_ty = self.check_expr(condition);
                if cond_ty.is_known() && cond_ty != Type::Bool {
                    self.error(
                        "S004",
                        *span,
                        format!("'if' condition must have type 'Bool', found '{}'.", cond_ty),
                        "Use a Bool value or comparison expression such as 'age >= 18' or 'is_active'.",
                    );
                }
                self.check_block(then_body);
                for (elif_cond, elif_body) in else_ifs {
                    let elif_ty = self.check_expr(elif_cond);
                    if elif_ty.is_known() && elif_ty != Type::Bool {
                        self.error(
                            "S004",
                            *span,
                            format!(
                                "'else if' condition must have type 'Bool', found '{}'.",
                                elif_ty
                            ),
                            "Use a Bool value or comparison expression after 'else if'.",
                        );
                    }
                    self.check_block(elif_body);
                }
                if let Some(body) = else_body {
                    self.check_block(body);
                }
            }
            Stmt::Repeat { count, body, span } => {
                let count_ty = self.check_expr(count);
                if count_ty.is_known() && count_ty != Type::I32 {
                    self.error(
                        "S004",
                        *span,
                        format!("'repeat' count must have type 'i32', found '{}'.", count_ty),
                        "Use an integer count such as: repeat 5 times ... end",
                    );
                }
                self.loop_depth += 1;
                self.check_block(body);
                self.loop_depth -= 1;
            }
            Stmt::While {
                condition,
                body,
                span,
            } => {
                let cond_ty = self.check_expr(condition);
                if cond_ty.is_known() && cond_ty != Type::Bool {
                    self.error(
                        "S004",
                        *span,
                        format!(
                            "'while' condition must have type 'Bool', found '{}'.",
                            cond_ty
                        ),
                        "Use a Bool value or comparison expression such as 'while count <= 5'.",
                    );
                }
                self.loop_depth += 1;
                self.check_block(body);
                self.loop_depth -= 1;
            }
            Stmt::For {
                var_name,
                iter,
                body,
                span,
            } => {
                let elem_ty = match iter {
                    ForTarget::Expr(expr) => {
                        let iter_ty = self.check_expr(expr);
                        match iter_ty {
                            Type::List(inner) => *inner,
                            Type::EmptyList => {
                                self.error(
                                    "S016",
                                    *span,
                                    "Cannot iterate over an untyped empty list '[]'.",
                                    "Bind the empty list to a typed variable first, e.g.: xs: List<i32> = []",
                                );
                                Type::Unknown
                            }
                            Type::Unknown => {
                                self.unresolved_sites += 1;
                                Type::Unknown
                            }
                            other => {
                                self.error(
                                    "S004",
                                    *span,
                                    format!("Cannot iterate over type '{}' in 'for' loop.", other),
                                    "Use a List<T> or integer range (e.g., '1..5') in 'for ... in ...'.",
                                );
                                Type::Unknown
                            }
                        }
                    }
                    ForTarget::Range { start, end, .. } => {
                        let start_ty = self.check_expr(start);
                        let end_ty = self.check_expr(end);
                        for (bound_ty, label) in [(&start_ty, "start"), (&end_ty, "end")] {
                            if bound_ty.is_known() && !matches!(bound_ty, Type::I32 | Type::I64) {
                                self.error(
                                    "S004",
                                    *span,
                                    format!(
                                        "Range {} must have type 'i32' or 'i64', found '{}'.",
                                        label, bound_ty
                                    ),
                                    "Use integer bounds for ranges, e.g., 'for i in 1..5'.",
                                );
                            }
                        }
                        if start_ty == Type::I64 || end_ty == Type::I64 {
                            Type::I64
                        } else {
                            Type::I32
                        }
                    }
                };

                self.push_scope();
                self.record_lsp_var(var_name, &elem_ty, false, false, *span);
                self.scopes.last_mut().unwrap().insert(
                    var_name.clone(),
                    VarInfo {
                        ty: elem_ty,
                        mutable: false,
                        annotated: false,
                    },
                );
                self.loop_depth += 1;
                for s in body {
                    self.check_stmt(s);
                }
                self.loop_depth -= 1;
                self.pop_scope();
            }
            Stmt::Break { span } => {
                if self.loop_depth == 0 {
                    self.error(
                        "S017",
                        *span,
                        "'break' can only be used inside a loop.",
                        "Use 'break' inside a 'while', 'for', or 'repeat' loop.",
                    );
                }
            }
            Stmt::Continue { span } => {
                if self.loop_depth == 0 {
                    self.error(
                        "S017",
                        *span,
                        "'continue' can only be used inside a loop.",
                        "Use 'continue' inside a 'while', 'for', or 'repeat' loop.",
                    );
                }
            }
            Stmt::Function {
                name,
                params,
                body,
                span,
                ..
            } => {
                let param_types = self
                    .functions
                    .get(name)
                    .map(|f| f.param_types.clone())
                    .unwrap_or_else(|| vec![Type::Unknown; params.len()]);
                let expected_return = self
                    .functions
                    .get(name)
                    .filter(|f| f.return_annotated)
                    .map(|f| f.return_type.clone());

                let saved_loop_depth = self.loop_depth;
                self.loop_depth = 0;
                self.push_scope();
                self.current_return_types
                    .push((expected_return.clone(), None));

                for (param, p_ty) in params.iter().zip(param_types.iter()) {
                    self.record_lsp_var(&param.name, p_ty, false, true, param.span);
                    self.scopes.last_mut().unwrap().insert(
                        param.name.clone(),
                        VarInfo {
                            ty: p_ty.clone(),
                            mutable: false,
                            annotated: param.ty.is_some(),
                        },
                    );
                }

                for s in body {
                    self.check_stmt(s);
                }

                let seen_ret = self.current_return_types.pop().and_then(|(_, seen)| seen);
                self.pop_scope();
                self.loop_depth = saved_loop_depth;

                if let Some(expected) = &expected_return {
                    if expected.is_known() && *expected != Type::Unit && seen_ret.is_none() {
                        self.error(
                            "S010",
                            *span,
                            format!(
                                "Function '{}' is annotated to return '{}' but never returns a value.",
                                name, expected
                            ),
                            format!("Add 'return <value>' with a '{}' value.", expected),
                        );
                    }
                } else {
                    let inferred_ret = seen_ret.unwrap_or(Type::Unit);
                    if let Some(info) = self.functions.get_mut(name) {
                        // During fixpoint, only upgrade Unknown -> known (or keep Unit when no return exists).
                        if !info.return_type.is_known() && inferred_ret.is_known() {
                            info.return_type = inferred_ret;
                            self.infer_changed = true;
                        }
                    }
                }
            }
            Stmt::Use { .. } => {}
            // Desugared away at parse time (v1.2); never reaches sema.
            Stmt::StructDecl { .. } | Stmt::FieldAssign { .. } | Stmt::Import { .. } => {}
            Stmt::UseStd { module, span } => {
                if !is_std_module(module) {
                    self.error(
                        "S012",
                        *span,
                        format!("Unknown standard library module '{}'.", module),
                        match did_you_mean(module, STD_MODULES.iter().copied()) {
                            Some(close) => format!("Did you mean '{}'?", close),
                            None => format!(
                                "Available standard library modules are: math, string, time, list, map, io, convert, json, fs, env, net, http, crypto, tensor. For a local file, use quotes: use \"{}.ve\".",
                                module
                            ),
                        },
                    );
                } else {
                    self.imported_std.insert(module.clone());
                }
            }
            Stmt::Return { value, span } => {
                if self.current_return_types.is_empty() {
                    self.error(
                        "S009",
                        *span,
                        "'return' can only be used inside a function.",
                        "Remove 'return' or move this statement inside a 'function ... end' block.",
                    );
                    if let Some(expr) = value {
                        let _ = self.check_expr(expr);
                    }
                    return;
                }

                let ret_ty = match value {
                    Some(expr) => self.check_expr(expr),
                    None => Type::Unit,
                };

                let expected = self.current_return_types.last().unwrap().0.clone();
                if let Some(expected_ty) = expected {
                    if expected_ty.is_known()
                        && ret_ty.is_known()
                        && !ret_ty.can_convert_to(&expected_ty)
                    {
                        self.error(
                            "S010",
                            *span,
                            format!(
                                "Return type mismatch: function is annotated to return '{}', found '{}'.",
                                expected_ty, ret_ty
                            ),
                            format!(
                                "Return a value of type '{}', or change the '-> {}' annotation.",
                                expected_ty, expected_ty
                            ),
                        );
                    }
                }
                let slot = &mut self.current_return_types.last_mut().unwrap().1;
                match slot {
                    None => *slot = Some(ret_ty),
                    Some(prev) => {
                        if prev.is_known() && ret_ty.is_known() {
                            match prev.unify(&ret_ty) {
                                Some(unified) => *slot = Some(unified),
                                None => {
                                    let expected = prev.clone();
                                    self.error(
                                        "S010",
                                        *span,
                                        format!(
                                            "Inconsistent return type: expected '{}', found '{}'.",
                                            expected, ret_ty
                                        ),
                                        format!(
                                            "Return a value of type '{}' from all branches of this function.",
                                            expected
                                        ),
                                    );
                                }
                            }
                        } else if !prev.is_known() && ret_ty.is_known() {
                            *slot = Some(ret_ty);
                        }
                    }
                }
            }
            Stmt::Expr { expr, .. } => {
                let _ = self.check_expr(expr);
            }
        }
    }

    fn resolve_type_annotation(
        &mut self,
        ann: &veyxon_syntax::TypeAnnotation,
        subject: &str,
    ) -> Type {
        if ann.name == "List" {
            if ann.type_args.len() != 1 {
                self.error(
                    "S005",
                    ann.span,
                    format!(
                        "List type on '{}' requires 1 element type argument.",
                        subject
                    ),
                    "Write List<i32>, List<String>, or List<List<i32>>.",
                );
                return Type::Unknown;
            }
            let inner = &ann.type_args[0];
            if inner.name == "Map" || inner.name == "Tensor" {
                self.error(
                    "S015",
                    inner.span,
                    "List elements cannot be Map or Tensor values.",
                    "Use List<T> where T is i32, i64, f32, f64, String, Bool, or a nested List<T>.",
                );
                return Type::Unknown;
            }
            let inner_ty = self.resolve_type_annotation(inner, subject);
            if inner_ty == Type::Unknown {
                return Type::Unknown;
            }
            if !inner_ty.is_supported_list_elem() {
                self.error(
                    "S005",
                    inner.span,
                    format!("Unsupported list element type '{}'.", inner_ty),
                    "List elements must be i32, i64, f32, f64, String, Bool, or a nested List<T>.",
                );
                return Type::Unknown;
            }
            return Type::List(Box::new(inner_ty));
        }

        if ann.name == "Tensor" {
            if ann.type_args.len() != 1 {
                self.error(
                    "S005",
                    ann.span,
                    format!("Tensor type on '{}' requires 1 dtype argument.", subject),
                    "Write Tensor<i32>, Tensor<f32>, or Tensor<f64>.",
                );
                return Type::Unknown;
            }
            let dt_ann = &ann.type_args[0];
            if !dt_ann.type_args.is_empty() {
                self.error(
                    "S005",
                    dt_ann.span,
                    "Tensor dtype argument cannot take type arguments.",
                    "Write Tensor<i32>, Tensor<f32>, or Tensor<f64>.",
                );
                return Type::Unknown;
            }
            match TensorDtype::from_name(&dt_ann.name) {
                Some(dt) => return Type::Tensor(dt),
                None => {
                    self.error(
                        "S005",
                        dt_ann.span,
                        format!("Unsupported tensor dtype '{}'.", dt_ann.name),
                        "Tensor dtypes must be i32, f32, or f64.",
                    );
                    return Type::Unknown;
                }
            }
        }

        if ann.name == "Map" {
            if ann.type_args.len() != 2 {
                self.error(
                    "S005",
                    ann.span,
                    format!(
                        "Map type on '{}' requires 2 type arguments (Map<K, V>).",
                        subject
                    ),
                    "Write e.g. Map<String, i32> or Map<i32, Bool>.",
                );
                return Type::Unknown;
            }
            let k_ann = &ann.type_args[0];
            let v_ann = &ann.type_args[1];
            if k_ann.name == "List"
                || k_ann.name == "Map"
                || k_ann.name == "Tensor"
                || v_ann.name == "Map"
                || v_ann.name == "Tensor"
            {
                self.error(
                    "S015",
                    ann.span,
                    "Map keys cannot be collections, and Map values cannot be Map or Tensor.",
                    "Map keys must be i32, i64, String, or Bool; values must be a scalar or List<T>.",
                );
                return Type::Unknown;
            }
            let k_ty = self.resolve_type_annotation(k_ann, subject);
            let v_ty = self.resolve_type_annotation(v_ann, subject);
            if k_ty == Type::Unknown || v_ty == Type::Unknown {
                return Type::Unknown;
            }
            if !k_ty.is_supported_map_key() {
                self.error(
                    "S005",
                    k_ann.span,
                    format!("Unsupported Map key type '{}'.", k_ty),
                    "Map keys must be i32, i64, String, or Bool.",
                );
                return Type::Unknown;
            }
            if !v_ty.is_supported_list_elem() {
                self.error(
                    "S005",
                    v_ann.span,
                    format!("Unsupported Map value type '{}'.", v_ty),
                    "Map values must be i32, i64, f32, f64, String, Bool, or List<T>.",
                );
                return Type::Unknown;
            }
            return Type::Map(Box::new(k_ty), Box::new(v_ty));
        }

        if !ann.type_args.is_empty() {
            self.error(
                "S005",
                ann.span,
                format!("Type '{}' does not accept type arguments.", ann.name),
                "Only List<T>, Map<K, V>, and Tensor<T> take type arguments.",
            );
            return Type::Unknown;
        }

        match Type::from_name(&ann.name) {
            Some(t) => t,
            None => {
                self.error(
                    "S005",
                    ann.span,
                    format!("Unknown type '{}' for '{}'.", ann.name, subject),
                    "Supported types are: i32, i64, f32, f64, String, Bool, Unit, List<T>, Map<K, V>, Tensor<i32|f32|f64>.",
                );
                Type::Unknown
            }
        }
    }

    fn resolve_declared_type(
        &mut self,
        name: &str,
        ann: Option<&veyxon_syntax::TypeAnnotation>,
        val_ty: Type,
        span: Span,
    ) -> Type {
        let Some(ty_ann) = ann else {
            return val_ty;
        };
        let expected = self.resolve_type_annotation(ty_ann, name);
        if expected == Type::Unknown {
            return Type::Unknown;
        }
        if !val_ty.is_compatible_with(&expected) {
            self.error(
                "S004",
                span,
                format!(
                    "Type mismatch for '{}': expected '{}', found '{}'.",
                    name, expected, val_ty
                ),
                format!("Provide a value of type '{}' for '{}'.", expected, name),
            );
        }
        expected
    }

    fn check_block(&mut self, stmts: &[Stmt]) {
        self.push_scope();
        for stmt in stmts {
            self.check_stmt(stmt);
        }
        self.pop_scope();
    }

    fn check_expr(&mut self, expr: &Expr) -> Type {
        match expr {
            Expr::Int { value, span } => match value.parse::<i64>() {
                Ok(n) if i32::try_from(n).is_ok() => Type::I32,
                Ok(_) => Type::I64,
                Err(_) => {
                    self.error(
                        "S006",
                        *span,
                        format!(
                            "Integer literal '{}' is out of range for 'i64' ({}..={}).",
                            value,
                            i64::MIN,
                            i64::MAX
                        ),
                        "Use an integer within the signed 64-bit range.",
                    );
                    Type::I64
                }
            },
            Expr::Float { value, span } => {
                if !matches!(value.parse::<f64>(), Ok(n) if n.is_finite()) {
                    self.error(
                        "S006",
                        *span,
                        format!(
                            "Floating-point literal '{}' is out of range for 'f64'.",
                            value
                        ),
                        "Use a finite floating-point value.",
                    );
                }
                Type::F64
            }
            Expr::Bool { .. } => Type::Bool,
            Expr::List { elements, span } => {
                if elements.is_empty() {
                    return Type::EmptyList;
                }
                let elem_types: Vec<Type> = elements.iter().map(|e| self.check_expr(e)).collect();
                let mut unified = elem_types[0].clone();
                for (idx, ty) in elem_types.iter().enumerate().skip(1) {
                    if unified.is_known() && ty.is_known() {
                        match unified.unify(ty) {
                            Some(u) => unified = u,
                            None => {
                                self.error(
                                    "S004",
                                    *span,
                                    format!(
                                        "Mixed-type list: element 0 is '{}', but element {} is '{}'.",
                                        elem_types[0], idx, ty
                                    ),
                                    "Ensure all elements have compatible types (numeric elements promote).",
                                );
                                return Type::Unknown;
                            }
                        }
                    } else if !unified.is_known() && ty.is_known() {
                        unified = ty.clone();
                    }
                }
                if unified.is_known() && !unified.is_supported_list_elem() {
                    self.error(
                        "S004",
                        *span,
                        format!("Unsupported list element type '{}'.", unified),
                        "List elements must be i32, i64, f32, f64, String, Bool, or a nested List<T>.",
                    );
                    return Type::Unknown;
                }
                if unified.is_known() {
                    Type::List(Box::new(unified))
                } else if unified == Type::EmptyList {
                    Type::List(Box::new(Type::EmptyList))
                } else {
                    self.unresolved_sites += 1;
                    Type::Unknown
                }
            }
            Expr::Index {
                target,
                index,
                span,
            } => {
                let target_ty = self.check_expr(target);
                let idx_ty = self.check_expr(index);
                if idx_ty.is_known() && idx_ty != Type::I32 {
                    self.error(
                        "S004",
                        *span,
                        format!("List index must have type 'i32', found '{}'.", idx_ty),
                        "Use an integer index such as numbers[0].",
                    );
                }
                match target_ty {
                    Type::List(elem) => *elem,
                    Type::EmptyList => {
                        self.error(
                            "S016",
                            *span,
                            "Cannot index directly into an untyped empty list '[]'.",
                            "Bind the empty list to a typed variable first, e.g.: nums: List<i32> = []",
                        );
                        Type::Unknown
                    }
                    Type::Unknown => {
                        self.unresolved_sites += 1;
                        Type::Unknown
                    }
                    other => {
                        self.error(
                            "S004",
                            *span,
                            format!("Cannot index into type '{}'.", other),
                            "Indexing with '[...]' is only supported on List values.",
                        );
                        Type::Unknown
                    }
                }
            }
            Expr::String { .. } => Type::String,
            Expr::InterpolatedString { parts, span } => {
                for part in parts {
                    if let StringPart::Expr(e) = part {
                        let ty = self.check_expr(e);
                        if ty == Type::Unit {
                            self.error(
                                "S011",
                                *span,
                                "Cannot interpolate a 'Unit' value inside a string.",
                                "Use a printable value from i32, i64, f32, f64, String, Bool, List, Map, or Tensor inside '{...}'.",
                            );
                        }
                    }
                }
                Type::String
            }
            Expr::Ident { name, span } => match self.lookup_var(name).cloned() {
                Some(info) => {
                    if !info.ty.is_known() && !info.annotated {
                        self.unresolved_sites += 1;
                    }
                    info.ty
                }
                None => {
                    self.error(
                        "S001",
                        *span,
                        format!("Undefined variable '{}'.", name),
                        self.var_hint(name),
                    );
                    Type::Unknown
                }
            },
            Expr::Unary { op, expr, span } => {
                let ty = self.check_expr(expr);
                match op {
                    UnaryOp::Neg => {
                        if !ty.is_known() {
                            self.unresolved_sites += 1;
                            Type::Unknown
                        } else if ty.is_numeric() {
                            ty
                        } else {
                            self.error(
                                "S004",
                                *span,
                                format!("Cannot apply unary '-' to type '{}'.", ty),
                                "Use unary '-' only with numeric (i32, i64, f32, f64) values.",
                            );
                            Type::Unknown
                        }
                    }
                    UnaryOp::Not => {
                        if !ty.is_known() {
                            self.unresolved_sites += 1;
                            Type::Bool
                        } else if ty == Type::Bool {
                            Type::Bool
                        } else {
                            self.error(
                                "S004",
                                *span,
                                format!("Cannot apply 'not' to type '{}'.", ty),
                                "Use 'not' only with 'Bool' values (e.g., 'not false' or 'not is_ready').",
                            );
                            Type::Bool
                        }
                    }
                }
            }
            Expr::Binary {
                left,
                op,
                right,
                span,
            } => {
                let l = self.check_expr(left);
                let r = self.check_expr(right);
                self.check_binary(l, *op, r, *span)
            }
            // Desugared away at parse time (v1.2); never reaches sema.
            Expr::Field { .. } | Expr::ErrorValue { .. } | Expr::IsError { .. } => Type::Unknown,
            Expr::Call { callee, args, span } => {
                let arg_types: Vec<Type> = args.iter().map(|a| self.check_expr(a)).collect();

                if self.test_mode && (callee == "assert" || callee == "assert_eq") {
                    return self.check_test_builtin(callee, &arg_types, *span);
                }

                if let Some((module, _)) = callee.split_once('.') {
                    return self.check_std_call(module, callee, args, &arg_types, *span);
                }

                let Some(mut info) = self.functions.get(callee).cloned() else {
                    self.error(
                        "S007",
                        *span,
                        format!("Undefined function '{}'.", callee),
                        match did_you_mean(callee, self.functions.keys().map(String::as_str)) {
                            Some(close) => format!("Did you mean '{}'?", close),
                            None => format!(
                                "Declare 'function {}(...) ... end' before calling it.",
                                callee
                            ),
                        },
                    );
                    return Type::Unknown;
                };

                if arg_types.len() != info.param_types.len() {
                    self.error(
                        "S008",
                        *span,
                        format!(
                            "Function '{}' expects {} argument(s), found {}.",
                            callee,
                            info.param_types.len(),
                            arg_types.len()
                        ),
                        format!(
                            "Pass exactly {} argument(s) to '{}'.",
                            info.param_types.len(),
                            callee
                        ),
                    );
                    return info.return_type;
                }

                // Propagate call-site argument types to unannotated parameters during inference,
                // and validate consistency against both explicit and inferred parameter types.
                let mut updated = false;
                for (idx, actual) in arg_types.iter().enumerate() {
                    let expected = &info.param_types[idx];
                    let is_annotated = info.param_annotated[idx];
                    if !expected.is_known() && actual.is_known() && !is_annotated {
                        info.param_types[idx] = actual.clone();
                        updated = true;
                    } else if actual.is_known()
                        && expected.is_known()
                        && actual != expected
                        && !(actual.can_convert_to(expected)
                            && !(!is_annotated && *actual == Type::F64 && *expected == Type::F32))
                    {
                        if is_annotated {
                            self.error(
                                "S004",
                                *span,
                                format!(
                                    "Argument {} of '{}' has wrong type: expected '{}', found '{}'.",
                                    idx + 1,
                                    callee,
                                    expected,
                                    actual
                                ),
                                format!(
                                    "Pass a value of type '{}' for argument {}.",
                                    expected,
                                    idx + 1
                                ),
                            );
                        } else {
                            let param_name = &info.param_names[idx];
                            self.error(
                                "S014",
                                *span,
                                format!(
                                    "Conflicting argument types for unannotated parameter '{}' of '{}': inferred '{}', but this call passes '{}'.",
                                    param_name, callee, expected, actual
                                ),
                                format!(
                                    "Use consistent argument types or split '{}' into separately typed functions (polymorphic calls are not supported).",
                                    callee
                                ),
                            );
                        }
                    }
                }

                if updated {
                    self.functions.insert(callee.clone(), info.clone());
                    self.infer_changed = true;
                }

                if !info.return_type.is_known() {
                    self.unresolved_sites += 1;
                }
                info.return_type
            }
        }
    }

    fn check_test_builtin(&mut self, callee: &str, arg_types: &[Type], span: Span) -> Type {
        match callee {
            "assert" => {
                if arg_types.len() != 1 {
                    self.error(
                        "S008",
                        span,
                        format!(
                            "Function 'assert' expects 1 argument, found {}.",
                            arg_types.len()
                        ),
                        "Call assert(condition) with a Bool expression.",
                    );
                } else if arg_types[0].is_known() && arg_types[0] != Type::Bool {
                    self.error(
                        "S004",
                        span,
                        format!(
                            "'assert' expects a 'Bool' condition, found '{}'.",
                            arg_types[0]
                        ),
                        "Pass a comparison or Bool expression to assert(...).",
                    );
                }
                Type::Unit
            }
            "assert_eq" => {
                if arg_types.len() != 2 {
                    self.error(
                        "S008",
                        span,
                        format!(
                            "Function 'assert_eq' expects 2 arguments, found {}.",
                            arg_types.len()
                        ),
                        "Call assert_eq(actual, expected) with two matching values.",
                    );
                } else if arg_types[0].is_known()
                    && arg_types[1].is_known()
                    && arg_types[0] != arg_types[1]
                {
                    self.error(
                        "S004",
                        span,
                        format!(
                            "'assert_eq' arguments have mismatched types: '{}' vs '{}'.",
                            arg_types[0], arg_types[1]
                        ),
                        "Compare two values of the same type.",
                    );
                }
                Type::Unit
            }
            _ => Type::Unknown,
        }
    }

    fn check_std_call(
        &mut self,
        module: &str,
        callee: &str,
        args: &[Expr],
        arg_types: &[Type],
        span: Span,
    ) -> Type {
        if !is_std_module(module) {
            self.error(
                "S012",
                span,
                format!("Unknown standard library module '{}'.", module),
                match did_you_mean(module, STD_MODULES.iter().copied()) {
                    Some(close) => format!("Did you mean '{}'?", close),
                    None => "Available standard library modules are: math, string, time, list, map, io, convert, json, fs, env, net, http, crypto, tensor.".to_string(),
                },
            );
            return Type::Unknown;
        }
        if !self.imported_std.contains(module) {
            self.error(
                "S013",
                span,
                format!(
                    "Module '{}' is not imported. Add 'use {}' before calling '{}'.",
                    module, module, callee
                ),
                format!("Add 'use {}' at the top of the file.", module),
            );
            return Type::Unknown;
        }
        let Some(sig) = lookup_signature(callee) else {
            self.error(
                "S007",
                span,
                format!("Unknown function '{}' in module '{}'.", callee, module),
                match did_you_mean(callee, STD_FUNCTIONS.iter().copied()) {
                    Some(close) => format!("Did you mean '{}'?", close),
                    None => format!(
                        "Check the function name in standard library module '{}'.",
                        module
                    ),
                },
            );
            return Type::Unknown;
        };

        let resolve_std_type = |st: StdType, arg0: Option<&Type>| -> Type {
            match st {
                StdType::I32 => Type::I32,
                StdType::F64 => Type::F64,
                StdType::String => Type::String,
                StdType::Bool => Type::Bool,
                StdType::Unit => Type::Unit,
                StdType::EmptyMap => Type::EmptyMap,
                StdType::ListElem => match arg0 {
                    Some(Type::List(inner)) => (**inner).clone(),
                    _ => Type::Unknown,
                },
                StdType::MapKey => match arg0 {
                    Some(Type::Map(k, _)) => (**k).clone(),
                    _ => Type::Unknown,
                },
                StdType::MapVal => match arg0 {
                    Some(Type::Map(_, v)) => (**v).clone(),
                    _ => Type::Unknown,
                },
                StdType::ListKeys => match arg0 {
                    Some(Type::Map(k, _)) => Type::List(k.clone()),
                    _ => Type::Unknown,
                },
                StdType::ListVals => match arg0 {
                    Some(Type::Map(_, v)) => Type::List(v.clone()),
                    _ => Type::Unknown,
                },
                StdType::StringList => Type::List(Box::new(Type::String)),
                StdType::StringMap => Type::Map(Box::new(Type::String), Box::new(Type::String)),
                StdType::I32List => Type::List(Box::new(Type::I32)),
                StdType::TensorI32 => Type::Tensor(TensorDtype::I32),
                StdType::TensorF32 => Type::Tensor(TensorDtype::F32),
                StdType::TensorF64 => Type::Tensor(TensorDtype::F64),
                StdType::TensorElem => match arg0 {
                    Some(Type::Tensor(dt)) => Type::Tensor(*dt),
                    _ => Type::Unknown,
                },
                StdType::TensorScalar => match arg0 {
                    Some(Type::Tensor(TensorDtype::I32)) => Type::I32,
                    Some(Type::Tensor(_)) => Type::F64,
                    _ => Type::Unknown,
                },
                StdType::EmptyTensor => Type::EmptyTensor,
                StdType::Number
                | StdType::AnyList
                | StdType::AnyMap
                | StdType::AnyTensor
                | StdType::TensorDataList => Type::Unknown,
            }
        };

        let arg0_ty = arg_types.first();

        if arg_types.len() != sig.params.len() {
            self.error(
                "S008",
                span,
                format!(
                    "Function '{}' expects {} argument(s), found {}.",
                    callee,
                    sig.params.len(),
                    arg_types.len()
                ),
                format!(
                    "Pass exactly {} argument(s) to '{}'.",
                    sig.params.len(),
                    callee
                ),
            );
            return sig
                .ret
                .map(|r| resolve_std_type(r, arg0_ty))
                .unwrap_or(Type::Unknown);
        }

        if sig.mutates_first_arg {
            match args.first() {
                Some(Expr::Ident { name, .. }) => {
                    if let Some(info) = self.lookup_var(name) {
                        if !info.mutable {
                            self.error(
                                "S003",
                                span,
                                format!("Cannot mutate immutable collection '{}'.", name),
                                format!("Declare it as mutable using: var {} = ...", name),
                            );
                        }
                    }
                }
                _ => {
                    self.error(
                        "S018",
                        span,
                        format!(
                            "First argument to '{}' must be a mutable collection variable.",
                            callee
                        ),
                        "Store the collection in a 'var' variable before mutating it.",
                    );
                }
            }
        }

        for (i, (actual, expected_st)) in arg_types.iter().zip(sig.params.iter()).enumerate() {
            if !actual.is_known() {
                continue;
            }
            let ok = match expected_st {
                StdType::I32 => *actual == Type::I32,
                StdType::F64 => *actual == Type::F64,
                StdType::String => *actual == Type::String,
                StdType::Bool => *actual == Type::Bool,
                StdType::Unit => *actual == Type::Unit,
                StdType::Number => actual.is_numeric(),
                StdType::AnyList => actual.is_list(),
                StdType::AnyMap | StdType::StringMap => actual.is_map(),
                StdType::ListElem => match arg0_ty {
                    Some(Type::List(elem)) => actual.can_convert_to(elem),
                    _ => true,
                },
                StdType::MapKey => match arg0_ty {
                    Some(Type::Map(k, _)) => actual.can_convert_to(k),
                    _ => actual.is_supported_map_key(),
                },
                StdType::MapVal => match arg0_ty {
                    Some(Type::Map(_, v)) => actual.can_convert_to(v),
                    _ => actual.is_supported_list_elem(),
                },
                StdType::ListKeys | StdType::ListVals | StdType::StringList | StdType::EmptyMap => {
                    true
                }
                StdType::I32List => matches!(actual, Type::List(inner) if **inner == Type::I32),
                StdType::TensorDataList => {
                    matches!(actual, Type::List(inner) if matches!(**inner, Type::I32 | Type::F64))
                }
                StdType::AnyTensor => matches!(actual, Type::Tensor(_)),
                StdType::TensorI32 => *actual == Type::Tensor(TensorDtype::I32),
                StdType::TensorF32 => *actual == Type::Tensor(TensorDtype::F32),
                StdType::TensorF64 => *actual == Type::Tensor(TensorDtype::F64),
                StdType::TensorElem | StdType::TensorScalar | StdType::EmptyTensor => true,
            };
            if !ok {
                let expected_desc = match expected_st {
                    StdType::ListElem => {
                        format!("List element ({})", resolve_std_type(*expected_st, arg0_ty))
                    }
                    StdType::MapKey => {
                        format!("Map key ({})", resolve_std_type(*expected_st, arg0_ty))
                    }
                    StdType::MapVal => {
                        format!("Map value ({})", resolve_std_type(*expected_st, arg0_ty))
                    }
                    other => format!("{:?}", other),
                };
                self.error(
                    "S004",
                    span,
                    format!(
                        "Argument {} of '{}' has wrong type: expected {}, found '{}'.",
                        i + 1,
                        callee,
                        expected_desc,
                        actual
                    ),
                    format!("Pass a valid argument type to '{}'.", callee),
                );
            }
        }

        if sig.matching_args && arg_types.len() == 2 {
            if arg_types[0].is_known()
                && arg_types[1].is_known()
                && arg_types[0] != arg_types[1]
                && arg_types[0].promoted(&arg_types[1]).is_none()
            {
                self.error(
                    "S004",
                    span,
                    format!(
                        "Arguments to '{}' must have matching types, found '{}' and '{}'.",
                        callee, arg_types[0], arg_types[1]
                    ),
                    format!("Pass two values of the same type to '{}'.", callee),
                );
            }
        }

        match sig.ret {
            Some(r) => resolve_std_type(r, arg0_ty),
            None => match (arg_types.first(), arg_types.get(1)) {
                (Some(a), Some(b)) => a.promoted(b).unwrap_or_else(|| a.clone()),
                (Some(a), None) => a.clone(),
                _ => Type::Unknown,
            },
        }
    }

    fn check_binary(&mut self, left: Type, op: BinOp, right: Type, span: Span) -> Type {
        if !left.is_known() || !right.is_known() {
            self.unresolved_sites += 1;
            return match op {
                BinOp::Eq
                | BinOp::NotEq
                | BinOp::Lt
                | BinOp::LtEq
                | BinOp::Gt
                | BinOp::GtEq
                | BinOp::And
                | BinOp::Or => Type::Bool,
                _ => Type::Unknown,
            };
        }
        match op {
            BinOp::Add if left == Type::String && right == Type::String => Type::String,
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                match left.promoted(&right) {
                    Some(t) => t,
                    None => {
                        self.error(
                            "S004",
                            span,
                            format!(
                                "Cannot apply '{}' to '{}' and '{}'.",
                                op_symbol(op),
                                left,
                                right
                            ),
                            "Arithmetic requires numeric operands (i32, i64, f32, f64; mixed numerics promote), or two 'String' values for '+'.",
                        );
                        Type::Unknown
                    }
                }
            }
            BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => {
                if left.promoted(&right).is_some() {
                    Type::Bool
                } else {
                    self.error(
                        "S004",
                        span,
                        format!(
                            "Cannot compare '{}' and '{}' with '{}'.",
                            left,
                            right,
                            op_symbol(op)
                        ),
                        "Ordering comparisons require numeric operands (mixed numerics promote).",
                    );
                    Type::Bool
                }
            }
            BinOp::Eq | BinOp::NotEq => {
                if (left == right && left != Type::Unit && !matches!(left, Type::Tensor(_)))
                    || left.promoted(&right).is_some()
                {
                    Type::Bool
                } else {
                    self.error(
                        "S004",
                        span,
                        format!(
                            "Cannot compare '{}' and '{}' with '{}'.",
                            left,
                            right,
                            op_symbol(op)
                        ),
                        "Use matching types on both sides of '==' or '!=' (mixed numerics promote).",
                    );
                    Type::Bool
                }
            }
            BinOp::And | BinOp::Or => {
                if left == Type::Bool && right == Type::Bool {
                    Type::Bool
                } else {
                    self.error(
                        "S004",
                        span,
                        format!(
                            "Logical operator '{}' requires 'Bool' operands, found '{}' and '{}'.",
                            op_symbol(op),
                            left,
                            right
                        ),
                        format!("Use Bool expressions on both sides of '{}'.", op_symbol(op)),
                    );
                    Type::Bool
                }
            }
        }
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

/// Convenience helper: tokenize, parse, and statically check a `.ve` source string.
pub fn check_source(file: &str, source: &str) -> Result<CheckSummary, Vec<Diagnostic>> {
    let program = veyxon_syntax::parse(file, source)?;
    Checker::new(file).check(&program)
}
