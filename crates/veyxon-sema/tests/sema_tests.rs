use veyxon_sema::check_source;

#[test]
fn check_reference_hello_example_resolves_via_inference() {
    let src = include_str!("../../../examples/hello.ve");
    let summary = check_source("hello.ve", src).expect("hello.ve should pass static checks");
    // `add(10, 20)` propagates i32 to `add(a, b)` and infers i32 return type.
    assert!(summary.is_fully_resolved());
    let add_sig = summary.function_sigs.get("add").expect("add sig");
    assert_eq!(
        add_sig.param_types,
        vec![veyxon_sema::Type::I32, veyxon_sema::Type::I32]
    );
    assert_eq!(add_sig.return_type, veyxon_sema::Type::I32);
}

#[test]
fn check_uncalled_unannotated_function_rejected_with_s019() {
    let src_two = "function unused(x, y)\nreturn x + y\nend\nshow 1";
    let errs = check_source("partial.ve", src_two)
        .expect_err("uncalled unannotated function must fail static check");
    assert_eq!(errs.len(), 2);
    assert!(errs.iter().all(|d| d.code == "S019"));
    assert!(errs[0].message.contains("parameter 'x'"));
    assert!(errs[1].message.contains("parameter 'y'"));

    let src_one = "function f(x)\nreturn x + 1\nend\nshow 1";
    let errs_one = check_source("f_uncalled.ve", src_one)
        .expect_err("uncalled unannotated parameter must fail with S019");
    assert_eq!(errs_one.len(), 1);
    assert_eq!(errs_one[0].code, "S019");
    assert!(errs_one[0].message.contains("parameter 'x'"));

    // Called unannotated functions infer cleanly and pass static check.
    let called_src = "function f(x)\nreturn x + 1\nend\nshow f(41)";
    let called_sum = check_source("f_called.ve", called_src).expect("called fn should infer");
    assert!(called_sum.is_fully_resolved());

    // Uncalled annotated and zero-parameter functions resolve statically without error.
    let uncalled_typed =
        "function f(x: i32)\nreturn x + 1\nend\nfunction five()\nreturn 5\nend\nshow 1";
    let typed_sum = check_source("f_typed.ve", uncalled_typed)
        .expect("uncalled typed/zero-arg functions should resolve");
    assert!(typed_sum.is_fully_resolved());
}

#[test]
fn check_fully_typed_program_is_complete() {
    let src = r#"
name: String = "Piyush"
var age: i32 = 22
age = 23

function add(a: i32, b: i32)
    return a + b
end

show "Hello, {name}: {add(age, 1)}"
"#;
    let summary = check_source("typed.ve", src).expect("should pass");
    assert!(summary.is_fully_resolved());
}

#[test]
fn check_explicit_type_mismatch() {
    let e1 = check_source("bad1.ve", "age: i32 = \"twenty\"").expect_err("i32 must reject string");
    assert_eq!(e1[0].code, "S004");
    assert!(e1[0].message.contains("i32"));
    assert!(e1[0].message.contains("String"));

    let e2 = check_source("bad2.ve", "age: i32 = 22.5").expect_err("i32 must reject decimal");
    assert_eq!(e2[0].code, "S004");

    let e3 = check_source("bad3.ve", "var age: i32 = 22\nage = \"hi\"")
        .expect_err("typed reassignment must match");
    assert_eq!(e3[0].code, "S004");
}

#[test]
fn check_immutable_reassignment_and_duplicate_var() {
    let immut =
        check_source("immut.ve", "x = 1\nx = 2").expect_err("immutable reassignment must fail");
    assert_eq!(immut[0].code, "S003");

    let dup = check_source("dup.ve", "var x = 1\nvar x = 2")
        .expect_err("duplicate var in same scope must fail");
    assert_eq!(dup[0].code, "S002");
}

#[test]
fn check_undefined_variable_and_unknown_type() {
    let undef = check_source("u.ve", "show nope").expect_err("undefined var");
    assert_eq!(undef[0].code, "S001");

    let bad_ty = check_source("t.ve", "x: MadeUp = 1").expect_err("unknown type");
    assert_eq!(bad_ty[0].code, "S005");
}

