//! WASI 0.2 tensor runtime ABI backed by `veyxon-tensor`.
//!
//! Tensor handles are opaque pointers to `WasiTensor` boxes. Lists use the
//! backend's `%VeyxonWasmList = { i32 rc, i32 len, i32 cap, ptr data }` layout.
//! Returned shape lists and dtype strings are allocated with `veyxon_wasi_alloc`
//! or the backend `@vy_alloc_str` callback so existing WASM RC helpers own
//! and release them.

use std::alloc::{alloc, Layout};
use std::sync::atomic::{AtomicUsize, Ordering};

use veyxon_tensor::{Dtype, Scalar, Tensor, TensorError, MAX_RANK};

use crate::{alloc_text_obj, list_len_and_data, veyxon_host_trap, veyxon_wasi_alloc, AllocStrFn};

const VEYXON_DTYPE_I32: i32 = 0;
const VEYXON_DTYPE_F32: i32 = 1;
const VEYXON_DTYPE_F64: i32 = 2;

struct WasiTensor {
    rc: AtomicUsize,
    tensor: Tensor,
}

#[derive(Clone, Copy)]
struct ErrCtx {
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
}

fn terr(code: &'static str, msg: impl Into<String>, hint: impl Into<String>) -> TensorError {
    TensorError {
        code,
        message: msg.into(),
        hint: hint.into(),
    }
}

fn err_null(op: &str) -> TensorError {
    terr(
        "R035",
        format!("Null tensor handle passed to '{}'.", op),
        "Pass a valid owned/borrowed tensor handle; only release(null) is a no-op.",
    )
}

unsafe fn fail(ctx: ErrCtx, err: TensorError) -> ! {
    let code_num = err
        .code
        .strip_prefix('R')
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(31);
    let msg = format!("{}\nhelp: {}", err.message, err.hint);
    let file_ptr = if ctx.file.is_null() {
        std::ptr::null()
    } else {
        ctx.file
    };
    let file_len = if ctx.file.is_null() { 0 } else { ctx.file_len };
    unsafe {
        veyxon_host_trap(
            code_num,
            file_ptr,
            file_len,
            ctx.line,
            ctx.col,
            msg.as_ptr(),
            msg.len() as i32,
        )
    }
}

fn abi_dtype(code: i32) -> Option<Dtype> {
    if !(0..=255).contains(&code) {
        return None;
    }
    Dtype::from_code(code as u8)
}

unsafe fn dtype_or_fail(code: i32, ctx: ErrCtx) -> Dtype {
    match abi_dtype(code) {
        Some(dt) => dt,
        None => unsafe {
            fail(
                ctx,
                terr(
                    "R032",
                    format!("Invalid tensor dtype code {}.", code),
                    "Use dtype code 0 (i32), 1 (f32), or 2 (f64).",
                ),
            )
        },
    }
}

fn wrap_tensor(tensor: Tensor) -> Option<*mut u8> {
    let layout = Layout::new::<WasiTensor>();
    // SAFETY: `layout` is valid and non-zero sized; `alloc` returns null on failure.
    let raw = unsafe { alloc(layout) } as *mut WasiTensor;
    if raw.is_null() {
        return None;
    }
    // SAFETY: `raw` is aligned and writable; initialize once with refcount 1.
    unsafe {
        raw.write(WasiTensor {
            rc: AtomicUsize::new(1),
            tensor,
        });
    }
    Some(raw as *mut u8)
}

unsafe fn wrap_result(res: Result<Tensor, TensorError>, ctx: ErrCtx) -> *mut u8 {
    match res {
        Ok(t) => match wrap_tensor(t) {
            Some(ptr) => ptr,
            None => unsafe {
                fail(
                    ctx,
                    terr(
                        "R031",
                        "Tensor handle allocation failed.",
                        "Reduce tensor size or the number of live tensors.",
                    ),
                )
            },
        },
        Err(e) => unsafe { fail(ctx, e) },
    }
}

unsafe fn tensor_ref<'a>(h: *const u8, ctx: ErrCtx, op: &str) -> &'a Tensor {
    if h.is_null() {
        unsafe { fail(ctx, err_null(op)) }
    }
    // SAFETY: Caller contract guarantees a live opaque tensor handle.
    let wrapper = unsafe { &*(h as *const WasiTensor) };
    &wrapper.tensor
}

