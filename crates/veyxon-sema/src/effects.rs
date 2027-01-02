//! v1.4 auto labels (`needs`/`fails`) + declared-label verification.
//!
//! The compiler infers what each function touches (file / network / env)
//! and whether it can return an error, transitively through user calls.
//! Beginners write nothing; an optional comment label directly above a
//! function (`# needs: file, network`, `# needs: none`, `# fails`,
//! `# fails: no`) is checked against reality — a false label is an error.

use std::collections::{BTreeSet, HashMap};

use veyxon_diag::{Diagnostic, Span};
use veyxon_syntax::{Expr, ForTarget, Program, Stmt, StringPart};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionEffects {
    pub name: String,
    pub needs: BTreeSet<String>,
    pub fails: bool,
    pub span: Span,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeclaredLabel {
    pub needs: Option<BTreeSet<String>>,
    pub fails: Option<bool>,
}

fn std_need(callee: &str) -> Option<&'static str> {
    match callee.split_once('.')?.0 {
        "fs" => Some("file"),
        "net" | "http" | "web" | "ai" => Some("network"),
        "env" => Some("env"),
        _ => None,
    }
}

#[derive(Default)]
struct Direct {
    needs: BTreeSet<String>,
    callees: BTreeSet<String>,
    fails: bool,
}

fn walk_expr(e: &Expr, d: &mut Direct) {
    match e {
        Expr::Call { callee, args, .. } => {
            if callee == "__veyxon_error" {
                d.fails = true;
            } else if let Some(n) = std_need(callee) {
                d.needs.insert(n.to_string());
            } else if !callee.contains('.') {
                d.callees.insert(callee.clone());
            }
            args.iter().for_each(|a| walk_expr(a, d));
        }
        Expr::List { elements, .. } => elements.iter().for_each(|a| walk_expr(a, d)),
        Expr::Index { target, index, .. } => {
            walk_expr(target, d);
            walk_expr(index, d);
        }
        Expr::InterpolatedString { parts, .. } => {
            for p in parts {
                if let StringPart::Expr(e) = p {
                    walk_expr(e, d);
                }
            }
        }
        Expr::Unary { expr, .. } => walk_expr(expr, d),
        Expr::Binary { left, right, .. } => {
            walk_expr(left, d);
            walk_expr(right, d);
        }
        Expr::Field { target, .. } => walk_expr(target, d),
        Expr::ErrorValue { message, .. } => {
            d.fails = true;
            walk_expr(message, d);
        }
        Expr::IsError { expr, .. } => walk_expr(expr, d),
        _ => {}
    }
}

fn walk_stmts(stmts: &[Stmt], d: &mut Direct) {
    for s in stmts {
        match s {
            Stmt::VarDecl { value, .. } => walk_expr(value, d),
            Stmt::IndexAssign { index, value, .. } => {
                walk_expr(index, d);
                walk_expr(value, d);
            }
            Stmt::Show { value, .. } => walk_expr(value, d),
            Stmt::If {
                condition,
                then_body,
                else_ifs,
                else_body,
                ..
            } => {
                walk_expr(condition, d);
                walk_stmts(then_body, d);
                for (c, b) in else_ifs {
                    walk_expr(c, d);
                    walk_stmts(b, d);
                }
                if let Some(b) = else_body {
                    walk_stmts(b, d);
                }
            }
            Stmt::Repeat { count, body, .. } => {
                walk_expr(count, d);
                walk_stmts(body, d);
            }
            Stmt::While {
                condition, body, ..
            } => {
                walk_expr(condition, d);
                walk_stmts(body, d);
            }
            Stmt::For { iter, body, .. } => {
                match iter {
                    ForTarget::Expr(e) => walk_expr(e, d),
                    ForTarget::Range { start, end, .. } => {
                        walk_expr(start, d);
                        walk_expr(end, d);
                    }
                }
                walk_stmts(body, d);
            }
            Stmt::Return { value, .. } => {
                if let Some(v) = value {
                    walk_expr(v, d);
                }
            }
            Stmt::Expr { expr, .. } => walk_expr(expr, d),
            Stmt::FieldAssign { value, .. } => walk_expr(value, d),
            // Nested function bodies are analyzed as their own entry.
            _ => {}
        }
    }
}

fn collect_functions<'a>(stmts: &'a [Stmt], out: &mut Vec<(&'a str, &'a [Stmt], Span)>) {
    for s in stmts {
        if let Stmt::Function {
            name, body, span, ..
        } = s
        {
            if !name.starts_with("__veyxon_") {
                out.push((name, body, *span));
            }
            collect_functions(body, out);
        }
    }
}

