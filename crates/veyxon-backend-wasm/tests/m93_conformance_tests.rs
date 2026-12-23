use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use veyxon_backend_llvm::{
    build_native, emit_llvm_ir, format_exe_filename, BuildOptions, BuildProfile, BuildTarget,
};
use veyxon_backend_wasm::toolchain::{find_optional_wasmtime, WasiToolchainPaths};
use veyxon_backend_wasm::validate::execute_wasm_via_node;
use veyxon_backend_wasm::{
    build_wasm, emit_wasm_llvm_ir, emit_wasm_llvm_ir_for_target, WasmBuildOptions, WasmTarget,
};
use veyxon_interp::{run_source, Interpreter};
use veyxon_ir::{compile_to_ir, IrProgram};
use veyxon_syntax::{parse, tokenize};
use veyxon_tensor::live_bytes;
use veyxon_vm::run_program_in_vm;

struct TempDirGuard {
    path: PathBuf,
}

impl Deref for TempDirGuard {
    type Target = PathBuf;

    fn deref(&self) -> &Self::Target {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn temp_dir(tag: &str) -> TempDirGuard {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "veyxon_m93_conformance_{}_{}_{}",
        tag,
        std::process::id(),
        nanos
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create conformance temp dir");
    TempDirGuard { path: dir }
}

static TENSOR_ACCOUNTING_LOCK: Mutex<()> = Mutex::new(());

fn lock_tensor_accounting() -> MutexGuard<'static, ()> {
    TENSOR_ACCOUNTING_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn output_lines(stdout: &str) -> Vec<String> {
    let normalized = stdout.replace("\r\n", "\n");
    if normalized.is_empty() {
        return Vec::new();
    }
    let body = normalized.strip_suffix('\n').unwrap_or(&normalized);
    body.split('\n').map(str::to_string).collect()
}

/// Conformance output policy:
/// - Lines starting with `F:` are numeric floating-point values and are compared with
///   tolerance 1e-12 scaled by max(1, |expected|).
/// - Every other line (integers, strings, bools, lists, maps, tensors, display text)
///   is compared exactly.
fn compare_outputs(expected: &[String], actual: &[String], backend: &str) {
    assert_eq!(
        expected.len(),
        actual.len(),
        "line count mismatch for {}:\nexpected={:?}\nactual={:?}",
        backend,
        expected,
        actual
    );
    for (idx, (exp, act)) in expected.iter().zip(actual.iter()).enumerate() {
        if let Some(exp_text) = exp.strip_prefix("F:") {
            let exp_num: f64 = exp_text
                .parse()
                .unwrap_or_else(|_| panic!("invalid float oracle line {}: {}", idx, exp));
            let act_num: f64 = act
                .strip_prefix("F:")
                .and_then(|s| s.parse().ok())
                .unwrap_or_else(|| {
                    panic!(
                        "{} line {} must be a parseable F: float, got {:?} (expected {:?})",
                        backend, idx, act, exp
                    )
                });
            let tolerance = 1e-12 * exp_num.abs().max(1.0);
            assert!(
                (exp_num - act_num).abs() <= tolerance,
                "float tolerance mismatch for {} line {}: expected {:?}, got {:?} (diff={}, tol={})",
                backend,
                idx,
                exp_num,
                act_num,
                (exp_num - act_num).abs(),
                tolerance
            );
        } else {
            assert_eq!(
                exp, act,
                "exact output mismatch for {} at line {}",
                backend, idx
            );
        }
    }
}

fn ir_for(label: &str, src: &str) -> IrProgram {
    let program = parse(label, src).unwrap_or_else(|e| panic!("parse {} failed: {:?}", label, e));
    compile_to_ir(label, &program)
        .unwrap_or_else(|e| panic!("IR validation/compile {} failed: {:?}", label, e))
}

/// Run a freshly built executable, retrying briefly on ETXTBSY
/// ("Text file busy"), mirroring the m74_tests helper from PR #25:
/// on Linux a just-written binary can still be open for writing in a
/// parallel test thread's forked child, making exec fail transiently.
/// Only ExecutableFileBusy is retried, bounded to ~5s.
fn run_exe(path: &Path) -> std::io::Result<std::process::Output> {
    for attempt in 0..50 {
        match Command::new(path).output() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 49 => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            other => return other,
        }
    }
    unreachable!()
}

fn run_native_release(
    tag: &str,
    label: &str,
    src: &str,
    ir: &IrProgram,
) -> (i32, Vec<String>, String) {
    let dir = temp_dir(&format!("native_{}", tag));
    let target = BuildTarget::host_default();
    let exe = dir.join(format_exe_filename("conformance", target));
    let mut opts = BuildOptions::new(
        BuildProfile::Release,
        target,
        dir.join(".veyxon-build"),
        exe.clone(),
    );
    opts.no_cache = true;
    opts.source_inputs = vec![(label.to_string(), src.to_string())];
    build_native(ir, &opts).unwrap_or_else(|e| {
        panic!(
            "native conformance build '{}' failed (LLVM toolchain prerequisites are required): {:?}",
            tag, e
        )
    });
    let out = run_exe(&exe)
        .unwrap_or_else(|e| panic!("failed to run native conformance binary {}: {}", tag, e));
    let code = out.status.code().unwrap_or(-1);
    let stdout = output_lines(&String::from_utf8_lossy(&out.stdout));
    let stderr = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
    (code, stdout, stderr)
}

fn run_web_release(
    tag: &str,
    label: &str,
    src: &str,
    ir: &IrProgram,
) -> (i32, Vec<String>, String) {
    let dir = temp_dir(&format!("web_{}", tag));
    let wasm = dir.join("conformance.wasm");
    let mut opts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Web,
        dir.join(".veyxon-build"),
        wasm,
    );
    opts.no_cache = true;
    opts.source_inputs = vec![(label.to_string(), src.to_string())];
    let artifacts = build_wasm(ir, &opts).unwrap_or_else(|e| {
        panic!(
            "browser WebAssembly conformance build '{}' failed (LLVM wasm tools are required): {:?}",
            tag, e
        )
    });
    let js_path = artifacts
        .js_path
        .as_ref()
        .expect("wasm32-web build should emit host JS");
    let exec = execute_wasm_via_node(js_path, &artifacts.wasm_path).unwrap_or_else(|e| {
        panic!(
            "Node.js is required to execute browser WebAssembly conformance test '{}': {}",
            tag, e
        )
    });
    let lines = output_lines(&exec.stdout);
    (exec.exit_code, lines, exec.stderr)
}

