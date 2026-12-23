use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use lsp_types::Uri;
use veyxon_diag::{Diagnostic, Span};
use veyxon_pkg::PackageTarget;
use veyxon_sema::{Checker, LspFuncSig, LspVarSymbol, Type};
use veyxon_std::is_std_module;
use veyxon_syntax::{parse, tokenize, Program, Stmt, TokenKind};

use crate::position::{path_to_uri, uri_to_path_buf};

#[derive(Debug, Clone)]
pub struct FunctionDef {
    pub name: String,
    pub uri: Uri,
    pub span: Span,
    pub params: Vec<(String, Span)>,
}

#[derive(Debug, Clone)]
pub struct VarDef {
    pub name: String,
    pub mutable: bool,
    pub is_param: bool,
    pub ty: Option<Type>,
    pub span: Span,
    pub scope_start_line: usize,
    pub scope_end_line: usize,
}

#[derive(Debug, Clone)]
pub struct ImportDef {
    pub label: String,
    pub is_std: bool,
    pub target_uri: Option<Uri>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct DocumentAnalysis {
    pub diagnostics: Vec<Diagnostic>,
    pub function_sigs: HashMap<String, LspFuncSig>,
    pub var_symbols: Vec<LspVarSymbol>,
    pub functions: Vec<FunctionDef>,
    pub vars: Vec<VarDef>,
    pub imports: Vec<ImportDef>,
    pub std_imports: HashSet<String>,
}

#[derive(Debug, Clone)]
pub struct DocumentState {
    pub version: i32,
    pub text: String,
    pub analysis: DocumentAnalysis,
}

pub fn analyze_document(
    uri: &Uri,
    text: &str,
    open_docs: &HashMap<Uri, DocumentState>,
) -> DocumentAnalysis {
    let file_label = uri_to_path_buf(uri)
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| uri.as_str().to_string());

    let parsed = match parse(&file_label, text) {
        Ok(p) => p,
        Err(diags) => {
            // Graceful fallback for incomplete code while typing: extract token-level symbols.
            let (functions, vars, imports, std_imports) = extract_partial_symbols(uri, text);
            return DocumentAnalysis {
                diagnostics: diags,
                function_sigs: HashMap::new(),
                var_symbols: Vec::new(),
                functions,
                vars,
                imports,
                std_imports,
            };
        }
    };

    let mut all_diags = Vec::new();
    let mut imported_stmts = Vec::new();
    let mut functions = Vec::new();
    let mut vars = Vec::new();
    let mut imports = Vec::new();
    let mut std_imports = HashSet::new();

    let entry_path = uri_to_path_buf(uri);
    let project_root = entry_path
        .as_ref()
        .and_then(|p| p.parent())
        .map(|p| p.canonicalize().unwrap_or_else(|_| p.to_path_buf()));

    let pkg_map: BTreeMap<String, PackageTarget> = match entry_path
        .as_ref()
        .map(|ep| veyxon_pkg::resolve_project_packages(ep))
    {
        Some(Ok(Some(pkgs))) => pkgs,
        Some(Ok(None)) | None => BTreeMap::new(),
        Some(Err(err)) => {
            all_diags.push(Diagnostic::error(
                err.code,
                &file_label,
                Span::new(1, 1, 1),
                err.message,
                err.hint,
            ));
            BTreeMap::new()
        }
    };

    let mut visited_modules = HashSet::new();
    if let Some(ref ep) = entry_path {
        if let Ok(canon) = ep.canonicalize() {
            visited_modules.insert(canon);
        }
    }

    let line_count = text.split('\n').count().max(1);

