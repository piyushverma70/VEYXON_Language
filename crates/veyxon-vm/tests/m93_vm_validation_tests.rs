use veyxon_diag::Span;
use veyxon_ir::{compile_to_ir, IrConst, IrElemType, IrMapKeyType, IrType, TensorDtype};
use veyxon_syntax::parse;
use veyxon_vm::{
    compile_ir_to_bytecode, format_bytecode, validate_bytecode, BcFunction, BcInst, BcInterpPart,
    BytecodeModule, ConstIdx, FnIdx, Op, Reg, Slot,
};

fn inst(line: usize, op: Op) -> BcInst {
    BcInst {
        op,
        span: Span::new(line, 1, 1),
    }
}

fn func(
    name: &str,
    arity: u16,
    param_types: Vec<IrType>,
    param_slots: Vec<Slot>,
    return_type: IrType,
    reg_count: u16,
    slot_count: u16,
    slot_types: Vec<IrType>,
    code: Vec<BcInst>,
) -> BcFunction {
    BcFunction {
        name: name.into(),
        arity,
        param_types,
        param_slots,
        return_type,
        reg_count,
        slot_count,
        slot_types,
        code,
        span: Span::new(1, 1, 1),
    }
}

fn module(
    std_modules: Vec<&str>,
    constants: Vec<IrConst>,
    functions: Vec<BcFunction>,
) -> BytecodeModule {
    BytecodeModule {
        entry_file: "unit.vy".into(),
        std_modules: std_modules.into_iter().map(str::to_string).collect(),
        constants,
        functions,
        entry_func: FnIdx(0),
    }
}