unsafe fn shape_from_wasm(list: *const u8, ctx: ErrCtx, what: &str) -> Vec<i64> {
    if list.is_null() {
        unsafe { fail(ctx, err_null(what)) }
    }
    // SAFETY: Non-null list handle points to a `%VeyxonWasmList` header.
    let (len, data) = unsafe { list_len_and_data(list) };
    if len > MAX_RANK {
        unsafe {
            fail(
                ctx,
                terr(
                    "R031",
                    format!(
                        "Tensor rank {} exceeds the maximum supported rank of {}.",
                        len, MAX_RANK
                    ),
                    "Use between 1 and 8 dimensions.",
                ),
            )
        }
    }
    if len > 0 && data.is_null() {
        unsafe {
            fail(
                ctx,
                terr(
                    "R031",
                    format!("Null data pointer in {} list.", what),
                    "Pass a valid List<i32> shape.",
                ),
            )
        }
    }
    let mut dims = Vec::new();
    if dims.try_reserve_exact(len).is_err() {
        unsafe {
            fail(
                ctx,
                terr(
                    "R031",
                    "Tensor shape allocation failed.",
                    "Reduce tensor rank or available operations.",
                ),
            )
        }
    }
    for i in 0..len {
        // SAFETY: `i < len` and `data` holds `len` 4-byte i32 elements.
        let raw = unsafe { (data.add(i * 4) as *const i32).read_unaligned() };
        dims.push(raw as i64);
    }
    dims
}

unsafe fn read_i32_list(list: *const u8, ctx: ErrCtx, what: &str) -> Vec<i32> {
    if list.is_null() {
        unsafe { fail(ctx, err_null(what)) }
    }
    // SAFETY: Non-null list handle points to a `%VeyxonWasmList` header.
    let (len, data) = unsafe { list_len_and_data(list) };
    if len > 0 && data.is_null() {
        unsafe {
            fail(
                ctx,
                terr(
                    "R031",
                    format!("Null data pointer in {}.", what),
                    "Pass a valid List<i32>.",
                ),
            )
        }
    }
    let mut out: Vec<i32> = Vec::new();
    if out.try_reserve_exact(len).is_err() {
        unsafe {
            fail(
                ctx,
                terr(
                    "R031",
                    "Tensor allocation failed.",
                    "Reduce tensor size or the number of live tensors.",
                ),
            )
        }
    }
    for i in 0..len {
        // SAFETY: `i < len` and `data` holds `len` 4-byte i32 elements.
        let raw = unsafe { (data.add(i * 4) as *const i32).read_unaligned() };
        out.push(raw);
    }
    out
}

unsafe fn read_f64_list(list: *const u8, ctx: ErrCtx, what: &str) -> Vec<f64> {
    if list.is_null() {
        unsafe { fail(ctx, err_null(what)) }
    }
    // SAFETY: Non-null list handle points to a `%VeyxonWasmList` header.
    let (len, data) = unsafe { list_len_and_data(list) };
    if len > 0 && data.is_null() {
        unsafe {
            fail(
                ctx,
                terr(
                    "R031",
                    format!("Null data pointer in {}.", what),
                    "Pass a valid List<f64>.",
                ),
            )
        }
    }
    let mut out: Vec<f64> = Vec::new();
    if out.try_reserve_exact(len).is_err() {
        unsafe {
            fail(
                ctx,
                terr(
                    "R031",
                    "Tensor allocation failed.",
                    "Reduce tensor size or the number of live tensors.",
                ),
            )
        }
    }
    for i in 0..len {
        // SAFETY: `i < len` and `data` holds `len` 8-byte f64 elements.
        let raw = unsafe { (data.add(i * 8) as *const f64).read_unaligned() };
        out.push(raw);
    }
    out
}

fn scalar_bits(scalar: Scalar) -> i64 {
    match scalar {
        Scalar::I32(n) => ((n as u32) as u64) as i64,
        Scalar::F64(x) => x.to_bits() as i64,
    }
}

