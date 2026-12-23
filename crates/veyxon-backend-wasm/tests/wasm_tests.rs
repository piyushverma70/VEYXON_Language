use std::fs;
use std::path::PathBuf;
use std::process::Command;

use veyxon_backend_llvm::BuildProfile;
use veyxon_backend_wasm::toolchain::{
    find_optional_node, find_optional_wasm_tools, find_optional_wasmtime, WasiToolchainPaths,
};
use veyxon_backend_wasm::validate::execute_wasm_via_node;
use veyxon_backend_wasm::{
    build_wasm, emit_wasm_llvm_ir, emit_wasm_llvm_ir_for_target, validate_wasm_binary,
    validate_wasm_component_magic_and_version, validate_wasm_magic_and_version, WasmBuildOptions,
    WasmTarget, WasmValidatorKind,
};
use veyxon_diag::Span;
use veyxon_interp::Interpreter;
use veyxon_ir::compile_to_ir;
use veyxon_syntax::parse;
use veyxon_vm::run_program_in_vm;

fn temp_wasm_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join("veyxon_m81_wasm_tests")
        .join(format!("{}_{}", std::process::id(), tag));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp wasm test dir");
    dir
}

fn assert_three_way_wasm_parity(tag: &str, file: &str, src: &str) {
    let program = parse(file, src).unwrap_or_else(|e| panic!("parse failed: {:?}", e));
    let mut interp = Interpreter::new(file);
    interp
        .execute(&program)
        .unwrap_or_else(|e| panic!("interp failed: {:?}", e));
    let expected = interp.output().join("\n");

    let vm_out = run_program_in_vm(file, &program)
        .unwrap_or_else(|e| panic!("vm failed: {:?}", e))
        .join("\n");
    assert_eq!(vm_out, expected, "VM output diverged on {}", file);

    let ir = compile_to_ir(file, &program).unwrap_or_else(|e| panic!("ir failed: {:?}", e));
    for profile in [BuildProfile::Debug, BuildProfile::Release] {
        let dir = temp_wasm_dir(&format!("{}_{}", tag, profile.as_str()));
        let stem = tag;
        let out_wasm = dir.join(format!("{}.wasm", stem));
        let mut opts = WasmBuildOptions::new(
            profile,
            WasmTarget::Wasm32Web,
            dir.join(".veyxon-build"),
            out_wasm.clone(),
        );
        opts.no_cache = true;
        opts.source_inputs = vec![(file.to_string(), src.to_string())];
        let artifacts =
            build_wasm(&ir, &opts).unwrap_or_else(|e| panic!("wasm build failed: {:?}", e));
        assert!(artifacts.wasm_path.is_file());
        let js_path = artifacts.js_path.as_ref().expect("wasm32-web js_path");
        let html_path = artifacts.html_path.as_ref().expect("wasm32-web html_path");
        assert!(js_path.is_file());
        assert!(html_path.is_file());

        let exec = execute_wasm_via_node(js_path, &artifacts.wasm_path)
            .expect("Node.js execution available in test environment");
        assert_eq!(
            exec.exit_code, 0,
            "WASM execution failed ({:?}): stderr={}",
            profile, exec.stderr
        );
        let wasm_out = exec.stdout.trim_end_matches('\n');
        assert_eq!(
            wasm_out, expected,
            "WASM {:?} parity mismatch for {}",
            profile, file
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn wasm_ir_emission_and_unsupported_rejection() {
    let ok_src = r#"
function add(a, b)
    return a + b
end
show add(10, 20)
"#;
    let prog = parse("ok.ve", ok_src).unwrap();
    let ir = compile_to_ir("ok.ve", &prog).unwrap();
    let m = emit_wasm_llvm_ir(&ir, WasmTarget::Wasm32Web.triple()).expect("emit wasm ir");
    assert!(m
        .llvm_ir
        .contains("target triple = \"wasm32-unknown-unknown\""));
    assert!(m.llvm_ir.contains("\"wasm-import-module\"=\"veyxon\""));
    assert!(m.llvm_ir.contains("define void @vy_main()"));

    // Lists, Maps, and supported veyxon-std calls now emit valid WASM LLVM IR;
    // unknown std modules and wasm32-wasi must still fail clearly.
    for ok_m82 in ["xs = [1, 2, 3]\nshow xs", "use math\nshow math.abs(-5)"] {
        let p = parse("m82.ve", ok_m82).unwrap();
        let ok_ir = compile_to_ir("m82.ve", &p).unwrap();
        let m82 = emit_wasm_llvm_ir(&ok_ir, WasmTarget::Wasm32Web.triple())
            .expect("M8.2 Lists/Maps/StdCall must emit valid LLVM IR");
        assert!(m82
            .llvm_ir
            .contains("target triple = \"wasm32-unknown-unknown\""));
    }

    let mut bad_entry_ir = ir.clone();
    if let Some(entry_fn) = bad_entry_ir
        .functions
        .iter_mut()
        .find(|f| f.id == bad_entry_ir.entry_func)
    {
        entry_fn.return_type = veyxon_ir::IrType::I32;
        if let Some(bb) = entry_fn.blocks.last_mut() {
            let ret_v = veyxon_ir::ValueId(900);
            bb.insts.push(veyxon_ir::IrInst {
                kind: veyxon_ir::IrInstKind::Const {
                    dest: ret_v,
                    ty: veyxon_ir::IrType::I32,
                    value: veyxon_ir::IrConst::I32(0),
                },
                span: Span::new(1, 1, 1),
            });
            bb.terminator = Some(veyxon_ir::IrTerminator::Return {
                value: Some(ret_v),
                span: Span::new(1, 1, 1),
            });
        }
    }
    let entry_err = emit_wasm_llvm_ir(&bad_entry_ir, WasmTarget::Wasm32Web.triple())
        .expect_err("expected explicit WASM001 diagnostic for non-Unit entry function");
    assert!(entry_err.iter().any(|d| d.code == "WASM001"));

    let wasi_err = WasmTarget::Wasm32Wasi
        .ensure_supported("wasi.ve", Span::new(1, 1, 1))
        .expect_err("WASI target must be explicitly deferred");
    assert_eq!(wasi_err[0].code, "WASM005");
}

#[test]
fn wasm_validation_and_missing_imports_rejected() {
    assert!(validate_wasm_magic_and_version(b"BAD!").is_err());
    assert!(validate_wasm_magic_and_version(b"\0asm\x02\x00\x00\x00").is_err());

    let dir = temp_wasm_dir("validation");
    let bad_file = dir.join("corrupt.wasm");
    fs::write(&bad_file, b"not a valid wasm module at all").unwrap();
    let verr = validate_wasm_binary("corrupt.wasm", &bad_file).expect_err("corrupt bytes fail");
    assert_eq!(verr[0].code, "WASM004");

    // Compile a valid module and verify Node rejects instantiating without veyxon host imports.
    let src = "show 42";
    let prog = parse("val.ve", src).unwrap();
    let ir = compile_to_ir("val.ve", &prog).unwrap();
    let out_wasm = dir.join("val.wasm");
    let mut opts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Web,
        dir.join(".veyxon-build"),
        out_wasm,
    );
    opts.source_inputs = vec![("val.ve".to_string(), src.to_string())];
    let artifacts = build_wasm(&ir, &opts).expect("build val.wasm");

    let node = find_optional_node().expect("Node.js installed");
    let script = r#"
const fs = require("fs");
const bytes = fs.readFileSync(process.argv[1]);
WebAssembly.instantiate(bytes, {}).then(() => {
  console.error("Unexpected success without host imports");
  process.exit(1);
}).catch((err) => {
  console.log("LINK_ERR:" + err.name);
});
"#;
    let out = Command::new(node)
        .args(["-e", script])
        .arg(&artifacts.wasm_path)
        .output()
        .expect("run node missing-import check");
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("LINK_ERR:"), "stdout={}", stdout);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wasm_parity_examples_and_features() {
    let hello_src = include_str!("../../../examples/wasm/hello_web.ve");
    assert_three_way_wasm_parity("hello_web", "examples/wasm/hello_web.ve", hello_src);

    let arith_and_funcs = r#"
function fib(n)
    if n <= 1
        return n
    end
    return fib(n - 1) + fib(n - 2)
end

function float_mod(a, b)
    return a % b
end

function do_nothing()
    x = 1
end

show 15 + 4 * 2 - 6 / 3
show 17 % 5
show -42
d: f64 = 2.0
neg_z: f64 = -0.0
big_w: f64 = 1000000000000000.0
show d
show neg_z
show big_w
show d * 1.25
show float_mod(7.5, 2.0)
show fib(10)
do_nothing()
"#;
    assert_three_way_wasm_parity("arith_fib", "arith_fib.ve", arith_and_funcs);

    let logic_and_loops = r#"
var zero = 0
a = false and (1 / zero == 0)
b = true or (1 / zero == 0)
show a
show b
show not false
show (false or true) and not false

var sum = 0
var i = 0
while i < 10
    i = i + 1
    if i == 3
        continue
    end
    if i == 8
        break
    end
    sum = sum + i
end
show sum

for j in 1..5
    if j == 2
        continue
    end
    show j
end

for k in 5..1
    show k
end
"#;
    assert_three_way_wasm_parity("logic_loops", "logic_loops.ve", logic_and_loops);

    let strings_and_conds = r#"
name = "VEYXON"
utf = "नमस्ते"
empty = ""
full = name + " Web"
show full == "VEYXON Web"
show full != empty
show "{name} | {utf} | n={7} | ok={true} | f={3.5}"

score = 82
if score >= 90
    show "A"
else if score >= 80
    show "B"
else
    show "C"
end
"#;
    assert_three_way_wasm_parity("strings_conds", "strings_conds.ve", strings_and_conds);
}

#[test]
fn wasm_runtime_traps_and_cache() {
    let dir = temp_wasm_dir("traps_and_cache");

    // 1. Division by zero runtime trap
    let divz_src = "var x = 0\nshow 10 / x";
    let p_div = parse("divz.ve", divz_src).unwrap();
    let ir_div = compile_to_ir("divz.ve", &p_div).unwrap();
    let mut div_opts = WasmBuildOptions::new(
        BuildProfile::Debug,
        WasmTarget::Wasm32Web,
        dir.join(".veyxon-build"),
        dir.join("divz.wasm"),
    );
    div_opts.source_inputs = vec![("divz.ve".to_string(), divz_src.to_string())];
    let div_art = build_wasm(&ir_div, &div_opts).expect("build divz");
    let res = execute_wasm_via_node(div_art.js_path.as_ref().unwrap(), &div_art.wasm_path).unwrap();
    assert_ne!(res.exit_code, 0);
    assert!(res.stderr.contains("error[R006]"), "stderr={}", res.stderr);

    // 2. Integer overflow runtime trap + cache hit / miss behavior
    let ovf_src = "var a = 2147483647\nshow a + 1";
    let p_ovf = parse("ovf.ve", ovf_src).unwrap();
    let ir_ovf = compile_to_ir("ovf.ve", &p_ovf).unwrap();
    let mut ovf_opts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Web,
        dir.join(".veyxon-build"),
        dir.join("ovf.wasm"),
    );
    ovf_opts.source_inputs = vec![("ovf.ve".to_string(), ovf_src.to_string())];
    let first = build_wasm(&ir_ovf, &ovf_opts).expect("first build");
    assert!(!first.cache_hit);
    let second = build_wasm(&ir_ovf, &ovf_opts).expect("second cached build");
    assert!(second.cache_hit);

    let res_ovf =
        execute_wasm_via_node(second.js_path.as_ref().unwrap(), &second.wasm_path).unwrap();
    assert_ne!(res_ovf.exit_code, 0);
    assert!(
        res_ovf.stderr.contains("error[R005]"),
        "stderr={}",
        res_ovf.stderr
    );

    // 3. Modifying IR with the same entry label must NOT hit stale cache.
    let diff_src = "var a = 2147483640\nshow a + 1";
    let p_diff = parse("ovf.ve", diff_src).unwrap();
    let ir_diff = compile_to_ir("ovf.ve", &p_diff).unwrap();
    let mut diff_opts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Web,
        dir.join(".veyxon-build"),
        dir.join("ovf.wasm"),
    );
    let rebuilt = build_wasm(&ir_diff, &diff_opts).expect("different IR misses cache");
    assert!(!rebuilt.cache_hit);
    let _ = &mut diff_opts;

    // 4. Node execution also works inside a `"type": "module"` directory without `require`.
    let esm_dir = dir.join("esm_pkg");
    fs::create_dir_all(&esm_dir).unwrap();
    fs::write(esm_dir.join("package.json"), "{\"type\":\"module\"}").unwrap();
    let esm_js = esm_dir.join("ovf.js");
    let esm_wasm = esm_dir.join("ovf.wasm");
    fs::copy(rebuilt.js_path.as_ref().unwrap(), &esm_js).unwrap();
    fs::copy(&rebuilt.wasm_path, &esm_wasm).unwrap();
    let esm_exec = execute_wasm_via_node(&esm_js, &esm_wasm).unwrap();
    assert_eq!(esm_exec.exit_code, 0, "stderr={}", esm_exec.stderr);
    assert_eq!(esm_exec.stdout.trim(), "2147483641");

    let _ = fs::remove_dir_all(&dir);
}