fn assert_vm_err(module: &BytecodeModule, code: &str, needle: &str) {
    let errs = validate_bytecode(module).expect_err("bytecode validation must reject module");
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
fn validator_accepts_compiler_produced_programs_and_collection_metadata() {
    let src = r#"
use list
use map
use tensor
use math
use string

function square(x: i32)
    return x * x
end

var acc = 0
for i in 0..3
    acc = acc + square(i)
end
var xs: List<i32> = [1, 2]
list.push(xs, acc)
var empty: List<i32> = []
var m: Map<String, i32> = map.new()
map.set(m, "total", list.length(xs))
var upper = string.upper("sum")
var total = map.get(m, "total")
show "{upper}={acc} {total} {xs[0]} {list.length(empty)}"
show math.sqrt(25)
t: Tensor<f64> = tensor.zeros([2, 2])
show tensor.add(t, t)
"#;
    let prog = parse("compiler_valid.vy", src).expect("should parse");
    let ir = compile_to_ir("compiler_valid.vy", &prog).expect("should lower to IR");
    let bc = compile_ir_to_bytecode(&ir).expect("compiler bytecode should validate");
    let dis = format_bytecode(&bc);
    assert!(dis.contains("MAKE_LIST"));
    assert!(dis.contains("List<i32>"));
    assert!(dis.contains("MAKE_MAP"));
    assert!(dis.contains("Map<String, i32>"));
    assert!(dis.contains("STDCALL"));
    assert!(
        dis.lines()
            .any(|line| line.split_whitespace().any(|token| token == "CALL")),
        "disassembly missing CALL opcode:\n{}",
        dis
    );
}

#[test]
fn validator_rejects_uninitialized_registers_branch_type_and_conflicting_paths() {
    let uninit_and_branch = module(
        vec![],
        vec![IrConst::I32(1)],
        vec![func(
            "__main",
            0,
            vec![],
            vec![],
            IrType::Unit,
            3,
            0,
            vec![],
            vec![
                inst(
                    1,
                    Op::LoadConst {
                        dst: Reg(0),
                        k: ConstIdx(0),
                    },
                ),
                inst(
                    1,
                    Op::Move {
                        dst: Reg(1),
                        src: Reg(2),
                    },
                ),
                inst(
                    2,
                    Op::Branch {
                        cond: Reg(0),
                        then_addr: veyxon_vm::Addr(3),
                        else_addr: veyxon_vm::Addr(3),
                    },
                ),
                inst(3, Op::Ret { src: None }),
            ],
        )],
    );
    let errs = validate_bytecode(&uninit_and_branch).expect_err("uninit/branch invalid");
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("used before assignment")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("Branch condition")));

    let conflicting_paths = module(
        vec![],
        vec![IrConst::I32(1), IrConst::Bool(true), IrConst::F64(1.0)],
        vec![func(
            "__main",
            0,
            vec![],
            vec![],
            IrType::Unit,
            2,
            0,
            vec![],
            vec![
                inst(
                    1,
                    Op::LoadConst {
                        dst: Reg(0),
                        k: ConstIdx(1),
                    },
                ),
                inst(
                    1,
                    Op::Branch {
                        cond: Reg(0),
                        then_addr: veyxon_vm::Addr(2),
                        else_addr: veyxon_vm::Addr(4),
                    },
                ),
                inst(
                    2,
                    Op::LoadConst {
                        dst: Reg(1),
                        k: ConstIdx(0),
                    },
                ),
                inst(
                    2,
                    Op::Jump {
                        target: veyxon_vm::Addr(5),
                    },
                ),
                inst(
                    3,
                    Op::LoadConst {
                        dst: Reg(1),
                        k: ConstIdx(2),
                    },
                ),
                inst(4, Op::Show { src: Reg(1) }),
                inst(5, Op::Ret { src: None }),
            ],
        )],
    );
    assert_vm_err(&conflicting_paths, "VM105", "incompatible types");

    let uninitialized_path = module(
        vec![],
        vec![IrConst::I32(1), IrConst::Bool(true)],
        vec![func(
            "__main",
            0,
            vec![],
            vec![],
            IrType::Unit,
            2,
            0,
            vec![],
            vec![
                inst(
                    1,
                    Op::LoadConst {
                        dst: Reg(0),
                        k: ConstIdx(1),
                    },
                ),
                inst(
                    1,
                    Op::Branch {
                        cond: Reg(0),
                        then_addr: veyxon_vm::Addr(2),
                        else_addr: veyxon_vm::Addr(4),
                    },
                ),
                inst(
                    2,
                    Op::LoadConst {
                        dst: Reg(1),
                        k: ConstIdx(0),
                    },
                ),
                inst(
                    2,
                    Op::Jump {
                        target: veyxon_vm::Addr(5),
                    },
                ),
                inst(
                    3,
                    Op::Jump {
                        target: veyxon_vm::Addr(5),
                    },
                ),
                inst(4, Op::Show { src: Reg(1) }),
                inst(5, Op::Ret { src: None }),
            ],
        )],
    );
    assert_vm_err(&uninitialized_path, "VM105", "used before assignment");
}

