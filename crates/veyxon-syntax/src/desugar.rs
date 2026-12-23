//! v1.2 desugaring: structs + methods, Result-style error handling and
//! namespaced module imports are lowered onto existing constructs
//! (`Map<String, String>`, plain functions, `use`) at parse time, so the
//! interpreter, bytecode VM, LLVM native and WASM backends all inherit
//! identical behaviour with no per-engine code.
//!
//! Representation (documented in USER_GUIDE.md):
//! - A struct value is a `Map<String, String>` with a `__type` entry and one
//!   entry per field, stringified on write and converted back to the field's
//!   declared type on read. Field types: i32, i64, f32, f64, String, Bool.
//! - An error result is a map with a `__veyxon_error` entry (the message).
//!   A function that returns `error "..."` anywhere has its other return
//!   values wrapped as ok results (`__veyxon_value` entry, read via
//!   `result.value` as text). `result is error` tests for the error entry.
//! - `import helpers` loads `helpers.vy`; `helpers.add(...)` calls its
//!   `add` function. `import math` is the standard-library import.

use std::collections::{HashMap, HashSet};

use veyxon_diag::{Diagnostic, Span};

use crate::ast::{BinOp, Expr, ForTarget, Param, Program, Stmt, StringPart, TypeAnnotation};

/// Keep in sync with `veyxon_std::STD_MODULES` (syntax cannot depend on std).
const STD_MODULES: &[&str] = &[
    "math", "string", "time", "list", "map", "io", "convert", "json", "fs", "env", "net", "http",
    "crypto", "tensor",
];

const FIELD_TYPES: &[&str] = &["i32", "i64", "f32", "f64", "String", "Bool"];

#[derive(Clone)]
struct StructDef {
    fields: Vec<(String, String)>, // (name, type name)
    methods: HashSet<String>,
}

pub fn desugar(file: &str, program: Program) -> Result<Program, Vec<Diagnostic>> {
    let mut d = Desugar {
        file: file.to_string(),
        structs: HashMap::new(),
        namespaces: HashSet::new(),
        struct_vars: HashMap::new(),
        needs_map: false,
        needs_convert: false,
        needs_error_helpers: false,
        diagnostics: Vec::new(),
    };
    // First pass: collect struct definitions and imported namespaces.
    for stmt in &program.statements {
        match stmt {
            Stmt::StructDecl {
                name,
                fields,
                methods,
                span,
            } => {
                let mut def = StructDef {
                    fields: Vec::new(),
                    methods: HashSet::new(),
                };
                for f in fields {
                    let ty =
                        f.ty.as_ref()
                            .map(|t| t.name.clone())
                            .unwrap_or_else(|| "String".to_string());
                    if !FIELD_TYPES.contains(&ty.as_str()) {
                        d.error(
                            "S030",
                            f.span,
                            format!(
                                "Struct field '{}.{}' has unsupported type '{}'.",
                                name, f.name, ty
                            ),
                            "Use one of: i32, i64, f32, f64, String, Bool.",
                        );
                    }
                    def.fields.push((f.name.clone(), ty));
                }
                for m in methods {
                    if let Stmt::Function { name: mname, .. } = m {
                        def.methods.insert(mname.clone());
                    }
                }
                if d.structs.insert(name.clone(), def).is_some() {
                    d.error(
                        "S031",
                        *span,
                        format!("Struct '{}' is declared more than once.", name),
                        "Rename one of the structs.",
                    );
                }
            }
            Stmt::Import { module, .. } if !STD_MODULES.contains(&module.as_str()) => {
                d.namespaces.insert(module.clone());
            }
            Stmt::Use { path, .. } => {
                if let Some(stem) = path.rsplit('/').next().and_then(|f| f.strip_suffix(".vy")) {
                    d.namespaces.insert(stem.to_string());
                }
            }
            _ => {}
        }
    }

    let mut out = Vec::new();
    for stmt in program.statements {
        out.extend(d.stmt(stmt));
    }
    if !d.diagnostics.is_empty() {
        return Err(d.diagnostics);
    }

    let mut prelude = Vec::new();
    let span = Span::new(1, 1, 1);
    if d.needs_map {
        prelude.push(Stmt::UseStd {
            module: "map".to_string(),
            span,
        });
    }
    if d.needs_convert {
        prelude.push(Stmt::UseStd {
            module: "convert".to_string(),
            span,
        });
    }
    if d.needs_error_helpers {
        prelude.push(helper_fn("__veyxon_error", "__veyxon_error", span));
        prelude.push(helper_fn("__veyxon_ok", "__veyxon_value", span));
    }
    prelude.extend(out);
    Ok(Program {
        statements: prelude,
    })
}

