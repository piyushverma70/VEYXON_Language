use std::fmt::Write;

use crate::bytecode::{BcInterpPart, BytecodeModule, Op};

/// Render a human-readable disassembly of a `BytecodeModule`.
pub fn format_bytecode(module: &BytecodeModule) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "; VEYXON Bytecode (entry: {})", module.entry_file);
    if !module.std_modules.is_empty() {
        let _ = writeln!(out, "; std_modules: {}", module.std_modules.join(", "));
    }

    if !module.constants.is_empty() {
        let _ = writeln!(out, "; constants:");
        for (i, c) in module.constants.iter().enumerate() {
            let _ = writeln!(out, ";   k{}: {} = {}", i, c.ty(), c);
        }
    }
    let _ = writeln!(out);

    for (fn_idx, func) in module.functions.iter().enumerate() {
        let params: Vec<String> = func
            .param_types
            .iter()
            .zip(func.param_slots.iter())
            .map(|(t, s)| format!("{}: {}", s, t))
            .collect();
        let _ = writeln!(
            out,
            "fn{} {}({}) -> {}  ; regs={}, slots={}",
            fn_idx,
            func.name,
            params.join(", "),
            func.return_type,
            func.reg_count,
            func.slot_count
        );

        for (addr, inst) in func.code.iter().enumerate() {
            let op_str = match &inst.op {
                Op::LoadConst { dst, k } => format!("LOAD_CONST  {}, {}", dst, k),
                Op::Move { dst, src } => format!("MOVE        {}, {}", dst, src),
                Op::LoadSlot { dst, slot } => format!("LOAD_SLOT   {}, {}", dst, slot),
                Op::StoreSlot { slot, src, take } => {
                    if *take {
                        format!("STORE_SLOT  {}, {} (move)", slot, src)
                    } else {
                        format!("STORE_SLOT  {}, {}", slot, src)
                    }
                }
                Op::Neg { dst, src } => format!("NEG         {}, {}", dst, src),
                Op::Convert { dst, src, to } => {
                    format!("CONVERT     {}, {} -> {}", dst, src, to)
                }
                Op::Not { dst, src } => format!("NOT         {}, {}", dst, src),
                Op::Add { dst, a, b } => format!("ADD         {}, {}, {}", dst, a, b),
                Op::Sub { dst, a, b } => format!("SUB         {}, {}, {}", dst, a, b),
                Op::Mul { dst, a, b } => format!("MUL         {}, {}, {}", dst, a, b),
                Op::Div { dst, a, b } => format!("DIV         {}, {}, {}", dst, a, b),
                Op::Mod { dst, a, b } => format!("MOD         {}, {}, {}", dst, a, b),
                Op::Eq { dst, a, b } => format!("EQ          {}, {}, {}", dst, a, b),
                Op::NotEq { dst, a, b } => format!("NE          {}, {}, {}", dst, a, b),
                Op::Lt { dst, a, b } => format!("LT          {}, {}, {}", dst, a, b),
                Op::LtEq { dst, a, b } => format!("LE          {}, {}, {}", dst, a, b),
                Op::Gt { dst, a, b } => format!("GT          {}, {}, {}", dst, a, b),
                Op::GtEq { dst, a, b } => format!("GE          {}, {}, {}", dst, a, b),
                Op::Interpolate { dst, parts } => {
                    let list: Vec<String> = parts
                        .iter()
                        .map(|p| match p {
                            BcInterpPart::Text(t) => format!("{:?}", t),
                            BcInterpPart::Reg(r) => r.to_string(),
                        })
                        .collect();
                    format!("INTERP      {}, [{}]", dst, list.join(", "))
                }
                Op::Call { dst, func, args } => {
                    let arg_s: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                    format!("CALL        {}, {}({})", dst, func, arg_s.join(", "))
                }
                Op::StdCall {
                    dst, name, args, ..
                } => {
                    let arg_s: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                    format!("STDCALL     {}, {}({})", dst, name, arg_s.join(", "))
                }
                Op::MakeList {
                    dst,
                    elem_ty,
                    elements,
                } => {
                    let els: Vec<String> = elements.iter().map(|r| r.to_string()).collect();
                    format!(
                        "MAKE_LIST   {}: List<{}>, [{}]",
                        dst,
                        elem_ty,
                        els.join(", ")
                    )
                }
                Op::MakeMap {
                    dst,
                    key_ty,
                    val_ty,
                } => format!("MAKE_MAP    {}: Map<{}, {}>", dst, key_ty, val_ty),
                Op::IndexGet { dst, list, index } => {
                    format!("INDEX_GET   {}, {}[{}]", dst, list, index)
                }
                Op::IndexSet { slot, index, value } => {
                    format!("INDEX_SET   {}[{}], {}", slot, index, value)
                }
                Op::ListLen { dst, list } => {
                    format!("LIST_LEN    {}, {}", dst, list)
                }
                Op::Show { src } => format!("SHOW        {}", src),
                Op::Jump { target } => format!("JUMP        {}", target),
                Op::Branch {
                    cond,
                    then_addr,
                    else_addr,
                } => format!("BRANCH      {}, {}, {}", cond, then_addr, else_addr),
                Op::Ret { src: Some(r) } => format!("RET         {}", r),
                Op::Ret { src: None } => "RET".to_string(),
            };
            let _ = writeln!(
                out,
                "  {:04}: {:<38} ; {}:{}",
                addr, op_str, inst.span.line, inst.span.column
            );
        }
        let _ = writeln!(out);
    }

    out
}