unsafe fn alloc_i32_wasm_list(vals: &[i32]) -> *mut u8 {
    let len = match i32::try_from(vals.len()) {
        Ok(n) => n,
        Err(_) => {
            eprintln!("error[R031]: Tensor shape list exceeds i32 length range.");
            std::process::exit(1);
        }
    };
    let mut data_addr: u32 = 0;
    if len > 0 {
        let elem_bytes = match len.checked_mul(4) {
            Some(b) => b,
            None => {
                eprintln!("error[R031]: Tensor shape list byte size overflows i32.");
                std::process::exit(1);
            }
        };
        let data = veyxon_wasi_alloc(elem_bytes);
        for (i, &val) in vals.iter().enumerate() {
            // SAFETY: `data` has `len * 4` writable bytes.
            unsafe {
                (data.add(i * 4) as *mut i32).write_unaligned(val);
            }
        }
        data_addr = data as usize as u32;
    }
    let obj = veyxon_wasi_alloc(16);
    // SAFETY: `obj` is a 16-byte `%VeyxonWasmList = { i32 rc, i32 len, i32 cap, ptr data }`.
    unsafe {
        (obj as *mut i32).write_unaligned(1);
        (obj.add(4) as *mut i32).write_unaligned(len);
        (obj.add(8) as *mut i32).write_unaligned(len);
        (obj.add(12) as *mut u32).write_unaligned(data_addr);
    }
    obj
}

// ---------------------------------------------------------------------------
// Constructors and conversions
// ---------------------------------------------------------------------------

/// Create a zero-filled tensor from a `List<i32>` shape.
///
/// # Safety
/// `shape` must be a valid borrowed `%VeyxonWasmList`; error pointers must be readable when non-null.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_zeros(
    dtype: i32,
    shape: *const u8,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> *mut u8 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    crate::wasi_guard(|| unsafe {
        let dt = dtype_or_fail(dtype, ctx);
        let dims = shape_from_wasm(shape, ctx, "tensor zeros shape");
        wrap_result(Tensor::zeros(dt, &dims), ctx)
    })
}

/// Create an all-ones tensor from a `List<i32>` shape.
///
/// # Safety
/// `shape` must be a valid borrowed `%VeyxonWasmList`.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_ones(
    dtype: i32,
    shape: *const u8,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> *mut u8 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    crate::wasi_guard(|| unsafe {
        let dt = dtype_or_fail(dtype, ctx);
        let dims = shape_from_wasm(shape, ctx, "tensor ones shape");
        wrap_result(Tensor::ones(dt, &dims), ctx)
    })
}

/// Create a filled tensor from a `List<i32>` shape and raw scalar bits.
///
/// # Safety
/// `shape` must be a valid borrowed `%VeyxonWasmList`.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_full(
    dtype: i32,
    shape: *const u8,
    value_dtype: i32,
    value_bits: i64,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> *mut u8 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    crate::wasi_guard(|| unsafe {
        let dt = dtype_or_fail(dtype, ctx);
        let dims = shape_from_wasm(shape, ctx, "tensor full shape");
        let res = match value_dtype {
            VEYXON_DTYPE_I32 => Tensor::full_i32(dt, &dims, (value_bits as u32) as i32),
            VEYXON_DTYPE_F64 => Tensor::full_f64(dt, &dims, f64::from_bits(value_bits as u64)),
            VEYXON_DTYPE_F32 => {
                Tensor::full_f64(dt, &dims, f32::from_bits(value_bits as u32) as f64)
            }
            other => Err(terr(
                "R032",
                format!("Invalid scalar dtype code {} in tensor.full.", other),
                "Use scalar dtype code 0 (i32) or 2 (f64).",
            )),
        };
        wrap_result(res, ctx)
    })
}

/// Construct a tensor from `List<i32>`/`List<f64>` data and a `List<i32>` shape.
///
/// # Safety
/// `data` and `shape` must be valid borrowed `%VeyxonWasmList` objects.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_from_list(
    dtype: i32,
    data: *const u8,
    data_kind: i32,
    shape: *const u8,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> *mut u8 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    crate::wasi_guard(|| unsafe {
        let dt = dtype_or_fail(dtype, ctx);
        let dims = shape_from_wasm(shape, ctx, "tensor from_list shape");
        let res = match data_kind {
            0 => {
                let values = read_i32_list(data, ctx, "tensor.from_list data");
                Tensor::from_i32(&values, dt, &dims)
            }
            1 => {
                let values = read_f64_list(data, ctx, "tensor.from_list data");
                Tensor::from_f64(&values, dt, &dims)
            }
            _ => Err(terr(
                "R032",
                "tensor.from_list data must be List<i32> or List<f64>.",
                "Use a homogeneous integer or f64 list for tensor data.",
            )),
        };
        wrap_result(res, ctx)
    })
}

