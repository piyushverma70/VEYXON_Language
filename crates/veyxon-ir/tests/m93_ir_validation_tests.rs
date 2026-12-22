use veyxon_diag::Span;
use veyxon_ir::{
    compile_to_ir, validate_program, BlockId, FuncId, IrBasicBlock, IrBinOp, IrConst, IrElemType,
    IrFunction, IrInst, IrInstKind, IrInterpPart, IrMapKeyType, IrParam, IrProgram, IrTerminator,
    IrType, IrVarInfo, TensorDtype, ValueId, VarId,
};
use veyxon_syntax::parse;

fn c_i32(dest: ValueId, n: i32) -> IrInstKind {
    IrInstKind::Const {
        dest,
        ty: IrType::I32,
        value: IrConst::I32(n),
    }
}
fn c_f64(dest: ValueId, n: f64) -> IrInstKind {
    IrInstKind::Const {
        dest,
        ty: IrType::F64,
        value: IrConst::F64(n),
    }
}
fn c_string(dest: ValueId, s: &str) -> IrInstKind {
    IrInstKind::Const {
        dest,
        ty: IrType::String,
        value: IrConst::String(s.into()),
    }
}
fn c_unit(dest: ValueId) -> IrInstKind {
    IrInstKind::Const {
        dest,
        ty: IrType::Unit,
        value: IrConst::Unit,
    }
}
fn make_list(dest: ValueId, elem_ty: IrElemType, elements: Vec<ValueId>) -> IrInstKind {
    IrInstKind::MakeList {
        dest,
        elem_ty,
        elements,
    }
}
fn make_map(dest: ValueId, key_ty: IrMapKeyType, val_ty: IrElemType) -> IrInstKind {
    IrInstKind::MakeMap {
        dest,
        key_ty,
        val_ty,
    }
}
fn stdcall(
    dest: ValueId,
    module: &str,
    func: &str,
    args: Vec<ValueId>,
    arg_types: Vec<IrType>,
    mut_var: Option<VarId>,
    ty: IrType,
) -> IrInstKind {
    IrInstKind::StdCall {
        dest,
        module: module.into(),
        func: func.into(),
        args,
        arg_types,
        mut_var,
        ty,
    }
}
fn ret_none() -> IrTerminator {
    IrTerminator::Return {
        value: None,
        span: Span::new(20, 1, 1),
    }
}
fn one_block_ir(std_modules: Vec<&str>, vars: Vec<IrVarInfo>, insts: Vec<IrInstKind>) -> IrProgram {
    IrProgram {
        entry_file: "unit.vy".into(),
        std_modules: std_modules.into_iter().map(str::to_string).collect(),
        entry_func: FuncId(0),
        func_files: Default::default(),
        functions: vec![IrFunction {
            id: FuncId(0),
            name: "__main".into(),
            params: vec![],
            return_type: IrType::Unit,
            vars,
            entry: BlockId(0),
            span: Span::new(1, 1, 1),
            blocks: vec![IrBasicBlock {
                id: BlockId(0),
                label: "entry".into(),
                insts: insts
                    .into_iter()
                    .enumerate()
                    .map(|(i, kind)| IrInst {
                        kind,
                        span: Span::new(i + 1, 1, 1),
                    })
                    .collect(),
                terminator: Some(ret_none()),
            }],
        }],
    }
}
fn var(id: u32, name: &str, mutable: bool, ty: IrType) -> IrVarInfo {
    IrVarInfo {
        id: VarId(id),
        name: name.into(),
        mutable,
        ty,
        span: Span::new(1, 1, 1),
    }
}
fn assert_err(ir: &IrProgram, code: &str, needle: &str) {
    let errs = validate_program(ir).expect_err("IR validation must reject malformed program");
    assert!(
        errs.iter()
            .any(|d| d.code == code && d.message.contains(needle)),
        "expected {:?} containing {:?}, got {:?}",
        code,
        needle,
        errs
    );
}

