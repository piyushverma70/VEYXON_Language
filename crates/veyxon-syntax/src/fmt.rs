//! Source formatter for `.ve` files (v1.3).
//!
//! Parses with the existing lexer/parser, then pretty-prints the AST with
//! 4-space indentation. Comments (which the lexer drops) are recovered by a
//! lightweight source scan and re-emitted in line order before the statement
//! that follows them, so formatting never deletes a comment. Blank-line
//! separation between statements is preserved (collapsed to at most one).

use crate::ast::{BinOp, Expr, ForTarget, Param, Stmt, StringPart, TypeAnnotation, UnaryOp};
use veyxon_diag::Diagnostic;

pub fn format_source(file: &str, source: &str) -> Result<String, Vec<Diagnostic>> {
    format_mode(file, source, false)
}

/// Compact canonical form (v1.4): same AST, no indentation, no blank
/// lines, minimal operator spacing — fewer tokens for AI readers/writers.
/// Comments are kept. `format_source(compact(x))` restores readable form.
pub fn format_source_compact(file: &str, source: &str) -> Result<String, Vec<Diagnostic>> {
    format_mode(file, source, true)
}

fn format_mode(file: &str, source: &str, compact: bool) -> Result<String, Vec<Diagnostic>> {
    let tokens = crate::tokenize(file, source)?;
    let program = crate::Parser::new(file, tokens).parse_raw()?;
    let mut comments = extract_comments(source);
    let mut out = String::new();
    print_block(
        &program.statements,
        0,
        usize::MAX,
        &mut comments,
        &mut out,
        compact,
    );
    // Trailing comments after the last statement.
    for c in comments.drain(..) {
        push_comment(&mut out, 0, &c.text, compact);
    }
    if out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

struct Comment {
    line: usize,
    text: String,
}

/// Recover `#` line comments and `#= ... =#` block comments, skipping
/// string literals (including interpolation) so `#` inside a string is
/// not mistaken for a comment.
fn extract_comments(source: &str) -> Vec<Comment> {
    let chars: Vec<char> = source.chars().collect();
    let mut comments = Vec::new();
    let mut i = 0;
    let mut line = 1usize;
    while i < chars.len() {
        match chars[i] {
            '\n' => {
                line += 1;
                i += 1;
            }
            '"' => {
                i += 1;
                let mut depth = 0usize;
                while i < chars.len() {
                    match chars[i] {
                        '\\' => i += 2,
                        '\n' => {
                            line += 1;
                            i += 1;
                        }
                        '{' if depth == 0 => {
                            depth = 1;
                            i += 1;
                        }
                        '}' if depth > 0 => {
                            depth = 0;
                            i += 1;
                        }
                        '"' if depth == 0 => {
                            i += 1;
                            break;
                        }
                        _ => i += 1,
                    }
                }
            }
            '#' if chars.get(i + 1) == Some(&'=') => {
                let start_line = line;
                let mut text = String::from("#=");
                i += 2;
                let mut nest = 1usize;
                while i < chars.len() && nest > 0 {
                    if chars[i] == '#' && chars.get(i + 1) == Some(&'=') {
                        nest += 1;
                        text.push_str("#=");
                        i += 2;
                    } else if chars[i] == '=' && chars.get(i + 1) == Some(&'#') {
                        nest -= 1;
                        text.push_str("=#");
                        i += 2;
                    } else {
                        if chars[i] == '\n' {
                            line += 1;
                        }
                        text.push(chars[i]);
                        i += 1;
                    }
                }
                comments.push(Comment {
                    line: start_line,
                    text,
                });
            }
            '#' => {
                let start_line = line;
                let mut text = String::new();
                while i < chars.len() && chars[i] != '\n' {
                    text.push(chars[i]);
                    i += 1;
                }
                comments.push(Comment {
                    line: start_line,
                    text: text.trim_end().to_string(),
                });
            }
            _ => i += 1,
        }
    }
    comments
}

fn push_comment(out: &mut String, indent: usize, text: &str, compact: bool) {
    let indent = if compact { 0 } else { indent };
    for (n, l) in text.lines().enumerate() {
        if n == 0 {
            out.push_str(&"    ".repeat(indent));
            out.push_str(l.trim_end());
        } else {
            out.push_str(l.trim_end());
        }
        out.push('\n');
    }
}

fn stmt_line(stmt: &Stmt) -> usize {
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
        | Stmt::Import { span, .. }
        | Stmt::FieldAssign { span, .. } => span.line,
    }
}