fn assert_zero_leaks(tag: &str, file: &str, src: &str) {
    let program = parse(file, src).unwrap_or_else(|e| panic!("parse failed: {:?}", e));
    let ir = compile_to_ir(file, &program).unwrap_or_else(|e| panic!("ir failed: {:?}", e));
    let dir = temp_wasm_dir(&format!("{}_leaks", tag));
    let out_wasm = dir.join(format!("{}.wasm", tag));
    let mut opts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Web,
        dir.join(".veyxon-build"),
        out_wasm,
    );
    opts.no_cache = true;
    opts.source_inputs = vec![(file.to_string(), src.to_string())];
    let artifacts = build_wasm(&ir, &opts).expect("build wasm for leak check");

    let node = find_optional_node().expect("node available");
    let check_script = r#"
const fs = require("fs");
const host = require(process.argv[1]);
const bytes = fs.readFileSync(process.argv[2]);
(async () => {
  const inst = await host.run(bytes, () => {});
  if (typeof inst.exports.vy_live_allocs !== "function") {
    console.error("MISSING_VY_LIVE_ALLOCS");
    process.exit(3);
  }
  const live = inst.exports.vy_live_allocs();
  if (live !== 0) {
    console.error("LEAK_DETECTED=" + live);
    process.exit(2);
  }
})();
"#;
    let out = Command::new(&node)
        .arg("-e")
        .arg(check_script)
        .arg(artifacts.js_path.as_ref().unwrap())
        .arg(&artifacts.wasm_path)
        .output()
        .expect("run node leak check");
    assert!(
        out.status.success(),
        "leak check failed for {}: stdout={} stderr={}",
        file,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}

