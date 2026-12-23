use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use veyxon_diag::{Diagnostic, Span};
use veyxon_ir::{
    validate_program, FuncId, IrBaseElem, IrBasicBlock, IrBinOp, IrConst, IrElemType, IrFunction,
    IrInstKind, IrInterpPart, IrMapKeyType, IrProgram, IrTerminator, IrType, IrUnaryOp, ValueId,
    VarId,
};

use crate::runtime_ir::{
    emit_alloc_helpers, emit_heap_kind_helpers, emit_list_helpers,
    emit_list_reverse_contains_helpers, emit_map_helpers, emit_mem_helpers, emit_string_helpers,
    emit_wasi_alloc_helpers, RuntimeNeeds,
};
use crate::target::WasmTarget;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WasmLlvmModule {
    pub entry_file: String,
    pub target_triple: String,
    pub llvm_ir: String,
    pub function_count: usize,
}

/// Map `IrType` to its `wasm32` LLVM IR scalar/pointer type spelling (`None` for `Unit`).
pub fn wasm_llvm_type_name(ty: IrType) -> Option<&'static str> {
    match ty {
        IrType::I32 => Some("i32"),
        IrType::I64 => Some("i64"),
        IrType::F32 => Some("float"),
        IrType::F64 => Some("double"),
        IrType::Bool => Some("i1"),
        IrType::String | IrType::List(_) | IrType::Map(_, _) | IrType::Tensor(_) => Some("ptr"),
        IrType::Unit => None,
    }
}

fn inst_uses(kind: &IrInstKind) -> Vec<ValueId> {
    let mut out = Vec::new();
    match kind {
        IrInstKind::Const { .. } | IrInstKind::LoadVar { .. } | IrInstKind::MakeMap { .. } => {}
        IrInstKind::DeclVar { init, .. } => out.push(*init),
        IrInstKind::StoreVar { value, .. } | IrInstKind::Show { value } => out.push(*value),
        IrInstKind::Unary { operand, .. } => out.push(*operand),
        IrInstKind::Convert { src, .. } => out.push(*src),
        IrInstKind::Binary { left, right, .. } => {
            out.push(*left);
            out.push(*right);
        }
        IrInstKind::Interpolate { parts, .. } => {
            for p in parts {
                if let IrInterpPart::Value(v) = p {
                    out.push(*v);
                }
            }
        }
        IrInstKind::Call { args, .. } | IrInstKind::StdCall { args, .. } => {
            out.extend_from_slice(args);
        }
        IrInstKind::MakeList { elements, .. } => out.extend_from_slice(elements),
        IrInstKind::IndexGet { list, index, .. } => {
            out.push(*list);
            out.push(*index);
        }
        IrInstKind::IndexSet { index, value, .. } => {
            out.push(*index);
            out.push(*value);
        }
        IrInstKind::ListLen { list, .. } => out.push(*list),
    }
    out
}

fn count_block_uses(bb: &IrBasicBlock) -> HashMap<ValueId, usize> {
    let mut counts = HashMap::new();
    for inst in &bb.insts {
        for v in inst_uses(&inst.kind) {
            *counts.entry(v).or_insert(0) += 1;
        }
    }
    match &bb.terminator {
        Some(IrTerminator::Branch { cond, .. }) => {
            *counts.entry(*cond).or_insert(0) += 1;
        }
        Some(IrTerminator::Return { value: Some(v), .. }) => {
            *counts.entry(*v).or_insert(0) += 1;
        }
        _ => {}
    }
    counts
}

fn base_elem_kind(base: IrBaseElem) -> i32 {
    match base {
        IrBaseElem::I32 => 0,
        IrBaseElem::F64 => 1,
        IrBaseElem::String => 2,
        IrBaseElem::Bool => 3,
        IrBaseElem::I64 => 4,
        IrBaseElem::F32 => 5,
    }
}

/// Host display kind. Nested lists encode as `100 * depth + base_kind`, so
/// a host formatting an element of kind >= 100 recurses into the inner
/// list with element kind `kind - 100`.
fn elem_kind(et: IrElemType) -> i32 {
    match et {
        IrElemType::I32 => 0,
        IrElemType::F64 => 1,
        IrElemType::String => 2,
        IrElemType::Bool => 3,
        IrElemType::I64 => 4,
        IrElemType::F32 => 5,
        IrElemType::NestedList { depth, base } => 100 * i32::from(depth) + base_elem_kind(base),
    }
}

fn elem_size(et: IrElemType) -> i32 {
    match et {
        IrElemType::I32 | IrElemType::F32 | IrElemType::String | IrElemType::NestedList { .. } => 4,
        IrElemType::I64 | IrElemType::F64 => 8,
        IrElemType::Bool => 1,
    }
}

/// Heap-element descriptor for runtime retain/release: 0 = scalar,
/// 1 = String, >= 2 = list whose own element descriptor is `desc - 2`.
fn elem_heap_desc(et: IrElemType) -> i32 {
    match et {
        IrElemType::String => 1,
        IrElemType::NestedList { depth, base } => {
            2 * i32::from(depth) + i32::from(base == IrBaseElem::String)
        }
        _ => 0,
    }
}

fn map_key_kind(kt: IrMapKeyType) -> i32 {
    match kt {
        IrMapKeyType::I32 => 0,
        IrMapKeyType::String => 1,
        IrMapKeyType::Bool => 2,
        IrMapKeyType::I64 => 3,
    }
}

struct WasmCodegen<'a> {
    file: &'a str,
    target: WasmTarget,
    target_triple: &'a str,
    func_files: &'a HashMap<String, String>,
    strings: Vec<String>,
    string_map: HashMap<String, usize>,
    next_tmp: usize,
    next_subblock: usize,
    needs_sadd_ovf: bool,
    needs_ssub_ovf: bool,
    needs_smul_ovf: bool,
    needs_sadd_ovf_i64: bool,
    needs_ssub_ovf_i64: bool,
    needs_smul_ovf_i64: bool,
    needs_fabs_f32: bool,
    needs_uadd_ovf: bool,
    needs_umul_ovf: bool,
    needs_fabs: bool,
    needs_sqrt: bool,
    needs_fmod: bool,
    needs_pow: bool,
    needs_time_now: bool,
    needs_str_upper: bool,
    needs_str_lower: bool,
    needs_str_trim: bool,
    needs_str_reverse: bool,
    needs_str_replace: bool,
    needs_show_list: bool,
    needs_show_map: bool,
    needs_unit_str: bool,
    needs_bool_strs: bool,
    needs_fs_read_text: bool,
    needs_fs_write_text: bool,
    needs_fs_exists: bool,
    needs_fs_size: bool,
    needs_fs_list_dir: bool,
    needs_env_exists: bool,
    needs_env_get: bool,
    rt: RuntimeNeeds,
    func_symbols: HashMap<FuncId, (String, IrType)>,
    diagnostics: Vec<Diagnostic>,
}

impl<'a> WasmCodegen<'a> {
    fn new(
        file: &'a str,
        target: WasmTarget,
        target_triple: &'a str,
        program: &'a IrProgram,
    ) -> Self {
        let mut func_symbols = HashMap::new();
        for f in &program.functions {
            let sym = if f.id == program.entry_func {
                "@vy_entry".to_string()
            } else {
                format!("@vy_fn_{}_{}", f.id.0, sanitize_ident(&f.name))
            };
            func_symbols.insert(f.id, (sym, f.return_type));
        }

        Self {
            file,
            target,
            target_triple,
            func_files: &program.func_files,
            strings: Vec::new(),
            string_map: HashMap::new(),
            next_tmp: 0,
            next_subblock: 0,
            needs_sadd_ovf: false,
            needs_ssub_ovf: false,
            needs_smul_ovf: false,
            needs_sadd_ovf_i64: false,
            needs_ssub_ovf_i64: false,
            needs_smul_ovf_i64: false,
            needs_fabs_f32: false,
            needs_uadd_ovf: false,
            needs_umul_ovf: false,
            needs_fabs: false,
            needs_sqrt: false,
            needs_fmod: false,
            needs_pow: false,
            needs_time_now: false,
            needs_str_upper: false,
            needs_str_lower: false,
            needs_str_trim: false,
            needs_str_reverse: false,
            needs_str_replace: false,
            needs_show_list: false,
            needs_show_map: false,
            needs_unit_str: false,
            needs_bool_strs: false,
            needs_fs_read_text: false,
            needs_fs_write_text: false,
            needs_fs_exists: false,
            needs_fs_size: false,
            needs_fs_list_dir: false,
            needs_env_exists: false,
            needs_env_get: false,
            rt: RuntimeNeeds::default(),
            func_symbols,
            diagnostics: Vec::new(),
        }
    }

    fn enable_alloc(&mut self) {
        self.rt.alloc = true;
        self.needs_uadd_ovf = true;
    }

    fn enable_list(&mut self) {
        self.enable_alloc();
        self.rt.memcpy = true;
        self.rt.str_rc = true;
        self.rt.list = true;
        self.needs_umul_ovf = true;
    }

    fn enable_map(&mut self) {
        self.enable_list();
        self.rt.str_eq = true;
        self.rt.str_cmp = true;
        self.rt.map = true;
    }

    fn emit_retain(&mut self, out: &mut String, ty: IrType, reg: &str) {
        match ty {
            IrType::String => {
                self.enable_alloc();
                self.rt.str_rc = true;
                let u = self.fresh_tmp("ret");
                let _ = writeln!(out, "  {} = call ptr @vy_str_retain(ptr {})", u, reg);
            }
            IrType::List(_) => {
                self.enable_list();
                let u = self.fresh_tmp("ret");
                let _ = writeln!(out, "  {} = call ptr @vy_list_retain(ptr {})", u, reg);
            }
            IrType::Map(_, _) => {
                self.enable_map();
                let u = self.fresh_tmp("ret");
                let _ = writeln!(out, "  {} = call ptr @vy_map_retain(ptr {})", u, reg);
            }
            IrType::Tensor(_) => {
                if self.target == WasmTarget::Wasm32Wasip2 {
                    let _ = writeln!(out, "  call void @veyxon_wasi_tensor_retain(ptr {})", reg);
                }
            }
            _ => {}
        }
    }

    fn emit_release(&mut self, out: &mut String, ty: IrType, reg: &str) {
        match ty {
            IrType::String => {
                self.enable_alloc();
                self.rt.str_rc = true;
                let _ = writeln!(out, "  call void @vy_str_release(ptr {})", reg);
            }
            IrType::List(et) => {
                self.enable_list();
                let is_str = elem_heap_desc(et);
                let _ = writeln!(
                    out,
                    "  call void @vy_list_release(ptr {}, i32 {})",
                    reg, is_str
                );
            }
            IrType::Map(kt, vt) => {
                self.enable_map();
                let _ = writeln!(
                    out,
                    "  call void @vy_map_release(ptr {}, i32 {}, i32 {})",
                    reg,
                    map_key_kind(kt),
                    elem_kind(vt)
                );
            }
            IrType::Tensor(_) => {
                if self.target == WasmTarget::Wasm32Wasip2 {
                    let _ = writeln!(out, "  call void @veyxon_wasi_tensor_release(ptr {})", reg);
                }
            }
            _ => {}
        }
    }

    fn release_temps(
        &mut self,
        out: &mut String,
        temps: &[(ValueId, IrType)],
        released: &HashSet<ValueId>,
    ) {
        for &(vid, ty) in temps.iter().rev() {
            if !released.contains(&vid) {
                let reg = format!("%v{}", vid.0);
                self.emit_release(out, ty, &reg);
            }
        }
    }

    fn release_all_heap_vars(&mut self, out: &mut String, vars: &[(u32, IrType)]) {
        for &(vid, ty) in vars {
            if ty.is_heap_ref() {
                let tmp = self.fresh_tmp("dropv");
                let _ = writeln!(out, "  {} = load ptr, ptr %var_{}", tmp, vid);
                self.emit_release(out, ty, &tmp);
            }
        }
    }

    /// Emit loads for a string object's `(data_ptr, byte_len)` pair.
    fn emit_str_ptr_len(&mut self, out: &mut String, arg: ValueId) -> (String, String) {
        let lp = self.fresh_tmp("slp");
        let len = self.fresh_tmp("slen");
        let dp = self.fresh_tmp("sdp");
        let _ = writeln!(
            out,
            "  {} = getelementptr inbounds i8, ptr %v{}, i32 4",
            lp, arg.0
        );
        let _ = writeln!(out, "  {} = load i32, ptr {}", len, lp);
        let _ = writeln!(
            out,
            "  {} = getelementptr inbounds i8, ptr %v{}, i32 8",
            dp, arg.0
        );
        (dp, len)
    }

    fn pack_i64(&mut self, out: &mut String, ty: IrType, reg: &str) -> String {
        let dst = self.fresh_tmp("pk");
        match ty {
            IrType::I32 => {
                let _ = writeln!(out, "  {} = zext i32 {} to i64", dst, reg);
            }
            IrType::I64 => {
                let _ = writeln!(out, "  {} = add i64 {}, 0", dst, reg);
            }
            IrType::F32 => {
                let pi = self.fresh_tmp("pif");
                let _ = writeln!(out, "  {} = bitcast float {} to i32", pi, reg);
                let _ = writeln!(out, "  {} = zext i32 {} to i64", dst, pi);
            }
            IrType::F64 => {
                let _ = writeln!(out, "  {} = bitcast double {} to i64", dst, reg);
            }
            IrType::Bool => {
                let _ = writeln!(out, "  {} = zext i1 {} to i64", dst, reg);
            }
            IrType::String | IrType::List(_) | IrType::Map(_, _) => {
                let pi = self.fresh_tmp("pi");
                let _ = writeln!(out, "  {} = ptrtoint ptr {} to i32", pi, reg);
                let _ = writeln!(out, "  {} = zext i32 {} to i64", dst, pi);
            }
            _ => {
                let _ = writeln!(out, "  {} = add i64 0, 0", dst);
            }
        }
        dst
    }

    fn unpack_i64(&mut self, out: &mut String, ty: IrType, raw_reg: &str, dest_reg: &str) {
        match ty {
            IrType::I32 => {
                let _ = writeln!(out, "  {} = trunc i64 {} to i32", dest_reg, raw_reg);
            }
            IrType::I64 => {
                let _ = writeln!(out, "  {} = add i64 {}, 0", dest_reg, raw_reg);
            }
            IrType::F32 => {
                let pi = self.fresh_tmp("upif");
                let _ = writeln!(out, "  {} = trunc i64 {} to i32", pi, raw_reg);
                let _ = writeln!(out, "  {} = bitcast i32 {} to float", dest_reg, pi);
            }
            IrType::F64 => {
                let _ = writeln!(out, "  {} = bitcast i64 {} to double", dest_reg, raw_reg);
            }
            IrType::Bool => {
                let _ = writeln!(out, "  {} = trunc i64 {} to i1", dest_reg, raw_reg);
            }
            IrType::String | IrType::List(_) | IrType::Map(_, _) => {
                let pi = self.fresh_tmp("upi");
                let _ = writeln!(out, "  {} = trunc i64 {} to i32", pi, raw_reg);
                let _ = writeln!(out, "  {} = inttoptr i32 {} to ptr", dest_reg, pi);
            }
            _ => {}
        }
    }