fn stmt_end_line(stmt: &Stmt) -> usize {
    let bodies: Vec<&Vec<Stmt>> = match stmt {
        Stmt::If {
            then_body,
            else_ifs,
            else_body,
            ..
        } => {
            let mut v = vec![then_body];
            v.extend(else_ifs.iter().map(|(_, b)| b));
            if let Some(b) = else_body {
                v.push(b);
            }
            v
        }
        Stmt::Repeat { body, .. }
        | Stmt::While { body, .. }
        | Stmt::For { body, .. }
        | Stmt::Function { body, .. } => vec![body],
        Stmt::StructDecl { methods, .. } => vec![methods],
        _ => return stmt_line(stmt),
    };
    bodies
        .iter()
        .flat_map(|b| b.iter())
        .map(stmt_end_line)
        .max()
        .map(|l| l + 1)
        .unwrap_or_else(|| stmt_line(stmt) + 1)
}

fn print_block(
    stmts: &[Stmt],
    indent: usize,
    limit_line: usize,
    comments: &mut Vec<Comment>,
    out: &mut String,
    compact: bool,
) {
    let mut prev_end_line: Option<usize> = None;
    for stmt in stmts {
        let line = stmt_line(stmt);
        // Emit comments that appear before this statement.
        while comments.first().is_some_and(|c| c.line < line) {
            let c = comments.remove(0);
            if let Some(prev) = prev_end_line {
                if !compact && c.line > prev + 1 && !out.ends_with("\n\n") {
                    out.push('\n');
                }
            }
            push_comment(out, indent, &c.text, compact);
            prev_end_line = Some(c.line);
        }
        if let Some(prev) = prev_end_line {
            if !compact && line > prev + 1 && !out.ends_with("\n\n") && !out.is_empty() {
                out.push('\n');
            }
        }
        print_stmt(stmt, indent, comments, out, compact);
        prev_end_line = Some(stmt_end_line(stmt));
    }
    while comments.first().is_some_and(|c| c.line < limit_line) {
        let c = comments.remove(0);
        push_comment(out, indent, &c.text, compact);
    }
}

fn line(out: &mut String, indent: usize, text: &str) {
    out.push_str(&"    ".repeat(indent));
    out.push_str(text);
    out.push('\n');
}

