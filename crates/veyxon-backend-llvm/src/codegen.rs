use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use veyxon_diag::{Diagnostic, Span};
use veyxon_ir::{
    validate_program, BlockId, FuncId, IrBinOp, IrConst, IrElemType, IrFunction, IrInstKind,
    IrInterpPart, IrMapKeyType, IrProgram, IrTerminator, IrType, IrUnaryOp, ValueId, VarId,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlvmModule {
    pub entry_file: String,
    pub target_triple: String,
    pub llvm_ir: String,
    pub function_count: usize,
    pub debug_info: bool,
}

/// Map `IrType` to its LLVM IR type spelling (`None` for `Unit` / void).
pub fn llvm_type_name(ty: IrType) -> Option<&'static str> {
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

fn elem_tag(el: IrElemType) -> u8 {
    match el {
        IrElemType::I32 => 0,
        IrElemType::F64 => 1,
        IrElemType::Bool => 2,
        IrElemType::String => 3,
        IrElemType::I64 => 4,
        IrElemType::F32 => 5,
        IrElemType::NestedList { .. } => 6,
    }
}

fn key_tag(k: IrMapKeyType) -> u8 {
    match k {
        IrMapKeyType::I32 => 0,
        IrMapKeyType::String => 1,
        IrMapKeyType::Bool => 2,
        IrMapKeyType::I64 => 3,
    }
}

fn elem_from_map_key(k: IrMapKeyType) -> IrElemType {
    k.to_elem_type()
}

struct DwarfBuilder {
    next_id: u32,
    defs: Vec<String>,
    cu_id: u32,
    empty_tuple_id: u32,
    dwarf_ver_id: u32,
    dbg_ver_id: u32,
    ty_i32: u32,
    ty_i64: u32,
    ty_f32: u32,
    ty_f64: u32,
    ty_bool: u32,
    ty_ptr: u32,
    file_mds: HashMap<String, u32>,
    loc_cache: HashMap<(u32, u32, u32), u32>,
    tuple_cache: HashMap<Vec<Option<u32>>, u32>,
}

impl DwarfBuilder {
    fn new(entry_file: &str) -> Self {
        let mut b = Self {
            next_id: 11,
            defs: vec![String::new(); 11],
            cu_id: 0,
            empty_tuple_id: 2,
            dwarf_ver_id: 3,
            dbg_ver_id: 4,
            ty_i32: 5,
            ty_i64: 9,
            ty_f32: 10,
            ty_f64: 6,
            ty_bool: 7,
            ty_ptr: 8,
            file_mds: HashMap::new(),
            loc_cache: HashMap::new(),
            tuple_cache: HashMap::new(),
        };
        let (dir, fname) = split_di_path(entry_file);
        b.defs[1] = format!(
            "!1 = !DIFile(filename: \"{}\", directory: \"{}\")",
            escape_di_str(&fname),
            escape_di_str(&dir)
        );
        b.file_mds.insert(entry_file.to_string(), 1);
        b.defs[0] = format!(
            "!0 = distinct !DICompileUnit(language: DW_LANG_C99, file: !1, producer: \"veyxon-backend-llvm {}\", isOptimized: false, runtimeVersion: 0, emissionKind: FullDebug, splitDebugInlining: false, nameTableKind: None)",
            env!("CARGO_PKG_VERSION")
        );
        b.defs[2] = "!2 = !{}".to_string();
        b.defs[3] = "!3 = !{i32 7, !\"Dwarf Version\", i32 4}".to_string();
        b.defs[4] = "!4 = !{i32 2, !\"Debug Info Version\", i32 3}".to_string();
        b.defs[5] =
            "!5 = !DIBasicType(name: \"i32\", size: 32, encoding: DW_ATE_signed)".to_string();
        b.defs[6] =
            "!6 = !DIBasicType(name: \"f64\", size: 64, encoding: DW_ATE_float)".to_string();
        b.defs[7] =
            "!7 = !DIBasicType(name: \"Bool\", size: 8, encoding: DW_ATE_boolean)".to_string();
        b.defs[8] = "!8 = !DIBasicType(name: \"veyxon_ptr\", size: 64, encoding: DW_ATE_address)"
            .to_string();
        b.defs[9] =
            "!9 = !DIBasicType(name: \"i64\", size: 64, encoding: DW_ATE_signed)".to_string();
        b.defs[10] =
            "!10 = !DIBasicType(name: \"f32\", size: 32, encoding: DW_ATE_float)".to_string();
        b
    }

    fn alloc(&mut self, body: String) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.defs.push(format!("!{} = {}", id, body));
        id
    }

    fn di_type(&self, ty: IrType) -> Option<u32> {
        match ty {
            IrType::I32 => Some(self.ty_i32),
            IrType::I64 => Some(self.ty_i64),
            IrType::F32 => Some(self.ty_f32),
            IrType::F64 => Some(self.ty_f64),
            IrType::Bool => Some(self.ty_bool),
            IrType::String | IrType::List(_) | IrType::Map(_, _) | IrType::Tensor(_) => {
                Some(self.ty_ptr)
            }
            IrType::Unit => None,
        }
    }

    fn file_md(&mut self, file: &str) -> u32 {
        if let Some(&id) = self.file_mds.get(file) {
            return id;
        }
        let (dir, fname) = split_di_path(file);
        let id = self.alloc(format!(
            "!DIFile(filename: \"{}\", directory: \"{}\")",
            escape_di_str(&fname),
            escape_di_str(&dir)
        ));
        self.file_mds.insert(file.to_string(), id);
        id
    }

    fn type_tuple(&mut self, items: Vec<Option<u32>>) -> u32 {
        if let Some(&id) = self.tuple_cache.get(&items) {
            return id;
        }
        let parts: Vec<String> = items
            .iter()
            .map(|o| match o {
                Some(id) => format!("!{}", id),
                None => "null".to_string(),
            })
            .collect();
        let id = self.alloc(format!("!{{{}}}", parts.join(", ")));
        self.tuple_cache.insert(items, id);
        id
    }

    fn subprogram(
        &mut self,
        name: &str,
        linkage_name: &str,
        file: &str,
        line: u32,
        param_types: &[IrType],
        ret_type: IrType,
    ) -> (u32, u32) {
        let file_id = self.file_md(file);
        let mut sig_types = Vec::with_capacity(param_types.len() + 1);
        sig_types.push(self.di_type(ret_type));
        for &pt in param_types {
            sig_types.push(self.di_type(pt));
        }
        let tuple_id = self.type_tuple(sig_types);
        let sub_ty_id = self.alloc(format!("!DISubroutineType(types: !{})", tuple_id));
        let clean_line = line.max(1);
        let clean_link = linkage_name.trim_start_matches('@');
        let sp_id = self.alloc(format!(
            "distinct !DISubprogram(name: \"{}\", linkageName: \"{}\", scope: !{}, file: !{}, line: {}, type: !{}, scopeLine: {}, spFlags: DISPFlagDefinition, unit: !{}, retainedNodes: !{})",
            escape_di_str(name),
            escape_di_str(clean_link),
            file_id,
            file_id,
            clean_line,
            sub_ty_id,
            clean_line,
            self.cu_id,
            self.empty_tuple_id
        ));
        (sp_id, file_id)
    }

    fn local_var(
        &mut self,
        name: &str,
        arg_num: Option<usize>,
        sp_id: u32,
        file_id: u32,
        line: u32,
        ty: IrType,
    ) -> Option<u32> {
        let di_ty = self.di_type(ty)?;
        let clean_line = line.max(1);
        let arg_part = match arg_num {
            Some(idx) => format!(", arg: {}", idx),
            None => String::new(),
        };
        let id = self.alloc(format!(
            "!DILocalVariable(name: \"{}\"{}, scope: !{}, file: !{}, line: {}, type: !{})",
            escape_di_str(name),
            arg_part,
            sp_id,
            file_id,
            clean_line,
            di_ty
        ));
        Some(id)
    }

    fn loc(&mut self, sp_id: u32, span: Span) -> u32 {
        let line = span.line.max(1) as u32;
        let col = span.column.max(1) as u32;
        if let Some(&id) = self.loc_cache.get(&(sp_id, line, col)) {
            return id;
        }
        let id = self.alloc(format!(
            "!DILocation(line: {}, column: {}, scope: !{})",
            line, col, sp_id
        ));
        self.loc_cache.insert((sp_id, line, col), id);
        id
    }
}

fn split_di_path(raw: &str) -> (String, String) {
    let p = std::path::Path::new(raw);
    let abs = if p.is_relative() {
        std::env::current_dir()
            .map(|cwd| cwd.join(p))
            .unwrap_or_else(|_| p.to_path_buf())
    } else {
        p.to_path_buf()
    };
    let clean = abs.to_string_lossy().replace('\\', "/");
    let clean = clean.strip_prefix("//?/").unwrap_or(&clean);
    if let Some((dir, fname)) = clean.rsplit_once('/') {
        let dir_str = if dir.is_empty() { "." } else { dir };
        (dir_str.to_string(), fname.to_string())
    } else {
        (".".to_string(), clean.to_string())
    }
}

fn escape_di_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn push_lines_with_dbg(dst: &mut String, src: &str, loc_id: Option<u32>) {
    let Some(id) = loc_id else {
        dst.push_str(src);
        return;
    };
    for line in src.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        let trimmed = body.trim();
        if trimmed.is_empty()
            || trimmed.ends_with(':')
            || trimmed.starts_with(';')
            || trimmed.starts_with("#dbg_")
            || trimmed.starts_with("call void @llvm.dbg.declare(")
        {
            dst.push_str(line);
        } else {
            let _ = writeln!(dst, "{}, !dbg !{}", body, id);
        }
    }
}

struct Codegen<'a> {
    file: &'a str,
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
    needs_fabs_f64: bool,
    needs_fabs_f32: bool,
    needs_minnum_f64: bool,
    needs_minnum_f32: bool,
    needs_maxnum_f64: bool,
    needs_maxnum_f32: bool,
    needs_sqrt_f64: bool,
    func_symbols: HashMap<FuncId, (String, IrType)>,
    dbg: Option<DwarfBuilder>,
    diagnostics: Vec<Diagnostic>,
}