#[test]
fn check_invalid_arithmetic_and_comparisons() {
    let arith = check_source("a.ve", "x = \"hi\" - 1").expect_err("invalid subtraction");
    assert_eq!(arith[0].code, "S004");

    // v1.1.0: int-to-float promotion makes mixed numeric arithmetic valid.
    check_source("m.ve", "x = 1 + 2.5").expect("mixed numeric promotes");

    let cmp = check_source("c.ve", "if \"a\" < \"b\"\nshow 1\nend")
        .expect_err("string ordering comparison");
    assert_eq!(cmp[0].code, "S004");

    let eq = check_source("e.ve", "if 1 == \"1\"\nshow 1\nend")
        .expect_err("mismatched equality comparison");
    assert_eq!(eq[0].code, "S004");
}

#[test]
fn check_control_flow_conditions_and_repeat_count() {
    let bad_if = check_source("if.ve", "if 123\nshow \"no\"\nend").expect_err("non-Bool condition");
    assert_eq!(bad_if[0].code, "S004");
    assert!(bad_if[0].message.contains("Bool"));

    let bad_rep = check_source("rep.ve", "repeat \"5\" times\nshow \"hi\"\nend")
        .expect_err("non-i32 repeat count");
    assert_eq!(bad_rep[0].code, "S004");
}

#[test]
fn check_function_args_and_return_consistency() {
    let bad_arity = check_source(
        "arity.ve",
        "function add(a: i32, b: i32)\nreturn a + b\nend\nshow add(1)",
    )
    .expect_err("wrong arity");
    assert_eq!(bad_arity[0].code, "S008");

    let bad_arg = check_source(
        "arg.ve",
        "function add(a: i32, b: i32)\nreturn a + b\nend\nshow add(1, \"two\")",
    )
    .expect_err("wrong arg type");
    assert_eq!(bad_arg[0].code, "S004");

    let bad_ret = check_source(
        "ret.ve",
        "function pick(x: i32)\nif x > 0\nreturn 1\nelse\nreturn \"one\"\nend\nend",
    )
    .expect_err("inconsistent return types");
    assert_eq!(bad_ret[0].code, "S010");

    let top_ret = check_source("top.ve", "return 1").expect_err("top-level return");
    assert_eq!(top_ret[0].code, "S009");
}

#[test]
fn check_interpolation_rejects_unit() {
    let src = "function nothing()\nshow \"x\"\nend\nshow \"{nothing()}\"";
    let errs = check_source("interp.ve", src).expect_err("unit interpolation must fail");
    assert_eq!(errs[0].code, "S011");
}

#[test]
fn check_multi_file_modules_example() {
    let entry =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/modules/main.ve");
    let loaded = veyxon_syntax::load_project(&entry).expect("should load module example");
    let summary = veyxon_sema::Checker::new(&loaded.entry_file)
        .check(&loaded.program)
        .expect("examples/modules/main.ve should pass static checks");
    assert!(summary.is_fully_resolved());
}

#[test]
fn check_stdlib_import_and_signatures() {
    let missing = check_source("m.ve", "show math.sqrt(25)").expect_err("missing use math");
    assert_eq!(missing[0].code, "S013");

    let unknown = check_source("u.ve", "use nope").expect_err("unknown stdlib module");
    assert_eq!(unknown[0].code, "S012");

    let bad_arg = check_source("b.ve", "use string\nshow string.upper(123)")
        .expect_err("wrong arg type for string.upper");
    assert_eq!(bad_arg[0].code, "S004");

    let ok = check_source(
        "ok.ve",
        "use math\nuse string\nuse time\nshow math.sqrt(25)\nshow string.upper(\"hi\")\nshow time.now()",
    )
    .expect("valid stdlib usage should pass");
    assert!(ok.is_fully_resolved());
}

#[test]
fn check_booleans_logic_and_elseif() {
    let src = include_str!("../../../examples/logic_and_elseif.ve");
    let summary = check_source("logic_and_elseif.ve", src).expect("M4.3 example should type-check");
    assert!(summary.is_fully_resolved());

    let bad_bool = check_source("b.ve", "flag: Bool = 123").expect_err("Bool rejects i32");
    assert_eq!(bad_bool[0].code, "S004");

    let bad_and = check_source("a.ve", "x = true and 5").expect_err("and requires Bool");
    assert_eq!(bad_and[0].code, "S004");

    let bad_not = check_source("n.ve", "x = not \"hi\"").expect_err("not requires Bool");
    assert_eq!(bad_not[0].code, "S004");

    let bad_elif = check_source("e.ve", "if true\nshow 1\nelse if 42\nshow 2\nend")
        .expect_err("else if requires Bool");
    assert_eq!(bad_elif[0].code, "S004");
}