fn print_stmt(
    stmt: &Stmt,
    indent: usize,
    comments: &mut Vec<Comment>,
    out: &mut String,
    compact: bool,
) {
    let indent = if compact { 0 } else { indent };
    let eq = if compact { "=" } else { " = " };
    let colon = if compact { ":" } else { ": " };
    match stmt {
        Stmt::VarDecl {
            mutable,
            name,
            ty,
            value,
            ..
        } => {
            let var = if *mutable { "var " } else { "" };
            let ty = ty
                .as_ref()
                .map(|t| format!("{colon}{}", fmt_type(t)))
                .unwrap_or_default();
            line(
                out,
                indent,
                &format!("{var}{name}{ty}{eq}{}", fmt_expr(value, 0, compact)),
            );
        }
        Stmt::IndexAssign {
            target,
            index,
            value,
            ..
        } => line(
            out,
            indent,
            &format!(
                "{target}[{}]{eq}{}",
                fmt_expr(index, 0, compact),
                fmt_expr(value, 0, compact)
            ),
        ),
        Stmt::FieldAssign {
            target,
            field,
            value,
            ..
        } => line(
            out,
            indent,
            &format!("{target}.{field}{eq}{}", fmt_expr(value, 0, compact)),
        ),
        Stmt::Show { value, .. } => line(
            out,
            indent,
            &format!("show {}", fmt_expr(value, 0, compact)),
        ),
        Stmt::If {
            condition,
            then_body,
            else_ifs,
            else_body,
            ..
        } => {
            line(
                out,
                indent,
                &format!("if {}", fmt_expr(condition, 0, compact)),
            );
            print_block(
                then_body,
                indent + 1,
                stmt_end_line(stmt),
                comments,
                out,
                compact,
            );
            for (cond, body) in else_ifs {
                line(
                    out,
                    indent,
                    &format!("else if {}", fmt_expr(cond, 0, compact)),
                );
                print_block(
                    body,
                    indent + 1,
                    stmt_end_line(stmt),
                    comments,
                    out,
                    compact,
                );
            }
            if let Some(body) = else_body {
                line(out, indent, "else");
                print_block(
                    body,
                    indent + 1,
                    stmt_end_line(stmt),
                    comments,
                    out,
                    compact,
                );
            }
            line(out, indent, "end");
        }
        Stmt::Repeat { count, body, .. } => {
            line(
                out,
                indent,
                &format!("repeat {} times", fmt_expr(count, 0, compact)),
            );
            print_block(
                body,
                indent + 1,
                stmt_end_line(stmt),
                comments,
                out,
                compact,
            );
            line(out, indent, "end");
        }
        Stmt::While {
            condition, body, ..
        } => {
            line(
                out,
                indent,
                &format!("while {}", fmt_expr(condition, 0, compact)),
            );
            print_block(
                body,
                indent + 1,
                stmt_end_line(stmt),
                comments,
                out,
                compact,
            );
            line(out, indent, "end");
        }
        Stmt::For {
            var_name,
            iter,
            body,
            ..
        } => {
            let iter = match iter {
                ForTarget::Expr(e) => fmt_expr(e, 0, compact),
                ForTarget::Range {
                    start,
                    end,
                    inclusive,
                } => format!(
                    "{}..{}{}",
                    fmt_expr(start, 0, compact),
                    if *inclusive { "=" } else { "" },
                    fmt_expr(end, 0, compact)
                ),
            };
            line(out, indent, &format!("for {var_name} in {iter}"));
            print_block(
                body,
                indent + 1,
                stmt_end_line(stmt),
                comments,
                out,
                compact,
            );
            line(out, indent, "end");
        }
        Stmt::Break { .. } => line(out, indent, "break"),
        Stmt::Continue { .. } => line(out, indent, "continue"),
        Stmt::Function {
            name,
            params,
            return_ty,
            body,
            ..
        } => {
            let params: Vec<String> = params.iter().map(|p| fmt_param(p, compact)).collect();
            let ret = return_ty
                .as_ref()
                .map(|t| format!("{}{}", if compact { "->" } else { " -> " }, fmt_type(t)))
                .unwrap_or_default();
            line(
                out,
                indent,
                &format!(
                    "function {name}({}){ret}",
                    params.join(if compact { "," } else { ", " })
                ),
            );
            print_block(
                body,
                indent + 1,
                stmt_end_line(stmt),
                comments,
                out,
                compact,
            );
            line(out, indent, "end");
        }
        Stmt::StructDecl {
            name,
            fields,
            methods,
            ..
        } => {
            line(out, indent, &format!("struct {name}"));
            for f in fields {
                line(out, indent + 1, &fmt_param(f, compact));
            }
            print_block(
                methods,
                indent + 1,
                stmt_end_line(stmt),
                comments,
                out,
                compact,
            );
            line(out, indent, "end");
        }
        Stmt::Use { path, .. } => line(out, indent, &format!("use {}", fmt_string(path))),
        Stmt::UseStd { module, .. } => line(out, indent, &format!("use {module}")),
        Stmt::Import { module, .. } => line(out, indent, &format!("import {module}")),
        Stmt::Return { value, .. } => match value {
            Some(v) => line(out, indent, &format!("return {}", fmt_expr(v, 0, compact))),
            None => line(out, indent, "return"),
        },
        Stmt::Expr { expr, .. } => line(out, indent, &fmt_expr(expr, 0, compact)),
    }
}