impl<'a> Codegen<'a> {
    fn new(
        file: &'a str,
        target_triple: &'a str,
        program: &'a IrProgram,
        debug_info: bool,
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
            needs_fabs_f64: false,
            needs_fabs_f32: false,
            needs_minnum_f64: false,
            needs_minnum_f32: false,
            needs_maxnum_f64: false,
            needs_maxnum_f32: false,
            needs_sqrt_f64: false,
            func_symbols,
            dbg: if debug_info {
                Some(DwarfBuilder::new(file))
            } else {
                None
            },
            diagnostics: Vec::new(),
        }
    }

    fn err(
        &mut self,
        code: &'static str,
        span: Span,
        msg: impl Into<String>,
        hint: impl Into<String>,
    ) {
        self.diagnostics
            .push(Diagnostic::error(code, self.file, span, msg, hint));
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

    fn intern_str(&mut self, s: &str) -> usize {
        if let Some(&idx) = self.string_map.get(s) {
            return idx;
        }
        let idx = self.strings.len();
        self.strings.push(s.to_string());
        self.string_map.insert(s.to_string(), idx);
        idx
    }

    fn string_const_ptr_len(&mut self, text: &str) -> (String, usize) {
        if text.is_empty() {
            ("ptr null".to_string(), 0)
        } else {
            let idx = self.intern_str(text);
            (format!("ptr @.str.{}", idx), text.len())
        }
    }

    fn string_obj_expr(&mut self, text: &str) -> String {
        if text.is_empty() {
            "@.str_obj_empty".to_string()
        } else {
            let idx = self.intern_str(text);
            format!("@.str_obj.{}", idx)
        }
    }

    fn check_heap_same_block(
        &mut self,
        vid: ValueId,
        cur_bb: BlockId,
        val_types: &HashMap<ValueId, IrType>,
        val_def_block: &HashMap<ValueId, BlockId>,
        span: Span,
    ) {
        if let Some(ty) = val_types.get(&vid) {
            if ty.is_heap_ref() && val_def_block.get(&vid) != Some(&cur_bb) {
                self.err(
                    "LLVM001",
                    span,
                    format!(
                        "Heap temporary '{}' crossed basic blocks without variable slot.",
                        vid
                    ),
                    "Assign heap values to variables before branching or looping.",
                );
            }
        }
    }

    fn emit_retain(&self, out: &mut String, ty: IrType, reg: &str) {
        match ty {
            IrType::String => {
                let _ = writeln!(out, "  call void @veyxon_rt_str_retain(ptr {})", reg);
            }
            IrType::List(_) => {
                let _ = writeln!(out, "  call void @veyxon_rt_list_retain(ptr {})", reg);
            }
            IrType::Map(_, _) => {
                let _ = writeln!(out, "  call void @veyxon_rt_map_retain(ptr {})", reg);
            }
            IrType::Tensor(_) => {
                let _ = writeln!(out, "  call void @veyxon_rt_tensor_retain(ptr {})", reg);
            }
            _ => {}
        }
    }

    fn emit_release(&self, out: &mut String, ty: IrType, reg: &str) {
        match ty {
            IrType::String => {
                let _ = writeln!(out, "  call void @veyxon_rt_str_release(ptr {})", reg);
            }
            IrType::List(_) => {
                let _ = writeln!(out, "  call void @veyxon_rt_list_release(ptr {})", reg);
            }
            IrType::Map(_, _) => {
                let _ = writeln!(out, "  call void @veyxon_rt_map_release(ptr {})", reg);
            }
            IrType::Tensor(_) => {
                let _ = writeln!(out, "  call void @veyxon_rt_tensor_release(ptr {})", reg);
            }
            _ => {}
        }
    }

    fn pack_to_i64(&mut self, out: &mut String, val_reg: &str, ty: IrType) -> String {
        match ty {
            IrType::I32 => {
                let t = self.fresh_tmp("pk_i32");
                let _ = writeln!(out, "  {} = zext i32 {} to i64", t, val_reg);
                t
            }
            IrType::Bool => {
                let t = self.fresh_tmp("pk_bool");
                let _ = writeln!(out, "  {} = zext i1 {} to i64", t, val_reg);
                t
            }
            IrType::I64 => val_reg.to_string(),
            IrType::F32 => {
                let t = self.fresh_tmp("pk_f32");
                let t2 = self.fresh_tmp("pk_f32w");
                let _ = writeln!(out, "  {} = bitcast float {} to i32", t, val_reg);
                let _ = writeln!(out, "  {} = zext i32 {} to i64", t2, t);
                t2
            }
            IrType::F64 => {
                let t = self.fresh_tmp("pk_f64");
                let _ = writeln!(out, "  {} = bitcast double {} to i64", t, val_reg);
                t
            }
            IrType::String | IrType::List(_) | IrType::Map(_, _) | IrType::Tensor(_) => {
                let t = self.fresh_tmp("pk_str");
                let _ = writeln!(out, "  {} = ptrtoint ptr {} to i64", t, val_reg);
                t
            }
            _ => "0".to_string(),
        }
    }

    fn unpack_from_i64(&self, out: &mut String, raw_reg: &str, dest_reg: &str, ty: IrType) {
        match ty {
            IrType::I32 => {
                let _ = writeln!(out, "  {} = trunc i64 {} to i32", dest_reg, raw_reg);
            }
            IrType::Bool => {
                let _ = writeln!(out, "  {} = trunc i64 {} to i1", dest_reg, raw_reg);
            }
            IrType::I64 => {
                let _ = writeln!(out, "  {} = add i64 {}, 0", dest_reg, raw_reg);
            }
            IrType::F32 => {
                // Truncation to i32 needs a temp name distinct from dest.
                let tmp = format!("{}.trunc", dest_reg);
                let _ = writeln!(out, "  {} = trunc i64 {} to i32", tmp, raw_reg);
                let _ = writeln!(out, "  {} = bitcast i32 {} to float", dest_reg, tmp);
            }
            IrType::F64 => {
                let _ = writeln!(out, "  {} = bitcast i64 {} to double", dest_reg, raw_reg);
            }
            IrType::String | IrType::List(_) | IrType::Map(_, _) | IrType::Tensor(_) => {
                let _ = writeln!(out, "  {} = inttoptr i64 {} to ptr", dest_reg, raw_reg);
            }
            _ => {}
        }
    }

    fn release_temps(
        &self,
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

    fn release_all_heap_vars(&mut self, out: &mut String, vars: &[(VarId, IrType)]) {
        for &(vid, ty) in vars {
            if ty.is_heap_ref() {
                let tmp = self.fresh_tmp("dropv");
                let _ = writeln!(out, "  {} = load ptr, ptr %var_{}", tmp, vid.0);
                self.emit_release(out, ty, &tmp);
            }
        }
    }

    fn emit_function(&mut self, func: &IrFunction) -> String {
        let mut fn_out = String::new();
        let ret_ty = match func.return_type {
            IrType::Unit => "void",
            other => match llvm_type_name(other) {
                Some(t) => t,
                None => return fn_out,
            },
        };

        let mut param_sig = Vec::with_capacity(func.params.len());
        let mut param_ir_types = Vec::with_capacity(func.params.len());
        let mut param_arg_nums = HashMap::new();
        for (idx, p) in func.params.iter().enumerate() {
            if let Some(lty) = llvm_type_name(p.ty) {
                param_sig.push(format!("{} %arg_{}", lty, p.var.0));
                param_ir_types.push(p.ty);
                param_arg_nums.insert(p.var, idx + 1);
            }
        }

        let fn_sym = self
            .func_symbols
            .get(&func.id)
            .map(|(s, _)| s.clone())
            .unwrap();
        let func_file: String = self
            .func_files
            .get(&func.name)
            .cloned()
            .unwrap_or_else(|| self.file.to_string());

        let (sp_id, di_file_id, fn_entry_loc) = if let Some(ref mut dbg) = self.dbg {
            let (sp, df) = dbg.subprogram(
                &func.name,
                &fn_sym,
                &func_file,
                func.span.line as u32,
                &param_ir_types,
                func.return_type,
            );
            let eloc = dbg.loc(sp, func.span);
            (Some(sp), Some(df), Some(eloc))
        } else {
            (None, None, None)
        };

        if let Some(sp) = sp_id {
            let _ = writeln!(
                fn_out,
                "define internal {} {}({}) nounwind !dbg !{} {{",
                ret_ty,
                fn_sym,
                param_sig.join(", "),
                sp
            );
        } else {
            let _ = writeln!(
                fn_out,
                "define internal {} {}({}) nounwind {{",
                ret_ty,
                fn_sym,
                param_sig.join(", ")
            );
        }
        let _ = writeln!(fn_out, "entry_alloc:");

        // Collect SSA ValueId -> (IrType, defining BlockId).
        let mut val_types: HashMap<ValueId, IrType> = HashMap::new();
        let mut val_def_block: HashMap<ValueId, BlockId> = HashMap::new();
        for bb in &func.blocks {
            for inst in &bb.insts {
                if let Some((dest, ty)) = inst.kind.dest_and_type() {
                    val_types.insert(dest, ty);
                    val_def_block.insert(dest, bb.id);
                }
            }
        }

        let mut init_buf = String::new();
        let mut dbg_declares = String::new();
        let mut var_types = HashMap::new();
        let mut all_vars_list = Vec::with_capacity(func.vars.len());
        for v in &func.vars {
            var_types.insert(v.id, v.ty);
            all_vars_list.push((v.id, v.ty));
            if let Some(lty) = llvm_type_name(v.ty) {
                let _ = writeln!(init_buf, "  %var_{} = alloca {}", v.id.0, lty);
                if v.ty.is_heap_ref() {
                    let _ = writeln!(init_buf, "  store ptr null, ptr %var_{}", v.id.0);
                }
                if let (Some(sp), Some(df), Some(ref mut dbg)) = (sp_id, di_file_id, &mut self.dbg)
                {
                    if !v.name.starts_with("__") {
                        let arg_num = param_arg_nums.get(&v.id).copied();
                        if let Some(var_md) =
                            dbg.local_var(&v.name, arg_num, sp, df, v.span.line as u32, v.ty)
                        {
                            let dloc = dbg.loc(sp, v.span);
                            let _ = writeln!(
                                dbg_declares,
                                "  call void @llvm.dbg.declare(metadata ptr %var_{}, metadata !{}, metadata !DIExpression()), !dbg !{}",
                                v.id.0, var_md, dloc
                            );
                        }
                    }
                }
            }
        }
        // Scratch slot for building list literals inline cleanly.
        let _ = writeln!(init_buf, "  %ml_slot = alloca ptr");
        let _ = writeln!(init_buf, "  store ptr null, ptr %ml_slot");

        for p in &func.params {
            if let Some(lty) = llvm_type_name(p.ty) {
                if p.ty.is_heap_ref() {
                    let arg_reg = format!("%arg_{}", p.var.0);
                    self.emit_retain(&mut init_buf, p.ty, &arg_reg);
                }
                let _ = writeln!(
                    init_buf,
                    "  store {} %arg_{}, ptr %var_{}",
                    lty, p.var.0, p.var.0
                );
            }
        }
        init_buf.push_str(&dbg_declares);
        let _ = writeln!(init_buf, "  br label %bb{}", func.entry.0);
        push_lines_with_dbg(&mut fn_out, &init_buf, fn_entry_loc);

        let entry_file_arg = func_file;
        for bb in &func.blocks {
            let _ = writeln!(fn_out, "bb{}:", bb.id.0);
            let mut block_temps: Vec<(ValueId, IrType)> = Vec::new();
            let mut released_temps: HashSet<ValueId> = HashSet::new();

            for inst in &bb.insts {
                let mut out = String::new();
                let span = inst.span;
                let inst_loc = sp_id.and_then(|sp| self.dbg.as_mut().map(|d| d.loc(sp, span)));
                match &inst.kind {
                    IrInstKind::Const { dest, value, .. } => match value {
                        IrConst::I32(n) => {
                            let _ = writeln!(out, "  %v{} = add i32 0, {}", dest.0, n);
                        }
                        IrConst::I64(n) => {
                            let _ = writeln!(out, "  %v{} = add i64 0, {}", dest.0, n);
                        }
                        IrConst::F32(n) => {
                            let bits = n.to_bits();
                            let _ = writeln!(out, "  %v{} = bitcast i32 {} to float", dest.0, bits);
                        }
                        IrConst::F64(n) => {
                            let bits = n.to_bits();
                            let _ =
                                writeln!(out, "  %v{} = bitcast i64 {} to double", dest.0, bits);
                        }
                        IrConst::Bool(b) => {
                            let _ = writeln!(
                                out,
                                "  %v{} = or i1 false, {}",
                                dest.0,
                                if *b { 1 } else { 0 }
                            );
                        }
                        IrConst::String(s) => {
                            let obj_sym = self.string_obj_expr(s);
                            let _ = writeln!(
                                out,
                                "  %v{} = getelementptr inbounds %VeyxonStrObj, ptr {}, i32 0",
                                dest.0, obj_sym
                            );
                        }
                        IrConst::Unit => {}
                    },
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
                                    "LLVM001",
                                    span,
                                    format!(
                                        "Unsupported conversion from '{}' to '{}' in native backend.",
                                        from, to
                                    ),
                                    "Check types or execute with the interpreter/VM.",
                                );
                                ""
                            }
                        };
                        if !instr.is_empty() {
                            let body = instr.replacen("%v{}", &format!("%v{}", src.0), 1);
                            let _ = writeln!(out, "  %v{} = {}", dest.0, body);
                        }
                    }
                    IrInstKind::DeclVar { var, ty, init, .. } => {
                        self.check_heap_same_block(*init, bb.id, &val_types, &val_def_block, span);
                        if let Some(lty) = llvm_type_name(*ty) {
                            let reg = format!("%v{}", init.0);
                            if ty.is_heap_ref() {
                                self.emit_retain(&mut out, *ty, &reg);
                                let old = self.fresh_tmp("oldv");
                                let _ = writeln!(out, "  {} = load ptr, ptr %var_{}", old, var.0);
                                let _ = writeln!(out, "  store ptr {}, ptr %var_{}", reg, var.0);
                                self.emit_release(&mut out, *ty, &old);
                            } else {
                                let _ =
                                    writeln!(out, "  store {} {}, ptr %var_{}", lty, reg, var.0);
                            }
                        }
                    }
                    IrInstKind::LoadVar { dest, var, ty } => {
                        if let Some(lty) = llvm_type_name(*ty) {
                            let _ =
                                writeln!(out, "  %v{} = load {}, ptr %var_{}", dest.0, lty, var.0);
                            if ty.is_heap_ref() {
                                let reg = format!("%v{}", dest.0);
                                self.emit_retain(&mut out, *ty, &reg);
                                block_temps.push((*dest, *ty));
                            }
                        }
                    }
                    IrInstKind::StoreVar { var, value } => {
                        self.check_heap_same_block(*value, bb.id, &val_types, &val_def_block, span);
                        let ty = var_types.get(var).copied().unwrap_or(IrType::Unit);
                        if let Some(lty) = llvm_type_name(ty) {
                            let reg = format!("%v{}", value.0);
                            if ty.is_heap_ref() {
                                self.emit_retain(&mut out, ty, &reg);
                                let old = self.fresh_tmp("oldv");
                                let _ = writeln!(out, "  {} = load ptr, ptr %var_{}", old, var.0);
                                let _ = writeln!(out, "  store ptr {}, ptr %var_{}", reg, var.0);
                                self.emit_release(&mut out, ty, &old);
                            } else {
                                let _ =
                                    writeln!(out, "  store {} {}, ptr %var_{}", lty, reg, var.0);
                            }
                        }
                    }
                    IrInstKind::Unary {
                        dest,
                        op,
                        operand,
                        ty,
                    } => match (op, *ty) {
                        (IrUnaryOp::Neg, IrType::I32) => {
                            let is_min = self.fresh_tmp("neg_min");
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
                            self.emit_overflow_trap(&mut out, &entry_file_arg, span, "neg");
                            let _ = writeln!(out, "{}:", ok_bb);
                            let _ = writeln!(out, "  %v{} = sub i32 0, %v{}", dest.0, operand.0);
                        }
                        (IrUnaryOp::Neg, IrType::I64) => {
                            let is_min = self.fresh_tmp("neg_min");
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
                            self.emit_overflow_trap(&mut out, &entry_file_arg, span, "neg");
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
                                "LLVM001",
                                span,
                                format!("Unsupported unary op '{}' on type '{}'.", op, ty),
                                "Check operand type before native compilation.",
                            );
                        }
                    },
                    IrInstKind::Binary {
                        dest,
                        op,
                        left,
                        right,
                        ..
                    } => {
                        self.check_heap_same_block(*left, bb.id, &val_types, &val_def_block, span);
                        self.check_heap_same_block(*right, bb.id, &val_types, &val_def_block, span);
                        let l_ty = val_types.get(left).copied().unwrap_or(IrType::Unit);
                        let produced_heap = self.emit_binary(
                            &mut out,
                            *dest,
                            *op,
                            *left,
                            *right,
                            l_ty,
                            &entry_file_arg,
                            span,
                        );
                        if produced_heap {
                            block_temps.push((*dest, IrType::String));
                        }
                    }
                    IrInstKind::Interpolate { dest, parts } => {
                        let sb = self.fresh_tmp("sb");
                        let _ = writeln!(out, "  {} = call ptr @veyxon_rt_sb_new()", sb);
                        for part in parts {
                            match part {
                                IrInterpPart::Text(t) => {
                                    if !t.is_empty() {
                                        let (ptr_arg, len) = self.string_const_ptr_len(t);
                                        let _ = writeln!(
                                            out,
                                            "  call void @veyxon_rt_sb_push_lit(ptr {}, {}, i64 {})",
                                            sb, ptr_arg, len
                                        );
                                    }
                                }
                                IrInterpPart::Value(v) => {
                                    self.check_heap_same_block(
                                        *v,
                                        bb.id,
                                        &val_types,
                                        &val_def_block,
                                        span,
                                    );
                                    let vt = val_types.get(v).copied().unwrap_or(IrType::Unit);
                                    match vt {
                                        IrType::I32 => {
                                            let _ = writeln!(
                                                out,
                                                "  call void @veyxon_rt_sb_push_i32(ptr {}, i32 %v{})",
                                                sb, v.0
                                            );
                                        }
                                        IrType::I64 => {
                                            let _ = writeln!(
                                                out,
                                                "  call void @veyxon_rt_sb_push_i64(ptr {}, i64 %v{})",
                                                sb, v.0
                                            );
                                        }
                                        IrType::F32 => {
                                            let _ = writeln!(
                                                out,
                                                "  call void @veyxon_rt_sb_push_f32(ptr {}, float %v{})",
                                                sb, v.0
                                            );
                                        }
                                        IrType::F64 => {
                                            let _ = writeln!(
                                                out,
                                                "  call void @veyxon_rt_sb_push_f64(ptr {}, double %v{})",
                                                sb, v.0
                                            );
                                        }
                                        IrType::Bool => {
                                            let b8 = self.fresh_tmp("sbb");
                                            let _ =
                                                writeln!(out, "  {} = zext i1 %v{} to i8", b8, v.0);
                                            let _ = writeln!(
                                                out,
                                                "  call void @veyxon_rt_sb_push_bool(ptr {}, i8 {})",
                                                sb, b8
                                            );
                                        }
                                        IrType::String => {
                                            let _ = writeln!(
                                                out,
                                                "  call void @veyxon_rt_sb_push_str(ptr {}, ptr %v{})",
                                                sb, v.0
                                            );
                                        }
                                        IrType::List(_) => {
                                            let _ = writeln!(
                                                out,
                                                "  call void @veyxon_rt_sb_push_list(ptr {}, ptr %v{})",
                                                sb, v.0
                                            );
                                        }
                                        IrType::Map(_, _) => {
                                            let _ = writeln!(
                                                out,
                                                "  call void @veyxon_rt_sb_push_map(ptr {}, ptr %v{})",
                                                sb, v.0
                                            );
                                        }
                                        IrType::Tensor(_) => {
                                            let _ = writeln!(
                                                out,
                                                "  call void @veyxon_rt_sb_push_tensor(ptr {}, ptr %v{})",
                                                sb, v.0
                                            );
                                        }
                                        IrType::Unit => {
                                            let (ptr_arg, len) = self.string_const_ptr_len("()");
                                            let _ = writeln!(
                                                out,
                                                "  call void @veyxon_rt_sb_push_lit(ptr {}, {}, i64 {})",
                                                sb, ptr_arg, len
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        let _ = writeln!(
                            out,
                            "  %v{} = call ptr @veyxon_rt_sb_finish(ptr {})",
                            dest.0, sb
                        );
                        block_temps.push((*dest, IrType::String));
                    }
                    IrInstKind::Call {
                        dest,
                        func: target,
                        args,
                        ty,
                        ..
                    } => {
                        for a in args {
                            self.check_heap_same_block(*a, bb.id, &val_types, &val_def_block, span);
                        }
                        let Some((sym, _)) = self.func_symbols.get(target).cloned() else {
                            self.err(
                                "LLVM001",
                                span,
                                format!("Unknown function ID '{}' during LLVM lowering.", target),
                                "Ensure IR validation passes before codegen.",
                            );
                            continue;
                        };
                        let mut arg_parts = Vec::with_capacity(args.len());
                        for a in args {
                            let a_ty = val_types.get(a).copied().unwrap_or(IrType::Unit);
                            if let Some(lty) = llvm_type_name(a_ty) {
                                arg_parts.push(format!("{} %v{}", lty, a.0));
                            }
                        }
                        match llvm_type_name(*ty) {
                            Some(lty) => {
                                let _ = writeln!(
                                    out,
                                    "  %v{} = call {} {}({})",
                                    dest.0,
                                    lty,
                                    sym,
                                    arg_parts.join(", ")
                                );
                                if ty.is_heap_ref() {
                                    block_temps.push((*dest, *ty));
                                }
                            }
                            None => {
                                let _ =
                                    writeln!(out, "  call void {}({})", sym, arg_parts.join(", "));
                            }
                        }
                    }
                    IrInstKind::StdCall {
                        dest,
                        module,
                        func: fn_name,
                        args,
                        arg_types,
                        mut_var,
                        ty,
                    } => {
                        for a in args {
                            self.check_heap_same_block(*a, bb.id, &val_types, &val_def_block, span);
                        }
                        self.emit_std_call(
                            &mut out,
                            *dest,
                            module,
                            fn_name,
                            args,
                            arg_types,
                            *mut_var,
                            *ty,
                            &entry_file_arg,
                            span,
                            &mut block_temps,
                            &mut released_temps,
                        );
                    }
                    IrInstKind::MakeList {
                        dest,
                        elem_ty,
                        elements,
                    } => {
                        for el in elements {
                            self.check_heap_same_block(
                                *el,
                                bb.id,
                                &val_types,
                                &val_def_block,
                                span,
                            );
                        }
                        let tag = elem_tag(*elem_ty);
                        let _ = writeln!(
                            out,
                            "  %v{} = call ptr @veyxon_rt_list_new(i8 {}, i64 {})",
                            dest.0,
                            tag,
                            elements.len()
                        );
                        if !elements.is_empty() {
                            let _ = writeln!(out, "  store ptr %v{}, ptr %ml_slot", dest.0);
                            let e_ty = elem_ty.to_ir_type();
                            for el in elements {
                                let v_reg = format!("%v{}", el.0);
                                let packed = self.pack_to_i64(&mut out, &v_reg, e_ty);
                                let _ = writeln!(
                                    out,
                                    "  call void @veyxon_rt_list_push(ptr %ml_slot, i64 {})",
                                    packed
                                );
                            }
                            let _ = writeln!(out, "  store ptr null, ptr %ml_slot");
                        }
                        block_temps.push((*dest, IrType::List(*elem_ty)));
                    }
                    IrInstKind::MakeMap {
                        dest,
                        key_ty,
                        val_ty,
                    } => {
                        let k_tag = key_tag(*key_ty);
                        let v_tag = elem_tag(*val_ty);
                        let _ = writeln!(
                            out,
                            "  %v{} = call ptr @veyxon_rt_map_new(i8 {}, i8 {})",
                            dest.0, k_tag, v_tag
                        );
                        block_temps.push((*dest, IrType::Map(*key_ty, *val_ty)));
                    }
                    IrInstKind::IndexGet {
                        dest,
                        list,
                        index,
                        elem_ty,
                    } => {
                        self.check_heap_same_block(*list, bb.id, &val_types, &val_def_block, span);
                        let (f_ptr, f_len) = self.string_const_ptr_len(&entry_file_arg);
                        let raw = self.fresh_tmp("lget");
                        let _ = writeln!(
                            out,
                            "  {} = call i64 @veyxon_rt_list_get(ptr %v{}, i32 %v{}, {}, i64 {}, i32 {}, i32 {})",
                            raw, list.0, index.0, f_ptr, f_len, span.line, span.column
                        );
                        let dest_reg = format!("%v{}", dest.0);
                        let e_ty = elem_ty.to_ir_type();
                        self.unpack_from_i64(&mut out, &raw, &dest_reg, e_ty);
                        if e_ty.is_heap_ref() {
                            block_temps.push((*dest, e_ty));
                        }
                    }
                    IrInstKind::IndexSet {
                        var,
                        index,
                        value,
                        elem_ty,
                    } => {
                        self.check_heap_same_block(*value, bb.id, &val_types, &val_def_block, span);
                        let (f_ptr, f_len) = self.string_const_ptr_len(&entry_file_arg);
                        let e_ty = elem_ty.to_ir_type();
                        let v_reg = format!("%v{}", value.0);
                        let packed = self.pack_to_i64(&mut out, &v_reg, e_ty);
                        let _ = writeln!(
                            out,
                            "  call void @veyxon_rt_list_set(ptr %var_{}, i32 %v{}, i64 {}, {}, i64 {}, i32 {}, i32 {})",
                            var.0, index.0, packed, f_ptr, f_len, span.line, span.column
                        );
                    }
                    IrInstKind::ListLen { dest, list } => {
                        self.check_heap_same_block(*list, bb.id, &val_types, &val_def_block, span);
                        let (f_ptr, f_len) = self.string_const_ptr_len(&entry_file_arg);
                        let _ = writeln!(
                            out,
                            "  %v{} = call i32 @veyxon_rt_list_length(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                            dest.0, list.0, f_ptr, f_len, span.line, span.column
                        );
                    }
                    IrInstKind::Show { value } => {
                        self.check_heap_same_block(*value, bb.id, &val_types, &val_def_block, span);
                        let v_ty = val_types.get(value).copied().unwrap_or(IrType::Unit);
                        match v_ty {
                            IrType::I32 => {
                                let _ = writeln!(
                                    out,
                                    "  call void @veyxon_rt_show_i32(i32 %v{})",
                                    value.0
                                );
                            }
                            IrType::I64 => {
                                let _ = writeln!(
                                    out,
                                    "  call void @veyxon_rt_show_i64(i64 %v{})",
                                    value.0
                                );
                            }
                            IrType::F32 => {
                                let _ = writeln!(
                                    out,
                                    "  call void @veyxon_rt_show_f32(float %v{})",
                                    value.0
                                );
                            }
                            IrType::F64 => {
                                let _ = writeln!(
                                    out,
                                    "  call void @veyxon_rt_show_f64(double %v{})",
                                    value.0
                                );
                            }
                            IrType::Bool => {
                                let b8 = self.fresh_tmp("b8");
                                let _ = writeln!(out, "  {} = zext i1 %v{} to i8", b8, value.0);
                                let _ =
                                    writeln!(out, "  call void @veyxon_rt_show_bool(i8 {})", b8);
                            }
                            IrType::String => {
                                let _ = writeln!(
                                    out,
                                    "  call void @veyxon_rt_show_str(ptr %v{})",
                                    value.0
                                );
                            }
                            IrType::List(_) => {
                                let _ = writeln!(
                                    out,
                                    "  call void @veyxon_rt_show_list(ptr %v{})",
                                    value.0
                                );
                            }
                            IrType::Map(_, _) => {
                                let _ = writeln!(
                                    out,
                                    "  call void @veyxon_rt_show_map(ptr %v{})",
                                    value.0
                                );
                            }
                            IrType::Tensor(_) => {
                                let _ = writeln!(
                                    out,
                                    "  call void @veyxon_rt_show_tensor(ptr %v{})",
                                    value.0
                                );
                            }
                            IrType::Unit => {
                                let obj_sym = self.string_obj_expr("()");
                                let _ = writeln!(
                                    out,
                                    "  call void @veyxon_rt_show_str(ptr {})",
                                    obj_sym
                                );
                            }
                        }
                    }
                }
                push_lines_with_dbg(&mut fn_out, &out, inst_loc);
            }

            if let Some(term) = &bb.terminator {
                let mut out = String::new();
                let term_span = match term {
                    IrTerminator::Jump { span, .. }
                    | IrTerminator::Branch { span, .. }
                    | IrTerminator::Return { span, .. } => *span,
                };
                let term_loc = sp_id.and_then(|sp| self.dbg.as_mut().map(|d| d.loc(sp, term_span)));
                match term {
                    IrTerminator::Jump { target, .. } => {
                        self.release_temps(&mut out, &block_temps, &released_temps);
                        let _ = writeln!(out, "  br label %bb{}", target.0);
                    }
                    IrTerminator::Branch {
                        cond,
                        then_bb,
                        else_bb,
                        ..
                    } => {
                        self.release_temps(&mut out, &block_temps, &released_temps);
                        let _ = writeln!(
                            out,
                            "  br i1 %v{}, label %bb{}, label %bb{}",
                            cond.0, then_bb.0, else_bb.0
                        );
                    }
                    IrTerminator::Return { value, span } => {
                        if let Some(v) = value {
                            if let Some(ty) = val_types.get(v) {
                                if ty.is_heap_ref() && val_def_block.get(v) != Some(&bb.id) {
                                    self.err(
                                        "LLVM001",
                                        *span,
                                        format!("Heap temporary '{}' crossed basic blocks without variable slot.", v),
                                        "Assign heap values to variables before branching or returning.",
                                    );
                                }
                            }
                        }
                        if let (true, Some(v)) = (func.return_type.is_heap_ref(), value) {
                            let reg = format!("%v{}", v.0);
                            self.emit_retain(&mut out, func.return_type, &reg);
                        }
                        self.release_temps(&mut out, &block_temps, &released_temps);
                        self.release_all_heap_vars(&mut out, &all_vars_list);
                        match (func.return_type, value) {
                            (IrType::Unit, _) => {
                                let _ = writeln!(out, "  ret void");
                            }
                            (ty, Some(v)) => {
                                if let Some(lty) = llvm_type_name(ty) {
                                    let _ = writeln!(out, "  ret {} %v{}", lty, v.0);
                                } else {
                                    let _ = writeln!(out, "  ret void");
                                }
                            }
                            (_, None) => {
                                self.err(
                                    "LLVM001",
                                    func.span,
                                    format!(
                                        "Non-Unit function '{}' missing return value.",
                                        func.name
                                    ),
                                    "Ensure IR validation ran prior to LLVM codegen.",
                                );
                            }
                        }
                    }
                }
                push_lines_with_dbg(&mut fn_out, &out, term_loc);
            }
        }

        let _ = writeln!(fn_out, "}}\n");
        fn_out
    }

    fn emit_tensor_error_ctx(&mut self, out: &mut String, file: &str, span: Span) -> String {
        let ec = self.fresh_tmp("ectx");
        let _ = writeln!(out, "  {} = alloca %VeyxonErrCtx", ec);
        let (f_ptr, f_len) = self.string_const_ptr_len(file);
        let f_operand = f_ptr.strip_prefix("ptr ").unwrap_or("null");
        let p0 = self.fresh_tmp("ecfile");
        let _ = writeln!(
            out,
            "  {} = getelementptr inbounds %VeyxonErrCtx, ptr {}, i32 0, i32 0",
            p0, ec
        );
        let _ = writeln!(out, "  store ptr {}, ptr {}", f_operand, p0);
        let p1 = self.fresh_tmp("eclen");
        let _ = writeln!(
            out,
            "  {} = getelementptr inbounds %VeyxonErrCtx, ptr {}, i32 0, i32 1",
            p1, ec
        );
        let _ = writeln!(out, "  store i64 {}, ptr {}", f_len, p1);
        let p2 = self.fresh_tmp("ecline");
        let _ = writeln!(
            out,
            "  {} = getelementptr inbounds %VeyxonErrCtx, ptr {}, i32 0, i32 2",
            p2, ec
        );
        let _ = writeln!(out, "  store i32 {}, ptr {}", span.line, p2);
        let p3 = self.fresh_tmp("eccol");
        let _ = writeln!(
            out,
            "  {} = getelementptr inbounds %VeyxonErrCtx, ptr {}, i32 0, i32 3",
            p3, ec
        );
        let _ = writeln!(out, "  store i32 {}, ptr {}", span.column, p3);
        ec
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_std_call(
        &mut self,
        out: &mut String,
        dest: ValueId,
        module: &str,
        fn_name: &str,
        args: &[ValueId],
        arg_types: &[IrType],
        mut_var: Option<VarId>,
        ret_ty: IrType,
        file: &str,
        span: Span,
        block_temps: &mut Vec<(ValueId, IrType)>,
        released_temps: &mut HashSet<ValueId>,
    ) {
        let qualified = format!("{}.{}", module, fn_name);
        let (f_ptr, f_len) = self.string_const_ptr_len(file);

        // If this call mutates arg0 (`mut_var`), release arg0's temporary `LoadVar` ref first so
        // unaliased variables see `rc == 1` inside COW without unnecessary cloning.
        let mut get_mut_slot =
            |out: &mut String, args: &[ValueId], arg_types: &[IrType]| -> Option<VarId> {
                let mv = mut_var?;
                if let (Some(&a0), Some(&t0)) = (args.first(), arg_types.first()) {
                    if !released_temps.contains(&a0) {
                        let is_temp = block_temps.iter().any(|(v, _)| *v == a0);
                        if is_temp {
                            let reg = format!("%v{}", a0.0);
                            self.emit_release(out, t0, &reg);
                            released_temps.insert(a0);
                        }
                    }
                }
                Some(mv)
            };

        match qualified.as_str() {
            "math.abs" => match arg_types.first().copied() {
                Some(IrType::I32 | IrType::I64) => {
                    let aty = arg_types[0];
                    let ty = llvm_type_name(aty).unwrap();
                    let min_lit = if aty == IrType::I64 {
                        "-9223372036854775808"
                    } else {
                        "-2147483648"
                    };
                    let rt_fn = if aty == IrType::I64 {
                        "@veyxon_rt_math_abs_i64"
                    } else {
                        "@veyxon_rt_math_abs_i32"
                    };
                    let is_min = self.fresh_tmp("absmin");
                    let trap_bb = self.fresh_block("abs_trap");
                    let ok_bb = self.fresh_block("abs_ok");
                    let neg = self.fresh_tmp("absneg");
                    let is_neg = self.fresh_tmp("abslt");
                    let _ = writeln!(
                        out,
                        "  {} = icmp eq {} %v{}, {}",
                        is_min, ty, args[0].0, min_lit
                    );
                    let _ = writeln!(
                        out,
                        "  br i1 {}, label %{}, label %{}",
                        is_min, trap_bb, ok_bb
                    );
                    let _ = writeln!(out, "{}:", trap_bb);
                    let _ = writeln!(
                        out,
                        "  %_unused_abs_{} = call {} {}({} %v{}, {}, i64 {}, i32 {}, i32 {})",
                        dest.0, ty, rt_fn, ty, args[0].0, f_ptr, f_len, span.line, span.column
                    );
                    let _ = writeln!(out, "  unreachable");
                    let _ = writeln!(out, "{}:", ok_bb);
                    let _ = writeln!(out, "  {} = sub {} 0, %v{}", neg, ty, args[0].0);
                    let _ = writeln!(out, "  {} = icmp slt {} %v{}, 0", is_neg, ty, args[0].0);
                    let _ = writeln!(
                        out,
                        "  %v{} = select i1 {}, {} {}, {} %v{}",
                        dest.0, is_neg, ty, neg, ty, args[0].0
                    );
                }
                Some(IrType::F32) => {
                    self.needs_fabs_f32 = true;
                    let _ = writeln!(
                        out,
                        "  %v{} = call float @llvm.fabs.f32(float %v{})",
                        dest.0, args[0].0
                    );
                }
                Some(IrType::F64) => {
                    self.needs_fabs_f64 = true;
                    let _ = writeln!(
                        out,
                        "  %v{} = call double @llvm.fabs.f64(double %v{})",
                        dest.0, args[0].0
                    );
                }
                _ => self.unsupported_std(span, &qualified),
            },
            "math.min" => match arg_types.first().copied() {
                Some(IrType::I32 | IrType::I64) => {
                    let ty = llvm_type_name(arg_types[0]).unwrap();
                    let cmp = self.fresh_tmp("mincmp");
                    let _ = writeln!(
                        out,
                        "  {} = icmp slt {} %v{}, %v{}",
                        cmp, ty, args[0].0, args[1].0
                    );
                    let _ = writeln!(
                        out,
                        "  %v{} = select i1 {}, {} %v{}, {} %v{}",
                        dest.0, cmp, ty, args[0].0, ty, args[1].0
                    );
                }
                Some(IrType::F32) => {
                    self.needs_minnum_f32 = true;
                    let _ = writeln!(
                        out,
                        "  %v{} = call float @llvm.minnum.f32(float %v{}, float %v{})",
                        dest.0, args[0].0, args[1].0
                    );
                }
                Some(IrType::F64) => {
                    self.needs_minnum_f64 = true;
                    let _ = writeln!(
                        out,
                        "  %v{} = call double @llvm.minnum.f64(double %v{}, double %v{})",
                        dest.0, args[0].0, args[1].0
                    );
                }
                _ => self.unsupported_std(span, &qualified),
            },
            "math.max" => match arg_types.first().copied() {
                Some(IrType::I32 | IrType::I64) => {
                    let ty = llvm_type_name(arg_types[0]).unwrap();
                    let cmp = self.fresh_tmp("maxcmp");
                    let _ = writeln!(
                        out,
                        "  {} = icmp sgt {} %v{}, %v{}",
                        cmp, ty, args[0].0, args[1].0
                    );
                    let _ = writeln!(
                        out,
                        "  %v{} = select i1 {}, {} %v{}, {} %v{}",
                        dest.0, cmp, ty, args[0].0, ty, args[1].0
                    );
                }
                Some(IrType::F32) => {
                    self.needs_maxnum_f32 = true;
                    let _ = writeln!(
                        out,
                        "  %v{} = call float @llvm.maxnum.f32(float %v{}, float %v{})",
                        dest.0, args[0].0, args[1].0
                    );
                }
                Some(IrType::F64) => {
                    self.needs_maxnum_f64 = true;
                    let _ = writeln!(
                        out,
                        "  %v{} = call double @llvm.maxnum.f64(double %v{}, double %v{})",
                        dest.0, args[0].0, args[1].0
                    );
                }
                _ => self.unsupported_std(span, &qualified),
            },
            "math.sqrt" => match arg_types.first().copied() {
                Some(IrType::I32 | IrType::I64) => {
                    let aty = arg_types[0];
                    let ty = llvm_type_name(aty).unwrap();
                    let rt_fn = if aty == IrType::I64 {
                        "@veyxon_rt_math_sqrt_i64"
                    } else {
                        "@veyxon_rt_math_sqrt_i32"
                    };
                    self.needs_sqrt_f64 = true;
                    let is_neg = self.fresh_tmp("sqneg");
                    let trap_bb = self.fresh_block("sqrt_trap");
                    let ok_bb = self.fresh_block("sqrt_ok");
                    let flt = self.fresh_tmp("sqflt");
                    let _ = writeln!(out, "  {} = icmp slt {} %v{}, 0", is_neg, ty, args[0].0);
                    let _ = writeln!(
                        out,
                        "  br i1 {}, label %{}, label %{}",
                        is_neg, trap_bb, ok_bb
                    );
                    let _ = writeln!(out, "{}:", trap_bb);
                    let _ = writeln!(
                        out,
                        "  %_unused_sqi_{} = call double {}({} %v{}, {}, i64 {}, i32 {}, i32 {})",
                        dest.0, rt_fn, ty, args[0].0, f_ptr, f_len, span.line, span.column
                    );
                    let _ = writeln!(out, "  unreachable");
                    let _ = writeln!(out, "{}:", ok_bb);
                    let _ = writeln!(out, "  {} = sitofp {} %v{} to double", flt, ty, args[0].0);
                    let _ = writeln!(
                        out,
                        "  %v{} = call double @llvm.sqrt.f64(double {})",
                        dest.0, flt
                    );
                }
                Some(IrType::F32) => {
                    self.needs_sqrt_f64 = true;
                    let bad = self.fresh_tmp("sqbad");
                    let trap_bb = self.fresh_block("sqrt_trap");
                    let ok_bb = self.fresh_block("sqrt_ok");
                    let widened = self.fresh_tmp("sqw");
                    let _ = writeln!(
                        out,
                        "  {} = fcmp ult float %v{}, 0x00000000",
                        bad, args[0].0
                    );
                    let _ = writeln!(out, "  br i1 {}, label %{}, label %{}", bad, trap_bb, ok_bb);
                    let _ = writeln!(out, "{}:", trap_bb);
                    let _ = writeln!(
                        out,
                        "  %_unused_sqf32_{} = call double @veyxon_rt_math_sqrt_f32(float %v{}, {}, i64 {}, i32 {}, i32 {})",
                        dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                    );
                    let _ = writeln!(out, "  unreachable");
                    let _ = writeln!(out, "{}:", ok_bb);
                    let _ = writeln!(out, "  {} = fpext float %v{} to double", widened, args[0].0);
                    let _ = writeln!(
                        out,
                        "  %v{} = call double @llvm.sqrt.f64(double {})",
                        dest.0, widened
                    );
                }
                Some(IrType::F64) => {
                    self.needs_sqrt_f64 = true;
                    let bad = self.fresh_tmp("sqbad");
                    let trap_bb = self.fresh_block("sqrt_trap");
                    let ok_bb = self.fresh_block("sqrt_ok");
                    let _ = writeln!(
                        out,
                        "  {} = fcmp ult double %v{}, 0x0000000000000000",
                        bad, args[0].0
                    );
                    let _ = writeln!(out, "  br i1 {}, label %{}, label %{}", bad, trap_bb, ok_bb);
                    let _ = writeln!(out, "{}:", trap_bb);
                    let _ = writeln!(
                        out,
                        "  %_unused_sqf_{} = call double @veyxon_rt_math_sqrt_f64(double %v{}, {}, i64 {}, i32 {}, i32 {})",
                        dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                    );
                    let _ = writeln!(out, "  unreachable");
                    let _ = writeln!(out, "{}:", ok_bb);
                    let _ = writeln!(
                        out,
                        "  %v{} = call double @llvm.sqrt.f64(double %v{})",
                        dest.0, args[0].0
                    );
                }
                _ => self.unsupported_std(span, &qualified),
            },
            "math.pow" => match arg_types.first().copied() {
                Some(IrType::I32 | IrType::I64) => {
                    let ty = llvm_type_name(arg_types[0]).unwrap();
                    let ty2 = llvm_type_name(arg_types[1]).unwrap();
                    let b = self.fresh_tmp("pbase");
                    let e = self.fresh_tmp("pexp");
                    let _ = writeln!(out, "  {} = sitofp {} %v{} to double", b, ty, args[0].0);
                    let _ = writeln!(out, "  {} = sitofp {} %v{} to double", e, ty2, args[1].0);
                    let _ = writeln!(
                        out,
                        "  %v{} = call double @veyxon_rt_math_pow_f64(double {}, double {}, {}, i64 {}, i32 {}, i32 {})",
                        dest.0, b, e, f_ptr, f_len, span.line, span.column
                    );
                }
                Some(IrType::F32) => {
                    let b = self.fresh_tmp("pbase");
                    let e = self.fresh_tmp("pexp");
                    let _ = writeln!(out, "  {} = fpext float %v{} to double", b, args[0].0);
                    let _ = writeln!(out, "  {} = fpext float %v{} to double", e, args[1].0);
                    let _ = writeln!(
                        out,
                        "  %v{} = call double @veyxon_rt_math_pow_f64(double {}, double {}, {}, i64 {}, i32 {}, i32 {})",
                        dest.0, b, e, f_ptr, f_len, span.line, span.column
                    );
                }
                Some(IrType::F64) => {
                    let _ = writeln!(
                        out,
                        "  %v{} = call double @veyxon_rt_math_pow_f64(double %v{}, double %v{}, {}, i64 {}, i32 {}, i32 {})",
                        dest.0, args[0].0, args[1].0, f_ptr, f_len, span.line, span.column
                    );
                }
                _ => self.unsupported_std(span, &qualified),
            },
            "string.length" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call i32 @veyxon_rt_str_len(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
            }
            "string.upper" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_str_upper(ptr %v{})",
                    dest.0, args[0].0
                );
                block_temps.push((dest, IrType::String));
            }
            "string.lower" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_str_lower(ptr %v{})",
                    dest.0, args[0].0
                );
                block_temps.push((dest, IrType::String));
            }
            "string.contains" => {
                let r8 = self.fresh_tmp("sc8");
                let _ = writeln!(
                    out,
                    "  {} = call i8 @veyxon_rt_str_contains(ptr %v{}, ptr %v{})",
                    r8, args[0].0, args[1].0
                );
                let _ = writeln!(out, "  %v{} = icmp ne i8 {}, 0", dest.0, r8);
            }
            "string.trim" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_str_trim(ptr %v{})",
                    dest.0, args[0].0
                );
                block_temps.push((dest, IrType::String));
            }
            "string.reverse" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_str_reverse(ptr %v{})",
                    dest.0, args[0].0
                );
                block_temps.push((dest, IrType::String));
            }
            "string.starts_with" => {
                let r8 = self.fresh_tmp("ssw8");
                let _ = writeln!(
                    out,
                    "  {} = call i8 @veyxon_rt_str_starts_with(ptr %v{}, ptr %v{})",
                    r8, args[0].0, args[1].0
                );
                let _ = writeln!(out, "  %v{} = icmp ne i8 {}, 0", dest.0, r8);
            }
            "string.ends_with" => {
                let r8 = self.fresh_tmp("sew8");
                let _ = writeln!(
                    out,
                    "  {} = call i8 @veyxon_rt_str_ends_with(ptr %v{}, ptr %v{})",
                    r8, args[0].0, args[1].0
                );
                let _ = writeln!(out, "  %v{} = icmp ne i8 {}, 0", dest.0, r8);
            }
            "string.replace" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_str_replace(ptr %v{}, ptr %v{}, ptr %v{})",
                    dest.0, args[0].0, args[1].0, args[2].0
                );
                block_temps.push((dest, IrType::String));
            }
            "time.now" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call double @veyxon_rt_time_now({}, i64 {}, i32 {}, i32 {})",
                    dest.0, f_ptr, f_len, span.line, span.column
                );
            }
            "list.length" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call i32 @veyxon_rt_list_length(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
            }
            "list.push" => {
                let Some(mv) = get_mut_slot(out, args, arg_types) else {
                    self.unsupported_mut_target(span, &qualified);
                    return;
                };
                let val_ty = arg_types.get(1).copied().unwrap_or(IrType::Unit);
                let v_reg = format!("%v{}", args[1].0);
                let packed = self.pack_to_i64(out, &v_reg, val_ty);
                let _ = writeln!(
                    out,
                    "  call void @veyxon_rt_list_push(ptr %var_{}, i64 {})",
                    mv.0, packed
                );
            }
            "list.pop" => {
                let Some(mv) = get_mut_slot(out, args, arg_types) else {
                    self.unsupported_mut_target(span, &qualified);
                    return;
                };
                let raw = self.fresh_tmp("lpop");
                let _ = writeln!(
                    out,
                    "  {} = call i64 @veyxon_rt_list_pop(ptr %var_{}, {}, i64 {}, i32 {}, i32 {})",
                    raw, mv.0, f_ptr, f_len, span.line, span.column
                );
                let dest_reg = format!("%v{}", dest.0);
                self.unpack_from_i64(out, &raw, &dest_reg, ret_ty);
                if ret_ty.is_heap_ref() {
                    block_temps.push((dest, ret_ty));
                }
            }
            "list.remove" => {
                let Some(mv) = get_mut_slot(out, args, arg_types) else {
                    self.unsupported_mut_target(span, &qualified);
                    return;
                };
                let raw = self.fresh_tmp("lrem");
                let _ = writeln!(
                    out,
                    "  {} = call i64 @veyxon_rt_list_remove(ptr %var_{}, i32 %v{}, {}, i64 {}, i32 {}, i32 {})",
                    raw, mv.0, args[1].0, f_ptr, f_len, span.line, span.column
                );
                let dest_reg = format!("%v{}", dest.0);
                self.unpack_from_i64(out, &raw, &dest_reg, ret_ty);
                if ret_ty.is_heap_ref() {
                    block_temps.push((dest, ret_ty));
                }
            }
            "list.reverse" => {
                let Some(mv) = get_mut_slot(out, args, arg_types) else {
                    self.unsupported_mut_target(span, &qualified);
                    return;
                };
                let _ = writeln!(
                    out,
                    "  call void @veyxon_rt_list_reverse(ptr %var_{})",
                    mv.0
                );
            }
            "list.contains" => {
                let val_ty = arg_types.get(1).copied().unwrap_or(IrType::Unit);
                let v_reg = format!("%v{}", args[1].0);
                let packed = self.pack_to_i64(out, &v_reg, val_ty);
                let r8 = self.fresh_tmp("lhas");
                let _ = writeln!(
                    out,
                    "  {} = call i8 @veyxon_rt_list_contains(ptr %v{}, i64 {})",
                    r8, args[0].0, packed
                );
                let _ = writeln!(out, "  %v{} = icmp ne i8 {}, 0", dest.0, r8);
            }
            "map.set" => {
                let Some(mv) = get_mut_slot(out, args, arg_types) else {
                    self.unsupported_mut_target(span, &qualified);
                    return;
                };
                let k_ty = arg_types.get(1).copied().unwrap_or(IrType::Unit);
                let v_ty = arg_types.get(2).copied().unwrap_or(IrType::Unit);
                let k_reg = format!("%v{}", args[1].0);
                let v_reg = format!("%v{}", args[2].0);
                let k_pk = self.pack_to_i64(out, &k_reg, k_ty);
                let v_pk = self.pack_to_i64(out, &v_reg, v_ty);
                let _ = writeln!(
                    out,
                    "  call void @veyxon_rt_map_set(ptr %var_{}, i64 {}, i64 {})",
                    mv.0, k_pk, v_pk
                );
            }
            "map.get" => {
                let k_ty = arg_types.get(1).copied().unwrap_or(IrType::Unit);
                let k_reg = format!("%v{}", args[1].0);
                let k_pk = self.pack_to_i64(out, &k_reg, k_ty);
                let raw = self.fresh_tmp("mget");
                let _ = writeln!(
                    out,
                    "  {} = call i64 @veyxon_rt_map_get(ptr %v{}, i64 {}, {}, i64 {}, i32 {}, i32 {})",
                    raw, args[0].0, k_pk, f_ptr, f_len, span.line, span.column
                );
                let dest_reg = format!("%v{}", dest.0);
                self.unpack_from_i64(out, &raw, &dest_reg, ret_ty);
                if ret_ty.is_heap_ref() {
                    block_temps.push((dest, ret_ty));
                }
            }
            "map.contains" => {
                let k_ty = arg_types.get(1).copied().unwrap_or(IrType::Unit);
                let k_reg = format!("%v{}", args[1].0);
                let k_pk = self.pack_to_i64(out, &k_reg, k_ty);
                let r8 = self.fresh_tmp("mhas");
                let _ = writeln!(
                    out,
                    "  {} = call i8 @veyxon_rt_map_contains(ptr %v{}, i64 {})",
                    r8, args[0].0, k_pk
                );
                let _ = writeln!(out, "  %v{} = icmp ne i8 {}, 0", dest.0, r8);
            }
            "map.remove" => {
                let Some(mv) = get_mut_slot(out, args, arg_types) else {
                    self.unsupported_mut_target(span, &qualified);
                    return;
                };
                let k_ty = arg_types.get(1).copied().unwrap_or(IrType::Unit);
                let k_reg = format!("%v{}", args[1].0);
                let k_pk = self.pack_to_i64(out, &k_reg, k_ty);
                let r8 = self.fresh_tmp("mrem");
                let _ = writeln!(
                    out,
                    "  {} = call i8 @veyxon_rt_map_remove(ptr %var_{}, i64 {})",
                    r8, mv.0, k_pk
                );
                let _ = writeln!(out, "  %v{} = icmp ne i8 {}, 0", dest.0, r8);
            }
            "map.length" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call i32 @veyxon_rt_map_length(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
            }
            "map.keys" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_map_keys(ptr %v{})",
                    dest.0, args[0].0
                );
                if let Some(IrType::Map(k, _)) = arg_types.first().copied() {
                    block_temps.push((dest, IrType::List(elem_from_map_key(k))));
                }
            }
            "map.values" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_map_values(ptr %v{})",
                    dest.0, args[0].0
                );
                if let Some(IrType::Map(_, v)) = arg_types.first().copied() {
                    block_temps.push((dest, IrType::List(v)));
                }
            }
            "io.input" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_io_input(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
                block_temps.push((dest, IrType::String));
            }
            "convert.to_number" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call double @veyxon_rt_convert_to_number(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
            }
            "convert.to_int" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call i32 @veyxon_rt_convert_to_int(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
            }
            "convert.to_string" => match arg_types.first().copied() {
                Some(IrType::I32) => {
                    let _ = writeln!(
                        out,
                        "  %v{} = call ptr @veyxon_rt_convert_to_string_i32(i32 %v{})",
                        dest.0, args[0].0
                    );
                    block_temps.push((dest, IrType::String));
                }
                Some(IrType::I64) => {
                    let _ = writeln!(
                        out,
                        "  %v{} = call ptr @veyxon_rt_convert_to_string_i64(i64 %v{})",
                        dest.0, args[0].0
                    );
                    block_temps.push((dest, IrType::String));
                }
                Some(IrType::F32) => {
                    let _ = writeln!(
                        out,
                        "  %v{} = call ptr @veyxon_rt_convert_to_string_f32(float %v{})",
                        dest.0, args[0].0
                    );
                    block_temps.push((dest, IrType::String));
                }
                Some(IrType::F64) => {
                    let _ = writeln!(
                        out,
                        "  %v{} = call ptr @veyxon_rt_convert_to_string_f64(double %v{})",
                        dest.0, args[0].0
                    );
                    block_temps.push((dest, IrType::String));
                }
                _ => self.unsupported_std(span, &qualified),
            },
            "json.parse" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_json_parse(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
                let map_ty = match ret_ty {
                    IrType::Map(_, _) => ret_ty,
                    _ => IrType::Map(IrMapKeyType::String, IrElemType::String),
                };
                block_temps.push((dest, map_ty));
            }
            "json.stringify" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_json_stringify(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
                block_temps.push((dest, IrType::String));
            }
            "json.is_valid" => {
                let r8 = self.fresh_tmp("jvalid");
                let _ = writeln!(
                    out,
                    "  {} = call i8 @veyxon_rt_json_is_valid(ptr %v{})",
                    r8, args[0].0
                );
                let _ = writeln!(out, "  %v{} = icmp ne i8 {}, 0", dest.0, r8);
            }
            "fs.read_text" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_fs_read_text(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
                block_temps.push((dest, IrType::String));
            }
            "fs.write_text" => {
                let _ = writeln!(
                    out,
                    "  call void @veyxon_rt_fs_write_text(ptr %v{}, ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    args[0].0, args[1].0, f_ptr, f_len, span.line, span.column
                );
            }
            "fs.exists" => {
                let r8 = self.fresh_tmp("fsexists");
                let _ = writeln!(
                    out,
                    "  {} = call i8 @veyxon_rt_fs_exists(ptr %v{})",
                    r8, args[0].0
                );
                let _ = writeln!(out, "  %v{} = icmp ne i8 {}, 0", dest.0, r8);
            }
            "fs.list_dir" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_fs_list_dir(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
                block_temps.push((dest, IrType::List(IrElemType::String)));
            }
            "fs.size" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call i32 @veyxon_rt_fs_size(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
            }
            "env.get" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_env_get(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
                block_temps.push((dest, IrType::String));
            }
            "env.exists" => {
                let r8 = self.fresh_tmp("envexists");
                let _ = writeln!(
                    out,
                    "  {} = call i8 @veyxon_rt_env_exists(ptr %v{})",
                    r8, args[0].0
                );
                let _ = writeln!(out, "  %v{} = icmp ne i8 {}, 0", dest.0, r8);
            }
            "crypto.sha256_hex" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_crypto_sha256_hex(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
                block_temps.push((dest, IrType::String));
            }
            "crypto.sha512_hex" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_crypto_sha512_hex(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
                block_temps.push((dest, IrType::String));
            }
            "crypto.hmac_sha256_hex" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_crypto_hmac_sha256_hex(ptr %v{}, ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, args[1].0, f_ptr, f_len, span.line, span.column
                );
                block_temps.push((dest, IrType::String));
            }
            "crypto.random_hex" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_crypto_random_hex(i32 %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
                block_temps.push((dest, IrType::String));
            }
            "crypto.ed25519_verify" => {
                let b = self.fresh_tmp("edv");
                let _ = writeln!(
                    out,
                    "  {} = call i8 @veyxon_rt_crypto_ed25519_verify(ptr %v{}, ptr %v{}, ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    b, args[0].0, args[1].0, args[2].0, f_ptr, f_len, span.line, span.column
                );
                let _ = writeln!(out, "  %v{} = trunc i8 {} to i1", dest.0, b);
            }
            "crypto.constant_time_eq" => {
                let b = self.fresh_tmp("cteq");
                let _ = writeln!(
                    out,
                    "  {} = call i8 @veyxon_rt_crypto_constant_time_eq(ptr %v{}, ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    b, args[0].0, args[1].0, f_ptr, f_len, span.line, span.column
                );
                let _ = writeln!(out, "  %v{} = trunc i8 {} to i1", dest.0, b);
            }
            "net.resolve" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_net_resolve(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
                block_temps.push((dest, IrType::List(IrElemType::String)));
            }
            "net.tcp_send" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_net_tcp_send(ptr %v{}, i32 %v{}, ptr %v{}, i32 %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, args[1].0, args[2].0, args[3].0, f_ptr, f_len, span.line, span.column
                );
                block_temps.push((dest, IrType::String));
            }
            "net.udp_send" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_net_udp_send(ptr %v{}, i32 %v{}, ptr %v{}, i32 %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, args[1].0, args[2].0, args[3].0, f_ptr, f_len, span.line, span.column
                );
                block_temps.push((dest, IrType::String));
            }
            "http.get" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_http_get(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
                block_temps.push((dest, IrType::String));
            }
            "http.get_status" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call i32 @veyxon_rt_http_get_status(ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, f_ptr, f_len, span.line, span.column
                );
            }
            "http.get_with_timeout" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_http_get_with_timeout(ptr %v{}, i32 %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, args[1].0, f_ptr, f_len, span.line, span.column
                );
                block_temps.push((dest, IrType::String));
            }
            "http.post" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_http_post(ptr %v{}, ptr %v{}, ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, args[1].0, args[2].0, f_ptr, f_len, span.line, span.column
                );
                block_temps.push((dest, IrType::String));
            }
            "http.post_status" => {
                let _ = writeln!(
                    out,
                    "  %v{} = call i32 @veyxon_rt_http_post_status(ptr %v{}, ptr %v{}, ptr %v{}, {}, i64 {}, i32 {}, i32 {})",
                    dest.0, args[0].0, args[1].0, args[2].0, f_ptr, f_len, span.line, span.column
                );
            }
            "tensor.zeros" | "tensor.ones" => {
                let dtype_code = match ret_ty {
                    IrType::Tensor(dt) => dt.code() as i32,
                    _ => {
                        self.err(
                            "LLVM001",
                            span,
                            format!("Tensor constructor '{}' lacks a Tensor<dtype> result type.", qualified),
                            "Annotate the tensor variable with Tensor<i32>, Tensor<f32>, or Tensor<f64>.",
                        );
                        return;
                    }
                };
                let ec = self.emit_tensor_error_ctx(out, file, span);
                let shape_reg = format!("%v{}", args[0].0);
                let callee_sym = if qualified == "tensor.zeros" {
                    "veyxon_rt_tensor_zeros_list"
                } else {
                    "veyxon_rt_tensor_ones_list"
                };
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @{}(i32 {}, ptr {}, ptr {})",
                    dest.0, callee_sym, dtype_code, shape_reg, ec
                );
                block_temps.push((dest, ret_ty));
            }
            "tensor.full" => {
                let dtype_code = match ret_ty {
                    IrType::Tensor(dt) => dt.code() as i32,
                    _ => {
                        self.err(
                            "LLVM001",
                            span,
                            "Tensor constructor 'tensor.full' lacks a Tensor<dtype> result type.",
                            "Annotate the tensor variable with Tensor<i32>, Tensor<f32>, or Tensor<f64>.",
                        );
                        return;
                    }
                };
                let ec = self.emit_tensor_error_ctx(out, file, span);
                let scalar = self.fresh_tmp("tscalar");
                let _ = writeln!(out, "  {} = alloca %VeyxonScalar", scalar);
                let p0 = self.fresh_tmp("sc_dt");
                let _ = writeln!(
                    out,
                    "  {} = getelementptr inbounds %VeyxonScalar, ptr {}, i32 0, i32 0",
                    p0, scalar
                );
                let p1 = self.fresh_tmp("sc_rsv");
                let _ = writeln!(
                    out,
                    "  {} = getelementptr inbounds %VeyxonScalar, ptr {}, i32 0, i32 1",
                    p1, scalar
                );
                let p2 = self.fresh_tmp("sc_bits");
                let _ = writeln!(
                    out,
                    "  {} = getelementptr inbounds %VeyxonScalar, ptr {}, i32 0, i32 2",
                    p2, scalar
                );
                let _ = writeln!(out, "  store i32 0, ptr {}", p1);
                match arg_types.get(1).copied().unwrap_or(IrType::Unit) {
                    IrType::I32 => {
                        let bits = self.fresh_tmp("fullbits");
                        let _ = writeln!(out, "  {} = zext i32 %v{} to i64", bits, args[1].0);
                        let _ = writeln!(out, "  store i32 0, ptr {}", p0);
                        let _ = writeln!(out, "  store i64 {}, ptr {}", bits, p2);
                    }
                    IrType::F64 => {
                        let bits = self.fresh_tmp("fullbits");
                        let _ = writeln!(out, "  {} = bitcast double %v{} to i64", bits, args[1].0);
                        let _ = writeln!(out, "  store i32 2, ptr {}", p0);
                        let _ = writeln!(out, "  store i64 {}, ptr {}", bits, p2);
                    }
                    _ => {
                        self.err(
                            "LLVM001",
                            span,
                            "tensor.full fill value must be i32 or f64.",
                            "Pass an integer or f64 fill value.",
                        );
                        return;
                    }
                }
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_tensor_full_list(i32 {}, ptr %v{}, ptr {}, ptr {})",
                    dest.0, dtype_code, args[0].0, scalar, ec
                );
                block_temps.push((dest, ret_ty));
            }
            "tensor.from_list" => {
                let dtype_code = match ret_ty {
                    IrType::Tensor(dt) => dt.code() as i32,
                    _ => {
                        self.err(
                            "LLVM001",
                            span,
                            "Tensor constructor 'tensor.from_list' lacks a Tensor<dtype> result type.",
                            "Annotate the tensor variable with Tensor<i32>, Tensor<f32>, or Tensor<f64>.",
                        );
                        return;
                    }
                };
                let ec = self.emit_tensor_error_ctx(out, file, span);
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_tensor_from_list(i32 {}, ptr %v{}, ptr %v{}, ptr {})",
                    dest.0, dtype_code, args[0].0, args[1].0, ec
                );
                block_temps.push((dest, ret_ty));
            }
            "tensor.to_f32" | "tensor.to_f64" => {
                let ec = self.emit_tensor_error_ctx(out, file, span);
                let callee_sym = if qualified == "tensor.to_f32" {
                    "veyxon_rt_tensor_to_f32"
                } else {
                    "veyxon_rt_tensor_to_f64"
                };
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @{}(ptr %v{}, ptr {})",
                    dest.0, callee_sym, args[0].0, ec
                );
                block_temps.push((dest, ret_ty));
            }
            "tensor.add" | "tensor.sub" | "tensor.mul" | "tensor.div" | "tensor.matmul" => {
                let ec = self.emit_tensor_error_ctx(out, file, span);
                let callee_sym = match qualified.as_str() {
                    "tensor.add" => "veyxon_rt_tensor_add",
                    "tensor.sub" => "veyxon_rt_tensor_sub",
                    "tensor.mul" => "veyxon_rt_tensor_mul",
                    "tensor.div" => "veyxon_rt_tensor_div",
                    _ => "veyxon_rt_tensor_matmul",
                };
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @{}(ptr %v{}, ptr %v{}, ptr {})",
                    dest.0, callee_sym, args[0].0, args[1].0, ec
                );
                block_temps.push((dest, ret_ty));
            }
            "tensor.reshape" => {
                let ec = self.emit_tensor_error_ctx(out, file, span);
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_tensor_reshape_list(ptr %v{}, ptr %v{}, ptr {})",
                    dest.0, args[0].0, args[1].0, ec
                );
                block_temps.push((dest, ret_ty));
            }
            "tensor.sum" => {
                let ec = self.emit_tensor_error_ctx(out, file, span);
                let scalar = self.fresh_tmp("sumscalar");
                let _ = writeln!(out, "  {} = alloca %VeyxonScalar", scalar);
                let _ = writeln!(
                    out,
                    "  call void @veyxon_rt_tensor_sum(ptr %v{}, ptr {}, ptr {})",
                    args[0].0, scalar, ec
                );
                let pb = self.fresh_tmp("sum_bits");
                let _ = writeln!(
                    out,
                    "  {} = getelementptr inbounds %VeyxonScalar, ptr {}, i32 0, i32 2",
                    pb, scalar
                );
                let bits = self.fresh_tmp("sumbits");
                let _ = writeln!(out, "  {} = load i64, ptr {}", bits, pb);
                match ret_ty {
                    IrType::I32 => {
                        let _ = writeln!(out, "  %v{} = trunc i64 {} to i32", dest.0, bits);
                    }
                    IrType::F64 => {
                        let _ = writeln!(out, "  %v{} = bitcast i64 {} to double", dest.0, bits);
                    }
                    _ => {
                        self.err(
                            "LLVM001",
                            span,
                            "tensor.sum result must be i32 or f64.",
                            "Check tensor dtype.",
                        );
                    }
                }
            }
            "tensor.shape" => {
                let ec = self.emit_tensor_error_ctx(out, file, span);
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_tensor_shape_list(ptr %v{}, ptr {})",
                    dest.0, args[0].0, ec
                );
                block_temps.push((dest, IrType::List(IrElemType::I32)));
            }
            "tensor.rank" | "tensor.numel" => {
                let ec = self.emit_tensor_error_ctx(out, file, span);
                let callee_sym = if qualified == "tensor.rank" {
                    "veyxon_rt_tensor_rank"
                } else {
                    "veyxon_rt_tensor_numel"
                };
                let _ = writeln!(
                    out,
                    "  %v{} = call i32 @{}(ptr %v{}, ptr {})",
                    dest.0, callee_sym, args[0].0, ec
                );
            }
            "tensor.dtype" => {
                let ec = self.emit_tensor_error_ctx(out, file, span);
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_tensor_dtype_name(ptr %v{}, ptr {})",
                    dest.0, args[0].0, ec
                );
                block_temps.push((dest, IrType::String));
            }
            "tensor.at" => {
                let ec = self.emit_tensor_error_ctx(out, file, span);
                let scalar = self.fresh_tmp("atscalar");
                let _ = writeln!(out, "  {} = alloca %VeyxonScalar", scalar);
                let _ = writeln!(
                    out,
                    "  call void @veyxon_rt_tensor_at_list(ptr %v{}, ptr %v{}, ptr {}, ptr {})",
                    args[0].0, args[1].0, scalar, ec
                );
                let pb = self.fresh_tmp("at_bits");
                let _ = writeln!(
                    out,
                    "  {} = getelementptr inbounds %VeyxonScalar, ptr {}, i32 0, i32 2",
                    pb, scalar
                );
                let bits = self.fresh_tmp("atbits");
                let _ = writeln!(out, "  {} = load i64, ptr {}", bits, pb);
                match ret_ty {
                    IrType::I32 => {
                        let _ = writeln!(out, "  %v{} = trunc i64 {} to i32", dest.0, bits);
                    }
                    IrType::F64 => {
                        let _ = writeln!(out, "  %v{} = bitcast i64 {} to double", dest.0, bits);
                    }
                    _ => {
                        self.err(
                            "LLVM001",
                            span,
                            "tensor.at result must be i32 or f64.",
                            "Check tensor dtype.",
                        );
                    }
                }
            }
            _ => self.unsupported_std(span, &qualified),
        }
    }

    fn unsupported_std(&mut self, span: Span, qualified: &str) {
        self.err(
            "LLVM001",
            span,
            format!(
                "Standard library function '{}' is not supported by native codegen.",
                qualified
            ),
            "Run with 'veyxon <file.ve>' or 'veyxon vm <file.ve>'.",
        );
    }

    fn unsupported_mut_target(&mut self, span: Span, qualified: &str) {
        self.err(
            "LLVM001",
            span,
            format!(
                "Mutating call '{}' requires a mutable 'var' collection variable.",
                qualified
            ),
            "Store the collection in a 'var' binding before mutating it.",
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_binary(
        &mut self,
        out: &mut String,
        dest: ValueId,
        op: IrBinOp,
        left: ValueId,
        right: ValueId,
        operand_ty: IrType,
        file: &str,
        span: Span,
    ) -> bool {
        match (operand_ty, op) {
            (IrType::I32 | IrType::I64, IrBinOp::Add | IrBinOp::Sub | IrBinOp::Mul) => {
                let ty = llvm_type_name(operand_ty).unwrap();
                let is64 = operand_ty == IrType::I64;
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
                let pair = self.fresh_tmp("ovf_pair");
                let bit = self.fresh_tmp("ovf_bit");
                let trap_bb = self.fresh_block("ovf_trap");
                let ok_bb = self.fresh_block("ovf_ok");
                let _ = writeln!(
                    out,
                    "  {} = call {{ {}, i1 }} {}({} %v{}, {} %v{})",
                    pair, ty, intr, ty, left.0, ty, right.0
                );
                let _ = writeln!(out, "  {} = extractvalue {{ {}, i1 }} {}, 1", bit, ty, pair);
                let _ = writeln!(out, "  br i1 {}, label %{}, label %{}", bit, trap_bb, ok_bb);
                let _ = writeln!(out, "{}:", trap_bb);
                let op_name = match op {
                    IrBinOp::Add => "+",
                    IrBinOp::Sub => "-",
                    IrBinOp::Mul => "*",
                    _ => "arith",
                };
                self.emit_overflow_trap(out, file, span, op_name);
                let _ = writeln!(out, "{}:", ok_bb);
                let _ = writeln!(
                    out,
                    "  %v{} = extractvalue {{ {}, i1 }} {}, 0",
                    dest.0, ty, pair
                );
                false
            }
            (IrType::I32 | IrType::I64, IrBinOp::Div | IrBinOp::Mod) => {
                let ty = llvm_type_name(operand_ty).unwrap();
                let min_lit = if operand_ty == IrType::I64 {
                    "-9223372036854775808"
                } else {
                    "-2147483648"
                };
                let is_mod = matches!(op, IrBinOp::Mod);
                let z_cmp = self.fresh_tmp("is_zero");
                let z_trap = self.fresh_block("divz_trap");
                let chk_min = self.fresh_block("div_chk_min");
                let ovf_trap = self.fresh_block("div_ovf_trap");
                let ok_bb = self.fresh_block("div_ok");

                let _ = writeln!(out, "  {} = icmp eq {} %v{}, 0", z_cmp, ty, right.0);
                let _ = writeln!(
                    out,
                    "  br i1 {}, label %{}, label %{}",
                    z_cmp, z_trap, chk_min
                );
                let _ = writeln!(out, "{}:", z_trap);
                self.emit_div_zero_trap(out, file, span, is_mod);

                let _ = writeln!(out, "{}:", chk_min);
                let l_min = self.fresh_tmp("l_min");
                let r_neg1 = self.fresh_tmp("r_neg1");
                let both_ovf = self.fresh_tmp("div_ovf");
                let _ = writeln!(
                    out,
                    "  {} = icmp eq {} %v{}, {}",
                    l_min, ty, left.0, min_lit
                );
                let _ = writeln!(out, "  {} = icmp eq {} %v{}, -1", r_neg1, ty, right.0);
                let _ = writeln!(out, "  {} = and i1 {}, {}", both_ovf, l_min, r_neg1);
                let _ = writeln!(
                    out,
                    "  br i1 {}, label %{}, label %{}",
                    both_ovf, ovf_trap, ok_bb
                );
                let _ = writeln!(out, "{}:", ovf_trap);
                self.emit_overflow_trap(out, file, span, if is_mod { "%" } else { "/" });

                let _ = writeln!(out, "{}:", ok_bb);
                let llvm_op = if is_mod { "srem" } else { "sdiv" };
                let _ = writeln!(
                    out,
                    "  %v{} = {} {} %v{}, %v{}",
                    dest.0, llvm_op, ty, left.0, right.0
                );
                false
            }
            (IrType::I32 | IrType::I64, op) => {
                let ty = llvm_type_name(operand_ty).unwrap();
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
                false
            }
            (IrType::F32 | IrType::F64, IrBinOp::Add | IrBinOp::Sub | IrBinOp::Mul) => {
                let ty = llvm_type_name(operand_ty).unwrap();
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
                false
            }
            (IrType::F32 | IrType::F64, IrBinOp::Div | IrBinOp::Mod) => {
                let ty = llvm_type_name(operand_ty).unwrap();
                let zero_lit = if operand_ty == IrType::F32 {
                    "0x00000000"
                } else {
                    "0x0000000000000000"
                };
                let is_mod = matches!(op, IrBinOp::Mod);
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
                self.emit_div_zero_trap(out, file, span, is_mod);
                let _ = writeln!(out, "{}:", ok_bb);
                let llvm_op = if is_mod { "frem" } else { "fdiv" };
                let _ = writeln!(
                    out,
                    "  %v{} = {} {} %v{}, %v{}",
                    dest.0, llvm_op, ty, left.0, right.0
                );
                false
            }
            (IrType::F32 | IrType::F64, op) => {
                let ty = llvm_type_name(operand_ty).unwrap();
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
                false
            }
            (IrType::Bool, IrBinOp::Eq | IrBinOp::NotEq) => {
                let pred = if op == IrBinOp::Eq { "eq" } else { "ne" };
                let _ = writeln!(
                    out,
                    "  %v{} = icmp {} i1 %v{}, %v{}",
                    dest.0, pred, left.0, right.0
                );
                false
            }
            (IrType::String, IrBinOp::Add) => {
                let _ = writeln!(
                    out,
                    "  %v{} = call ptr @veyxon_rt_str_concat(ptr %v{}, ptr %v{})",
                    dest.0, left.0, right.0
                );
                true
            }
            (IrType::String, IrBinOp::Eq | IrBinOp::NotEq) => {
                let eq = self.fresh_tmp("seq");
                let _ = writeln!(
                    out,
                    "  {} = call i8 @veyxon_rt_str_eq(ptr %v{}, ptr %v{})",
                    eq, left.0, right.0
                );
                let pred = if op == IrBinOp::Eq { "ne" } else { "eq" };
                let _ = writeln!(out, "  %v{} = icmp {} i8 {}, 0", dest.0, pred, eq);
                false
            }
            (IrType::List(_), IrBinOp::Eq | IrBinOp::NotEq) => {
                let eq = self.fresh_tmp("leq");
                let _ = writeln!(
                    out,
                    "  {} = call i8 @veyxon_rt_list_eq(ptr %v{}, ptr %v{})",
                    eq, left.0, right.0
                );
                let pred = if op == IrBinOp::Eq { "ne" } else { "eq" };
                let _ = writeln!(out, "  %v{} = icmp {} i8 {}, 0", dest.0, pred, eq);
                false
            }
            (IrType::Map(_, _), IrBinOp::Eq | IrBinOp::NotEq) => {
                let eq = self.fresh_tmp("meq");
                let _ = writeln!(
                    out,
                    "  {} = call i8 @veyxon_rt_map_eq(ptr %v{}, ptr %v{})",
                    eq, left.0, right.0
                );
                let pred = if op == IrBinOp::Eq { "ne" } else { "eq" };
                let _ = writeln!(out, "  %v{} = icmp {} i8 {}, 0", dest.0, pred, eq);
                false
            }
            _ => {
                self.err(
                    "LLVM001",
                    span,
                    format!(
                        "Unsupported binary operation '{}' on '{}' in native backend.",
                        op, operand_ty
                    ),
                    "Check types or execute with 'veyxon <file.ve>' / 'veyxon vm <file.ve>'.",
                );
                false
            }
        }
    }

    fn emit_div_zero_trap(&mut self, out: &mut String, file: &str, span: Span, is_mod: bool) {
        let (f_ptr, f_len) = self.string_const_ptr_len(file);
        let _ = writeln!(
            out,
            "  call void @veyxon_rt_trap_div_zero({}, i64 {}, i32 {}, i32 {}, i8 {})",
            f_ptr,
            f_len,
            span.line,
            span.column,
            if is_mod { 1 } else { 0 }
        );
        let _ = writeln!(out, "  unreachable");
    }

    fn emit_overflow_trap(&mut self, out: &mut String, file: &str, span: Span, op: &str) {
        let (f_ptr, f_len) = self.string_const_ptr_len(file);
        let (o_ptr, o_len) = self.string_const_ptr_len(op);
        let _ = writeln!(
            out,
            "  call void @veyxon_rt_trap_overflow({}, i64 {}, i32 {}, i32 {}, {}, i64 {})",
            f_ptr, f_len, span.line, span.column, o_ptr, o_len
        );
        let _ = writeln!(out, "  unreachable");
    }
}

/// Lower a validated `IrProgram` into textual LLVM IR (without DWARF debug metadata).
pub fn emit_llvm_ir(
    program: &IrProgram,
    target_triple: &str,
) -> Result<LlvmModule, Vec<Diagnostic>> {
    emit_llvm_ir_with_debug(program, target_triple, false)
}

pub const DEFAULT_DENY_POLICY_WIRE: &str = "VEYXON_NET_POLICY_V1\npolicy=deny\nallow_private=0\nallow_dns=0\nallow_http=0\nallow_tcp=0\nallow_udp=0\nallow_redirects=0\nallow_wildcards=0\nallow_any_public=0\nallow=\ndeny=\n";

/// Lower a validated `IrProgram` into textual LLVM IR with explicit debug info and network policy.
pub fn emit_llvm_ir_with_debug(
    program: &IrProgram,
    target_triple: &str,
    debug_info: bool,
) -> Result<LlvmModule, Vec<Diagnostic>> {
    emit_llvm_ir_with_debug_and_policy(program, target_triple, debug_info, DEFAULT_DENY_POLICY_WIRE)
}

/// Lower a validated `IrProgram` into textual LLVM IR with explicit debug metadata and embedded policy.
pub fn emit_llvm_ir_with_debug_and_policy(
    program: &IrProgram,
    target_triple: &str,
    debug_info: bool,
    net_policy_blob: &str,
) -> Result<LlvmModule, Vec<Diagnostic>> {
    validate_program(program)?;

    let mut cg = Codegen::new(&program.entry_file, target_triple, program, debug_info);
    let mut fn_defs = String::new();
    for f in &program.functions {
        fn_defs.push_str(&cg.emit_function(f));
    }

    if !cg.diagnostics.is_empty() {
        return Err(cg.diagnostics);
    }

    let mut ir = String::new();
    let _ = writeln!(ir, "; VEYXON LLVM IR (entry: {})", program.entry_file);
    let _ = writeln!(
        ir,
        "source_filename = \"{}\"",
        escape_di_str(&program.entry_file.replace('\\', "/"))
    );
    let _ = writeln!(ir, "target triple = \"{}\"", cg.target_triple);
    let _ = writeln!(ir, "%VeyxonStrObj = type {{ i64, i64, i64, ptr }}");
    let _ = writeln!(ir, "%VeyxonErrCtx = type {{ ptr, i64, i32, i32 }}");
    let _ = writeln!(ir, "%VeyxonScalar = type {{ i32, i32, i64 }}\n");

    // Declarations for `veyxon-rt-native` C-ABI functions.
    let _ = writeln!(ir, "declare void @veyxon_rt_init()");
    let _ = writeln!(ir, "declare void @veyxon_rt_init_net_policy(ptr, i64)");
    let _ = writeln!(ir, "declare void @veyxon_rt_shutdown()");
    let _ = writeln!(ir, "declare void @veyxon_rt_show_i32(i32)");
    let _ = writeln!(ir, "declare void @veyxon_rt_show_i64(i64)");
    let _ = writeln!(ir, "declare void @veyxon_rt_show_f32(float)");
    let _ = writeln!(ir, "declare void @veyxon_rt_show_f64(double)");
    let _ = writeln!(ir, "declare void @veyxon_rt_show_bool(i8)");
    let _ = writeln!(ir, "declare void @veyxon_rt_show_str(ptr)");
    let _ = writeln!(ir, "declare void @veyxon_rt_show_list(ptr)");
    let _ = writeln!(ir, "declare void @veyxon_rt_show_map(ptr)");
    let _ = writeln!(ir, "declare void @veyxon_rt_show_tensor(ptr)");
    let _ = writeln!(ir, "declare void @veyxon_rt_sb_push_tensor(ptr, ptr)");
    let _ = writeln!(ir, "declare void @veyxon_rt_tensor_retain(ptr)");
    let _ = writeln!(ir, "declare void @veyxon_rt_tensor_release(ptr)");
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_tensor_zeros_list(i32, ptr, ptr)"
    );
    let _ = writeln!(ir, "declare ptr @veyxon_rt_tensor_ones_list(i32, ptr, ptr)");
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_tensor_full_list(i32, ptr, ptr, ptr)"
    );
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_tensor_from_list(i32, ptr, ptr, ptr)"
    );
    let _ = writeln!(ir, "declare ptr @veyxon_rt_tensor_to_f32(ptr, ptr)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_tensor_to_f64(ptr, ptr)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_tensor_add(ptr, ptr, ptr)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_tensor_sub(ptr, ptr, ptr)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_tensor_mul(ptr, ptr, ptr)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_tensor_div(ptr, ptr, ptr)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_tensor_matmul(ptr, ptr, ptr)");
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_tensor_reshape_list(ptr, ptr, ptr)"
    );
    let _ = writeln!(ir, "declare void @veyxon_rt_tensor_sum(ptr, ptr, ptr)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_tensor_shape_list(ptr, ptr)");
    let _ = writeln!(ir, "declare i32 @veyxon_rt_tensor_rank(ptr, ptr)");
    let _ = writeln!(ir, "declare i32 @veyxon_rt_tensor_numel(ptr, ptr)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_tensor_dtype_name(ptr, ptr)");
    let _ = writeln!(
        ir,
        "declare void @veyxon_rt_tensor_at_list(ptr, ptr, ptr, ptr)"
    );
    let _ = writeln!(ir, "declare void @veyxon_rt_str_retain(ptr)");
    let _ = writeln!(ir, "declare void @veyxon_rt_str_release(ptr)");
    let _ = writeln!(ir, "declare i8 @veyxon_rt_str_eq(ptr, ptr)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_str_concat(ptr, ptr)");
    let _ = writeln!(
        ir,
        "declare i32 @veyxon_rt_str_len(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(ir, "declare ptr @veyxon_rt_str_upper(ptr)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_str_lower(ptr)");
    let _ = writeln!(ir, "declare i8 @veyxon_rt_str_contains(ptr, ptr)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_str_trim(ptr)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_str_reverse(ptr)");
    let _ = writeln!(ir, "declare i8 @veyxon_rt_str_starts_with(ptr, ptr)");
    let _ = writeln!(ir, "declare i8 @veyxon_rt_str_ends_with(ptr, ptr)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_str_replace(ptr, ptr, ptr)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_sb_new()");
    let _ = writeln!(ir, "declare void @veyxon_rt_sb_push_lit(ptr, ptr, i64)");
    let _ = writeln!(ir, "declare void @veyxon_rt_sb_push_str(ptr, ptr)");
    let _ = writeln!(ir, "declare void @veyxon_rt_sb_push_i32(ptr, i32)");
    let _ = writeln!(ir, "declare void @veyxon_rt_sb_push_i64(ptr, i64)");
    let _ = writeln!(ir, "declare void @veyxon_rt_sb_push_f32(ptr, float)");
    let _ = writeln!(ir, "declare void @veyxon_rt_sb_push_f64(ptr, double)");
    let _ = writeln!(ir, "declare void @veyxon_rt_sb_push_bool(ptr, i8)");
    let _ = writeln!(ir, "declare void @veyxon_rt_sb_push_list(ptr, ptr)");
    let _ = writeln!(ir, "declare void @veyxon_rt_sb_push_map(ptr, ptr)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_sb_finish(ptr)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_list_new(i8, i64)");
    let _ = writeln!(ir, "declare void @veyxon_rt_list_retain(ptr)");
    let _ = writeln!(ir, "declare void @veyxon_rt_list_release(ptr)");
    let _ = writeln!(ir, "declare i8 @veyxon_rt_list_eq(ptr, ptr)");
    let _ = writeln!(
        ir,
        "declare i32 @veyxon_rt_list_length(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare i64 @veyxon_rt_list_get(ptr, i32, ptr, i64, i32, i32)"
    );
    let _ = writeln!(ir, "declare void @veyxon_rt_list_push(ptr, i64)");
    let _ = writeln!(
        ir,
        "declare void @veyxon_rt_list_set(ptr, i32, i64, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare i64 @veyxon_rt_list_pop(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare i64 @veyxon_rt_list_remove(ptr, i32, ptr, i64, i32, i32)"
    );
    let _ = writeln!(ir, "declare void @veyxon_rt_list_reverse(ptr)");
    let _ = writeln!(ir, "declare i8 @veyxon_rt_list_contains(ptr, i64)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_map_new(i8, i8)");
    let _ = writeln!(ir, "declare void @veyxon_rt_map_retain(ptr)");
    let _ = writeln!(ir, "declare void @veyxon_rt_map_release(ptr)");
    let _ = writeln!(ir, "declare i8 @veyxon_rt_map_eq(ptr, ptr)");
    let _ = writeln!(ir, "declare void @veyxon_rt_map_set(ptr, i64, i64)");
    let _ = writeln!(
        ir,
        "declare i64 @veyxon_rt_map_get(ptr, i64, ptr, i64, i32, i32)"
    );
    let _ = writeln!(ir, "declare i8 @veyxon_rt_map_contains(ptr, i64)");
    let _ = writeln!(ir, "declare i8 @veyxon_rt_map_remove(ptr, i64)");
    let _ = writeln!(
        ir,
        "declare i32 @veyxon_rt_map_length(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(ir, "declare ptr @veyxon_rt_map_keys(ptr)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_map_values(ptr)");
    let _ = writeln!(
        ir,
        "declare i32 @veyxon_rt_math_abs_i32(i32, ptr, i64, i32, i32) cold"
    );
    let _ = writeln!(
        ir,
        "declare i64 @veyxon_rt_math_abs_i64(i64, ptr, i64, i32, i32) cold"
    );
    let _ = writeln!(ir, "declare float @veyxon_rt_math_abs_f32(float)");
    let _ = writeln!(ir, "declare double @veyxon_rt_math_abs_f64(double)");
    let _ = writeln!(ir, "declare i32 @veyxon_rt_math_min_i32(i32, i32)");
    let _ = writeln!(ir, "declare double @veyxon_rt_math_min_f64(double, double)");
    let _ = writeln!(ir, "declare i32 @veyxon_rt_math_max_i32(i32, i32)");
    let _ = writeln!(ir, "declare double @veyxon_rt_math_max_f64(double, double)");
    let _ = writeln!(
        ir,
        "declare double @veyxon_rt_math_sqrt_i32(i32, ptr, i64, i32, i32) cold"
    );
    let _ = writeln!(
        ir,
        "declare double @veyxon_rt_math_sqrt_i64(i64, ptr, i64, i32, i32) cold"
    );
    let _ = writeln!(
        ir,
        "declare double @veyxon_rt_math_sqrt_f32(float, ptr, i64, i32, i32) cold"
    );
    let _ = writeln!(
        ir,
        "declare double @veyxon_rt_math_sqrt_f64(double, ptr, i64, i32, i32) cold"
    );
    let _ = writeln!(
        ir,
        "declare double @veyxon_rt_math_pow_f64(double, double, ptr, i64, i32, i32)"
    );
    let _ = writeln!(ir, "declare double @veyxon_rt_time_now(ptr, i64, i32, i32)");
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_io_input(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare double @veyxon_rt_convert_to_number(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare i32 @veyxon_rt_convert_to_int(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(ir, "declare ptr @veyxon_rt_convert_to_string_i32(i32)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_convert_to_string_i64(i64)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_convert_to_string_f32(float)");
    let _ = writeln!(ir, "declare ptr @veyxon_rt_convert_to_string_f64(double)");
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_json_parse(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_json_stringify(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(ir, "declare i8 @veyxon_rt_json_is_valid(ptr)");
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_fs_read_text(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare void @veyxon_rt_fs_write_text(ptr, ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(ir, "declare i8 @veyxon_rt_fs_exists(ptr)");
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_fs_list_dir(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare i32 @veyxon_rt_fs_size(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_env_get(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(ir, "declare i8 @veyxon_rt_env_exists(ptr)");
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_crypto_sha256_hex(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_crypto_sha512_hex(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_crypto_hmac_sha256_hex(ptr, ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_crypto_random_hex(i32, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare i8 @veyxon_rt_crypto_ed25519_verify(ptr, ptr, ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare i8 @veyxon_rt_crypto_constant_time_eq(ptr, ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_net_resolve(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_net_tcp_send(ptr, i32, ptr, i32, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_net_udp_send(ptr, i32, ptr, i32, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_http_get(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare i32 @veyxon_rt_http_get_status(ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_http_get_with_timeout(ptr, i32, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare ptr @veyxon_rt_http_post(ptr, ptr, ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare i32 @veyxon_rt_http_post_status(ptr, ptr, ptr, ptr, i64, i32, i32)"
    );
    let _ = writeln!(
        ir,
        "declare void @veyxon_rt_trap_div_zero(ptr, i64, i32, i32, i8) cold noreturn"
    );
    let _ = writeln!(
        ir,
        "declare void @veyxon_rt_trap_overflow(ptr, i64, i32, i32, ptr, i64) cold noreturn"
    );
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
    if cg.needs_minnum_f32 {
        let _ = writeln!(ir, "declare float @llvm.minnum.f32(float, float)");
    }
    if cg.needs_maxnum_f32 {
        let _ = writeln!(ir, "declare float @llvm.maxnum.f32(float, float)");
    }
    if cg.needs_fabs_f64 {
        let _ = writeln!(ir, "declare double @llvm.fabs.f64(double)");
    }
    if cg.needs_minnum_f64 {
        let _ = writeln!(ir, "declare double @llvm.minnum.f64(double, double)");
    }
    if cg.needs_maxnum_f64 {
        let _ = writeln!(ir, "declare double @llvm.maxnum.f64(double, double)");
    }
    if cg.needs_sqrt_f64 {
        let _ = writeln!(ir, "declare double @llvm.sqrt.f64(double)");
    }
    if cg.dbg.is_some() {
        let _ = writeln!(
            ir,
            "declare void @llvm.dbg.declare(metadata, metadata, metadata)"
        );
    }
    let _ = writeln!(ir);

    // Immortal constant empty string object (`rc = -1`).
    let _ = writeln!(
        ir,
        "@.str_obj_empty = private constant %VeyxonStrObj {{ i64 -1, i64 0, i64 0, ptr null }}"
    );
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
            "@.str_obj.{} = private constant %VeyxonStrObj {{ i64 -1, i64 {}, i64 0, ptr @.str.{} }}",
            idx,
            s.len(),
            idx
        );
    }
    let _ = writeln!(ir);

    let policy_bytes = net_policy_blob.as_bytes();
    let escaped_policy = escape_llvm_bytes(policy_bytes);
    let _ = writeln!(
        ir,
        "@__veyxon_net_policy = private unnamed_addr constant [{} x i8] c\"{}\", align 1",
        policy_bytes.len(),
        escaped_policy
    );

    ir.push_str(&fn_defs);

    let entry_ret = program
        .functions
        .iter()
        .find(|f| f.id == program.entry_func)
        .map(|f| f.return_type)
        .unwrap_or(IrType::Unit);
    if entry_ret != IrType::Unit {
        return Err(vec![Diagnostic::error(
            "LLVM001",
            &program.entry_file,
            Span::new(1, 1, 1),
            "Entry function must return Unit for native compilation.",
            "Remove top-level return values before building a native executable.",
        )]);
    }
    let main_dbg = cg.dbg.as_mut().map(|dbg| {
        let (sp, _) = dbg.subprogram("main", "main", &program.entry_file, 1, &[], IrType::I32);
        let loc = dbg.loc(sp, Span::new(1, 1, 1));
        (sp, loc)
    });

    if let Some((sp, loc)) = main_dbg {
        let _ = writeln!(ir, "define i32 @main() nounwind !dbg !{} {{", sp);
        let _ = writeln!(ir, "entry:");
        let _ = writeln!(ir, "  call void @veyxon_rt_init(), !dbg !{}", loc);
        let _ = writeln!(
            ir,
            "  call void @veyxon_rt_init_net_policy(ptr @__veyxon_net_policy, i64 {}), !dbg !{}",
            policy_bytes.len(),
            loc
        );
        let _ = writeln!(ir, "  call void @vy_entry(), !dbg !{}", loc);
        let _ = writeln!(ir, "  call void @veyxon_rt_shutdown(), !dbg !{}", loc);
        let _ = writeln!(ir, "  ret i32 0, !dbg !{}", loc);
        let _ = writeln!(ir, "}}");
    } else {
        let _ = writeln!(ir, "define i32 @main() nounwind {{");
        let _ = writeln!(ir, "entry:");
        let _ = writeln!(ir, "  call void @veyxon_rt_init()");
        let _ = writeln!(
            ir,
            "  call void @veyxon_rt_init_net_policy(ptr @__veyxon_net_policy, i64 {})",
            policy_bytes.len()
        );
        let _ = writeln!(ir, "  call void @vy_entry()");
        let _ = writeln!(ir, "  call void @veyxon_rt_shutdown()");
        let _ = writeln!(ir, "  ret i32 0");
        let _ = writeln!(ir, "}}");
    }

    if let Some(dbg) = cg.dbg {
        let _ = writeln!(ir, "\n!llvm.dbg.cu = !{{!{}}}", dbg.cu_id);
        let _ = writeln!(
            ir,
            "!llvm.module.flags = !{{!{}, !{}}}",
            dbg.dwarf_ver_id, dbg.dbg_ver_id
        );
        let _ = writeln!(ir);
        for def in dbg.defs {
            let _ = writeln!(ir, "{}", def);
        }
    }

    Ok(LlvmModule {
        entry_file: program.entry_file.clone(),
        target_triple: cg.target_triple.to_string(),
        llvm_ir: ir,
        function_count: program.functions.len(),
        debug_info,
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