#[test]
fn validator_rejects_bad_arithmetic_calls_slots_and_returns() {
    let callee = func(
        "callee",
        1,
        vec![IrType::I32],
        vec![Slot(0)],
        IrType::I32,
        1,
        1,
        vec![IrType::I32],
        vec![
            inst(
                1,
                Op::LoadSlot {
                    dst: Reg(0),
                    slot: Slot(0),
                },
            ),
            inst(2, Op::Ret { src: Some(Reg(0)) }),
        ],
    );
    let bad_ret = func(
        "bad_ret",
        0,
        vec![],
        vec![],
        IrType::I32,
        1,
        0,
        vec![],
        vec![
            inst(
                1,
                Op::LoadConst {
                    dst: Reg(0),
                    k: ConstIdx(1),
                },
            ),
            inst(2, Op::Ret { src: Some(Reg(0)) }),
        ],
    );
    let uninit_slot = func(
        "uninit_slot",
        0,
        vec![],
        vec![],
        IrType::Unit,
        1,
        1,
        vec![IrType::I32],
        vec![
            inst(
                1,
                Op::LoadSlot {
                    dst: Reg(0),
                    slot: Slot(0),
                },
            ),
            inst(2, Op::Show { src: Reg(0) }),
            inst(3, Op::Ret { src: None }),
        ],
    );
    let main = func(
        "__main",
        0,
        vec![],
        vec![],
        IrType::Unit,
        8,
        1,
        vec![IrType::I32],
        vec![
            inst(
                1,
                Op::LoadConst {
                    dst: Reg(0),
                    k: ConstIdx(0),
                },
            ),
            inst(
                1,
                Op::LoadConst {
                    dst: Reg(1),
                    k: ConstIdx(1),
                },
            ),
            inst(
                1,
                Op::LoadConst {
                    dst: Reg(2),
                    k: ConstIdx(2),
                },
            ),
            inst(
                1,
                Op::LoadConst {
                    dst: Reg(3),
                    k: ConstIdx(3),
                },
            ),
            inst(
                2,
                Op::Neg {
                    dst: Reg(4),
                    src: Reg(1),
                },
            ),
            inst(
                2,
                Op::Add {
                    dst: Reg(5),
                    a: Reg(0),
                    b: Reg(1),
                },
            ),
            inst(
                2,
                Op::Add {
                    dst: Reg(6),
                    a: Reg(3),
                    b: Reg(3),
                },
            ),
            inst(
                3,
                Op::Call {
                    dst: Reg(7),
                    func: FnIdx(1),
                    args: vec![Reg(1)],
                },
            ),
            inst(
                3,
                Op::Call {
                    dst: Reg(7),
                    func: FnIdx(1),
                    args: vec![],
                },
            ),
            inst(
                3,
                Op::Call {
                    dst: Reg(7),
                    func: FnIdx(1),
                    args: vec![Reg(0), Reg(0)],
                },
            ),
            inst(4, Op::Show { src: Reg(3) }),
            inst(
                4,
                Op::StoreSlot {
                    slot: Slot(0),
                    src: Reg(1),
                    take: false,
                },
            ),
            inst(
                4,
                Op::LoadSlot {
                    dst: Reg(5),
                    slot: Slot(0),
                },
            ),
            inst(5, Op::Ret { src: None }),
        ],
    );
    let bc = module(
        vec![],
        vec![
            IrConst::I32(1),
            IrConst::Bool(true),
            IrConst::F64(1.0),
            IrConst::String("x".into()),
        ],
        vec![main, callee, bad_ret, uninit_slot],
    );
    let errs = validate_bytecode(&bc).expect_err("bad arithmetic/calls/slots must fail");
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("Neg requires")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("Invalid operand types")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("Call to 'callee' argument 1")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM104" && d.message.contains("passes 0 arg(s), expected 1")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM104" && d.message.contains("passes 2 arg(s), expected 1")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("StoreSlot")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("Ret value type")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("read before assignment")));
}

