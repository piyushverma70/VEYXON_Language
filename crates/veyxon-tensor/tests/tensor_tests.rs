use std::sync::Mutex;

use veyxon_tensor::{
    budget_bytes, live_bytes, live_tensor_count, reset_default_budget, set_budget_bytes, Dtype,
    Scalar, Tensor, MAX_RANK, MAX_TENSOR_BYTES,
};

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    let guard = TEST_LOCK.lock().unwrap();
    reset_default_budget();
    assert_eq!(live_bytes(), 0, "tests must start with zero live bytes");
    guard
}

#[test]
fn metadata_contiguous_layout_and_alignment() {
    let _g = lock();
    let t = Tensor::from_i32(&[1, 2, 3, 4, 5, 6], Dtype::I32, &[2, 3]).unwrap();
    assert_eq!(t.dtype(), Dtype::I32);
    assert_eq!(t.dtype_name(), "i32");
    assert_eq!(t.rank(), 2);
    assert_eq!(t.shape(), &[2usize, 3]);
    assert_eq!(t.shape_i64()[..2], [2, 3]);
    assert_eq!(t.strides(), &[3, 1]);
    assert_eq!(t.numel(), 6);
    assert_eq!(t.byte_len(), 24);
    assert_eq!(live_bytes(), 24);
    assert_eq!(live_tensor_count(), 1);
    assert_eq!((t.data_ptr() as usize) % 4, 0, "i32 natural alignment");
    let bytes = t.as_bytes();
    assert_eq!(bytes.len(), 24);
    assert_eq!(bytes[0], 1);
    assert_eq!(bytes[1], 0);
    assert_eq!(bytes[2], 0);
    assert_eq!(bytes[3], 0);
    assert_eq!(
        t.display_text(),
        "Tensor(shape=[2, 3], dtype=i32, [1, 2, 3, 4, 5, 6])"
    );

    let f = Tensor::zeros(Dtype::F64, &[2, 2]).unwrap();
    assert_eq!(f.strides(), &[2, 1]);
    assert_eq!((f.data_ptr() as usize) % 8, 0, "f64 natural alignment");
    assert_eq!(f.byte_len(), 32);
    assert_eq!(
        f.display_text(),
        "Tensor(shape=[2, 2], dtype=f64, [0.0, 0.0, 0.0, 0.0])"
    );

    let ff = Tensor::zeros(Dtype::F32, &[3]).unwrap();
    assert_eq!((ff.data_ptr() as usize) % 4, 0, "f32 natural alignment");
    assert_eq!(ff.byte_len(), 12);
    drop((t, f, ff));
    assert_eq!(live_bytes(), 0);
    assert_eq!(live_tensor_count(), 0);
}

#[test]
fn shape_rank_and_limit_validation() {
    let _g = lock();
    assert_eq!(MAX_RANK, 8);
    assert_eq!(MAX_TENSOR_BYTES, 512 * 1024 * 1024);

    // Rank 0 rejected.
    let e = Tensor::zeros(Dtype::F32, &[]).unwrap_err();
    assert_eq!(e.code, "R031");

    // Rank 9 rejected.
    let e = Tensor::zeros(Dtype::F32, &[1, 1, 1, 1, 1, 1, 1, 1, 1]).unwrap_err();
    assert_eq!(e.code, "R031");
    // Rank 8 accepted.
    let rank8 = Tensor::zeros(Dtype::F32, &[1, 1, 1, 1, 1, 1, 1, 1]).unwrap();
    assert_eq!(live_bytes(), 4);
    // Negative, zero and > i32::MAX dimensions rejected.
    for shape in [
        vec![0],
        vec![-1],
        vec![i32::MAX as i64 + 1],
        vec![2, 0],
        vec![i32::MAX as i64, 2],
        vec![134_217_729],
    ] {
        let e = Tensor::zeros(Dtype::I32, &shape).unwrap_err();
        assert_eq!(e.code, "R031", "shape {:?}", shape);
    }
    // f64 per-tensor limit: 64M elems is 512 MiB, 64M+1 is rejected before allocation.
    let e = Tensor::zeros(Dtype::F64, &[67_108_865]).unwrap_err();
    assert_eq!(e.code, "R031");
    // Failed validations never leak bytes beyond the rank-8 tensor above.
    assert_eq!(live_bytes(), 4);
    drop(rank8);
    assert_eq!(live_bytes(), 0);
}