#[test]
fn check_inference_nested_recursion_multiple_calls_and_conflicts() {
    let src = include_str!("../../../examples/inference.ve");
    let summary = check_source("inference.ve", src).expect("inference.ve should pass");
    assert!(summary.is_fully_resolved());
    assert_eq!(
        summary.function_sigs["calculate"].return_type,
        veyxon_sema::Type::I32
    );
    assert_eq!(
        summary.function_sigs["is_adult"].return_type,
        veyxon_sema::Type::Bool
    );
    assert_eq!(
        summary.function_sigs["greet"].return_type,
        veyxon_sema::Type::String
    );
    assert_eq!(
        summary.function_sigs["fact"].return_type,
        veyxon_sema::Type::I32
    );

    // Conflicting argument types on unannotated function -> S014
    let conflict = check_source(
        "conflict.ve",
        "function id(x)\nreturn x\nend\nshow id(10)\nshow id(\"hi\")",
    )
    .expect_err("conflicting unannotated call sites must fail");
    assert_eq!(conflict[0].code, "S014");

    // Multi-file imported unannotated function inference
    let mod_src = "function mul(x, y)\nreturn x * y\nend\nshow mul(3, 4)";
    let mod_sum = check_source("m.ve", mod_src).expect("should infer");
    assert!(mod_sum.is_fully_resolved());
}

#[test]
fn check_lists_types_indexing_mutability_and_errors() {
    let basic = include_str!("../../../examples/collections/list_basic.ve");
    assert!(check_source("list_basic.ve", basic)
        .expect("list_basic.ve should pass")
        .is_fully_resolved());

    let typed = include_str!("../../../examples/collections/list_typed.ve");
    assert!(check_source("list_typed.ve", typed)
        .expect("list_typed.ve should pass")
        .is_fully_resolved());

    // Mixed-type list rejected
    let mixed = check_source("mix.ve", "x = [1, \"two\"]").expect_err("mixed list must fail");
    assert_eq!(mixed[0].code, "S004");

    // Empty untyped list rejected
    let empty = check_source("emp.ve", "x = []").expect_err("empty untyped list must fail");
    assert_eq!(empty[0].code, "S016");

    // Nested lists are supported (v1.1.0)
    assert!(
        check_source("nest.ve", "x: List<List<i32>> = [[1, 2], [3]]")
            .expect("nested list should pass")
            .is_fully_resolved()
    );
    assert!(check_source("nest2.ve", "x = [[1], [2, 3]]")
        .expect("inferred nested list should pass")
        .is_fully_resolved());

    // List of maps remains rejected
    let nested_map = check_source("nestmap.ve", "x: List<Map<String, i32>> = []")
        .expect_err("list of maps must be rejected");
    assert_eq!(nested_map[0].code, "S015");

    // Invalid index type rejected
    let bad_idx =
        check_source("idx.ve", "xs = [1, 2]\nshow xs[\"0\"]").expect_err("string index must fail");
    assert_eq!(bad_idx[0].code, "S004");

    // Immutable list index assignment rejected
    let immut = check_source("immut.ve", "xs = [1, 2]\nxs[0] = 9")
        .expect_err("immutable index assign must fail");
    assert_eq!(immut[0].code, "S003");
}

#[test]
fn check_loops_ranges_and_control_diagnostics() {
    assert!(check_source(
        "while_basic.ve",
        include_str!("../../../examples/loops/while_basic.ve")
    )
    .expect("while_basic.ve should pass")
    .is_fully_resolved());

    assert!(check_source(
        "for_list.ve",
        include_str!("../../../examples/loops/for_list.ve")
    )
    .expect("for_list.ve should pass")
    .is_fully_resolved());

    assert!(check_source(
        "for_range.ve",
        include_str!("../../../examples/loops/for_range.ve")
    )
    .expect("for_range.ve should pass")
    .is_fully_resolved());

    assert!(check_source(
        "loop_control.ve",
        include_str!("../../../examples/loops/loop_control.ve")
    )
    .expect("loop_control.ve should pass")
    .is_fully_resolved());

    assert!(check_source(
        "nested_loops.ve",
        include_str!("../../../examples/loops/nested_loops.ve")
    )
    .expect("nested_loops.ve should pass")
    .is_fully_resolved());

    // Non-Bool while condition
    let bad_while = check_source("bw.ve", "while 123\nshow 1\nend").expect_err("must reject");
    assert_eq!(bad_while[0].code, "S004");

    // Non-iterable for target
    let bad_for = check_source("bf.ve", "for x in 42\nshow x\nend").expect_err("must reject");
    assert_eq!(bad_for[0].code, "S004");

    // Unsupported range type
    let bad_range =
        check_source("br.ve", "for x in 1.5..3.5\nshow x\nend").expect_err("must reject");
    assert_eq!(bad_range[0].code, "S004");

    // Reassigning immutable loop variable
    let immut_loop =
        check_source("il.ve", "for i in 1..4\ni = 9\nend").expect_err("loop var must be immutable");
    assert_eq!(immut_loop[0].code, "S003");

    // break and continue outside loops
    let brk = check_source("b.ve", "break").expect_err("break outside loop");
    assert_eq!(brk[0].code, "S017");
    let cont = check_source("c.ve", "continue").expect_err("continue outside loop");
    assert_eq!(cont[0].code, "S017");
    let fn_brk = check_source("fb.ve", "for i in 1..3\nfunction f()\nbreak\nend\nend")
        .expect_err("break inside fn inside loop must fail");
    assert_eq!(fn_brk[0].code, "S017");
}

