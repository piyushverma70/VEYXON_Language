use std::fmt::Write;

use crate::ir::{IrFunction, IrInstKind, IrInterpPart, IrProgram, IrTerminator};

/// Format an `IrProgram` into a readable textual IR listing.
pub fn format_ir(program: &IrProgram) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "; VEYXON Typed IR (entry: {})", program.entry_file);
    if !program.std_modules.is_empty() {
        let _ = writeln!(out, "; std_modules: {}", program.std_modules.join(", "));
    }
    let _ = writeln!(out);

    for func in &program.functions {
        format_function(&mut out, func);
        let _ = writeln!(out);
    }
    out
}

fn format_function(out: &mut String, func: &IrFunction) {
    let params: Vec<String> = func
        .params
        .iter()
        .map(|p| format!("{}: {} [{}]", p.name, p.ty, p.var))
        .collect();
    let _ = writeln!(
        out,
        "fn {}({}) -> {} {{  ; {} @ {}..{}",
        func.name,
        params.join(", "),
        func.return_type,
        func.id,
        func.span.line,
        func.span.column
    );

    for bb in &func.blocks {
        let _ = writeln!(out, "  {}:  ; {}", bb.id, bb.label);
        for inst in &bb.insts {
            let line = match &inst.kind {
                IrInstKind::Const { dest, ty, value } => {
                    format!("{} = const {}: {}", dest, ty, value)
                }
                IrInstKind::DeclVar {
                    var,
                    name,
                    mutable,
                    ty,
                    init,
                } => {
                    let kw = if *mutable { "var" } else { "let" };
                    format!("{} {} ({}: {}) = {}", kw, var, name, ty, init)
                }
                IrInstKind::LoadVar { dest, var, ty } => {
                    format!("{} = load {}: {}", dest, var, ty)
                }
                IrInstKind::StoreVar { var, value } => format!("store {} = {}", var, value),
                IrInstKind::Unary {
                    dest,
                    op,
                    operand,
                    ty,
                } => format!("{} = {} {}: {}", dest, op, operand, ty),
                IrInstKind::Convert {
                    dest,
                    src,
                    from,
                    to,
                } => format!("{} = convert {}: {} -> {}", dest, src, from, to),
                IrInstKind::Binary {
                    dest,
                    op,
                    left,
                    right,
                    ty,
                } => format!("{} = {} {}, {}: {}", dest, op, left, right, ty),
                IrInstKind::Interpolate { dest, parts } => {
                    let rendered: Vec<String> = parts
                        .iter()
                        .map(|p| match p {
                            IrInterpPart::Text(t) => format!("{:?}", t),
                            IrInterpPart::Value(v) => v.to_string(),
                        })
                        .collect();
                    format!("{} = interp [{}]: String", dest, rendered.join(", "))
                }
                IrInstKind::Call {
                    dest,
                    func,
                    callee,
                    args,
                    ty,
                } => {
                    let arg_list: Vec<String> = args.iter().map(|a| a.to_string()).collect();
                    format!(
                        "{} = call {} [{}]({}): {}",
                        dest,
                        callee,
                        func,
                        arg_list.join(", "),
                        ty
                    )
                }
                IrInstKind::StdCall {
                    dest,
                    module,
                    func,
                    args,
                    ty,
                    ..
                } => {
                    let arg_list: Vec<String> = args.iter().map(|a| a.to_string()).collect();
                    format!(
                        "{} = stdcall {}.{}({}): {}",
                        dest,
                        module,
                        func,
                        arg_list.join(", "),
                        ty
                    )
                }
                IrInstKind::MakeList {
                    dest,
                    elem_ty,
                    elements,
                } => {
                    let els: Vec<String> = elements.iter().map(|v| v.to_string()).collect();
                    format!(
                        "{} = make_list [{}]: List<{}>",
                        dest,
                        els.join(", "),
                        elem_ty
                    )
                }
                IrInstKind::MakeMap {
                    dest,
                    key_ty,
                    val_ty,
                } => format!("{} = make_map: Map<{}, {}>", dest, key_ty, val_ty),
                IrInstKind::IndexGet {
                    dest,
                    list,
                    index,
                    elem_ty,
                } => format!("{} = index_get {}[{}]: {}", dest, list, index, elem_ty),
                IrInstKind::IndexSet {
                    var, index, value, ..
                } => format!("index_set {}[{}] = {}", var, index, value),
                IrInstKind::ListLen { dest, list } => {
                    format!("{} = list_len {}: i32", dest, list)
                }
                IrInstKind::Show { value } => format!("show {}", value),
            };
            let _ = writeln!(
                out,
                "    {:<48} ; {}:{}",
                line, inst.span.line, inst.span.column
            );
        }

        if let Some(term) = &bb.terminator {
            let (tline, span) = match term {
                IrTerminator::Jump { target, span } => (format!("jump {}", target), span),
                IrTerminator::Branch {
                    cond,
                    then_bb,
                    else_bb,
                    span,
                } => (format!("branch {}, {}, {}", cond, then_bb, else_bb), span),
                IrTerminator::Return {
                    value: Some(v),
                    span,
                } => (format!("ret {}", v), span),
                IrTerminator::Return { value: None, span } => ("ret ()".to_string(), span),
            };
            let _ = writeln!(out, "    {:<48} ; {}:{}", tline, span.line, span.column);
        }
    }
    let _ = writeln!(out, "}}");
}