fn assert_wasm_trap(tag: &str, file: &str, src: &str, expected_code: &str) {
    let program = parse(file, src).unwrap();
    let ir = compile_to_ir(file, &program).unwrap();
    let dir = temp_wasm_dir(&format!("{}_trap", tag));
    let mut opts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Web,
        dir.join(".veyxon-build"),
        dir.join(format!("{}.wasm", tag)),
    );
    opts.no_cache = true;
    opts.source_inputs = vec![(file.to_string(), src.to_string())];
    let art = build_wasm(&ir, &opts).expect("build trap wasm");
    let res = execute_wasm_via_node(art.js_path.as_ref().unwrap(), &art.wasm_path).unwrap();
    assert_ne!(res.exit_code, 0, "expected runtime trap {}", expected_code);
    assert!(
        res.stderr.contains(expected_code),
        "expected {} in stderr={}",
        expected_code,
        res.stderr
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wasm_m82_strings_unicode_and_zero_leaks() {
    let src = r#"
use string

empty = ""
show empty
show string.length(empty)
show string.contains("abc", "")
show string.contains("abc", "bc")
show string.contains("abc", "xyz")

u = "नमस्ते 🚀"
show u
show string.length(u)
show string.upper("veyxon αβ")
show string.lower("VEYXON")

var acc = ""
for i in 1..25
    acc = acc + "x"
end
show string.length(acc)
show "done: {acc}"
show acc == "xxxxxxxxxxxxxxxxxxxxxxxx"
show acc != "other"
"#;
    assert_three_way_wasm_parity("m82_strings", "m82_strings.ve", src);
    assert_zero_leaks("m82_strings", "m82_strings.ve", src);

    // Verify bounded peak linear memory under repeated string growth (coalescing free-list)
    let grow_src = r#"
var acc = ""
for i in 0..500
    acc = acc + "abcdefgh"
end
show acc == ""
"#;
    let gprog = parse("grow_str.ve", grow_src).unwrap();
    let gir = compile_to_ir("grow_str.ve", &gprog).unwrap();
    let gdir = temp_wasm_dir("grow_str_peak");
    let mut gopts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Web,
        gdir.join(".veyxon-build"),
        gdir.join("grow_str.wasm"),
    );
    gopts.no_cache = true;
    let gart = build_wasm(&gir, &gopts).expect("build grow_str");
    let node = find_optional_node().expect("node available");
    let peak_check = r#"
const fs = require("fs");
const host = require(process.argv[1]);
const bytes = fs.readFileSync(process.argv[2]);
(async () => {
  const inst = await host.run(bytes, () => {});
  const memBytes = inst.exports.memory.buffer.byteLength;
  const live = inst.exports.vy_live_allocs();
  if (live !== 0) { console.error("LEAK=" + live); process.exit(2); }
  if (memBytes > 262144) { console.error("MEM_TOO_HIGH=" + memBytes); process.exit(3); }
})();
"#;
    let pout = Command::new(&node)
        .arg("-e")
        .arg(peak_check)
        .arg(gart.js_path.as_ref().unwrap())
        .arg(&gart.wasm_path)
        .output()
        .unwrap();
    assert!(
        pout.status.success(),
        "peak memory check failed: stdout={} stderr={}",
        String::from_utf8_lossy(&pout.stdout),
        String::from_utf8_lossy(&pout.stderr)
    );
    let _ = fs::remove_dir_all(&gdir);
}

#[test]
fn wasm_m82_lists_cow_bounds_and_zero_leaks() {
    let src = r#"
use list

var empty_i: List<i32> = []
show list.length(empty_i)
list.push(empty_i, 7)
show empty_i

var nums = [1, 2, 3]
var alias = nums
list.push(alias, 4)
list.push(alias, 5)
alias[0] = 99
show nums
show alias

removed = list.remove(alias, 1)
popped = list.pop(alias)
show "removed={removed}, popped={popped}"
show alias

var flts = [1.5, 2.25]
list.push(flts, 3.75)
show flts

var flags = [true, false]
list.push(flags, true)
show flags

var strs = ["alpha", "beta", "a\tb\nc\\d"]
list.push(strs, "gamma")
strs[1] = "BETA"
for s in strs
    show s
end
show strs
"#;
    assert_three_way_wasm_parity("m82_lists", "m82_lists.ve", src);
    assert_zero_leaks("m82_lists", "m82_lists.ve", src);

    assert_wasm_trap(
        "list_oob",
        "list_oob.ve",
        "xs = [1, 2]\nshow xs[5]",
        "error[R013]",
    );
    assert_wasm_trap(
        "list_empty_pop",
        "list_empty_pop.ve",
        "use list\nvar xs: List<i32> = []\nshow list.pop(xs)",
        "error[R013]",
    );
}

#[test]
fn wasm_m82_maps_collisions_growth_and_zero_leaks() {
    let src = r#"
use map

var empty_m: Map<String, i32> = map.new()
show map.length(empty_m)
show map.contains(empty_m, "missing")
show map.remove(empty_m, "missing")

var m: Map<String, String> = map.new()
map.set(m, "b", "two")
map.set(m, "a", "one")
var m_alias = m
map.set(m_alias, "a", "ONE")
map.set(m_alias, "c", "three")
show m
show m_alias
show map.keys(m_alias)
show map.values(m_alias)
show map.remove(m_alias, "b")
show map.contains(m_alias, "b")

var big: Map<i32, i32> = map.new()
for i in 0..60
    map.set(big, i * 17, i)
end
for i in 0..30
    discard = map.remove(big, i * 17)
end
for i in 0..10
    map.set(big, i * 17, i + 100)
end
show map.length(big)
show map.get(big, 5 * 17)
show map.get(big, 45 * 17)

var bf: Map<Bool, f64> = map.new()
map.set(bf, true, 3.5)
map.set(bf, false, 1.25)
show bf
"#;
    assert_three_way_wasm_parity("m82_maps", "m82_maps.ve", src);
    assert_zero_leaks("m82_maps", "m82_maps.ve", src);

    assert_wasm_trap(
        "map_miss",
        "map_miss.ve",
        "use map\nvar m: Map<String, i32> = map.new()\nshow map.get(m, \"nope\")",
        "error[R016]",
    );
}

#[test]
fn wasm_m82_four_way_parity_and_stdlib() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir.parent().unwrap().parent().unwrap();
    let example = root
        .join("examples")
        .join("wasm")
        .join("collections_web.ve");
    let src = fs::read_to_string(&example).expect("read collections_web.ve");

    // 3-way (Interpreter, VM, WASM debug/release) + zero leaks
    assert_three_way_wasm_parity("collections_web", "examples/wasm/collections_web.ve", &src);
    assert_zero_leaks("collections_web", "examples/wasm/collections_web.ve", &src);

    // 4th way: Native LLVM parity on the exact same program
    let program = parse("examples/wasm/collections_web.ve", &src).unwrap();
    let ir = compile_to_ir("examples/wasm/collections_web.ve", &program).unwrap();
    let mut interp = Interpreter::new("examples/wasm/collections_web.ve");
    interp.execute(&program).unwrap();
    let expected = interp.output().join("\n");

    let dir = temp_wasm_dir("collections_native_parity");
    let native_exe = dir.join(if cfg!(windows) {
        "collections_web.exe"
    } else {
        "collections_web"
    });
    let mut nopts = veyxon_backend_llvm::BuildOptions::new(
        BuildProfile::Release,
        veyxon_backend_llvm::BuildTarget::host_default(),
        dir.join(".veyxon-build"),
        native_exe.clone(),
    );
    nopts.no_cache = true;
    nopts.source_inputs = vec![("examples/wasm/collections_web.ve".to_string(), src)];
    veyxon_backend_llvm::build_native(&ir, &nopts).expect("native build succeeds");
    let nat_out = Command::new(&native_exe)
        .output()
        .expect("run native binary");
    assert!(nat_out.status.success());
    let nat_stdout = String::from_utf8_lossy(&nat_out.stdout)
        .replace("\r\n", "\n")
        .trim_end_matches('\n')
        .to_string();
    assert_eq!(nat_stdout, expected, "Native vs WASM parity mismatch");

    // Verify math.pow & time.now() in WASM
    let time_src = r#"
use math
use time
show math.pow(2, 10)
show math.pow(-0.0, 3.0)
show math.max(3.5, 9.25)
t = time.now()
show t > 1700000000.0
"#;
    let tprog = parse("time_pow.ve", time_src).unwrap();
    let tir = compile_to_ir("time_pow.ve", &tprog).unwrap();
    let mut topts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Web,
        dir.join(".veyxon-build"),
        dir.join("time_pow.wasm"),
    );
    topts.no_cache = true;
    let tart = build_wasm(&tir, &topts).expect("build time_pow wasm");
    let texec = execute_wasm_via_node(tart.js_path.as_ref().unwrap(), &tart.wasm_path).unwrap();
    assert_eq!(texec.exit_code, 0, "stderr={}", texec.stderr);
    assert_eq!(texec.stdout.trim(), "1024.0\n-0.0\n9.25\ntrue");

    let _ = fs::remove_dir_all(&dir);
}

fn has_wasi_toolchain_and_runtime() -> bool {
    WasiToolchainPaths::discover("wasi_check.ve").is_ok() && find_optional_wasmtime().is_some()
}