fn fmt_param(p: &Param, compact: bool) -> String {
    match &p.ty {
        Some(t) => format!(
            "{}{}{}",
            p.name,
            if compact { ":" } else { ": " },
            fmt_type(t)
        ),
        None => p.name.clone(),
    }
}

fn fmt_type(t: &TypeAnnotation) -> String {
    t.display_name()
}

fn escape(s: &str, braces: bool) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '{' if braces => out.push_str("\\{"),
            '}' if braces => out.push_str("\\}"),
            _ => out.push(c),
        }
    }
    out
}

fn fmt_string(s: &str) -> String {
    format!("\"{}\"", escape(s, true))
}

fn binop(op: BinOp) -> (&'static str, u8) {
    match op {
        BinOp::Or => ("or", 1),
        BinOp::And => ("and", 2),
        BinOp::Eq => ("==", 3),
        BinOp::NotEq => ("!=", 3),
        BinOp::Lt => ("<", 3),
        BinOp::LtEq => ("<=", 3),
        BinOp::Gt => (">", 3),
        BinOp::GtEq => (">=", 3),
        BinOp::Add => ("+", 4),
        BinOp::Sub => ("-", 4),
        BinOp::Mul => ("*", 5),
        BinOp::Div => ("/", 5),
        BinOp::Mod => ("%", 5),
    }
}

