use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use veyxon_backend_llvm::{
    build_native, emit_llvm_ir, format_exe_filename, BuildOptions, BuildProfile, BuildTarget,
    TargetCheckStatus, ToolchainPaths,
};
use veyxon_interp::Interpreter;
use veyxon_ir::compile_to_ir;
use veyxon_syntax::parse;
use veyxon_vm::run_program_in_vm;

fn work_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "veyxon_m811_{}_{}_{}",
        tag,
        std::process::id(),
        nanos
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create work dir");
    dir
}

fn run_interp(label: &str, src: &str) -> Result<Vec<String>, String> {
    let prog = parse(label, src).expect("parse");
    let mut interp = Interpreter::new(label).with_max_steps(5_000_000);
    match interp.execute(&prog) {
        Ok(()) => Ok(interp.take_output()),
        Err(e) => Err(e.code.to_string()),
    }
}

fn run_vm(label: &str, src: &str) -> Result<Vec<String>, String> {
    let prog = parse(label, src).expect("parse");
    match run_program_in_vm(label, &prog) {
        Ok(out) => Ok(out),
        Err(errs) => Err(errs[0].code.to_string()),
    }
}

fn four_way_parity(tag: &str, src: &str, profiles: &[BuildProfile]) {
    let label = format!("{}.ve", tag);
    let interp = run_interp(&label, src);
    let vm = run_vm(&label, src);
    assert_eq!(interp, vm, "Interpreter/VM parity mismatch for {}", tag);

    let prog = parse(&label, src).expect("parse");
    let ir = compile_to_ir(&label, &prog).expect("ir");
    for &profile in profiles {
        let dir = work_dir(tag);
        let target = BuildTarget::host_default();
        let exe = dir.join(format_exe_filename("prog", target));
        let mut opts = BuildOptions::new(profile, target, dir.join(".veyxon-build"), exe.clone());
        opts.source_inputs = vec![(label.clone(), src.to_string())];
        build_native(&ir, &opts).expect("native build");
        let out = Command::new(&exe).output().expect("run native");
        match &interp {
            Ok(expected) => {
                assert!(
                    out.status.success(),
                    "native {:?} failed for {}: {}",
                    profile,
                    tag,
                    String::from_utf8_lossy(&out.stderr)
                );
                let lines: Vec<String> = String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(|l| l.trim_end_matches('\r').to_string())
                    .collect();
                assert_eq!(
                    expected, &lines,
                    "native {:?} output mismatch for {}",
                    profile, tag
                );
            }
            Err(code) => {
                assert!(
                    !out.status.success(),
                    "native {:?} should fail for {}",
                    profile,
                    tag
                );
                let stderr = String::from_utf8_lossy(&out.stderr);
                let needle = format!("error[{}]", code);
                assert!(
                    stderr.contains(&needle),
                    "native {:?} expected {} for {}, got: {}",
                    profile,
                    needle,
                    tag,
                    stderr
                );
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }
}

const TENSOR_FULL_PROGRAM: &str = r#"use tensor

a: Tensor<f32> = tensor.zeros([2, 3])
b: Tensor<f32> = tensor.ones([2, 3])
c = tensor.add(a, b)
show c
show "sum={tensor.sum(c)}"
show tensor.shape(c)
show tensor.rank(c)
show tensor.numel(c)
show tensor.dtype(c)
show tensor.at(c, [1, 2])

m: Tensor<f64> = tensor.full([2, 2], 1.5)
r = tensor.matmul(m, m)
show r
show tensor.sum(r)
show tensor.at(r, [0, 0])

f: Tensor<f64> = tensor.from_list([0.1, 0.2, 0.30000000000000004], [3])
show f
g: Tensor<f32> = tensor.to_f32(f)
show g
h: Tensor<f64> = tensor.to_f64(g)
show h

i: Tensor<i32> = tensor.from_list([-7, 2, 9, -4], [2, 2])
show tensor.add(i, i)
show tensor.sub(i, i)
show tensor.mul(i, i)
show tensor.div(i, i)
show tensor.reshape(i, [4])
show tensor.at(i, [1, 1])
l: Tensor<i32> = tensor.full([2, 2], 5)
show tensor.mul(l, i)

var alias = c
d = tensor.sub(c, alias)
show d
e: Tensor<f32> = tensor.ones([1])
show e
"#;

#[test]
fn m811_tensor_interp_vm_native_four_way_parity() {
    four_way_parity(
        "tensor_full",
        TENSOR_FULL_PROGRAM,
        &[BuildProfile::Debug, BuildProfile::Release],
    );
}

#[test]
fn m811_tensor_runtime_error_diagnostics_native() {
    let cases = [
        (
            "overflow",
            "use tensor\na: Tensor<i32> = tensor.full([1], 2147483647)\nb: Tensor<i32> = tensor.ones([1])\nshow tensor.add(a, b)\n",
        ),
        (
            "div_zero",
            "use tensor\na: Tensor<i32> = tensor.from_list([1], [1])\nz: Tensor<i32> = tensor.zeros([1])\nshow tensor.div(a, z)\n",
        ),
        (
            "matmul_shape",
            "use tensor\na: Tensor<f64> = tensor.ones([2, 3])\nb: Tensor<f64> = tensor.ones([2, 2])\nshow tensor.matmul(a, b)\n",
        ),
        (
            "reshape_count",
            "use tensor\na: Tensor<f64> = tensor.ones([2, 3])\nshow tensor.reshape(a, [4])\n",
        ),
        (
            "at_bounds",
            "use tensor\na: Tensor<i32> = tensor.ones([2])\nshow tensor.at(a, [2])\n",
        ),
        (
            "full_non_exact",
            "use tensor\na: Tensor<f32> = tensor.full([1], 0.1)\nshow a\n",
        ),
        (
            "from_list_non_exact",
            "use tensor\na: Tensor<f32> = tensor.from_list([1, 2], [2])\nshow a\n",
        ),
        (
            "shape_mismatch",
            "use tensor\na: Tensor<f64> = tensor.ones([2, 3])\nb: Tensor<f64> = tensor.ones([3, 2])\nshow tensor.add(a, b)\n",
        ),
    ];
    for (tag, src) in cases {
        four_way_parity(tag, src, &[BuildProfile::Debug]);
    }
}

#[test]
fn m811_native_tensor_releases_all_handles_and_buffer_bytes() {
    let src = r#"use tensor
a: Tensor<f32> = tensor.zeros([2, 3])
b: Tensor<f32> = tensor.ones([2, 3])
c = tensor.add(a, b)
show tensor.sum(c)
m: Tensor<f64> = tensor.full([2, 2], 1.5)
r = tensor.matmul(m, m)
show tensor.at(r, [1, 1])
i: Tensor<i32> = tensor.from_list([1, 2, 3, 4], [2, 2])
show tensor.reshape(i, [4])
"#;
    let target = BuildTarget::host_default();
    let prog = parse("tensor_leak_probe.ve", src).unwrap();
    let ir = compile_to_ir("tensor_leak_probe.ve", &prog).unwrap();
    let base_ll = emit_llvm_ir(&ir, target.triple()).unwrap().llvm_ir;
    let patched_ll = base_ll
        .replace(
            "declare void @veyxon_rt_shutdown()",
            "declare void @veyxon_rt_shutdown()\ndeclare i64 @veyxon_rt_live_allocs()\ndeclare i64 @veyxon_rt_tensor_live_bytes()",
        )
        .replace(
            "  call void @veyxon_rt_shutdown()\n  ret i32 0",
            "  call void @veyxon_rt_shutdown()\n  %leaks = call i64 @veyxon_rt_live_allocs()\n  %tbytes = call i64 @veyxon_rt_tensor_live_bytes()\n  %allocs_ok = icmp eq i64 %leaks, 0\n  %bytes_ok = icmp eq i64 %tbytes, 0\n  %ok = and i1 %allocs_ok, %bytes_ok\n  br i1 %ok, label %clean, label %leaked\nclean:\n  ret i32 0\nleaked:\n  ret i32 77",
        );
    assert!(patched_ll.contains("%tbytes = call i64 @veyxon_rt_tensor_live_bytes()"));

    let dir = work_dir("tensor_leak");
    let ll_path = dir.join("tensor_leak.ll");
    let obj_path = dir.join(format!("tensor_leak.{}", target.object_extension()));
    let exe_path = dir.join(format_exe_filename("tensor_leak", target));
    fs::write(&ll_path, &patched_ll).unwrap();
    let tools =
        ToolchainPaths::discover_for_target("tensor_leak_probe.ve", BuildProfile::Release, target)
            .unwrap();
    let bc_path = dir.join("tensor_leak.bc");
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
    let out = Command::new(&exe_path).output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "native tensor program leaked handles or tensor bytes: code={:?}, stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn m811_android_tensor_cross_compile() {
    if BuildTarget::AndroidArm64.check_host_support() != TargetCheckStatus::Verified {
        return;
    }
    let src = r#"use tensor
a: Tensor<f32> = tensor.zeros([2, 3])
b: Tensor<f32> = tensor.ones([2, 3])
c = tensor.add(a, b)
show tensor.sum(c)
m: Tensor<f64> = tensor.full([2, 2], 1.5)
show tensor.at(tensor.matmul(m, m), [0, 0])
"#;
    let prog = parse("m811_android.ve", src).unwrap();
    let ir = compile_to_ir("m811_android.ve", &prog).unwrap();
    let dir = work_dir("android");
    let out_elf = dir.join("m811_android");
    let mut opts = BuildOptions::new(
        BuildProfile::Release,
        BuildTarget::AndroidArm64,
        dir.join(".veyxon-build"),
        out_elf.clone(),
    );
    opts.source_inputs = vec![("m811_android.ve".to_string(), src.to_string())];
    let art = build_native(&ir, &opts).expect("android tensor build");
    assert_eq!(art.target_triple, "aarch64-linux-android21");
    assert!(out_elf.is_file());
    let _ = fs::remove_dir_all(&dir);
}
