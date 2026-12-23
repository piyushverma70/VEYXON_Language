use std::path::Path;

use veyxon_interp::Interpreter;
use veyxon_ir::compile_to_ir;
use veyxon_runtime::{memory_stats, reset_memory_stats, set_memory_tracking};
use veyxon_syntax::{load_project, parse};
use veyxon_vm::run_program_in_vm;

fn assert_interp_vm_parity(label: &str, src: &str) {
    let prog = parse(label, src).expect("should parse");
    let mut interp = Interpreter::new(label);
    let interp_res = interp.execute(&prog).map(|_| interp.take_output());
    let vm_res = run_program_in_vm(label, &prog);

    match (interp_res, vm_res) {
        (Ok(i_out), Ok(v_out)) => {
            assert_eq!(i_out, v_out, "output mismatch for '{}'", label);
        }
        (Err(i_err), Err(v_errs)) => {
            assert_eq!(
                i_err.code, v_errs[0].code,
                "error code mismatch for '{}'",
                label
            );
        }
        (i, v) => panic!(
            "result mismatch for '{}': interp={:?}, vm={:?}",
            label, i, v
        ),
    }
}

#[test]
fn parity_arithmetic_variables_logic_loops_functions_and_stdlib() {
    assert_interp_vm_parity(
        "arith_vars.ve",
        r#"
a: i32 = 10
var b = 3
b = b + a * 2 - 4 / 2
show b
show a % 3
show -b
show "val={b}"
"#,
    );

    assert_interp_vm_parity(
        "logic_sc.ve",
        r#"
show true and false
show true or false
show not false
if false and (10 / 0 == 0)
    show "bad"
else if true or (10 / 0 == 0)
    show "sc-ok"
end
"#,
    );

    assert_interp_vm_parity(
        "loops_rec.ve",
        r#"
function fib(n: i32)
    if n <= 1
        return n
    end
    return fib(n - 1) + fib(n - 2)
end

var total = 0
repeat 4 times
    total = total + fib(5)
end
show total
"#,
    );

    assert_interp_vm_parity(
        "stdlib.ve",
        r#"
use math
use string
show math.abs(-12)
show math.min(5, 9)
show math.max(5, 9)
show math.sqrt(81)
show math.pow(2, 4)
show string.length("VEYXON")
show string.upper("abc")
show string.lower("XYZ")
show string.contains("veyxon vm", "vm")
"#,
    );

    assert_interp_vm_parity("runtime_div0.ve", "show 8 / 0");
    assert_interp_vm_parity("runtime_ovf.ve", "x = 2147483647\nshow x + 1");
}

#[test]
fn parity_existing_examples_and_explicit_unsupported_reporting() {
    // 1. logic_and_elseif.ve
    let logic_src = include_str!("../../../examples/logic_and_elseif.ve");
    assert_interp_vm_parity("logic_and_elseif.ve", logic_src);

    // 2. Multi-file modules example
    let entry = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/modules/main.ve");
    let loaded = load_project(&entry).expect("should load modules example");
    let mut interp = Interpreter::new(&loaded.entry_file);
    interp.execute(&loaded.program).expect("interp ok");
    let vm_out = run_program_in_vm(&loaded.entry_file, &loaded.program).expect("vm ok");
    assert_eq!(interp.output(), vm_out.as_slice());

    // 3. examples/hello.ve now resolves via automatic function inference and runs in both Interp and VM!
    let hello_src = include_str!("../../../examples/hello.ve");
    assert_interp_vm_parity("hello.ve", hello_src);

    // 4. examples/inference.ve (basic, nested, bool, string, recursion, multi-call)
    let inf_src = include_str!("../../../examples/inference.ve");
    assert_interp_vm_parity("inference.ve", inf_src);

    // 5. Uncalled unannotated functions are rejected consistently before IR/VM with S019,
    // while called unannotated and uncalled typed/zero-arg functions achieve full parity.
    let uncalled = parse("u.ve", "function unused(a, b)\nreturn a + b\nend\nshow 1").unwrap();
    let err = compile_to_ir("u.ve", &uncalled)
        .expect_err("uncalled unannotated function must fail static check with S019");
    assert_eq!(err[0].code, "S019");

    assert_interp_vm_parity(
        "called_unannotated.ve",
        "function f(x)\n    return x + 1\nend\nshow f(41)",
    );
    assert_interp_vm_parity(
        "uncalled_typed.ve",
        "function f(x: i32)\n    return x + 1\nend\nfunction five()\n    return 5\nend\nshow 1",
    );
}