#[test]
fn i32_checked_arithmetic_division_and_matmul() {
    let _g = lock();
    let a = Tensor::from_i32(&[1, 4, -7, 9], Dtype::I32, &[2, 2]).unwrap();
    let b = Tensor::from_i32(&[2, 3, 2, -2], Dtype::I32, &[2, 2]).unwrap();
    assert_eq!(
        Tensor::add(&a, &b).unwrap().display_text(),
        "Tensor(shape=[2, 2], dtype=i32, [3, 7, -5, 7])"
    );
    assert_eq!(
        Tensor::sub(&a, &b).unwrap().display_text(),
        "Tensor(shape=[2, 2], dtype=i32, [-1, 1, -9, 11])"
    );
    assert_eq!(
        Tensor::mul(&a, &b).unwrap().display_text(),
        "Tensor(shape=[2, 2], dtype=i32, [2, 12, -14, -18])"
    );
    // Signed division truncates toward zero.
    assert_eq!(
        Tensor::div(&a, &b).unwrap().display_text(),
        "Tensor(shape=[2, 2], dtype=i32, [0, 1, -3, -4])"
    );
    // i32::MIN / -1 overflows with R005.
    let min = Tensor::full_i32(Dtype::I32, &[1], i32::MIN).unwrap();
    let neg1 = Tensor::full_i32(Dtype::I32, &[1], -1).unwrap();
    assert_eq!(Tensor::div(&min, &neg1).unwrap_err().code, "R005");
    // Division by zero is R006.
    let zero = Tensor::full_i32(Dtype::I32, &[1], 0).unwrap();
    let t1 = Tensor::from_i32(&[5], Dtype::I32, &[1]).unwrap();
    let err = Tensor::div(&t1, &zero).unwrap_err();
    assert_eq!(err.code, "R006");

    let one = Tensor::full_i32(Dtype::I32, &[1], 1).unwrap();
    assert_eq!(Tensor::add(&min, &neg1).unwrap_err().code, "R005");
    assert_eq!(Tensor::sub(&min, &one).unwrap_err().code, "R005");
    let max = Tensor::full_i32(Dtype::I32, &[1], i32::MAX).unwrap();
    assert_eq!(
        Tensor::mul(&max, &one).unwrap().at(&[0]).unwrap(),
        Scalar::I32(i32::MAX)
    );
    let two = Tensor::full_i32(Dtype::I32, &[1], 2).unwrap();
    assert_eq!(Tensor::mul(&max, &two).unwrap_err().code, "R005");

    // Sum overflow is checked in row-major order.
    let big = Tensor::from_i32(&[i32::MAX, 1], Dtype::I32, &[2]).unwrap();
    assert_eq!(big.sum().unwrap_err().code, "R005");
    // Matmul checked accumulation; shape and rank errors.
    let m = Tensor::from_i32(&[1, 2, 3, 4], Dtype::I32, &[2, 2]).unwrap();
    assert_eq!(
        Tensor::matmul(&m, &m).unwrap().display_text(),
        "Tensor(shape=[2, 2], dtype=i32, [7, 10, 15, 22])"
    );
    let overflow_mat = Tensor::from_i32(&[i32::MAX, 1, 1, 0], Dtype::I32, &[2, 2]).unwrap();
    assert_eq!(Tensor::matmul(&overflow_mat, &m).unwrap_err().code, "R005");
    assert_eq!(Tensor::matmul(&m, &t1).unwrap_err().code, "R033");
    let mismatch = Tensor::from_i32(&[1, 2, 3], Dtype::I32, &[3, 1]).unwrap();
    assert_eq!(Tensor::matmul(&m, &mismatch).unwrap_err().code, "R033");
}