fn run_wasi_via_wasmtime(wasm_path: &PathBuf, extra_args: &[&str]) -> (i32, String, String) {
    let wasmtime = find_optional_wasmtime().expect("wasmtime available in test environment");
    let out = Command::new(&wasmtime)
        .arg("run")
        .args(extra_args)
        .arg(wasm_path)
        .output()
        .expect("run wasmtime");
    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout)
        .replace("\r\n", "\n")
        .trim_end_matches('\n')
        .to_string();
    let stderr = String::from_utf8_lossy(&out.stderr)
        .replace("\r\n", "\n")
        .to_string();
    (code, stdout, stderr)
}

#[test]
fn wasi_component_vertical_slice_and_wit_validation() {
    if !has_wasi_toolchain_and_runtime() {
        eprintln!("skipping wasi_component_vertical_slice_and_wit_validation: wasm32-wasip2 or wasmtime not installed");
        return;
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir.parent().unwrap().parent().unwrap();
    let hello_path = root.join("examples").join("wasi").join("hello_wasi.ve");
    let src = fs::read_to_string(&hello_path).expect("read hello_wasi.ve");

    let program = parse("examples/wasi/hello_wasi.ve", &src).unwrap();
    let ir = compile_to_ir("examples/wasi/hello_wasi.ve", &program).unwrap();

    // Generic wasm32-wasi remains rejected (Q-022 OPEN).
    let rej = WasmTarget::Wasm32Wasi.ensure_supported("hello_wasi.ve", Span::new(1, 1, 1));
    assert!(rej.is_err());
    assert_eq!(rej.unwrap_err()[0].code, "WASM005");

    for profile in [BuildProfile::Debug, BuildProfile::Release] {
        let dir = temp_wasm_dir(&format!("wasi_hello_{}", profile.as_str()));
        let out_wasm = dir.join("hello_wasi.wasm");
        let mut opts = WasmBuildOptions::new(
            profile,
            WasmTarget::Wasm32Wasip2,
            dir.join(".veyxon-build"),
            out_wasm.clone(),
        );
        opts.no_cache = true;
        opts.source_inputs = vec![("examples/wasi/hello_wasi.ve".to_string(), src.clone())];

        let artifacts = build_wasm(&ir, &opts).expect("build wasm32-wasip2 component");
        assert!(artifacts.wasm_path.is_file());
        assert!(artifacts.js_path.is_none());
        assert!(artifacts.html_path.is_none());
        assert_eq!(artifacts.target_triple, "wasm32-wasip2");
        if find_optional_wasm_tools().is_some() {
            assert_eq!(artifacts.validator, WasmValidatorKind::WasmTools);
        } else {
            assert_eq!(artifacts.validator, WasmValidatorKind::HeaderOnly);
        }

        let bytes = fs::read(&artifacts.wasm_path).unwrap();
        validate_wasm_component_magic_and_version(&bytes).expect("component header");

        if let Some(wasm_tools) = find_optional_wasm_tools() {
            let wit = Command::new(&wasm_tools)
                .args(["component", "wit"])
                .arg(&artifacts.wasm_path)
                .output()
                .expect("wasm-tools component wit");
            assert!(wit.status.success());
            let wit_txt = String::from_utf8_lossy(&wit.stdout);
            assert!(
                wit_txt.contains("wasi:cli/run"),
                "expected wasi:cli/run export in WIT: {}",
                wit_txt
            );
        }

        let (code, stdout, stderr) = run_wasi_via_wasmtime(&artifacts.wasm_path, &[]);
        assert_eq!(code, 0, "wasmtime stderr={}", stderr);
        assert_eq!(stdout, "Hello from VEYXON WASI!\n42\nComponent Model ready");

        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn wasi_five_way_parity_and_collections_stdlib() {
    if !has_wasi_toolchain_and_runtime() {
        eprintln!("skipping wasi_five_way_parity_and_collections_stdlib: wasm32-wasip2 or wasmtime not installed");
        return;
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir.parent().unwrap().parent().unwrap();
    let example = root
        .join("examples")
        .join("wasi")
        .join("collections_wasi.ve");
    let src = fs::read_to_string(&example).expect("read collections_wasi.ve");
    let file = "examples/wasi/collections_wasi.ve";

    let program = parse(file, &src).unwrap();
    let ir = compile_to_ir(file, &program).unwrap();

    // 1. Interpreter
    let mut interp = Interpreter::new(file);
    interp.execute(&program).unwrap();
    let expected = interp.output().join("\n");

    // 2. Bytecode VM
    let vm_out = run_program_in_vm(file, &program).unwrap().join("\n");
    assert_eq!(vm_out, expected, "VM mismatch");

    // 3. Native LLVM
    let dir = temp_wasm_dir("wasi_5way");
    let native_exe = dir.join(if cfg!(windows) {
        "collections_wasi.exe"
    } else {
        "collections_wasi"
    });
    let mut nopts = veyxon_backend_llvm::BuildOptions::new(
        BuildProfile::Release,
        veyxon_backend_llvm::BuildTarget::host_default(),
        dir.join(".veyxon-build"),
        native_exe.clone(),
    );
    nopts.no_cache = true;
    nopts.source_inputs = vec![(file.to_string(), src.clone())];
    veyxon_backend_llvm::build_native(&ir, &nopts).expect("native build");
    let nat_out = Command::new(&native_exe).output().expect("run native");
    assert!(nat_out.status.success());
    let nat_stdout = String::from_utf8_lossy(&nat_out.stdout)
        .replace("\r\n", "\n")
        .trim_end_matches('\n')
        .to_string();
    assert_eq!(nat_stdout, expected, "Native mismatch");

    // 4. WebAssembly (wasm32-web)
    let web_wasm = dir.join("collections_web.wasm");
    let mut wopts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Web,
        dir.join(".veyxon-build"),
        web_wasm,
    );
    wopts.no_cache = true;
    wopts.source_inputs = vec![(file.to_string(), src.clone())];
    let wart = build_wasm(&ir, &wopts).expect("wasm32-web build");
    let wexec = execute_wasm_via_node(wart.js_path.as_ref().unwrap(), &wart.wasm_path).unwrap();
    assert_eq!(wexec.exit_code, 0, "web stderr={}", wexec.stderr);
    assert_eq!(
        wexec.stdout.replace("\r\n", "\n").trim_end_matches('\n'),
        expected,
        "wasm32-web mismatch"
    );

    // 5. WASI 0.2 Component (wasm32-wasip2)
    let wasi_wasm = dir.join("collections_wasi.wasm");
    let mut wasi_opts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Wasip2,
        dir.join(".veyxon-build"),
        wasi_wasm,
    );
    wasi_opts.no_cache = true;
    wasi_opts.source_inputs = vec![(file.to_string(), src)];
    let wasi_art = build_wasm(&ir, &wasi_opts).expect("wasm32-wasip2 build");
    let (code, wasi_stdout, stderr) = run_wasi_via_wasmtime(&wasi_art.wasm_path, &[]);
    assert_eq!(code, 0, "wasi stderr={}", stderr);
    assert_eq!(wasi_stdout, expected, "wasm32-wasip2 mismatch");

    // Also verify time.now() & math.pow() in WASI
    let time_src = "use time\nuse math\nshow math.pow(2.0, 10.0)\nshow time.now() > 1700000000.0";
    let tp = parse("wasi_time.ve", time_src).unwrap();
    let tir = compile_to_ir("wasi_time.ve", &tp).unwrap();
    let mut topts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Wasip2,
        dir.join(".veyxon-build"),
        dir.join("wasi_time.wasm"),
    );
    topts.no_cache = true;
    let tart = build_wasm(&tir, &topts).expect("wasi time build");
    let (tcode, tstdout, tstderr) = run_wasi_via_wasmtime(&tart.wasm_path, &[]);
    assert_eq!(tcode, 0, "wasi time stderr={}", tstderr);
    assert_eq!(tstdout, "1024.0\ntrue");

    let _ = fs::remove_dir_all(&dir);
}

fn assert_wasi_trap(tag: &str, file: &str, src: &str, expected_code: &str) {
    let program = parse(file, src).unwrap();
    let ir = compile_to_ir(file, &program).unwrap();
    let dir = temp_wasm_dir(&format!("wasi_trap_{}", tag));
    let mut opts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Wasip2,
        dir.join(".veyxon-build"),
        dir.join(format!("{}.wasm", tag)),
    );
    opts.no_cache = true;
    opts.source_inputs = vec![(file.to_string(), src.to_string())];
    let art = build_wasm(&ir, &opts).expect("build wasi trap");
    let (code, _stdout, stderr) = run_wasi_via_wasmtime(&art.wasm_path, &[]);
    assert_ne!(code, 0, "expected non-zero exit for {}", expected_code);
    assert!(
        stderr.contains(expected_code),
        "expected {} in stderr={}",
        expected_code,
        stderr
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wasi_runtime_traps_cache_and_capability_isolation() {
    if !has_wasi_toolchain_and_runtime() {
        eprintln!("skipping wasi_runtime_traps_cache_and_capability_isolation: wasm32-wasip2 or wasmtime not installed");
        return;
    }
    assert_wasi_trap(
        "ovf",
        "ovf.ve",
        "var a = 2147483647\nshow a + 1",
        "error[R005]",
    );
    assert_wasi_trap(
        "divz",
        "divz.ve",
        "var a = 10\nvar b = 0\nshow a / b",
        "error[R006]",
    );
    assert_wasi_trap("oob", "oob.ve", "a = [1, 2]\nshow a[5]", "error[R013]");
    assert_wasi_trap(
        "map_miss",
        "map_miss.ve",
        "use map\nvar m: Map<String, i32> = map.new()\nshow map.get(m, \"missing\")",
        "error[R016]",
    );

    // Cache hit + capability isolation check (runs with zero --dir grants).
    let dir = temp_wasm_dir("wasi_cache_cap");
    let src = "name = \"Sandbox\"\nshow \"Hello {name}\"";
    let p = parse("cap.ve", src).unwrap();
    let ir = compile_to_ir("cap.ve", &p).unwrap();
    let mut opts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Wasip2,
        dir.join(".veyxon-build"),
        dir.join("cap.wasm"),
    );
    opts.source_inputs = vec![("cap.ve".to_string(), src.to_string())];
    let first = build_wasm(&ir, &opts).expect("first wasi build");
    assert!(!first.cache_hit);
    let second = build_wasm(&ir, &opts).expect("cached wasi build");
    assert!(second.cache_hit);

    let (code, stdout, stderr) = run_wasi_via_wasmtime(&second.wasm_path, &[]);
    assert_eq!(code, 0, "stderr={}", stderr);
    assert_eq!(stdout, "Hello Sandbox");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wasi_m85_filesystem_capabilities_and_isolation() {
    if !has_wasi_toolchain_and_runtime() {
        eprintln!(
            "skipping wasi_m85_filesystem_capabilities_and_isolation: wasm32-wasip2 or wasmtime not installed"
        );
        return;
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir.parent().unwrap().parent().unwrap();
    let fs_example = root.join("examples").join("wasi").join("filesystem.ve");
    let src = fs::read_to_string(&fs_example).expect("read filesystem.ve");

    let program = parse("examples/wasi/filesystem.ve", &src).unwrap();
    let ir = compile_to_ir("examples/wasi/filesystem.ve", &program).unwrap();

    let dir = temp_wasm_dir("wasi_m85_fs");
    let sandbox = dir.join("sandbox");
    fs::create_dir_all(&sandbox).unwrap();
    fs::write(dir.join("outside.txt"), "TOP_SECRET").unwrap();

    let wasm_path = dir.join("filesystem.wasm");
    let mut opts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Wasip2,
        dir.join(".veyxon-build"),
        wasm_path.clone(),
    );
    opts.no_cache = true;
    opts.source_inputs = vec![("examples/wasi/filesystem.ve".to_string(), src)];
    let art = build_wasm(&ir, &opts).expect("build filesystem.ve");

    // 1. Allowed preopen directory succeeds
    let dir_arg = format!("{}::/sandbox", sandbox.display());
    let (code, stdout, stderr) = run_wasi_via_wasmtime(&art.wasm_path, &["--dir", &dir_arg]);
    assert_eq!(code, 0, "stderr={}", stderr);
    assert_eq!(stdout, "true\n14\nHello WASI FS!\n1\n[\"hello.txt\"]");
    assert_eq!(
        fs::read_to_string(sandbox.join("hello.txt")).unwrap(),
        "Hello WASI FS!"
    );

    // 2. Denied without --dir permissions
    let (code_no_dir, _out, err_no_dir) = run_wasi_via_wasmtime(&art.wasm_path, &[]);
    assert_ne!(code_no_dir, 0);
    assert!(
        err_no_dir.contains("error[R021]") || err_no_dir.contains("error[R022]"),
        "expected R021/R022 without --dir, got: {}",
        err_no_dir
    );

    // 3. Empty file & larger file (> 64 KB) inside allowed dir
    let large_src = r#"
use fs
use string
fs.write_text("/sandbox/empty.txt", "")
show fs.size("/sandbox/empty.txt")
show fs.read_text("/sandbox/empty.txt")

var big = "0123456789abcdef"
var i = 0
while i < 12
    big = big + big
    i = i + 1
end
fs.write_text("/sandbox/big.txt", big)
show fs.size("/sandbox/big.txt")
read_back = fs.read_text("/sandbox/big.txt")
show string.length(read_back) == 65536
"#;
    let lp = parse("large_fs.ve", large_src).unwrap();
    let lir = compile_to_ir("large_fs.ve", &lp).unwrap();
    let mut lopts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Wasip2,
        dir.join(".veyxon-build"),
        dir.join("large_fs.wasm"),
    );
    lopts.no_cache = true;
    let lart = build_wasm(&lir, &lopts).expect("build large_fs");
    let (lcode, lout, lerr) = run_wasi_via_wasmtime(&lart.wasm_path, &["--dir", &dir_arg]);
    assert_eq!(lcode, 0, "stderr={}", lerr);
    assert_eq!(lout, "0\n\n65536\ntrue");

    // 4. Negative security cases: missing file, traversal, host absolute path
    for (tag, bad_path) in [
        ("missing", "/sandbox/does_not_exist.txt"),
        ("traversal", "/sandbox/../outside.txt"),
        (
            "host_abs",
            if cfg!(windows) {
                "C:\\Windows\\System32\\drivers\\etc\\hosts"
            } else {
                "/etc/passwd"
            },
        ),
    ] {
        let escaped = bad_path.replace('\\', "\\\\");
        let neg_src = format!("use fs\nshow fs.read_text(\"{}\")", escaped);
        let np = parse(&format!("{}.ve", tag), &neg_src).unwrap();
        let nir = compile_to_ir(&format!("{}.ve", tag), &np).unwrap();
        let mut nopts = WasmBuildOptions::new(
            BuildProfile::Release,
            WasmTarget::Wasm32Wasip2,
            dir.join(".veyxon-build"),
            dir.join(format!("{}.wasm", tag)),
        );
        nopts.no_cache = true;
        let nart = build_wasm(&nir, &nopts).expect("build neg fs");
        let (ncode, nout, nerr) = run_wasi_via_wasmtime(&nart.wasm_path, &["--dir", &dir_arg]);
        assert_ne!(ncode, 0, "{} should fail safely, stdout={}", tag, nout);
        assert!(
            nerr.contains("error[R021]") || nerr.contains("error[R022]"),
            "{} expected R021/R022 in stderr={}",
            tag,
            nerr
        );
        assert!(!nout.contains("TOP_SECRET"), "secret leaked via {}", tag);
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wasi_m85_environment_capabilities_and_isolation() {
    if !has_wasi_toolchain_and_runtime() {
        eprintln!(
            "skipping wasi_m85_environment_capabilities_and_isolation: wasm32-wasip2 or wasmtime not installed"
        );
        return;
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir.parent().unwrap().parent().unwrap();
    let env_example = root.join("examples").join("wasi").join("environment.ve");
    let src = fs::read_to_string(&env_example).expect("read environment.ve");

    let program = parse("examples/wasi/environment.ve", &src).unwrap();
    let ir = compile_to_ir("examples/wasi/environment.ve", &program).unwrap();

    let dir = temp_wasm_dir("wasi_m85_env");
    let mut opts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Wasip2,
        dir.join(".veyxon-build"),
        dir.join("environment.wasm"),
    );
    opts.no_cache = true;
    opts.source_inputs = vec![("examples/wasi/environment.ve".to_string(), src)];
    let art = build_wasm(&ir, &opts).expect("build environment.ve");

    // 1. Explicit --env passing (present, empty, unicode, missing)
    let (code, stdout, stderr) = run_wasi_via_wasmtime(
        &art.wasm_path,
        &[
            "--env",
            "VEYXON_TEST=hello",
            "--env",
            "VEYXON_EMPTY=",
            "--env",
            "VEYXON_UNI=नमस्ते",
        ],
    );
    assert_eq!(code, 0, "stderr={}", stderr);
    assert_eq!(stdout, "true\nhello\ntrue\n\ntrue\nनमस्ते\nfalse");

    // 2. Host environment variables are NOT leaked without explicit --env
    let wasmtime = find_optional_wasmtime().unwrap();
    let leak_out = Command::new(&wasmtime)
        .env("VEYXON_TEST", "host_secret_value")
        .arg("run")
        .arg(&art.wasm_path)
        .output()
        .expect("run wasmtime without --env");
    assert!(
        !leak_out.status.success(),
        "missing --env should trap on env.get"
    );
    let leak_stderr = String::from_utf8_lossy(&leak_out.stderr);
    assert!(
        leak_stderr.contains("error[R023]"),
        "expected R023 in stderr={}",
        leak_stderr
    );
    assert!(
        !String::from_utf8_lossy(&leak_out.stdout).contains("host_secret_value"),
        "host env variable leaked without --env"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wasi_m85_unsupported_backends_fail_safely() {
    for (file, src) in [
        (
            "fs_unavail.ve",
            "use fs\nshow fs.read_text(\"/sandbox/a.txt\")",
        ),
        ("env_unavail.ve", "use env\nshow env.get(\"VEYXON_TEST\")"),
    ] {
        let program = parse(file, src).unwrap();
        let ir = compile_to_ir(file, &program).unwrap();

        // 1. Interpreter rejects with R021
        let mut interp = Interpreter::new(file);
        let ierr = interp.execute(&program).unwrap_err();
        assert_eq!(ierr.code, "R021");

        // 2. Bytecode VM rejects with R021
        let verr = run_program_in_vm(file, &program).unwrap_err();
        assert_eq!(verr[0].code, "R021");

        // 3. wasm32-web rejects at compile time with WASM001
        let web_err = emit_wasm_llvm_ir(&ir, WasmTarget::Wasm32Web.triple()).unwrap_err();
        assert_eq!(web_err[0].code, "WASM001");

        // 4. Native LLVM accepts fs/env (sandboxed at runtime: fs root =
        // VEYXON_FS_ROOT or cwd, env via VEYXON_ALLOW_ENV allowlist), so IR
        // emission succeeds without requiring external LLVM tools.
        let native_ir = veyxon_backend_llvm::emit_llvm_ir(
            &ir,
            veyxon_backend_llvm::BuildTarget::host_default().triple(),
        )
        .expect("native fs/env IR emit")
        .llvm_ir;
        let rt_call = if file.starts_with("fs") {
            "call ptr @veyxon_rt_fs_read_text"
        } else {
            "call ptr @veyxon_rt_env_get"
        };
        assert!(
            native_ir.contains(rt_call),
            "native IR missing {} for {}:\n{}",
            rt_call,
            file,
            native_ir
        );
    }
}

#[test]
fn wasm_m86_browser_capabilities_and_isolation() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir.parent().unwrap().parent().unwrap();
    let dir = temp_wasm_dir("m86_browser_caps");

    let storage_src = fs::read_to_string(root.join("examples/wasm/browser_storage.ve"))
        .expect("browser_storage.ve");
    let fetch_src =
        fs::read_to_string(root.join("examples/wasm/browser_fetch.ve")).expect("browser_fetch.ve");

    let sp = parse("examples/wasm/browser_storage.ve", &storage_src).unwrap();
    let sir = compile_to_ir("examples/wasm/browser_storage.ve", &sp).unwrap();
    let mut sopts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Web,
        dir.join(".veyxon-build"),
        dir.join("browser_storage.wasm"),
    );
    sopts.no_cache = true;
    let sart = build_wasm(&sir, &sopts).expect("build browser_storage.wasm");

    let fp = parse("examples/wasm/browser_fetch.ve", &fetch_src).unwrap();
    let fir = compile_to_ir("examples/wasm/browser_fetch.ve", &fp).unwrap();
    let mut fopts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Web,
        dir.join(".veyxon-build"),
        dir.join("browser_fetch.wasm"),
    );
    fopts.no_cache = true;
    let fart = build_wasm(&fir, &fopts).expect("build browser_fetch.wasm");

    let node = find_optional_node().expect("Node.js available");
    let js_path = fart.js_path.as_ref().unwrap();
    let syntax_chk = Command::new(&node)
        .arg("--check")
        .arg(js_path)
        .output()
        .unwrap();
    assert!(
        syntax_chk.status.success(),
        "JS syntax check failed: {}",
        String::from_utf8_lossy(&syntax_chk.stderr)
    );

    let test_script = r#"
const fs = require("fs");
const http = require("http");
const assert = require("assert");
const VeyxonWasm = require(process.argv[1]);
const storageWasm = fs.readFileSync(process.argv[2]);
const fetchWasm = fs.readFileSync(process.argv[3]);

(async () => {
  // 1. Default deny-by-default capabilities
  const outDefault = [];
  const defaultApp = await VeyxonWasm.create({
    source: storageWasm,
    onOutput: (l) => outDefault.push(l),
  });
  assert.deepStrictEqual(defaultApp.capabilities, {
    storage: false,
    fileAccess: false,
    network: false,
  });
  assert.strictEqual(defaultApp.storage, null);
  assert.strictEqual(defaultApp.fileAccess, null);
  assert.strictEqual(defaultApp.network, null);
  assert.deepStrictEqual(outDefault, [
    "OPFS STORAGE CAPABILITY READY",
    "Origin-private storage requires explicit capabilities.storage = true",
  ]);

  // 2. Storage enabled: path traversal & absolute path rejections, plus graceful Node OPFS fallback
  const stApp = await VeyxonWasm.create({
    source: storageWasm,
    onOutput: () => {},
    capabilities: { storage: true },
  });
  assert.strictEqual(stApp.capabilities.storage, true);
  assert.ok(stApp.storage);
  for (const badPath of ["/etc/passwd", "../secret.txt", "a\\b", "C:foo", "bad\x00name", ""]) {
    await assert.rejects(() => stApp.storage.writeText(badPath, "x"), /error\[B001\]/);
    await assert.rejects(() => stApp.storage.readText(badPath), /error\[B001\]/);
  }
  await assert.rejects(() => stApp.storage.readText("ok.txt"), /error\[B002\]/);

  // 3. FileSystem Access fallback in Node
  const faApp = await VeyxonWasm.create({
    source: storageWasm,
    onOutput: () => {},
    capabilities: { fileAccess: true },
  });
  assert.strictEqual(faApp.fileAccess.isSupported(), false);
  await assert.rejects(() => faApp.fileAccess.pickAndReadText(), /error\[B002\]/);

  // 4. Controlled network fetch against local HTTP test server
  const server = http.createServer((req, res) => {
    if (req.url === "/ok") {
      res.writeHead(200, { "Content-Type": "text/plain" });
      res.end("hello-fetch");
    } else if (req.url === "/large") {
      res.writeHead(200, { "Content-Type": "text/plain" });
      res.end("0123456789012345678901234567890123456789");
    } else if (req.url === "/slow") {
      setTimeout(() => {
        res.writeHead(200);
        res.end("late");
      }, 4500);
    } else {
      res.writeHead(404);
      res.end("nope");
    }
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const port = server.address().port;
  const allowedOrigin = `http://127.0.0.1:${port}`;

  try {
    const outFetch = [];
    const netApp = await VeyxonWasm.create({
      source: fetchWasm,
      onOutput: (l) => outFetch.push(l),
      capabilities: {
        network: {
          allowedOrigins: [allowedOrigin],
          allowedMethods: ["GET"],
          maxResponseBytes: 24,
          timeoutMs: 30000,
        },
      },
    });
    assert.deepStrictEqual(outFetch, [
      "BROWSER FETCH CAPABILITY READY",
      "Network fetch requires explicit allowedOrigins allowlist",
    ]);

    const okRes = await netApp.network.fetchText(`${allowedOrigin}/ok`);
    assert.strictEqual(okRes.ok, true);
    assert.strictEqual(okRes.status, 200);
    assert.strictEqual(okRes.text, "hello-fetch");

    await assert.rejects(() => netApp.network.fetchText("https://example.com/"), /error\[B001\]/);
    await assert.rejects(() => netApp.network.fetchText("file:///etc/passwd"), /error\[B001\]/);
    await assert.rejects(() => netApp.network.fetchText("not a url"), /error\[B001\]/);
    await assert.rejects(() => netApp.network.fetchText(`${allowedOrigin}/ok`, { method: "POST" }), /error\[B001\]/);
    await assert.rejects(() => netApp.network.fetchText(`${allowedOrigin}/ok`, { headers: { "X-Secret": "1" } }), /error\[B001\]/);
    await assert.rejects(() => netApp.network.fetchText(`${allowedOrigin}/large`), /error\[B003\]/);
    /* Short timeout budget only for the timeout case, so the success paths above do not race a tight deadline on loaded CI runners. */ const slowApp = await VeyxonWasm.create({ source: fetchWasm, onOutput: () => {}, capabilities: { network: { allowedOrigins: [allowedOrigin], allowedMethods: ["GET"], maxResponseBytes: 24, timeoutMs: 1000 } } }); await assert.rejects(() => slowApp.network.fetchText(`${allowedOrigin}/slow`), /error\[B004\]/);
  } finally {
    server.close();
  }
})().catch((err) => {
  console.error(err);
  process.exit(1);
});
"#;

    let out = Command::new(&node)
        .arg("-e")
        .arg(test_script)
        .arg(js_path)
        .arg(&sart.wasm_path)
        .arg(&fart.wasm_path)
        .output()
        .expect("run node capability suite");
    assert!(
        out.status.success(),
        "Node browser-capability test failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn m811_tensor_browser_rejections_are_explicit_wasm001() {
    let cases: &[(&str, &str)] = &[
        (
            "zeros",
            "use tensor\nvar a: Tensor<i32> = tensor.zeros([2])\nshow tensor.rank(a)",
        ),
        (
            "ones",
            "use tensor\nvar a: Tensor<i32> = tensor.ones([2])\nshow tensor.rank(a)",
        ),
        (
            "full",
            "use tensor\nvar a: Tensor<i32> = tensor.full([2], 7)\nshow a",
        ),
        (
            "from_list",
            "use tensor\nvar a: Tensor<i32> = tensor.from_list([1, 2], [2])\nshow a",
        ),
        (
            "to_f32",
            "use tensor\nvar a: Tensor<f64> = tensor.zeros([2])\nvar b: Tensor<f32> = tensor.to_f32(a)\nshow b",
        ),
        (
            "to_f64",
            "use tensor\nvar a: Tensor<f32> = tensor.zeros([2])\nvar b: Tensor<f64> = tensor.to_f64(a)\nshow b",
        ),
        (
            "add",
            "use tensor\nvar a: Tensor<i32> = tensor.zeros([2])\nshow tensor.add(a, a)",
        ),
        (
            "sub",
            "use tensor\nvar a: Tensor<i32> = tensor.zeros([2])\nshow tensor.sub(a, a)",
        ),
        (
            "mul",
            "use tensor\nvar a: Tensor<i32> = tensor.zeros([2])\nshow tensor.mul(a, a)",
        ),
        (
            "div",
            "use tensor\nvar a: Tensor<i32> = tensor.ones([2])\nshow tensor.div(a, a)",
        ),
        (
            "matmul",
            "use tensor\nvar a: Tensor<i32> = tensor.ones([2, 2])\nshow tensor.matmul(a, a)",
        ),
        (
            "reshape",
            "use tensor\nvar a: Tensor<i32> = tensor.ones([2, 2])\nshow tensor.reshape(a, [4])",
        ),
        (
            "sum",
            "use tensor\nvar a: Tensor<i32> = tensor.ones([2])\nshow tensor.sum(a)",
        ),
        (
            "shape",
            "use tensor\nvar a: Tensor<i32> = tensor.ones([2, 2])\nshow tensor.shape(a)",
        ),
        (
            "rank",
            "use tensor\nvar a: Tensor<i32> = tensor.ones([2, 2])\nshow tensor.rank(a)",
        ),
        (
            "numel",
            "use tensor\nvar a: Tensor<i32> = tensor.ones([2, 2])\nshow tensor.numel(a)",
        ),
        (
            "dtype",
            "use tensor\nvar a: Tensor<i32> = tensor.ones([2, 2])\nshow tensor.dtype(a)",
        ),
        (
            "at",
            "use tensor\nvar a: Tensor<i32> = tensor.ones([2])\nshow tensor.at(a, [0])",
        ),
        (
            "show",
            "use tensor\nvar a: Tensor<i32> = tensor.from_list([1, 2], [2])\nshow a",
        ),
        (
            "interpolate",
            "use tensor\nvar a: Tensor<i32> = tensor.from_list([1, 2], [2])\nshow \"{a}\"",
        ),
    ];
    for (tag, src) in cases {
        let file = format!("web_tensor_{}.ve", tag);
        let program = parse(&file, src).unwrap_or_else(|e| panic!("parse {}: {:?}", tag, e));
        let ir = compile_to_ir(&file, &program).unwrap_or_else(|e| panic!("ir {}: {:?}", tag, e));
        let errs = emit_wasm_llvm_ir(&ir, WasmTarget::Wasm32Web.triple())
            .expect_err(&format!("wasm32-web must reject tensor case '{}'", tag));
        assert!(
            errs.iter().any(|d| d.code == "WASM001"),
            "case '{}' expected WASM001, got {:?}",
            tag,
            errs.iter().map(|d| &d.code).collect::<Vec<_>>()
        );
    }

    // WASI target keeps tensor IR supported (runtime symbols are referenced).
    let wasi_src = "use tensor\nvar a: Tensor<i32> = tensor.from_list([1, 2, 3, 4], [2, 2])\nvar b: Tensor<i32> = tensor.add(a, a)\nshow b\nshow \"{b}\"\n";
    let p = parse("wasi_tensor_ir.ve", wasi_src).unwrap();
    let ir = compile_to_ir("wasi_tensor_ir.ve", &p).unwrap();
    let m = emit_wasm_llvm_ir_for_target(
        &ir,
        WasmTarget::Wasm32Wasip2,
        WasmTarget::Wasm32Wasip2.triple(),
    )
    .expect("wasm32-wasip2 must emit tensor LLVM IR");
    assert!(m.llvm_ir.contains("@veyxon_wasi_tensor_from_list"));
    assert!(m.llvm_ir.contains("@veyxon_wasi_tensor_add"));
    assert!(m.llvm_ir.contains("@veyxon_wasi_show_tensor"));
    assert!(m.llvm_ir.contains("@veyxon_wasi_tensor_to_string"));
}

#[test]
fn m811_wasi_tensor_parity_traps_and_budget() {
    if !has_wasi_toolchain_and_runtime() {
        eprintln!("skipping m811_wasi_tensor_parity_traps_and_budget: wasm32-wasip2 or wasmtime not installed");
        return;
    }
    let src = r#"use tensor

var a: Tensor<i32> = tensor.from_list([1, 2, 3, 4], [2, 2])
var b: Tensor<i32> = tensor.full([2, 2], 2)
var c: Tensor<i32> = tensor.add(a, b)
show c
show tensor.sub(c, b)
show tensor.mul(c, b)
show tensor.div(c, b)
show tensor.sum(c)
show tensor.at(c, [1, 1])
show tensor.shape(c)
show tensor.rank(c)
show tensor.numel(c)
show tensor.dtype(c)
var z: Tensor<f32> = tensor.zeros([2, 2])
show z
show tensor.to_f64(z)
var d: Tensor<f64> = tensor.from_list([1.5, 2.5, 3.5, 4.5], [2, 2])
var f: Tensor<f32> = tensor.to_f32(d)
show f
show tensor.to_f64(f)
var bf: Tensor<f64> = tensor.full([2, 2], 2.0)
var mf: Tensor<f64> = tensor.from_list([1.0, 2.0, 3.0, 4.0], [2, 2])
show tensor.matmul(mf, bf)
var o: Tensor<i32> = tensor.ones([2, 2])
show o
var r: Tensor<i32> = tensor.reshape(c, [4])
show r
show "{r}"
"#;
    let file = "m811_wasi_tensor.ve";
    let program = parse(file, src).unwrap();
    let ir = compile_to_ir(file, &program).unwrap();

    let mut interp = Interpreter::new(file);
    interp.execute(&program).unwrap();
    let expected = interp.output().join("\n");
    let vm_out = run_program_in_vm(file, &program).unwrap().join("\n");
    assert_eq!(
        vm_out, expected,
        "VM parity mismatch for WASI tensor program"
    );

    let dir = temp_wasm_dir("m811_wasi_tensor");
    let mut release_wasm = None;
    for profile in [BuildProfile::Debug, BuildProfile::Release] {
        let out_wasm = dir.join(format!("m811_tensor_{}.wasm", profile.as_str()));
        let mut opts = WasmBuildOptions::new(
            profile,
            WasmTarget::Wasm32Wasip2,
            dir.join(".veyxon-build"),
            out_wasm,
        );
        opts.no_cache = true;
        opts.source_inputs = vec![(file.to_string(), src.to_string())];
        let art = build_wasm(&ir, &opts).expect("build wasm32-wasip2 tensor component");
        let bytes = fs::read(&art.wasm_path).unwrap();
        validate_wasm_component_magic_and_version(&bytes).expect("component header");
        let (code, stdout, stderr) = run_wasi_via_wasmtime(&art.wasm_path, &[]);
        assert_eq!(code, 0, "wasmtime ({:?}) stderr={}", profile, stderr);
        assert_eq!(
            stdout, expected,
            "WASI tensor parity mismatch ({:?})",
            profile
        );
        if profile == BuildProfile::Release {
            release_wasm = Some(art.wasm_path);
        }
    }

    // Budget override is honored only when the host grants the env var.
    let budget_src = "use tensor\nvar a: Tensor<i32> = tensor.zeros([16])\nshow tensor.sum(a)\n";
    let bp = parse("m811_wasi_tensor_budget.ve", budget_src).unwrap();
    let bir = compile_to_ir("m811_wasi_tensor_budget.ve", &bp).unwrap();
    let budget_wasm = dir.join("m811_tensor_budget.wasm");
    let mut bopts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Wasip2,
        dir.join(".veyxon-build"),
        budget_wasm,
    );
    bopts.no_cache = true;
    bopts.source_inputs = vec![(
        "m811_wasi_tensor_budget.ve".to_string(),
        budget_src.to_string(),
    )];
    let bart = build_wasm(&bir, &bopts).expect("build wasi tensor budget component");
    let (code, stdout, stderr) = run_wasi_via_wasmtime(
        &bart.wasm_path,
        &["--env", "VEYXON_TENSOR_BUDGET_BYTES=1024"],
    );
    assert_eq!(code, 0, "budget grant stderr={}", stderr);
    assert_eq!(stdout, "0");
    let (_host_code, _host_out, host_err) = run_wasi_via_wasmtime(&bart.wasm_path, &[]);
    // Without host --env, host env is not leaked; program still runs under default 256 MiB.
    assert!(
        !host_err.contains("VEYXON_TENSOR_BUDGET_BYTES"),
        "unexpected budget env leak: {}",
        host_err
    );
    let (deny_code, _deny_out, deny_err) =
        run_wasi_via_wasmtime(&bart.wasm_path, &["--env", "VEYXON_TENSOR_BUDGET_BYTES=32"]);
    assert_ne!(deny_code, 0);
    assert!(
        deny_err.contains("R031"),
        "expected R031 for budget denial, stderr={}",
        deny_err
    );

    // Runtime error-code traps on WASI.
    let traps: &[(&str, &str, &str)] = &[
        (
            "r030",
            "use tensor\nvar a: Tensor<i32> = tensor.zeros([2])\nvar b: Tensor<i32> = tensor.ones([3])\nshow tensor.add(a, b)\n",
            "error[R030]",
        ),
        (
            "r031_rank",
            "use tensor\nvar a: Tensor<i32> = tensor.zeros([1,1,1,1,1,1,1,1,1])\nshow a\n",
            "error[R031]",
        ),
        (
            "r032_non_exact",
            "use tensor\nvar a: Tensor<f32> = tensor.full([2], 0.1)\nshow a\n",
            "error[R032]",
        ),
        (
            "r033_matmul",
            "use tensor\nvar a: Tensor<i32> = tensor.zeros([2, 3])\nvar b: Tensor<i32> = tensor.zeros([4, 2])\nshow tensor.matmul(a, b)\n",
            "error[R033]",
        ),
        (
            "r034_at",
            "use tensor\nvar a: Tensor<i32> = tensor.ones([2])\nshow tensor.at(a, [5])\n",
            "error[R034]",
        ),
        (
            "r005_overflow",
            "use tensor\nvar a: Tensor<i32> = tensor.full([2], 2147483647)\nvar b: Tensor<i32> = tensor.ones([2])\nshow tensor.add(a, b)\n",
            "error[R005]",
        ),
        (
            "r006_divzero",
            "use tensor\nvar a: Tensor<i32> = tensor.ones([2])\nvar b: Tensor<i32> = tensor.zeros([2])\nshow tensor.div(a, b)\n",
            "error[R006]",
        ),
    ];
    for (tag, tsrc, code_str) in traps {
        let tfile = format!("m811_wasi_tensor_trap_{}.ve", tag);
        let tp = parse(&tfile, tsrc).unwrap();
        let tir = compile_to_ir(&tfile, &tp).unwrap();
        let twasm = dir.join(format!("m811_tensor_trap_{}.wasm", tag));
        let mut topts = WasmBuildOptions::new(
            BuildProfile::Release,
            WasmTarget::Wasm32Wasip2,
            dir.join(".veyxon-build"),
            twasm,
        );
        topts.no_cache = true;
        topts.source_inputs = vec![(tfile.clone(), tsrc.to_string())];
        let tart = build_wasm(&tir, &topts).unwrap_or_else(|e| panic!("build {}: {:?}", tag, e));
        let (tcode, _tout, terr) = run_wasi_via_wasmtime(&tart.wasm_path, &[]);
        assert_ne!(tcode, 0, "expected trap for {}", tag);
        assert!(
            terr.contains(code_str),
            "expected {} in stderr for {}, got: {}",
            code_str,
            tag,
            terr
        );
    }

    let _ = release_wasm;
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wasm_v110_i64_f32_nested_lists_promotion_parity() {
    assert_three_way_wasm_parity(
        "v110",
        "v110.ve",
        r#"
function add(a, b) -> i32
    return a + b
end
show add(10, 20)
big: i64 = 5000000000
show big + 1
small: f32 = 0.1
show small
price: f64 = 9.5
show price * 2
grid = [[1, 2], [3, 4]]
show grid
show grid[1][0]
use list
var typed: List<List<i32>> = [[], [7]]
list.push(typed, [8, 9])
show typed
use map
var m: Map<i64, List<i32>> = map.new()
map.set(m, 5000000000, [1, 2])
map.set(m, 7, [3])
show map.get(m, 7)
show m
var total = 0
for i in 1..=10
    total = total + i
end
show total
show "big={big} small={small}"
"#,
    );
}