#[test]
fn parity_lists_operations_functions_and_runtime_errors() {
    let basic = include_str!("../../../examples/collections/list_basic.ve");
    assert_interp_vm_parity("list_basic.ve", basic);

    let typed = include_str!("../../../examples/collections/list_typed.ve");
    assert_interp_vm_parity("list_typed.ve", typed);

    // Out-of-range and negative indexes produce R013 in both Interp and VM
    assert_interp_vm_parity("neg_idx.ve", "xs = [10, 20]\nshow xs[-1]");
    assert_interp_vm_parity("oob_idx.ve", "xs = [10, 20]\nshow xs[5]");
    assert_interp_vm_parity("oob_set.ve", "var xs = [10, 20]\nxs[2] = 30");

    // Explicit inferred List param and return
    assert_interp_vm_parity(
        "list_fn.ve",
        r#"
use list

function head(items)
    return items[0]
end

xs = ["a", "b"]
show head(xs)
show list.length(xs)
"#,
    );
}

#[test]
fn parity_while_for_ranges_break_continue_and_nested_loops() {
    assert_interp_vm_parity(
        "while_basic.ve",
        include_str!("../../../examples/loops/while_basic.ve"),
    );
    assert_interp_vm_parity(
        "for_list.ve",
        include_str!("../../../examples/loops/for_list.ve"),
    );
    assert_interp_vm_parity(
        "for_range.ve",
        include_str!("../../../examples/loops/for_range.ve"),
    );
    assert_interp_vm_parity(
        "loop_control.ve",
        include_str!("../../../examples/loops/loop_control.ve"),
    );
    assert_interp_vm_parity(
        "nested_loops.ve",
        include_str!("../../../examples/loops/nested_loops.ve"),
    );

    // False initial condition, empty list, empty range, descending range, inclusive MAX bound
    assert_interp_vm_parity(
        "edge_loops.ve",
        r#"
while false
    show "never"
end

empty: List<i32> = []
for x in empty
    show x
end

for a in 5..5
    show a
end

for b in 5..2
    show b
end

for c in 2147483647..=2147483647
    show c
end
"#,
    );

    // Inner loop break/continue must not exit outer loop
    assert_interp_vm_parity(
        "nested_isolation.ve",
        r#"
for i in 1..=2
    for j in 1..=3
        if j == 2
            break
        end
        show "{i}:{j}"
    end
    show "after-{i}"
end
"#,
    );
}

#[test]
fn parity_dynamic_lists_maps_aliasing_and_runtime_errors() {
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
        assert_interp_vm_parity(name, src);
    }

    // Empty pop, invalid remove index, missing map key, remove missing key
    assert_interp_vm_parity(
        "empty_pop.ve",
        "use list\nvar xs: List<i32> = []\nshow list.pop(xs)",
    );
    assert_interp_vm_parity(
        "bad_rem.ve",
        "use list\nvar xs = [1, 2]\nshow list.remove(xs, 5)",
    );
    assert_interp_vm_parity(
        "missing_key.ve",
        "use map\nvar m: Map<String, i32> = map.new()\nshow map.get(m, \"x\")",
    );
    assert_interp_vm_parity(
        "rem_missing.ve",
        "use map\nvar m: Map<String, i32> = map.new()\nmap.set(m, \"a\", 1)\nshow map.remove(m, \"b\")\nshow map.remove(m, \"a\")",
    );

    // Value isolation on variable copy: mutating var b does not mutate immutable a
    assert_interp_vm_parity(
        "alias_iso.ve",
        "use list\na = [1, 2]\nvar b = a\nlist.push(b, 3)\nshow list.length(a)\nshow list.length(b)",
    );
}

