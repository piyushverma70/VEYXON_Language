use std::sync::Mutex;

use veyxon_rt_native::tensors::{
    veyxon_rt_tensor_add, veyxon_rt_tensor_at, veyxon_rt_tensor_div, veyxon_rt_tensor_dtype,
    veyxon_rt_tensor_dtype_name, veyxon_rt_tensor_from_f64, veyxon_rt_tensor_from_i32,
    veyxon_rt_tensor_full, veyxon_rt_tensor_live_bytes, veyxon_rt_tensor_matmul,
    veyxon_rt_tensor_numel, veyxon_rt_tensor_ones, veyxon_rt_tensor_rank, veyxon_rt_tensor_release,
    veyxon_rt_tensor_reshape, veyxon_rt_tensor_retain, veyxon_rt_tensor_shape_list,
    veyxon_rt_tensor_sub, veyxon_rt_tensor_sum, veyxon_rt_tensor_to_f32, veyxon_rt_tensor_to_f64,
    veyxon_rt_tensor_view, veyxon_rt_tensor_zeros, VeyxonErrCtx, VeyxonScalar, VeyxonTensorView,
};
use veyxon_rt_native::{veyxon_rt_init, veyxon_rt_live_allocs};
use veyxon_tensor::{live_bytes, reset_default_budget, set_budget_bytes};

static ABI_LOCK: Mutex<()> = Mutex::new(());

fn test_ctx(file: &'static [u8]) -> VeyxonErrCtx {
    VeyxonErrCtx {
        file_ptr: file.as_ptr(),
        file_len: file.len() as u64,
        line: 7,
        col: 3,
    }
}