/// Infer `needs`/`fails` for every function plus `<main>` (top level),
/// transitively through user function calls.
pub fn analyze_effects(program: &Program) -> Vec<FunctionEffects> {
    let mut funcs = Vec::new();
    collect_functions(&program.statements, &mut funcs);
    let top: Vec<Stmt> = program
        .statements
        .iter()
        .filter(|s| !matches!(s, Stmt::Function { .. }))
        .cloned()
        .collect();
    let mut owned: Vec<(String, Vec<Stmt>, Span)> = funcs
        .iter()
        .map(|(n, b, s)| (n.to_string(), b.to_vec(), *s))
        .collect();
    owned.push(("<main>".to_string(), top, Span::new(1, 1, 1)));
    let funcs = &owned;

    let mut direct: HashMap<String, Direct> = HashMap::new();
    let mut order: Vec<(String, Span)> = Vec::new();
    for (name, body, span) in funcs {
        let mut d = Direct::default();
        walk_stmts(body, &mut d);
        direct.insert(name.clone(), d);
        order.push((name.clone(), *span));
    }
    // Fixpoint: propagate needs/fails through callees.
    let mut needs: HashMap<String, BTreeSet<String>> = direct
        .iter()
        .map(|(k, d)| (k.clone(), d.needs.clone()))
        .collect();
    let mut fails: HashMap<String, bool> =
        direct.iter().map(|(k, d)| (k.clone(), d.fails)).collect();
    loop {
        let mut changed = false;
        for (name, d) in &direct {
            for callee in &d.callees {
                if let Some(cn) = needs.get(callee).cloned() {
                    let entry = needs.get_mut(name).unwrap();
                    let before = entry.len();
                    entry.extend(cn);
                    changed |= entry.len() != before;
                }
                if fails.get(callee) == Some(&true) && fails[name] == false {
                    fails.insert(name.clone(), true);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    order
        .into_iter()
        .map(|(name, span)| FunctionEffects {
            needs: needs.remove(&name).unwrap_or_default(),
            fails: fails.remove(&name).unwrap_or(false),
            name,
            span,
        })
        .collect()
}

/// Parse optional `# needs: ...` / `# fails[: no]` labels directly above
/// `function <name>` lines in one source file.
pub fn parse_declared_labels(source: &str) -> HashMap<String, DeclaredLabel> {
    let mut out: HashMap<String, DeclaredLabel> = HashMap::new();
    let mut pending = DeclaredLabel::default();
    let mut has_pending = false;
    for line in source.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix('#') {
            let rest = rest.trim();
            if let Some(v) = rest.strip_prefix("needs:") {
                let v = v.trim();
                pending.needs = Some(if v == "none" || v.is_empty() {
                    BTreeSet::new()
                } else {
                    v.split(',').map(|s| s.trim().to_string()).collect()
                });
                has_pending = true;
                continue;
            }
            if rest == "fails" || rest == "fails: yes" {
                pending.fails = Some(true);
                has_pending = true;
                continue;
            }
            if rest == "fails: no" {
                pending.fails = Some(false);
                has_pending = true;
                continue;
            }
        }
        if let Some(rest) = t.strip_prefix("function ") {
            if has_pending {
                let name = rest
                    .split(|c: char| c == '(' || c.is_whitespace())
                    .next()
                    .unwrap_or("")
                    .to_string();
                if !name.is_empty() {
                    out.insert(name, std::mem::take(&mut pending));
                }
                has_pending = false;
            }
            continue;
        }
        if !t.is_empty() {
            pending = DeclaredLabel::default();
            has_pending = false;
        }
    }
    out
}

/// A declared label that hides a real effect is an error (SEC001/SEC002).
pub fn verify_labels(
    effects: &[FunctionEffects],
    declared: &HashMap<String, DeclaredLabel>,
    file: &str,
) -> Vec<Diagnostic> {
    let mut diags = Vec::new();
    for fx in effects {
        let Some(label) = declared.get(&fx.name) else {
            continue;
        };
        if let Some(declared_needs) = &label.needs {
            let missing: Vec<&String> = fx.needs.difference(declared_needs).collect();
            if !missing.is_empty() {
                diags.push(Diagnostic::error(
                    "SEC001",
                    file,
                    fx.span,
                    format!(
                        "Label of '{}' hides real effect(s): {}",
                        fx.name,
                        missing
                            .iter()
                            .map(|s| s.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    "Fix the '# needs:' label above the function to list every effect, or remove the label.",
                ));
            }
        }
        if label.fails == Some(false) && fx.fails {
            diags.push(Diagnostic::error(
                "SEC002",
                file,
                fx.span,
                format!(
                    "Label of '{}' says it cannot fail, but it can return an error",
                    fx.name
                ),
                "Change '# fails: no' to '# fails', or remove the label.",
            ));
        }
    }
    diags
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx(src: &str) -> Vec<FunctionEffects> {
        let program = veyxon_syntax::parse("t.ve", src).unwrap();
        // Mirror the real pipeline: desugar before analysis.
        let program = veyxon_syntax::desugar::desugar("t.ve", program)
            .unwrap_or_else(|_| veyxon_syntax::parse("t.ve", src).unwrap());
        analyze_effects(&program)
    }

    #[test]
    fn infers_file_network_env_and_transitive() {
        let e = fx("use fs\nuse http\nfunction load()\n return fs.read_text(\"a.txt\")\nend\nfunction main2()\n return load()\nend\nshow http.get(\"https://x\")\n");
        let load = e.iter().find(|f| f.name == "load").unwrap();
        assert!(load.needs.contains("file"));
        let m = e.iter().find(|f| f.name == "main2").unwrap();
        assert!(m.needs.contains("file"), "transitive: {:?}", m.needs);
        let main = e.iter().find(|f| f.name == "<main>").unwrap();
        assert!(main.needs.contains("network"));
    }

    #[test]
    fn infers_fails_from_error_return() {
        let e = fx(
            "function div(a, b)\n if b == 0\n  return error \"zero\"\n end\n return a / b\nend\n",
        );
        assert!(e.iter().find(|f| f.name == "div").unwrap().fails);
    }

    #[test]
    fn false_label_is_error_true_label_ok() {
        let src = "# needs: none\n# fails: no\nfunction load()\n return fs.read_text(\"a\")\nend\n";
        let labels = parse_declared_labels(src);
        let diags = verify_labels(&fx(src), &labels, "t.ve");
        assert!(diags.iter().any(|d| d.code == "SEC001"), "{diags:?}");

        let src2 = "# needs: file\nfunction load()\n return fs.read_text(\"a\")\nend\n";
        let diags2 = verify_labels(&fx(src2), &parse_declared_labels(src2), "t.ve");
        assert!(diags2.is_empty(), "{diags2:?}");
    }
}