#[test]
fn validator_rejects_bad_stdcalls_and_collection_display_ops() {
    let list_ty = IrType::List(IrElemType::I32);
    let code = vec![
        inst(
            1,
            Op::LoadConst {
                dst: Reg(0),
                k: ConstIdx(0),
            },
        ),
        inst(
            1,
            Op::LoadConst {
                dst: Reg(1),
                k: ConstIdx(1),
            },
        ),
        inst(
            1,
            Op::LoadConst {
                dst: Reg(2),
                k: ConstIdx(2),
            },
        ),
        inst(
            1,
            Op::LoadConst {
                dst: Reg(3),
                k: ConstIdx(3),
            },
        ),
        inst(
            1,
            Op::LoadConst {
                dst: Reg(4),
                k: ConstIdx(4),
            },
        ),
        inst(
            2,
            Op::StdCall {
                dst: Reg(5),
                name: "unknown.fn".into(),
                args: vec![],
                result_ty: IrType::Unit,
            },
        ),
        inst(
            2,
            Op::StdCall {
                dst: Reg(5),
                name: "list.length".into(),
                args: vec![Reg(0)],
                result_ty: IrType::I32,
            },
        ),
        inst(
            2,
            Op::StdCall {
                dst: Reg(5),
                name: "string.upper".into(),
                args: vec![Reg(0)],
                result_ty: IrType::String,
            },
        ),
        inst(
            2,
            Op::StdCall {
                dst: Reg(5),
                name: "string.upper".into(),
                args: vec![Reg(3)],
                result_ty: IrType::I32,
            },
        ),
        inst(
            2,
            Op::StdCall {
                dst: Reg(5),
                name: "math.min".into(),
                args: vec![Reg(0), Reg(2)],
                result_ty: IrType::I32,
            },
        ),
        inst(
            2,
            Op::StdCall {
                dst: Reg(5),
                name: "math.sqrt".into(),
                args: vec![Reg(0)],
                result_ty: IrType::F64,
            },
        ),
        inst(
            2,
            Op::StdCall {
                dst: Reg(5),
                name: "map.new".into(),
                args: vec![],
                result_ty: IrType::I32,
            },
        ),
        inst(
            2,
            Op::StdCall {
                dst: Reg(5),
                name: "tensor.zeros".into(),
                args: vec![Reg(0)],
                result_ty: IrType::I32,
            },
        ),
        inst(
            3,
            Op::MakeList {
                dst: Reg(6),
                elem_ty: IrElemType::I32,
                elements: vec![Reg(3)],
            },
        ),
        inst(
            3,
            Op::MakeList {
                dst: Reg(7),
                elem_ty: IrElemType::I32,
                elements: vec![Reg(0)],
            },
        ),
        inst(
            3,
            Op::MakeMap {
                dst: Reg(8),
                key_ty: IrMapKeyType::String,
                val_ty: IrElemType::I32,
            },
        ),
        inst(4, Op::Show { src: Reg(4) }),
        inst(
            4,
            Op::Interpolate {
                dst: Reg(9),
                parts: vec![BcInterpPart::Text("x ".into()), BcInterpPart::Reg(Reg(4))],
            },
        ),
        inst(
            4,
            Op::IndexGet {
                dst: Reg(10),
                list: Reg(0),
                index: Reg(1),
            },
        ),
        inst(
            4,
            Op::IndexGet {
                dst: Reg(10),
                list: Reg(7),
                index: Reg(1),
            },
        ),
        inst(
            4,
            Op::IndexSet {
                slot: Slot(0),
                index: Reg(0),
                value: Reg(3),
            },
        ),
        inst(
            4,
            Op::IndexSet {
                slot: Slot(1),
                index: Reg(0),
                value: Reg(0),
            },
        ),
        inst(
            4,
            Op::ListLen {
                dst: Reg(11),
                list: Reg(0),
            },
        ),
        inst(
            4,
            Op::ListLen {
                dst: Reg(11),
                list: Reg(7),
            },
        ),
        inst(4, Op::Show { src: Reg(8) }),
        inst(4, Op::Show { src: Reg(2) }),
        inst(5, Op::Ret { src: None }),
    ];
    let main = func(
        "__main",
        0,
        vec![],
        vec![],
        IrType::Unit,
        12,
        2,
        vec![list_ty, IrType::I32],
        code,
    );
    let bc = module(
        vec!["math", "string", "map", "tensor"],
        vec![
            IrConst::I32(1),
            IrConst::Bool(true),
            IrConst::F64(1.0),
            IrConst::String("x".into()),
            IrConst::Unit,
        ],
        vec![main],
    );
    let errs = validate_bytecode(&bc).expect_err("bad std/collection ops must fail");
    assert!(errs
        .iter()
        .any(|d| d.code == "VM104" && d.message.contains("Invalid standard library call target")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM104" && d.message.contains("without importing 'list'")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("Invalid argument 1")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("StdCall 'string.upper' result")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("must have matching types")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("Map<K, V>")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("Tensor<dtype>")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("MakeList element")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("Show cannot display")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("Interpolate part")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("IndexGet requires List")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("IndexGet index")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("IndexSet value")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("IndexSet requires List")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM105" && d.message.contains("ListLen requires List")));
}