fn fmt_expr(expr: &Expr, parent_prec: u8, compact: bool) -> String {
    match expr {
        Expr::Int { value, .. } | Expr::Float { value, .. } => value.clone(),
        Expr::Bool { value, .. } => value.to_string(),
        Expr::String { value, .. } => fmt_string(value),
        Expr::InterpolatedString { parts, .. } => {
            let mut s = String::from("\"");
            for part in parts {
                match part {
                    StringPart::Text(t) => s.push_str(&escape(t, true)),
                    StringPart::Expr(e) => {
                        s.push('{');
                        s.push_str(&fmt_expr(e, 0, compact));
                        s.push('}');
                    }
                }
            }
            s.push('"');
            s
        }
        Expr::Ident { name, .. } => name.clone(),
        Expr::List { elements, .. } => {
            let items: Vec<String> = elements.iter().map(|e| fmt_expr(e, 0, compact)).collect();
            format!("[{}]", items.join(if compact { "," } else { ", " }))
        }
        Expr::Index { target, index, .. } => {
            format!(
                "{}[{}]",
                fmt_expr(target, 7, compact),
                fmt_expr(index, 0, compact)
            )
        }
        Expr::Field { target, field, .. } => format!("{}.{}", fmt_expr(target, 7, compact), field),
        Expr::Call { callee, args, .. } => {
            let args: Vec<String> = args.iter().map(|a| fmt_expr(a, 0, compact)).collect();
            format!("{callee}({})", args.join(if compact { "," } else { ", " }))
        }
        Expr::Unary { op, expr, .. } => {
            let inner = fmt_expr(expr, 6, compact);
            let s = match op {
                UnaryOp::Neg => format!("-{inner}"),
                UnaryOp::Not => format!("not {inner}"),
            };
            if parent_prec > 6 {
                format!("({s})")
            } else {
                s
            }
        }
        Expr::Binary {
            left, op, right, ..
        } => {
            let (sym, prec) = binop(*op);
            let word = matches!(op, BinOp::And | BinOp::Or);
            let s = if compact && !word {
                format!(
                    "{}{sym}{}",
                    fmt_expr(left, prec, compact),
                    fmt_expr(right, prec + 1, compact)
                )
            } else {
                format!(
                    "{} {sym} {}",
                    fmt_expr(left, prec, compact),
                    fmt_expr(right, prec + 1, compact)
                )
            };
            if parent_prec > prec {
                format!("({s})")
            } else {
                s
            }
        }
        Expr::ErrorValue { message, .. } => format!("error {}", fmt_expr(message, 0, compact)),
        Expr::IsError { expr, negated, .. } => format!(
            "{} is {}error",
            fmt_expr(expr, 3, compact),
            if *negated { "not " } else { "" }
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{format_source, format_source_compact};

    fn fmt(src: &str) -> String {
        format_source("test.ve", src).expect("format should succeed")
    }

    #[test]
    fn indents_blocks_and_normalizes_spacing() {
        let src = "if true\nshow 1+2\nelse\nshow 3\nend\n";
        assert_eq!(fmt(src), "if true\n    show 1 + 2\nelse\n    show 3\nend\n");
    }

    #[test]
    fn preserves_comments_and_blank_lines() {
        let src = "# hello\n\nx=1 # trailing\n# bye\nshow x\n";
        let out = fmt(src);
        assert!(out.contains("# hello"), "{out}");
        assert!(out.contains("# trailing"), "{out}");
        assert!(out.contains("# bye"), "{out}");
        assert!(out.contains("x = 1"), "{out}");
    }

    #[test]
    fn hash_inside_string_is_not_a_comment() {
        let src = "show \"a # b\"\n";
        assert_eq!(fmt(src), "show \"a # b\"\n");
    }

    #[test]
    fn idempotent_on_examples_style() {
        let src = "# VEYXON test program\n\nname = \"Piyush\"\nage: i32 = 22\nvar score = 100\n\nshow \"Hello, {name}\"\n\nif age >= 18\n    show \"Adult\"\nelse\n    show \"Minor\"\nend\n\nrepeat 5 times\n    show \"Hello\"\nend\n\nfunction add(a, b)\n    return a + b\nend\n\nshow add(10, 20)\n";
        assert_eq!(fmt(src), src);
        assert_eq!(fmt(&fmt(src)), fmt(src));
    }

    #[test]
    fn struct_and_error_and_range() {
        let src = "struct Point\nx: i32\nfunction sum(self)\nreturn self.x\nend\nend\nfor i in 1..=3\nshow i\nend\n";
        let out = fmt(src);
        assert!(out.contains("    x: i32"), "{out}");
        assert!(out.contains("        return self.x"), "{out}");
        assert!(out.contains("for i in 1..=3"), "{out}");
        assert_eq!(fmt(&out), out);
    }

    #[test]
    fn precedence_parentheses_kept() {
        assert_eq!(fmt("show (1 + 2) * 3\n"), "show (1 + 2) * 3\n");
        assert_eq!(fmt("show 1 + 2 * 3\n"), "show 1 + 2 * 3\n");
    }

    #[test]
    fn compact_is_smaller_idempotent_and_roundtrips() {
        let src = "# hi\n\nname = \"Piyush\"\nvar score = 100\n\nfunction add(a, b)\n    return a + b\nend\n\nif score >= 50 and name != \"\"\n    show add(score, 1)\nelse\n    show 0\nend\n";
        let c = format_source_compact("t.ve", src).unwrap();
        assert!(c.len() < src.len(), "{c}");
        assert!(!c.contains("    "), "{c}");
        assert!(!c.contains("\n\n"), "{c}");
        assert!(c.contains("# hi"), "{c}");
        assert!(c.contains("score=100"), "{c}");
        assert!(c.contains("a+b"), "{c}");
        assert!(c.contains(" and "), "{c}");
        // Idempotent, and readable form restores from compact.
        assert_eq!(format_source_compact("t.ve", &c).unwrap(), c);
        let strip = |x: String| {
            x.lines()
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(strip(fmt(&c)), strip(fmt(src)));
    }

    #[test]
    fn invalid_source_errors() {
        assert!(format_source("t.ve", "if true\nshow 1\n").is_err());
    }
}