#[test]
fn m811_abi_view_layout_alignment_dtype_codes_and_operations() {
    let _guard = ABI_LOCK.lock().unwrap();
    reset_default_budget();
    assert_eq!(live_bytes(), 0);
    let base_allocs = veyxon_rt_live_allocs();
    let ctx = test_ctx(b"abi.ve");

    unsafe {
        let dims = [2i64, 3];
        let zeros = veyxon_rt_tensor_zeros(1, dims.as_ptr(), 2, &ctx);
        assert!(!zeros.is_null());
        assert_eq!(veyxon_rt_tensor_dtype(zeros, &ctx), 1);
        assert_eq!(veyxon_rt_tensor_rank(zeros, &ctx), 2);
        assert_eq!(veyxon_rt_tensor_numel(zeros, &ctx), 6);
        assert_eq!(veyxon_rt_tensor_live_bytes(), 24);
        let mut view = std::mem::zeroed::<VeyxonTensorView>();
        veyxon_rt_tensor_view(zeros, &mut view, &ctx);
        assert_eq!(view.dtype, 1);
        assert_eq!(view.rank, 2);
        assert_eq!(view.numel, 6);
        assert_eq!(view.byte_len, 24);
        assert_eq!(view.byte_offset, 0);
        assert_eq!(view.data as usize % 4, 0, "f32 alignment");
        assert_eq!(std::slice::from_raw_parts(view.shape, 2), &[2i64, 3]);
        assert_eq!(std::slice::from_raw_parts(view.strides, 2), &[3i64, 1]);
        let f32_data = std::slice::from_raw_parts(view.data as *const f32, 6);
        assert_eq!(f32_data, &[0.0f32; 6]);

        // Retain gives a second owned reference; releasing one net reference keeps the view valid.
        veyxon_rt_tensor_retain(zeros);
        veyxon_rt_tensor_release(zeros);
        assert_eq!(veyxon_rt_tensor_rank(zeros, &ctx), 2);
        let ones = veyxon_rt_tensor_ones(1, dims.as_ptr(), 2, &ctx);
        assert_eq!(ones.is_null(), false);
        let mut ones_view = std::mem::zeroed::<VeyxonTensorView>();
        veyxon_rt_tensor_view(ones, &mut ones_view, &ctx);
        let ones_data = std::slice::from_raw_parts(ones_view.data as *const f32, 6);
        assert_eq!(ones_data[5], 1.0f32);

        // full with f64 scalar into f32 requires exact representability.
        let dims2 = [2i64, 2];
        let scalar = VeyxonScalar::from_f64(1.5);
        let m = veyxon_rt_tensor_full(2, dims2.as_ptr(), 2, &scalar, &ctx);
        let mut mv = std::mem::zeroed::<VeyxonTensorView>();
        veyxon_rt_tensor_view(m, &mut mv, &ctx);
        assert_eq!(mv.dtype, 2);
        assert_eq!(
            mv.shape.as_ref().map(|p| std::slice::from_raw_parts(p, 2)),
            Some(&[2i64, 2][..])
        );
        assert_eq!(std::slice::from_raw_parts(mv.strides, 2), &[2i64, 1]);
        assert_eq!(mv.data as usize % 8, 0, "f64 alignment");
        assert_eq!(mv.byte_len, 32);
        assert_eq!(
            std::slice::from_raw_parts(mv.data as *const f64, 4),
            &[1.5f64; 4]
        );

        // Construction from i32/f64 data, arithmetic, matmul, reshape, metadata.
        let data_i32 = [1i32, 2, 3, 4];
        let ti = veyxon_rt_tensor_from_i32(0, dims2.as_ptr(), 2, data_i32.as_ptr(), 4, &ctx);
        let mut tiv = std::mem::zeroed::<VeyxonTensorView>();
        veyxon_rt_tensor_view(ti, &mut tiv, &ctx);
        assert_eq!(tiv.dtype, 0);
        assert_eq!(
            std::slice::from_raw_parts(tiv.data as *const i32, 4),
            &data_i32
        );
        let sum_i = veyxon_rt_tensor_add(ti, ti, &ctx);
        let diff_i = veyxon_rt_tensor_sub(sum_i, ti, &ctx);
        let mut s = VeyxonScalar {
            dtype: -1,
            reserved: 0,
            bits: 0,
        };
        veyxon_rt_tensor_sum(diff_i, &mut s, &ctx);
        assert_eq!(s.dtype, 0);
        assert_eq!(s.as_i32(), Some(10));
        let mut at_s = s;
        let idx = [1i64, 1];
        veyxon_rt_tensor_at(ti, idx.as_ptr(), 2, &mut at_s, &ctx);
        assert_eq!(at_s.as_i32(), Some(4));
        let reshaped = veyxon_rt_tensor_reshape(ti, [4i64].as_ptr(), 1, &ctx);
        assert_eq!(veyxon_rt_tensor_rank(reshaped, &ctx), 1);
        let mut rv = std::mem::zeroed::<VeyxonTensorView>();
        veyxon_rt_tensor_view(reshaped, &mut rv, &ctx);
        assert_eq!(std::slice::from_raw_parts(rv.shape, 1), &[4i64]);
        assert_eq!(std::slice::from_raw_parts(rv.strides, 1), &[1i64]);
        let shape_list = veyxon_rt_tensor_shape_list(reshaped, &ctx);
        assert!(!shape_list.is_null());
        veyxon_rt_native::lists::veyxon_rt_list_release(shape_list);

        // f64 matmul and f32 <-> f64 conversions.
        let mm = veyxon_rt_tensor_matmul(m, m, &ctx);
        let mut mmv = std::mem::zeroed::<VeyxonTensorView>();
        veyxon_rt_tensor_view(mm, &mut mmv, &ctx);
        assert_eq!(
            std::slice::from_raw_parts(mmv.data as *const f64, 4),
            &[4.5f64; 4]
        );
        let f32_from_f64 = veyxon_rt_tensor_to_f32(m, &ctx);
        let f64_from_f32 = veyxon_rt_tensor_to_f64(ones, &ctx);
        assert_eq!(veyxon_rt_tensor_dtype(f32_from_f64, &ctx), 1);
        assert_eq!(veyxon_rt_tensor_dtype(f64_from_f32, &ctx), 2);
        let dtype_name = veyxon_rt_tensor_dtype_name(ti, &ctx);
        assert!(!dtype_name.is_null());
        veyxon_rt_native::strings::veyxon_rt_str_release(dtype_name);
        // Division by zero and other error paths are covered by the subprocess probe.

        let div_ok = veyxon_rt_tensor_div(ti, ti, &ctx);
        assert_eq!(veyxon_rt_tensor_numel(div_ok, &ctx), 4);
        let _ = veyxon_rt_tensor_add;

        // Release every owned handle, including retained zeros (two refs).
        for h in [
            zeros,
            ones,
            m,
            ti,
            sum_i,
            diff_i,
            reshaped,
            mm,
            f32_from_f64,
            f64_from_f32,
            div_ok,
        ] {
            if h != zeros && h != ones {
                veyxon_rt_tensor_release(h);
            }
        }
        veyxon_rt_tensor_release(ones);
        veyxon_rt_tensor_release(zeros); // single remaining owned ref after net-zero retain/release
        veyxon_rt_tensor_release(std::ptr::null_mut());
        assert_eq!(veyxon_rt_tensor_live_bytes(), 0);
        assert_eq!(live_bytes(), 0);
        assert_eq!(veyxon_rt_live_allocs(), base_allocs);
    }
}