    fn err(
        &mut self,
        code: &'static str,
        file: &str,
        span: Span,
        msg: impl Into<String>,
        hint: impl Into<String>,
    ) {
        self.diagnostics
            .push(Diagnostic::error(code, file, span, msg, hint));
    }

    fn fresh_tmp(&mut self, prefix: &str) -> String {
        let n = self.next_tmp;
        self.next_tmp += 1;
        format!("%{}_{}", prefix, n)
    }

    fn fresh_block(&mut self, prefix: &str) -> String {
        let n = self.next_subblock;
        self.next_subblock += 1;
        format!("{}_{}", prefix, n)
    }

    fn intern_string(&mut self, s: &str) -> usize {
        if let Some(&idx) = self.string_map.get(s) {
            return idx;
        }
        let idx = self.strings.len();
        self.strings.push(s.to_string());
        self.string_map.insert(s.to_string(), idx);
        idx
    }

    fn string_const_ptr_len(&mut self, s: &str) -> (String, usize) {
        if s.is_empty() {
            return ("ptr null".to_string(), 0);
        }
        let idx = self.intern_string(s);
        (format!("ptr @.str.{}", idx), s.len())
    }

    fn require_supported_type(
        &mut self,
        _ty: IrType,
        _file: &str,
        _span: Span,
        _ctx: &str,
    ) -> bool {
        true
    }

    fn emit_function(&mut self, func: &IrFunction) -> String {
        let func_file = self
            .func_files
            .get(&func.name)
            .map(String::as_str)
            .unwrap_or(self.file);
        let (fn_sym, _) = &self.func_symbols[&func.id];
        let fn_sym = fn_sym.clone();
        if self.target == WasmTarget::Wasm32Web {
            let mut has_tensor = matches!(func.return_type, IrType::Tensor(_))
                || func
                    .params
                    .iter()
                    .any(|p| matches!(p.ty, IrType::Tensor(_)))
                || func.vars.iter().any(|v| matches!(v.ty, IrType::Tensor(_)));
            if !has_tensor {
                for bb in &func.blocks {
                    for inst in &bb.insts {
                        if let Some((_, ty)) = inst.kind.dest_and_type() {
                            if matches!(ty, IrType::Tensor(_)) {
                                has_tensor = true;
                                break;
                            }
                        }
                    }
                    if has_tensor {
                        break;
                    }
                }
            }
            if has_tensor {
                self.err(
                    "WASM001",
                    func_file,
                    func.span,
                    "Tensor types are not supported in browser WebAssembly builds (wasm32-web).",
                    "Run tensor programs natively, with 'veyxon vm <file.ve>', or build for WASI ('--target wasm32-wasip2').",
                );
            }
        }

        self.require_supported_type(
            func.return_type,
            func_file,
            func.span,
            &format!("return type of '{}'", func.name),
        );
        for p in &func.params {
            self.require_supported_type(
                p.ty,
                func_file,
                func.span,
                &format!("parameter '{}' of '{}'", p.name, func.name),
            );
        }

        let ret_ty = wasm_llvm_type_name(func.return_type).unwrap_or("void");
        let mut param_sig = Vec::new();
        for (i, p) in func.params.iter().enumerate() {
            if let Some(t) = wasm_llvm_type_name(p.ty) {
                param_sig.push(format!("{} %arg_{}", t, i));
            }
        }

        let mut fn_out = String::new();
        let _ = writeln!(
            fn_out,
            "define internal {} {}({}) nounwind {{",
            ret_ty,
            fn_sym,
            param_sig.join(", ")
        );
        let _ = writeln!(fn_out, "entry_alloc:");

        let mut val_types: HashMap<ValueId, IrType> = HashMap::new();
        for bb in &func.blocks {
            for inst in &bb.insts {
                if let Some((dest, ty)) = inst.kind.dest_and_type() {
                    val_types.insert(dest, ty);
                }
            }
        }
        let mut max_interp_num_slots = 0usize;
        for bb in &func.blocks {
            for inst in &bb.insts {
                if let IrInstKind::Interpolate { parts, .. } = &inst.kind {
                    let mut n = 0usize;
                    for p in parts {
                        if let IrInterpPart::Value(v) = p {
                            if matches!(
                                val_types.get(v).copied(),
                                Some(IrType::I32 | IrType::I64 | IrType::F32 | IrType::F64)
                            ) {
                                n += 1;
                            }
                        }
                    }
                    if n > max_interp_num_slots {
                        max_interp_num_slots = n;
                    }
                }
            }
        }

        let mut var_types: BTreeMap<u32, IrType> = BTreeMap::new();
        for p in &func.params {
            var_types.insert(p.var.0, p.ty);
        }
        for v in &func.vars {
            self.require_supported_type(
                v.ty,
                func_file,
                func.span,
                &format!("variable '{}'", v.name),
            );
            var_types.entry(v.id.0).or_insert(v.ty);
        }
        for bb in &func.blocks {
            for inst in &bb.insts {
                if let IrInstKind::DeclVar { var, ty, .. } = &inst.kind {
                    var_types.entry(var.0).or_insert(*ty);
                }
            }
        }

        for (vid, ty) in &var_types {
            if let Some(lty) = wasm_llvm_type_name(*ty) {
                let _ = writeln!(fn_out, "  %var_{} = alloca {}", vid, lty);
                if ty.is_heap_ref() {
                    let _ = writeln!(fn_out, "  store ptr null, ptr %var_{}", vid);
                }
            }
        }
        for slot_idx in 0..max_interp_num_slots {
            let _ = writeln!(
                fn_out,
                "  %interp_buf_{} = alloca [512 x i8], align 1",
                slot_idx
            );
        }

        let heap_vars: Vec<(u32, IrType)> = var_types
            .iter()
            .filter(|(_, t)| t.is_heap_ref())
            .map(|(id, t)| (*id, *t))
            .collect();

        for (i, p) in func.params.iter().enumerate() {
            if let Some(lty) = wasm_llvm_type_name(p.ty) {
                let arg_reg = format!("%arg_{}", i);
                if p.ty.is_heap_ref() {
                    self.emit_retain(&mut fn_out, p.ty, &arg_reg);
                }
                let _ = writeln!(fn_out, "  store {} {}, ptr %var_{}", lty, arg_reg, p.var.0);
            }
        }

        if !func.blocks.is_empty() {
            let _ = writeln!(fn_out, "  br label %bb_{}", func.entry.0);
        } else {
            let _ = writeln!(fn_out, "  unreachable");
        }

        for bb in &func.blocks {
            let _ = writeln!(fn_out, "bb_{}:", bb.id.0);
            let mut block_temps: Vec<(ValueId, IrType)> = Vec::new();
            let mut loaded_var_temps: Vec<(ValueId, VarId, IrType)> = Vec::new();
            let mut released_temps: HashSet<ValueId> = HashSet::new();
            let mut remaining_uses = count_block_uses(bb);

            for inst in &bb.insts {
                for u in inst_uses(&inst.kind) {
                    if let Some(c) = remaining_uses.get_mut(&u) {
                        *c = c.saturating_sub(1);
                    }
                }
                let span = inst.span;
                match &inst.kind {
                    IrInstKind::Const { dest, ty, value } => {
                        self.emit_const(&mut fn_out, *dest, value);
                        if ty.is_heap_ref() {
                            block_temps.push((*dest, *ty));
                        }
                    }
                    IrInstKind::Convert {
                        dest,
                        src,
                        from,
                        to,
                    } => {
                        let instr = match (*from, *to) {
                            (IrType::I32, IrType::I64) => "sext i32 %v{} to i64",
                            (IrType::I32, IrType::F32) => "sitofp i32 %v{} to float",
                            (IrType::I32, IrType::F64) => "sitofp i32 %v{} to double",
                            (IrType::I64, IrType::F32) => "sitofp i64 %v{} to float",
                            (IrType::I64, IrType::F64) => "sitofp i64 %v{} to double",
                            (IrType::F32, IrType::F64) => "fpext float %v{} to double",
                            (IrType::F64, IrType::F32) => "fptrunc double %v{} to float",
                            _ => {
                                self.err(
                                    "WASM001",
                                    func_file,
                                    span,
                                    format!(
                                        "Unsupported conversion from '{}' to '{}' in WebAssembly backend.",
                                        from, to
                                    ),
                                    "Check types or execute with the interpreter/VM.",
                                );
                                ""
                            }
                        };
                        if !instr.is_empty() {
                            let body = instr.replacen("%v{}", &format!("%v{}", src.0), 1);
                            let _ = writeln!(fn_out, "  %v{} = {}", dest.0, body);
                        }
                    }
                    IrInstKind::DeclVar { var, ty, init, .. } => {
                        if let Some(lty) = wasm_llvm_type_name(*ty) {
                            let val_reg = format!("%v{}", init.0);
                            if ty.is_heap_ref() {
                                let no_later_use =
                                    remaining_uses.get(init).copied().unwrap_or(0) == 0;
                                let can_move = no_later_use
                                    && block_temps.iter().any(|(id, _)| id == init)
                                    && !released_temps.contains(init);
                                if can_move {
                                    released_temps.insert(*init);
                                } else {
                                    self.emit_retain(&mut fn_out, *ty, &val_reg);
                                }
                                let old = self.fresh_tmp("oldv");
                                let _ =
                                    writeln!(fn_out, "  {} = load ptr, ptr %var_{}", old, var.0);
                                let _ =
                                    writeln!(fn_out, "  store ptr {}, ptr %var_{}", val_reg, var.0);
                                self.emit_release(&mut fn_out, *ty, &old);
                            } else {
                                let _ = writeln!(
                                    fn_out,
                                    "  store {} {}, ptr %var_{}",
                                    lty, val_reg, var.0
                                );
                            }
                        }
                    }
                    IrInstKind::LoadVar { dest, var, ty } => {
                        if let Some(lty) = wasm_llvm_type_name(*ty) {
                            let _ = writeln!(
                                fn_out,
                                "  %v{} = load {}, ptr %var_{}",
                                dest.0, lty, var.0
                            );
                            if ty.is_heap_ref() {
                                let reg = format!("%v{}", dest.0);
                                self.emit_retain(&mut fn_out, *ty, &reg);
                                block_temps.push((*dest, *ty));
                                loaded_var_temps.push((*dest, *var, *ty));
                            }
                        }
                    }
                    IrInstKind::StoreVar { var, value } => {
                        let ty = var_types.get(&var.0).copied().unwrap_or(IrType::Unit);
                        if let Some(lty) = wasm_llvm_type_name(ty) {
                            let val_reg = format!("%v{}", value.0);
                            if ty.is_heap_ref() {
                                let no_later_use =
                                    remaining_uses.get(value).copied().unwrap_or(0) == 0;
                                let can_move = no_later_use
                                    && block_temps.iter().any(|(id, _)| id == value)
                                    && !released_temps.contains(value);
                                if can_move {
                                    released_temps.insert(*value);
                                } else {
                                    self.emit_retain(&mut fn_out, ty, &val_reg);
                                }
                                let old = self.fresh_tmp("oldv");
                                let _ =
                                    writeln!(fn_out, "  {} = load ptr, ptr %var_{}", old, var.0);
                                let _ =
                                    writeln!(fn_out, "  store ptr {}, ptr %var_{}", val_reg, var.0);
                                self.emit_release(&mut fn_out, ty, &old);
                            } else {
                                let _ = writeln!(
                                    fn_out,
                                    "  store {} {}, ptr %var_{}",
                                    lty, val_reg, var.0
                                );
                            }
                        }
                    }
                    IrInstKind::Unary {
                        dest,
                        op,
                        operand,
                        ty,
                    } => {
                        self.emit_unary(&mut fn_out, func_file, span, *dest, *op, *operand, *ty);
                    }
                    IrInstKind::Binary {
                        dest,
                        op,
                        left,
                        right,
                        ty,
                    } => {
                        let op_ty = val_types.get(left).copied().unwrap_or(IrType::Unit);
                        self.emit_binary(
                            &mut fn_out,
                            func_file,
                            span,
                            *dest,
                            *op,
                            *left,
                            *right,
                            op_ty,
                        );
                        if ty.is_heap_ref() {
                            block_temps.push((*dest, *ty));
                        }
                    }
                    IrInstKind::Interpolate { dest, parts } => {
                        self.emit_interpolate(
                            &mut fn_out,
                            &val_types,
                            *dest,
                            parts,
                            func_file,
                            span,
                        );
                        block_temps.push((*dest, IrType::String));
                    }
                    IrInstKind::Call {
                        dest,
                        func: callee_id,
                        args,
                        ty,
                        ..
                    } => {
                        let (callee_sym, ret_ir_ty) = self
                            .func_symbols
                            .get(callee_id)
                            .cloned()
                            .unwrap_or_else(|| (format!("@vy_fn_{}", callee_id.0), *ty));
                        let mut arg_list = Vec::new();
                        for a in args {
                            let aty = val_types.get(a).copied().unwrap_or(IrType::Unit);
                            if let Some(lty) = wasm_llvm_type_name(aty) {
                                arg_list.push(format!("{} %v{}", lty, a.0));
                            }
                        }
                        if let Some(lty) = wasm_llvm_type_name(ret_ir_ty) {
                            let _ = writeln!(
                                fn_out,
                                "  %v{} = call {} {}({})",
                                dest.0,
                                lty,
                                callee_sym,
                                arg_list.join(", ")
                            );
                            if ret_ir_ty.is_heap_ref() {
                                block_temps.push((*dest, ret_ir_ty));
                            }
                        } else {
                            let _ = writeln!(
                                fn_out,
                                "  call void {}({})",
                                callee_sym,
                                arg_list.join(", ")
                            );
                        }
                    }
                    IrInstKind::Show { value } => {
                        let vty = val_types.get(value).copied().unwrap_or(IrType::Unit);
                        match vty {
                            IrType::I32 => {
                                let _ = writeln!(
                                    fn_out,
                                    "  call void @veyxon_host_show_i32(i32 %v{})",
                                    value.0
                                );
                            }
                            IrType::I64 => {
                                let _ = writeln!(
                                    fn_out,
                                    "  call void @veyxon_host_show_i64(i64 %v{})",
                                    value.0
                                );
                            }
                            IrType::F32 => {
                                let _ = writeln!(
                                    fn_out,
                                    "  call void @veyxon_host_show_f32(float %v{})",
                                    value.0
                                );
                            }
                            IrType::F64 => {
                                let _ = writeln!(
                                    fn_out,
                                    "  call void @veyxon_host_show_f64(double %v{})",
                                    value.0
                                );
                            }
                            IrType::Bool => {
                                let z = self.fresh_tmp("bext");
                                let _ = writeln!(fn_out, "  {} = zext i1 %v{} to i32", z, value.0);
                                let _ = writeln!(
                                    fn_out,
                                    "  call void @veyxon_host_show_bool(i32 {})",
                                    z
                                );
                            }
                            IrType::String => {
                                let lp = self.fresh_tmp("slp");
                                let len = self.fresh_tmp("slen");
                                let dp = self.fresh_tmp("sdp");
                                let _ = writeln!(
                                    fn_out,
                                    "  {} = getelementptr inbounds i8, ptr %v{}, i32 4",
                                    lp, value.0
                                );
                                let _ = writeln!(fn_out, "  {} = load i32, ptr {}", len, lp);
                                let _ = writeln!(
                                    fn_out,
                                    "  {} = getelementptr inbounds i8, ptr %v{}, i32 8",
                                    dp, value.0
                                );
                                let _ = writeln!(
                                    fn_out,
                                    "  call void @veyxon_host_show_str(ptr {}, i32 {})",
                                    dp, len
                                );
                            }
                            IrType::Unit => {
                                self.needs_unit_str = true;
                                let _ = writeln!(
                                    fn_out,
                                    "  call void @veyxon_host_show_str(ptr @.str_unit, i32 2)"
                                );
                            }
                            IrType::List(et) => {
                                self.enable_list();
                                self.needs_show_list = true;
                                let _ = writeln!(
                                    fn_out,
                                    "  call void @veyxon_host_show_list(ptr %v{}, i32 {})",
                                    value.0,
                                    elem_kind(et)
                                );
                            }
                            IrType::Tensor(_) => {
                                if self.target == WasmTarget::Wasm32Wasip2 {
                                    let _ = writeln!(
                                        fn_out,
                                        "  call void @veyxon_wasi_show_tensor(ptr %v{})",
                                        value.0
                                    );
                                } else {
                                    self.err(
                                        "WASM001",
                                        self.file,
                                        span,
                                        "Displaying Tensor values is not supported in browser WebAssembly builds (wasm32-web).",
                                        "Run tensor programs natively, with 'veyxon vm <file.ve>', or build for WASI ('--target wasm32-wasip2').",
                                    );
                                }
                            }
                            IrType::Map(kt, vt) => {
                                self.enable_map();
                                self.needs_show_map = true;
                                let kl = self.fresh_tmp("mkl");
                                let vl = self.fresh_tmp("mvl");
                                let kk = map_key_kind(kt);
                                let vk = elem_kind(vt);
                                let kes = elem_size(kt.to_elem_type());
                                let ves = elem_size(vt);
                                let _ = writeln!(
                                    fn_out,
                                    "  {} = call ptr @vy_map_collect_sorted(ptr %v{}, i32 {}, i32 {}, i32 0, i32 {})",
                                    kl, value.0, kk, vk, kes
                                );
                                let _ = writeln!(
                                    fn_out,
                                    "  {} = call ptr @vy_map_collect_sorted(ptr %v{}, i32 {}, i32 {}, i32 1, i32 {})",
                                    vl, value.0, kk, vk, ves
                                );
                                let _ = writeln!(
                                    fn_out,
                                    "  call void @veyxon_host_show_map(ptr {}, ptr {}, i32 {}, i32 {})",
                                    kl,
                                    vl,
                                    elem_kind(kt.to_elem_type()),
                                    vk
                                );
                                self.emit_release(
                                    &mut fn_out,
                                    IrType::List(kt.to_elem_type()),
                                    &kl,
                                );
                                self.emit_release(&mut fn_out, IrType::List(vt), &vl);
                            }
                        }
                    }
                    IrInstKind::StdCall {
                        dest,
                        module,
                        func: sfunc,
                        args,
                        arg_types,
                        mut_var,
                        ty,
                    } => {
                        self.emit_std_call(
                            &mut fn_out,
                            func_file,
                            span,
                            *dest,
                            module,
                            sfunc,
                            args,
                            arg_types,
                            *mut_var,
                            *ty,
                            &block_temps,
                            &mut released_temps,
                        );
                        if ty.is_heap_ref() {
                            block_temps.push((*dest, *ty));
                        }
                    }
                    IrInstKind::MakeList {
                        dest,
                        elem_ty,
                        elements,
                    } => {
                        self.enable_list();
                        let es = elem_size(*elem_ty);
                        let is_str = elem_heap_desc(*elem_ty);
                        let _ = writeln!(
                            fn_out,
                            "  %v{} = call ptr @vy_list_new(i32 {}, i32 {})",
                            dest.0,
                            elements.len(),
                            es
                        );
                        if !elements.is_empty() {
                            let lp = self.fresh_tmp("llp");
                            let dp = self.fresh_tmp("ldp");
                            let data = self.fresh_tmp("ldata");
                            let _ = writeln!(
                                fn_out,
                                "  {} = getelementptr inbounds i8, ptr %v{}, i32 4",
                                lp, dest.0
                            );
                            let _ = writeln!(fn_out, "  store i32 {}, ptr {}", elements.len(), lp);
                            let _ = writeln!(
                                fn_out,
                                "  {} = getelementptr inbounds i8, ptr %v{}, i32 12",
                                dp, dest.0
                            );
                            let _ = writeln!(fn_out, "  {} = load ptr, ptr {}", data, dp);
                            let ety = elem_ty.to_ir_type();
                            for (idx, ev) in elements.iter().enumerate() {
                                let reg = format!("%v{}", ev.0);
                                if is_str != 0 {
                                    self.emit_retain(&mut fn_out, ety, &reg);
                                }
                                let packed = self.pack_i64(&mut fn_out, ety, &reg);
                                let _ = writeln!(
                                    fn_out,
                                    "  call void @vy_list_write_slot(ptr {}, i32 {}, i32 {}, i64 {})",
                                    data, idx, es, packed
                                );
                            }
                        }
                        block_temps.push((*dest, IrType::List(*elem_ty)));
                    }
                    IrInstKind::MakeMap {
                        dest,
                        key_ty,
                        val_ty,
                    } => {
                        self.enable_map();
                        let _ = writeln!(fn_out, "  %v{} = call ptr @vy_map_new()", dest.0);
                        block_temps.push((*dest, IrType::Map(*key_ty, *val_ty)));
                    }
                    IrInstKind::IndexGet {
                        dest,
                        list,
                        index,
                        elem_ty,
                    } => {
                        self.enable_list();
                        let (fp, fl) = self.string_const_ptr_len(func_file);
                        let raw = self.fresh_tmp("ig");
                        let es = elem_size(*elem_ty);
                        let is_str = elem_heap_desc(*elem_ty);
                        let _ = writeln!(
                            fn_out,
                            "  {} = call i64 @vy_list_get(ptr %v{}, i32 %v{}, i32 {}, i32 {}, {}, i32 {}, i32 {}, i32 {})",
                            raw, list.0, index.0, es, is_str, fp, fl, span.line, span.column
                        );
                        let ety = elem_ty.to_ir_type();
                        let dst_reg = format!("%v{}", dest.0);
                        self.unpack_i64(&mut fn_out, ety, &raw, &dst_reg);
                        if ety.is_heap_ref() {
                            block_temps.push((*dest, ety));
                        }
                    }
                    IrInstKind::IndexSet {
                        var,
                        index,
                        value,
                        elem_ty,
                    } => {
                        self.enable_list();
                        // Release dead same-block RHS borrows of `var` (e.g. `xs[i] = xs[i] + 1`)
                        // before checking uniqueness so unaliased lists mutate in-place.
                        for &(lv_id, lv_var, lv_ty) in &loaded_var_temps {
                            if lv_var == *var
                                && remaining_uses.get(&lv_id).copied().unwrap_or(0) == 0
                                && !released_temps.contains(&lv_id)
                            {
                                released_temps.insert(lv_id);
                                self.emit_release(&mut fn_out, lv_ty, &format!("%v{}", lv_id.0));
                            }
                        }
                        let (fp, fl) = self.string_const_ptr_len(func_file);
                        let es = elem_size(*elem_ty);
                        let is_str = elem_heap_desc(*elem_ty);
                        let cur = self.fresh_tmp("lcur");
                        let uniq = self.fresh_tmp("luniq");
                        let _ = writeln!(fn_out, "  {} = load ptr, ptr %var_{}", cur, var.0);
                        let _ = writeln!(
                            fn_out,
                            "  {} = call ptr @vy_list_ensure_unique(ptr {}, i32 {}, i32 {})",
                            uniq, cur, es, is_str
                        );
                        let _ = writeln!(fn_out, "  store ptr {}, ptr %var_{}", uniq, var.0);
                        let val_reg = format!("%v{}", value.0);
                        let packed = self.pack_i64(&mut fn_out, elem_ty.to_ir_type(), &val_reg);
                        let _ = writeln!(
                            fn_out,
                            "  call void @vy_list_set(ptr {}, i32 %v{}, i64 {}, i32 {}, i32 {}, {}, i32 {}, i32 {}, i32 {})",
                            uniq, index.0, packed, es, is_str, fp, fl, span.line, span.column
                        );
                    }
                    IrInstKind::ListLen { dest, list } => {
                        let lp = self.fresh_tmp("llp");
                        let _ = writeln!(
                            fn_out,
                            "  {} = getelementptr inbounds i8, ptr %v{}, i32 4",
                            lp, list.0
                        );
                        let _ = writeln!(fn_out, "  %v{} = load i32, ptr {}", dest.0, lp);
                    }
                }
            }

            match &bb.terminator {
                Some(IrTerminator::Jump { target, .. }) => {
                    self.release_temps(&mut fn_out, &block_temps, &released_temps);
                    let _ = writeln!(fn_out, "  br label %bb_{}", target.0);
                }
                Some(IrTerminator::Branch {
                    cond,
                    then_bb,
                    else_bb,
                    ..
                }) => {
                    self.release_temps(&mut fn_out, &block_temps, &released_temps);
                    let _ = writeln!(
                        fn_out,
                        "  br i1 %v{}, label %bb_{}, label %bb_{}",
                        cond.0, then_bb.0, else_bb.0
                    );
                }
                Some(IrTerminator::Return { value, .. }) => match (func.return_type, value) {
                    (IrType::Unit, _) => {
                        self.release_temps(&mut fn_out, &block_temps, &released_temps);
                        self.release_all_heap_vars(&mut fn_out, &heap_vars);
                        let _ = writeln!(fn_out, "  ret void");
                    }
                    (ty, Some(v)) => {
                        if ty.is_heap_ref() {
                            let v_reg = format!("%v{}", v.0);
                            let can_move = block_temps.iter().any(|(id, _)| id == v)
                                && !released_temps.contains(v);
                            if can_move {
                                released_temps.insert(*v);
                            } else {
                                self.emit_retain(&mut fn_out, ty, &v_reg);
                            }
                        }
                        self.release_temps(&mut fn_out, &block_temps, &released_temps);
                        self.release_all_heap_vars(&mut fn_out, &heap_vars);
                        if let Some(lty) = wasm_llvm_type_name(ty) {
                            let _ = writeln!(fn_out, "  ret {} %v{}", lty, v.0);
                        } else {
                            let _ = writeln!(fn_out, "  ret void");
                        }
                    }
                    (_, None) => {
                        self.release_temps(&mut fn_out, &block_temps, &released_temps);
                        self.release_all_heap_vars(&mut fn_out, &heap_vars);
                        self.err(
                            "WASM001",
                            func_file,
                            func.span,
                            format!("Non-Unit function '{}' missing return value.", func.name),
                            "Ensure IR validation passed before WebAssembly codegen.",
                        );
                    }
                },
                None => {
                    let _ = writeln!(fn_out, "  unreachable");
                }
            }
        }

        let _ = writeln!(fn_out, "}}\n");
        fn_out
    }