/// Explicit narrowing conversion `f64 -> f32`.
///
/// # Safety
/// `t` must be a valid live tensor handle.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_to_f32(
    t: *const u8,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> *mut u8 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    crate::wasi_guard(|| unsafe {
        let tensor = tensor_ref(t, ctx, "tensor.to_f32");
        wrap_result(tensor.to_f32(), ctx)
    })
}

/// Exact widening conversion `f32 -> f64`.
///
/// # Safety
/// `t` must be a valid live tensor handle.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_to_f64(
    t: *const u8,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> *mut u8 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    crate::wasi_guard(|| unsafe {
        let tensor = tensor_ref(t, ctx, "tensor.to_f64");
        wrap_result(tensor.to_f64(), ctx)
    })
}

unsafe fn binary_wasm(
    a: *const u8,
    b: *const u8,
    ctx: ErrCtx,
    op_name: &str,
    op: fn(&Tensor, &Tensor) -> Result<Tensor, TensorError>,
) -> *mut u8 {
    crate::wasi_guard(|| unsafe {
        let ta = tensor_ref(a, ctx, op_name);
        let tb = tensor_ref(b, ctx, op_name);
        wrap_result(op(ta, tb), ctx)
    })
}

/// Elementwise tensor addition.
///
/// # Safety
/// `a` and `b` must be valid live tensor handles.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_add(
    a: *const u8,
    b: *const u8,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> *mut u8 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    unsafe { binary_wasm(a, b, ctx, "tensor.add", Tensor::add) }
}

/// Elementwise tensor subtraction.
///
/// # Safety
/// `a` and `b` must be valid live tensor handles.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_sub(
    a: *const u8,
    b: *const u8,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> *mut u8 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    unsafe { binary_wasm(a, b, ctx, "tensor.sub", Tensor::sub) }
}

/// Elementwise tensor multiplication.
///
/// # Safety
/// `a` and `b` must be valid live tensor handles.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_mul(
    a: *const u8,
    b: *const u8,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> *mut u8 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    unsafe { binary_wasm(a, b, ctx, "tensor.mul", Tensor::mul) }
}

/// Elementwise tensor division.
///
/// # Safety
/// `a` and `b` must be valid live tensor handles.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_div(
    a: *const u8,
    b: *const u8,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> *mut u8 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    unsafe { binary_wasm(a, b, ctx, "tensor.div", Tensor::div) }
}

/// 2D matrix multiplication.
///
/// # Safety
/// `a` and `b` must be valid live tensor handles.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_matmul(
    a: *const u8,
    b: *const u8,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> *mut u8 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    unsafe { binary_wasm(a, b, ctx, "tensor.matmul", Tensor::matmul) }
}

/// Reshape a tensor using a `List<i32>` shape.
///
/// # Safety
/// `t` must be a valid live handle and `shape` a valid borrowed list.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_reshape(
    t: *const u8,
    shape: *const u8,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> *mut u8 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    crate::wasi_guard(|| unsafe {
        let tensor = tensor_ref(t, ctx, "tensor.reshape");
        let dims = shape_from_wasm(shape, ctx, "tensor.reshape shape");
        wrap_result(Tensor::reshape(tensor, &dims), ctx)
    })
}

/// Sum all tensor elements; returns scalar bits (i32 zero-extended or f64 IEEE bits).
///
/// # Safety
/// `t` must be a valid live handle.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_sum(
    t: *const u8,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> i64 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    crate::wasi_guard(|| unsafe {
        let tensor = tensor_ref(t, ctx, "tensor.sum");
        match tensor.sum() {
            Ok(scalar) => scalar_bits(scalar),
            Err(e) => fail(ctx, e),
        }
    })
}

// ---------------------------------------------------------------------------
// Metadata and indexing
// ---------------------------------------------------------------------------

/// Return the tensor shape as a newly allocated `%VeyxonWasmList` of i32.
///
/// # Safety
/// `t` must be a valid live handle.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_shape(
    t: *const u8,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> *mut u8 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    crate::wasi_guard(|| unsafe {
        let tensor = tensor_ref(t, ctx, "tensor.shape");
        let dims: Vec<i32> = tensor.shape().iter().map(|&d| d as i32).collect();
        alloc_i32_wasm_list(&dims)
    })
}

/// Return tensor rank.
///
/// # Safety
/// `t` must be a valid live handle.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_rank(
    t: *const u8,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> i32 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    crate::wasi_guard(|| unsafe {
        let tensor = tensor_ref(t, ctx, "tensor.rank");
        tensor.rank() as i32
    })
}