#[test]
fn check_dynamic_list_and_map_types() {
    for (name, src) in [
        (
            "list_mutations.ve",
            include_str!("../../../examples/collections/list_mutations.ve"),
        ),
        (
            "map_basic.ve",
            include_str!("../../../examples/collections/map_basic.ve"),
        ),
        (
            "map_typed.ve",
            include_str!("../../../examples/collections/map_typed.ve"),
        ),
        (
            "collections_combined.ve",
            include_str!("../../../examples/collections/collections_combined.ve"),
        ),
    ] {
        assert!(
            check_source(name, src)
                .unwrap_or_else(|e| panic!("{} failed: {:?}", name, e))
                .is_fully_resolved(),
            "{} should resolve completely",
            name
        );
    }

    // Wrong element type in list.push
    let bad_push = check_source("bp.ve", "use list\nvar xs = [1, 2]\nlist.push(xs, \"no\")")
        .expect_err("must reject wrong push element");
    assert_eq!(bad_push[0].code, "S004");

    // Mutating immutable list via list.push
    let immut_push = check_source("ip.ve", "use list\nxs = [1, 2]\nlist.push(xs, 3)")
        .expect_err("must reject immutable push");
    assert_eq!(immut_push[0].code, "S003");

    // Empty untyped map.new()
    let untyped_map = check_source("um.ve", "use map\nvar m = map.new()")
        .expect_err("untyped map.new() must require Map<K, V>");
    assert_eq!(untyped_map[0].code, "S016");

    // Invalid map key type (f64)
    let bad_key_ty = check_source("bk.ve", "use map\nvar m: Map<f64, i32> = map.new()")
        .expect_err("f64 key must be rejected");
    assert_eq!(bad_key_ty[0].code, "S005");

    // Invalid key/value in map.set
    let bad_set_k = check_source(
        "bsk.ve",
        "use map\nvar m: Map<String, i32> = map.new()\nmap.set(m, 1, 2)",
    )
    .expect_err("wrong map key type");
    assert_eq!(bad_set_k[0].code, "S004");

    let bad_set_v = check_source(
        "bsv.ve",
        "use map\nvar m: Map<String, i32> = map.new()\nmap.set(m, \"a\", \"b\")",
    )
    .expect_err("wrong map value type");
    assert_eq!(bad_set_v[0].code, "S004");

    // Immutable map mutation rejected
    let immut_map = check_source(
        "im.ve",
        "use map\nm: Map<String, i32> = map.new()\nmap.set(m, \"a\", 1)",
    )
    .expect_err("immutable map mutation must fail");
    assert_eq!(immut_map[0].code, "S003");
}