#[test]
fn ir_validator_accepts_valid_stdcalls_collections_maps_and_tensors() {
    let src = r#"
use list
use map
use tensor
var xs: List<i32> = [1, 2]
list.push(xs, 3)
show xs
var m: Map<String, i32> = map.new()
map.set(m, "k", 7)
show map.get(m, "k")
var empty: Map<i32, String> = map.new()
show map.length(empty)
a: Tensor<f64> = tensor.zeros([2, 2])
b: Tensor<f64> = tensor.ones([2, 2])
show tensor.add(a, b)
show tensor.shape(a)
"#;
    let ir = compile_to_ir("valid.vy", &parse("valid.vy", src).unwrap()).unwrap();
    validate_program(&ir).expect("lowered IR should remain valid");

    let list_ty = IrType::List(IrElemType::I32);
    let map_ty = IrType::Map(IrMapKeyType::String, IrElemType::I32);
    let insts = vec![
        c_i32(ValueId(0), 1),
        make_list(ValueId(1), IrElemType::I32, vec![ValueId(0)]),
        IrInstKind::DeclVar {
            var: VarId(0),
            name: "xs".into(),
            mutable: true,
            ty: list_ty,
            init: ValueId(1),
        },
        IrInstKind::LoadVar {
            dest: ValueId(2),
            var: VarId(0),
            ty: list_ty,
        },
        stdcall(
            ValueId(3),
            "list",
            "push",
            vec![ValueId(2), ValueId(0)],
            vec![list_ty, IrType::I32],
            Some(VarId(0)),
            IrType::Unit,
        ),
        make_map(ValueId(4), IrMapKeyType::String, IrElemType::I32),
        IrInstKind::DeclVar {
            var: VarId(1),
            name: "m".into(),
            mutable: true,
            ty: map_ty,
            init: ValueId(4),
        },
        IrInstKind::LoadVar {
            dest: ValueId(5),
            var: VarId(1),
            ty: map_ty,
        },
        c_string(ValueId(6), "k"),
        stdcall(
            ValueId(7),
            "map",
            "set",
            vec![ValueId(5), ValueId(6), ValueId(0)],
            vec![map_ty, IrType::String, IrType::I32],
            Some(VarId(1)),
            IrType::Unit,
        ),
        stdcall(ValueId(8), "map", "new", vec![], vec![], None, map_ty),
        IrInstKind::Show { value: ValueId(1) },
        IrInstKind::Show { value: ValueId(8) },
    ];
    let ir = one_block_ir(
        vec!["list", "map"],
        vec![var(0, "xs", true, list_ty), var(1, "m", true, map_ty)],
        insts,
    );
    validate_program(&ir).expect("valid direct IR should pass");
}

#[test]
fn ir_validator_rejects_bad_stdcall_result_arguments_arity_and_matching() {
    let base = vec![c_f64(ValueId(0), 25.0)];
    let sqrt = |modules: Vec<&str>, arg_types: Vec<IrType>, ty: IrType| {
        one_block_ir(
            modules,
            vec![],
            vec![
                base[0].clone(),
                stdcall(
                    ValueId(1),
                    "math",
                    "sqrt",
                    vec![ValueId(0)],
                    arg_types,
                    None,
                    ty,
                ),
            ],
        )
    };
    assert_err(
        &sqrt(vec!["math"], vec![IrType::F64], IrType::I32),
        "IR105",
        "result type",
    );
    assert_err(
        &sqrt(vec![], vec![IrType::F64], IrType::F64),
        "IR106",
        "without importing",
    );

    let upper_bad_type = one_block_ir(
        vec!["string"],
        vec![],
        vec![
            c_i32(ValueId(0), 1),
            stdcall(
                ValueId(1),
                "string",
                "upper",
                vec![ValueId(0)],
                vec![IrType::I32],
                None,
                IrType::String,
            ),
        ],
    );
    assert_err(&upper_bad_type, "IR105", "Invalid argument 1");

    let inconsistent_arg_types = one_block_ir(
        vec!["string"],
        vec![],
        vec![
            c_i32(ValueId(0), 1),
            stdcall(
                ValueId(1),
                "string",
                "upper",
                vec![ValueId(0)],
                vec![IrType::String],
                None,
                IrType::String,
            ),
        ],
    );
    assert_err(&inconsistent_arg_types, "IR105", "arg_types declares");

    let wrong_arity = one_block_ir(
        vec!["math"],
        vec![],
        vec![
            c_i32(ValueId(0), 1),
            stdcall(
                ValueId(1),
                "math",
                "min",
                vec![ValueId(0)],
                vec![IrType::I32],
                None,
                IrType::I32,
            ),
        ],
    );
    assert_err(&wrong_arity, "IR106", "expects 2");

    let mismatched_number_args = one_block_ir(
        vec!["math"],
        vec![],
        vec![
            c_i32(ValueId(0), 1),
            c_f64(ValueId(1), 2.0),
            stdcall(
                ValueId(2),
                "math",
                "min",
                vec![ValueId(0), ValueId(1)],
                vec![IrType::I32, IrType::F64],
                None,
                IrType::I32,
            ),
        ],
    );
    assert_err(&mismatched_number_args, "IR105", "matching types");
}

