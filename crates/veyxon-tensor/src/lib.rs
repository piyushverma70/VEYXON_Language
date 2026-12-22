//! Dependency-free CPU tensor core for VEYXON (Milestone 8.11).
//!
//! Provides typed contiguous row-major tensors (`i32`, `f32`, `f64`) with
//! checked shape/byte arithmetic, ARC shared storage, process-wide live byte
//! accounting, and deterministic error codes (`R030`–`R035`).

use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// Maximum supported tensor rank.
pub const MAX_RANK: usize = 8;

/// Maximum individual tensor data buffer size (512 MiB).
pub const MAX_TENSOR_BYTES: usize = 512 * 1024 * 1024;

const MIB: usize = 1024 * 1024;

#[cfg(target_os = "android")]
const DEFAULT_AGGREGATE_BUDGET: usize = 256 * MIB;
#[cfg(target_os = "android")]
const MAX_AGGREGATE_BUDGET: usize = 1024 * MIB;

#[cfg(target_os = "wasi")]
const DEFAULT_AGGREGATE_BUDGET: usize = 256 * MIB;
#[cfg(target_os = "wasi")]
const MAX_AGGREGATE_BUDGET: usize = 1024 * MIB;

#[cfg(not(any(target_os = "android", target_os = "wasi")))]
const DEFAULT_AGGREGATE_BUDGET: usize = 1024 * MIB;
#[cfg(all(
    target_pointer_width = "64",
    not(any(target_os = "android", target_os = "wasi"))
))]
const MAX_AGGREGATE_BUDGET: usize = 4 * 1024 * MIB;
#[cfg(all(
    not(target_pointer_width = "64"),
    not(any(target_os = "android", target_os = "wasi"))
))]
const MAX_AGGREGATE_BUDGET: usize = 1024 * MIB;

/// Stable ABI dtype codes.
pub const DTYPE_CODE_I32: u8 = 0;
pub const DTYPE_CODE_F32: u8 = 1;
pub const DTYPE_CODE_F64: u8 = 2;

/// Tensor element dtype.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dtype {
    I32,
    F32,
    F64,
}

impl Dtype {
    pub fn from_code(code: u8) -> Option<Self> {
        match code {
            DTYPE_CODE_I32 => Some(Self::I32),
            DTYPE_CODE_F32 => Some(Self::F32),
            DTYPE_CODE_F64 => Some(Self::F64),
            _ => None,
        }
    }

    pub fn code(self) -> u8 {
        match self {
            Self::I32 => DTYPE_CODE_I32,
            Self::F32 => DTYPE_CODE_F32,
            Self::F64 => DTYPE_CODE_F64,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::I32 => "i32",
            Self::F32 => "f32",
            Self::F64 => "f64",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "i32" => Some(Self::I32),
            "f32" => Some(Self::F32),
            "f64" => Some(Self::F64),
            _ => None,
        }
    }

    pub fn element_size(self) -> usize {
        match self {
            Self::I32 | Self::F32 => 4,
            Self::F64 => 8,
        }
    }
}

/// Structured tensor error with a VEYXON diagnostic code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TensorError {
    pub code: &'static str,
    pub message: String,
    pub hint: String,
}

impl TensorError {
    fn new(code: &'static str, message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            hint: hint.into(),
        }
    }
}

fn err_shape(msg: impl Into<String>, hint: impl Into<String>) -> TensorError {
    TensorError::new("R031", msg, hint)
}

fn err_dtype(msg: impl Into<String>, hint: impl Into<String>) -> TensorError {
    TensorError::new("R032", msg, hint)
}

fn err_shape_mismatch(msg: impl Into<String>) -> TensorError {
    TensorError::new(
        "R030",
        msg,
        "Pass tensors with identical shapes to elementwise operations.",
    )
}

fn err_matmul(msg: impl Into<String>) -> TensorError {
    TensorError::new(
        "R033",
        msg,
        "Provide two 2D tensors with matching inner dimensions.",
    )
}

fn err_reshape_or_index(msg: impl Into<String>, hint: impl Into<String>) -> TensorError {
    TensorError::new("R034", msg, hint)
}

fn err_overflow(op: &str) -> TensorError {
    TensorError::new(
        "R005",
        format!("Integer overflow in tensor '{}' operation.", op),
        "Keep tensor i32 values within the signed 32-bit range.",
    )
}

fn err_div_zero() -> TensorError {
    TensorError::new(
        "R006",
        "Division by zero in tensor 'tensor.div'.",
        "Ensure every divisor element is non-zero.",
    )
}

fn err_alloc_failure() -> TensorError {
    err_shape(
        "Tensor allocation failed.",
        "Reduce tensor size or the number of live tensors.",
    )
}

fn err_budget(msg: impl Into<String>) -> TensorError {
    err_shape(
        msg,
        "Reduce tensor size or the number of live tensors, or raise the tensor budget.",
    )
}

