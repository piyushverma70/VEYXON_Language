use veyxon_interp::run_source;

#[test]
fn run_reference_hello_example() {
    let src = include_str!("../../../examples/hello.ve");
    let out = run_source("hello.ve", src).expect("hello.ve should execute");
    assert_eq!(
        out,
        vec![
            "Hello, Piyush",
            "Adult",
            "Hello",
            "Hello",
            "Hello",
            "Hello",
            "Hello",
            "30",
        ]
    );
}

#[test]
fn variables_immutable_and_mutable() {
    let src = r#"
name = "Piyush"
var age = 22
age = 23
show name
show age
"#;
    let out = run_source("vars.ve", src).expect("should execute");
    assert_eq!(out, vec!["Piyush", "23"]);
}

#[test]
fn error_reassign_immutable_variable() {
    let src = r#"
name = "Piyush"
name = "Other"
"#;
    let errs = run_source("immut.ve", src).expect_err("should reject reassignment");
    assert_eq!(errs[0].code, "R002");
    assert!(errs[0].message.contains("immutable"));
    assert!(errs[0].suggestion.contains("var name"));
}

#[test]
fn error_undefined_variable() {
    let errs = run_source("undef.ve", "show missing").expect_err("should fail");
    assert_eq!(errs[0].code, "R001");
    assert!(errs[0].message.contains("Undefined variable"));
}

#[test]
fn strict_i32_type_validation() {
    let ok = run_source("ok.ve", "age: i32 = 22\nshow age").expect("should pass");
    assert_eq!(ok, vec!["22"]);

    let err_str =
        run_source("bad_str.ve", "age: i32 = \"twenty\"").expect_err("i32 must reject string");
    assert_eq!(err_str[0].code, "R003");

    let err_float =
        run_source("bad_float.ve", "age: i32 = 22.5").expect_err("i32 must reject decimal");
    assert_eq!(err_float[0].code, "R003");

    let err_reassign = run_source("bad_reassign.ve", "var age: i32 = 22\nage = \"hi\"")
        .expect_err("typed var must reject mismatched reassignment");
    assert_eq!(err_reassign[0].code, "R003");
}

#[test]
fn arithmetic_and_interpolation() {
    let src = r#"
a = 10
b = 3
show "{a + b}"
show "{a - b}"
show "{a * b}"
show "{a / b}"
show "{a % b}"
show "{(1 + 2) * 4}"
show "{-5 + 2}"
"#;
    let out = run_source("math.ve", src).expect("should execute");
    assert_eq!(out, vec!["13", "7", "30", "3", "1", "12", "-3"]);
}

#[test]
fn if_else_and_repeat() {
    let src = r#"
var count = 0
repeat 4 times
    count = count + 1
end
if count == 4
    show "done"
else
    show "wrong"
end
if count > 10
    show "big"
else
    show "small"
end
"#;
    let out = run_source("flow.ve", src).expect("should execute");
    assert_eq!(out, vec!["done", "small"]);
}

#[test]
fn functions_and_explicit_return() {
    let src = r#"
function multiply(a: i32, b: i32)
    return a * b
end

function greet(who)
    show "Hi, {who}"
end

show multiply(6, 7)
greet("VEYXON")
"#;
    let out = run_source("fn.ve", src).expect("should execute");
    assert_eq!(out, vec!["42", "Hi, VEYXON"]);
}

#[test]
fn error_division_by_zero_and_overflow() {
    let div_zero = run_source("div0.ve", "show 10 / 0").expect_err("should catch div by zero");
    assert_eq!(div_zero[0].code, "R006");

    let mod_zero = run_source("mod0.ve", "show 10 % 0").expect_err("should catch mod by zero");
    assert_eq!(mod_zero[0].code, "R006");

    let overflow =
        run_source("ovf.ve", "x = 2147483647\nshow x + 1").expect_err("should catch i32 overflow");
    assert_eq!(overflow[0].code, "R005");
}

#[test]
fn error_invalid_function_call_and_return() {
    let bad_call = run_source("call.ve", "show nope(1)").expect_err("undefined function");
    assert_eq!(bad_call[0].code, "R007");

    let bad_arity = run_source(
        "arity.ve",
        "function add(a, b)\nreturn a + b\nend\nshow add(1)",
    )
    .expect_err("wrong arity");
    assert_eq!(bad_arity[0].code, "R007");

    let bad_ret = run_source("ret.ve", "return 5").expect_err("top-level return");
    assert_eq!(bad_ret[0].code, "R008");
}

#[test]
fn run_multi_file_modules_example() {
    let entry =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/modules/main.ve");
    let loaded = veyxon_syntax::load_project(&entry).expect("should load module example");
    let mut interp = veyxon_interp::Interpreter::new(&loaded.entry_file);
    interp
        .execute(&loaded.program)
        .expect("should execute multi-file program");
    assert_eq!(
        interp.output(),
        &["Welcome, Piyush! Bonus score: 50", "Sum: 30"]
    );
}

#[test]
fn run_booleans_short_circuit_and_elseif() {
    let src = include_str!("../../../examples/logic_and_elseif.ve");
    let out = run_source("logic_and_elseif.ve", src).expect("M4.3 example should run");
    assert_eq!(
        out,
        vec![
            "true",
            "false",
            "Access granted",
            "This works",
            "Short-circuit 'and' worked",
            "Short-circuit 'or' worked",
            "Adult",
        ]
    );
}

#[test]
fn run_elseif_no_final_else() {
    let src = r#"
x = 2
if x == 1
    show "one"
else if x == 2
    show "two"
end
"#;
    let out = run_source("elif.ve", src).expect("should execute");
    assert_eq!(out, vec!["two"]);
}

#[test]
fn infinite_while_hits_step_limit() {
    let prog = veyxon_syntax::parse("inf.ve", "while true\nx = 1\nend").unwrap();
    let mut interp = veyxon_interp::Interpreter::new("inf.ve").with_max_steps(100);
    let err = interp.execute(&prog).expect_err("infinite loop must stop");
    assert_eq!(err.code, "R015");
}
