use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use veyxon_backend_llvm::{
    android_ndk_host_tag, build_native, find_android_ndk_root, BuildOptions, BuildProfile,
    BuildTarget, TargetCheckStatus,
};
use veyxon_ir::compile_to_ir_with_files;
use veyxon_syntax::load_project;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "veyxon_android_test_{}_{}_{}",
            prefix,
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn compile_vy_to_ir(source_path: &Path) -> (veyxon_ir::IrProgram, Vec<(String, String)>) {
    let loaded = load_project(source_path).unwrap();
    let ir =
        compile_to_ir_with_files(&loaded.entry_file, &loaded.program, &loaded.func_files).unwrap();
    let mut inputs: Vec<(String, String)> = loaded
        .sources
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    inputs.sort_by(|a, b| a.0.cmp(&b.0));
    (ir, inputs)
}

fn find_llvm_readobj() -> Option<PathBuf> {
    let ndk = find_android_ndk_root()?;
    let bin = ndk
        .join("toolchains")
        .join("llvm")
        .join("prebuilt")
        .join(android_ndk_host_tag())
        .join("bin");
    let exe = if cfg!(target_os = "windows") {
        bin.join("llvm-readobj.exe")
    } else {
        bin.join("llvm-readobj")
    };
    if exe.is_file() {
        Some(exe)
    } else {
        None
    }
}

#[test]
fn android_arm64_hello_elf_headers_bionic_libs_and_cache() {
    if BuildTarget::AndroidArm64.check_host_support() != TargetCheckStatus::Verified {
        return;
    }

    let tmp = TempDir::new("hello_elf");
    let build_root = tmp.path.join(".veyxon-build");
    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let hello_vy = workspace_root.join("examples/android/hello_android.vy");
    let (ir, inputs) = compile_vy_to_ir(&hello_vy);

    let out_elf = tmp.path.join("hello_android");
    let mut opts = BuildOptions::new(
        BuildProfile::Release,
        BuildTarget::AndroidArm64,
        build_root.clone(),
        out_elf.clone(),
    );
    opts.source_inputs = inputs.clone();
    opts.android_api = Some(21);

    let art1 = build_native(&ir, &opts).expect("android-arm64 release build should succeed");
    assert!(!art1.cache_hit);
    assert_eq!(art1.target_triple, "aarch64-linux-android21");
    assert!(out_elf.is_file());

    // Repeat build with same API -> cache hit
    let art2 = build_native(&ir, &opts).expect("android-arm64 cached build should succeed");
    assert!(art2.cache_hit);
    assert_eq!(art1.cache_key, art2.cache_key);

    // Different API level -> must produce distinct cache key and miss
    let mut opts_api24 = opts.clone();
    opts_api24.android_api = Some(24);
    let art3 = build_native(&ir, &opts_api24).expect("android-arm64 API 24 build should succeed");
    assert!(!art3.cache_hit);
    assert_ne!(art1.cache_key, art3.cache_key);
    assert_eq!(art3.target_triple, "aarch64-linux-android24");

    // Validate ELF headers, /system/bin/linker64, and Bionic-only dependencies
    let readobj = find_llvm_readobj().expect("NDK llvm-readobj must exist");
    let out = Command::new(&readobj)
        .args([
            "--file-headers",
            "--program-headers",
            "--needed-libs",
            "--string-dump=.interp",
        ])
        .arg(&out_elf)
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Format: elf64-littleaarch64"), "{}", text);
    assert!(text.contains("Machine: EM_AARCH64"), "{}", text);
    assert!(text.contains("PT_INTERP"), "{}", text);
    assert!(text.contains("/system/bin/linker64"), "{}", text);
    assert!(text.contains("libc.so"), "{}", text);
    assert!(text.contains("libdl.so"), "{}", text);
    assert!(text.contains("libm.so"), "{}", text);
    assert!(!text.contains("libc.so.6"), "must not link glibc: {}", text);
    assert!(
        !text.contains("KERNEL32.dll"),
        "must not link Windows DLL: {}",
        text
    );
}