fn wasi_runtime_available() -> bool {
    WasiToolchainPaths::discover("wasi_conformance_check.vy").is_ok()
        && find_optional_wasmtime().is_some()
}

fn run_wasi_via_wasmtime(wasm_path: &PathBuf) -> (i32, Vec<String>, String) {
    let wasmtime =
        find_optional_wasmtime().expect("wasmtime required for WASI runtime conformance");
    let out = Command::new(&wasmtime)
        .arg("run")
        .arg(wasm_path)
        .output()
        .expect("run wasmtime conformance component");
    let code = out.status.code().unwrap_or(-1);
    let stdout = output_lines(&String::from_utf8_lossy(&out.stdout));
    let stderr = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
    (code, stdout, stderr)
}

fn emit_wasi_compile_only(label: &str, ir: &IrProgram) -> String {
    let module = emit_wasm_llvm_ir_for_target(
        ir,
        WasmTarget::Wasm32Wasip2,
        WasmTarget::Wasm32Wasip2.triple(),
    )
    .unwrap_or_else(|e| {
        panic!(
            "WASI compile-only IR emission failed for {}: {:?}",
            label, e
        )
    });
    assert!(
        module.llvm_ir.contains("target triple = \"wasm32-wasip2\""),
        "WASI compile-only IR missing wasm32-wasip2 target triple for {}",
        label
    );
    module.llvm_ir
}

fn run_wasi_release(
    tag: &str,
    label: &str,
    src: &str,
    ir: &IrProgram,
) -> (i32, Vec<String>, String) {
    let dir = temp_dir(&format!("wasi_{}", tag));
    let wasm = dir.join("conformance.wasm");
    let mut opts = WasmBuildOptions::new(
        BuildProfile::Release,
        WasmTarget::Wasm32Wasip2,
        dir.join(".veyxon-build"),
        wasm,
    );
    opts.no_cache = true;
    opts.source_inputs = vec![(label.to_string(), src.to_string())];
    let artifacts = build_wasm(ir, &opts)
        .unwrap_or_else(|e| panic!("WASI conformance build '{}' failed: {:?}", tag, e));
    run_wasi_via_wasmtime(&artifacts.wasm_path)
}