#[test]
fn validator_rejects_bad_metadata_constants_targets_and_empty_functions() {
    let non_finite = module(
        vec![],
        vec![IrConst::F64(f64::NAN)],
        vec![func(
            "__main",
            0,
            vec![],
            vec![],
            IrType::Unit,
            0,
            0,
            vec![],
            vec![inst(1, Op::Ret { src: None })],
        )],
    );
    assert_vm_err(&non_finite, "VM101", "non-finite");

    let bad_params = module(
        vec![],
        vec![],
        vec![func(
            "bad",
            2,
            vec![IrType::I32, IrType::I32],
            vec![Slot(0), Slot(0)],
            IrType::Unit,
            0,
            1,
            vec![IrType::F64],
            vec![inst(1, Op::Ret { src: None })],
        )],
    );
    let errs = validate_bytecode(&bad_params).expect_err("bad param metadata must fail");
    assert!(errs
        .iter()
        .any(|d| d.code == "VM101" && d.message.contains("Duplicate parameter slot")));
    assert!(errs
        .iter()
        .any(|d| d.code == "VM101" && d.message.contains("has type 'f64', expected 'i32'")));

    let bad_branch_target = module(
        vec![],
        vec![IrConst::Bool(true)],
        vec![func(
            "__main",
            0,
            vec![],
            vec![],
            IrType::Unit,
            1,
            0,
            vec![],
            vec![
                inst(
                    1,
                    Op::LoadConst {
                        dst: Reg(0),
                        k: ConstIdx(0),
                    },
                ),
                inst(
                    2,
                    Op::Branch {
                        cond: Reg(0),
                        then_addr: veyxon_vm::Addr(2),
                        else_addr: veyxon_vm::Addr(99),
                    },
                ),
                inst(3, Op::Ret { src: None }),
            ],
        )],
    );
    assert_vm_err(&bad_branch_target, "VM103", "out of bounds");

    let empty_fn = module(
        vec![],
        vec![],
        vec![func(
            "__main",
            0,
            vec![],
            vec![],
            IrType::Unit,
            0,
            0,
            vec![],
            vec![],
        )],
    );
    assert_vm_err(&empty_fn, "VM106", "empty instruction stream");
}

#[test]
fn validator_rejects_non_printable_show_after_stdcall_unit() {
    let main = func(
        "__main",
        0,
        vec![],
        vec![],
        IrType::Unit,
        3,
        1,
        vec![IrType::List(IrElemType::I32)],
        vec![
            inst(
                1,
                Op::LoadConst {
                    dst: Reg(0),
                    k: ConstIdx(0),
                },
            ),
            inst(
                1,
                Op::MakeList {
                    dst: Reg(1),
                    elem_ty: IrElemType::I32,
                    elements: vec![Reg(0)],
                },
            ),
            inst(
                1,
                Op::StoreSlot {
                    slot: Slot(0),
                    src: Reg(1),
                    take: true,
                },
            ),
            inst(
                1,
                Op::LoadSlot {
                    dst: Reg(1),
                    slot: Slot(0),
                },
            ),
            inst(
                2,
                Op::StdCall {
                    dst: Reg(2),
                    name: "list.push".into(),
                    args: vec![Reg(1), Reg(0)],
                    result_ty: IrType::Unit,
                },
            ),
            inst(3, Op::Show { src: Reg(2) }),
            inst(4, Op::Ret { src: None }),
        ],
    );
    let bc = module(vec!["list"], vec![IrConst::I32(1)], vec![main]);
    assert_vm_err(&bc, "VM105", "Show cannot display value of type 'Unit'");
}