/// `function __veyxon_error(message) var __r: Map<String,String> = map.new()
///  map.set(__r, "__veyxon_error", message) return __r end`
fn helper_fn(name: &str, key: &str, span: Span) -> Stmt {
    Stmt::Function {
        name: name.to_string(),
        params: vec![Param {
            name: "message".to_string(),
            ty: Some(TypeAnnotation {
                name: "String".to_string(),
                type_args: Vec::new(),
                span,
            }),
            span,
        }],
        return_ty: None,
        body: vec![
            Stmt::VarDecl {
                mutable: true,
                name: "__r".to_string(),
                ty: Some(map_string_string(span)),
                value: call("map.new", vec![], span),
                span,
            },
            Stmt::Expr {
                expr: call(
                    "map.set",
                    vec![
                        ident("__r", span),
                        Expr::String {
                            value: key.to_string(),
                            span,
                        },
                        ident("message", span),
                    ],
                    span,
                ),
                span,
            },
            Stmt::Return {
                value: Some(ident("__r", span)),
                span,
            },
        ],
        span,
    }
}

fn map_string_string(span: Span) -> TypeAnnotation {
    let s = |span| TypeAnnotation {
        name: "String".to_string(),
        type_args: Vec::new(),
        span,
    };
    TypeAnnotation {
        name: "Map".to_string(),
        type_args: vec![s(span), s(span)],
        span,
    }
}

fn ident(name: &str, span: Span) -> Expr {
    Expr::Ident {
        name: name.to_string(),
        span,
    }
}

fn call(callee: &str, args: Vec<Expr>, span: Span) -> Expr {
    Expr::Call {
        callee: callee.to_string(),
        args,
        span,
    }
}

/// Stringify any value via interpolation: `"{expr}"`.
fn stringify(expr: Expr, span: Span) -> Expr {
    if matches!(expr, Expr::String { .. }) {
        return expr;
    }
    Expr::InterpolatedString {
        parts: vec![StringPart::Expr(expr)],
        span,
    }
}

struct Desugar {
    file: String,
    structs: HashMap<String, StructDef>,
    namespaces: HashSet<String>,
    struct_vars: HashMap<String, String>,
    needs_map: bool,
    needs_convert: bool,
    needs_error_helpers: bool,
    diagnostics: Vec<Diagnostic>,
}

impl Desugar {
    fn error(&mut self, code: &'static str, span: Span, msg: String, hint: &str) {
        self.diagnostics.push(Diagnostic::error(
            code,
            self.file.clone(),
            span,
            msg,
            hint.to_string(),
        ));
    }

    fn map_ty(&mut self, ty: Option<TypeAnnotation>) -> Option<TypeAnnotation> {
        ty.map(|t| {
            if self.structs.contains_key(&t.name) || t.name == "Result" {
                map_string_string(t.span)
            } else {
                t
            }
        })
    }