#[test]
fn parity_collection_ownership_functions_reassignment_and_isolation() {
    // 1. Original vs copied binding isolation (List and Map, mutating both sides)
    assert_interp_vm_parity(
        "bidir_isolation.ve",
        r#"
use list
use map

var l1 = [10, 20]
var l2 = l1
list.push(l1, 30)
list.push(l2, 99)
l2[0] = 5
show l1
show l2

var m1: Map<String, i32> = map.new()
map.set(m1, "a", 1)
var m2 = m1
map.set(m1, "b", 2)
map.set(m2, "a", 100)
show m1
show m2
"#,
    );

    // 2. Passing Lists & Maps to functions, building & mutating local collections, returning them
    assert_interp_vm_parity(
        "fn_collections.ve",
        r#"
use list
use map

function build_squares(n: i32)
    var out: List<i32> = []
    for i in 1..=n
        list.push(out, i * i)
    end
    return out
end

function build_scores()
    var m: Map<String, i32> = map.new()
    map.set(m, "Alice", 95)
    map.set(m, "Bob", 88)
    return m
end

function sum_list(xs: List<i32>)
    var total = 0
    for x in xs
        total = total + x
    end
    return total
end

function read_score(scores: Map<String, i32>, key: String)
    return map.get(scores, key)
end

var nums = build_squares(4)
show nums
show sum_list(nums)

var scores = build_scores()
show read_score(scores, "Alice")
var copy_scores = scores
map.set(copy_scores, "Alice", 0)
show map.get(scores, "Alice")
show map.get(copy_scores, "Alice")
"#,
    );

    // 3. Emptying an inferred mutable list via pop and reassigning it (M6.4 parity fix)
    assert_interp_vm_parity(
        "pop_and_reassign.ve",
        r#"
use list

var xs = [42]
show list.pop(xs)
show list.length(xs)
xs = [7, 8, 9]
show xs
"#,
    );

    // 4. Immutable binding protection in sema/IR/VM and interp error paths
    let imm_err = parse("imm.ve", "use list\nxs = [1, 2]\nlist.push(xs, 3)\nshow xs").unwrap();
    let sema_err = compile_to_ir("imm.ve", &imm_err).expect_err("sema/IR must block");
    assert_eq!(sema_err[0].code, "S003");
    let mut interp = Interpreter::new("imm.ve");
    let rt_err = interp
        .execute(&imm_err)
        .expect_err("interp must also block");
    assert_eq!(rt_err.code, "R002");

    let imm_fn = parse(
        "imm_fn.ve",
        "use map\nfunction mut_param(m: Map<String, i32>)\n    map.set(m, \"x\", 1)\nend\nvar mp: Map<String, i32> = map.new()\nmut_param(mp)",
    )
    .unwrap();
    let fn_err = compile_to_ir("imm_fn.ve", &imm_fn).expect_err("param must stay immutable");
    assert_eq!(fn_err[0].code, "S003");
}

