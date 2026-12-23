use std::collections::HashSet;

use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionResponse, Diagnostic as LspDiagnostic,
    DiagnosticSeverity, DocumentSymbol, DocumentSymbolResponse, GotoDefinitionResponse, Hover,
    HoverContents, Location, MarkupContent, MarkupKind, NumberOrString, Position, SymbolKind, Uri,
};
use veyxon_std::{is_std_module, lookup_signature, STD_MODULES};

use crate::analysis::DocumentAnalysis;
use crate::position::{lsp_position_to_line_char, span_to_lsp_range, word_at_position};

const KEYWORDS: &[&str] = &[
    "function", "return", "if", "else", "end", "while", "for", "repeat", "times", "break",
    "continue", "show", "use", "var", "and", "or", "not", "true", "false", "in",
];

const TYPES: &[(&str, &str)] = &[
    ("i32", "Signed 32-bit integer"),
    ("f64", "64-bit floating-point number"),
    ("Bool", "Boolean value (true / false)"),
    ("String", "UTF-8 string"),
    ("Unit", "No-value / unit type"),
    ("List", "Homogeneous dynamic list: List<T>"),
    ("Map", "Typed key-value map: Map<K, V>"),
    (
        "Tensor",
        "CPU tensor foundation: Tensor<i32>, Tensor<f32>, or Tensor<f64>",
    ),
];

const STD_FUNCTIONS: &[(&str, &str, &str)] = &[
    ("math", "abs", "math.abs(x: Number) -> Number"),
    ("math", "min", "math.min(a: Number, b: Number) -> Number"),
    ("math", "max", "math.max(a: Number, b: Number) -> Number"),
    ("math", "sqrt", "math.sqrt(x: Number) -> f64"),
    ("math", "pow", "math.pow(base: Number, exp: Number) -> f64"),
    ("string", "length", "string.length(s: String) -> i32"),
    ("string", "upper", "string.upper(s: String) -> String"),
    ("string", "lower", "string.lower(s: String) -> String"),
    (
        "string",
        "contains",
        "string.contains(s: String, sub: String) -> Bool",
    ),
    ("time", "now", "time.now() -> f64"),
    ("list", "length", "list.length(xs: List<T>) -> i32"),
    ("list", "push", "list.push(xs: List<T>, value: T) -> Unit"),
    ("list", "pop", "list.pop(xs: List<T>) -> T"),
    (
        "list",
        "remove",
        "list.remove(xs: List<T>, index: i32) -> T",
    ),
    ("map", "new", "map.new() -> Map<K, V>"),
    (
        "map",
        "set",
        "map.set(m: Map<K, V>, key: K, value: V) -> Unit",
    ),
    ("map", "get", "map.get(m: Map<K, V>, key: K) -> V"),
    (
        "map",
        "contains",
        "map.contains(m: Map<K, V>, key: K) -> Bool",
    ),
    ("map", "remove", "map.remove(m: Map<K, V>, key: K) -> Bool"),
    ("map", "length", "map.length(m: Map<K, V>) -> i32"),
    ("map", "keys", "map.keys(m: Map<K, V>) -> List<K>"),
    ("map", "values", "map.values(m: Map<K, V>) -> List<V>"),
    ("io", "input", "io.input(prompt: String) -> String"),
    (
        "convert",
        "to_number",
        "convert.to_number(s: String) -> f64",
    ),
    ("convert", "to_int", "convert.to_int(s: String) -> i32"),
    (
        "convert",
        "to_string",
        "convert.to_string(n: Number) -> String",
    ),
    (
        "json",
        "parse",
        "json.parse(s: String) -> Map<String, String>",
    ),
    (
        "json",
        "stringify",
        "json.stringify(m: Map<String, String>) -> String",
    ),
    ("json", "is_valid", "json.is_valid(s: String) -> Bool"),
    ("fs", "read_text", "fs.read_text(path: String) -> String"),
    (
        "fs",
        "write_text",
        "fs.write_text(path: String, content: String) -> Unit",
    ),
    ("fs", "exists", "fs.exists(path: String) -> Bool"),
    (
        "fs",
        "list_dir",
        "fs.list_dir(path: String) -> List<String>",
    ),
    ("fs", "size", "fs.size(path: String) -> i32"),
    ("env", "exists", "env.exists(name: String) -> Bool"),
    ("env", "get", "env.get(name: String) -> String"),
    (
        "tensor",
        "zeros",
        "tensor.zeros(shape: List<i32>) -> Tensor<T>",
    ),
    (
        "tensor",
        "ones",
        "tensor.ones(shape: List<i32>) -> Tensor<T>",
    ),
    (
        "tensor",
        "full",
        "tensor.full(shape: List<i32>, value: Number) -> Tensor<T>",
    ),
    (
        "tensor",
        "from_list",
        "tensor.from_list(data: List<i32|f64>, shape: List<i32>) -> Tensor<T>",
    ),
    (
        "tensor",
        "to_f32",
        "tensor.to_f32(t: Tensor<f64>) -> Tensor<f32>",
    ),
    (
        "tensor",
        "to_f64",
        "tensor.to_f64(t: Tensor<f32>) -> Tensor<f64>",
    ),
    (
        "tensor",
        "add",
        "tensor.add(a: Tensor<T>, b: Tensor<T>) -> Tensor<T>",
    ),
    (
        "tensor",
        "sub",
        "tensor.sub(a: Tensor<T>, b: Tensor<T>) -> Tensor<T>",
    ),
    (
        "tensor",
        "mul",
        "tensor.mul(a: Tensor<T>, b: Tensor<T>) -> Tensor<T>",
    ),
    (
        "tensor",
        "div",
        "tensor.div(a: Tensor<T>, b: Tensor<T>) -> Tensor<T>",
    ),
    (
        "tensor",
        "matmul",
        "tensor.matmul(a: Tensor<T>, b: Tensor<T>) -> Tensor<T>",
    ),
    (
        "tensor",
        "reshape",
        "tensor.reshape(t: Tensor<T>, shape: List<i32>) -> Tensor<T>",
    ),
    ("tensor", "sum", "tensor.sum(t: Tensor<T>) -> i32|f64"),
    ("tensor", "shape", "tensor.shape(t: Tensor<T>) -> List<i32>"),
    ("tensor", "rank", "tensor.rank(t: Tensor<T>) -> i32"),
    ("tensor", "numel", "tensor.numel(t: Tensor<T>) -> i32"),
    ("tensor", "dtype", "tensor.dtype(t: Tensor<T>) -> String"),
    (
        "tensor",
        "at",
        "tensor.at(t: Tensor<T>, indices: List<i32>) -> i32|f64",
    ),
];