    fn tensor_err_args(&mut self, file: &str, span: Span) -> String {
        let (fp, fl) = self.string_const_ptr_len(file);
        format!("{}, i32 {}, i32 {}, i32 {}", fp, fl, span.line, span.column)
    }

    fn emit_tensor_scalar_unpack(
        &mut self,
        out: &mut String,
        ret_ty: IrType,
        dest: ValueId,
        raw: &str,
        file: &str,
        span: Span,
    ) {
        match ret_ty {
            IrType::I32 => {
                let _ = writeln!(out, "  %v{} = trunc i64 {} to i32", dest.0, raw);
            }
            IrType::F64 => {
                let _ = writeln!(out, "  %v{} = bitcast i64 {} to double", dest.0, raw);
            }
            _ => {
                self.err(
                    "WASM001",
                    file,
                    span,
                    "tensor scalar result must be i32 or f64.",
                    "Check tensor dtype.",
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_std_call(
        &mut self,
        out: &mut String,
        file: &str,
        span: Span,
        dest: ValueId,
        module: &str,
        sfunc: &str,
        args: &[ValueId],
        arg_types: &[IrType],
        mut_var: Option<VarId>,
        ret_ty: IrType,
        block_temps: &[(ValueId, IrType)],
        released_temps: &mut HashSet<ValueId>,
    ) {
        let qualified = format!("{}.{}", module, sfunc);
        let is_tensor_op = matches!(
            qualified.as_str(),
            "tensor.zeros"
                | "tensor.ones"
                | "tensor.full"
                | "tensor.from_list"
                | "tensor.to_f32"
                | "tensor.to_f64"
                | "tensor.add"
                | "tensor.sub"
                | "tensor.mul"
                | "tensor.div"
                | "tensor.matmul"
                | "tensor.reshape"
                | "tensor.sum"
                | "tensor.shape"
                | "tensor.rank"
                | "tensor.numel"
                | "tensor.dtype"
                | "tensor.at"
        );
        if is_tensor_op && self.target != WasmTarget::Wasm32Wasip2 {
            self.err(
                "WASM001",
                file,
                span,
                format!(
                    "Standard library function '{}' is not supported in browser WebAssembly builds (wasm32-web).",
                    qualified
                ),
                "Run tensor programs natively, with 'veyxon vm <file.ve>', or build for WASI ('--target wasm32-wasip2').",
            );
            return;
        }
        match qualified.as_str() {
            "math.abs" => {
                let aty = arg_types.first().copied().unwrap_or(IrType::I32);
                let a = args[0];
                if aty == IrType::F32 {
                    self.needs_fabs_f32 = true;
                    let _ = writeln!(
                        out,
                        "  %v{} = call float @llvm.fabs.f32(float %v{})",
                        dest.0, a.0
                    );
                } else if aty == IrType::F64 {
                    self.needs_fabs = true;
                    let _ = writeln!(
                        out,
                        "  %v{} = call double @llvm.fabs.f64(double %v{})",
                        dest.0, a.0
                    );
                } else {
                    let ty = wasm_llvm_type_name(aty).unwrap_or("i32");
                    let min_lit = if aty == IrType::I64 {
                        "-9223372036854775808"
                    } else {
                        "-2147483648"
                    };
                    let is_min = self.fresh_tmp("amin");
                    let trap_bb = self.fresh_block("abs_trap");
                    let ok_bb = self.fresh_block("abs_ok");
                    let _ = writeln!(out, "  {} = icmp eq {} %v{}, {}", is_min, ty, a.0, min_lit);
                    let _ = writeln!(
                        out,
                        "  br i1 {}, label %{}, label %{}",
                        is_min, trap_bb, ok_bb
                    );
                    let _ = writeln!(out, "{}:", trap_bb);
                    self.emit_trap(out, 5, file, span, "Integer overflow in 'math.abs'.");
                    let _ = writeln!(out, "{}:", ok_bb);
                    let neg_b = self.fresh_tmp("aneg");
                    let neg_v = self.fresh_tmp("anv");
                    let _ = writeln!(out, "  {} = icmp slt {} %v{}, 0", neg_b, ty, a.0);
                    let _ = writeln!(out, "  {} = sub {} 0, %v{}", neg_v, ty, a.0);
                    let _ = writeln!(
                        out,
                        "  %v{} = select i1 {}, {} {}, {} %v{}",
                        dest.0, neg_b, ty, neg_v, ty, a.0
                    );
                }
            }
            "math.min" | "math.max" => {
                let is_min = qualified == "math.min";
                let aty = arg_types.first().copied().unwrap_or(IrType::I32);
                let (a, b) = (args[0], args[1]);
                if matches!(aty, IrType::F32 | IrType::F64) {
                    let ty = wasm_llvm_type_name(aty).unwrap();
                    let cond = self.fresh_tmp("mc");
                    let cmp = if is_min { "olt" } else { "ogt" };
                    let a_nan = self.fresh_tmp("an");
                    let b_nan = self.fresh_tmp("bn");
                    let _ = writeln!(out, "  {} = fcmp uno {} %v{}, 0.0", a_nan, ty, a.0);
                    let _ = writeln!(out, "  {} = fcmp uno {} %v{}, 0.0", b_nan, ty, b.0);
                    let _ = writeln!(out, "  {} = fcmp {} {} %v{}, %v{}", cond, cmp, ty, a.0, b.0);
                    let ab = self.fresh_tmp("mab");
                    let _ = writeln!(
                        out,
                        "  {} = select i1 {}, {} %v{}, {} %v{}",
                        ab, cond, ty, a.0, ty, b.0
                    );
                    let ba = self.fresh_tmp("mba");
                    let _ = writeln!(
                        out,
                        "  {} = select i1 {}, {} %v{}, {} {}",
                        ba, a_nan, ty, b.0, ty, ab
                    );
                    let _ = writeln!(
                        out,
                        "  %v{} = select i1 {}, {} %v{}, {} {}",
                        dest.0, b_nan, ty, a.0, ty, ba
                    );
                } else {
                    let ty = wasm_llvm_type_name(aty).unwrap_or("i32");
                    let cond = self.fresh_tmp("mc");
                    let cmp = if is_min { "slt" } else { "sgt" };
                    let _ = writeln!(out, "  {} = icmp {} {} %v{}, %v{}", cond, cmp, ty, a.0, b.0);
                    let _ = writeln!(
                        out,
                        "  %v{} = select i1 {}, {} %v{}, {} %v{}",
                        dest.0, cond, ty, a.0, ty, b.0
                    );
                }
            }
            "math.sqrt" => {
                self.needs_sqrt = true;
                let aty = arg_types.first().copied().unwrap_or(IrType::F64);
                let fv = match aty {
                    IrType::I32 | IrType::I64 => {
                        let f = self.fresh_tmp("sqf");
                        let ty = wasm_llvm_type_name(aty).unwrap();
                        let _ = writeln!(out, "  {} = sitofp {} %v{} to double", f, ty, args[0].0);
                        f
                    }
                    IrType::F32 => {
                        let f = self.fresh_tmp("sqf");
                        let _ = writeln!(out, "  {} = fpext float %v{} to double", f, args[0].0);
                        f
                    }
                    _ => format!("%v{}", args[0].0),
                };
                let bad = self.fresh_tmp("sqbad");
                let trap_bb = self.fresh_block("sqrt_trap");
                let ok_bb = self.fresh_block("sqrt_ok");
                let _ = writeln!(out, "  {} = fcmp ult double {}, 0.0", bad, fv);
                let _ = writeln!(out, "  br i1 {}, label %{}, label %{}", bad, trap_bb, ok_bb);
                let _ = writeln!(out, "{}:", trap_bb);
                self.emit_trap(
                    out,
                    5,
                    file,
                    span,
                    "Cannot take square root of negative or NaN number.",
                );
                let _ = writeln!(out, "{}:", ok_bb);
                let _ = writeln!(
                    out,
                    "  %v{} = call double @llvm.sqrt.f64(double {})",
                    dest.0, fv
                );
            }
            "math.pow" => {
                self.needs_pow = true;
                let aty = arg_types.first().copied().unwrap_or(IrType::F64);
                let widen = |out: &mut String, cg: &mut Self, ty: IrType, v: ValueId| -> String {
                    match ty {
                        IrType::I32 | IrType::I64 => {
                            let r = cg.fresh_tmp("pw");
                            let lty = wasm_llvm_type_name(ty).unwrap();
                            let _ = writeln!(out, "  {} = sitofp {} %v{} to double", r, lty, v.0);
                            r
                        }
                        IrType::F32 => {
                            let r = cg.fresh_tmp("pw");
                            let _ = writeln!(out, "  {} = fpext float %v{} to double", r, v.0);
                            r
                        }
                        _ => format!("%v{}", v.0),
                    }
                };
                let bty = arg_types.get(1).copied().unwrap_or(aty);
                let fa = widen(out, self, aty, args[0]);
                let fb = widen(out, self, bty, args[1]);
                let is_nan = self.fresh_tmp("pwnan");
                let trap_bb = self.fresh_block("pow_trap");
                let ok_bb = self.fresh_block("pow_ok");
                let _ = writeln!(
                    out,
                    "  %v{} = call double @veyxon_host_pow(double {}, double {})",
                    dest.0, fa, fb
                );
                let _ = writeln!(out, "  {} = fcmp uno double %v{}, 0.0", is_nan, dest.0);
                let _ = writeln!(
                    out,
                    "  br i1 {}, label %{}, label %{}",
                    is_nan, trap_bb, ok_bb
                );
                let _ = writeln!(out, "{}:", trap_bb);
                self.emit_trap(out, 5, file, span, "Invalid exponentiation in 'math.pow'.");
                let _ = writeln!(out, "{}:", ok_bb);
            }
            "time.now" => {
                self.needs_time_now = true;
                let _ = writeln!(out, "  %v{} = call double @veyxon_host_time_now()", dest.0);
            }
            "string.length" => {
                self.rt.str_char_len = true;
                let _ = writeln!(
                    out,
                    "  %v{} = call i32 @vy_str_char_len(ptr %v{})",
                    dest.0, args[0].0
                );
            }
            "string.upper" | "string.lower" | "string.trim" | "string.reverse" => {
                self.enable_alloc();
                let (web_fn, wasi_fn) = match qualified.as_str() {
                    "string.upper" => {
                        self.needs_str_upper = true;
                        ("@veyxon_host_str_upper", "@veyxon_host_str_upper_alloc")
                    }
                    "string.lower" => {
                        self.needs_str_lower = true;
                        ("@veyxon_host_str_lower", "@veyxon_host_str_lower_alloc")
                    }
                    "string.trim" => {
                        self.needs_str_trim = true;
                        ("@veyxon_host_str_trim", "@veyxon_host_str_trim_alloc")
                    }
                    _ => {
                        self.needs_str_reverse = true;
                        ("@veyxon_host_str_reverse", "@veyxon_host_str_reverse_alloc")
                    }
                };
                let (dp, len) = self.emit_str_ptr_len(out, args[0]);
                if self.target == WasmTarget::Wasm32Wasip2 {
                    let _ = writeln!(
                        out,
                        "  %v{} = call ptr {}(ptr {}, i32 {}, ptr @vy_alloc_str)",
                        dest.0, wasi_fn, dp, len
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "  %v{} = call ptr {}(ptr {}, i32 {})",
                        dest.0, web_fn, dp, len
                    );
                }
            }
            "string.replace" => {
                self.enable_alloc();
                self.needs_str_replace = true;
                let (sp, slen) = self.emit_str_ptr_len(out, args[0]);
                let (fp, flen) = self.emit_str_ptr_len(out, args[1]);
                let (tp, tlen) = self.emit_str_ptr_len(out, args[2]);
                if self.target == WasmTarget::Wasm32Wasip2 {
                    let _ = writeln!(
                        out,
                        "  %v{} = call ptr @veyxon_host_str_replace_alloc(ptr {}, i32 {}, ptr {}, i32 {}, ptr {}, i32 {}, ptr @vy_alloc_str)",
                        dest.0, sp, slen, fp, flen, tp, tlen
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "  %v{} = call ptr @veyxon_host_str_replace(ptr {}, i32 {}, ptr {}, i32 {}, ptr {}, i32 {})",
                        dest.0, sp, slen, fp, flen, tp, tlen
                    );
                }
            }
            "string.starts_with" => {
                self.rt.str_starts_with = true;
                let _ = writeln!(
                    out,
                    "  %v{} = call i1 @vy_str_starts_with(ptr %v{}, ptr %v{})",
                    dest.0, args[0].0, args[1].0
                );
            }
            "string.ends_with" => {
                self.rt.str_ends_with = true;
                let _ = writeln!(
                    out,
                    "  %v{} = call i1 @vy_str_ends_with(ptr %v{}, ptr %v{})",
                    dest.0, args[0].0, args[1].0
                );
            }
            "string.contains" => {
                self.rt.str_contains = true;
                let _ = writeln!(
                    out,
                    "  %v{} = call i1 @vy_str_contains(ptr %v{}, ptr %v{})",
                    dest.0, args[0].0, args[1].0
                );
            }
            "list.length" => {
                let lp = self.fresh_tmp("llp");
                let _ = writeln!(
                    out,
                    "  {} = getelementptr inbounds i8, ptr %v{}, i32 4",
                    lp, args[0].0
                );
                let _ = writeln!(out, "  %v{} = load i32, ptr {}", dest.0, lp);
            }
            "list.push" | "list.pop" | "list.remove" | "list.reverse" => {
                self.enable_list();
                if qualified == "list.reverse" {
                    self.rt.list_reverse = true;
                }
                let list_ty = arg_types
                    .first()
                    .copied()
                    .unwrap_or(IrType::List(IrElemType::I32));
                let IrType::List(et) = list_ty else {
                    return;
                };
                let es = elem_size(et);
                let is_str = elem_heap_desc(et);

                let target_ptr = if let Some(mvar) = mut_var {
                    let a0 = args[0];
                    if !args[1..].contains(&a0)
                        && block_temps.iter().any(|(id, _)| *id == a0)
                        && !released_temps.contains(&a0)
                    {
                        released_temps.insert(a0);
                        self.emit_release(out, list_ty, &format!("%v{}", a0.0));
                    }
                    let cur = self.fresh_tmp("lcur");
                    let uniq = self.fresh_tmp("luniq");
                    let _ = writeln!(out, "  {} = load ptr, ptr %var_{}", cur, mvar.0);
                    let _ = writeln!(
                        out,
                        "  {} = call ptr @vy_list_ensure_unique(ptr {}, i32 {}, i32 {})",
                        uniq, cur, es, is_str
                    );
                    let _ = writeln!(out, "  store ptr {}, ptr %var_{}", uniq, mvar.0);
                    uniq
                } else {
                    let uniq = self.fresh_tmp("luniq");
                    let _ = writeln!(
                        out,
                        "  {} = call ptr @vy_list_ensure_unique(ptr %v{}, i32 {}, i32 {})",
                        uniq, args[0].0, es, is_str
                    );
                    uniq
                };

                match qualified.as_str() {
                    "list.push" => {
                        let packed =
                            self.pack_i64(out, et.to_ir_type(), &format!("%v{}", args[1].0));
                        let _ = writeln!(
                            out,
                            "  call void @vy_list_push(ptr {}, i64 {}, i32 {}, i32 {})",
                            target_ptr, packed, es, is_str
                        );
                    }
                    "list.pop" => {
                        let (fp, fl) = self.string_const_ptr_len(file);
                        let raw = self.fresh_tmp("lpop");
                        let _ = writeln!(
                            out,
                            "  {} = call i64 @vy_list_pop(ptr {}, i32 {}, {}, i32 {}, i32 {}, i32 {})",
                            raw, target_ptr, es, fp, fl, span.line, span.column
                        );
                        self.unpack_i64(out, et.to_ir_type(), &raw, &format!("%v{}", dest.0));
                    }
                    "list.remove" => {
                        let (fp, fl) = self.string_const_ptr_len(file);
                        let raw = self.fresh_tmp("lrem");
                        let _ = writeln!(
                            out,
                            "  {} = call i64 @vy_list_remove(ptr {}, i32 %v{}, i32 {}, {}, i32 {}, i32 {}, i32 {})",
                            raw, target_ptr, args[1].0, es, fp, fl, span.line, span.column
                        );
                        self.unpack_i64(out, et.to_ir_type(), &raw, &format!("%v{}", dest.0));
                    }
                    "list.reverse" => {
                        let _ = writeln!(
                            out,
                            "  call void @vy_list_reverse(ptr {}, i32 {})",
                            target_ptr, es
                        );
                    }
                    _ => {}
                }
            }
            "list.contains" => {
                self.enable_list();
                self.rt.list_contains = true;
                self.rt.str_eq = true;
                let list_ty = arg_types
                    .first()
                    .copied()
                    .unwrap_or(IrType::List(IrElemType::I32));
                let IrType::List(et) = list_ty else {
                    return;
                };
                let packed = self.pack_i64(out, et.to_ir_type(), &format!("%v{}", args[1].0));
                let _ = writeln!(
                    out,
                    "  %v{} = call i1 @vy_list_contains(ptr %v{}, i64 {}, i32 {}, i32 {})",
                    dest.0,
                    args[0].0,
                    packed,
                    elem_size(et),
                    elem_kind(et)
                );
            }
            "map.new" => {
                self.enable_map();
                let _ = writeln!(out, "  %v{} = call ptr @vy_map_new()", dest.0);
            }
            "map.length" => {
                let lp = self.fresh_tmp("mlp");
                let _ = writeln!(
                    out,
                    "  {} = getelementptr inbounds i8, ptr %v{}, i32 4",
                    lp, args[0].0
                );
                let _ = writeln!(out, "  %v{} = load i32, ptr {}", dest.0, lp);
            }
            "map.get" | "map.contains" | "map.keys" | "map.values" => {
                self.enable_map();
                let map_ty = arg_types
                    .first()
                    .copied()
                    .unwrap_or(IrType::Map(IrMapKeyType::I32, IrElemType::I32));
                let IrType::Map(kt, vt) = map_ty else {
                    return;
                };
                let kk = map_key_kind(kt);
                let vk = elem_kind(vt);
                match qualified.as_str() {
                    "map.get" => {
                        let (fp, fl) = self.string_const_ptr_len(file);
                        let k_pk = self.pack_i64(out, kt.to_ir_type(), &format!("%v{}", args[1].0));
                        let raw = self.fresh_tmp("mg");
                        let _ = writeln!(
                            out,
                            "  {} = call i64 @vy_map_get(ptr %v{}, i64 {}, i32 {}, i32 {}, {}, i32 {}, i32 {}, i32 {})",
                            raw, args[0].0, k_pk, kk, vk, fp, fl, span.line, span.column
                        );
                        self.unpack_i64(out, vt.to_ir_type(), &raw, &format!("%v{}", dest.0));
                    }
                    "map.contains" => {
                        let k_pk = self.pack_i64(out, kt.to_ir_type(), &format!("%v{}", args[1].0));
                        let _ = writeln!(
                            out,
                            "  %v{} = call i1 @vy_map_contains(ptr %v{}, i64 {}, i32 {})",
                            dest.0, args[0].0, k_pk, kk
                        );
                    }
                    "map.keys" => {
                        let kes = elem_size(kt.to_elem_type());
                        let _ = writeln!(
                            out,
                            "  %v{} = call ptr @vy_map_collect_sorted(ptr %v{}, i32 {}, i32 {}, i32 0, i32 {})",
                            dest.0, args[0].0, kk, vk, kes
                        );
                    }
                    "map.values" => {
                        let ves = elem_size(vt);
                        let _ = writeln!(
                            out,
                            "  %v{} = call ptr @vy_map_collect_sorted(ptr %v{}, i32 {}, i32 {}, i32 1, i32 {})",
                            dest.0, args[0].0, kk, vk, ves
                        );
                    }
                    _ => {}
                }
            }
            "map.set" | "map.remove" => {
                self.enable_map();
                let map_ty = arg_types
                    .first()
                    .copied()
                    .unwrap_or(IrType::Map(IrMapKeyType::I32, IrElemType::I32));
                let IrType::Map(kt, vt) = map_ty else {
                    return;
                };
                let kk = map_key_kind(kt);
                let vk = elem_kind(vt);

                let target_ptr = if let Some(mvar) = mut_var {
                    let a0 = args[0];
                    if !args[1..].contains(&a0)
                        && block_temps.iter().any(|(id, _)| *id == a0)
                        && !released_temps.contains(&a0)
                    {
                        released_temps.insert(a0);
                        self.emit_release(out, map_ty, &format!("%v{}", a0.0));
                    }
                    let cur = self.fresh_tmp("mcur");
                    let uniq = self.fresh_tmp("muniq");
                    let _ = writeln!(out, "  {} = load ptr, ptr %var_{}", cur, mvar.0);
                    let _ = writeln!(
                        out,
                        "  {} = call ptr @vy_map_ensure_unique(ptr {}, i32 {}, i32 {})",
                        uniq, cur, kk, vk
                    );
                    let _ = writeln!(out, "  store ptr {}, ptr %var_{}", uniq, mvar.0);
                    uniq
                } else {
                    let uniq = self.fresh_tmp("muniq");
                    let _ = writeln!(
                        out,
                        "  {} = call ptr @vy_map_ensure_unique(ptr %v{}, i32 {}, i32 {})",
                        uniq, args[0].0, kk, vk
                    );
                    uniq
                };

                let k_pk = self.pack_i64(out, kt.to_ir_type(), &format!("%v{}", args[1].0));
                if qualified == "map.set" {
                    let v_pk = self.pack_i64(out, vt.to_ir_type(), &format!("%v{}", args[2].0));
                    let _ = writeln!(
                        out,
                        "  call void @vy_map_set(ptr {}, i64 {}, i64 {}, i32 {}, i32 {})",
                        target_ptr, k_pk, v_pk, kk, vk
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "  %v{} = call i1 @vy_map_remove(ptr {}, i64 {}, i32 {}, i32 {})",
                        dest.0, target_ptr, k_pk, kk, vk
                    );
                }
            }
            "tensor.zeros" | "tensor.ones" => {
                let dtype_code = match ret_ty {
                    IrType::Tensor(dt) => dt.code() as i32,
                    _ => {
                        self.err(
                            "WASM001",
                            file,
                            span,
                            format!("Tensor constructor '{}' lacks a Tensor<dtype> result type.", qualified),
                            "Annotate the tensor variable with Tensor<i32>, Tensor<f32>, or Tensor<f64>.",
                        );
                        return;
                    }
                };
                let ctx = self.tensor_err_args(file, span);
                let callee = if qualified == "tensor.zeros" {
                    "veyxon_wasi_tensor_zeros"
                } else {
                    "veyxon_wasi_tensor_ones"
                };
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @{}(i32 {}, ptr %v{}, {})",
                    dest.0, callee, dtype_code, args[0].0, ctx
                );
            }
            "tensor.full" => {
                let dtype_code = match ret_ty {
                    IrType::Tensor(dt) => dt.code() as i32,
                    _ => {
                        self.err(
                            "WASM001",
                            file,
                            span,
                            "Tensor constructor 'tensor.full' lacks a Tensor<dtype> result type.",
                            "Annotate the tensor variable with Tensor<i32>, Tensor<f32>, or Tensor<f64>.",
                        );
                        return;
                    }
                };
                let (value_dtype, value_bits) =
                    match arg_types.get(1).copied().unwrap_or(IrType::Unit) {
                        IrType::I32 => {
                            let bits = self.fresh_tmp("fullbits");
                            let _ = writeln!(out, "  {} = zext i32 %v{} to i64", bits, args[1].0);
                            (0, bits)
                        }
                        IrType::F64 => {
                            let bits = self.fresh_tmp("fullbits");
                            let _ =
                                writeln!(out, "  {} = bitcast double %v{} to i64", bits, args[1].0);
                            (2, bits)
                        }
                        _ => {
                            self.err(
                                "WASM001",
                                file,
                                span,
                                "tensor.full fill value must be i32 or f64.",
                                "Pass an integer or f64 fill value.",
                            );
                            return;
                        }
                    };
                let ctx = self.tensor_err_args(file, span);
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_wasi_tensor_full(i32 {}, ptr %v{}, i32 {}, i64 {}, {})",
                    dest.0, dtype_code, args[0].0, value_dtype, value_bits, ctx
                );
            }
            "tensor.from_list" => {
                let dtype_code = match ret_ty {
                    IrType::Tensor(dt) => dt.code() as i32,
                    _ => {
                        self.err(
                            "WASM001",
                            file,
                            span,
                            "Tensor constructor 'tensor.from_list' lacks a Tensor<dtype> result type.",
                            "Annotate the tensor variable with Tensor<i32>, Tensor<f32>, or Tensor<f64>.",
                        );
                        return;
                    }
                };
                let data_kind = match arg_types.first().copied() {
                    Some(IrType::List(IrElemType::I32)) => 0,
                    Some(IrType::List(IrElemType::F64)) => 1,
                    _ => {
                        self.err(
                            "WASM001",
                            file,
                            span,
                            "tensor.from_list data must be List<i32> or List<f64>.",
                            "Pass a homogeneous integer or f64 list for tensor data.",
                        );
                        return;
                    }
                };
                let ctx = self.tensor_err_args(file, span);
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_wasi_tensor_from_list(i32 {}, ptr %v{}, i32 {}, ptr %v{}, {})",
                    dest.0, dtype_code, args[0].0, data_kind, args[1].0, ctx
                );
            }
            "tensor.to_f32" | "tensor.to_f64" => {
                let ctx = self.tensor_err_args(file, span);
                let callee = if qualified == "tensor.to_f32" {
                    "veyxon_wasi_tensor_to_f32"
                } else {
                    "veyxon_wasi_tensor_to_f64"
                };
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @{}(ptr %v{}, {})",
                    dest.0, callee, args[0].0, ctx
                );
            }
            "tensor.add" | "tensor.sub" | "tensor.mul" | "tensor.div" | "tensor.matmul" => {
                let ctx = self.tensor_err_args(file, span);
                let callee = match qualified.as_str() {
                    "tensor.add" => "veyxon_wasi_tensor_add",
                    "tensor.sub" => "veyxon_wasi_tensor_sub",
                    "tensor.mul" => "veyxon_wasi_tensor_mul",
                    "tensor.div" => "veyxon_wasi_tensor_div",
                    _ => "veyxon_wasi_tensor_matmul",
                };
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @{}(ptr %v{}, ptr %v{}, {})",
                    dest.0, callee, args[0].0, args[1].0, ctx
                );
            }
            "tensor.reshape" => {
                let ctx = self.tensor_err_args(file, span);
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_wasi_tensor_reshape(ptr %v{}, ptr %v{}, {})",
                    dest.0, args[0].0, args[1].0, ctx
                );
            }
            "tensor.sum" => {
                let ctx = self.tensor_err_args(file, span);
                let raw = self.fresh_tmp("tsum");
                let _ = writeln!(
                    out,
                    "  {} = call i64 @veyxon_wasi_tensor_sum(ptr %v{}, {})",
                    raw, args[0].0, ctx
                );
                self.emit_tensor_scalar_unpack(out, ret_ty, dest, &raw, file, span);
            }
            "tensor.shape" => {
                self.enable_list();
                let ctx = self.tensor_err_args(file, span);
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_wasi_tensor_shape(ptr %v{}, {})",
                    dest.0, args[0].0, ctx
                );
            }
            "tensor.rank" | "tensor.numel" => {
                let ctx = self.tensor_err_args(file, span);
                let callee = if qualified == "tensor.rank" {
                    "veyxon_wasi_tensor_rank"
                } else {
                    "veyxon_wasi_tensor_numel"
                };
                let _ = writeln!(
                    out,
                    "  %v{} = call i32 @{}(ptr %v{}, {})",
                    dest.0, callee, args[0].0, ctx
                );
            }
            "tensor.dtype" => {
                self.enable_alloc();
                self.rt.str_rc = true;
                let ctx = self.tensor_err_args(file, span);
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_wasi_tensor_dtype_alloc(ptr %v{}, ptr @vy_alloc_str, {})",
                    dest.0, args[0].0, ctx
                );
            }
            "tensor.at" => {
                let ctx = self.tensor_err_args(file, span);
                let raw = self.fresh_tmp("tat");
                let _ = writeln!(
                    out,
                    "  {} = call i64 @veyxon_wasi_tensor_at(ptr %v{}, ptr %v{}, {})",
                    raw, args[0].0, args[1].0, ctx
                );
                self.emit_tensor_scalar_unpack(out, ret_ty, dest, &raw, file, span);
            }
            "fs.read_text" | "fs.write_text" | "fs.exists" | "fs.size" | "fs.list_dir"
            | "env.exists" | "env.get" => {
                if self.target != WasmTarget::Wasm32Wasip2 {
                    self.err(
                        "WASM001",
                        file,
                        span,
                        format!(
                            "Standard library function '{}' requires WASI capabilities (--target wasm32-wasip2) and is not supported on wasm32-web.",
                            qualified
                        ),
                        "Build with '--target wasm32-wasip2' and run with explicit Wasmtime --dir / --env permissions.",
                    );
                    return;
                }
                let lp0 = self.fresh_tmp("wlp0");
                let len0 = self.fresh_tmp("wlen0");
                let dp0 = self.fresh_tmp("wdp0");
                let _ = writeln!(
                    out,
                    "  {} = getelementptr inbounds i8, ptr %v{}, i32 4",
                    lp0, args[0].0
                );
                let _ = writeln!(out, "  {} = load i32, ptr {}", len0, lp0);
                let _ = writeln!(
                    out,
                    "  {} = getelementptr inbounds i8, ptr %v{}, i32 8",
                    dp0, args[0].0
                );
                match qualified.as_str() {
                    "fs.read_text" => {
                        self.enable_alloc();
                        self.rt.str_rc = true;
                        self.needs_fs_read_text = true;
                        let _ = writeln!(
                            out,
                            "  %v{} = call ptr @veyxon_wasi_fs_read_text(ptr {}, i32 {}, ptr @vy_alloc_str)",
                            dest.0, dp0, len0
                        );
                    }
                    "fs.write_text" => {
                        self.needs_fs_write_text = true;
                        let lp1 = self.fresh_tmp("wlp1");
                        let len1 = self.fresh_tmp("wlen1");
                        let dp1 = self.fresh_tmp("wdp1");
                        let _ = writeln!(
                            out,
                            "  {} = getelementptr inbounds i8, ptr %v{}, i32 4",
                            lp1, args[1].0
                        );
                        let _ = writeln!(out, "  {} = load i32, ptr {}", len1, lp1);
                        let _ = writeln!(
                            out,
                            "  {} = getelementptr inbounds i8, ptr %v{}, i32 8",
                            dp1, args[1].0
                        );
                        let _ = writeln!(
                            out,
                            "  call void @veyxon_wasi_fs_write_text(ptr {}, i32 {}, ptr {}, i32 {})",
                            dp0, len0, dp1, len1
                        );
                    }
                    "fs.exists" => {
                        self.needs_fs_exists = true;
                        let raw = self.fresh_tmp("fex");
                        let _ = writeln!(
                            out,
                            "  {} = call i32 @veyxon_wasi_fs_exists(ptr {}, i32 {})",
                            raw, dp0, len0
                        );
                        let _ = writeln!(out, "  %v{} = icmp ne i32 {}, 0", dest.0, raw);
                    }
                    "fs.size" => {
                        self.needs_fs_size = true;
                        let _ = writeln!(
                            out,
                            "  %v{} = call i32 @veyxon_wasi_fs_size(ptr {}, i32 {})",
                            dest.0, dp0, len0
                        );
                    }
                    "fs.list_dir" => {
                        self.enable_list();
                        self.rt.str_rc = true;
                        self.needs_fs_list_dir = true;
                        let _ = writeln!(
                            out,
                            "  %v{} = call ptr @veyxon_wasi_fs_list_dir(ptr {}, i32 {}, ptr @vy_alloc_str)",
                            dest.0, dp0, len0
                        );
                    }
                    "env.exists" => {
                        self.needs_env_exists = true;
                        let raw = self.fresh_tmp("eex");
                        let _ = writeln!(
                            out,
                            "  {} = call i32 @veyxon_wasi_env_exists(ptr {}, i32 {})",
                            raw, dp0, len0
                        );
                        let _ = writeln!(out, "  %v{} = icmp ne i32 {}, 0", dest.0, raw);
                    }
                    "env.get" => {
                        self.enable_alloc();
                        self.rt.str_rc = true;
                        self.needs_env_get = true;
                        let _ = writeln!(
                            out,
                            "  %v{} = call ptr @veyxon_wasi_env_get(ptr {}, i32 {}, ptr @vy_alloc_str)",
                            dest.0, dp0, len0
                        );
                    }
                    _ => {}
                }
            }
            _ => {
                self.err(
                    "WASM001",
                    file,
                    span,
                    format!(
                        "Standard library call '{}' is not supported in WebAssembly.",
                        qualified
                    ),
                    "Use math, string, time, list, or map modules, or run with 'veyxon <file.ve>'.",
                );
                let _ = ret_ty;
            }
        }
    }

    fn emit_const(&mut self, out: &mut String, dest: ValueId, value: &IrConst) {
        match value {
            IrConst::I32(n) => {
                let _ = writeln!(out, "  %v{} = add i32 0, {}", dest.0, n);
            }
            IrConst::I64(n) => {
                let _ = writeln!(out, "  %v{} = add i64 0, {}", dest.0, n);
            }
            IrConst::F32(n) => {
                let bits = n.to_bits() as i32;
                let _ = writeln!(out, "  %v{} = bitcast i32 {} to float", dest.0, bits);
            }
            IrConst::F64(n) => {
                let bits = n.to_bits() as i64;
                let _ = writeln!(out, "  %v{} = bitcast i64 {} to double", dest.0, bits);
            }
            IrConst::Bool(b) => {
                let _ = writeln!(
                    out,
                    "  %v{} = add i1 false, {}",
                    dest.0,
                    if *b { 1 } else { 0 }
                );
            }
            IrConst::String(s) => {
                if s.is_empty() {
                    let _ = writeln!(
                        out,
                        "  %v{} = getelementptr i8, ptr @.str_obj_empty, i32 0",
                        dest.0
                    );
                } else {
                    let idx = self.intern_string(s);
                    let _ = writeln!(
                        out,
                        "  %v{} = getelementptr i8, ptr @.str_obj.{}, i32 0",
                        dest.0, idx
                    );
                }
            }
            IrConst::Unit => {}
        }
    }

    fn emit_unary(
        &mut self,
        out: &mut String,
        file: &str,
        span: Span,
        dest: ValueId,
        op: IrUnaryOp,
        operand: ValueId,
        ty: IrType,
    ) {
        match (op, ty) {
            (IrUnaryOp::Neg, IrType::I32) => {
                let is_min = self.fresh_tmp("ismin");
                let trap_bb = self.fresh_block("neg_trap");
                let ok_bb = self.fresh_block("neg_ok");
                let _ = writeln!(
                    out,
                    "  {} = icmp eq i32 %v{}, -2147483648",
                    is_min, operand.0
                );
                let _ = writeln!(
                    out,
                    "  br i1 {}, label %{}, label %{}",
                    is_min, trap_bb, ok_bb
                );
                let _ = writeln!(out, "{}:", trap_bb);
                self.emit_trap(out, 5, file, span, "Integer overflow in unary negation.");
                let _ = writeln!(out, "{}:", ok_bb);
                let _ = writeln!(out, "  %v{} = sub i32 0, %v{}", dest.0, operand.0);
            }
            (IrUnaryOp::Neg, IrType::I64) => {
                let is_min = self.fresh_tmp("ismin");
                let trap_bb = self.fresh_block("neg_trap");
                let ok_bb = self.fresh_block("neg_ok");
                let _ = writeln!(
                    out,
                    "  {} = icmp eq i64 %v{}, -9223372036854775808",
                    is_min, operand.0
                );
                let _ = writeln!(
                    out,
                    "  br i1 {}, label %{}, label %{}",
                    is_min, trap_bb, ok_bb
                );
                let _ = writeln!(out, "{}:", trap_bb);
                self.emit_trap(out, 5, file, span, "Integer overflow in unary negation.");
                let _ = writeln!(out, "{}:", ok_bb);
                let _ = writeln!(out, "  %v{} = sub i64 0, %v{}", dest.0, operand.0);
            }
            (IrUnaryOp::Neg, IrType::F32) => {
                let _ = writeln!(out, "  %v{} = fneg float %v{}", dest.0, operand.0);
            }
            (IrUnaryOp::Neg, IrType::F64) => {
                let _ = writeln!(out, "  %v{} = fneg double %v{}", dest.0, operand.0);
            }
            (IrUnaryOp::Not, IrType::Bool) => {
                let _ = writeln!(out, "  %v{} = xor i1 %v{}, true", dest.0, operand.0);
            }
            _ => {
                self.err(
                    "WASM001",
                    file,
                    span,
                    format!("Unsupported unary operator '{}' on type '{}'.", op, ty),
                    "Check expression types.",
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_binary(
        &mut self,
        out: &mut String,
        file: &str,
        span: Span,
        dest: ValueId,
        op: IrBinOp,
        left: ValueId,
        right: ValueId,
        ty: IrType,
    ) {
        match (ty, op) {
            (IrType::I32 | IrType::I64, IrBinOp::Add | IrBinOp::Sub | IrBinOp::Mul) => {
                let ty = wasm_llvm_type_name(ty).unwrap();
                let is64 = ty == "i64";
                let intr = match op {
                    IrBinOp::Add => {
                        if is64 {
                            self.needs_sadd_ovf_i64 = true;
                        } else {
                            self.needs_sadd_ovf = true;
                        }
                        if is64 {
                            "@llvm.sadd.with.overflow.i64"
                        } else {
                            "@llvm.sadd.with.overflow.i32"
                        }
                    }
                    IrBinOp::Sub => {
                        if is64 {
                            self.needs_ssub_ovf_i64 = true;
                        } else {
                            self.needs_ssub_ovf = true;
                        }
                        if is64 {
                            "@llvm.ssub.with.overflow.i64"
                        } else {
                            "@llvm.ssub.with.overflow.i32"
                        }
                    }
                    IrBinOp::Mul => {
                        if is64 {
                            self.needs_smul_ovf_i64 = true;
                        } else {
                            self.needs_smul_ovf = true;
                        }
                        if is64 {
                            "@llvm.smul.with.overflow.i64"
                        } else {
                            "@llvm.smul.with.overflow.i32"
                        }
                    }
                    _ => unreachable!(),
                };
                let tup = self.fresh_tmp("ovft");
                let val = self.fresh_tmp("ovfv");
                let flag = self.fresh_tmp("ovff");
                let trap_bb = self.fresh_block("ovf_trap");
                let ok_bb = self.fresh_block("ovf_ok");
                let _ = writeln!(
                    out,
                    "  {} = call {{ {}, i1 }} {}({} %v{}, {} %v{})",
                    tup, ty, intr, ty, left.0, ty, right.0
                );
                let _ = writeln!(out, "  {} = extractvalue {{ {}, i1 }} {}, 0", val, ty, tup);
                let _ = writeln!(out, "  {} = extractvalue {{ {}, i1 }} {}, 1", flag, ty, tup);
                let _ = writeln!(
                    out,
                    "  br i1 {}, label %{}, label %{}",
                    flag, trap_bb, ok_bb
                );
                let _ = writeln!(out, "{}:", trap_bb);
                self.emit_trap(
                    out,
                    5,
                    file,
                    span,
                    &format!("Integer overflow in '{}' operation.", op),
                );
                let _ = writeln!(out, "{}:", ok_bb);
                let _ = writeln!(out, "  %v{} = add {} 0, {}", dest.0, ty, val);
            }
            (IrType::I32 | IrType::I64, IrBinOp::Div | IrBinOp::Mod) => {
                let ty = wasm_llvm_type_name(ty).unwrap();
                let min_lit = if ty == "i64" {
                    "-9223372036854775808"
                } else {
                    "-2147483648"
                };
                let is_mod = op == IrBinOp::Mod;
                let z_cmp = self.fresh_tmp("izero");
                let z_trap = self.fresh_block("idivz_trap");
                let z_ok = self.fresh_block("idivz_ok");
                let min_cmp = self.fresh_tmp("imin");
                let neg1_cmp = self.fresh_tmp("ineg1");
                let both_cmp = self.fresh_tmp("idivovf");
                let o_trap = self.fresh_block("idivovf_trap");
                let ok_bb = self.fresh_block("idiv_ok");

                let _ = writeln!(out, "  {} = icmp eq {} %v{}, 0", z_cmp, ty, right.0);
                let _ = writeln!(out, "  br i1 {}, label %{}, label %{}", z_cmp, z_trap, z_ok);
                let _ = writeln!(out, "{}:", z_trap);
                self.emit_trap(
                    out,
                    6,
                    file,
                    span,
                    if is_mod {
                        "Remainder by zero."
                    } else {
                        "Division by zero."
                    },
                );
                let _ = writeln!(out, "{}:", z_ok);
                let _ = writeln!(
                    out,
                    "  {} = icmp eq {} %v{}, {}",
                    min_cmp, ty, left.0, min_lit
                );
                let _ = writeln!(out, "  {} = icmp eq {} %v{}, -1", neg1_cmp, ty, right.0);
                let _ = writeln!(out, "  {} = and i1 {}, {}", both_cmp, min_cmp, neg1_cmp);
                let _ = writeln!(
                    out,
                    "  br i1 {}, label %{}, label %{}",
                    both_cmp, o_trap, ok_bb
                );
                let _ = writeln!(out, "{}:", o_trap);
                self.emit_trap(
                    out,
                    5,
                    file,
                    span,
                    if is_mod {
                        "Integer overflow in remainder operation."
                    } else {
                        "Integer overflow in division operation."
                    },
                );
                let _ = writeln!(out, "{}:", ok_bb);
                let llvm_op = if is_mod { "srem" } else { "sdiv" };
                let _ = writeln!(
                    out,
                    "  %v{} = {} {} %v{}, %v{}",
                    dest.0, llvm_op, ty, left.0, right.0
                );
            }
            (IrType::I32 | IrType::I64, op) => {
                let ty = wasm_llvm_type_name(ty).unwrap();
                let pred = match op {
                    IrBinOp::Eq => "eq",
                    IrBinOp::NotEq => "ne",
                    IrBinOp::Lt => "slt",
                    IrBinOp::LtEq => "sle",
                    IrBinOp::Gt => "sgt",
                    IrBinOp::GtEq => "sge",
                    _ => unreachable!(),
                };
                let _ = writeln!(
                    out,
                    "  %v{} = icmp {} {} %v{}, %v{}",
                    dest.0, pred, ty, left.0, right.0
                );
            }
            (IrType::F32 | IrType::F64, IrBinOp::Add | IrBinOp::Sub | IrBinOp::Mul) => {
                let ty = wasm_llvm_type_name(ty).unwrap();
                let llvm_op = match op {
                    IrBinOp::Add => "fadd",
                    IrBinOp::Sub => "fsub",
                    IrBinOp::Mul => "fmul",
                    _ => unreachable!(),
                };
                let _ = writeln!(
                    out,
                    "  %v{} = {} {} %v{}, %v{}",
                    dest.0, llvm_op, ty, left.0, right.0
                );
            }
            (IrType::F32 | IrType::F64, IrBinOp::Div | IrBinOp::Mod) => {
                let ty = wasm_llvm_type_name(ty).unwrap();
                let zero_lit = if ty == "float" {
                    "0x00000000"
                } else {
                    "0x0000000000000000"
                };
                let is_mod = op == IrBinOp::Mod;
                let z_cmp = self.fresh_tmp("fzero");
                let z_trap = self.fresh_block("fdivz_trap");
                let ok_bb = self.fresh_block("fdiv_ok");
                let _ = writeln!(
                    out,
                    "  {} = fcmp oeq {} %v{}, {}",
                    z_cmp, ty, right.0, zero_lit
                );
                let _ = writeln!(
                    out,
                    "  br i1 {}, label %{}, label %{}",
                    z_cmp, z_trap, ok_bb
                );
                let _ = writeln!(out, "{}:", z_trap);
                self.emit_trap(
                    out,
                    6,
                    file,
                    span,
                    if is_mod {
                        "Remainder by zero."
                    } else {
                        "Division by zero."
                    },
                );
                let _ = writeln!(out, "{}:", ok_bb);
                if is_mod {
                    self.needs_fmod = true;
                    if ty == "float" {
                        let lw = self.fresh_tmp("fmodlw");
                        let rw = self.fresh_tmp("fmodrw");
                        let res = self.fresh_tmp("fmodres");
                        let _ = writeln!(out, "  {} = fpext float %v{} to double", lw, left.0);
                        let _ = writeln!(out, "  {} = fpext float %v{} to double", rw, right.0);
                        let _ = writeln!(
                            out,
                            "  {} = call double @veyxon_host_fmod(double {}, double {})",
                            res, lw, rw
                        );
                        let _ = writeln!(out, "  %v{} = fptrunc double {} to float", dest.0, res);
                    } else {
                        let _ = writeln!(
                            out,
                            "  %v{} = call double @veyxon_host_fmod(double %v{}, double %v{})",
                            dest.0, left.0, right.0
                        );
                    }
                } else {
                    let _ = writeln!(
                        out,
                        "  %v{} = fdiv {} %v{}, %v{}",
                        dest.0, ty, left.0, right.0
                    );
                }
            }
            (IrType::F32 | IrType::F64, op) => {
                let ty = wasm_llvm_type_name(ty).unwrap();
                let pred = match op {
                    IrBinOp::Eq => "oeq",
                    IrBinOp::NotEq => "une",
                    IrBinOp::Lt => "olt",
                    IrBinOp::LtEq => "ole",
                    IrBinOp::Gt => "ogt",
                    IrBinOp::GtEq => "oge",
                    _ => unreachable!(),
                };
                let _ = writeln!(
                    out,
                    "  %v{} = fcmp {} {} %v{}, %v{}",
                    dest.0, pred, ty, left.0, right.0
                );
            }
            (IrType::List(_) | IrType::Map(_, _), IrBinOp::Eq | IrBinOp::NotEq) => {
                self.err(
                    "WASM001",
                    file,
                    span,
                    format!(
                        "Equality on '{}' is not supported in WebAssembly backend.",
                        ty
                    ),
                    "Compare elements individually or execute with the interpreter/VM/native.",
                );
                let _ = writeln!(out, "  %v{} = add i1 false, 0", dest.0);
            }
            (IrType::Bool, IrBinOp::Eq | IrBinOp::NotEq) => {
                let pred = if op == IrBinOp::Eq { "eq" } else { "ne" };
                let _ = writeln!(
                    out,
                    "  %v{} = icmp {} i1 %v{}, %v{}",
                    dest.0, pred, left.0, right.0
                );
            }
            (IrType::String, IrBinOp::Add) => {
                self.enable_alloc();
                self.rt.memcpy = true;
                self.rt.str_concat = true;
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @vy_str_concat(ptr %v{}, ptr %v{})",
                    dest.0, left.0, right.0
                );
            }
            (IrType::String, IrBinOp::Eq | IrBinOp::NotEq) => {
                self.rt.str_eq = true;
                let eq = self.fresh_tmp("wseq");
                let _ = writeln!(
                    out,
                    "  {} = call i1 @vy_str_eq(ptr %v{}, ptr %v{})",
                    eq, left.0, right.0
                );
                if op == IrBinOp::Eq {
                    let _ = writeln!(out, "  %v{} = add i1 false, {}", dest.0, eq);
                } else {
                    let _ = writeln!(out, "  %v{} = xor i1 {}, true", dest.0, eq);
                }
            }
            _ => {
                self.err(
                    "WASM001",
                    file,
                    span,
                    format!(
                        "Unsupported binary operation '{}' on '{}' in M8.1 WebAssembly backend.",
                        op, ty
                    ),
                    "Check operand types.",
                );
            }
        }
    }

    fn emit_interpolate(
        &mut self,
        out: &mut String,
        val_types: &HashMap<ValueId, IrType>,
        dest: ValueId,
        parts: &[IrInterpPart],
        file: &str,
        span: Span,
    ) {
        self.enable_alloc();
        self.rt.memcpy = true;

        let mut resolved_parts: Vec<(String, String)> = Vec::with_capacity(parts.len());
        let mut temp_str_objects: Vec<String> = Vec::new();
        let mut total_reg = self.fresh_tmp("itot");
        let _ = writeln!(out, "  {} = add i32 0, 0", total_reg);
        let mut num_slot_idx = 0usize;

        for p in parts {
            let (part_ptr, part_len) = match p {
                IrInterpPart::Text(lit) => {
                    if lit.is_empty() {
                        continue;
                    }
                    let (ptr_s, len) = self.string_const_ptr_len(lit);
                    (ptr_s, format!("{}", len))
                }
                IrInterpPart::Value(vid) => {
                    let ty = val_types.get(vid).copied().unwrap_or(IrType::Unit);
                    match ty {
                        IrType::String => {
                            let lp = self.fresh_tmp("iplp");
                            let l = self.fresh_tmp("ipl");
                            let dp = self.fresh_tmp("ipd");
                            let _ = writeln!(
                                out,
                                "  {} = getelementptr inbounds i8, ptr %v{}, i32 4",
                                lp, vid.0
                            );
                            let _ = writeln!(out, "  {} = load i32, ptr {}", l, lp);
                            let _ = writeln!(
                                out,
                                "  {} = getelementptr inbounds i8, ptr %v{}, i32 8",
                                dp, vid.0
                            );
                            (format!("ptr {}", dp), l)
                        }
                        IrType::Bool => {
                            self.needs_bool_strs = true;
                            let l = self.fresh_tmp("ipbl");
                            let dp = self.fresh_tmp("ipbd");
                            let _ = writeln!(out, "  {} = select i1 %v{}, i32 4, i32 5", l, vid.0);
                            let _ = writeln!(
                                out,
                                "  {} = select i1 %v{}, ptr @.str_bool_true, ptr @.str_bool_false",
                                dp, vid.0
                            );
                            (format!("ptr {}", dp), l)
                        }
                        IrType::I32 => {
                            let slot = format!("%interp_buf_{}", num_slot_idx);
                            num_slot_idx += 1;
                            let l = self.fresh_tmp("ipil");
                            let _ = writeln!(
                                out,
                                "  {} = call i32 @veyxon_host_fmt_i32(i32 %v{}, ptr {}, i32 512)",
                                l, vid.0, slot
                            );
                            (format!("ptr {}", slot), l)
                        }
                        IrType::I64 => {
                            let slot = format!("%interp_buf_{}", num_slot_idx);
                            num_slot_idx += 1;
                            let l = self.fresh_tmp("ipil");
                            let _ = writeln!(
                                out,
                                "  {} = call i32 @veyxon_host_fmt_i64(i64 %v{}, ptr {}, i32 512)",
                                l, vid.0, slot
                            );
                            (format!("ptr {}", slot), l)
                        }
                        IrType::F32 => {
                            let slot = format!("%interp_buf_{}", num_slot_idx);
                            num_slot_idx += 1;
                            let l = self.fresh_tmp("ipfl");
                            let _ = writeln!(
                                out,
                                "  {} = call i32 @veyxon_host_fmt_f32(float %v{}, ptr {}, i32 512)",
                                l, vid.0, slot
                            );
                            (format!("ptr {}", slot), l)
                        }
                        IrType::F64 => {
                            let slot = format!("%interp_buf_{}", num_slot_idx);
                            num_slot_idx += 1;
                            let l = self.fresh_tmp("ipfl");
                            let _ = writeln!(
                                out,
                                "  {} = call i32 @veyxon_host_fmt_f64(double %v{}, ptr {}, i32 512)",
                                l, vid.0, slot
                            );
                            (format!("ptr {}", slot), l)
                        }
                        IrType::Unit => {
                            self.needs_unit_str = true;
                            ("ptr @.str_unit".to_string(), "2".to_string())
                        }
                        IrType::Tensor(_) => {
                            if self.target == WasmTarget::Wasm32Wasip2 {
                                self.enable_alloc();
                                self.rt.str_rc = true;
                                let obj = self.fresh_tmp("iptobj");
                                let lenp = self.fresh_tmp("iptlp");
                                let len = self.fresh_tmp("iptlen");
                                let dp = self.fresh_tmp("iptdp");
                                let _ = writeln!(
                                    out,
                                    "  {} = call ptr @veyxon_wasi_tensor_to_string(ptr %v{}, ptr @vy_alloc_str)",
                                    obj, vid.0
                                );
                                let _ = writeln!(
                                    out,
                                    "  {} = getelementptr inbounds i8, ptr {}, i32 4",
                                    lenp, obj
                                );
                                let _ = writeln!(out, "  {} = load i32, ptr {}", len, lenp);
                                let _ = writeln!(
                                    out,
                                    "  {} = getelementptr inbounds i8, ptr {}, i32 8",
                                    dp, obj
                                );
                                temp_str_objects.push(obj);
                                (format!("ptr {}", dp), len)
                            } else {
                                self.err(
                                    "WASM001",
                                    file,
                                    span,
                                    "Cannot interpolate Tensor values in browser WebAssembly builds (wasm32-web).",
                                    "Run tensor programs natively, with 'veyxon vm <file.ve>', or build for WASI ('--target wasm32-wasip2').",
                                );
                                continue;
                            }
                        }
                        other => {
                            self.err(
                                "WASM001",
                                file,
                                span,
                                format!("Cannot interpolate value of type '{}' in M8.1 WebAssembly backend.", other),
                                "Interpolate primitives (i32, i64, f32, f64, Bool) or Strings cleanly.",
                            );
                            continue;
                        }
                    }
                }
            };
            let tot_pair = self.fresh_tmp("itpair");
            let next_tot = self.fresh_tmp("itot");
            let tot_ovf = self.fresh_tmp("itovf");
            let ovf_trap = self.fresh_block("itot_trap");
            let ovf_ok = self.fresh_block("itot_ok");
            let _ = writeln!(
                out,
                "  {} = call {{ i32, i1 }} @llvm.uadd.with.overflow.i32(i32 {}, i32 {})",
                tot_pair, total_reg, part_len
            );
            let _ = writeln!(
                out,
                "  {} = extractvalue {{ i32, i1 }} {}, 0",
                next_tot, tot_pair
            );
            let _ = writeln!(
                out,
                "  {} = extractvalue {{ i32, i1 }} {}, 1",
                tot_ovf, tot_pair
            );
            let _ = writeln!(
                out,
                "  br i1 {}, label %{}, label %{}",
                tot_ovf, ovf_trap, ovf_ok
            );
            let _ = writeln!(out, "{}:", ovf_trap);
            self.emit_trap(
                out,
                5,
                file,
                span,
                "Interpolated string length exceeds 32-bit memory limit.",
            );
            let _ = writeln!(out, "{}:", ovf_ok);
            total_reg = next_tot;
            resolved_parts.push((part_ptr, part_len));
        }

        let is_empty = self.fresh_tmp("iemp");
        let empty_bb = self.fresh_block("interp_empty");
        let build_bb = self.fresh_block("interp_build");
        let done_bb = self.fresh_block("interp_done");
        let _ = writeln!(out, "  {} = icmp eq i32 {}, 0", is_empty, total_reg);
        let _ = writeln!(
            out,
            "  br i1 {}, label %{}, label %{}",
            is_empty, empty_bb, build_bb
        );
        let _ = writeln!(out, "{}:", empty_bb);
        let _ = writeln!(out, "  br label %{}", done_bb);
        let _ = writeln!(out, "{}:", build_bb);

        let obj = self.fresh_tmp("iobj");
        let data_ptr = self.fresh_tmp("idat");
        let _ = writeln!(out, "  {} = call ptr @vy_alloc_str(i32 {})", obj, total_reg);
        let _ = writeln!(
            out,
            "  {} = getelementptr inbounds i8, ptr {}, i32 8",
            data_ptr, obj
        );

        let mut off_reg = self.fresh_tmp("ioff");
        let _ = writeln!(out, "  {} = add i32 0, 0", off_reg);
        for (src_ptr, len_str) in resolved_parts {
            let dst_slice = self.fresh_tmp("idst");
            let next_off = self.fresh_tmp("ioff");
            let _ = writeln!(
                out,
                "  {} = getelementptr inbounds i8, ptr {}, i32 {}",
                dst_slice, data_ptr, off_reg
            );
            let _ = writeln!(
                out,
                "  call void @vy_memcpy(ptr {}, {}, i32 {})",
                dst_slice, src_ptr, len_str
            );
            let _ = writeln!(out, "  {} = add i32 {}, {}", next_off, off_reg, len_str);
            off_reg = next_off;
        }
        for obj in &temp_str_objects {
            let _ = writeln!(out, "  call void @vy_str_release(ptr {})", obj);
        }
        let _ = writeln!(out, "  br label %{}", done_bb);
        let _ = writeln!(out, "{}:", done_bb);
        let _ = writeln!(
            out,
            "  %v{} = phi ptr [ @.str_obj_empty, %{} ], [ {}, %{} ]",
            dest.0, empty_bb, obj, build_bb
        );
    }

    fn emit_trap(&mut self, out: &mut String, code: u32, file: &str, span: Span, msg: &str) {
        let (f_ptr, f_len) = self.string_const_ptr_len(file);
        let (m_ptr, m_len) = self.string_const_ptr_len(msg);
        let _ = writeln!(
            out,
            "  call void @veyxon_host_trap(i32 {}, {}, i32 {}, i32 {}, i32 {}, {}, i32 {})",
            code, f_ptr, f_len, span.line, span.column, m_ptr, m_len
        );
        let _ = writeln!(out, "  unreachable");
    }
}

/// Lower a validated `IrProgram` into `wasm32-unknown-unknown` LLVM IR.
pub fn emit_wasm_llvm_ir(
    program: &IrProgram,
    target_triple: &str,
) -> Result<WasmLlvmModule, Vec<Diagnostic>> {
    emit_wasm_llvm_ir_for_target(program, WasmTarget::Wasm32Web, target_triple)
}

pub fn emit_wasm_llvm_ir_for_target(
    program: &IrProgram,
    target: WasmTarget,
    target_triple: &str,
) -> Result<WasmLlvmModule, Vec<Diagnostic>> {
    validate_program(program)?;

    let mut cg = WasmCodegen::new(&program.entry_file, target, target_triple, program);
    let mut fn_defs = String::new();
    for f in &program.functions {
        fn_defs.push_str(&cg.emit_function(f));
    }

    if !cg.diagnostics.is_empty() {
        return Err(cg.diagnostics);
    }

    let entry_ret = program
        .functions
        .iter()
        .find(|f| f.id == program.entry_func)
        .map(|f| f.return_type)
        .unwrap_or(IrType::Unit);
    if entry_ret != IrType::Unit {
        return Err(vec![Diagnostic::error(
            "WASM001",
            &program.entry_file,
            Span::new(1, 1, 1),
            "Entry function must return Unit for WebAssembly compilation.",
            "Remove top-level return values before building a WebAssembly module.",
        )]);
    }

    // Reserve trap message constants if runtime helpers will be emitted.
    let alloc_trap_consts = if cg.rt.alloc {
        let (fp, fl) = cg.string_const_ptr_len(&program.entry_file);
        let (oom_p, oom_l) = cg.string_const_ptr_len("WebAssembly linear memory exhausted.");
        let (bf_p, bf_l) = cg.string_const_ptr_len("Invalid or double free in WebAssembly heap.");
        let (oob_p, oob_l) = cg.string_const_ptr_len("List index out of bounds.");
        let (ep_p, ep_l) = cg.string_const_ptr_len("Cannot pop from an empty list.");
        let (mk_p, mk_l) = cg.string_const_ptr_len("Key was not found in the map.");
        Some((
            fp, fl, oom_p, oom_l, bf_p, bf_l, oob_p, oob_l, ep_p, ep_l, mk_p, mk_l,
        ))
    } else {
        None
    };

    let mut ir = String::new();
    let _ = writeln!(
        ir,
        "; VEYXON WebAssembly LLVM IR (entry: {})",
        program.entry_file
    );
    let _ = writeln!(
        ir,
        "source_filename = \"{}\"",
        escape_llvm_bytes(program.entry_file.replace('\\', "/").as_bytes())
    );
    let _ = writeln!(
        ir,
        "target datalayout = \"e-m:e-p:32:32-p10:8:8-p20:8:8-i64:64-n32:64-S128-ni:1:10:20\""
    );
    let _ = writeln!(ir, "target triple = \"{}\"", cg.target_triple);
    let _ = writeln!(ir, "%VeyxonWasmStr = type {{ i32, i32 }}\n");

    // Host imports in namespace "veyxon" (Web) or C-ABI runtime symbols (WASI).
    if cg.target == WasmTarget::Wasm32Wasip2 {
        let _ = writeln!(ir, "declare void @veyxon_host_show_i32(i32)");
        let _ = writeln!(ir, "declare void @veyxon_host_show_i64(i64)");
        let _ = writeln!(ir, "declare void @veyxon_host_show_f32(float)");
        let _ = writeln!(ir, "declare void @veyxon_host_show_f64(double)");
        let _ = writeln!(ir, "declare void @veyxon_host_show_bool(i32)");
        let _ = writeln!(ir, "declare void @veyxon_host_show_str(ptr, i32)");
        let _ = writeln!(ir, "declare i32 @veyxon_host_fmt_i32(i32, ptr, i32)");
        let _ = writeln!(ir, "declare i32 @veyxon_host_fmt_i64(i64, ptr, i32)");
        let _ = writeln!(ir, "declare i32 @veyxon_host_fmt_f32(float, ptr, i32)");
        let _ = writeln!(ir, "declare i32 @veyxon_host_fmt_f64(double, ptr, i32)");
        let _ = writeln!(
            ir,
            "declare void @veyxon_host_trap(i32, ptr, i32, i32, i32, ptr, i32) #7"
        );
        let _ = writeln!(
            ir,
            "declare ptr @veyxon_wasi_tensor_zeros(i32, ptr, ptr, i32, i32, i32)"
        );
        let _ = writeln!(
            ir,
            "declare ptr @veyxon_wasi_tensor_ones(i32, ptr, ptr, i32, i32, i32)"
        );
        let _ = writeln!(
            ir,
            "declare ptr @veyxon_wasi_tensor_full(i32, ptr, i32, i64, ptr, i32, i32, i32)"
        );
        let _ = writeln!(
            ir,
            "declare ptr @veyxon_wasi_tensor_from_list(i32, ptr, i32, ptr, ptr, i32, i32, i32)"
        );
        let _ = writeln!(
            ir,
            "declare ptr @veyxon_wasi_tensor_to_f32(ptr, ptr, i32, i32, i32)"
        );
        let _ = writeln!(
            ir,
            "declare ptr @veyxon_wasi_tensor_to_f64(ptr, ptr, i32, i32, i32)"
        );
        let _ = writeln!(
            ir,
            "declare ptr @veyxon_wasi_tensor_add(ptr, ptr, ptr, i32, i32, i32)"
        );
        let _ = writeln!(
            ir,
            "declare ptr @veyxon_wasi_tensor_sub(ptr, ptr, ptr, i32, i32, i32)"
        );
        let _ = writeln!(
            ir,
            "declare ptr @veyxon_wasi_tensor_mul(ptr, ptr, ptr, i32, i32, i32)"
        );
        let _ = writeln!(
            ir,
            "declare ptr @veyxon_wasi_tensor_div(ptr, ptr, ptr, i32, i32, i32)"
        );
        let _ = writeln!(
            ir,
            "declare ptr @veyxon_wasi_tensor_matmul(ptr, ptr, ptr, i32, i32, i32)"
        );
        let _ = writeln!(
            ir,
            "declare ptr @veyxon_wasi_tensor_reshape(ptr, ptr, ptr, i32, i32, i32)"
        );
        let _ = writeln!(
            ir,
            "declare i64 @veyxon_wasi_tensor_sum(ptr, ptr, i32, i32, i32)"
        );
        let _ = writeln!(
            ir,
            "declare ptr @veyxon_wasi_tensor_shape(ptr, ptr, i32, i32, i32)"
        );
        let _ = writeln!(
            ir,
            "declare i32 @veyxon_wasi_tensor_rank(ptr, ptr, i32, i32, i32)"
        );
        let _ = writeln!(
            ir,
            "declare i32 @veyxon_wasi_tensor_numel(ptr, ptr, i32, i32, i32)"
        );
        let _ = writeln!(
            ir,
            "declare ptr @veyxon_wasi_tensor_dtype_alloc(ptr, ptr, ptr, i32, i32, i32)"
        );
        let _ = writeln!(
            ir,
            "declare i64 @veyxon_wasi_tensor_at(ptr, ptr, ptr, i32, i32, i32)"
        );
        let _ = writeln!(ir, "declare void @veyxon_wasi_tensor_retain(ptr)");
        let _ = writeln!(ir, "declare void @veyxon_wasi_tensor_release(ptr)");
        let _ = writeln!(ir, "declare void @veyxon_wasi_show_tensor(ptr)");
        let _ = writeln!(ir, "declare ptr @veyxon_wasi_tensor_to_string(ptr, ptr)");
        if cg.needs_fmod {
            let _ = writeln!(ir, "declare double @veyxon_host_fmod(double, double)");
        }
        if cg.needs_pow {
            let _ = writeln!(ir, "declare double @veyxon_host_pow(double, double)");
        }
        if cg.needs_time_now {
            let _ = writeln!(ir, "declare double @veyxon_host_time_now()");
        }
        if cg.needs_str_upper {
            let _ = writeln!(
                ir,
                "declare ptr @veyxon_host_str_upper_alloc(ptr, i32, ptr)"
            );
        }
        if cg.needs_str_lower {
            let _ = writeln!(
                ir,
                "declare ptr @veyxon_host_str_lower_alloc(ptr, i32, ptr)"
            );
        }
        if cg.needs_str_trim {
            let _ = writeln!(ir, "declare ptr @veyxon_host_str_trim_alloc(ptr, i32, ptr)");
        }
        if cg.needs_str_reverse {
            let _ = writeln!(
                ir,
                "declare ptr @veyxon_host_str_reverse_alloc(ptr, i32, ptr)"
            );
        }
        if cg.needs_str_replace {
            let _ = writeln!(
                ir,
                "declare ptr @veyxon_host_str_replace_alloc(ptr, i32, ptr, i32, ptr, i32, ptr)"
            );
        }
        if cg.needs_show_list {
            let _ = writeln!(ir, "declare void @veyxon_host_show_list(ptr, i32)");
        }
        if cg.needs_show_map {
            let _ = writeln!(ir, "declare void @veyxon_host_show_map(ptr, ptr, i32, i32)");
        }
        if cg.needs_fs_read_text {
            let _ = writeln!(ir, "declare ptr @veyxon_wasi_fs_read_text(ptr, i32, ptr)");
        }
        if cg.needs_fs_write_text {
            let _ = writeln!(
                ir,
                "declare void @veyxon_wasi_fs_write_text(ptr, i32, ptr, i32)"
            );
        }
        if cg.needs_fs_exists {
            let _ = writeln!(ir, "declare i32 @veyxon_wasi_fs_exists(ptr, i32)");
        }
        if cg.needs_fs_size {
            let _ = writeln!(ir, "declare i32 @veyxon_wasi_fs_size(ptr, i32)");
        }
        if cg.needs_fs_list_dir {
            let _ = writeln!(ir, "declare ptr @veyxon_wasi_fs_list_dir(ptr, i32, ptr)");
        }
        if cg.needs_env_exists {
            let _ = writeln!(ir, "declare i32 @veyxon_wasi_env_exists(ptr, i32)");
        }
        if cg.needs_env_get {
            let _ = writeln!(ir, "declare ptr @veyxon_wasi_env_get(ptr, i32, ptr)");
        }
    } else {
        let _ = writeln!(ir, "declare void @veyxon_host_show_i32(i32) #1");
        let _ = writeln!(ir, "declare void @veyxon_host_show_f64(double) #2");
        let _ = writeln!(ir, "declare void @veyxon_host_show_bool(i32) #3");
        let _ = writeln!(ir, "declare void @veyxon_host_show_str(ptr, i32) #4");
        let _ = writeln!(ir, "declare i32 @veyxon_host_fmt_i32(i32, ptr, i32) #5");
        let _ = writeln!(ir, "declare i32 @veyxon_host_fmt_f64(double, ptr, i32) #6");
        let _ = writeln!(ir, "declare void @veyxon_host_show_i64(i64) #16");
        let _ = writeln!(ir, "declare void @veyxon_host_show_f32(float) #17");
        let _ = writeln!(ir, "declare i32 @veyxon_host_fmt_i64(i64, ptr, i32) #18");
        let _ = writeln!(ir, "declare i32 @veyxon_host_fmt_f32(float, ptr, i32) #19");
        let _ = writeln!(
            ir,
            "declare void @veyxon_host_trap(i32, ptr, i32, i32, i32, ptr, i32) #7"
        );
        if cg.needs_fmod {
            let _ = writeln!(ir, "declare double @veyxon_host_fmod(double, double) #8");
        }
        if cg.needs_pow {
            let _ = writeln!(ir, "declare double @veyxon_host_pow(double, double) #10");
        }
        if cg.needs_time_now {
            let _ = writeln!(ir, "declare double @veyxon_host_time_now() #11");
        }
        if cg.needs_str_upper {
            let _ = writeln!(ir, "declare ptr @veyxon_host_str_upper(ptr, i32) #12");
        }
        if cg.needs_str_lower {
            let _ = writeln!(ir, "declare ptr @veyxon_host_str_lower(ptr, i32) #13");
        }
        if cg.needs_str_trim {
            let _ = writeln!(ir, "declare ptr @veyxon_host_str_trim(ptr, i32) #20");
        }
        if cg.needs_str_reverse {
            let _ = writeln!(ir, "declare ptr @veyxon_host_str_reverse(ptr, i32) #21");
        }
        if cg.needs_str_replace {
            let _ = writeln!(
                ir,
                "declare ptr @veyxon_host_str_replace(ptr, i32, ptr, i32, ptr, i32) #22"
            );
        }
        if cg.needs_show_list {
            let _ = writeln!(ir, "declare void @veyxon_host_show_list(ptr, i32) #14");
        }
        if cg.needs_show_map {
            let _ = writeln!(
                ir,
                "declare void @veyxon_host_show_map(ptr, ptr, i32, i32) #15"
            );
        }
    }

    if cg.needs_sadd_ovf {
        let _ = writeln!(
            ir,
            "declare {{ i32, i1 }} @llvm.sadd.with.overflow.i32(i32, i32)"
        );
    }
    if cg.needs_ssub_ovf {
        let _ = writeln!(
            ir,
            "declare {{ i32, i1 }} @llvm.ssub.with.overflow.i32(i32, i32)"
        );
    }
    if cg.needs_smul_ovf {
        let _ = writeln!(
            ir,
            "declare {{ i32, i1 }} @llvm.smul.with.overflow.i32(i32, i32)"
        );
    }
    if cg.needs_uadd_ovf || cg.rt.alloc {
        let _ = writeln!(
            ir,
            "declare {{ i32, i1 }} @llvm.uadd.with.overflow.i32(i32, i32)"
        );
    }
    if cg.needs_umul_ovf || cg.rt.list || cg.rt.map {
        let _ = writeln!(
            ir,
            "declare {{ i32, i1 }} @llvm.umul.with.overflow.i32(i32, i32)"
        );
    }
    if cg.needs_sadd_ovf_i64 {
        let _ = writeln!(
            ir,
            "declare {{ i64, i1 }} @llvm.sadd.with.overflow.i64(i64, i64)"
        );
    }
    if cg.needs_ssub_ovf_i64 {
        let _ = writeln!(
            ir,
            "declare {{ i64, i1 }} @llvm.ssub.with.overflow.i64(i64, i64)"
        );
    }
    if cg.needs_smul_ovf_i64 {
        let _ = writeln!(
            ir,
            "declare {{ i64, i1 }} @llvm.smul.with.overflow.i64(i64, i64)"
        );
    }
    if cg.needs_fabs_f32 {
        let _ = writeln!(ir, "declare float @llvm.fabs.f32(float)");
    }
    if cg.needs_fabs {
        let _ = writeln!(ir, "declare double @llvm.fabs.f64(double)");
    }
    if cg.needs_sqrt {
        let _ = writeln!(ir, "declare double @llvm.sqrt.f64(double)");
    }
    if cg.rt.alloc {
        if cg.target == WasmTarget::Wasm32Wasip2 {
            let _ = writeln!(ir, "declare ptr @veyxon_wasi_alloc(i32)");
            let _ = writeln!(ir, "declare void @veyxon_wasi_free(ptr)");
            let _ = writeln!(ir, "declare i32 @veyxon_wasi_live_allocs()");
            let _ = writeln!(ir, "declare i32 @veyxon_wasi_alloc_count()");
        } else {
            let _ = writeln!(ir, "declare i32 @llvm.wasm.memory.size.i32(i32)");
            let _ = writeln!(ir, "declare i32 @llvm.wasm.memory.grow.i32(i32, i32)");
            let _ = writeln!(ir, "@__heap_base = external global i8");
            let _ = writeln!(ir, "@vy_heap_cur = internal global i32 0");
            let _ = writeln!(ir, "@vy_free_head = internal global ptr null");
            let _ = writeln!(ir, "@vy_live_allocs_g = internal global i32 0");
            let _ = writeln!(ir, "@vy_alloc_count_g = internal global i32 0");
        }
    }
    let _ = writeln!(ir);

    // Constant string objects and inline byte payloads ({ i32 rc=-1, i32 len, [N x i8] }).
    let _ = writeln!(
        ir,
        "@.str_obj_empty = private constant %VeyxonWasmStr {{ i32 -1, i32 0 }}"
    );
    if cg.needs_unit_str {
        let _ = writeln!(
            ir,
            "@.str_unit = private unnamed_addr constant [2 x i8] c\"()\", align 1"
        );
    }
    if cg.needs_bool_strs {
        let _ = writeln!(
            ir,
            "@.str_bool_true = private unnamed_addr constant [4 x i8] c\"true\", align 1"
        );
        let _ = writeln!(
            ir,
            "@.str_bool_false = private unnamed_addr constant [5 x i8] c\"false\", align 1"
        );
    }
    for (idx, s) in cg.strings.iter().enumerate() {
        let escaped = escape_llvm_bytes(s.as_bytes());
        let _ = writeln!(
            ir,
            "@.str.{} = private unnamed_addr constant [{} x i8] c\"{}\", align 1",
            idx,
            s.len(),
            escaped
        );
        let _ = writeln!(
            ir,
            "@.str_obj.{} = private constant {{ i32, i32, [{} x i8] }} {{ i32 -1, i32 {}, [{} x i8] c\"{}\" }}",
            idx,
            s.len(),
            s.len(),
            s.len(),
            escaped
        );
    }
    let _ = writeln!(ir);

    if cg.rt.memcpy {
        emit_mem_helpers(&mut ir);
    }
    if let Some((
        ref f_ptr,
        f_len,
        ref oom_p,
        oom_l,
        ref bf_p,
        bf_l,
        ref oob_p,
        oob_l,
        ref ep_p,
        ep_l,
        ref mk_p,
        mk_l,
    )) = alloc_trap_consts
    {
        if cg.target == WasmTarget::Wasm32Wasip2 {
            emit_wasi_alloc_helpers(&mut ir, f_ptr, f_len, oom_p, oom_l);
        } else {
            emit_alloc_helpers(&mut ir, f_ptr, f_len, oom_p, oom_l, bf_p, bf_l);
        }
        emit_string_helpers(&mut ir, cg.rt, f_ptr, f_len, oom_p, oom_l);
        if cg.rt.list {
            emit_list_helpers(
                &mut ir, f_ptr, f_len, oom_p, oom_l, oob_p, oob_l, ep_p, ep_l,
            );
            emit_heap_kind_helpers(&mut ir);
            emit_list_reverse_contains_helpers(&mut ir, cg.rt);
        }
        if cg.rt.map {
            emit_map_helpers(&mut ir, f_ptr, f_len, oom_p, oom_l, mk_p, mk_l);
        }
    } else {
        emit_string_helpers(&mut ir, cg.rt, "ptr null", 0, "ptr null", 0);
    }

    ir.push_str(&fn_defs);

    let _ = writeln!(ir, "define void @vy_main() nounwind {{");
    let _ = writeln!(ir, "entry:");
    let _ = writeln!(ir, "  call void @vy_entry()");
    let _ = writeln!(ir, "  ret void");
    let _ = writeln!(ir, "}}\n");

    if cg.target == WasmTarget::Wasm32Wasip2 {
        let _ = writeln!(ir, "attributes #7 = {{ cold noreturn }}");
        if cg.rt.memcpy {
            let _ = writeln!(
                ir,
                "attributes #9 = {{ \"no-builtin-memcpy\" \"no-builtin-memmove\" \"no-builtin-memset\" }}"
            );
        }
    } else {
        let _ = writeln!(
            ir,
            "attributes #1 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"show_i32\" }}"
        );
        let _ = writeln!(
            ir,
            "attributes #2 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"show_f64\" }}"
        );
        let _ = writeln!(
            ir,
            "attributes #3 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"show_bool\" }}"
        );
        let _ = writeln!(
            ir,
            "attributes #4 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"show_str\" }}"
        );
        let _ = writeln!(
            ir,
            "attributes #5 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"fmt_i32\" }}"
        );
        let _ = writeln!(
            ir,
            "attributes #6 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"fmt_f64\" }}"
        );
        let _ = writeln!(ir, "attributes #7 = {{ cold noreturn \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"trap\" }}");
        if cg.needs_fmod {
            let _ = writeln!(
                ir,
                "attributes #8 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"fmod\" }}"
            );
        }
        if cg.rt.memcpy {
            let _ = writeln!(
                ir,
                "attributes #9 = {{ \"no-builtin-memcpy\" \"no-builtin-memmove\" \"no-builtin-memset\" }}"
            );
        }
        if cg.needs_pow {
            let _ = writeln!(
                ir,
                "attributes #10 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"pow\" }}"
            );
        }
        if cg.needs_time_now {
            let _ = writeln!(
                ir,
                "attributes #11 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"time_now\" }}"
            );
        }
        if cg.needs_str_upper {
            let _ = writeln!(
                ir,
                "attributes #12 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"str_upper\" }}"
            );
        }
        if cg.needs_str_lower {
            let _ = writeln!(
                ir,
                "attributes #13 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"str_lower\" }}"
            );
        }
        if cg.needs_show_list {
            let _ = writeln!(
                ir,
                "attributes #14 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"show_list\" }}"
            );
        }
        if cg.needs_show_map {
            let _ = writeln!(
                ir,
                "attributes #15 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"show_map\" }}"
            );
        }
        let _ = writeln!(
            ir,
            "attributes #16 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"show_i64\" }}"
        );
        let _ = writeln!(
            ir,
            "attributes #17 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"show_f32\" }}"
        );
        let _ = writeln!(
            ir,
            "attributes #18 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"fmt_i64\" }}"
        );
        let _ = writeln!(
            ir,
            "attributes #19 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"fmt_f32\" }}"
        );
        if cg.needs_str_trim {
            let _ = writeln!(
                ir,
                "attributes #20 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"str_trim\" }}"
            );
        }
        if cg.needs_str_reverse {
            let _ = writeln!(
                ir,
                "attributes #21 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"str_reverse\" }}"
            );
        }
        if cg.needs_str_replace {
            let _ = writeln!(
                ir,
                "attributes #22 = {{ \"wasm-import-module\"=\"veyxon\" \"wasm-import-name\"=\"str_replace\" }}"
            );
        }
    }

    Ok(WasmLlvmModule {
        entry_file: program.entry_file.clone(),
        target_triple: cg.target_triple.to_string(),
        llvm_ir: ir,
        function_count: program.functions.len(),
    })
}

fn sanitize_ident(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn escape_llvm_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        match b {
            b'"' => out.push_str("\\22"),
            b'\\' => out.push_str("\\5C"),
            0x20..=0x7E => out.push(b as char),
            other => {
                let _ = write!(out, "\\{:02X}", other);
            }
        }
    }
    out
}
