//! Native CPU tensor C ABI (`VeyxonTensor`, `VeyxonErrCtx`, `VeyxonScalar`, `VeyxonTensorView`).
//!
//! Ownership contract:
//! - Owned tensor handles start with one owned reference (`rc == 1`).
//! - Input handles are borrowed and never released by runtime calls.
//! - `veyxon_rt_tensor_retain` creates another owned reference.
//! - `veyxon_rt_tensor_release` releases exactly one owned reference; `release(null)` is a no-op.
//! - Double release, forged pointers and use-after-release are caller contract violations.
//! - Null handles where a valid handle is required produce `R035`.
//!
//! The handle refcount protects the opaque `VeyxonTensor` wrapper; the inner `veyxon_tensor::Tensor`
//! is itself ARC-shared so cloning/derived values share no data buffers unless an operation
//! allocates new storage.

use std::sync::atomic::{AtomicUsize, Ordering};

use veyxon_tensor::{Dtype, Scalar, Tensor, TensorError, MAX_RANK};

use crate::lists::{ListStorage, VeyxonListBox};
use crate::mem::{
    alloc_heap_str, fatal_runtime_error, ffi_guard, record_alloc, record_free, str_from_raw,
    try_alloc_box_value, write_line_safe, ArcBox, VeyxonStrObj,
};
use crate::strings::VeyxonStrBuilder;

/// ABI dtype codes approved for M8.11.
pub const VEYXON_DTYPE_I32: i32 = 0;
pub const VEYXON_DTYPE_F32: i32 = 1;
pub const VEYXON_DTYPE_F64: i32 = 2;

/// Error context passed by reference (borrowed for the duration of the call).
///
/// The numeric layout is fixed across 64-bit native and 32-bit wasm targets:
/// field offsets are `file_ptr = 0`, `file_len = 8`, `line = 16`, `col = 20`.
#[repr(C)]
pub struct VeyxonErrCtx {
    pub file_ptr: *const u8,
    pub file_len: u64,
    pub line: u32,
    pub col: u32,
}

/// Scalar ABI value used for `full`, `sum` and `at`.
///
/// `dtype` uses the approved dtype codes (0 = i32, 1 = f32, 2 = f64). `bits` stores:
/// - i32: two's-complement value in the low 32 bits (zero-extended)
/// - f32: IEEE-754 binary32 bits in the low 32 bits
/// - f64: IEEE-754 binary64 bits
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct VeyxonScalar {
    pub dtype: i32,
    pub reserved: i32,
    pub bits: u64,
}

impl VeyxonScalar {
    pub fn from_i32(value: i32) -> Self {
        Self {
            dtype: VEYXON_DTYPE_I32,
            reserved: 0,
            bits: (value as u32) as u64,
        }
    }

    pub fn from_f32(value: f32) -> Self {
        Self {
            dtype: VEYXON_DTYPE_F32,
            reserved: 0,
            bits: value.to_bits() as u64,
        }
    }

    pub fn from_f64(value: f64) -> Self {
        Self {
            dtype: VEYXON_DTYPE_F64,
            reserved: 0,
            bits: value.to_bits(),
        }
    }