#[test]
fn m811_tensor_types_std_calls_and_diagnostics() {
    let src = r#"use tensor

a: Tensor<f32> = tensor.zeros([2, 3])
b: Tensor<f32> = tensor.ones([2, 3])
c = tensor.add(a, b)
show c
m: Tensor<f64> = tensor.full([2, 2], 1.5)
r = tensor.matmul(m, m)
show tensor.shape(r)
show tensor.rank(r)
show tensor.numel(r)
show tensor.dtype(r)
show tensor.sum(r)
show tensor.at(r, [0, 0])
i: Tensor<i32> = tensor.from_list([1, 2, 3, 4], [2, 2])
show tensor.reshape(i, [4])
show tensor.at(i, [0, 0])
k: Tensor<f64> = tensor.to_f64(a)
show tensor.to_f32(k)
"#;
    let summary = check_source("tensor_types.ve", src).expect("tensor program should pass sema");
    assert!(summary.is_fully_resolved());

    // Invalid dtype argument.
    let bad_dt = check_source("t_dt.ve", "x: Tensor<f16> = tensor.zeros([1])")
        .expect_err("f16 tensor dtype must fail");
    assert!(bad_dt.iter().any(|d| d.code == "S005"));

    // Wrong number of type arguments.
    let bad_arity = check_source("t_ar.ve", "x: Tensor<i32, f64> = tensor.zeros([1])")
        .expect_err("two tensor dtype args must fail");
    assert!(bad_arity.iter().any(|d| d.code == "S005"));

    // Constructor requires a Tensor<T> annotation.
    let untyped = check_source("t_un.ve", "use tensor\nx = tensor.zeros([2])")
        .expect_err("unannotated tensor constructor must fail");
    assert!(untyped.iter().any(|d| d.code == "S016"));

    // Tensor equality is not implemented.
    let equality = check_source(
        "t_eq.ve",
        "use tensor\na: Tensor<i32> = tensor.ones([1])\nshow a == a",
    )
    .expect_err("tensor equality must be rejected");
    assert!(equality.iter().any(|d| d.code == "S004"));

    // Missing `use tensor` is rejected.
    let no_use = check_source("t_use.ve", "a: Tensor<i32> = tensor.ones([1])")
        .expect_err("missing use tensor must fail");
    assert!(no_use.iter().any(|d| d.code == "S012" || d.code == "S013"));

    // Mismatched tensor dtypes in elementwise ops.
    let mixed = check_source(
        "t_mix.ve",
        "use tensor\na: Tensor<i32> = tensor.ones([2])\nb: Tensor<f64> = tensor.ones([2])\nshow tensor.add(a, b)",
    )
    .expect_err("mixed dtype add must fail");
    assert!(mixed.iter().any(|d| d.code == "S004"));

    // Scalar result typing: at/sum on i32 is i32; on f32/f64 is f64.
    let scalar_ty = check_source(
        "t_scalar.ve",
        "use tensor\na: Tensor<i32> = tensor.ones([1])\nx: i32 = tensor.at(a, [0])\ny: i32 = tensor.sum(a)\nb: Tensor<f32> = tensor.zeros([1])\nz: f64 = tensor.at(b, [0])\nw: f64 = tensor.sum(b)\nshow x\nshow y\nshow z\nshow w",
    )
    .expect("scalar result typing should pass");
    assert!(scalar_ty.is_fully_resolved());

    let bad_scalar = check_source(
        "t_bad_scalar.ve",
        "use tensor\nb: Tensor<f32> = tensor.zeros([1])\nx: i32 = tensor.at(b, [0])",
    )
    .expect_err("f32 tensor at must not be assignable to i32");
    assert!(bad_scalar.iter().any(|d| d.code == "S004"));

    // Wrong argument types and conversion dtypes.
    let bad_conv = check_source(
        "t_conv.ve",
        "use tensor\na: Tensor<f32> = tensor.zeros([1])\nshow tensor.to_f32(a)",
    )
    .expect_err("to_f32 requires Tensor<f64>");
    assert!(bad_conv.iter().any(|d| d.code == "S004"));

    let bad_shape = check_source("t_shape.ve", "use tensor\na: Tensor<i32> = tensor.zeros(5)")
        .expect_err("shape must be List<i32>");
    assert!(bad_shape.iter().any(|d| d.code == "S004"));

    let bad_data = check_source(
        "t_data.ve",
        "use tensor\na: Tensor<i32> = tensor.from_list([\"a\"], [1])",
    )
    .expect_err("data must be List<i32> or List<f64>");
    assert!(bad_data.iter().any(|d| d.code == "S004"));
}

#[test]
fn did_you_mean_suggestions_in_english() {
    let errs = check_source("t.ve", "count = 1\nshow coutn").expect_err("typo var");
    assert!(
        errs[0].suggestion.contains("Did you mean 'count'?"),
        "{:?}",
        errs[0]
    );
    let errs =
        check_source("t.ve", "use string\nshow string.uppre(\"a\")").expect_err("typo std fn");
    assert!(
        errs.iter()
            .any(|d| d.suggestion.contains("Did you mean 'string.upper'?")),
        "{errs:?}"
    );
    let errs = check_source("t.ve", "use strng\nshow 1").expect_err("typo module");
    assert!(
        errs.iter()
            .any(|d| d.suggestion.contains("Did you mean 'string'?")),
        "{errs:?}"
    );
}