#[test]
fn float_semantics_exact_and_rounding_conversions() {
    let _g = lock();
    let a = Tensor::from_f64(&[0.1, 0.2, -0.0, 1.5], Dtype::F64, &[4]).unwrap();
    let b = Tensor::full_f64(Dtype::F64, &[4], 0.2).unwrap();
    let sum = Tensor::add(&a, &b).unwrap();
    let Scalar::F64(first) = sum.at(&[0]).unwrap() else {
        panic!("f64 at must return f64 scalar");
    };
    assert_eq!(first, 0.1 + 0.2, "IEEE binary64 addition");
    assert_ne!(first, 0.3_f64);

    // f32 arithmetic is performed in f32 precision.
    let fa = Tensor::from_f64(&[1.0], Dtype::F64, &[1])
        .unwrap()
        .to_f32()
        .unwrap();
    let fb = Tensor::from_f64(&[1.0e-8], Dtype::F64, &[1])
        .unwrap()
        .to_f32()
        .unwrap();
    assert_eq!((fb.at(&[0]).unwrap()), Scalar::F64(1.0e-8_f32 as f64));
    let fsum = Tensor::add(&fa, &fb).unwrap();
    assert_eq!(fsum.at(&[0]).unwrap(), Scalar::F64(1.0_f32 as f64));

    // to_f64 is exact widening of f32.
    let widened = fb.to_f64().unwrap();
    assert_eq!(widened.at(&[0]).unwrap(), Scalar::F64(1.0e-8_f32 as f64));

    // to_f32 rounds ties to even.
    let midpoint_even = 1.0_f64 + 2.0_f64.powi(-24); // midpoint between 1.0 (even) and 1+2^-23
    let midpoint_odd = 1.0_f64 + 3.0_f64 * 2.0_f64.powi(-24); // midpoint between odd and next even
    let src = Tensor::from_f64(&[midpoint_even, midpoint_odd], Dtype::F64, &[2]).unwrap();
    let narrowed = src.to_f32().unwrap();
    assert_eq!(narrowed.at(&[0]).unwrap(), Scalar::F64(1.0));
    assert_eq!(
        narrowed.at(&[1]).unwrap(),
        Scalar::F64((1.0_f64 + 2.0_f64.powi(-22)) as f32 as f64)
    );
}

#[test]
fn dtype_conversion_rejections_and_full_from_list() {
    let _g = lock();
    let i = Tensor::zeros(Dtype::I32, &[2]).unwrap();
    let f32t = Tensor::zeros(Dtype::F32, &[2]).unwrap();
    let f64t = Tensor::zeros(Dtype::F64, &[2]).unwrap();
    assert_eq!(f64t.to_f32().unwrap().dtype(), Dtype::F32);
    assert_eq!(f32t.to_f64().unwrap().dtype(), Dtype::F64);
    assert_eq!(i.to_f32().unwrap_err().code, "R032");
    assert_eq!(f32t.to_f32().unwrap_err().code, "R032");
    assert_eq!(f64t.to_f64().unwrap_err().code, "R032");
    assert_eq!(i.to_f64().unwrap_err().code, "R032");

    assert_eq!(
        Tensor::full_i32(Dtype::F32, &[1], 1).unwrap_err().code,
        "R032"
    );
    assert_eq!(
        Tensor::full_f64(Dtype::I32, &[1], 1.0).unwrap_err().code,
        "R032"
    );
    assert_eq!(
        Tensor::full_f64(Dtype::F32, &[1], 0.5)
            .unwrap()
            .at(&[0])
            .unwrap(),
        Scalar::F64(0.5)
    );
    assert_eq!(
        Tensor::full_f64(Dtype::F32, &[1], 0.1).unwrap_err().code,
        "R032"
    );
    assert_eq!(
        Tensor::full_i32(Dtype::F64, &[1], 7)
            .unwrap()
            .at(&[0])
            .unwrap(),
        Scalar::F64(7.0)
    );

    assert_eq!(
        Tensor::from_i32(&[1], Dtype::F32, &[1]).unwrap_err().code,
        "R032"
    );
    assert_eq!(
        Tensor::from_i32(&[1], Dtype::F64, &[1])
            .unwrap()
            .at(&[0])
            .unwrap(),
        Scalar::F64(1.0)
    );
    assert_eq!(
        Tensor::from_f64(&[1.0], Dtype::F32, &[1]).unwrap_err().code,
        "R032"
    );
    assert_eq!(
        Tensor::from_f64(&[1.0], Dtype::I32, &[1]).unwrap_err().code,
        "R032"
    );
    // Length mismatch is R031.
    let len_err = Tensor::from_i32(&[1, 2, 3], Dtype::I32, &[2]).unwrap_err();
    assert_eq!(len_err.code, "R031");
    // Elementwise shape and dtype mismatches.
    let a = Tensor::from_i32(&[1, 2], Dtype::I32, &[2]).unwrap();
    let b = Tensor::from_i32(&[1, 2, 3], Dtype::I32, &[3]).unwrap();
    assert_eq!(Tensor::add(&a, &b).unwrap_err().code, "R030");
    let c = Tensor::from_f64(&[1.0, 2.0], Dtype::F64, &[2]).unwrap();
    assert_eq!(Tensor::add(&a, &c).unwrap_err().code, "R032");
}