pub fn to_lsp_diagnostics(source: &str, diags: &[veyxon_diag::Diagnostic]) -> Vec<LspDiagnostic> {
    diags
        .iter()
        .map(|d| {
            let range = span_to_lsp_range(source, d.span);
            let severity = match d.severity {
                veyxon_diag::Severity::Error => DiagnosticSeverity::ERROR,
                veyxon_diag::Severity::Warning => DiagnosticSeverity::WARNING,
            };
            let msg = if d.suggestion.is_empty() {
                d.message.clone()
            } else {
                format!("{}\nhelp: {}", d.message, d.suggestion)
            };
            LspDiagnostic {
                range,
                severity: Some(severity),
                code: Some(NumberOrString::String(d.code.to_string())),
                source: Some("veyxon".to_string()),
                message: msg,
                ..Default::default()
            }
        })
        .collect()
}

pub fn handle_completion(
    source: &str,
    pos: Position,
    analysis: &DocumentAnalysis,
) -> CompletionResponse {
    let (_, qualifier) = word_at_position(source, pos);
    let mut items = Vec::new();
    let mut seen = HashSet::new();

    if let Some(mod_name) = qualifier {
        if is_std_module(&mod_name) {
            for &(m, func, sig) in STD_FUNCTIONS {
                if m == mod_name && seen.insert(func.to_string()) {
                    items.push(CompletionItem {
                        label: func.to_string(),
                        kind: Some(CompletionItemKind::FUNCTION),
                        detail: Some(sig.to_string()),
                        ..Default::default()
                    });
                }
            }
        }
        return CompletionResponse::Array(items);
    }

    let (cursor_line, _) = lsp_position_to_line_char(source, pos);

    // Local & top-level variables visible at cursor
    for v in &analysis.vars {
        if v.scope_start_line <= cursor_line
            && cursor_line <= v.scope_end_line
            && seen.insert(v.name.clone())
        {
            let ty_str =
                v.ty.as_ref()
                    .map(|t| t.to_string())
                    .unwrap_or_else(|| "<unknown>".to_string());
            let prefix = if v.is_param {
                "param"
            } else if v.mutable {
                "var"
            } else {
                "val"
            };
            items.push(CompletionItem {
                label: v.name.clone(),
                kind: Some(CompletionItemKind::VARIABLE),
                detail: Some(format!("({}) {}: {}", prefix, v.name, ty_str)),
                ..Default::default()
            });
        }
    }

    // Functions in current file and imported modules
    for f in &analysis.functions {
        if seen.insert(f.name.clone()) {
            let detail = format_function_sig(&f.name, &f.params, analysis);
            items.push(CompletionItem {
                label: f.name.clone(),
                kind: Some(CompletionItemKind::FUNCTION),
                detail: Some(detail),
                ..Default::default()
            });
        }
    }

    // Standard library modules
    for &m in STD_MODULES {
        if seen.insert(m.to_string()) {
            let imported = analysis.std_imports.contains(m);
            items.push(CompletionItem {
                label: m.to_string(),
                kind: Some(CompletionItemKind::MODULE),
                detail: Some(if imported {
                    format!("std module '{}' (imported)", m)
                } else {
                    format!("std module '{}' (add 'use {}')", m, m)
                }),
                ..Default::default()
            });
        }
    }

    // Types
    for &(ty_name, desc) in TYPES {
        if seen.insert(ty_name.to_string()) {
            items.push(CompletionItem {
                label: ty_name.to_string(),
                kind: Some(CompletionItemKind::TYPE_PARAMETER),
                detail: Some(desc.to_string()),
                ..Default::default()
            });
        }
    }

    // Language keywords
    for &kw in KEYWORDS {
        if seen.insert(kw.to_string()) {
            items.push(CompletionItem {
                label: kw.to_string(),
                kind: Some(CompletionItemKind::KEYWORD),
                detail: Some("VEYXON keyword".to_string()),
                ..Default::default()
            });
        }
    }

    CompletionResponse::Array(items)
}