static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);
static LIVE_TENSORS: AtomicUsize = AtomicUsize::new(0);
static AGGREGATE_BUDGET: AtomicUsize = AtomicUsize::new(DEFAULT_AGGREGATE_BUDGET);

/// Current process/instance aggregate live tensor data-buffer bytes.
pub fn live_bytes() -> usize {
    LIVE_BYTES.load(Ordering::Acquire)
}

/// Current number of live tensor values (shared buffers count once per tensor).
pub fn live_tensor_count() -> usize {
    LIVE_TENSORS.load(Ordering::Acquire)
}

/// Current aggregate tensor data-buffer budget in bytes.
pub fn budget_bytes() -> usize {
    AGGREGATE_BUDGET.load(Ordering::Acquire)
}

/// Maximum allowed aggregate budget override for the current platform.
pub fn max_budget_bytes() -> usize {
    MAX_AGGREGATE_BUDGET
}

/// Configure the aggregate budget from `VEYXON_TENSOR_BUDGET_BYTES` when present.
///
/// On WASI, the host environment must explicitly grant the variable
/// (for example, Wasmtime `--env`). Invalid or out-of-range values return `R031`.
pub fn configure_budget_from_env() -> Result<Option<usize>, TensorError> {
    let raw = match std::env::var("VEYXON_TENSOR_BUDGET_BYTES") {
        Ok(text) => Some(text),
        Err(std::env::VarError::NotPresent) => match std::env::var("VYRON_TENSOR_BUDGET_BYTES") {
            Ok(text) => {
                eprintln!(
                    "warning: 'VYRON_TENSOR_BUDGET_BYTES' is deprecated; use 'VEYXON_TENSOR_BUDGET_BYTES' instead."
                );
                Some(text)
            }
            Err(std::env::VarError::NotPresent) => None,
            Err(_) => {
                return Err(err_shape(
                    "VYRON_TENSOR_BUDGET_BYTES is not valid UTF-8.",
                    "Set VEYXON_TENSOR_BUDGET_BYTES to a positive byte count.",
                ))
            }
        },
        Err(_) => {
            return Err(err_shape(
                "VEYXON_TENSOR_BUDGET_BYTES is not valid UTF-8.",
                "Set VEYXON_TENSOR_BUDGET_BYTES to a positive byte count.",
            ))
        }
    };
    match raw {
        None => Ok(None),
        Some(text) => {
            let parsed = text.trim().parse::<u64>().map_err(|_| {
                err_shape(
                    format!("Invalid VEYXON_TENSOR_BUDGET_BYTES value '{}'.", text),
                    "Set VEYXON_TENSOR_BUDGET_BYTES to a positive integer byte count.",
                )
            })?;
            if parsed == 0 || parsed > MAX_AGGREGATE_BUDGET as u64 {
                return Err(err_shape(
                    format!(
                        "VEYXON_TENSOR_BUDGET_BYTES value {} is out of range (1..={}).",
                        parsed, MAX_AGGREGATE_BUDGET
                    ),
                    "Choose a value within the platform tensor budget limit.",
                ));
            }
            let bytes = parsed as usize;
            set_budget_bytes(bytes)?;
            Ok(Some(bytes))
        }
    }
}

/// Set the aggregate live tensor byte budget.
///
/// Used by runtime configuration and focused tests. Values must be
/// `1..=max_budget_bytes()`.
pub fn set_budget_bytes(bytes: usize) -> Result<(), TensorError> {
    if bytes == 0 || bytes > MAX_AGGREGATE_BUDGET {
        return Err(err_shape(
            format!(
                "Tensor budget {} is out of range (1..={}).",
                bytes, MAX_AGGREGATE_BUDGET
            ),
            "Choose a value within the platform tensor budget limit.",
        ));
    }
    AGGREGATE_BUDGET.store(bytes, Ordering::Release);
    Ok(())
}

/// Restore the compile-time platform default aggregate budget.
pub fn reset_default_budget() {
    AGGREGATE_BUDGET.store(DEFAULT_AGGREGATE_BUDGET, Ordering::Release);
}

struct Reservation {
    bytes: usize,
    committed: bool,
}