    for stmt in &parsed.statements {
        match stmt {
            Stmt::UseStd { module, span } => {
                if is_std_module(module) {
                    std_imports.insert(module.clone());
                    imports.push(ImportDef {
                        label: module.clone(),
                        is_std: true,
                        target_uri: None,
                        span: *span,
                    });
                    imported_stmts.push(stmt.clone());
                } else if let Some(pkg) = pkg_map.get(module) {
                    let target_uri = load_canonical_module_for_lsp(
                        &pkg.entry_file,
                        &pkg.package_root,
                        &pkg_map,
                        open_docs,
                        &mut visited_modules,
                        &mut imported_stmts,
                        &mut functions,
                        &mut all_diags,
                    );
                    imports.push(ImportDef {
                        label: module.clone(),
                        is_std: false,
                        target_uri,
                        span: *span,
                    });
                } else {
                    std_imports.insert(module.clone());
                    imports.push(ImportDef {
                        label: module.clone(),
                        is_std: true,
                        target_uri: None,
                        span: *span,
                    });
                    imported_stmts.push(stmt.clone());
                }
            }
            Stmt::Use {
                path: rel_path,
                span,
            } => {
                let mut target_uri = None;
                if let (Some(ref ep), Some(ref root)) = (&entry_path, &project_root) {
                    if let Some(base_dir) = ep.parent() {
                        let resolved = resolve_module_for_lsp(
                            &file_label,
                            base_dir,
                            root,
                            rel_path,
                            *span,
                            &pkg_map,
                            open_docs,
                            &mut visited_modules,
                            &mut imported_stmts,
                            &mut functions,
                            &mut all_diags,
                        );
                        target_uri = resolved;
                    }
                }
                imports.push(ImportDef {
                    label: rel_path.clone(),
                    is_std: false,
                    target_uri,
                    span: *span,
                });
            }
            Stmt::Function {
                name,
                params,
                return_ty: _,
                body,
                span,
            } => {
                let fn_end = estimate_block_end(body, span.line, line_count);
                let mut param_defs = Vec::with_capacity(params.len());
                for p in params {
                    param_defs.push((p.name.clone(), p.span));
                    vars.push(VarDef {
                        name: p.name.clone(),
                        mutable: false,
                        is_param: true,
                        ty: None,
                        span: p.span,
                        scope_start_line: span.line,
                        scope_end_line: fn_end,
                    });
                }
                collect_body_vars(body, span.line, fn_end, &mut vars);
                functions.push(FunctionDef {
                    name: name.clone(),
                    uri: uri.clone(),
                    span: *span,
                    params: param_defs,
                });
            }
            _ => {}
        }
    }

    // Top-level variables (outside functions)
    collect_top_level_vars(&parsed.statements, line_count, &mut vars);

    // Combine imported std/functions + entry program for semantic checking.
    let mut combined_stmts = imported_stmts;
    for stmt in &parsed.statements {
        if !matches!(stmt, Stmt::Use { .. } | Stmt::UseStd { .. }) {
            combined_stmts.push(stmt.clone());
        }
    }
    let combined_program = Program {
        statements: combined_stmts,
    };

    let mut checker = Checker::new(&file_label);
    if file_label.ends_with("_test.vy") {
        checker = checker.with_test_builtins();
    }
    let sema = checker.check_for_lsp(&combined_program);
    all_diags.extend(sema.diagnostics);

    // Attach resolved types from `sema.var_symbols` to `vars` by `(name, line, col)`.
    for v in &mut vars {
        if let Some(sym) = sema
            .var_symbols
            .iter()
            .find(|s| {
                s.name == v.name && s.span.line == v.span.line && s.span.column == v.span.column
            })
            .or_else(|| sema.var_symbols.iter().find(|s| s.name == v.name))
        {
            v.ty = Some(sym.ty.clone());
        }
    }