pub fn handle_hover(source: &str, pos: Position, analysis: &DocumentAnalysis) -> Option<Hover> {
    let (ident, qualifier) = word_at_position(source, pos);
    if ident.is_empty() {
        return None;
    }

    if let Some(mod_name) = qualifier {
        let qualified = format!("{}.{}", mod_name, ident);
        if lookup_signature(&qualified).is_some() {
            let sig = STD_FUNCTIONS
                .iter()
                .find(|&&(m, f, _)| m == mod_name && f == ident)
                .map(|&(_, _, s)| s)
                .unwrap_or(&qualified);
            let md = format!(
                "```vy\n{}\n```\nVEYXON standard library function `{}`.",
                sig, qualified
            );
            return Some(markdown_hover(md));
        }
        return None;
    }

    // User / imported function
    if let Some(f) = analysis.functions.iter().find(|f| f.name == ident) {
        let sig = format_function_sig(&f.name, &f.params, analysis);
        let md = format!("```vy\n{}\n```", sig);
        return Some(markdown_hover(md));
    }

    // Variable or parameter visible at cursor
    let (cursor_line, _) = lsp_position_to_line_char(source, pos);
    if let Some(v) = analysis
        .vars
        .iter()
        .rev()
        .find(|v| {
            v.name == ident && v.scope_start_line <= cursor_line && cursor_line <= v.scope_end_line
        })
        .or_else(|| analysis.vars.iter().find(|v| v.name == ident))
    {
        let ty_str =
            v.ty.as_ref()
                .map(|t| t.to_string())
                .unwrap_or_else(|| "<unknown>".to_string());
        let kw = if v.is_param {
            "parameter"
        } else if v.mutable {
            "var"
        } else {
            "immutable"
        };
        let md = format!("```vy\n({kw}) {}: {}\n```", v.name, ty_str);
        return Some(markdown_hover(md));
    }

    // Stdlib module name
    if is_std_module(&ident) {
        let fns: Vec<&str> = STD_FUNCTIONS
            .iter()
            .filter(|&&(m, _, _)| m == ident)
            .map(|&(_, f, _)| f)
            .collect();
        let md = format!(
            "```vy\nuse {}\n```\nVEYXON standard library module (`{}`).",
            ident,
            fns.join(", ")
        );
        return Some(markdown_hover(md));
    }

    None
}