#[test]
fn m811_abi_budget_acceptance_and_release_accounting() {
    let _guard = ABI_LOCK.lock().unwrap();
    reset_default_budget();
    assert_eq!(live_bytes(), 0);
    let base_allocs = veyxon_rt_live_allocs();
    let ctx = test_ctx(b"budget.ve");
    let dims = [2i64, 2];
    unsafe {
        set_budget_bytes(64).unwrap();
        let a = veyxon_rt_tensor_zeros(2, dims.as_ptr(), 2, &ctx); // 32 bytes
        let b = veyxon_rt_tensor_zeros(2, dims.as_ptr(), 2, &ctx); // total 64
        assert_eq!(veyxon_rt_tensor_live_bytes(), 64);
        veyxon_rt_tensor_release(a);
        assert_eq!(veyxon_rt_tensor_live_bytes(), 32);
        veyxon_rt_tensor_release(b);
        assert_eq!(veyxon_rt_tensor_live_bytes(), 0);
        reset_default_budget();
        assert_eq!(veyxon_rt_live_allocs(), base_allocs);
    }
}

unsafe fn run_probe_case(case: &str) {
    let ctx = test_ctx(b"probe.ve");
    let dims2 = [2i64, 2];
    let dims1 = [1i64];
    unsafe {
        match case {
            "null_add" => {
                let _ = veyxon_rt_tensor_add(std::ptr::null(), std::ptr::null(), &ctx);
            }
            "null_rank" => {
                let _ = veyxon_rt_tensor_rank(std::ptr::null(), &ctx);
            }
            "null_view" => {
                let mut v = std::mem::zeroed::<VeyxonTensorView>();
                veyxon_rt_tensor_view(std::ptr::null(), &mut v, &ctx);
            }
            "bad_dtype_code" => {
                let _ = veyxon_rt_tensor_zeros(9, dims1.as_ptr(), 1, &ctx);
            }
            "rank_zero" => {
                let _ = veyxon_rt_tensor_zeros(0, std::ptr::null(), 0, &ctx);
            }
            "rank_nine" => {
                let d = [1i64; 9];
                let _ = veyxon_rt_tensor_zeros(0, d.as_ptr(), 9, &ctx);
            }
            "dim_zero" => {
                let d = [0i64];
                let _ = veyxon_rt_tensor_zeros(0, d.as_ptr(), 1, &ctx);
            }
            "dim_limit" => {
                let d = [134_217_729i64];
                let _ = veyxon_rt_tensor_zeros(1, d.as_ptr(), 1, &ctx);
            }
            "null_dims" => {
                let _ = veyxon_rt_tensor_zeros(0, std::ptr::null(), 1, &ctx);
            }
            "dtype_mismatch_add" => {
                let a = veyxon_rt_tensor_ones(0, dims2.as_ptr(), 2, &ctx);
                let b = veyxon_rt_tensor_ones(2, dims2.as_ptr(), 2, &ctx);
                let _ = veyxon_rt_tensor_add(a, b, &ctx);
            }
            "shape_mismatch_add" => {
                let a = veyxon_rt_tensor_ones(0, [2i64, 3].as_ptr(), 2, &ctx);
                let b = veyxon_rt_tensor_ones(0, [3i64, 2].as_ptr(), 2, &ctx);
                let _ = veyxon_rt_tensor_add(a, b, &ctx);
            }
            "matmul_bad" => {
                let a = veyxon_rt_tensor_ones(2, [2i64, 3].as_ptr(), 2, &ctx);
                let b = veyxon_rt_tensor_ones(2, [2i64, 2].as_ptr(), 2, &ctx);
                let _ = veyxon_rt_tensor_matmul(a, b, &ctx);
            }
            "reshape_bad" => {
                let a = veyxon_rt_tensor_ones(2, [2i64, 3].as_ptr(), 2, &ctx);
                let _ = veyxon_rt_tensor_reshape(a, [4i64].as_ptr(), 1, &ctx);
            }
            "at_bounds" => {
                let a = veyxon_rt_tensor_ones(0, [2i64].as_ptr(), 1, &ctx);
                let mut s = std::mem::zeroed::<VeyxonScalar>();
                veyxon_rt_tensor_at(a, [2i64].as_ptr(), 1, &mut s, &ctx);
            }
            "at_rank" => {
                let a = veyxon_rt_tensor_ones(0, dims2.as_ptr(), 2, &ctx);
                let mut s = std::mem::zeroed::<VeyxonScalar>();
                veyxon_rt_tensor_at(a, [0i64].as_ptr(), 1, &mut s, &ctx);
            }
            "div_zero" => {
                let a = veyxon_rt_tensor_from_i32(0, dims1.as_ptr(), 1, [1i32].as_ptr(), 1, &ctx);
                let z = veyxon_rt_tensor_zeros(0, dims1.as_ptr(), 1, &ctx);
                let _ = veyxon_rt_tensor_div(a, z, &ctx);
            }
            "overflow_add" => {
                let a =
                    veyxon_rt_tensor_from_i32(0, dims1.as_ptr(), 1, [i32::MAX].as_ptr(), 1, &ctx);
                let one = veyxon_rt_tensor_from_i32(0, dims1.as_ptr(), 1, [1i32].as_ptr(), 1, &ctx);
                let _ = veyxon_rt_tensor_add(a, one, &ctx);
            }
            "full_non_exact" => {
                let s = VeyxonScalar::from_f64(0.1);
                let _ = veyxon_rt_tensor_full(1, dims1.as_ptr(), 1, &s, &ctx);
            }
            "from_i32_to_f32" => {
                let _ = veyxon_rt_tensor_from_i32(1, dims1.as_ptr(), 1, [1i32].as_ptr(), 1, &ctx);
            }
            "from_f64_to_f32" => {
                let _ = veyxon_rt_tensor_from_f64(1, dims1.as_ptr(), 1, [1.0f64].as_ptr(), 1, &ctx);
            }
            "data_length_mismatch" => {
                let _ = veyxon_rt_tensor_from_i32(
                    0,
                    [2i64].as_ptr(),
                    1,
                    [1i32, 2, 3].as_ptr(),
                    3,
                    &ctx,
                );
            }
            "null_full_scalar" => {
                let _ = veyxon_rt_tensor_full(0, dims1.as_ptr(), 1, std::ptr::null(), &ctx);
            }
            "budget_exhaust" => {
                veyxon_rt_init(); // reads VEYXON_TENSOR_BUDGET_BYTES=64 from the parent env
                let _ = veyxon_rt_tensor_zeros(2, [4i64, 4].as_ptr(), 2, &ctx);
            }
            other => panic!("unknown probe case {}", other),
        }
    }
}