#[test]
fn ir_validator_checks_stdcall_mutation_and_contextual_types() {
    fn list_push(mut_var: Option<VarId>, pass_loaded: bool) -> IrProgram {
        let list_ty = IrType::List(IrElemType::I32);
        let mut insts = vec![
            c_i32(ValueId(0), 1),
            make_list(ValueId(1), IrElemType::I32, vec![ValueId(0)]),
            IrInstKind::DeclVar {
                var: VarId(0),
                name: "xs".into(),
                mutable: true,
                ty: list_ty,
                init: ValueId(1),
            },
        ];
        let arg0 = if pass_loaded {
            insts.push(IrInstKind::LoadVar {
                dest: ValueId(2),
                var: VarId(0),
                ty: list_ty,
            });
            ValueId(2)
        } else {
            ValueId(1)
        };
        insts.push(stdcall(
            ValueId(3),
            "list",
            "push",
            vec![arg0, ValueId(0)],
            vec![list_ty, IrType::I32],
            mut_var,
            IrType::Unit,
        ));
        one_block_ir(vec!["list"], vec![var(0, "xs", true, list_ty)], insts)
    }
    assert_err(&list_push(None, true), "IR105", "no mut_var");
    assert_err(
        &list_push(Some(VarId(0)), false),
        "IR105",
        "not loaded from mut_var",
    );
    validate_program(&list_push(Some(VarId(0)), true)).expect("matching mut_var passes");

    let map_ty = IrType::Map(IrMapKeyType::String, IrElemType::I32);
    let immutable_map = one_block_ir(
        vec!["map"],
        vec![var(0, "m", false, map_ty)],
        vec![
            make_map(ValueId(0), IrMapKeyType::String, IrElemType::I32),
            IrInstKind::DeclVar {
                var: VarId(0),
                name: "m".into(),
                mutable: false,
                ty: map_ty,
                init: ValueId(0),
            },
            IrInstKind::LoadVar {
                dest: ValueId(1),
                var: VarId(0),
                ty: map_ty,
            },
            c_string(ValueId(2), "k"),
            c_i32(ValueId(3), 1),
            stdcall(
                ValueId(4),
                "map",
                "set",
                vec![ValueId(1), ValueId(2), ValueId(3)],
                vec![map_ty, IrType::String, IrType::I32],
                Some(VarId(0)),
                IrType::Unit,
            ),
        ],
    );
    assert_err(&immutable_map, "IR105", "immutable variable");

    let map_bad_result = one_block_ir(
        vec!["map"],
        vec![],
        vec![stdcall(
            ValueId(0),
            "map",
            "new",
            vec![],
            vec![],
            None,
            IrType::I32,
        )],
    );
    assert_err(&map_bad_result, "IR105", "Map<K, V>");

    let tensor_bad_result = one_block_ir(
        vec!["tensor"],
        vec![],
        vec![
            c_i32(ValueId(0), 2),
            make_list(ValueId(1), IrElemType::I32, vec![ValueId(0)]),
            stdcall(
                ValueId(2),
                "tensor",
                "zeros",
                vec![ValueId(1)],
                vec![IrType::List(IrElemType::I32)],
                None,
                IrType::I32,
            ),
        ],
    );
    assert_err(&tensor_bad_result, "IR105", "Tensor<dtype>");
}