#[test]
fn parity_memory_stress_large_collections_and_zero_leaks() {
    struct ResetTrack;
    impl Drop for ResetTrack {
        fn drop(&mut self) {
            set_memory_tracking(false);
            reset_memory_stats();
        }
    }
    let _guard = ResetTrack;
    reset_memory_stats();
    set_memory_tracking(true);

    // 1. Repeated creation & destruction inside loops + helper functions (temp cleanup)
    let loop_src = r#"
use list
use map

function make_pair(n: i32)
    return [n, n + 1]
end

var acc = 0
for i in 0..300
    pair = make_pair(i)
    acc = acc + pair[0]
    var m: Map<i32, i32> = map.new()
    map.set(m, i, i * 2)
    acc = acc + map.get(m, i)
end
show acc
"#;
    let loop_prog = parse("loop_stress.ve", loop_src).unwrap();

    reset_memory_stats();
    let mut interp = Interpreter::new("loop_stress.ve").with_max_steps(2_000_000);
    interp.execute(&loop_prog).expect("interp loop stress ok");
    let i_stats = memory_stats();
    assert_eq!(i_stats.live_lists, 0, "interp must release all lists");
    assert_eq!(i_stats.live_maps, 0, "interp must release all maps");
    assert!(i_stats.lists_allocated >= 300);
    assert_eq!(i_stats.lists_allocated, i_stats.lists_dropped);
    assert_eq!(i_stats.maps_allocated, i_stats.maps_dropped);

    reset_memory_stats();
    let v_out = run_program_in_vm("loop_stress.ve", &loop_prog).expect("vm loop stress ok");
    let v_stats = memory_stats();
    assert_eq!(v_stats.live_lists, 0, "VM must release all lists");
    assert_eq!(v_stats.live_maps, 0, "VM must release all maps");
    assert!(
        v_stats.detach_reuses > 0,
        "VM StoreSlot move optimization should reuse unique handles"
    );
    assert_eq!(v_stats.lists_allocated, v_stats.lists_dropped);
    assert_eq!(v_stats.maps_allocated, v_stats.maps_dropped);
    assert_eq!(interp.output(), v_out.as_slice());

    // 2. Large List (1000 items) and Map (400 items) stress parity
    let large_src = r#"
use list
use map

var big: List<i32> = []
var m: Map<i32, i32> = map.new()
for i in 0..400
    list.push(big, i)
    list.push(big, i + 1)
    map.set(m, i, i * 3)
end
list.push(big, 999)
show list.length(big)
show list.pop(big)
show map.length(m)
show map.get(m, 399)
show map.contains(m, 250)
"#;
    let large_prog = parse("large_stress.ve", large_src).unwrap();
    reset_memory_stats();
    let mut large_interp = Interpreter::new("large_stress.ve").with_max_steps(2_000_000);
    large_interp.execute(&large_prog).expect("interp large ok");
    let large_interp_out = large_interp.take_output();
    assert_eq!(memory_stats().live_lists, 1);
    assert_eq!(memory_stats().live_maps, 1);
    drop(large_interp);
    assert_eq!(memory_stats().live_lists, 0);
    assert_eq!(memory_stats().live_maps, 0);

    reset_memory_stats();
    let large_vm = run_program_in_vm("large_stress.ve", &large_prog).expect("vm large ok");
    assert_eq!(memory_stats().live_lists, 0);
    assert_eq!(memory_stats().live_maps, 0);
    assert_eq!(large_interp_out, large_vm);
    assert_eq!(large_vm, vec!["801", "999", "400", "1197", "true"]);

    // 3. Error unwinding releases temporary and local collections without leaks
    let err_src = r#"
use map
function fail_after_alloc()
    var local_list = [1, 2, 3]
    var local_map: Map<String, i32> = map.new()
    map.set(local_map, "ok", 1)
    return map.get(local_map, "missing")
end
show fail_after_alloc()
"#;
    let err_prog = parse("err_unwind.ve", err_src).unwrap();
    reset_memory_stats();
    let mut err_interp = Interpreter::new("err_unwind.ve");
    let ie = err_interp.execute(&err_prog).expect_err("must fail R016");
    assert_eq!(ie.code, "R016");
    assert_eq!(memory_stats().live_lists, 0);
    assert_eq!(memory_stats().live_maps, 0);

    reset_memory_stats();
    let ve = run_program_in_vm("err_unwind.ve", &err_prog).expect_err("must fail R016");
    assert_eq!(ve[0].code, "R016");
    assert_eq!(memory_stats().live_lists, 0);
    assert_eq!(memory_stats().live_maps, 0);
}