    pub fn as_i32(&self) -> Option<i32> {
        if self.dtype == VEYXON_DTYPE_I32 {
            Some((self.bits as u32) as i32)
        } else {
            None
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self.dtype {
            VEYXON_DTYPE_F64 => Some(f64::from_bits(self.bits)),
            VEYXON_DTYPE_F32 => Some(f32::from_bits(self.bits as u32) as f64),
            _ => None,
        }
    }
}

/// Read-only borrowed tensor view; valid only while the source handle remains alive.
///
/// Layout is contiguous row-major, `byte_offset == 0`, strides are in element units,
/// shape and strides are signed 64-bit values, and data uses natural alignment
/// (4 bytes for i32/f32, 8 bytes for f64).
#[repr(C)]
pub struct VeyxonTensorView {
    pub data: *const u8,
    pub dtype: i32,
    pub rank: i32,
    pub numel: i64,
    pub byte_len: i64,
    pub shape: *const i64,
    pub strides: *const i64,
    pub byte_offset: i64,
}

/// Opaque tensor handle with its own handle-level refcount.
pub struct VeyxonTensor {
    rc: AtomicUsize,
    tensor: Tensor,
    shape_abi: [i64; MAX_RANK],
    strides_abi: [i64; MAX_RANK],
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

unsafe fn ctx_location(ctx: *const VeyxonErrCtx) -> (std::borrow::Cow<'static, str>, u32, u32) {
    if ctx.is_null() {
        return (std::borrow::Cow::Borrowed("<native-runtime>"), 1, 1);
    }
    // SAFETY: Caller guarantees a valid borrowed VeyxonErrCtx for this call.
    let c = unsafe { &*ctx };
    let file = unsafe { str_from_raw(c.file_ptr, c.file_len as usize) };
    (file, c.line.max(1), c.col.max(1))
}

unsafe fn fail(ctx: *const VeyxonErrCtx, err: TensorError) -> ! {
    let (file, line, col) = unsafe { ctx_location(ctx) };
    fatal_runtime_error(err.code, &file, line, col, &err.message, &err.hint)
}

fn abi_dtype(dtype: i32) -> Option<Dtype> {
    if !(0..=255).contains(&dtype) {
        return None;
    }
    Dtype::from_code(dtype as u8)
}

unsafe fn dtype_or_fail(ctx: *const VeyxonErrCtx, dtype: i32) -> Dtype {
    match abi_dtype(dtype) {
        Some(dt) => dt,
        None => unsafe {
            fail(
                ctx,
                terr(
                    "R032",
                    format!("Invalid tensor dtype code {}.", dtype),
                    "Use dtype code 0 (i32), 1 (f32), or 2 (f64).",
                ),
            )
        },
    }
}

fn try_wrap_tensor(tensor: Tensor) -> Option<*mut VeyxonTensor> {
    let shape_abi = tensor.shape_i64();
    let mut strides_abi = [0i64; MAX_RANK];
    for (i, &s) in tensor.strides().iter().enumerate() {
        strides_abi[i] = s;
    }
    let ptr = try_alloc_box_value(VeyxonTensor {
        rc: AtomicUsize::new(1),
        tensor,
        shape_abi,
        strides_abi,
    })?;
    record_alloc();
    Some(ptr)
}

unsafe fn wrap_result(
    ctx: *const VeyxonErrCtx,
    res: Result<Tensor, TensorError>,
) -> *mut VeyxonTensor {
    match res {
        Ok(t) => match try_wrap_tensor(t) {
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

unsafe fn borrow_tensor<'a>(
    h: *const VeyxonTensor,
    op: &str,
    ctx: *const VeyxonErrCtx,
) -> &'a Tensor {
    if h.is_null() {
        unsafe { fail(ctx, err_null(op)) }
    }
    // SAFETY: Caller guarantees a valid live handle for the duration of this call.
    unsafe { &(*h).tensor }
}

unsafe fn dims_from_raw(ctx: *const VeyxonErrCtx, dims: *const i64, rank: usize) -> Vec<i64> {
    if rank == 0 {
        return Vec::new();
    }
    if rank > MAX_RANK {
        unsafe {
            fail(
                ctx,
                terr(
                    "R031",
                    format!(
                        "Tensor rank {} exceeds the maximum supported rank of {}.",
                        rank, MAX_RANK
                    ),
                    "Use between 1 and 8 dimensions.",
                ),
            )
        }
    }
    if dims.is_null() {
        unsafe {
            fail(
                ctx,
                terr(
                    "R031",
                    format!("Null shape pointer with rank {}.", rank),
                    "Provide a readable array of `rank` int64 dimensions.",
                ),
            )
        }
    }
    // SAFETY: Caller guarantees `dims` is readable for `rank` elements (checked <= MAX_RANK).
    let src = unsafe { std::slice::from_raw_parts(dims, rank) };
    let mut out = Vec::new();
    if out.try_reserve_exact(rank).is_err() {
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
    out.extend_from_slice(src);
    out
}

unsafe fn data_slice_i32<'a>(ctx: *const VeyxonErrCtx, data: *const i32, len: usize) -> &'a [i32] {
    if len == 0 {
        return &[];
    }
    if data.is_null() || len > isize::MAX as usize {
        unsafe {
            fail(
                ctx,
                terr(
                    "R031",
                    "Invalid or null tensor data pointer.",
                    "Provide a readable array matching the tensor element count.",
                ),
            )
        }
    }
    // SAFETY: Caller guarantees readable data for `len` elements.
    unsafe { std::slice::from_raw_parts(data, len) }
}

unsafe fn data_slice_f64<'a>(ctx: *const VeyxonErrCtx, data: *const f64, len: usize) -> &'a [f64] {
    if len == 0 {
        return &[];
    }
    if data.is_null() || len > isize::MAX as usize {
        unsafe {
            fail(
                ctx,
                terr(
                    "R031",
                    "Invalid or null tensor data pointer.",
                    "Provide a readable array matching the tensor element count.",
                ),
            )
        }
    }
    // SAFETY: Caller guarantees readable data for `len` elements.
    unsafe { std::slice::from_raw_parts(data, len) }
}

unsafe fn shape_from_list(ctx: *const VeyxonErrCtx, list: *const VeyxonListBox) -> Vec<i64> {
    if list.is_null() {
        unsafe { fail(ctx, err_null("tensor shape list")) }
    }
    // SAFETY: Caller guarantees a valid borrowed list for this call.
    let storage = unsafe { ArcBox::borrow(list) };
    match storage {
        ListStorage::I32(v) => {
            if v.len() > MAX_RANK {
                unsafe {
                    fail(
                        ctx,
                        terr(
                            "R031",
                            format!(
                                "Tensor rank {} exceeds the maximum supported rank of {}.",
                                v.len(),
                                MAX_RANK
                            ),
                            "Use between 1 and 8 dimensions.",
                        ),
                    )
                }
            }
            let mut out = Vec::new();
            if out.try_reserve_exact(v.len()).is_err() {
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
            out.extend(v.iter().map(|&d| d as i64));
            out
        }
        _ => unsafe {
            fail(
                ctx,
                terr(
                    "R031",
                    "Tensor shape must be a List<i32>.",
                    "Pass an integer list such as [2, 3].",
                ),
            )
        },
    }
}

fn write_scalar(out: *mut VeyxonScalar, value: Scalar) {
    // SAFETY: Caller provides a valid writable out pointer.
    unsafe {
        *out = match value {
            Scalar::I32(n) => VeyxonScalar {
                dtype: VEYXON_DTYPE_I32,
                reserved: 0,
                bits: (n as u32) as u64,
            },
            Scalar::F64(x) => VeyxonScalar {
                dtype: VEYXON_DTYPE_F64,
                reserved: 0,
                bits: x.to_bits(),
            },
        };
    }
}

// ---------------------------------------------------------------------------
// Creation
// ---------------------------------------------------------------------------

/// Create a zero-filled tensor from raw int64 dimensions.
///
/// # Safety
/// `dims` must be readable for `rank` elements when `rank > 0`; `err` may be null or valid.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_zeros(
    dtype: i32,
    dims: *const i64,
    rank: usize,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    ffi_guard(|| {
        let dt = unsafe { dtype_or_fail(err, dtype) };
        let shape = unsafe { dims_from_raw(err, dims, rank) };
        unsafe { wrap_result(err, Tensor::zeros(dt, &shape)) }
    })
}

/// Create a one-filled tensor from raw int64 dimensions.
///
/// # Safety
/// `dims` must be readable for `rank` elements when `rank > 0`; `err` may be null or valid.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_ones(
    dtype: i32,
    dims: *const i64,
    rank: usize,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    ffi_guard(|| {
        let dt = unsafe { dtype_or_fail(err, dtype) };
        let shape = unsafe { dims_from_raw(err, dims, rank) };
        unsafe { wrap_result(err, Tensor::ones(dt, &shape)) }
    })
}

/// Create a filled tensor using a `VeyxonScalar` pointer.
///
/// # Safety
/// `dims` must be readable for `rank` elements; `value` must point to a valid `VeyxonScalar`.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_full(
    dtype: i32,
    dims: *const i64,
    rank: usize,
    value: *const VeyxonScalar,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    ffi_guard(|| {
        let dt = unsafe { dtype_or_fail(err, dtype) };
        let shape = unsafe { dims_from_raw(err, dims, rank) };
        if value.is_null() {
            unsafe {
                fail(
                    err,
                    terr(
                        "R031",
                        "Null scalar pointer passed to tensor.full.",
                        "Pass a valid VeyxonScalar pointer.",
                    ),
                )
            }
        }
        // SAFETY: Caller guarantees valid scalar pointer.
        let scalar = unsafe { *value };
        let res = match scalar.dtype {
            VEYXON_DTYPE_I32 => Tensor::full_i32(dt, &shape, (scalar.bits as u32) as i32),
            VEYXON_DTYPE_F64 => Tensor::full_f64(dt, &shape, f64::from_bits(scalar.bits)),
            VEYXON_DTYPE_F32 => {
                Tensor::full_f64(dt, &shape, f32::from_bits(scalar.bits as u32) as f64)
            }
            other => Err(terr(
                "R032",
                format!("Invalid scalar dtype code {} in tensor.full.", other),
                "Use scalar dtype code 0 (i32) or 2 (f64).",
            )),
        };
        unsafe { wrap_result(err, res) }
    })
}

/// Construct a tensor from raw i32 data.
///
/// # Safety
/// `dims` must be readable for `rank` elements; `data` must be readable for `data_len` elements.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_from_i32(
    dtype: i32,
    dims: *const i64,
    rank: usize,
    data: *const i32,
    data_len: usize,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    ffi_guard(|| {
        let dt = unsafe { dtype_or_fail(err, dtype) };
        let shape = unsafe { dims_from_raw(err, dims, rank) };
        let values = unsafe { data_slice_i32(err, data, data_len) };
        unsafe { wrap_result(err, Tensor::from_i32(values, dt, &shape)) }
    })
}

/// Construct a tensor from raw f64 data.
///
/// # Safety
/// `dims` must be readable for `rank` elements; `data` must be readable for `data_len` elements.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_from_f64(
    dtype: i32,
    dims: *const i64,
    rank: usize,
    data: *const f64,
    data_len: usize,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    ffi_guard(|| {
        let dt = unsafe { dtype_or_fail(err, dtype) };
        let shape = unsafe { dims_from_raw(err, dims, rank) };
        let values = unsafe { data_slice_f64(err, data, data_len) };
        unsafe { wrap_result(err, Tensor::from_f64(values, dt, &shape)) }
    })
}

