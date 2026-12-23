use std::collections::HashMap;
use std::path::Path;

use veyxon_diag::Span;
use veyxon_ir::{
    compile_to_ir, format_ir, lower_checked_program, validate_program, BlockId, FuncId,
    IrBasicBlock, IrBinOp, IrConst, IrFunction, IrInst, IrInstKind, IrProgram, IrTerminator,
    IrType, ValueId,
};
use veyxon_sema::{CheckSummary, FunctionSig, Type};
use veyxon_syntax::{load_project, parse};

fn ir_from_src(src: &str) -> IrProgram {
    let prog = parse("test.ve", src).expect("should parse");
    compile_to_ir("test.ve", &prog).expect("should compile to valid IR")
}

#[test]
fn ir_types_constants_variables_and_arithmetic() {
    let ir = ir_from_src(
        r#"
a: i32 = 10
var b = 20
b = a + b * 2
f = 3.5
flag = true
s = "hi"
show "{s}: {b}"
"#,
    );
    let main_fn = &ir.functions[ir.entry_func.0 as usize];
    assert_eq!(main_fn.name, "__main");
    assert_eq!(main_fn.return_type, IrType::Unit);
    assert!(main_fn
        .vars
        .iter()
        .any(|v| v.name == "a" && !v.mutable && v.ty == IrType::I32));
    assert!(main_fn
        .vars
        .iter()
        .any(|v| v.name == "b" && v.mutable && v.ty == IrType::I32));
    assert!(main_fn
        .vars
        .iter()
        .any(|v| v.name == "f" && v.ty == IrType::F64));
    assert!(main_fn
        .vars
        .iter()
        .any(|v| v.name == "flag" && v.ty == IrType::Bool));
    assert!(main_fn
        .vars
        .iter()
        .any(|v| v.name == "s" && v.ty == IrType::String));

    let text = format_ir(&ir);
    assert!(text.contains("mul"));
    assert!(text.contains("add"));
    assert!(text.contains("store $1 ="));
    assert!(text.contains("interp"));
    assert!(text.contains("show"));
}

#[test]
fn ir_short_circuit_logic_and_conditionals() {
    let src = include_str!("../../../examples/logic_and_elseif.ve");
    let ir = ir_from_src(src);
    let text = format_ir(&ir);
    assert!(text.contains("and_rhs"));
    assert!(text.contains("or_rhs"));
    assert!(text.contains("if_then"));
    assert!(text.contains("elif_then_0"));
    assert!(text.contains("branch"));
}

#[test]
fn ir_repeat_loop_and_functions() {
    let ir = ir_from_src(
        r#"
function double(x: i32)
    return x * 2
end

var acc = 0
repeat 3 times
    acc = acc + double(4)
end
show acc
"#,
    );
    assert_eq!(ir.functions.len(), 2);
    assert_eq!(ir.functions[0].name, "double");
    assert_eq!(ir.functions[0].return_type, IrType::I32);
    let text = format_ir(&ir);
    assert!(text.contains("repeat_cond"));
    assert!(text.contains("repeat_body"));
    assert!(text.contains("repeat_step"));
    assert!(text.contains("repeat_after"));
    assert!(text.contains("call double"));
}

#[test]
fn ir_stdlib_and_multi_file_modules() {
    let ir_std = ir_from_src(
        r#"
use math
use string
show math.sqrt(25)
show string.upper("veyxon")
"#,
    );
    let std_text = format_ir(&ir_std);
    assert!(std_text.contains("stdcall math.sqrt"));
    assert!(std_text.contains("stdcall string.upper"));

    let entry = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/modules/main.ve");
    let loaded = load_project(&entry).expect("should load multi-file project");
    let ir_mod = compile_to_ir(&loaded.entry_file, &loaded.program)
        .expect("multi-file project should lower to valid IR");
    // add, double, welcome, __main
    assert_eq!(ir_mod.functions.len(), 4);
}

