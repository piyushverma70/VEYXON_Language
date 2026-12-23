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
fn block_comments_span_lines_and_nest() {
    let out = run_both(
        "#= first line\n   second line =#\nshow \"a\"\n#= outer #= inner =# still comment =#\nshow #= inline =# \"b\"\nshow \"c\"\n",
    );
    assert_eq!(out, vec!["a", "b", "c"]);
    // Unclosed block comment is a clear lexer error on both paths.
    let interp = run_source("conformance.vy", "#= never closed\nshow 1\n")
        .expect_err("interpreter should reject unclosed block comment");
    assert_eq!(interp[0].code, "L007");
    assert!(parse("conformance.vy", "#= never closed\nshow 1\n").is_err());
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

// ---- v1.1.0 language features ----

#[test]
fn v110_ranges_exclusive_and_inclusive() {
    let src = "\
var total = 0
for i in 1..10
    total = total + i
end
show total
var total2 = 0
for i in 1..=10
    total2 = total2 + i
end
show total2
for i in 5..5
    show i
end
for i in 5..1
    show i
end
show \"done\"
";
    assert_eq!(run_both(src), vec!["45", "55", "done"]);
}

#[test]
fn v110_range_i64_bounds() {
    let src = "\
var total: i64 = 0
for i in 5000000000..5000000003
    total = total + i
end
show total
";
    assert_eq!(run_both(src), vec!["15000000003"]);
}

#[test]
fn v110_nested_lists() {
    let src = "\
grid = [[1, 2], [3, 4]]
show grid
show grid[1][0]
var typed: List<List<i32>> = [[], [7]]
show typed
use list
list.push(typed, [8, 9])
show typed
typed[0] = [5]
show typed
var sum = 0
for row in grid
    for cell in row
        sum = sum + cell
    end
end
show sum
";
    assert_eq!(
        run_both(src),
        vec![
            "[[1, 2], [3, 4]]",
            "3",
            "[[], [7]]",
            "[[], [7], [8, 9]]",
            "[[5], [7], [8, 9]]",
            "10",
        ]
    );
}

#[test]
fn v110_nested_list_mixed_numeric_unifies() {
    let src = "grid = [[1], [2.5]]\nshow grid\n";
    assert_eq!(run_both(src), vec!["[[1.0], [2.5]]"]);
}

#[test]
fn v110_return_type_annotation() {
    let src = "\
function add(a, b) -> i32
    return a + b
end
function widen(x: i32) -> f64
    return x
end
function make() -> List<i32>
    return [1, 2]
end
show add(10, 20)
show widen(3)
show make()
";
    assert_eq!(run_both(src), vec!["30", "3.0", "[1, 2]"]);
    run_both_err(
        "function bad() -> i32\n    return \"nope\"\nend\nshow bad()\n",
        "R003",
        "S010",
    );
    run_both_err(
        "function missing() -> i32\n    x = 1\nend\nshow missing()\n",
        "R003",
        "S010",
    );
}

#[test]
fn v110_i64_and_f32_types() {
    let src = "\
big: i64 = 5000000000
show big + 1
inferred = 6000000000
show inferred * 2
small: f32 = 1.5
show small + small
show 0.1
tenth: f32 = 0.1
show tenth
xs: List<i64> = [5000000000, 2]
show xs
ys: List<f32> = [1.5, 2]
show ys
function twice(x: i64) -> i64
    return x * 2
end
show twice(big)
function half(x: f32) -> f32
    return x / 2
end
show half(small)
show -9223372036854775808
";
    assert_eq!(
        run_both(src),
        vec![
            "5000000001",
            "12000000000",
            "3.0",
            "0.1",
            "0.1",
            "[5000000000, 2]",
            "[1.5, 2.0]",
            "10000000000",
            "0.75",
            "-9223372036854775808",
        ]
    );
}

#[test]
fn v110_numeric_promotion() {
    let src = "\
price: f64 = 9.5
show price * 2
show 2 * price
show price + 1
big: i64 = 5000000000
show big + 1
small: f32 = 1.5
show small + 1
show small * 2.0
show 1 + 2.5
show [1, 2.5]
var total: f64 = 2
show total
show price > 9
show 2 == 2.0
show big == 5000000000
use math
show math.min(3, 2.5)
show math.max(big, 7)
show math.abs(0 - 5)
";
    assert_eq!(
        run_both(src),
        vec![
            "19.0",
            "19.0",
            "10.5",
            "5000000001",
            "2.5",
            "3.0",
            "3.5",
            "[1.0, 2.5]",
            "2.0",
            "true",
            "true",
            "true",
            "2.5",
            "5000000000",
            "5",
        ]
    );
}

#[test]
fn v110_overflow_is_a_clear_error() {
    // i32 overflow via variables (literal 2147483647 is i32, +1 promotes
    // only if the other side is wider; here both are i32).
    run_both_err(
        "var x: i32 = 2147483647\nx = x + 1\nshow x\n",
        "R005",
        "R005",
    );
    run_both_err(
        "var x: i64 = 9223372036854775807\nx = x + 1\nshow x\n",
        "R005",
        "R005",
    );
    run_both_err("var x: i32 = 100000\nx = x * x\nshow x\n", "R005", "R005");
    run_both_err(
        "var x: i32 = 0 - 2147483647 - 1\nshow x / (0 - 1)\n",
        "R005",
        "R005",
    );
    run_both_err(
        "var x: i64 = 0 - 9223372036854775807 - 1\nshow 0 - x\n",
        "R005",
        "R005",
    );
}

#[test]
fn v110_map_i64_keys_and_list_values() {
    let src = "\
use map
var m: Map<i64, List<i32>> = map.new()
map.set(m, 5000000000, [1, 2])
map.set(m, 7, [3])
show map.get(m, 5000000000)
show map.get(m, 7)
show map.contains(m, 5000000000)
show map.keys(m)
show map.values(m)
show m
";
    assert_eq!(
        run_both(src),
        vec![
            "[1, 2]",
            "[3]",
            "true",
            "[7, 5000000000]",
            "[[3], [1, 2]]",
            "{7: [3], 5000000000: [1, 2]}",
        ]
    );
}

#[test]
fn v110_string_concat_loop() {
    let src = "\
var s = \"\"
for i in 0..100
    s = s + \"ab\"
end
use string
show string.length(s)
show s == s + \"\"
var t = \"x\" + \"y\" + \"z\"
show t
";
    assert_eq!(run_both(src), vec!["200", "true", "xyz"]);
}

#[test]
fn v110_fib25_within_default_instruction_limit() {
    let src = "\
function fib(n)
    if n < 2
        return n
    end
    return fib(n - 1) + fib(n - 2)
end
show fib(25)
";
    assert_eq!(run_both(src), vec!["75025"]);
}

// ---- io / convert / json / fs / env stdlib ----

#[test]
fn convert_number_int_string() {
    let src = "\
use convert
show convert.to_number(\"2.5\") + 1.5
show convert.to_int(\" -42 \") + 2
show convert.to_string(42)
show convert.to_string(2.5)
";
    assert_eq!(run_both(src), vec!["4.0", "-40", "42", "2.5"]);
    run_both_err(
        "use convert\nshow convert.to_int(\"42.0\")\n",
        "R037",
        "R037",
    );
    run_both_err(
        "use convert\nshow convert.to_number(\"not a number\")\n",
        "R037",
        "R037",
    );
}

#[test]
fn json_parse_stringify_is_valid() {
    let src = "\
use json
use map
data = json.parse(\"\\{\\\"name\\\": \\\"Piyush\\\", \\\"age\\\": 22, \\\"ok\\\": true\\}\")
show map.get(data, \"name\")
show map.get(data, \"age\")
show map.get(data, \"ok\")
show json.stringify(data)
show json.is_valid(\"[1, 2, 3]\")
show json.is_valid(\"\\{bad json\\}\")
";
    assert_eq!(
        run_both(src),
        vec![
            "Piyush",
            "22",
            "true",
            "{\"age\":\"22\",\"name\":\"Piyush\",\"ok\":\"true\"}",
            "true",
            "false",
        ]
    );
    run_both_err("use json\nshow json.parse(\"[1, 2]\")\n", "R038", "R038");
}

#[test]
fn fs_write_read_exists_inside_sandbox() {
    // Unique file inside the test process working directory (the sandbox
    // root), removed afterwards. Both runtimes run the same program.
    let name = format!("veyxon_conformance_fs_{}.txt", std::process::id());
    let _ = std::fs::remove_file(&name);
    let src = format!(
        "\
use fs
fs.write_text(\"{name}\", \"hello veyxon\")
show fs.exists(\"{name}\")
show fs.read_text(\"{name}\")
show fs.size(\"{name}\")
"
    );
    let out = run_both(&src);
    let _ = std::fs::remove_file(&name);
    assert_eq!(out, vec!["true", "hello veyxon", "12"]);
}

#[test]
fn fs_and_env_outside_sandbox_are_denied() {
    run_both_err(
        "use fs\nshow fs.read_text(\"/sandbox/a.txt\")\n",
        "R021",
        "R021",
    );
    run_both_err(
        "use fs\nshow fs.read_text(\"../outside.txt\")\n",
        "R021",
        "R021",
    );
    run_both_err("use env\nshow env.get(\"VEYXON_TEST\")\n", "R021", "R021");
}

#[test]
fn v12_struct_fields_and_methods() {
    let out = run_both(
        "\
struct Point
    x: i32
    y: i32
    function sum(self)
        return self.x + self.y
    end
end
var p = Point(3, 4)
show p.x
show p.sum()
p.x = 10
show p.sum()
",
    );
    assert_eq!(out, vec!["3", "7", "14"]);
}

#[test]
fn v12_struct_mixed_field_types() {
    let out = run_both(
        "\
struct User
    name: String
    age: i32
    active: Bool
    function greet(self)
        return \"Hi {self.name}\"
    end
end
u = User(\"Piyush\", 22, true)
show u.greet()
show u.age + 1
show u.active
",
    );
    assert_eq!(out, vec!["Hi Piyush", "23", "true"]);
}

#[test]
fn v12_error_handling_result_style() {
    let out = run_both(
        "\
function divide(a, b)
    if b == 0
        return error \"Cannot divide by zero\"
    end
    return a / b
end
ok = divide(10, 2)
if ok is error
    show \"failed\"
else
    show ok.value
end
bad = divide(10, 0)
if bad is error
    show bad.message
end
if bad is not error
    show \"unexpected\"
end
",
    );
    assert_eq!(out, vec!["5", "Cannot divide by zero"]);
}

#[test]
fn v12_namespaced_std_import() {
    let out = run_both("import math\nshow math.abs(0 - 5)\nshow math.max(3, 9)\n");
    assert_eq!(out, vec!["5", "9"]);
}