// ---------------------------------------------------------------------------
// Conversions
// ---------------------------------------------------------------------------

/// Convert `Tensor<f64>` to `Tensor<f32>` (round-to-nearest, ties-to-even).
///
/// # Safety
/// `t` must be a valid live handle; `err` may be null or valid.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_to_f32(
    t: *const VeyxonTensor,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    ffi_guard(|| {
        let tensor = unsafe { borrow_tensor(t, "tensor.to_f32", err) };
        unsafe { wrap_result(err, tensor.to_f32()) }
    })
}

/// Convert `Tensor<f32>` to `Tensor<f64>` (exact widening).
///
/// # Safety
/// `t` must be a valid live handle; `err` may be null or valid.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_to_f64(
    t: *const VeyxonTensor,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    ffi_guard(|| {
        let tensor = unsafe { borrow_tensor(t, "tensor.to_f64", err) };
        unsafe { wrap_result(err, tensor.to_f64()) }
    })
}

// ---------------------------------------------------------------------------
// Elementwise and matrix operations
// ---------------------------------------------------------------------------

fn binary_op(
    a: *const VeyxonTensor,
    b: *const VeyxonTensor,
    err: *const VeyxonErrCtx,
    op_name: &str,
    op: fn(&Tensor, &Tensor) -> Result<Tensor, TensorError>,
) -> *mut VeyxonTensor {
    ffi_guard(|| {
        let ta = unsafe { borrow_tensor(a, op_name, err) };
        let tb = unsafe { borrow_tensor(b, op_name, err) };
        unsafe { wrap_result(err, op(ta, tb)) }
    })
}