const CORE_PROGRAM: &str = r#"
use math
use string
use list
use map
use time

# 1. Primitive types and literals
a: i32 = 42
b: f64 = 2.5
flag: Bool = true
text: String = "veyxon"
show a
show b
show flag
show text
show "s:{a}:{flag}"

# 2. Integer arithmetic and comparisons (deterministic, boundary without trap)
show 7 + 5
show 7 - 12
show 6 * 7
show 20 / 3
show 20 % 3
show 0 - 5
show 2147483647
show 0 - 2147483647 - 1
show 3 < 4 and 4 <= 4 and 5 > 4 and 5 >= 5
show 1 == 1 and 1 != 2

# 3. Floating-point operations (F: lines use tolerance policy)
show 1.5 + 2.0
show 5.0 - 1.25
show 1.5 * 2.0
show 7.5 / 2.5
show 7.5 % 2.0
show 1.5 < 2.0
show "F:{math.sqrt(2.0)}"
show "F:{1.0 / 3.0}"
show "F:{math.pow(2.0, 0.5)}"
show math.abs(-3)
show math.min(3, 8)
show math.max(3.5, 8.5)

# 4. Strings and interpolation
show string.length("veyxon")
show string.upper("veyxon")
show string.lower("VEYXON")
show string.contains("veyxon", "ey")
show "abc" + "def"

# 5. Variables and mutability
var counter: i32 = 1
counter = counter + 4
show counter
var alias = counter
counter = 9
show "{counter}:{alias}"

# 6. Functions and returns
function add(x: i32, y: i32)
    return x + y
end
function fact(n: i32)
    if n <= 1
        return 1
    end
    return n * fact(n - 1)
end
show add(10, 20)
show fact(6)

# 7. Branches and loops
if counter > 5
    show "big"
else if counter == 5
    show "five"
else
    show "small"
end

var total = 0
for i in 0..4
    if i == 2
        continue
    end
    total = total + i
end
show total

var k = 0
while k < 3
    total = total + k
    k = k + 1
end
show total

repeat 2 times
    counter = counter + 1
end
show counter

for v in [10, 20, 30]
    total = total + v
end
show total

var brk = 0
for i in 1..=5
    if i == 4
        break
    end
    brk = brk + i
end
show brk

# 8. Lists and maps (including COW isolation)
var xs: List<i32> = [1, 2, 3]
list.push(xs, 4)
show xs
show list.length(xs)
show list.pop(xs)
show xs
show list.remove(xs, 0)
show xs
xs[0] = 9
show xs[0]
var ys = xs
list.push(ys, 5)
show xs
show ys

var m: Map<String, i32> = map.new()
map.set(m, "one", 1)
map.set(m, "two", 2)
show map.length(m)
show map.contains(m, "one")
show map.get(m, "two")
show map.keys(m)
show map.values(m)
show map.remove(m, "one")
show map.keys(m)
var m2 = m
map.set(m2, "three", 3)
show m
show m2

# 9. Standard library calls (deterministic core modules)
show math.sqrt(25.0)
show math.pow(2.0, 10.0)
show string.contains(text, "ey")
show time.now() > 1000000000.0
"#;

const TENSOR_PROGRAM: &str = r#"
use tensor

var a: Tensor<i32> = tensor.from_list([1, 2, 3, 4], [2, 2])
var b: Tensor<i32> = tensor.full([2, 2], 2)
var c: Tensor<i32> = tensor.add(a, b)
show c
var alias = c
var zero_t = tensor.sub(c, alias)
show zero_t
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
var d: Tensor<f64> = tensor.from_list([1.5, 2.5, 3.5, 4.5], [2, 2])
show tensor.to_f32(d)
show tensor.matmul(d, d)
var o: Tensor<i32> = tensor.ones([2, 2])
show o
var r: Tensor<i32> = tensor.reshape(c, [4])
show r
show "{r}"
"#;

const OVERFLOW_PROGRAM: &str = "var a = 2147483647\nshow a + 1\n";
const TENSOR_SHAPE_ERROR_PROGRAM: &str =
    "use tensor\nvar a: Tensor<i32> = tensor.zeros([2])\nvar b: Tensor<i32> = tensor.ones([3])\nshow tensor.add(a, b)\n";