impl Reservation {
    fn reserve(bytes: usize) -> Result<Self, TensorError> {
        if bytes == 0 {
            return Err(err_shape(
                "Tensor byte size must be positive.",
                "Use valid positive dimensions.",
            ));
        }
        if bytes > MAX_TENSOR_BYTES {
            return Err(err_budget(format!(
                "Tensor requires {} bytes, exceeding the 512 MiB per-tensor limit.",
                bytes
            )));
        }
        let budget = AGGREGATE_BUDGET.load(Ordering::Acquire);
        let mut current = LIVE_BYTES.load(Ordering::Acquire);
        loop {
            let next = match current.checked_add(bytes) {
                Some(n) if n <= budget => n,
                _ => {
                    return Err(err_budget(format!(
                        "Tensor allocation of {} bytes exceeds the aggregate tensor budget ({} bytes live, {} byte budget).",
                        bytes, current, budget
                    )));
                }
            };
            match LIVE_BYTES.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Ok(Self {
                        bytes,
                        committed: false,
                    });
                }
                Err(actual) => current = actual,
            }
        }
    }

    fn commit(mut self) {
        self.committed = true;
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if !self.committed {
            LIVE_BYTES.fetch_sub(self.bytes, Ordering::AcqRel);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum TensorData {
    I32(Vec<i32>),
    F32(Vec<f32>),
    F64(Vec<f64>),
}

#[derive(Debug)]
struct TensorInner {
    dtype: Dtype,
    rank: usize,
    shape: [usize; MAX_RANK],
    strides: [i64; MAX_RANK],
    numel: usize,
    byte_len: usize,
    data: TensorData,
}

impl Drop for TensorInner {
    fn drop(&mut self) {
        LIVE_BYTES.fetch_sub(self.byte_len, Ordering::AcqRel);
        LIVE_TENSORS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Immutable CPU tensor with ARC shared storage and copy-on-bind semantics.
#[derive(Debug, Clone)]
pub struct Tensor {
    inner: Arc<TensorInner>,
}

impl PartialEq for Tensor {
    fn eq(&self, other: &Self) -> bool {
        self.inner.dtype == other.inner.dtype
            && self.rank() == other.rank()
            && self.shape() == other.shape()
            && self.inner.data == other.inner.data
    }
}

/// Scalar result of `tensor.sum` or `tensor.at`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scalar {
    I32(i32),
    F64(f64),
}

struct Meta {
    shape: [usize; MAX_RANK],
    rank: usize,
    numel: usize,
    byte_len: usize,
}

fn validate_shape(dtype: Dtype, shape: &[i64]) -> Result<Meta, TensorError> {
    if shape.is_empty() {
        return Err(err_shape(
            "Rank-0 scalar tensors are not supported.",
            "Provide at least one positive dimension, e.g. [1].",
        ));
    }
    if shape.len() > MAX_RANK {
        return Err(err_shape(
            format!(
                "Tensor rank {} exceeds the maximum supported rank of {}.",
                shape.len(),
                MAX_RANK
            ),
            "Use at most 8 dimensions.",
        ));
    }
    let mut dims = [0usize; MAX_RANK];
    let mut numel: u64 = 1;
    for (i, &dim) in shape.iter().enumerate() {
        if dim < 1 || dim > i32::MAX as i64 {
            return Err(err_shape(
                format!(
                    "Tensor dimension {} is {}; dimensions must be in 1..={}.",
                    i,
                    dim,
                    i32::MAX
                ),
                "Use positive dimensions within the signed 32-bit range.",
            ));
        }
        dims[i] = dim as usize;
        numel = numel.checked_mul(dim as u64).ok_or_else(|| {
            err_shape("Tensor element count overflows.", "Use smaller dimensions.")
        })?;
        if numel > i32::MAX as u64 {
            return Err(err_shape(
                "Tensor element count exceeds the i32 range.",
                "Use smaller dimensions so the total element count fits in i32.",
            ));
        }
    }
    let numel = numel as usize;
    let byte_len = numel
        .checked_mul(dtype.element_size())
        .ok_or_else(|| err_shape("Tensor byte size overflows.", "Use smaller dimensions."))?;
    if byte_len > MAX_TENSOR_BYTES {
        return Err(err_budget(format!(
            "Tensor requires {} bytes, exceeding the 512 MiB per-tensor limit.",
            byte_len
        )));
    }
    Ok(Meta {
        shape: dims,
        rank: shape.len(),
        numel,
        byte_len,
    })
}

fn row_major_strides(shape: &[usize; MAX_RANK], rank: usize) -> [i64; MAX_RANK] {
    let mut strides = [0i64; MAX_RANK];
    strides[rank - 1] = 1;
    for i in (0..rank - 1).rev() {
        strides[i] = strides[i + 1] * shape[i + 1] as i64;
    }
    strides
}

fn finish_tensor(dtype: Dtype, meta: Meta, reservation: Reservation, data: TensorData) -> Tensor {
    let inner = TensorInner {
        dtype,
        rank: meta.rank,
        shape: meta.shape,
        strides: row_major_strides(&meta.shape, meta.rank),
        numel: meta.numel,
        byte_len: meta.byte_len,
        data,
    };
    let tensor = Tensor {
        inner: Arc::new(inner),
    };
    LIVE_TENSORS.fetch_add(1, Ordering::AcqRel);
    reservation.commit();
    tensor
}

fn try_zeroed_i32(len: usize) -> Result<Vec<i32>, TensorError> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_| err_alloc_failure())?;
    v.resize(len, 0);
    Ok(v)
}

fn try_zeroed_f32(len: usize) -> Result<Vec<f32>, TensorError> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_| err_alloc_failure())?;
    v.resize(len, 0.0f32);
    Ok(v)
}