    fn stmt(&mut self, stmt: Stmt) -> Vec<Stmt> {
        match stmt {
            Stmt::StructDecl {
                name,
                fields,
                methods,
                span,
            } => {
                self.needs_map = true;
                let def = self.structs.get(&name).cloned().unwrap_or(StructDef {
                    fields: Vec::new(),
                    methods: HashSet::new(),
                });
                // Constructor: function Point(x, y) -> map with __type + fields.
                let mut body = vec![Stmt::VarDecl {
                    mutable: true,
                    name: "__s".to_string(),
                    ty: Some(map_string_string(span)),
                    value: call("map.new", vec![], span),
                    span,
                }];
                body.push(Stmt::Expr {
                    expr: call(
                        "map.set",
                        vec![
                            ident("__s", span),
                            Expr::String {
                                value: "__type".to_string(),
                                span,
                            },
                            Expr::String {
                                value: name.clone(),
                                span,
                            },
                        ],
                        span,
                    ),
                    span,
                });
                for (fname, _) in &def.fields {
                    body.push(Stmt::Expr {
                        expr: call(
                            "map.set",
                            vec![
                                ident("__s", span),
                                Expr::String {
                                    value: fname.clone(),
                                    span,
                                },
                                stringify(ident(fname, span), span),
                            ],
                            span,
                        ),
                        span,
                    });
                }
                body.push(Stmt::Return {
                    value: Some(ident("__s", span)),
                    span,
                });
                let mut out = vec![Stmt::Function {
                    name: name.clone(),
                    params: fields,
                    return_ty: None,
                    body,
                    span,
                }];
                for m in methods {
                    if let Stmt::Function {
                        name: mname,
                        mut params,
                        return_ty,
                        body,
                        span: mspan,
                    } = m
                    {
                        // First param is `self`, typed as the struct.
                        if let Some(first) = params.first_mut() {
                            first.ty = Some(map_string_string(mspan));
                        } else {
                            self.error(
                                "S032",
                                mspan,
                                format!(
                                    "Method '{}.{}' must take 'self' as its first parameter.",
                                    name, mname
                                ),
                                "Write the method like: function sum(self) ... end",
                            );
                        }
                        let saved = self.struct_vars.clone();
                        if let Some(first) = params.first() {
                            self.struct_vars.insert(first.name.clone(), name.clone());
                        }
                        for p in params.iter().skip(1) {
                            if let Some(t) = &p.ty {
                                if self.structs.contains_key(&t.name) {
                                    self.struct_vars.insert(p.name.clone(), t.name.clone());
                                }
                            }
                        }
                        let body = self.function_body(body);
                        self.struct_vars = saved;
                        out.push(Stmt::Function {
                            name: format!("{}__{}", name, mname),
                            params: params
                                .into_iter()
                                .map(|p| Param {
                                    ty: self.map_ty(p.ty),
                                    ..p
                                })
                                .collect(),
                            return_ty: self.map_ty(return_ty),
                            body,
                            span: mspan,
                        });
                    }
                }
                out
            }
            Stmt::FieldAssign {
                target,
                field,
                value,
                span,
            } => {
                self.needs_map = true;
                let value = self.expr(value);
                match self.struct_vars.get(&target).cloned() {
                    Some(sname) => {
                        let known = self
                            .structs
                            .get(&sname)
                            .map(|d| d.fields.iter().any(|(f, _)| f == &field))
                            .unwrap_or(false);
                        if !known {
                            self.error(
                                "S033",
                                span,
                                format!("Struct '{}' has no field '{}'.", sname, field),
                                "Check the field name in the struct declaration.",
                            );
                        }
                        vec![Stmt::Expr {
                            expr: call(
                                "map.set",
                                vec![
                                    ident(&target, span),
                                    Expr::String { value: field, span },
                                    stringify(value, span),
                                ],
                                span,
                            ),
                            span,
                        }]
                    }
                    None => {
                        self.error(
                            "S033",
                            span,
                            format!(
                                "Cannot assign field '{}' — '{}' is not a known struct value.",
                                field, target
                            ),
                            "Create it with the struct constructor first, e.g. p = Point(3, 4).",
                        );
                        Vec::new()
                    }
                }
            }
            Stmt::Import { module, span } => {
                if STD_MODULES.contains(&module.as_str()) {
                    vec![Stmt::UseStd { module, span }]
                } else {
                    // Namespaced local module: import helpers -> use "helpers.vy"
                    vec![Stmt::Use {
                        path: format!("{}.vy", module),
                        span,
                    }]
                }
            }
            Stmt::VarDecl {
                mutable,
                name,
                ty,
                value,
                span,
            } => {
                if let Some(t) = &ty {
                    if self.structs.contains_key(&t.name) {
                        self.struct_vars.insert(name.clone(), t.name.clone());
                    }
                }
                if let Expr::Call { callee, .. } = &value {
                    if self.structs.contains_key(callee) {
                        self.struct_vars.insert(name.clone(), callee.clone());
                    }
                }
                vec![Stmt::VarDecl {
                    mutable,
                    name,
                    ty: self.map_ty(ty),
                    value: self.expr(value),
                    span,
                }]
            }
            Stmt::Function {
                name,
                params,
                return_ty,
                body,
                span,
            } => {
                let saved = self.struct_vars.clone();
                for p in &params {
                    if let Some(t) = &p.ty {
                        if self.structs.contains_key(&t.name) {
                            self.struct_vars.insert(p.name.clone(), t.name.clone());
                        }
                    }
                }
                let body = self.function_body(body);
                self.struct_vars = saved;
                vec![Stmt::Function {
                    name,
                    params: params
                        .into_iter()
                        .map(|p| Param {
                            ty: self.map_ty(p.ty),
                            ..p
                        })
                        .collect(),
                    return_ty: self.map_ty(return_ty),
                    body,
                    span,
                }]
            }
            Stmt::If {
                condition,
                then_body,
                else_ifs,
                else_body,
                span,
            } => vec![Stmt::If {
                condition: self.expr(condition),
                then_body: self.stmts(then_body),
                else_ifs: else_ifs
                    .into_iter()
                    .map(|(c, b)| (self.expr(c), self.stmts(b)))
                    .collect(),
                else_body: else_body.map(|b| self.stmts(b)),
                span,
            }],
            Stmt::Repeat { count, body, span } => vec![Stmt::Repeat {
                count: self.expr(count),
                body: self.stmts(body),
                span,
            }],
            Stmt::While {
                condition,
                body,
                span,
            } => vec![Stmt::While {
                condition: self.expr(condition),
                body: self.stmts(body),
                span,
            }],
            Stmt::For {
                var_name,
                iter,
                body,
                span,
            } => vec![Stmt::For {
                var_name,
                iter: match iter {
                    ForTarget::Expr(e) => ForTarget::Expr(self.expr(e)),
                    ForTarget::Range {
                        start,
                        end,
                        inclusive,
                    } => ForTarget::Range {
                        start: self.expr(start),
                        end: self.expr(end),
                        inclusive,
                    },
                },
                body: self.stmts(body),
                span,
            }],
            Stmt::Show { value, span } => vec![Stmt::Show {
                value: self.expr(value),
                span,
            }],
            Stmt::IndexAssign {
                target,
                index,
                value,
                span,
            } => vec![Stmt::IndexAssign {
                target,
                index: self.expr(index),
                value: self.expr(value),
                span,
            }],
            Stmt::Return { value, span } => vec![Stmt::Return {
                value: value.map(|v| self.expr(v)),
                span,
            }],
            Stmt::Expr { expr, span } => vec![Stmt::Expr {
                expr: self.expr(expr),
                span,
            }],
            other => vec![other],
        }
    }