#[test]
fn abi_probe_child() {
    if let Ok(case) = std::env::var("VEYXON_ABI_PROBE_CASE") {
        unsafe { run_probe_case(&case) };
        eprintln!("PROBE_DID_NOT_FAIL");
        std::process::exit(0);
    }
}

#[test]
fn m811_abi_error_codes_r030_to_r035_and_budget_limit_in_subprocess() {
    let cases: &[(&str, &str, Option<(&str, &str)>)] = &[
        ("null_add", "R035", None),
        ("null_rank", "R035", None),
        ("null_view", "R035", None),
        ("bad_dtype_code", "R032", None),
        ("rank_zero", "R031", None),
        ("rank_nine", "R031", None),
        ("dim_zero", "R031", None),
        ("dim_limit", "R031", None),
        ("null_dims", "R031", None),
        ("dtype_mismatch_add", "R032", None),
        ("shape_mismatch_add", "R030", None),
        ("matmul_bad", "R033", None),
        ("reshape_bad", "R034", None),
        ("at_bounds", "R034", None),
        ("at_rank", "R034", None),
        ("div_zero", "R006", None),
        ("overflow_add", "R005", None),
        ("full_non_exact", "R032", None),
        ("from_i32_to_f32", "R032", None),
        ("from_f64_to_f32", "R032", None),
        ("data_length_mismatch", "R031", None),
        ("null_full_scalar", "R031", None),
        (
            "budget_exhaust",
            "R031",
            Some(("VEYXON_TENSOR_BUDGET_BYTES", "64")),
        ),
    ];
    let exe = std::env::current_exe().expect("current test exe");
    for (case, expected_code, extra_env) in cases {
        let mut cmd = std::process::Command::new(&exe);
        cmd.args(["--exact", "abi_probe_child", "--nocapture"])
            .env("VEYXON_ABI_PROBE_CASE", case);
        if let Some((k, v)) = extra_env {
            cmd.env(k, v);
        }
        let out = cmd.output().expect("spawn subprocess probe");
        assert!(
            !out.status.success(),
            "probe '{}' unexpectedly succeeded; stdout={} stderr={}",
            case,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        let needle = format!("error[{}]", expected_code);
        assert!(
            stderr.contains(&needle),
            "probe '{}' expected {}, stderr={}",
            case,
            needle,
            stderr
        );
        assert!(
            stderr.contains("probe.ve"),
            "probe '{}' lost source location: {}",
            case,
            stderr
        );
    }
}