const TENSOR_DTYPE_ERROR_PROGRAM: &str =
    "use tensor\nvar a: Tensor<f32> = tensor.full([2], 0.1)\nshow a\n";
const TENSOR_MATMUL_ERROR_PROGRAM: &str =
    "use tensor\nvar a: Tensor<i32> = tensor.zeros([2, 3])\nvar b: Tensor<i32> = tensor.zeros([4, 2])\nshow tensor.matmul(a, b)\n";
const CRYPTO_PROGRAM: &str =
    "use crypto\nshow crypto.sha256_hex(\"abc\")\nshow crypto.constant_time_eq(\"a\", \"a\")\n";

#[test]
fn conformance_core_interp_vm_native_web_and_wasi() {
    let label = "m93_core_conformance.vy";

    // Interpreter is the reference implementation for this identical source program.
    let interp = run_source(label, CORE_PROGRAM).expect("interpreter core conformance run");
    let expected: Vec<String> = [
        "42",
        "2.5",
        "true",
        "veyxon",
        "s:42:true",
        "12",
        "-5",
        "42",
        "6",
        "2",
        "-5",
        "2147483647",
        "-2147483648",
        "true",
        "true",
        "3.5",
        "3.75",
        "3.0",
        "3.0",
        "1.5",
        "true",
        "F:1.4142135623730951",
        "F:0.3333333333333333",
        "F:1.4142135623730951",
        "3",
        "3",
        "8.5",
        "6",
        "VEYXON",
        "veyxon",
        "true",
        "abcdef",
        "5",
        "9:5",
        "30",
        "720",
        "big",
        "4",
        "7",
        "11",
        "67",
        "6",
        "[1, 2, 3, 4]",
        "4",
        "4",
        "[1, 2, 3]",
        "1",
        "[2, 3]",
        "9",
        "[9, 3]",
        "[9, 3, 5]",
        "2",
        "true",
        "2",
        "[\"one\", \"two\"]",
        "[1, 2]",
        "true",
        "[\"two\"]",
        "{\"two\": 2}",
        "{\"three\": 3, \"two\": 2}",
        "5.0",
        "1024.0",
        "true",
        "true",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    assert_eq!(
        interp, expected,
        "interpreter reference output changed for core conformance program"
    );

    let program = parse(label, CORE_PROGRAM).expect("parse core conformance");
    let vm = run_program_in_vm(label, &program).expect("VM core conformance run");
    compare_outputs(&interp, &vm, "bytecode VM");

    let ir = ir_for(label, CORE_PROGRAM);

    let (native_code, native_out, native_err) =
        run_native_release("core", label, CORE_PROGRAM, &ir);
    assert_eq!(
        native_code, 0,
        "native core conformance failed: {}",
        native_err
    );
    compare_outputs(&interp, &native_out, "LLVM native");

    let (web_code, web_out, web_err) = run_web_release("core", label, CORE_PROGRAM, &ir);
    assert_eq!(
        web_code, 0,
        "browser wasm core conformance failed: {}",
        web_err
    );
    compare_outputs(&interp, &web_out, "browser WebAssembly");

    // WASI compile-only IR is always checked. Actual runtime execution is reported
    // separately and performed whenever wasm32-wasip2 and wasmtime are present.
    let _wasi_ir = emit_wasi_compile_only(label, &ir);
    if wasi_runtime_available() {
        let (wasi_code, wasi_out, wasi_err) = run_wasi_release("core", label, CORE_PROGRAM, &ir);
        assert_eq!(wasi_code, 0, "WASI core conformance failed: {}", wasi_err);
        compare_outputs(&interp, &wasi_out, "WASI 0.2 component");
        eprintln!("M9.3 conformance [core]: WASI mode = runtime execution (wasmtime)");
    } else {
        eprintln!(
            "M9.3 conformance [core]: WASI mode = compile-only IR checked; actual runtime execution was not run because wasm32-wasip2 or wasmtime is absent on this host"
        );
    }
}

#[test]
fn conformance_runtime_error_behavior_interp_vm_and_overflow_all_targets() {
    let cases = [
        ("overflow", "var a = 2147483647\nshow a + 1\n", "R005"),
        ("div_zero", "show 10 / 0\n", "R006"),
        ("list_index", "xs: List<i32> = [1]\nshow xs[5]\n", "R013"),
        (
            "map_missing",
            "use map\nvar m: Map<String, i32> = map.new()\nshow map.get(m, \"missing\")\n",
            "R016",
        ),
    ];
    for (tag, src, expected) in cases {
        let label = format!("m93_rt_error_{}.vy", tag);
        let interp = Interpreter::new(&label).execute(&parse(&label, src).unwrap());
        assert!(interp.is_err(), "interpreter should fail for {}", tag);
        assert_eq!(
            interp.unwrap_err().code,
            expected,
            "interpreter code for {}",
            tag
        );
        let program = parse(&label, src).unwrap();
        let vm_err =
            run_program_in_vm(&label, &program).expect_err(&format!("VM should fail for {}", tag));
        assert_eq!(vm_err[0].code, expected, "VM code for {}", tag);
    }

    // Representative runtime error across all executable targets.
    let label = "m93_overflow.vy";
    let program = parse(label, OVERFLOW_PROGRAM).expect("parse overflow conformance");
    let ierr = Interpreter::new(label)
        .execute(&program)
        .expect_err("interp overflow");
    assert_eq!(ierr.code, "R005");
    let verr = run_program_in_vm(label, &program).expect_err("VM overflow");
    assert_eq!(verr[0].code, "R005");
    let ir = ir_for(label, OVERFLOW_PROGRAM);

    let (native_code, _native_out, native_err) =
        run_native_release("overflow", label, OVERFLOW_PROGRAM, &ir);
    assert_ne!(native_code, 0, "native overflow must trap");
    assert!(
        native_err.contains("error[R005]"),
        "native overflow stderr missing R005: {}",
        native_err
    );

    let (web_code, _web_out, web_err) = run_web_release("overflow", label, OVERFLOW_PROGRAM, &ir);
    assert_ne!(web_code, 0, "browser wasm overflow must trap");
    assert!(
        web_err.contains("error[R005]"),
        "browser wasm overflow stderr missing R005: {}",
        web_err
    );

    let _wasi_ir = emit_wasi_compile_only(label, &ir);
    if wasi_runtime_available() {
        let (wasi_code, _wasi_out, wasi_err) =
            run_wasi_release("overflow", label, OVERFLOW_PROGRAM, &ir);
        assert_ne!(wasi_code, 0, "WASI overflow must trap");
        assert!(
            wasi_err.contains("error[R005]"),
            "WASI overflow stderr missing R005: {}",
            wasi_err
        );
        eprintln!("M9.3 conformance [runtime-error]: WASI mode = runtime execution (wasmtime)");
    } else {
        eprintln!(
            "M9.3 conformance [runtime-error]: WASI mode = compile-only IR checked; actual runtime execution was not run because wasm32-wasip2 or wasmtime is absent on this host"
        );
    }
}

#[test]
fn conformance_tensor_runtime_interp_vm_native_wasi_and_memory_accounting() {
    let _accounting_guard = lock_tensor_accounting();
    let label = "m93_tensor_conformance.vy";
    assert_eq!(live_bytes(), 0, "tensor live bytes must start at zero");

    // Interpreter execution + memory accounting (all tensor buffers freed on drop).
    let interp_out = run_source(label, TENSOR_PROGRAM).expect("interpreter tensor conformance");
    assert_eq!(
        live_bytes(),
        0,
        "interpreter leaked tensor buffers after success"
    );

    let program = parse(label, TENSOR_PROGRAM).expect("parse tensor conformance");
    let vm_out = run_program_in_vm(label, &program).expect("VM tensor conformance");
    compare_outputs(&interp_out, &vm_out, "bytecode VM tensor");
    drop(program);
    assert_eq!(
        live_bytes(),
        0,
        "bytecode VM leaked tensor buffers after success"
    );

    let ir = ir_for(label, TENSOR_PROGRAM);

    let (native_code, native_out, native_err) =
        run_native_release("tensor", label, TENSOR_PROGRAM, &ir);
    assert_eq!(
        native_code, 0,
        "native tensor conformance failed: {}",
        native_err
    );
    compare_outputs(&interp_out, &native_out, "LLVM native tensor");

    // Browser wasm must reject tensor compilation explicitly with WASM001.
    let web_err = emit_wasm_llvm_ir(&ir, WasmTarget::Wasm32Web.triple())
        .expect_err("browser wasm must reject tensor programs");
    assert!(
        web_err.iter().any(|d| d.code == "WASM001"),
        "expected WASM001 for browser tensor rejection, got {:?}",
        web_err.iter().map(|d| d.code).collect::<Vec<_>>()
    );

    let _wasi_ir = emit_wasi_compile_only(label, &ir);
    if wasi_runtime_available() {
        let (wasi_code, wasi_out, wasi_err) =
            run_wasi_release("tensor", label, TENSOR_PROGRAM, &ir);
        assert_eq!(wasi_code, 0, "WASI tensor conformance failed: {}", wasi_err);
        compare_outputs(&interp_out, &wasi_out, "WASI 0.2 tensor");
        eprintln!("M9.3 conformance [tensor]: WASI mode = runtime execution (wasmtime)");
    } else {
        eprintln!(
            "M9.3 conformance [tensor]: WASI mode = compile-only IR checked; actual runtime execution was not run because wasm32-wasip2 or wasmtime is absent on this host"
        );
    }

    // Category 12/13: tensor dtype/shape/ownership errors leak no buffers in interp/VM.
    let tensor_errors = [
        (
            "r030_shape",
            "use tensor\nvar a: Tensor<i32> = tensor.zeros([2])\nvar b: Tensor<i32> = tensor.ones([3])\nshow tensor.add(a, b)\n",
            "R030",
        ),
        (
            "r031_rank",
            "use tensor\nvar a: Tensor<i32> = tensor.zeros([1,1,1,1,1,1,1,1,1])\nshow a\n",
            "R031",
        ),
        (
            "r032_dtype",
            "use tensor\nvar a: Tensor<f32> = tensor.full([2], 0.1)\nshow a\n",
            "R032",
        ),
        (
            "r033_matmul",
            "use tensor\nvar a: Tensor<i32> = tensor.zeros([2, 3])\nvar b: Tensor<i32> = tensor.zeros([4, 2])\nshow tensor.matmul(a, b)\n",
            "R033",
        ),
        (
            "r034_at",
            "use tensor\nvar a: Tensor<i32> = tensor.ones([2])\nshow tensor.at(a, [5])\n",
            "R034",
        ),
        (
            "r005_tensor_overflow",
            "use tensor\nvar a: Tensor<i32> = tensor.full([2], 2147483647)\nvar b: Tensor<i32> = tensor.ones([2])\nshow tensor.add(a, b)\n",
            "R005",
        ),
        (
            "r006_tensor_divzero",
            "use tensor\nvar a: Tensor<i32> = tensor.ones([2])\nvar b: Tensor<i32> = tensor.zeros([2])\nshow tensor.div(a, b)\n",
            "R006",
        ),
    ];
    for (tag, src, expected) in tensor_errors {
        let case_label = format!("m93_tensor_error_{}.vy", tag);
        let ierr = run_source(&case_label, src)
            .expect_err(&format!("interpreter must fail tensor case {}", tag));
        assert_eq!(ierr[0].code, expected, "interpreter code for {}", tag);
        assert_eq!(live_bytes(), 0, "interpreter leaked buffers after {}", tag);
        let p = parse(&case_label, src).unwrap();
        let verr = run_program_in_vm(&case_label, &p)
            .expect_err(&format!("VM must fail tensor case {}", tag));
        assert_eq!(verr[0].code, expected, "VM code for {}", tag);
        drop(p);
        assert_eq!(live_bytes(), 0, "VM leaked buffers after {}", tag);
    }
}

#[test]
fn conformance_tensor_dtype_and_shape_errors_native_and_wasi() {
    let _accounting_guard = lock_tensor_accounting();
    let cases = [
        (
            "r030_shape",
            "m93_tensor_shape_error.vy",
            TENSOR_SHAPE_ERROR_PROGRAM,
            "R030",
        ),
        (
            "r032_dtype",
            "m93_tensor_dtype_error.vy",
            TENSOR_DTYPE_ERROR_PROGRAM,
            "R032",
        ),
        (
            "r033_matmul",
            "m93_tensor_matmul_error.vy",
            TENSOR_MATMUL_ERROR_PROGRAM,
            "R033",
        ),
    ];
    for (tag, label, src, expected) in cases {
        let program = parse(label, src).expect("parse tensor error");
        let ierr = Interpreter::new(label)
            .execute(&program)
            .expect_err(&format!("interpreter tensor error {}", tag));
        assert_eq!(ierr.code, expected, "interpreter code for {}", tag);
        let verr =
            run_program_in_vm(label, &program).expect_err(&format!("VM tensor error {}", tag));
        assert_eq!(verr[0].code, expected, "VM code for {}", tag);

        let ir = ir_for(label, src);
        let (native_code, _native_out, native_err) = run_native_release(tag, label, src, &ir);
        assert_ne!(native_code, 0, "native tensor error {} must trap", tag);
        assert!(
            native_err.contains(&format!("error[{}]", expected)),
            "native tensor error {} stderr missing {}: {}",
            tag,
            expected,
            native_err
        );

        let _wasi_ir = emit_wasi_compile_only(label, &ir);
        if wasi_runtime_available() {
            let (wasi_code, _wasi_out, wasi_err) = run_wasi_release(tag, label, src, &ir);
            assert_ne!(wasi_code, 0, "WASI tensor error {} must trap", tag);
            assert!(
                wasi_err.contains(&format!("error[{}]", expected)),
                "WASI tensor error {} stderr missing {}: {}",
                tag,
                expected,
                wasi_err
            );
            eprintln!(
                "M9.3 conformance [tensor-error:{}]: WASI mode = runtime execution (wasmtime)",
                tag
            );
        } else {
            eprintln!(
                "M9.3 conformance [tensor-error:{}]: WASI mode = compile-only IR checked; actual runtime execution was not run because wasm32-wasip2 or wasmtime is absent on this host",
                tag
            );
        }
    }
}

#[test]
fn conformance_native_crypto_capability_and_unsupported_wasm_diagnostics() {
    let label = "m93_crypto.vy";
    let expected = [
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        "true",
    ];
    let interp = run_source(label, CRYPTO_PROGRAM).expect("interpreter crypto conformance");
    assert_eq!(interp, expected);
    let program = parse(label, CRYPTO_PROGRAM).expect("parse crypto program");
    let vm = run_program_in_vm(label, &program).expect("VM crypto conformance");
    compare_outputs(&interp, &vm, "bytecode VM crypto");

    let ir = ir_for(label, CRYPTO_PROGRAM);
    let (native_code, native_out, native_err) =
        run_native_release("crypto", label, CRYPTO_PROGRAM, &ir);
    assert_eq!(
        native_code, 0,
        "native crypto conformance failed: {}",
        native_err
    );
    compare_outputs(&interp, &native_out, "LLVM native crypto");

    // Browser and WASI WebAssembly builds explicitly reject crypto with WASM001.
    let web_err = emit_wasm_llvm_ir(&ir, WasmTarget::Wasm32Web.triple())
        .expect_err("browser wasm must reject crypto");
    assert_eq!(web_err[0].code, "WASM001");
    let wasi_err = emit_wasm_llvm_ir_for_target(
        &ir,
        WasmTarget::Wasm32Wasip2,
        WasmTarget::Wasm32Wasip2.triple(),
    )
    .expect_err("WASI build must reject crypto");
    assert_eq!(wasi_err[0].code, "WASM001");
}

#[test]
fn conformance_unsupported_syntax_and_backend_diagnostics_compile_only() {
    // Front-end lexer/parser diagnostics preserve source locations.
    let lex_err = tokenize("bad.vy", "x = !1").expect_err("lex error");
    assert_eq!(lex_err[0].code, "L001");
    assert_eq!(lex_err[0].span.line, 1);
    assert_eq!(lex_err[0].span.column, 5);
    let parse_err = parse("missing_end.vy", "if true\nshow 1\n").expect_err("parse error");
    assert_eq!(parse_err[0].code, "P009");
    let stray_err = parse("stray.vy", "end").expect_err("stray end");
    assert_eq!(stray_err[0].code, "P003");

    let sema_cases = [
        ("nested_map_list", "xs: List<Map<String, i32>> = []", "S015"),
        (
            "show_unit",
            "use list\nvar xs: List<i32> = [1]\nshow list.push(xs, 2)",
            "S011",
        ),
        ("unknown_type", "x: NoSuchType = 1", "S005"),
        (
            "wrong_arity",
            "function f(a: i32)\nreturn a\nend\nshow f()",
            "S008",
        ),
        ("immutable", "x = 1\nx = 2", "S003"),
        ("mixed_arith_bool", "x = 1 + true", "S004"),
        ("non_bool_if", "if 123\nshow 1\nend", "S004"),
        (
            "tensor_eq",
            "use tensor\nvar a: Tensor<i32> = tensor.ones([1])\nshow a == a",
            "S004",
        ),
        ("missing_use", "var m: Map<String, i32> = map.new()", "S013"),
    ];
    for (tag, src, expected_code) in sema_cases {
        let label = format!("m93_sema_{}.vy", tag);
        let program = parse(&label, src).unwrap_or_else(|e| panic!("parse {}: {:?}", tag, e));
        let errs = compile_to_ir(&label, &program)
            .expect_err(&format!("source program {} must be rejected", tag));
        assert!(
            errs.iter().any(|d| d.code == expected_code),
            "expected {} for {}, got {:?}",
            expected_code,
            tag,
            errs
        );
        assert!(
            errs.iter().all(|d| d.span.line >= 1 && d.span.column >= 1),
            "diagnostic for {} lacks source location: {:?}",
            tag,
            errs
        );
    }
    let huge_float = format!("x = {}.0", "9".repeat(400));
    let program = parse("huge_float.vy", &huge_float).expect("parse huge float");
    let errs = compile_to_ir("huge_float.vy", &program).expect_err("non-finite float rejected");
    assert!(errs.iter().any(|d| d.code == "S006"));

    // Explicit backend capability diagnostics (compile-only; no runtime claimed).
    let tensor_program = parse(
        "web_tensor_reject.vy",
        "use tensor\nvar a: Tensor<i32> = tensor.ones([2])\nshow a\n",
    )
    .unwrap();
    let tensor_ir = compile_to_ir("web_tensor_reject.vy", &tensor_program).unwrap();
    let web_err = emit_wasm_llvm_ir(&tensor_ir, WasmTarget::Wasm32Web.triple())
        .expect_err("wasm32-web tensor rejection");
    assert_eq!(web_err[0].code, "WASM001");
    let wasi_tensor_ir = emit_wasm_llvm_ir_for_target(
        &tensor_ir,
        WasmTarget::Wasm32Wasip2,
        WasmTarget::Wasm32Wasip2.triple(),
    )
    .expect("WASI tensor compile-only IR");
    assert!(wasi_tensor_ir
        .llvm_ir
        .contains("target triple = \"wasm32-wasip2\""));

    let fs_program = parse("fs_unavail.vy", "use fs\nshow fs.read_text(\"a.txt\")").unwrap();
    let fs_ir = compile_to_ir("fs_unavail.vy", &fs_program).unwrap();
    let web_fs_err = emit_wasm_llvm_ir(&fs_ir, WasmTarget::Wasm32Web.triple())
        .expect_err("wasm32-web fs rejection");
    assert_eq!(web_fs_err[0].code, "WASM001");
    // Native fs is supported (sandboxed at runtime to the program folder).
    let native_fs_ir =
        emit_llvm_ir(&fs_ir, BuildTarget::host_default().triple()).expect("native fs IR");
    assert!(native_fs_ir
        .llvm_ir
        .contains("call ptr @veyxon_rt_fs_read_text"));
    let wasi_alias_err = WasmTarget::Wasm32Wasi
        .ensure_supported("wasi_alias.vy", veyxon_diag::Span::new(1, 1, 1))
        .expect_err("generic wasm32-wasi must be rejected");
    assert_eq!(wasi_alias_err[0].code, "WASM005");

    // Backends validate IR before code generation and do not emit code for malformed IR.
    let mut bad_ir = ir_for("bad_stdcall_ir.vy", "use math\nshow math.sqrt(25.0)\n");
    let mut mutated = false;
    for f in &mut bad_ir.functions {
        for bb in &mut f.blocks {
            for inst in &mut bb.insts {
                if let veyxon_ir::IrInstKind::StdCall { ty, .. } = &mut inst.kind {
                    *ty = veyxon_ir::IrType::I32;
                    mutated = true;
                }
            }
        }
    }
    assert!(mutated, "expected StdCall in test IR");
    let llvm_ir_err = emit_llvm_ir(&bad_ir, BuildTarget::host_default().triple())
        .expect_err("LLVM rejects bad IR");
    assert_eq!(llvm_ir_err[0].code, "IR105");
    let wasm_ir_err = emit_wasm_llvm_ir(&bad_ir, WasmTarget::Wasm32Web.triple())
        .expect_err("WASM rejects bad IR");
    assert_eq!(wasm_ir_err[0].code, "IR105");
}