    fn stmts(&mut self, stmts: Vec<Stmt>) -> Vec<Stmt> {
        stmts.into_iter().flat_map(|s| self.stmt(s)).collect()
    }

    /// Transform a function body; if it returns `error ...` anywhere, wrap
    /// every other return value as an ok result.
    fn function_body(&mut self, body: Vec<Stmt>) -> Vec<Stmt> {
        let returns_error = body.iter().any(stmt_returns_error);
        let body = self.stmts(body);
        if returns_error {
            self.needs_error_helpers = true;
            self.needs_map = true;
            body.into_iter().map(wrap_return).collect()
        } else {
            body
        }
    }

    fn expr(&mut self, expr: Expr) -> Expr {
        match expr {
            Expr::ErrorValue { message, span } => {
                self.needs_error_helpers = true;
                self.needs_map = true;
                let message = self.expr(*message);
                call("__veyxon_error", vec![stringify(message, span)], span)
            }
            Expr::IsError {
                expr,
                negated,
                span,
            } => {
                self.needs_map = true;
                let inner = call(
                    "map.contains",
                    vec![
                        self.expr(*expr),
                        Expr::String {
                            value: "__veyxon_error".to_string(),
                            span,
                        },
                    ],
                    span,
                );
                if negated {
                    Expr::Unary {
                        op: crate::ast::UnaryOp::Not,
                        expr: Box::new(inner),
                        span,
                    }
                } else {
                    inner
                }
            }
            Expr::Field {
                target,
                field,
                span,
            } => {
                self.needs_map = true;
                let target_name = if let Expr::Ident { name, .. } = &*target {
                    Some(name.clone())
                } else {
                    None
                };
                let target = self.expr(*target);
                if let Some(sname) = target_name
                    .as_ref()
                    .and_then(|n| self.struct_vars.get(n).cloned())
                {
                    let fty = self.structs.get(&sname).and_then(|d| {
                        d.fields
                            .iter()
                            .find(|(f, _)| f == &field)
                            .map(|(_, t)| t.clone())
                    });
                    match fty {
                        Some(ty) => {
                            let raw = call(
                                "map.get",
                                vec![target, Expr::String { value: field, span }],
                                span,
                            );
                            match ty.as_str() {
                                "i32" | "i64" => {
                                    self.needs_convert = true;
                                    call("convert.to_int", vec![raw], span)
                                }
                                "f32" | "f64" => {
                                    self.needs_convert = true;
                                    call("convert.to_number", vec![raw], span)
                                }
                                "Bool" => Expr::Binary {
                                    left: Box::new(raw),
                                    op: BinOp::Eq,
                                    right: Box::new(Expr::String {
                                        value: "true".to_string(),
                                        span,
                                    }),
                                    span,
                                },
                                _ => raw,
                            }
                        }
                        None => {
                            self.error(
                                "S033",
                                span,
                                format!("Struct '{}' has no field '{}'.", sname, field),
                                "Check the field name in the struct declaration.",
                            );
                            target
                        }
                    }
                } else if field == "message" || field == "value" {
                    let key = if field == "message" {
                        "__veyxon_error"
                    } else {
                        "__veyxon_value"
                    };
                    call(
                        "map.get",
                        vec![
                            target,
                            Expr::String {
                                value: key.to_string(),
                                span,
                            },
                        ],
                        span,
                    )
                } else {
                    self.error(
                        "S033",
                        span,
                        format!(
                            "Unknown field '{}' — the value is not a known struct or result.",
                            field
                        ),
                        "Create struct values with the constructor (p = Point(3, 4)) or annotate the variable (p: Point = ...).",
                    );
                    target
                }
            }
            Expr::Call { callee, args, span } => {
                let args: Vec<Expr> = args.into_iter().map(|a| self.expr(a)).collect();
                if let Some((prefix, member)) = callee.split_once('.') {
                    if let Some(sname) = self.struct_vars.get(prefix).cloned() {
                        let known = self
                            .structs
                            .get(&sname)
                            .map(|d| d.methods.contains(member))
                            .unwrap_or(false);
                        if !known {
                            self.error(
                                "S034",
                                span,
                                format!("Struct '{}' has no method '{}'.", sname, member),
                                "Check the method name in the struct declaration.",
                            );
                        }
                        let mut full = vec![ident(prefix, span)];
                        full.extend(args);
                        return call(&format!("{}__{}", sname, member), full, span);
                    }
                    if self.namespaces.contains(prefix) {
                        return call(member, args, span);
                    }
                }
                Expr::Call { callee, args, span }
            }
            Expr::Binary {
                left,
                op,
                right,
                span,
            } => Expr::Binary {
                left: Box::new(self.expr(*left)),
                op,
                right: Box::new(self.expr(*right)),
                span,
            },
            Expr::Unary { op, expr, span } => Expr::Unary {
                op,
                expr: Box::new(self.expr(*expr)),
                span,
            },
            Expr::List { elements, span } => Expr::List {
                elements: elements.into_iter().map(|e| self.expr(e)).collect(),
                span,
            },
            Expr::Index {
                target,
                index,
                span,
            } => Expr::Index {
                target: Box::new(self.expr(*target)),
                index: Box::new(self.expr(*index)),
                span,
            },
            Expr::InterpolatedString { parts, span } => Expr::InterpolatedString {
                parts: parts
                    .into_iter()
                    .map(|p| match p {
                        StringPart::Expr(e) => StringPart::Expr(self.expr(e)),
                        text => text,
                    })
                    .collect(),
                span,
            },
            other => other,
        }
    }
}