#[test]
fn reshape_sum_at_and_index_errors() {
    let _g = lock();
    let t = Tensor::from_i32(&[1, 2, 3, 4, 5, 6], Dtype::I32, &[2, 3]).unwrap();
    assert_eq!(t.sum().unwrap(), Scalar::I32(21));
    assert_eq!(t.at(&[0, 0]).unwrap(), Scalar::I32(1));
    assert_eq!(t.at(&[1, 2]).unwrap(), Scalar::I32(6));
    let r = Tensor::reshape(&t, &[3, 2]).unwrap();
    assert_eq!(r.shape(), &[3usize, 2]);
    assert_eq!(r.strides(), &[2, 1]);
    assert_eq!(r.at(&[2, 1]).unwrap(), Scalar::I32(6));
    assert_eq!(Tensor::reshape(&t, &[4]).unwrap_err().code, "R034");
    assert_eq!(Tensor::reshape(&t, &[2, 2]).unwrap_err().code, "R034");
    assert_eq!(t.at(&[2, 0]).unwrap_err().code, "R034");
    assert_eq!(t.at(&[0]).unwrap_err().code, "R034");
    assert_eq!(t.at(&[-1, 0]).unwrap_err().code, "R034");
    let f = Tensor::from_f64(&[1.5, 2.5], Dtype::F64, &[2]).unwrap();
    assert_eq!(f.sum().unwrap(), Scalar::F64(4.0));
    assert_eq!(f.at(&[1]).unwrap(), Scalar::F64(2.5));
}

#[test]
fn shared_arc_clone_and_aggregate_accounting_rollback() {
    let _g = lock();
    let a = Tensor::from_i32(&[1, 2, 3, 4], Dtype::I32, &[2, 2]).unwrap();
    let b = a.clone();
    assert_eq!(a, b);
    assert_eq!(
        live_bytes(),
        16,
        "ARC clone shares the buffer and counts once"
    );
    assert_eq!(live_tensor_count(), 1);
    let c = Tensor::add(&a, &b).unwrap();
    assert_eq!(live_bytes(), 32);
    assert_eq!(live_tensor_count(), 2);
    // Overflow failure rolls back the reservation exactly.
    let max = Tensor::full_i32(Dtype::I32, &[1, 1], i32::MAX).unwrap();
    let one = Tensor::full_i32(Dtype::I32, &[1, 1], 1).unwrap();
    let before = live_bytes();
    assert_eq!(Tensor::add(&max, &one).unwrap_err().code, "R005");
    assert_eq!(
        live_bytes(),
        before,
        "failed operation must roll back reservation"
    );
    drop((max, one));
    assert_eq!(live_bytes(), 32);

    // Aggregate budget exhaustion rolls back reservations.
    let one_i32 = Tensor::zeros(Dtype::I32, &[1]).unwrap(); // 4 bytes
    let before = live_bytes();
    set_budget_bytes(32).unwrap();
    assert_eq!(budget_bytes(), 32);
    let err = Tensor::zeros(Dtype::I32, &[1]).unwrap_err();
    assert_eq!(err.code, "R031");
    assert_eq!(
        live_bytes(),
        before,
        "budget failure must not leak reservation"
    );
    drop((a, b, c, one_i32));
    assert_eq!(live_bytes(), 0);
    assert_eq!(live_tensor_count(), 0);
    reset_default_budget();

    // Verify deprecated VYRON_TENSOR_BUDGET_BYTES fallback
    std::env::remove_var("VEYXON_TENSOR_BUDGET_BYTES");
    std::env::set_var("VYRON_TENSOR_BUDGET_BYTES", "128");
    assert_eq!(
        veyxon_tensor::configure_budget_from_env().unwrap(),
        Some(128)
    );
    std::env::remove_var("VYRON_TENSOR_BUDGET_BYTES");
    reset_default_budget();
}