pub fn handle_definition(
    uri: &Uri,
    source: &str,
    pos: Position,
    analysis: &DocumentAnalysis,
    open_docs: &std::collections::HashMap<Uri, crate::analysis::DocumentState>,
) -> Option<GotoDefinitionResponse> {
    let (ident, qualifier) = word_at_position(source, pos);
    if ident.is_empty() || qualifier.is_some() {
        return None;
    }

    let (cursor_line, _) = lsp_position_to_line_char(source, pos);

    // 1. Variable or parameter in scope
    if let Some(v) = analysis.vars.iter().rev().find(|v| {
        v.name == ident && v.scope_start_line <= cursor_line && cursor_line <= v.scope_end_line
    }) {
        let range = span_to_lsp_range(source, v.span);
        return Some(GotoDefinitionResponse::Scalar(Location::new(
            uri.clone(),
            range,
        )));
    }

    // 2. Function (current file or imported `.vy` module)
    if let Some(f) = analysis.functions.iter().find(|f| f.name == ident) {
        let target_src = if f.uri == *uri {
            source.to_string()
        } else if let Some(doc) = open_docs.get(&f.uri) {
            doc.text.clone()
        } else if let Some(path) = crate::position::uri_to_path_buf(&f.uri) {
            std::fs::read_to_string(path).unwrap_or_default()
        } else {
            String::new()
        };
        let range = span_to_lsp_range(&target_src, f.span);
        return Some(GotoDefinitionResponse::Scalar(Location::new(
            f.uri.clone(),
            range,
        )));
    }

    None
}

#[allow(deprecated)]
pub fn handle_document_symbol(
    uri: &Uri,
    source: &str,
    analysis: &DocumentAnalysis,
) -> DocumentSymbolResponse {
    let mut symbols = Vec::new();

    for imp in &analysis.imports {
        let range = span_to_lsp_range(source, imp.span);
        symbols.push(DocumentSymbol {
            name: imp.label.clone(),
            detail: Some(if imp.is_std {
                "std module".to_string()
            } else {
                "module import".to_string()
            }),
            kind: SymbolKind::MODULE,
            tags: None,
            deprecated: None,
            range,
            selection_range: range,
            children: None,
        });
    }

    for f in &analysis.functions {
        if f.uri != *uri {
            continue;
        }
        let range = span_to_lsp_range(source, f.span);
        let detail = Some(format_function_sig(&f.name, &f.params, analysis));
        symbols.push(DocumentSymbol {
            name: f.name.clone(),
            detail,
            kind: SymbolKind::FUNCTION,
            tags: None,
            deprecated: None,
            range,
            selection_range: range,
            children: None,
        });
    }

    for v in &analysis.vars {
        if v.is_param {
            continue;
        }
        let range = span_to_lsp_range(source, v.span);
        let detail = v.ty.as_ref().map(|t| t.to_string());
        symbols.push(DocumentSymbol {
            name: v.name.clone(),
            detail,
            kind: SymbolKind::VARIABLE,
            tags: None,
            deprecated: None,
            range,
            selection_range: range,
            children: None,
        });
    }

    DocumentSymbolResponse::Nested(symbols)
}

fn format_function_sig(
    name: &str,
    params: &[(String, veyxon_diag::Span)],
    analysis: &DocumentAnalysis,
) -> String {
    if let Some(sig) = analysis.function_sigs.get(name) {
        let param_parts: Vec<String> = sig
            .param_names
            .iter()
            .zip(sig.param_types.iter())
            .map(|(pn, pt)| format!("{}: {}", pn, pt))
            .collect();
        format!(
            "function {}({}) -> {}",
            name,
            param_parts.join(", "),
            sig.return_type
        )
    } else {
        let names: Vec<&str> = params.iter().map(|(n, _)| n.as_str()).collect();
        format!("function {}({})", name, names.join(", "))
    }
}

fn markdown_hover(md: String) -> Hover {
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: md,
        }),
        range: None,
    }
}