/// Elementwise tensor addition.
///
/// # Safety
/// `a` and `b` must be valid live handles; `err` may be null or valid.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_add(
    a: *const VeyxonTensor,
    b: *const VeyxonTensor,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    binary_op(a, b, err, "tensor.add", Tensor::add)
}

/// Elementwise tensor subtraction.
///
/// # Safety
/// `a` and `b` must be valid live handles; `err` may be null or valid.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_sub(
    a: *const VeyxonTensor,
    b: *const VeyxonTensor,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    binary_op(a, b, err, "tensor.sub", Tensor::sub)
}

/// Elementwise tensor multiplication.
///
/// # Safety
/// `a` and `b` must be valid live handles; `err` may be null or valid.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_mul(
    a: *const VeyxonTensor,
    b: *const VeyxonTensor,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    binary_op(a, b, err, "tensor.mul", Tensor::mul)
}

/// Elementwise tensor division.
///
/// # Safety
/// `a` and `b` must be valid live handles; `err` may be null or valid.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_div(
    a: *const VeyxonTensor,
    b: *const VeyxonTensor,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    binary_op(a, b, err, "tensor.div", Tensor::div)
}

/// 2D matrix multiplication.
///
/// # Safety
/// `a` and `b` must be valid live handles; `err` may be null or valid.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_matmul(
    a: *const VeyxonTensor,
    b: *const VeyxonTensor,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    binary_op(a, b, err, "tensor.matmul", Tensor::matmul)
}