#[test]
fn ir_validator_checks_maps_display_collections_tensors_and_params() {
    let show_unit = one_block_ir(
        vec![],
        vec![],
        vec![c_unit(ValueId(0)), IrInstKind::Show { value: ValueId(0) }],
    );
    assert_err(&show_unit, "IR105", "Show cannot display");

    let interp_unit = one_block_ir(
        vec![],
        vec![],
        vec![
            c_unit(ValueId(0)),
            IrInstKind::Interpolate {
                dest: ValueId(1),
                parts: vec![IrInterpPart::Value(ValueId(0))],
            },
        ],
    );
    assert_err(&interp_unit, "IR105", "Interpolate part");

    let bad_map = one_block_ir(
        vec![],
        vec![],
        vec![
            make_map(ValueId(0), IrMapKeyType::I32, IrElemType::I32),
            make_map(ValueId(0), IrMapKeyType::String, IrElemType::I32),
        ],
    );
    assert_err(&bad_map, "IR105", "MakeMap result");

    let bad_list_and_index = one_block_ir(
        vec![],
        vec![],
        vec![
            c_string(ValueId(0), "x"),
            c_i32(ValueId(1), 0),
            make_list(ValueId(2), IrElemType::I32, vec![ValueId(0)]),
            IrInstKind::IndexGet {
                dest: ValueId(3),
                list: ValueId(1),
                index: ValueId(0),
                elem_ty: IrElemType::I32,
            },
            IrInstKind::ListLen {
                dest: ValueId(4),
                list: ValueId(1),
            },
        ],
    );
    let errs = validate_program(&bad_list_and_index).expect_err("bad list ops must fail");
    assert!(errs
        .iter()
        .any(|d| d.code == "IR105" && d.message.contains("found 'String'")));
    assert!(errs
        .iter()
        .any(|d| d.code == "IR105" && d.message.contains("expected 'List<i32>'")));
    assert!(errs
        .iter()
        .any(|d| d.code == "IR105" && d.message.contains("ListLen")));

    let tensor_eq = one_block_ir(
        vec!["tensor"],
        vec![],
        vec![
            c_i32(ValueId(0), 2),
            make_list(ValueId(1), IrElemType::I32, vec![ValueId(0)]),
            stdcall(
                ValueId(2),
                "tensor",
                "zeros",
                vec![ValueId(1)],
                vec![IrType::List(IrElemType::I32)],
                None,
                IrType::Tensor(TensorDtype::F64),
            ),
            IrInstKind::Binary {
                dest: ValueId(3),
                op: IrBinOp::Eq,
                left: ValueId(2),
                right: ValueId(2),
                ty: IrType::Bool,
            },
        ],
    );
    assert_err(&tensor_eq, "IR105", "Invalid types");

    let non_finite = one_block_ir(vec![], vec![], vec![c_f64(ValueId(0), f64::INFINITY)]);
    assert_err(&non_finite, "IR105", "Non-finite");

    let bad_decl = one_block_ir(
        vec![],
        vec![var(0, "x", false, IrType::F64)],
        vec![
            c_f64(ValueId(0), 1.0),
            IrInstKind::DeclVar {
                var: VarId(0),
                name: "x".into(),
                mutable: true,
                ty: IrType::I32,
                init: ValueId(0),
            },
            IrInstKind::StoreVar {
                var: VarId(0),
                value: ValueId(0),
            },
        ],
    );
    let errs = validate_program(&bad_decl).expect_err("bad DeclVar/StoreVar must fail");
    assert!(errs
        .iter()
        .any(|d| d.code == "IR105" && d.message.contains("DeclVar type")));
    assert!(errs
        .iter()
        .any(|d| d.code == "IR105" && d.message.contains("DeclVar mutability")));
    assert!(errs
        .iter()
        .any(|d| d.code == "IR105" && d.message.contains("immutable variable")));

    let bad_branch = IrProgram {
        entry_file: "unit.vy".into(),
        std_modules: vec![],
        entry_func: FuncId(0),
        func_files: Default::default(),
        functions: vec![IrFunction {
            id: FuncId(0),
            name: "__main".into(),
            params: vec![],
            return_type: IrType::Unit,
            vars: vec![],
            entry: BlockId(0),
            span: Span::new(1, 1, 1),
            blocks: vec![IrBasicBlock {
                id: BlockId(0),
                label: "entry".into(),
                insts: vec![IrInst {
                    kind: c_i32(ValueId(0), 1),
                    span: Span::new(1, 1, 1),
                }],
                terminator: Some(IrTerminator::Branch {
                    cond: ValueId(0),
                    then_bb: BlockId(0),
                    else_bb: BlockId(0),
                    span: Span::new(2, 1, 1),
                }),
            }],
        }],
    };
    assert_err(&bad_branch, "IR105", "Type mismatch");

    let bad_param = IrProgram {
        entry_file: "p.vy".into(),
        std_modules: vec![],
        entry_func: FuncId(0),
        func_files: Default::default(),
        functions: vec![IrFunction {
            id: FuncId(0),
            name: "f".into(),
            params: vec![IrParam {
                name: "x".into(),
                var: VarId(0),
                ty: IrType::I32,
                span: Span::new(1, 1, 1),
            }],
            return_type: IrType::Unit,
            vars: vec![var(0, "x", true, IrType::F64)],
            entry: BlockId(0),
            span: Span::new(1, 1, 1),
            blocks: vec![IrBasicBlock {
                id: BlockId(0),
                label: "entry".into(),
                insts: vec![],
                terminator: Some(ret_none()),
            }],
        }],
    };
    let errs = validate_program(&bad_param).expect_err("bad param metadata must fail");
    assert!(errs
        .iter()
        .any(|d| d.code == "IR105" && d.message.contains("Parameter")));
    assert!(errs
        .iter()
        .any(|d| d.code == "IR105" && d.message.contains("must not be mutable")));

    let entry_with_param = IrProgram {
        entry_file: "entry_param.vy".into(),
        std_modules: vec![],
        entry_func: FuncId(0),
        func_files: Default::default(),
        functions: vec![IrFunction {
            id: FuncId(0),
            name: "__main".into(),
            params: vec![IrParam {
                name: "x".into(),
                var: VarId(0),
                ty: IrType::I32,
                span: Span::new(1, 1, 1),
            }],
            return_type: IrType::Unit,
            vars: vec![var(0, "x", false, IrType::I32)],
            entry: BlockId(0),
            span: Span::new(1, 1, 1),
            blocks: vec![IrBasicBlock {
                id: BlockId(0),
                label: "entry".into(),
                insts: vec![],
                terminator: Some(ret_none()),
            }],
        }],
    };
    assert_err(&entry_with_param, "IR106", "must not declare parameters");
}