fn try_zeroed_f64(len: usize) -> Result<Vec<f64>, TensorError> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_| err_alloc_failure())?;
    v.resize(len, 0.0f64);
    Ok(v)
}

fn f64_exact_in_f32(value: f64) -> bool {
    if value.is_nan() {
        true
    } else {
        (value as f32) as f64 == value
    }
}

impl Tensor {
    pub fn dtype(&self) -> Dtype {
        self.inner.dtype
    }

    pub fn dtype_name(&self) -> &'static str {
        self.inner.dtype.name()
    }

    pub fn rank(&self) -> usize {
        self.inner.rank
    }

    pub fn numel(&self) -> usize {
        self.inner.numel
    }

    pub fn byte_len(&self) -> usize {
        self.inner.byte_len
    }

    pub fn shape(&self) -> &[usize] {
        &self.inner.shape[..self.inner.rank]
    }

    pub fn shape_i64(&self) -> [i64; MAX_RANK] {
        let mut out = [0i64; MAX_RANK];
        for (i, dim) in self.shape().iter().enumerate() {
            out[i] = *dim as i64;
        }
        out
    }

    pub fn strides(&self) -> &[i64] {
        &self.inner.strides[..self.inner.rank]
    }

    /// Borrowed pointer to the first tensor data byte (never null for valid tensors).
    pub fn data_ptr(&self) -> *const u8 {
        match &self.inner.data {
            TensorData::I32(v) => v.as_ptr() as *const u8,
            TensorData::F32(v) => v.as_ptr() as *const u8,
            TensorData::F64(v) => v.as_ptr() as *const u8,
        }
    }

    /// Borrowed pointer to raw little/native-endian tensor data bytes.
    pub fn as_bytes(&self) -> &[u8] {
        // SAFETY: The typed Vec data is initialized and valid for `byte_len` bytes.
        unsafe { std::slice::from_raw_parts(self.data_ptr(), self.inner.byte_len) }
    }

    fn data_i32(&self) -> Option<&[i32]> {
        match &self.inner.data {
            TensorData::I32(v) => Some(v),
            _ => None,
        }
    }

    fn data_f32(&self) -> Option<&[f32]> {
        match &self.inner.data {
            TensorData::F32(v) => Some(v),
            _ => None,
        }
    }

    fn data_f64(&self) -> Option<&[f64]> {
        match &self.inner.data {
            TensorData::F64(v) => Some(v),
            _ => None,
        }
    }

    pub fn zeros(dtype: Dtype, shape: &[i64]) -> Result<Tensor, TensorError> {
        Self::filled(dtype, shape, FillValue::Zero)
    }

    pub fn ones(dtype: Dtype, shape: &[i64]) -> Result<Tensor, TensorError> {
        Self::filled(dtype, shape, FillValue::One)
    }

    fn filled(dtype: Dtype, shape: &[i64], fill: FillValue) -> Result<Tensor, TensorError> {
        let meta = validate_shape(dtype, shape)?;
        let reservation = Reservation::reserve(meta.byte_len)?;
        let data = match dtype {
            Dtype::I32 => {
                let mut v = try_zeroed_i32(meta.numel)?;
                let val = match fill {
                    FillValue::Zero => 0,
                    FillValue::One => 1,
                };
                v.fill(val);
                TensorData::I32(v)
            }
            Dtype::F32 => {
                let mut v = try_zeroed_f32(meta.numel)?;
                let val = match fill {
                    FillValue::Zero => 0.0f32,
                    FillValue::One => 1.0f32,
                };
                v.fill(val);
                TensorData::F32(v)
            }
            Dtype::F64 => {
                let mut v = try_zeroed_f64(meta.numel)?;
                let val = match fill {
                    FillValue::Zero => 0.0f64,
                    FillValue::One => 1.0f64,
                };
                v.fill(val);
                TensorData::F64(v)
            }
        };
        Ok(finish_tensor(dtype, meta, reservation, data))
    }

    /// Fill a tensor from an `i32` scalar.
    ///
    /// Allowed dtypes: `i32` and `f64` (exact widening).
    pub fn full_i32(dtype: Dtype, shape: &[i64], value: i32) -> Result<Tensor, TensorError> {
        match dtype {
            Dtype::I32 => {
                let meta = validate_shape(dtype, shape)?;
                let reservation = Reservation::reserve(meta.byte_len)?;
                let mut v = try_zeroed_i32(meta.numel)?;
                v.fill(value);
                Ok(finish_tensor(dtype, meta, reservation, TensorData::I32(v)))
            }
            Dtype::F64 => {
                let meta = validate_shape(dtype, shape)?;
                let reservation = Reservation::reserve(meta.byte_len)?;
                let mut v = try_zeroed_f64(meta.numel)?;
                v.fill(value as f64);
                Ok(finish_tensor(dtype, meta, reservation, TensorData::F64(v)))
            }
            Dtype::F32 => Err(err_dtype(
                "tensor.full with an i32 value cannot create Tensor<f32>.",
                "Use a f64 value that is exactly representable in f32, or use 'tensor.to_f32'.",
            )),
        }
    }

    /// Fill a tensor from an `f64` scalar.
    ///
    /// Allowed dtypes: `f64`, and `f32` only when the value is exactly representable.
    pub fn full_f64(dtype: Dtype, shape: &[i64], value: f64) -> Result<Tensor, TensorError> {
        match dtype {
            Dtype::F64 => {
                let meta = validate_shape(dtype, shape)?;
                let reservation = Reservation::reserve(meta.byte_len)?;
                let mut v = try_zeroed_f64(meta.numel)?;
                v.fill(value);
                Ok(finish_tensor(dtype, meta, reservation, TensorData::F64(v)))
            }
            Dtype::F32 => {
                if !f64_exact_in_f32(value) {
                    return Err(err_dtype(
                        format!(
                            "Value '{}' is not exactly representable in f32.",
                            value
                        ),
                        "Use a value exactly representable in f32 or convert explicitly with 'tensor.to_f32'.",
                    ));
                }
                let meta = validate_shape(dtype, shape)?;
                let reservation = Reservation::reserve(meta.byte_len)?;
                let mut v = try_zeroed_f32(meta.numel)?;
                v.fill(value as f32);
                Ok(finish_tensor(dtype, meta, reservation, TensorData::F32(v)))
            }
            Dtype::I32 => Err(err_dtype(
                "tensor.full with an f64 value cannot create Tensor<i32>.",
                "Pass an i32 value for Tensor<i32>.",
            )),
        }
    }

    /// Construct a tensor from `i32` data.
    ///
    /// Allowed dtypes: `i32` and `f64` (exact widening).
    pub fn from_i32(data: &[i32], dtype: Dtype, shape: &[i64]) -> Result<Tensor, TensorError> {
        let meta = validate_shape(dtype, shape)?;
        if data.len() != meta.numel {
            return Err(err_shape(
                format!(
                    "Data length {} does not match tensor element count {}.",
                    data.len(),
                    meta.numel
                ),
                "Provide exactly one value per tensor element.",
            ));
        }
        match dtype {
            Dtype::I32 => {
                let reservation = Reservation::reserve(meta.byte_len)?;
                let mut v = Vec::new();
                v.try_reserve_exact(meta.numel)
                    .map_err(|_| err_alloc_failure())?;
                v.extend_from_slice(data);
                Ok(finish_tensor(
                    dtype,
                    meta,
                    reservation,
                    TensorData::I32(v),
                ))
            }
            Dtype::F64 => {
                let reservation = Reservation::reserve(meta.byte_len)?;
                let mut v = Vec::new();
                v.try_reserve_exact(meta.numel)
                    .map_err(|_| err_alloc_failure())?;
                v.extend(data.iter().map(|&x| x as f64));
                Ok(finish_tensor(
                    dtype,
                    meta,
                    reservation,
                    TensorData::F64(v),
                ))
            }
            Dtype::F32 => Err(err_dtype(
                "tensor.from_list with List<i32> cannot create Tensor<f32>.",
                "Create a Tensor<f64> or Tensor<i32> and convert explicitly with 'tensor.to_f32' when needed.",
            )),
        }
    }

    /// Construct a tensor from `f64` data (dtype must be `f64`).
    pub fn from_f64(data: &[f64], dtype: Dtype, shape: &[i64]) -> Result<Tensor, TensorError> {
        if dtype != Dtype::F64 {
            return Err(err_dtype(
                format!(
                    "tensor.from_list with List<f64> cannot create Tensor<{}>.",
                    dtype.name()
                ),
                "List<f64> constructs Tensor<f64> only. Use 'tensor.to_f32' for an explicit narrowing conversion.",
            ));
        }
        let meta = validate_shape(dtype, shape)?;
        if data.len() != meta.numel {
            return Err(err_shape(
                format!(
                    "Data length {} does not match tensor element count {}.",
                    data.len(),
                    meta.numel
                ),
                "Provide exactly one value per tensor element.",
            ));
        }
        let reservation = Reservation::reserve(meta.byte_len)?;
        let mut v = Vec::new();
        v.try_reserve_exact(meta.numel)
            .map_err(|_| err_alloc_failure())?;
        v.extend_from_slice(data);
        Ok(finish_tensor(dtype, meta, reservation, TensorData::F64(v)))
    }

    /// Explicit narrowing conversion `f64` -> `f32` (round to nearest, ties to even).
    pub fn to_f32(&self) -> Result<Tensor, TensorError> {
        if self.dtype() != Dtype::F64 {
            return Err(err_dtype(
                format!(
                    "'tensor.to_f32' requires Tensor<f64>, found Tensor<{}>.",
                    self.dtype_name()
                ),
                "Convert from a Tensor<f64> value.",
            ));
        }
        let shape: Vec<i64> = self.shape().iter().map(|&d| d as i64).collect();
        let meta = validate_shape(Dtype::F32, &shape)?;
        let reservation = Reservation::reserve(meta.byte_len)?;
        let src = self.data_f64().expect("dtype checked");
        let mut out = try_zeroed_f32(meta.numel)?;
        for (dst, &v) in out.iter_mut().zip(src.iter()) {
            *dst = v as f32;
        }
        Ok(finish_tensor(
            Dtype::F32,
            meta,
            reservation,
            TensorData::F32(out),
        ))
    }

    /// Exact widening conversion `f32` -> `f64`.
    pub fn to_f64(&self) -> Result<Tensor, TensorError> {
        if self.dtype() != Dtype::F32 {
            return Err(err_dtype(
                format!(
                    "'tensor.to_f64' requires Tensor<f32>, found Tensor<{}>.",
                    self.dtype_name()
                ),
                "Convert from a Tensor<f32> value.",
            ));
        }
        let shape: Vec<i64> = self.shape().iter().map(|&d| d as i64).collect();
        let meta = validate_shape(Dtype::F64, &shape)?;
        let reservation = Reservation::reserve(meta.byte_len)?;
        let src = self.data_f32().expect("dtype checked");
        let mut out = try_zeroed_f64(meta.numel)?;
        for (dst, &v) in out.iter_mut().zip(src.iter()) {
            *dst = v as f64;
        }
        Ok(finish_tensor(
            Dtype::F64,
            meta,
            reservation,
            TensorData::F64(out),
        ))
    }

    fn check_binary_inputs(a: &Tensor, b: &Tensor, op_name: &str) -> Result<(), TensorError> {
        if a.dtype() != b.dtype() {
            return Err(err_dtype(
                format!(
                    "'{}' requires matching tensor dtypes, found Tensor<{}> and Tensor<{}>.",
                    op_name,
                    a.dtype_name(),
                    b.dtype_name()
                ),
                "Convert tensors to the same dtype explicitly before this operation.",
            ));
        }
        if a.shape() != b.shape() {
            return Err(err_shape_mismatch(format!(
                "'{}' requires matching shapes, found {:?} and {:?}.",
                op_name,
                a.shape(),
                b.shape()
            )));
        }
        Ok(())
    }

    pub fn add(a: &Tensor, b: &Tensor) -> Result<Tensor, TensorError> {
        Self::binary(a, b, BinaryOp::Add, "tensor.add")
    }

    pub fn sub(a: &Tensor, b: &Tensor) -> Result<Tensor, TensorError> {
        Self::binary(a, b, BinaryOp::Sub, "tensor.sub")
    }

    pub fn mul(a: &Tensor, b: &Tensor) -> Result<Tensor, TensorError> {
        Self::binary(a, b, BinaryOp::Mul, "tensor.mul")
    }

    pub fn div(a: &Tensor, b: &Tensor) -> Result<Tensor, TensorError> {
        Self::binary(a, b, BinaryOp::Div, "tensor.div")
    }

    fn binary(a: &Tensor, b: &Tensor, op: BinaryOp, op_name: &str) -> Result<Tensor, TensorError> {
        Self::check_binary_inputs(a, b, op_name)?;
        let dtype = a.dtype();
        let shape: Vec<i64> = a.shape().iter().map(|&d| d as i64).collect();
        let meta = validate_shape(dtype, &shape)?;
        let reservation = Reservation::reserve(meta.byte_len)?;
        let data = match dtype {
            Dtype::I32 => {
                let av = a.data_i32().expect("dtype checked");
                let bv = b.data_i32().expect("dtype checked");
                let mut out = try_zeroed_i32(meta.numel)?;
                for i in 0..meta.numel {
                    out[i] = match op {
                        BinaryOp::Add => av[i]
                            .checked_add(bv[i])
                            .ok_or_else(|| err_overflow("add"))?,
                        BinaryOp::Sub => av[i]
                            .checked_sub(bv[i])
                            .ok_or_else(|| err_overflow("sub"))?,
                        BinaryOp::Mul => av[i]
                            .checked_mul(bv[i])
                            .ok_or_else(|| err_overflow("mul"))?,
                        BinaryOp::Div => {
                            if bv[i] == 0 {
                                return Err(err_div_zero());
                            }
                            if av[i] == i32::MIN && bv[i] == -1 {
                                return Err(err_overflow("div"));
                            }
                            av[i] / bv[i]
                        }
                    };
                }
                TensorData::I32(out)
            }
            Dtype::F32 => {
                let av = a.data_f32().expect("dtype checked");
                let bv = b.data_f32().expect("dtype checked");
                let mut out = try_zeroed_f32(meta.numel)?;
                for i in 0..meta.numel {
                    out[i] = match op {
                        BinaryOp::Add => av[i] + bv[i],
                        BinaryOp::Sub => av[i] - bv[i],
                        BinaryOp::Mul => av[i] * bv[i],
                        BinaryOp::Div => av[i] / bv[i],
                    };
                }
                TensorData::F32(out)
            }
            Dtype::F64 => {
                let av = a.data_f64().expect("dtype checked");
                let bv = b.data_f64().expect("dtype checked");
                let mut out = try_zeroed_f64(meta.numel)?;
                for i in 0..meta.numel {
                    out[i] = match op {
                        BinaryOp::Add => av[i] + bv[i],
                        BinaryOp::Sub => av[i] - bv[i],
                        BinaryOp::Mul => av[i] * bv[i],
                        BinaryOp::Div => av[i] / bv[i],
                    };
                }
                TensorData::F64(out)
            }
        };
        Ok(finish_tensor(dtype, meta, reservation, data))
    }

    pub fn matmul(a: &Tensor, b: &Tensor) -> Result<Tensor, TensorError> {
        if a.dtype() != b.dtype() {
            return Err(err_dtype(
                format!(
                    "'tensor.matmul' requires matching tensor dtypes, found Tensor<{}> and Tensor<{}>.",
                    a.dtype_name(),
                    b.dtype_name()
                ),
                "Convert tensors to the same dtype explicitly before this operation.",
            ));
        }
        if a.rank() != 2 || b.rank() != 2 {
            return Err(err_matmul(format!(
                "'tensor.matmul' requires 2D tensors, found rank {} and rank {}.",
                a.rank(),
                b.rank()
            )));
        }
        let m = a.shape()[0];
        let k = a.shape()[1];
        let n = b.shape()[1];
        if b.shape()[0] != k {
            return Err(err_matmul(format!(
                "'tensor.matmul' inner dimensions do not match: {:?} and {:?}.",
                a.shape(),
                b.shape()
            )));
        }
        let dtype = a.dtype();
        let shape = [m as i64, n as i64];
        let meta = validate_shape(dtype, &shape)?;
        let reservation = Reservation::reserve(meta.byte_len)?;
        let data = match dtype {
            Dtype::I32 => {
                let av = a.data_i32().expect("dtype checked");
                let bv = b.data_i32().expect("dtype checked");
                let mut out = try_zeroed_i32(meta.numel)?;
                for i in 0..m {
                    for j in 0..n {
                        let mut acc: i32 = 0;
                        for p in 0..k {
                            let prod = av[i * k + p]
                                .checked_mul(bv[p * n + j])
                                .ok_or_else(|| err_overflow("matmul"))?;
                            acc = acc
                                .checked_add(prod)
                                .ok_or_else(|| err_overflow("matmul"))?;
                        }
                        out[i * n + j] = acc;
                    }
                }
                TensorData::I32(out)
            }
            Dtype::F32 => {
                let av = a.data_f32().expect("dtype checked");
                let bv = b.data_f32().expect("dtype checked");
                let mut out = try_zeroed_f32(meta.numel)?;
                for i in 0..m {
                    for j in 0..n {
                        let mut acc: f32 = 0.0;
                        for p in 0..k {
                            acc += av[i * k + p] * bv[p * n + j];
                        }
                        out[i * n + j] = acc;
                    }
                }
                TensorData::F32(out)
            }
            Dtype::F64 => {
                let av = a.data_f64().expect("dtype checked");
                let bv = b.data_f64().expect("dtype checked");
                let mut out = try_zeroed_f64(meta.numel)?;
                for i in 0..m {
                    for j in 0..n {
                        let mut acc: f64 = 0.0;
                        for p in 0..k {
                            acc += av[i * k + p] * bv[p * n + j];
                        }
                        out[i * n + j] = acc;
                    }
                }
                TensorData::F64(out)
            }
        };
        Ok(finish_tensor(dtype, meta, reservation, data))
    }

    pub fn reshape(src: &Tensor, shape: &[i64]) -> Result<Tensor, TensorError> {
        let dtype = src.dtype();
        let meta = validate_shape(dtype, shape)?;
        if meta.numel != src.numel() {
            return Err(err_reshape_or_index(
                format!(
                    "Cannot reshape tensor with {} elements into {:?} ({} elements).",
                    src.numel(),
                    shape,
                    meta.numel
                ),
                "Keep the total element count unchanged when reshaping.",
            ));
        }
        let reservation = Reservation::reserve(meta.byte_len)?;
        let data = match dtype {
            Dtype::I32 => {
                let mut v = try_zeroed_i32(meta.numel)?;
                v.copy_from_slice(src.data_i32().expect("dtype checked"));
                TensorData::I32(v)
            }
            Dtype::F32 => {
                let mut v = try_zeroed_f32(meta.numel)?;
                v.copy_from_slice(src.data_f32().expect("dtype checked"));
                TensorData::F32(v)
            }
            Dtype::F64 => {
                let mut v = try_zeroed_f64(meta.numel)?;
                v.copy_from_slice(src.data_f64().expect("dtype checked"));
                TensorData::F64(v)
            }
        };
        Ok(finish_tensor(dtype, meta, reservation, data))
    }

    pub fn sum(&self) -> Result<Scalar, TensorError> {
        match self.dtype() {
            Dtype::I32 => {
                let mut acc: i32 = 0;
                for &v in self.data_i32().expect("dtype checked") {
                    acc = acc.checked_add(v).ok_or_else(|| err_overflow("sum"))?;
                }
                Ok(Scalar::I32(acc))
            }
            Dtype::F32 => {
                let mut acc: f32 = 0.0;
                for &v in self.data_f32().expect("dtype checked") {
                    acc += v;
                }
                Ok(Scalar::F64(acc as f64))
            }
            Dtype::F64 => {
                let mut acc: f64 = 0.0;
                for &v in self.data_f64().expect("dtype checked") {
                    acc += v;
                }
                Ok(Scalar::F64(acc))
            }
        }
    }

    pub fn at(&self, indices: &[i64]) -> Result<Scalar, TensorError> {
        if indices.len() != self.rank() {
            return Err(err_reshape_or_index(
                format!(
                    "'tensor.at' expects {} indices for rank {}, found {}.",
                    self.rank(),
                    self.rank(),
                    indices.len()
                ),
                "Pass one index per tensor dimension.",
            ));
        }
        let mut offset: usize = 0;
        for (axis, (&idx, &dim)) in indices.iter().zip(self.shape().iter()).enumerate() {
            if idx < 0 || idx >= dim as i64 {
                return Err(err_reshape_or_index(
                    format!(
                        "Index {} is out of bounds for dimension {} of size {}.",
                        idx, axis, dim
                    ),
                    "Use zero-based indices within each dimension.",
                ));
            }
            offset += idx as usize * self.strides()[axis] as usize;
        }
        match self.dtype() {
            Dtype::I32 => Ok(Scalar::I32(self.data_i32().expect("dtype checked")[offset])),
            Dtype::F32 => Ok(Scalar::F64(
                self.data_f32().expect("dtype checked")[offset] as f64,
            )),
            Dtype::F64 => Ok(Scalar::F64(self.data_f64().expect("dtype checked")[offset])),
        }
    }

    /// Display in VEYXON `show` format: `Tensor(shape=[...], dtype=..., [...])`.
    pub fn display_text(&self) -> String {
        let shape: Vec<String> = self.shape().iter().map(|d| d.to_string()).collect();
        let mut out = format!(
            "Tensor(shape=[{}], dtype={}, [",
            shape.join(", "),
            self.dtype_name()
        );
        match &self.inner.data {
            TensorData::I32(v) => {
                for (i, n) in v.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    let _ = write!(out, "{}", n);
                }
            }
            TensorData::F32(v) => {
                for (i, n) in v.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&format_f32(*n));
                }
            }
            TensorData::F64(v) => {
                for (i, n) in v.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&format_f64(*n));
                }
            }
        }
        out.push_str("])");
        out
    }
}