/// Reshape a tensor using raw int64 dimensions.
///
/// # Safety
/// `t` must be a valid live handle; `dims` must be readable for `rank` elements.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_reshape(
    t: *const VeyxonTensor,
    dims: *const i64,
    rank: usize,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    ffi_guard(|| {
        let tensor = unsafe { borrow_tensor(t, "tensor.reshape", err) };
        let shape = unsafe { dims_from_raw(err, dims, rank) };
        unsafe { wrap_result(err, Tensor::reshape(tensor, &shape)) }
    })
}

/// Sum all elements into `out` as a `VeyxonScalar`.
///
/// # Safety
/// `t` must be a valid live handle; `out` must be a valid writable pointer.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_sum(
    t: *const VeyxonTensor,
    out: *mut VeyxonScalar,
    err: *const VeyxonErrCtx,
) {
    ffi_guard(|| {
        let tensor = unsafe { borrow_tensor(t, "tensor.sum", err) };
        if out.is_null() {
            unsafe {
                fail(
                    err,
                    terr(
                        "R031",
                        "Null output scalar pointer passed to tensor.sum.",
                        "Provide a valid VeyxonScalar output pointer.",
                    ),
                )
            }
        }
        match tensor.sum() {
            Ok(scalar) => write_scalar(out, scalar),
            Err(e) => unsafe { fail(err, e) },
        }
    });
}

// ---------------------------------------------------------------------------
// Indexing and metadata
// ---------------------------------------------------------------------------

/// Read one element into `out` as a `VeyxonScalar`.
///
/// # Safety
/// `t` must be a valid live handle; `indices` must be readable for `indices_len` elements;
/// `out` must be a valid writable pointer.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_at(
    t: *const VeyxonTensor,
    indices: *const i64,
    indices_len: usize,
    out: *mut VeyxonScalar,
    err: *const VeyxonErrCtx,
) {
    ffi_guard(|| {
        let tensor = unsafe { borrow_tensor(t, "tensor.at", err) };
        if out.is_null() {
            unsafe {
                fail(
                    err,
                    terr(
                        "R031",
                        "Null output scalar pointer passed to tensor.at.",
                        "Provide a valid VeyxonScalar output pointer.",
                    ),
                )
            }
        }
        let idx = if indices_len == 0 {
            Vec::new()
        } else {
            if indices.is_null() || indices_len > isize::MAX as usize {
                unsafe {
                    fail(
                        err,
                        terr(
                            "R031",
                            "Invalid or null index pointer passed to tensor.at.",
                            "Provide a readable array of int64 indices.",
                        ),
                    )
                }
            }
            // SAFETY: Caller guarantees readable indices for `indices_len` elements.
            let src = unsafe { std::slice::from_raw_parts(indices, indices_len) };
            let mut out = Vec::new();
            if out.try_reserve_exact(indices_len).is_err() {
                unsafe {
                    fail(
                        err,
                        terr(
                            "R031",
                            "Tensor index allocation failed.",
                            "Reduce index list size or available operations.",
                        ),
                    )
                }
            }
            out.extend_from_slice(src);
            out
        };
        match tensor.at(&idx) {
            Ok(scalar) => write_scalar(out, scalar),
            Err(e) => unsafe { fail(err, e) },
        }
    });
}

