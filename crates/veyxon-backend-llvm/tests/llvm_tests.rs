use std::fs;
use std::path::PathBuf;
use std::process::Command;

use veyxon_backend_llvm::{
    build_native, emit_llvm_ir, format_exe_filename, llvm_type_name, BuildOptions, BuildProfile,
    BuildTarget,
};
use veyxon_diag::Span;
use veyxon_interp::Interpreter;
use veyxon_ir::{
    compile_to_ir, compile_to_ir_with_files, BlockId, FuncId, IrBasicBlock, IrElemType, IrFunction,
    IrInst, IrInstKind, IrMapKeyType, IrProgram, IrType, ValueId, VarId,
};
use veyxon_syntax::{load_project, parse};
use veyxon_vm::run_program_in_vm;

fn test_work_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("veyxon_m73_tests").join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test work dir");
    dir
}

fn assert_four_way_parity(label: &str, src: &str) {
    let prog = parse(label, src).expect("should parse");
    let mut interp = Interpreter::new(label).with_max_steps(5_000_000);
    let interp_res = interp.execute(&prog).map(|_| interp.take_output());
    let vm_res = run_program_in_vm(label, &prog);

    match (&interp_res, &vm_res) {
        (Ok(i_out), Ok(v_out)) => assert_eq!(i_out, v_out, "interp/vm mismatch on '{}'", label),
        (Err(ie), Err(ve)) => assert_eq!(ie.code, ve[0].code, "err code mismatch on '{}'", label),
        _ => panic!(
            "interp vs vm status mismatch on '{}': {:?} vs {:?}",
            label, interp_res, vm_res
        ),
    }

    let target = BuildTarget::host_default();
    let ir = compile_to_ir(label, &prog).expect("ir ok");
    for profile in [BuildProfile::Debug, BuildProfile::Release] {
        let p_tag = match profile {
            BuildProfile::Debug => "dbg",
            BuildProfile::Release => "rel",
        };
        let dir = test_work_dir(&format!("{}_{}", label.replace('.', "_"), p_tag));
        let exe_path = dir.join(format_exe_filename("prog", target));
        let opts = BuildOptions::new(profile, target, dir.join(".veyxon-build"), exe_path.clone());
        build_native(&ir, &opts).expect("native build ok");
        let output = Command::new(&exe_path).output().expect("run native exe");

        match &interp_res {
            Ok(expected_lines) => {
                assert!(
                    output.status.success(),
                    "native ({}) failed for '{}': stderr={}",
                    p_tag,
                    label,
                    String::from_utf8_lossy(&output.stderr)
                );
                let stdout = String::from_utf8_lossy(&output.stdout);
                let native_lines: Vec<String> = stdout
                    .lines()
                    .map(|l| l.trim_end_matches('\r').to_string())
                    .collect();
                assert_eq!(
                    expected_lines, &native_lines,
                    "native ({}) output mismatch for '{}'",
                    p_tag, label
                );
            }
            Err(expected_err) => {
                assert!(
                    !output.status.success(),
                    "native ({}) should fail for '{}'",
                    p_tag,
                    label
                );
                let stderr = String::from_utf8_lossy(&output.stderr);
                let needle = format!("error[{}]", expected_err.code);
                assert!(
                    stderr.contains(&needle),
                    "native ({}) expected {} in stderr, got: {}",
                    p_tag,
                    needle,
                    stderr
                );
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn llvm_type_mapping_and_ir_structure() {
    assert_eq!(llvm_type_name(IrType::I32), Some("i32"));
    assert_eq!(llvm_type_name(IrType::F64), Some("double"));
    assert_eq!(llvm_type_name(IrType::Bool), Some("i1"));
    assert_eq!(llvm_type_name(IrType::String), Some("ptr"));
    assert_eq!(llvm_type_name(IrType::List(IrElemType::I32)), Some("ptr"));
    assert_eq!(
        llvm_type_name(IrType::Map(IrMapKeyType::String, IrElemType::I32)),
        Some("ptr")
    );
    assert_eq!(llvm_type_name(IrType::Unit), None);

    let src = r#"
function add(a: i32, b: i32)
    return a + b
end

var x = add(10, 20)
if x > 20
    show x
else
    show 0
end
"#;
    let prog = parse("struct.ve", src).unwrap();
    let ir = compile_to_ir("struct.ve", &prog).unwrap();
    let llvm_mod = emit_llvm_ir(&ir, BuildTarget::host_default().triple()).expect("emit llvm ir");
    assert_eq!(llvm_mod.function_count, 2);
    assert!(llvm_mod
        .llvm_ir
        .contains("define internal i32 @vy_fn_0_add(i32 %arg_0, i32 %arg_1)"));
    assert!(llvm_mod
        .llvm_ir
        .contains("define internal void @vy_entry()"));
    assert!(llvm_mod.llvm_ir.contains("@llvm.sadd.with.overflow.i32"));
    assert!(llvm_mod.llvm_ir.contains("br i1"));
    assert!(llvm_mod.llvm_ir.contains("define i32 @main()"));
}

#[test]
fn native_ir_emits_io_convert_json_fs_env_calls() {
    // IR-emit level only: no LLVM tools or native execution required.
    let src = r#"
use io
use convert
use json
use fs
use env
show convert.to_number("3.5")
show convert.to_int("42")
show convert.to_string(7)
show convert.to_string(2.5)
var m: Map<String, String> = json.parse("\{\"a\": \"b\"\}")
show json.stringify(m)
show json.is_valid("\{\}")
fs.write_text("note.txt", "hi")
show fs.read_text("note.txt")
show fs.exists("note.txt")
show fs.list_dir(".")
show fs.size("note.txt")
show env.exists("VEYXON_TEST")
show env.get("VEYXON_TEST")
var name: String = io.input("Name: ")
show name
"#;
    let prog = parse("native_std.ve", src).expect("parse native std program");
    let ir = compile_to_ir("native_std.ve", &prog).expect("compile native std program to IR");
    let llvm_ir = emit_llvm_ir(&ir, BuildTarget::host_default().triple())
        .expect("emit native std LLVM IR")
        .llvm_ir;
    for needle in [
        "call double @veyxon_rt_convert_to_number",
        "call i32 @veyxon_rt_convert_to_int",
        "call ptr @veyxon_rt_convert_to_string_i32",
        "call ptr @veyxon_rt_convert_to_string_f64",
        "call ptr @veyxon_rt_json_parse",
        "call ptr @veyxon_rt_json_stringify",
        "call i8 @veyxon_rt_json_is_valid",
        "call void @veyxon_rt_fs_write_text",
        "call ptr @veyxon_rt_fs_read_text",
        "call i8 @veyxon_rt_fs_exists",
        "call ptr @veyxon_rt_fs_list_dir",
        "call i32 @veyxon_rt_fs_size",
        "call i8 @veyxon_rt_env_exists",
        "call ptr @veyxon_rt_env_get",
        "call ptr @veyxon_rt_io_input",
        "declare ptr @veyxon_rt_json_parse(ptr, ptr, i64, i32, i32)",
        "declare void @veyxon_rt_fs_write_text(ptr, ptr, ptr, i64, i32, i32)",
    ] {
        assert!(llvm_ir.contains(needle), "missing {needle} in:\n{llvm_ir}");
    }
}

#[test]
fn native_four_way_parity_primitives_strings_unicode_and_interp() {
    assert_four_way_parity(
        "arith_vars.ve",
        r#"
a: i32 = 15
var b = 4
b = b + a * 2 - 6 / 3
show b
show a % 4
show -b
d: f64 = 2.5
show d * 2.0
show d + 0.5
"#,
    );

    assert_four_way_parity(
        "strings_unicode.ve",
        r#"
use string

name = "Piyush"
greeting = "Hello, {name}"
show greeting
show "Hello, " + name

empty = ""
show string.length(empty)
show empty + "ok"

uni = "Veyxon 🚀"
show uni
show string.length(uni)
show string.upper("veyxon")
show string.lower("VEYXON")
show string.contains(uni, "🚀")
show "abc" == "abc"
show "abc" != "xyz"
count = 42
flag = true
pi = 3.0
show "n={count}, ok={flag}, pi={pi}"
"#,
    );
}

#[test]
fn native_four_way_parity_lists_maps_ownership_and_stdlib() {
    assert_four_way_parity(
        "lists_full.ve",
        r#"
use list

var nums: List<i32> = [10, 20, 30]
list.push(nums, 40)
show nums[0]
nums[1] = 25
show nums
show list.length(nums)
last = list.pop(nums)
show last
rem = list.remove(nums, 0)
show rem
show list.length(nums)

var empty_f: List<f64> = []
list.push(empty_f, 1.5)
list.push(empty_f, 2.0)
show empty_f

var strs: List<String> = ["hi"]
list.push(strs, "veyxon")
for s in strs
    show s
end

# COW isolation: mutating b must not mutate a
a = [1, 2]
var b = a
list.push(b, 3)
show a
show b
"#,
    );

    assert_four_way_parity(
        "maps_full.ve",
        r#"
use map
use list

var scores: Map<String, i32> = map.new()
map.set(scores, "Rahul", 85)
map.set(scores, "Piyush", 100)
show map.get(scores, "Piyush")
show map.length(scores)
show map.contains(scores, "Rahul")
show scores

# COW isolation on map copy
var copy_scores = scores
map.set(copy_scores, "Piyush", 50)
show map.get(scores, "Piyush")
show map.get(copy_scores, "Piyush")

show map.remove(copy_scores, "Rahul")
show map.remove(copy_scores, "Missing")
show map.keys(scores)
show map.values(scores)

# Other supported key/value types
var flags: Map<Bool, String> = map.new()
map.set(flags, true, "yes")
map.set(flags, false, "no")
for k in map.keys(flags)
    show map.get(flags, k)
end

var id_map: Map<i32, f64> = map.new()
map.set(id_map, 2, 2.5)
map.set(id_map, 1, 1.0)
show id_map
"#,
    );

    assert_four_way_parity(
        "stdlib_and_fn_collections.ve",
        r#"
use math
use list
use map

show math.abs(-15)
show math.abs(-2.5)
show math.min(7, 3)
show math.max(1.5, 4.0)
show math.sqrt(81)
show math.pow(2, 5)

function make_items(n: i32)
    var out: List<String> = []
    for i in 1..=n
        list.push(out, "item-{i}")
    end
    return out
end

function build_lookup()
    var m: Map<String, i32> = map.new()
    map.set(m, "alpha", 10)
    map.set(m, "beta", 20)
    return m
end

items = make_items(3)
show items
m = build_lookup()
show m
"#,
    );
}

#[test]
fn native_time_now_and_all_existing_examples_parity() {
    let target = BuildTarget::host_default();
    // time.now() returns positive Unix epoch timestamp
    let time_prog = parse("t.ve", "use time\nt = time.now()\nshow t > 1000000000.0").unwrap();
    let time_ir = compile_to_ir("t.ve", &time_prog).unwrap();
    let dir = test_work_dir("time_now");
    let exe = dir.join(format_exe_filename("time", target));
    build_native(
        &time_ir,
        &BuildOptions::new(
            BuildProfile::Release,
            target,
            dir.join(".veyxon-build"),
            exe.clone(),
        ),
    )
    .expect("build time.now");
    let out = Command::new(&exe).output().unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "true");
    let _ = fs::remove_dir_all(&dir);

    // Multi-file modules example (uses interpolation + modules)
    let mod_entry =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/modules/main.ve");
    let loaded = load_project(&mod_entry).expect("load modules example");
    let mod_ir = compile_to_ir_with_files(&loaded.entry_file, &loaded.program, &loaded.func_files)
        .expect("ir ok");
    let mut interp = Interpreter::new(&loaded.entry_file);
    interp.execute(&loaded.program).expect("interp ok");
    let mdir = test_work_dir("modules_main");
    let mexe = mdir.join(format_exe_filename("modules", target));
    build_native(
        &mod_ir,
        &BuildOptions::new(
            BuildProfile::Release,
            target,
            mdir.join(".veyxon-build"),
            mexe.clone(),
        ),
    )
    .expect("build modules/main.ve");
    let mout = Command::new(&mexe).output().unwrap();
    assert!(mout.status.success());
    let mlines: Vec<String> = String::from_utf8_lossy(&mout.stdout)
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect();
    assert_eq!(interp.output(), mlines.as_slice());
    let _ = fs::remove_dir_all(&mdir);

    // Every existing single-file example now compiles & executes with identical output natively!
    for (label, src) in [
        ("hello.ve", include_str!("../../../examples/hello.ve")),
        (
            "inference.ve",
            include_str!("../../../examples/inference.ve"),
        ),
        (
            "logic_and_elseif.ve",
            include_str!("../../../examples/logic_and_elseif.ve"),
        ),
        (
            "list_basic.ve",
            include_str!("../../../examples/collections/list_basic.ve"),
        ),
        (
            "list_typed.ve",
            include_str!("../../../examples/collections/list_typed.ve"),
        ),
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
        (
            "while_basic.ve",
            include_str!("../../../examples/loops/while_basic.ve"),
        ),
        (
            "for_list.ve",
            include_str!("../../../examples/loops/for_list.ve"),
        ),
        (
            "for_range.ve",
            include_str!("../../../examples/loops/for_range.ve"),
        ),
        (
            "loop_control.ve",
            include_str!("../../../examples/loops/loop_control.ve"),
        ),
        (
            "nested_loops.ve",
            include_str!("../../../examples/loops/nested_loops.ve"),
        ),
    ] {
        assert_four_way_parity(label, src);
    }
}

#[test]
fn native_runtime_diagnostics_and_stress_parity() {
    assert_four_way_parity("divz.ve", "x = 10\ny = 0\nshow x / y");
    assert_four_way_parity("ovf.ve", "x = 2147483647\nshow x + 1");
    assert_four_way_parity("neg_idx.ve", "xs = [1, 2]\nshow xs[-1]");
    assert_four_way_parity("oob_idx.ve", "xs = [1, 2]\nshow xs[9]");
    assert_four_way_parity(
        "empty_pop.ve",
        "use list\nvar xs: List<i32> = []\nshow list.pop(xs)",
    );
    assert_four_way_parity(
        "missing_key.ve",
        "use map\nvar m: Map<String, i32> = map.new()\nshow map.get(m, \"missing\")",
    );
    assert_four_way_parity("neg_sqrt.ve", "use math\nshow math.sqrt(-4)");

    // Large List, Map, and repeated String allocation stress test (under VM cap too)
    assert_four_way_parity(
        "native_stress.ve",
        r#"
use list
use map
use string

var xs: List<i32> = []
var m: Map<i32, String> = map.new()
var last_msg = ""

for i in 0..400
    list.push(xs, i * 2)
    s = string.upper("v-{i}")
    map.set(m, i, s)
    last_msg = s + "!"
end

show list.length(xs)
show xs[399]
show map.length(m)
show map.get(m, 250)
show last_msg
"#,
    );
}

#[test]
fn invalid_ir_rejected_cleanly_before_codegen() {
    let bad_ir = IrProgram {
        entry_file: "bad.ve".into(),
        std_modules: vec![],
        entry_func: FuncId(0),
        func_files: std::collections::HashMap::new(),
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
                    kind: IrInstKind::LoadVar {
                        dest: ValueId(0),
                        var: VarId(99),
                        ty: IrType::I32,
                    },
                    span: Span::new(1, 1, 1),
                }],
                terminator: None,
            }],
        }],
    };
    let bad_errs = emit_llvm_ir(&bad_ir, BuildTarget::host_default().triple())
        .expect_err("invalid IR must be rejected");
    assert!(bad_errs.iter().any(|d| d.code.starts_with("IR")));
}