fn stmt_returns_error(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Return {
            value: Some(Expr::ErrorValue { .. }),
            ..
        } => true,
        Stmt::If {
            then_body,
            else_ifs,
            else_body,
            ..
        } => {
            then_body.iter().any(stmt_returns_error)
                || else_ifs
                    .iter()
                    .any(|(_, b)| b.iter().any(stmt_returns_error))
                || else_body
                    .as_ref()
                    .map(|b| b.iter().any(stmt_returns_error))
                    .unwrap_or(false)
        }
        Stmt::Repeat { body, .. } | Stmt::While { body, .. } | Stmt::For { body, .. } => {
            body.iter().any(stmt_returns_error)
        }
        _ => false,
    }
}

/// Wrap plain returns as ok results; error returns are already
/// `__veyxon_error(...)` calls after expr desugaring.
fn wrap_return(stmt: Stmt) -> Stmt {
    match stmt {
        Stmt::Return { value, span } => {
            let is_error_call = matches!(
                &value,
                Some(Expr::Call { callee, .. }) if callee == "__veyxon_error"
            );
            if is_error_call {
                Stmt::Return { value, span }
            } else {
                let v = value.unwrap_or(Expr::String {
                    value: String::new(),
                    span,
                });
                Stmt::Return {
                    value: Some(call("__veyxon_ok", vec![stringify(v, span)], span)),
                    span,
                }
            }
        }
        Stmt::If {
            condition,
            then_body,
            else_ifs,
            else_body,
            span,
        } => Stmt::If {
            condition,
            then_body: then_body.into_iter().map(wrap_return).collect(),
            else_ifs: else_ifs
                .into_iter()
                .map(|(c, b)| (c, b.into_iter().map(wrap_return).collect()))
                .collect(),
            else_body: else_body.map(|b| b.into_iter().map(wrap_return).collect()),
            span,
        },
        Stmt::Repeat { count, body, span } => Stmt::Repeat {
            count,
            body: body.into_iter().map(wrap_return).collect(),
            span,
        },
        Stmt::While {
            condition,
            body,
            span,
        } => Stmt::While {
            condition,
            body: body.into_iter().map(wrap_return).collect(),
            span,
        },
        Stmt::For {
            var_name,
            iter,
            body,
            span,
        } => Stmt::For {
            var_name,
            iter,
            body: body.into_iter().map(wrap_return).collect(),
            span,
        },
        other => other,
    }
}