/// Return the ABI dtype code of a tensor handle.
///
/// # Safety
/// `t` must be a valid live handle or null (producing `R035` via `err`).
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_dtype(
    t: *const VeyxonTensor,
    err: *const VeyxonErrCtx,
) -> i32 {
    ffi_guard(|| {
        let tensor = unsafe { borrow_tensor(t, "tensor.dtype", err) };
        tensor.dtype().code() as i32
    })
}

/// Return the rank of a tensor handle.
///
/// # Safety
/// `t` must be a valid live handle.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_rank(
    t: *const VeyxonTensor,
    err: *const VeyxonErrCtx,
) -> i32 {
    ffi_guard(|| {
        let tensor = unsafe { borrow_tensor(t, "tensor.rank", err) };
        tensor.rank() as i32
    })
}

/// Return the element count of a tensor handle.
///
/// # Safety
/// `t` must be a valid live handle.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_numel(
    t: *const VeyxonTensor,
    err: *const VeyxonErrCtx,
) -> i32 {
    ffi_guard(|| {
        let tensor = unsafe { borrow_tensor(t, "tensor.numel", err) };
        tensor.numel() as i32
    })
}

/// Fill a borrowed read-only view of a tensor handle.
///
/// # Safety
/// `t` must be a valid live handle; `out` must be a valid writable `VeyxonTensorView` pointer.
/// The view's `data`, `shape` and `strides` pointers are valid only while `t` stays alive.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_view(
    t: *const VeyxonTensor,
    out: *mut VeyxonTensorView,
    err: *const VeyxonErrCtx,
) {
    ffi_guard(|| {
        if out.is_null() {
            unsafe {
                fail(
                    err,
                    terr(
                        "R031",
                        "Null view output pointer passed to tensor.view.",
                        "Provide a valid VeyxonTensorView output pointer.",
                    ),
                )
            }
        }
        let tensor = unsafe { borrow_tensor(t, "tensor.view", err) };
        // SAFETY: `t` is non-null and valid, so wrapper metadata arrays are valid for its lifetime.
        let wrapper = unsafe { &*t };
        let view = VeyxonTensorView {
            data: tensor.data_ptr(),
            dtype: tensor.dtype().code() as i32,
            rank: tensor.rank() as i32,
            numel: tensor.numel() as i64,
            byte_len: tensor.byte_len() as i64,
            shape: wrapper.shape_abi.as_ptr(),
            strides: wrapper.strides_abi.as_ptr(),
            byte_offset: 0,
        };
        // SAFETY: Caller guarantees writable out pointer.
        unsafe { *out = view };
    });
}

// ---------------------------------------------------------------------------
// Ownership and accounting
// ---------------------------------------------------------------------------

/// Retain one additional owned reference on a handle. Null is a no-op.
///
/// # Safety
/// `t` must be null or a valid live handle.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_retain(t: *mut VeyxonTensor) {
    if t.is_null() {
        return;
    }
    // SAFETY: Caller guarantees valid live handle.
    let rc = unsafe { &(*t).rc };
    rc.fetch_add(1, Ordering::Relaxed);
}

/// Release one owned reference on a handle. Null is a no-op.
///
/// # Safety
/// `t` must be null or a valid live handle with an owned reference held by the caller.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_release(t: *mut VeyxonTensor) {
    ffi_guard(|| {
        if t.is_null() {
            return;
        }
        // SAFETY: Caller transfers one owned reference to a live handle.
        let rc = unsafe { &(*t).rc };
        if rc.fetch_sub(1, Ordering::Release) == 1 {
            std::sync::atomic::fence(Ordering::Acquire);
            // SAFETY: Strong refcount reached zero; unique ownership of wrapper.
            drop(unsafe { Box::from_raw(t) });
            record_free();
        }
    });
}