#[test]
fn ir_accepts_hello_via_inference_and_rejects_uncalled_ambiguous_params() {
    let src = include_str!("../../../examples/hello.ve");
    let prog = parse("hello.ve", src).expect("should parse");
    let ir = compile_to_ir("hello.ve", &prog).expect("hello.ve should lower via inference");
    assert_eq!(ir.functions.len(), 2);

    let uncalled = parse("u.ve", "function unused(a, b)\nreturn a + b\nend\nshow 1").unwrap();
    let errs = compile_to_ir("u.ve", &uncalled)
        .expect_err("uncalled unannotated unused(a, b) must fail semantic check before IR");
    assert_eq!(errs[0].code, "S019");

    // Verify IR001 guard in lower_checked_program remains active and is not suppressed
    let mut function_sigs = HashMap::new();
    function_sigs.insert(
        "unused".to_string(),
        FunctionSig {
            param_types: vec![Type::Unknown, Type::Unknown],
            return_type: Type::Unknown,
        },
    );
    let synthetic_summary = CheckSummary {
        unresolved_sites: 3,
        function_sigs,
    };
    let ir_errs = lower_checked_program("u.ve", &uncalled, &synthetic_summary)
        .expect_err("IR lowering must still reject Type::Unknown with IR001");
    assert!(ir_errs.iter().any(|d| d.code == "IR001"));
    assert!(ir_errs
        .iter()
        .any(|d| d.message.contains("unresolved type")));
}

#[test]
fn ir_preserves_source_locations() {
    let ir = ir_from_src("x = 10\nshow x\n");
    let main_fn = &ir.functions[ir.entry_func.0 as usize];
    let insts = &main_fn.blocks[0].insts;
    assert_eq!(insts[0].span.line, 1);
    let show_inst = insts.last().expect("show inst");
    assert_eq!(show_inst.span.line, 2);
}

#[test]
fn ir_validator_catches_malformed_ir() {
    // Missing terminator, invalid jump target, undefined value, return type mismatch
    let bad = IrProgram {
        entry_file: "bad.ve".into(),
        std_modules: vec![],
        entry_func: FuncId(0),
        func_files: std::collections::HashMap::new(),
        functions: vec![IrFunction {
            id: FuncId(0),
            name: "bad".into(),
            params: vec![],
            return_type: IrType::I32,
            vars: vec![],
            entry: BlockId(0),
            span: Span::new(1, 1, 1),
            blocks: vec![
                IrBasicBlock {
                    id: BlockId(0),
                    label: "b0".into(),
                    insts: vec![IrInst {
                        kind: IrInstKind::Const {
                            dest: ValueId(0),
                            ty: IrType::Bool,
                            value: IrConst::Bool(true),
                        },
                        span: Span::new(1, 1, 1),
                    }],
                    terminator: None, // IR102 missing terminator
                },
                IrBasicBlock {
                    id: BlockId(1),
                    label: "b1".into(),
                    insts: vec![IrInst {
                        kind: IrInstKind::Binary {
                            dest: ValueId(1),
                            op: IrBinOp::Add,
                            left: ValueId(99), // IR104 undefined value
                            right: ValueId(0),
                            ty: IrType::I32,
                        },
                        span: Span::new(2, 1, 1),
                    }],
                    terminator: Some(IrTerminator::Jump {
                        target: BlockId(42), // IR103 invalid block
                        span: Span::new(3, 1, 1),
                    }),
                },
                IrBasicBlock {
                    id: BlockId(2),
                    label: "b2".into(),
                    insts: vec![],
                    terminator: Some(IrTerminator::Return {
                        value: Some(ValueId(0)), // IR105 Bool != I32 return type
                        span: Span::new(4, 1, 1),
                    }),
                },
            ],
        }],
    };
    let errs = validate_program(&bad).expect_err("validator must catch malformed IR");
    let codes: Vec<&str> = errs.iter().map(|d| d.code).collect();
    assert!(codes.contains(&"IR102"));
    assert!(codes.contains(&"IR103"));
    assert!(codes.contains(&"IR104"));
    assert!(codes.contains(&"IR105"));
}

#[test]
fn ir_if_else_both_branches_return_has_no_missing_return() {
    // Regression: an if/else where every branch returns must not leave an
    // unreachable merge block that finish() misreports as IR005.
    let ir = ir_from_src(
        "function classify(n)\n    if n > 0\n        return \"positive\"\n    else\n        return \"other\"\n    end\nend\nshow classify(5)\n",
    );
    let classify = ir
        .functions
        .iter()
        .find(|f| f.name == "classify")
        .expect("classify function");
    assert_eq!(classify.return_type, IrType::String);
    assert!(classify.blocks.iter().all(|b| b.terminator.is_some()));
}

#[test]
fn ir_missing_return_on_fallthrough_path_still_ir005() {
    // The return-path check must stay: a branch that falls through
    // without returning is still a genuine IR005.
    let prog = parse(
        "test.ve",
        "function classify(n)\n    if n > 0\n        return \"positive\"\n    end\nend\nshow classify(5)\n",
    )
    .expect("should parse");
    let errs = compile_to_ir("test.ve", &prog).expect_err("missing return must be rejected");
    assert!(errs.iter().any(|d| d.code == "IR005"), "{errs:?}");
}
