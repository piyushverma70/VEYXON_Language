use veyxon_diag::Span;
use veyxon_ir::{compile_to_ir, IrConst, IrType};
use veyxon_syntax::parse;
use veyxon_vm::{
    compile_ir_to_bytecode, format_bytecode, run_program_in_vm, validate_bytecode, Addr,
    BcFunction, BcInst, BytecodeModule, ConstIdx, FnIdx, Op, Reg, Slot, Vm, VmConfig,
};

fn compile_src(src: &str) -> BytecodeModule {
    let prog = parse("vm_test.ve", src).expect("should parse");
    let ir = compile_to_ir("vm_test.ve", &prog).expect("should compile to IR");
    compile_ir_to_bytecode(&ir).expect("should compile to valid bytecode")
}

#[test]
fn compiler_emits_constants_vars_branches_loops_and_calls() {
    let module = compile_src(
        r#"
function double(x: i32)
    return x * 2
end

var sum = 0
repeat 3 times
    sum = sum + double(4)
end
if sum > 10 and true
    show "ok: {sum}"
else
    show "small"
end
"#,
    );
    let dis = format_bytecode(&module);
    assert!(dis.contains("LOAD_CONST"));
    assert!(dis.contains("STORE_SLOT"));
    assert!(dis.contains("LOAD_SLOT"));
    assert!(dis.contains("CALL"));
    assert!(dis.contains("BRANCH"));
    assert!(dis.contains("JUMP"));
    assert!(dis.contains("INTERP"));
    assert!(dis.contains("SHOW"));
    assert!(dis.contains("RET"));
}

#[test]
fn validator_catches_invalid_reg_jump_func_and_missing_terminator() {
    let mut bad = BytecodeModule {
        entry_file: "bad.ve".into(),
        std_modules: vec![],
        constants: vec![IrConst::I32(1)],
        entry_func: FnIdx(0),
        functions: vec![BcFunction {
            name: "__main".into(),
            arity: 0,
            param_types: vec![],
            param_slots: vec![],
            return_type: IrType::Unit,
            reg_count: 1,
            slot_count: 1,
            slot_types: vec![IrType::I32],
            span: Span::new(1, 1, 1),
            code: vec![
                BcInst {
                    op: Op::LoadConst {
                        dst: Reg(9), // VM102 invalid reg
                        k: ConstIdx(0),
                    },
                    span: Span::new(1, 1, 1),
                },
                BcInst {
                    op: Op::Jump { target: Addr(99) }, // VM103 invalid jump
                    span: Span::new(2, 1, 1),
                },
                BcInst {
                    op: Op::Call {
                        dst: Reg(0),
                        func: FnIdx(42), // VM104 invalid func index
                        args: vec![],
                    },
                    span: Span::new(3, 1, 1),
                },
                BcInst {
                    op: Op::LoadSlot {
                        dst: Reg(0),
                        slot: Slot(0),
                    }, // VM106 missing terminator at end
                    span: Span::new(4, 1, 1),
                },
            ],
        }],
    };

    let errs = validate_bytecode(&bad).expect_err("validator must catch invalid bytecode");
    let codes: Vec<&str> = errs.iter().map(|d| d.code).collect();
    assert!(codes.contains(&"VM102"));
    assert!(codes.contains(&"VM103"));
    assert!(codes.contains(&"VM104"));
    assert!(codes.contains(&"VM106"));

    // Also verify invalid Ret value in Unit function
    bad.functions[0].code.push(BcInst {
        op: Op::Ret { src: Some(Reg(0)) },
        span: Span::new(5, 1, 1),
    });
    let errs2 = validate_bytecode(&bad).expect_err("Unit function returning reg must fail");
    assert!(errs2.iter().any(|d| d.code == "VM105"));
}

#[test]
fn vm_executes_recursion_stdlib_and_runtime_errors() {
    let prog = parse(
        "rec.ve",
        r#"
use math
use string

function fact(n: i32)
    if n <= 1
        return 1
    end
    return n * fact(n - 1)
end

show fact(5)
show math.sqrt(25)
show string.upper("veyxon")
"#,
    )
    .expect("should parse");
    let out = run_program_in_vm("rec.ve", &prog).expect("should execute in VM");
    assert_eq!(out, vec!["120", "5.0", "VEYXON"]);

    // Division by zero
    let div0 = parse("d.ve", "show 10 / 0").unwrap();
    let errs = run_program_in_vm("d.ve", &div0).expect_err("should fail on div by zero");
    assert_eq!(errs[0].code, "R006");

    // Overflow
    let ovf = parse("o.ve", "x = 2147483647\nshow x + 1").unwrap();
    let errs = run_program_in_vm("o.ve", &ovf).expect_err("should fail on overflow");
    assert_eq!(errs[0].code, "R005");

    // Execution instruction limit
    let loop_prog = parse("lim.ve", "repeat 1000 times\nshow 1\nend").unwrap();
    let ir = compile_to_ir("lim.ve", &loop_prog).unwrap();
    let module = compile_ir_to_bytecode(&ir).unwrap();
    let mut vm = Vm::new(VmConfig {
        max_call_depth: 64,
        max_instructions: 50,
    });
    let errs = vm
        .execute(&module)
        .expect_err("should enforce instruction limit");
    assert_eq!(errs[0].code, "VM201");
}