    DocumentAnalysis {
        diagnostics: all_diags,
        function_sigs: sema.function_sigs,
        var_symbols: sema.var_symbols,
        functions,
        vars,
        imports,
        std_imports,
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_module_for_lsp(
    importing_file: &str,
    base_dir: &Path,
    project_root: &Path,
    rel_path: &str,
    span: Span,
    pkg_map: &BTreeMap<String, PackageTarget>,
    open_docs: &HashMap<Uri, DocumentState>,
    visited: &mut HashSet<PathBuf>,
    imported_stmts: &mut Vec<Stmt>,
    functions: &mut Vec<FunctionDef>,
    diags: &mut Vec<Diagnostic>,
) -> Option<Uri> {
    if !rel_path.ends_with(".vy") {
        diags.push(Diagnostic::error(
            "M002",
            importing_file,
            span,
            format!("Unsupported imported module extension '{}'.", rel_path),
            "VEYXON modules must use the '.vy' extension.",
        ));
        return None;
    }

    let candidate = base_dir.join(rel_path);
    let canon = match candidate.canonicalize() {
        Ok(c) => c,
        Err(_) => {
            diags.push(Diagnostic::error(
                "M001",
                importing_file,
                span,
                format!("Could not find imported module '{}'.", rel_path),
                "Check the relative path in 'use \"...\"'.",
            ));
            return None;
        }
    };

    if !canon.starts_with(project_root) {
        diags.push(Diagnostic::error(
            "M003",
            importing_file,
            span,
            format!("Imported path '{}' escapes the project root.", rel_path),
            "Keep module imports inside the entry file's directory.",
        ));
        return None;
    }

    load_canonical_module_for_lsp(
        &canon,
        project_root,
        pkg_map,
        open_docs,
        visited,
        imported_stmts,
        functions,
        diags,
    )
}

#[allow(clippy::too_many_arguments)]
fn load_canonical_module_for_lsp(
    canon: &Path,
    project_root: &Path,
    pkg_map: &BTreeMap<String, PackageTarget>,
    open_docs: &HashMap<Uri, DocumentState>,
    visited: &mut HashSet<PathBuf>,
    imported_stmts: &mut Vec<Stmt>,
    functions: &mut Vec<FunctionDef>,
    diags: &mut Vec<Diagnostic>,
) -> Option<Uri> {
    let target_uri = path_to_uri(canon);
    if !visited.insert(canon.to_path_buf()) {
        return target_uri;
    }

    let mod_text = target_uri
        .as_ref()
        .and_then(|u| open_docs.get(u).map(|d| d.text.clone()))
        .or_else(|| fs::read_to_string(canon).ok());

    let Some(mod_src) = mod_text else {
        return target_uri;
    };

    let mod_label = canon.display().to_string();
    if let Ok(mod_prog) = parse(&mod_label, &mod_src) {
        for stmt in mod_prog.statements {
            match &stmt {
                Stmt::UseStd { module, .. } => {
                    if !is_std_module(module) {
                        if let Some(pkg) = pkg_map.get(module) {
                            load_canonical_module_for_lsp(
                                &pkg.entry_file,
                                &pkg.package_root,
                                pkg_map,
                                open_docs,
                                visited,
                                imported_stmts,
                                functions,
                                diags,
                            );
                            continue;
                        }
                    }
                    imported_stmts.push(stmt);
                }
                Stmt::Use {
                    path: nested_rel,
                    span: nspan,
                } => {
                    if let Some(mod_dir) = canon.parent() {
                        resolve_module_for_lsp(
                            &mod_label,
                            mod_dir,
                            project_root,
                            nested_rel,
                            *nspan,
                            pkg_map,
                            open_docs,
                            visited,
                            imported_stmts,
                            functions,
                            diags,
                        );
                    }
                }
                Stmt::Function {
                    name,
                    params,
                    span: fspan,
                    ..
                } => {
                    if let Some(ref tu) = target_uri {
                        functions.push(FunctionDef {
                            name: name.clone(),
                            uri: tu.clone(),
                            span: *fspan,
                            params: params.iter().map(|p| (p.name.clone(), p.span)).collect(),
                        });
                    }
                    imported_stmts.push(stmt);
                }
                _ => {}
            }
        }
    }

    target_uri
}

fn collect_top_level_vars(stmts: &[Stmt], total_lines: usize, out: &mut Vec<VarDef>) {
    for stmt in stmts {
        match stmt {
            Stmt::VarDecl {
                mutable,
                name,
                span,
                ..
            } => {
                out.push(VarDef {
                    name: name.clone(),
                    mutable: *mutable,
                    is_param: false,
                    ty: None,
                    span: *span,
                    scope_start_line: span.line,
                    scope_end_line: total_lines,
                });
            }
            Stmt::If {
                then_body,
                else_ifs,
                else_body,
                span,
                ..
            } => {
                let end = estimate_block_end(then_body, span.line, total_lines);
                collect_body_vars(then_body, span.line, end, out);
                for (_, b) in else_ifs {
                    let e2 = estimate_block_end(b, span.line, total_lines);
                    collect_body_vars(b, span.line, e2, out);
                }
                if let Some(eb) = else_body {
                    let e3 = estimate_block_end(eb, span.line, total_lines);
                    collect_body_vars(eb, span.line, e3, out);
                }
            }
            Stmt::While { body, span, .. } | Stmt::Repeat { body, span, .. } => {
                let end = estimate_block_end(body, span.line, total_lines);
                collect_body_vars(body, span.line, end, out);
            }
            Stmt::For {
                var_name,
                body,
                span,
                ..
            } => {
                let end = estimate_block_end(body, span.line, total_lines);
                out.push(VarDef {
                    name: var_name.clone(),
                    mutable: false,
                    is_param: false,
                    ty: None,
                    span: *span,
                    scope_start_line: span.line,
                    scope_end_line: end,
                });
                collect_body_vars(body, span.line, end, out);
            }
            _ => {}
        }
    }
}

fn collect_body_vars(stmts: &[Stmt], _start: usize, block_end: usize, out: &mut Vec<VarDef>) {
    for stmt in stmts {
        match stmt {
            Stmt::VarDecl {
                mutable,
                name,
                span,
                ..
            } => {
                out.push(VarDef {
                    name: name.clone(),
                    mutable: *mutable,
                    is_param: false,
                    ty: None,
                    span: *span,
                    scope_start_line: span.line,
                    scope_end_line: block_end,
                });
            }
            Stmt::For {
                var_name,
                body,
                span,
                ..
            } => {
                let inner_end = estimate_block_end(body, span.line, block_end);
                out.push(VarDef {
                    name: var_name.clone(),
                    mutable: false,
                    is_param: false,
                    ty: None,
                    span: *span,
                    scope_start_line: span.line,
                    scope_end_line: inner_end,
                });
                collect_body_vars(body, span.line, inner_end, out);
            }
            Stmt::If {
                then_body,
                else_ifs,
                else_body,
                span,
                ..
            } => {
                let inner_end = estimate_block_end(then_body, span.line, block_end);
                collect_body_vars(then_body, span.line, inner_end, out);
                for (_, b) in else_ifs {
                    collect_body_vars(b, span.line, block_end, out);
                }
                if let Some(eb) = else_body {
                    collect_body_vars(eb, span.line, block_end, out);
                }
            }
            Stmt::While { body, span, .. } | Stmt::Repeat { body, span, .. } => {
                let inner_end = estimate_block_end(body, span.line, block_end);
                collect_body_vars(body, span.line, inner_end, out);
            }
            _ => {}
        }
    }
}

fn estimate_block_end(body: &[Stmt], fallback_start: usize, max_line: usize) -> usize {
    let mut max_seen = fallback_start;
    for s in body {
        let l = match s {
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
            | Stmt::Import { span, .. } => span.line,
        };
        if l > max_seen {
            max_seen = l;
        }
    }
    (max_seen + 1).min(max_line)
}

fn extract_partial_symbols(
    uri: &Uri,
    text: &str,
) -> (
    Vec<FunctionDef>,
    Vec<VarDef>,
    Vec<ImportDef>,
    HashSet<String>,
) {
    let mut functions = Vec::new();
    let mut vars = Vec::new();
    let mut imports = Vec::new();
    let mut std_imports = HashSet::new();
    let total_lines = text.split('\n').count().max(1);

    if let Ok(tokens) = tokenize(uri.as_str(), text) {
        let mut i = 0;
        while i < tokens.len() {
            match &tokens[i].kind {
                TokenKind::Function => {
                    if let Some(tok_name) = tokens.get(i + 1) {
                        if let TokenKind::Ident(name) = &tok_name.kind {
                            functions.push(FunctionDef {
                                name: name.clone(),
                                uri: uri.clone(),
                                span: tok_name.span,
                                params: Vec::new(),
                            });
                        }
                    }
                }
                TokenKind::Use => {
                    if let Some(tok_next) = tokens.get(i + 1) {
                        match &tok_next.kind {
                            TokenKind::Ident(m) => {
                                std_imports.insert(m.clone());
                                imports.push(ImportDef {
                                    label: m.clone(),
                                    is_std: true,
                                    target_uri: None,
                                    span: tokens[i].span,
                                });
                            }
                            TokenKind::StringLit(p) => {
                                imports.push(ImportDef {
                                    label: p.clone(),
                                    is_std: false,
                                    target_uri: None,
                                    span: tokens[i].span,
                                });
                            }
                            _ => {}
                        }
                    }
                }
                TokenKind::Var => {
                    if let Some(tok_name) = tokens.get(i + 1) {
                        if let TokenKind::Ident(name) = &tok_name.kind {
                            vars.push(VarDef {
                                name: name.clone(),
                                mutable: true,
                                is_param: false,
                                ty: None,
                                span: tok_name.span,
                                scope_start_line: tok_name.span.line,
                                scope_end_line: total_lines,
                            });
                        }
                    }
                }
                TokenKind::Ident(name) => {
                    if matches!(
                        tokens.get(i + 1).map(|t| &t.kind),
                        Some(TokenKind::Eq | TokenKind::Colon)
                    ) {
                        let is_stmt_start = i == 0
                            || matches!(
                                tokens.get(i - 1).map(|t| &t.kind),
                                Some(TokenKind::Newline)
                            );
                        if is_stmt_start {
                            vars.push(VarDef {
                                name: name.clone(),
                                mutable: false,
                                is_param: false,
                                ty: None,
                                span: tokens[i].span,
                                scope_start_line: tokens[i].span.line,
                                scope_end_line: total_lines,
                            });
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    (functions, vars, imports, std_imports)
}