/// Return tensor element count.
///
/// # Safety
/// `t` must be a valid live handle.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_numel(
    t: *const u8,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> i32 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    crate::wasi_guard(|| unsafe {
        let tensor = tensor_ref(t, ctx, "tensor.numel");
        i32::try_from(tensor.numel()).unwrap_or(i32::MAX)
    })
}

/// Return dtype name as a newly allocated `%VeyxonWasmStr` (`"i32"`, `"f32"`, `"f64"`).
///
/// # Safety
/// `t` must be a valid live handle and `alloc_str` must return a valid `%VeyxonWasmStr`.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_dtype_alloc(
    t: *const u8,
    alloc_str: AllocStrFn,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> *mut u8 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    crate::wasi_guard(|| unsafe {
        let tensor = tensor_ref(t, ctx, "tensor.dtype");
        alloc_text_obj(tensor.dtype_name(), alloc_str)
    })
}

/// Read one tensor element using a `List<i32>` index list; returns scalar bits.
///
/// # Safety
/// `t` must be a valid live handle and `indices` a valid borrowed list.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_at(
    t: *const u8,
    indices: *const u8,
    file: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
) -> i64 {
    let ctx = ErrCtx {
        file,
        file_len,
        line,
        col,
    };
    crate::wasi_guard(|| unsafe {
        let tensor = tensor_ref(t, ctx, "tensor.at");
        let raw = read_i32_list(indices, ctx, "tensor.at indices");
        let mut idx: Vec<i64> = Vec::new();
        if idx.try_reserve_exact(raw.len()).is_err() {
            fail(
                ctx,
                terr(
                    "R031",
                    "Tensor index allocation failed.",
                    "Reduce index list size or available operations.",
                ),
            )
        }
        idx.extend(raw.into_iter().map(|v| v as i64));
        match tensor.at(&idx) {
            Ok(scalar) => scalar_bits(scalar),
            Err(e) => fail(ctx, e),
        }
    })
}

// ---------------------------------------------------------------------------
// Ownership and display
// ---------------------------------------------------------------------------

/// Retain one owned reference on a WASI tensor handle. Null is a no-op.
///
/// # Safety
/// `t` must be null or a valid live handle.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_retain(t: *mut u8) {
    if t.is_null() {
        return;
    }
    // SAFETY: Caller guarantees a valid live handle.
    let wrapper = unsafe { &*(t as *const WasiTensor) };
    wrapper.rc.fetch_add(1, Ordering::Relaxed);
}

/// Release one owned reference on a WASI tensor handle. Null is a no-op.
///
/// # Safety
/// `t` must be null or a valid live handle with one owned reference held by the caller.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_release(t: *mut u8) {
    if t.is_null() {
        return;
    }
    // SAFETY: Caller transfers one owned reference to a live handle.
    let wrapper = unsafe { &*(t as *const WasiTensor) };
    if wrapper.rc.fetch_sub(1, Ordering::Release) == 1 {
        std::sync::atomic::fence(Ordering::Acquire);
        // SAFETY: Strong refcount reached zero; unique ownership of wrapper.
        drop(unsafe { Box::from_raw(t as *mut WasiTensor) });
    }
}

/// Print a tensor in VEYXON display form to WASI stdout.
///
/// # Safety
/// `t` must be a valid live handle.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_show_tensor(t: *const u8) {
    if t.is_null() {
        eprintln!("error[R035]: Null tensor handle passed to show.");
        std::process::exit(1);
    }
    crate::wasi_guard(|| {
        // SAFETY: Caller guarantees a valid live handle.
        let wrapper = unsafe { &*(t as *const WasiTensor) };
        crate::write_line_tensor(&wrapper.tensor.display_text());
    });
}

/// Format a tensor's display form as a newly allocated `%VeyxonWasmStr` (for interpolation).
///
/// # Safety
/// `t` must be a valid live handle and `alloc_str` must return a valid `%VeyxonWasmStr`.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_tensor_to_string(
    t: *const u8,
    alloc_str: AllocStrFn,
) -> *mut u8 {
    if t.is_null() {
        eprintln!("error[R035]: Null tensor handle passed to interpolation.");
        std::process::exit(1);
    }
    crate::wasi_guard(|| {
        // SAFETY: Caller guarantees a valid live handle.
        let wrapper = unsafe { &*(t as *const WasiTensor) };
        let text = wrapper.tensor.display_text();
        unsafe { alloc_text_obj(&text, alloc_str) }
    })
}