#[test]
fn android_arm64_collections_functions_loops_and_debug_elf() {
    if BuildTarget::AndroidArm64.check_host_support() != TargetCheckStatus::Verified {
        return;
    }

    let tmp = TempDir::new("parity_features");
    let src_path = tmp.path.join("features.vy");
    fs::write(
        &src_path,
        r#"use math
use string
use list
use map

function fib(n: i32)
    if n <= 1
        return n
    end
    return fib(n - 1) + fib(n - 2)
end

var nums: List<i32> = [10, 20, 30]
list.push(nums, 40)
var scores: Map<String, i32> = map.new()
map.set(scores, "fib7", fib(7))
show string.upper("android")
show math.sqrt(25.0)
show list.length(nums)
show map.get(scores, "fib7")
"#,
    )
    .unwrap();

    let (ir, inputs) = compile_vy_to_ir(&src_path);
    let out_elf = tmp.path.join("features_android");
    let mut opts = BuildOptions::new(
        BuildProfile::Debug,
        BuildTarget::AndroidArm64,
        tmp.path.join(".veyxon-build"),
        out_elf.clone(),
    );
    opts.source_inputs = inputs;

    let art = build_native(&ir, &opts).expect("android-arm64 debug build should succeed");
    assert!(art.debug_info);
    assert!(out_elf.is_file());
    assert!(art
        .llvm_ir
        .contains("target triple = \"aarch64-linux-android\""));
}

#[test]
fn android_arm64_tensor_m811_elf_and_runtime_symbols() {
    if BuildTarget::AndroidArm64.check_host_support() != TargetCheckStatus::Verified {
        return;
    }

    let tmp = TempDir::new("tensor_m811");
    let src_path = tmp.path.join("tensor_m811.vy");
    fs::write(
        &src_path,
        r#"use tensor

a: Tensor<i32> = tensor.from_list([1, 2, 3, 4], [2, 2])
b: Tensor<i32> = tensor.full([2, 2], 2)
c = tensor.add(a, b)
show c
show tensor.sum(c)
show tensor.shape(c)
show tensor.rank(c)
show tensor.numel(c)
show tensor.dtype(c)
show tensor.at(c, [1, 1])

z: Tensor<f32> = tensor.zeros([2, 2])
show z
f: Tensor<f64> = tensor.from_list([1.5, 2.5, 3.5, 4.5], [2, 2])
g: Tensor<f32> = tensor.to_f32(f)
show tensor.to_f64(g)
show tensor.matmul(f, f)
show tensor.div(f, f)
h: Tensor<i32> = tensor.reshape(c, [4])
show h
show "{h}"
"#,
    )
    .unwrap();

    let (ir, inputs) = compile_vy_to_ir(&src_path);
    let out_elf = tmp.path.join("tensor_m811_android");
    let mut opts = BuildOptions::new(
        BuildProfile::Release,
        BuildTarget::AndroidArm64,
        tmp.path.join(".veyxon-build"),
        out_elf.clone(),
    );
    opts.source_inputs = inputs;
    opts.android_api = Some(21);

    let art = build_native(&ir, &opts).expect("android-arm64 tensor build should succeed");
    assert_eq!(art.target_triple, "aarch64-linux-android21");
    assert!(out_elf.is_file());
    assert!(art
        .llvm_ir
        .contains("target triple = \"aarch64-linux-android\""));
    for sym in [
        "@veyxon_rt_tensor_zeros_list",
        "@veyxon_rt_tensor_from_list",
        "@veyxon_rt_tensor_add",
        "@veyxon_rt_tensor_matmul",
        "@veyxon_rt_tensor_release",
        "@veyxon_rt_show_tensor",
    ] {
        assert!(
            art.llvm_ir.contains(sym),
            "missing expected tensor symbol {} in Android LLVM IR",
            sym
        );
    }

    let readobj = find_llvm_readobj().expect("NDK llvm-readobj must exist");
    let out = Command::new(&readobj)
        .args(["--file-headers", "--needed-libs"])
        .arg(&out_elf)
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Format: elf64-littleaarch64"), "{}", text);
    assert!(text.contains("Machine: EM_AARCH64"), "{}", text);
    assert!(text.contains("libc.so"), "{}", text);
    assert!(text.contains("libm.so"), "{}", text);
    assert!(!text.contains("libc.so.6"), "must not link glibc: {}", text);
}
