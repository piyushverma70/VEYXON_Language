//! V1.0 conformance tests for CONFIRMED language rules (D-014..D-021,
//! D-003/D-017 static typing with inference).
//!
//! Every case runs on both the interpreter and the register VM and must
//! produce identical output, so a confirmed rule cannot silently diverge
//! between runtimes. PROPOSED/OPEN behavior is deliberately not locked in
//! here.

use veyxon_interp::run_source;
use veyxon_syntax::parse;
use veyxon_vm::run_program_in_vm;

fn run_both(src: &str) -> Vec<String> {
    let interp = run_source("conformance.vy", src).expect("interpreter should run");
    let program = parse("conformance.vy", src).expect("should parse");
    let vm = run_program_in_vm("conformance.vy", &program).expect("VM should run");
    assert_eq!(interp, vm, "interpreter/VM output diverged for:\n{src}");
    interp
}

/// Both paths must reject the program, but with their own stage's
/// diagnostic family: the interpreter reports `R*` runtime traps, while
/// the VM path runs semantic analysis first and reports `S*` errors
/// (see LANGUAGE_SPECIFICATION.md §8; e.g. reassignment is `S003`/`R002`).
fn run_both_err(src: &str, interp_code: &'static str, vm_code: &'static str) {
    let interp = run_source("conformance.vy", src).expect_err("interpreter should reject");
    let program = parse("conformance.vy", src).expect("should parse");
    let vm = run_program_in_vm("conformance.vy", &program).expect_err("VM should reject");
    let interp_codes: Vec<&'static str> = interp.iter().map(|d| d.code).collect();
    let vm_codes: Vec<&'static str> = vm.iter().map(|d| d.code).collect();
    assert_eq!(
        interp_codes,
        vec![interp_code],
        "unexpected interpreter diagnostic for:\n{src}"
    );
    assert_eq!(
        vm_codes,
        vec![vm_code],
        "unexpected VM diagnostic for:\n{src}"
    );
}

#[test]
fn d019_hash_comments_and_d015_show() {
    let out = run_both("# a comment\nshow \"hello\" # trailing comment\n");
    assert_eq!(out, vec!["hello"]);
}

#[test]
fn d016_immutable_by_default_var_mutable() {
    let out = run_both("name = \"Piyush\"\nvar age = 22\nage = 23\nshow name\nshow age\n");
    assert_eq!(out, vec!["Piyush", "23"]);
    run_both_err("name = \"Piyush\"\nname = \"Other\"\n", "R002", "S003");
}

#[test]
fn d017_i32_annotation_and_inference() {
    let out = run_both("age: i32 = 22\ninferred = age + 1\nshow inferred\n");
    assert_eq!(out, vec!["23"]);
    run_both_err("age: i32 = \"twenty\"\n", "R003", "S004");
}

#[test]
fn d018_string_interpolation() {
    let out = run_both("name = \"Piyush\"\nage = 22\nshow \"{name} is {age}\"\n");
    assert_eq!(out, vec!["Piyush is 22"]);
}

#[test]
fn d014_d020_function_end_block_explicit_return() {
    let src = "function add(a, b)\n    return a + b\nend\nshow add(10, 20)\n";
    assert_eq!(run_both(src), vec!["30"]);
}

#[test]
fn d014_if_else_and_repeat_end_blocks() {
    let src = "age = 22\nif age >= 18\n    show \"Adult\"\nelse\n    show \"Minor\"\nend\nrepeat 3 times\n    show \"Hello\"\nend\n";
    assert_eq!(run_both(src), vec!["Adult", "Hello", "Hello", "Hello"]);
}

#[test]
fn nested_end_blocks() {
    let src = "function classify(n)\n    if n > 0\n        return \"positive\"\n    else\n        return \"other\"\n    end\nend\nshow classify(5)\nshow classify(0)\n";
    assert_eq!(run_both(src), vec!["positive", "other"]);
}

#[test]
fn undefined_variable_is_an_error_on_both_runtimes() {
    run_both_err("show missing\n", "R001", "S001");
}

#[test]
fn missing_end_is_a_parse_error() {
    let errs = parse("conformance.vy", "if true\n    show \"x\"\n")
        .expect_err("missing end must not parse");
    assert!(!errs.is_empty());
}