#[test]
fn native_arc_cow_program_frees_every_heap_allocation() {
    // Compile a rich program exercising dynamic strings, concat, interpolation,
    // list COW, map COW, keys/values, and function return transfers, then inject
    // a runtime check asserting `veyxon_rt_live_allocs() == 0` after `@vy_entry()` exits.
    let src = r#"
use list
use map
use string

function build_words(n: i32)
    var out: List<String> = []
    for i in 1..=n
        list.push(out, string.upper("w-{i}"))
    end
    return out
end

words = build_words(50)
var alias = words
list.push(alias, "EXTRA")

var scores: Map<String, i32> = map.new()
for i in 0..30
    k = "user-" + "{i}"
    map.set(scores, k, i * 10)
end
var scores2 = scores
map.set(scores2, "user-0", 999)
ks = map.keys(scores2)
vs = map.values(scores2)
show list.length(words)
show list.length(alias)
show list.length(ks)
show list.length(vs)
"#;
    let target = BuildTarget::host_default();
    let prog = parse("leak_probe.ve", src).unwrap();
    let ir = compile_to_ir("leak_probe.ve", &prog).unwrap();
    let base_ll = emit_llvm_ir(&ir, target.triple()).unwrap().llvm_ir;

    let patched_ll = base_ll
        .replace(
            "declare void @veyxon_rt_shutdown()",
            "declare void @veyxon_rt_shutdown()\ndeclare i64 @veyxon_rt_live_allocs()",
        )
        .replace(
            "  call void @veyxon_rt_shutdown()\n  ret i32 0",
            "  call void @veyxon_rt_shutdown()\n  %leaks = call i64 @veyxon_rt_live_allocs()\n  %ok = icmp eq i64 %leaks, 0\n  br i1 %ok, label %clean, label %leaked\nclean:\n  ret i32 0\nleaked:\n  ret i32 77",
        );
    assert!(patched_ll.contains("%leaks = call i64 @veyxon_rt_live_allocs()"));

    let dir = test_work_dir("leak_probe");
    let ll_path = dir.join("leak.ll");
    let obj_path = dir.join(format!("leak.{}", target.object_extension()));
    let exe_path = dir.join(format_exe_filename("leak", target));
    fs::write(&ll_path, &patched_ll).unwrap();

    let tools = veyxon_backend_llvm::ToolchainPaths::discover_for_target(
        "leak_probe.ve",
        BuildProfile::Release,
        target,
    )
    .unwrap();
    let bc_path = dir.join("leak.bc");
    assert!(Command::new(&tools.llvm_as)
        .args([ll_path.as_os_str(), "-o".as_ref(), bc_path.as_os_str()])
        .status()
        .unwrap()
        .success());
    let mut llc_args: Vec<std::ffi::OsString> = vec![
        "-filetype=obj".into(),
        "-O2".into(),
        format!("-mtriple={}", target.triple()).into(),
    ];
    if target.requires_pic() {
        llc_args.push("-relocation-model=pic".into());
    }
    llc_args.push(bc_path.as_os_str().to_os_string());
    llc_args.push("-o".into());
    llc_args.push(obj_path.as_os_str().to_os_string());
    assert!(Command::new(&tools.llc)
        .args(&llc_args)
        .status()
        .unwrap()
        .success());
    let mut link_args: Vec<std::ffi::OsString> = vec![
        obj_path.as_os_str().to_os_string(),
        tools.rt_lib.as_os_str().to_os_string(),
        "-o".into(),
        exe_path.as_os_str().to_os_string(),
    ];
    for lib in target.sys_libs() {
        link_args.push((*lib).into());
    }
    assert!(Command::new(&tools.linker_gcc)
        .args(&link_args)
        .status()
        .unwrap()
        .success());

    let run = Command::new(&exe_path).output().unwrap();
    assert_eq!(
        run.status.code(),
        Some(0),
        "native program leaked heap allocations! exit code={:?}, stdout={}",
        run.status.code(),
        String::from_utf8_lossy(&run.stdout)
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn native_v110_ranges_nested_lists_return_annotation() {
    assert_four_way_parity(
        "v110_ranges_nested.ve",
        r#"
function add(a, b) -> i32
    return a + b
end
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
show add(10, 20)
grid = [[1, 2], [3, 4]]
show grid
show grid[1][0]
use list
var typed: List<List<i32>> = [[], [7]]
list.push(typed, [8, 9])
typed[0] = [5]
show typed
var sum = 0
for row in grid
    for cell in row
        sum = sum + cell
    end
end
show sum
"#,
    );
}

#[test]
fn native_v110_i64_f32_promotion_and_maps() {
    assert_four_way_parity(
        "v110_numeric.ve",
        r#"
big: i64 = 5000000000
show big + 1
small: f32 = 0.1
show small
show small + 1
price: f64 = 9.5
show price * 2
show [1, 2.5]
xs: List<i64> = [5000000000, 2]
show xs
ys: List<f32> = [1.5, 2]
show ys
use math
show math.min(3, 2.5)
show math.max(big, 7)
show math.abs(0 - big)
use map
var m: Map<i64, List<i32>> = map.new()
map.set(m, 5000000000, [1, 2])
map.set(m, 7, [3])
show map.get(m, 7)
show map.keys(m)
show map.values(m)
show m
show "big={big} small={small}"
"#,
    );
}

#[test]
fn native_v110_overflow_traps_and_string_concat() {
    assert_four_way_parity(
        "v110_overflow_i32.ve",
        "var x: i32 = 2147483647\nx = x + 1\nshow x\n",
    );
    assert_four_way_parity(
        "v110_overflow_i64.ve",
        "var x: i64 = 9223372036854775807\nx = x + 1\nshow x\n",
    );
    assert_four_way_parity(
        "v110_concat.ve",
        r#"
var s = ""
for i in 0..200
    s = s + "ab"
end
use string
show string.length(s)
var t = "x" + "y" + "z" + "w"
show t
"#,
    );
}