/// Process-wide live tensor data-buffer bytes (shared buffers counted once).
#[no_mangle]
pub extern "C" fn veyxon_rt_tensor_live_bytes() -> usize {
    veyxon_tensor::live_bytes()
}

/// Process-wide live tensor value count (shared buffers counted once).
#[no_mangle]
pub extern "C" fn veyxon_rt_tensor_live_tensors() -> usize {
    veyxon_tensor::live_tensor_count()
}

/// Current aggregate tensor data-buffer budget in bytes.
#[no_mangle]
pub extern "C" fn veyxon_rt_tensor_budget_bytes() -> usize {
    veyxon_tensor::budget_bytes()
}

// ---------------------------------------------------------------------------
// Native-runtime adapters used by LLVM codegen (lists/scalars/strings)
// ---------------------------------------------------------------------------

/// Create a tensor from a `List<i32>` shape.
///
/// # Safety
/// `shape` must be a valid borrowed `List<i32>` handle.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_zeros_list(
    dtype: i32,
    shape: *const VeyxonListBox,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    ffi_guard(|| {
        let dt = unsafe { dtype_or_fail(err, dtype) };
        let dims = unsafe { shape_from_list(err, shape) };
        unsafe { wrap_result(err, Tensor::zeros(dt, &dims)) }
    })
}

/// Create a ones tensor from a `List<i32>` shape.
///
/// # Safety
/// `shape` must be a valid borrowed `List<i32>` handle.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_ones_list(
    dtype: i32,
    shape: *const VeyxonListBox,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    ffi_guard(|| {
        let dt = unsafe { dtype_or_fail(err, dtype) };
        let dims = unsafe { shape_from_list(err, shape) };
        unsafe { wrap_result(err, Tensor::ones(dt, &dims)) }
    })
}

/// Create a filled tensor from a `List<i32>` shape and `VeyxonScalar`.
///
/// # Safety
/// `shape` must be a valid borrowed `List<i32>` handle; `value` must be readable.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_full_list(
    dtype: i32,
    shape: *const VeyxonListBox,
    value: *const VeyxonScalar,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    ffi_guard(|| {
        let dt = unsafe { dtype_or_fail(err, dtype) };
        let dims = unsafe { shape_from_list(err, shape) };
        if value.is_null() {
            unsafe {
                fail(
                    err,
                    terr(
                        "R031",
                        "Null scalar pointer passed to tensor.full.",
                        "Pass a valid VeyxonScalar pointer.",
                    ),
                )
            }
        }
        // SAFETY: Caller guarantees valid scalar pointer.
        let scalar = unsafe { *value };
        let res = match scalar.dtype {
            VEYXON_DTYPE_I32 => Tensor::full_i32(dt, &dims, (scalar.bits as u32) as i32),
            VEYXON_DTYPE_F64 => Tensor::full_f64(dt, &dims, f64::from_bits(scalar.bits)),
            VEYXON_DTYPE_F32 => {
                Tensor::full_f64(dt, &dims, f32::from_bits(scalar.bits as u32) as f64)
            }
            other => Err(terr(
                "R032",
                format!("Invalid scalar dtype code {} in tensor.full.", other),
                "Use scalar dtype code 0 (i32) or 2 (f64).",
            )),
        };
        unsafe { wrap_result(err, res) }
    })
}