impl std::fmt::Display for Tensor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.display_text())
    }
}

#[derive(Clone, Copy)]
enum FillValue {
    Zero,
    One,
}

#[derive(Clone, Copy)]
enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
}

fn format_f64(n: f64) -> String {
    if n.is_finite() && n.fract() == 0.0 {
        format!("{:.1}", n)
    } else {
        format!("{}", n)
    }
}

fn format_f32(n: f32) -> String {
    if n.is_finite() && n.fract() == 0.0 {
        format!("{:.1}", n)
    } else {
        format!("{}", n)
    }
}

/// Compile-time guard: M8.11 supports little-endian targets only.
#[cfg(target_endian = "big")]
compile_error!("veyxon-tensor requires a little-endian target in M8.11");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_overflow_reservation_reports_r031_without_touching_counters() {
        let before_bytes = live_bytes();
        let before_tensors = live_tensor_count();
        let err = try_zeroed_i32(usize::MAX / 4 + 1).unwrap_err();
        assert_eq!(err.code, "R031");
        assert_eq!(live_bytes(), before_bytes);
        assert_eq!(live_tensor_count(), before_tensors);

        let err = try_zeroed_f64(usize::MAX / 8 + 1).unwrap_err();
        assert_eq!(err.code, "R031");
        assert_eq!(live_bytes(), before_bytes);
        assert_eq!(live_tensor_count(), before_tensors);
    }

    #[test]
    fn reservation_drop_rolls_back_without_committing() {
        let before = live_bytes();
        {
            let reservation = Reservation::reserve(64).unwrap();
            assert_eq!(live_bytes(), before + 64);
            drop(reservation);
        }
        assert_eq!(live_bytes(), before);
        {
            let reservation = Reservation::reserve(32).unwrap();
            reservation.commit();
            LIVE_BYTES.fetch_sub(32, Ordering::AcqRel);
        }
        assert_eq!(live_bytes(), before);
    }
}