#[test]
fn validator_accepts_tensor_result_metadata_in_bytecode() {
    let main = func(
        "__main",
        0,
        vec![],
        vec![],
        IrType::Unit,
        4,
        0,
        vec![],
        vec![
            inst(
                1,
                Op::LoadConst {
                    dst: Reg(0),
                    k: ConstIdx(0),
                },
            ),
            inst(
                1,
                Op::MakeList {
                    dst: Reg(1),
                    elem_ty: IrElemType::I32,
                    elements: vec![Reg(0)],
                },
            ),
            inst(
                2,
                Op::StdCall {
                    dst: Reg(2),
                    name: "tensor.zeros".into(),
                    args: vec![Reg(1)],
                    result_ty: IrType::Tensor(TensorDtype::F64),
                },
            ),
            inst(
                3,
                Op::StdCall {
                    dst: Reg(3),
                    name: "tensor.add".into(),
                    args: vec![Reg(2), Reg(2)],
                    result_ty: IrType::Tensor(TensorDtype::F64),
                },
            ),
            inst(4, Op::Show { src: Reg(3) }),
            inst(5, Op::Ret { src: None }),
        ],
    );
    let bc = module(vec!["tensor"], vec![IrConst::I32(2)], vec![main]);
    validate_bytecode(&bc).expect("valid tensor bytecode should pass");
}

#[test]
fn validator_rejects_entry_parameters_and_consumed_registers() {
    let entry_with_param = module(
        vec![],
        vec![],
        vec![func(
            "__main",
            1,
            vec![IrType::I32],
            vec![Slot(0)],
            IrType::I32,
            1,
            1,
            vec![IrType::I32],
            vec![
                inst(
                    1,
                    Op::LoadSlot {
                        dst: Reg(0),
                        slot: Slot(0),
                    },
                ),
                inst(2, Op::Ret { src: Some(Reg(0)) }),
            ],
        )],
    );
    assert_vm_err(
        &entry_with_param,
        "VM101",
        "Entry function '__main' must not declare parameters",
    );

    let consumed = func(
        "__main",
        0,
        vec![],
        vec![],
        IrType::I32,
        1,
        1,
        vec![IrType::I32],
        vec![
            inst(
                1,
                Op::LoadConst {
                    dst: Reg(0),
                    k: ConstIdx(0),
                },
            ),
            inst(
                1,
                Op::StoreSlot {
                    slot: Slot(0),
                    src: Reg(0),
                    take: true,
                },
            ),
            inst(2, Op::Ret { src: Some(Reg(0)) }),
        ],
    );
    let bc = module(vec![], vec![IrConst::I32(7)], vec![consumed]);
    assert_vm_err(&bc, "VM105", "used before assignment");

    let kept = func(
        "__main",
        0,
        vec![],
        vec![],
        IrType::I32,
        1,
        1,
        vec![IrType::I32],
        vec![
            inst(
                1,
                Op::LoadConst {
                    dst: Reg(0),
                    k: ConstIdx(0),
                },
            ),
            inst(
                1,
                Op::StoreSlot {
                    slot: Slot(0),
                    src: Reg(0),
                    take: false,
                },
            ),
            inst(2, Op::Ret { src: Some(Reg(0)) }),
        ],
    );
    let bc = module(vec![], vec![IrConst::I32(7)], vec![kept]);
    validate_bytecode(&bc).expect("take=false keeps the source register assigned");
}

#[test]
fn validator_handles_long_straight_line_block_without_quadratic_state() {
    let mut code = Vec::with_capacity(4002);
    for i in 0..4000u16 {
        code.push(inst(
            1 + i as usize,
            Op::LoadConst {
                dst: Reg(i),
                k: ConstIdx(0),
            },
        ));
    }
    code.push(inst(4001, Op::Ret { src: None }));
    let main = func(
        "__main",
        0,
        vec![],
        vec![],
        IrType::Unit,
        4000,
        0,
        vec![],
        code,
    );
    let bc = module(vec![], vec![IrConst::I32(1)], vec![main]);
    validate_bytecode(&bc).expect("long straight-line bytecode should validate");
}