/// Construct a tensor from a homogeneous `List<i32>`/`List<f64>` and `List<i32>` shape.
///
/// # Safety
/// `data` and `shape` must be valid borrowed list handles.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_from_list(
    dtype: i32,
    data: *const VeyxonListBox,
    shape: *const VeyxonListBox,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    ffi_guard(|| {
        let dt = unsafe { dtype_or_fail(err, dtype) };
        let dims = unsafe { shape_from_list(err, shape) };
        if data.is_null() {
            unsafe { fail(err, err_null("tensor.from_list data list")) }
        }
        // SAFETY: Caller guarantees valid borrowed data list.
        let storage = unsafe { ArcBox::borrow(data) };
        let res = match storage {
            ListStorage::I32(v) => Tensor::from_i32(v, dt, &dims),
            ListStorage::F64(v) => Tensor::from_f64(v, dt, &dims),
            _ => Err(terr(
                "R032",
                "tensor.from_list data must be List<i32> or List<f64>.",
                "Use a homogeneous integer or f64 list for tensor data.",
            )),
        };
        unsafe { wrap_result(err, res) }
    })
}

/// Reshape a tensor using a `List<i32>` shape.
///
/// # Safety
/// `t` must be a valid live handle; `shape` must be a valid borrowed list.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_reshape_list(
    t: *const VeyxonTensor,
    shape: *const VeyxonListBox,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonTensor {
    ffi_guard(|| {
        let tensor = unsafe { borrow_tensor(t, "tensor.reshape", err) };
        let dims = unsafe { shape_from_list(err, shape) };
        unsafe { wrap_result(err, Tensor::reshape(tensor, &dims)) }
    })
}

/// Read an element using a `List<i32>` index list.
///
/// # Safety
/// `t` must be a valid live handle; `indices` must be a valid borrowed list; `out` writable.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_at_list(
    t: *const VeyxonTensor,
    indices: *const VeyxonListBox,
    out: *mut VeyxonScalar,
    err: *const VeyxonErrCtx,
) {
    ffi_guard(|| {
        let tensor = unsafe { borrow_tensor(t, "tensor.at", err) };
        if out.is_null() {
            unsafe {
                fail(
                    err,
                    terr(
                        "R031",
                        "Null output scalar pointer passed to tensor.at.",
                        "Provide a valid VeyxonScalar output pointer.",
                    ),
                )
            }
        }
        let dims = unsafe { shape_from_list(err, indices) };
        match tensor.at(&dims) {
            Ok(scalar) => write_scalar(out, scalar),
            Err(e) => unsafe { fail(err, e) },
        }
    });
}

/// Build and return a new `List<i32>` containing the tensor shape.
///
/// # Safety
/// `t` must be a valid live handle; the returned list is owned by the caller.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_shape_list(
    t: *const VeyxonTensor,
    err: *const VeyxonErrCtx,
) -> *mut VeyxonListBox {
    ffi_guard(|| {
        let tensor = unsafe { borrow_tensor(t, "tensor.shape", err) };
        let dims: Vec<i32> = tensor.shape().iter().map(|&d| d as i32).collect();
        ArcBox::into_raw(ListStorage::I32(dims))
    })
}

/// Return the dtype name as a newly owned string (`"i32"`, `"f32"`, `"f64"`).
///
/// # Safety
/// `t` must be a valid live handle.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_tensor_dtype_name(
    t: *const VeyxonTensor,
    err: *const VeyxonErrCtx,
) -> *const VeyxonStrObj {
    ffi_guard(|| {
        let tensor = unsafe { borrow_tensor(t, "tensor.dtype", err) };
        alloc_heap_str(tensor.dtype_name().to_string())
    })
}

/// Print a tensor in VEYXON display form followed by a newline.
///
/// # Safety
/// `t` must be a valid live handle.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_show_tensor(t: *const VeyxonTensor) {
    ffi_guard(|| {
        let tensor = unsafe { borrow_tensor(t, "show tensor", std::ptr::null()) };
        write_line_safe(&tensor.display_text());
    });
}

/// Append a tensor's display form to a string builder (for interpolation).
///
/// # Safety
/// `sb` must be a valid live builder or null; `t` must be a valid live handle.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_sb_push_tensor(
    sb: *mut VeyxonStrBuilder,
    t: *const VeyxonTensor,
) {
    ffi_guard(|| {
        if sb.is_null() {
            return;
        }
        let tensor = unsafe { borrow_tensor(t, "interpolate tensor", std::ptr::null()) };
        // SAFETY: Exclusive builder access for the duration of this call.
        let builder = unsafe { &mut *sb };
        builder.buf.push_str(&tensor.display_text());
    });
}
