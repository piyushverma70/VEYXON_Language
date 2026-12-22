//! Core native runtime memory primitives: immortal/ARC strings, ARC+COW boxes,
//! FFI panic containment, deterministic allocation tracking, and diagnostics.

use std::alloc::{alloc, dealloc, Layout};
use std::borrow::Cow;
use std::cell::UnsafeCell;
use std::io::{self, BufWriter, Stdout, Write};
use std::mem::ManuallyDrop;
use std::panic::{self, AssertUnwindSafe};
use std::process;
use std::ptr;
use std::slice;
use std::sync::atomic::{fence, AtomicUsize, Ordering};
use std::sync::Mutex;

pub const IMMORTAL_RC: usize = usize::MAX;

static STDOUT_BUF: Mutex<Option<BufWriter<Stdout>>> = Mutex::new(None);
static LIVE_ALLOCS: AtomicUsize = AtomicUsize::new(0);

#[no_mangle]
pub extern "C" fn veyxon_rt_live_allocs() -> usize {
    LIVE_ALLOCS.load(Ordering::Acquire)
}

#[inline]
pub fn record_alloc() {
    LIVE_ALLOCS.fetch_add(1, Ordering::Relaxed);
}

#[inline]
pub fn record_free() {
    LIVE_ALLOCS.fetch_sub(1, Ordering::Relaxed);
}

/// Contain any unexpected Rust unwind cleanly at the `extern "C"` boundary.
#[inline]
pub fn ffi_guard<R>(f: impl FnOnce() -> R) -> R {
    match panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(val) => val,
        Err(_) => fatal_runtime_error(
            "R010",
            "<native-runtime>",
            1,
            1,
            "Unexpected internal panic inside native runtime.",
            "Report this issue with a minimal reproducing .vy program.",
        ),
    }
}

pub fn write_f64_fmt<W: std::fmt::Write>(w: &mut W, n: f64) {
    if n.fract() == 0.0 {
        let _ = write!(w, "{:.1}", n);
    } else {
        let _ = write!(w, "{}", n);
    }
}

pub fn format_f64(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{:.1}", n)
    } else {
        n.to_string()
    }
}

pub fn write_i32_line_safe(val: i32) {
    if let Ok(mut guard) = STDOUT_BUF.lock() {
        let writer = guard.get_or_insert_with(|| BufWriter::new(io::stdout()));
        let _ = writeln!(writer, "{}", val);
    }
}

pub fn write_f64_line_safe(val: f64) {
    if let Ok(mut guard) = STDOUT_BUF.lock() {
        let writer = guard.get_or_insert_with(|| BufWriter::new(io::stdout()));
        if val.fract() == 0.0 {
            let _ = writeln!(writer, "{:.1}", val);
        } else {
            let _ = writeln!(writer, "{}", val);
        }
    }
}

pub fn format_runtime_error(
    code: &str,
    file: &str,
    line: u32,
    col: u32,
    message: &str,
    hint: &str,
) -> String {
    format!(
        "error[{}] at {}:{}:{}: {}\nhelp: {}\n",
        code, file, line, col, message, hint
    )
}

pub fn write_line_safe(line: &str) {
    if let Ok(mut guard) = STDOUT_BUF.lock() {
        let writer = guard.get_or_insert_with(|| BufWriter::new(io::stdout()));
        let _ = writer.write_all(line.as_bytes());
        let _ = writer.write_all(b"\n");
    }
}

pub fn flush_stdout_safe() {
    if let Ok(mut guard) = STDOUT_BUF.lock() {
        if let Some(writer) = guard.as_mut() {
            let _ = writer.flush();
        }
    }
}

pub fn init_stdout_buf() {
    if let Ok(mut guard) = STDOUT_BUF.lock() {
        let _ = guard.get_or_insert_with(|| BufWriter::new(io::stdout()));
    }
}

pub fn fatal_runtime_error(
    code: &str,
    file: &str,
    line: u32,
    col: u32,
    message: &str,
    hint: &str,
) -> ! {
    flush_stdout_safe();
    let formatted = format_runtime_error(code, file, line, col, message, hint);
    let _ = io::stderr().write_all(formatted.as_bytes());
    let _ = io::stderr().flush();
    process::exit(1)
}

/// # Safety
/// If `len > 0`, `ptr` must be non-null and valid for reads of `len` bytes.
pub unsafe fn bytes_from_raw<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if ptr.is_null() || len == 0 {
        &[]
    } else {
        // SAFETY: Caller upholds non-nullness and valid read range of `len` bytes.
        unsafe { slice::from_raw_parts(ptr, len) }
    }
}

/// # Safety
/// If `len > 0`, `ptr` must be valid for reads of `len` bytes.
pub unsafe fn str_from_raw<'a>(ptr: *const u8, len: usize) -> Cow<'a, str> {
    // SAFETY: Caller guarantees pointer validity per `bytes_from_raw`.
    let bytes = unsafe { bytes_from_raw(ptr, len) };
    String::from_utf8_lossy(bytes)
}

/// Uniform ARC string header (`rc == IMMORTAL_RC` for static `.rdata` literals).
#[repr(C)]
pub struct VeyxonStrObj {
    pub rc: AtomicUsize,
    pub len: usize,
    pub data: *const u8,
}

unsafe impl Sync for VeyxonStrObj {}

static EMPTY_STR_OBJ: VeyxonStrObj = VeyxonStrObj {
    rc: AtomicUsize::new(IMMORTAL_RC),
    len: 0,
    data: ptr::null(),
};

pub fn empty_str_ptr() -> *const VeyxonStrObj {
    &EMPTY_STR_OBJ as *const VeyxonStrObj
}

/// Report a runtime heap allocation failure as `R031` instead of aborting where a
/// fallible reservation/checked allocation path exists.
pub fn alloc_fatal() -> ! {
    fatal_runtime_error(
        "R031",
        "<native-runtime>",
        1,
        1,
        "Runtime memory allocation failed.",
        "Reduce program data size or free memory before retrying.",
    )
}

/// Try to reserve exact additional capacity in a `Vec` without aborting on
/// capacity overflow or allocator failure.
pub fn try_reserve_vec_exact<T>(vec: &mut Vec<T>, additional: usize) -> bool {
    vec.try_reserve_exact(additional).is_ok()
}

/// Fallible boxed allocation using the global allocator. Returns `None` on
/// allocation failure so callers can report a controlled runtime error.
pub fn try_alloc_box_value<T>(value: T) -> Option<*mut T> {
    let layout = Layout::new::<T>();
    if layout.size() == 0 {
        return Some(Box::into_raw(Box::new(value)));
    }
    // SAFETY: `layout` is valid and non-zero sized. `alloc` returns null on failure.
    let raw = unsafe { alloc(layout) } as *mut T;
    if raw.is_null() {
        return None;
    }
    // SAFETY: `raw` is non-null and properly aligned for `T`; `value` is moved in once.
    unsafe { raw.write(value) };
    Some(raw)
}

/// Boxed allocation that traps with `R031` on failure (small object/header helper).
pub fn alloc_box_value<T>(value: T) -> *mut T {
    match try_alloc_box_value(value) {
        Some(ptr) => ptr,
        None => alloc_fatal(),
    }
}

/// Allocate an owned heap string from exact UTF-8 bytes (empty strings reuse immortal singleton).
pub fn alloc_heap_str_bytes(bytes: &[u8]) -> *const VeyxonStrObj {
    if bytes.is_empty() {
        return empty_str_ptr();
    }
    let len = bytes.len();
    let layout = match Layout::array::<u8>(len) {
        Ok(l) => l,
        Err(_) => alloc_fatal(),
    };
    // SAFETY: `layout` has positive size and alignment 1. `alloc` returns null on failure.
    let data = unsafe { alloc(layout) };
    if data.is_null() {
        alloc_fatal();
    }
    // SAFETY: `data` is valid for `len` writable bytes and does not overlap `bytes`.
    unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), data, len) };
    let obj = match try_alloc_box_value(VeyxonStrObj {
        rc: AtomicUsize::new(1),
        len,
        data: data as *const u8,
    }) {
        Some(obj) => obj,
        None => {
            // SAFETY: `data` was just allocated with `layout` and has not escaped.
            unsafe { dealloc(data, layout) };
            alloc_fatal()
        }
    };
    record_alloc();
    obj as *const VeyxonStrObj
}

/// Allocate an owned heap string with initial refcount 1 (empty strings reuse immortal singleton).
pub fn alloc_heap_str(s: String) -> *const VeyxonStrObj {
    alloc_heap_str_bytes(s.as_bytes())
}

/// # Safety
/// `p` must be null or point to a valid static or live heap `VeyxonStrObj`.
pub unsafe fn retain_str_ptr(p: *const VeyxonStrObj) {
    if p.is_null() {
        return;
    }
    // SAFETY: Caller guarantees `p` points to a valid `VeyxonStrObj`.
    let rc = unsafe { &(*p).rc };
    if rc.load(Ordering::Relaxed) == IMMORTAL_RC {
        return;
    }
    rc.fetch_add(1, Ordering::Relaxed);
}

/// # Safety
/// `p` must be null or point to a live `VeyxonStrObj` with strong refcount >= 1 (or immortal).
pub unsafe fn release_str_ptr(p: *const VeyxonStrObj) {
    if p.is_null() {
        return;
    }
    // SAFETY: Caller transfers one owned reference to a valid `VeyxonStrObj`.
    let obj = unsafe { &*p };
    if obj.rc.load(Ordering::Relaxed) == IMMORTAL_RC {
        return;
    }
    if obj.rc.fetch_sub(1, Ordering::Release) == 1 {
        fence(Ordering::Acquire);
        // SAFETY: Strong refcount just dropped to 0, so we hold unique ownership.
        let owned = unsafe { Box::from_raw(p as *mut VeyxonStrObj) };
        if !owned.data.is_null() && owned.len > 0 {
            // SAFETY: Allocated from `String::into_bytes().into_boxed_slice()` with `owned.len`.
            let slice_ptr = ptr::slice_from_raw_parts_mut(owned.data as *mut u8, owned.len);
            let _ = unsafe { Box::from_raw(slice_ptr) };
        }
        record_free();
    }
}

/// # Safety
/// `p` must be null or point to a valid live `VeyxonStrObj` with valid UTF-8 bytes.
pub unsafe fn str_ref<'a>(p: *const VeyxonStrObj) -> Cow<'a, str> {
    if p.is_null() {
        return Cow::Borrowed("");
    }
    // SAFETY: Caller guarantees valid live `VeyxonStrObj`.
    let obj = unsafe { &*p };
    // SAFETY: Valid UTF-8 payload slice of length `obj.len`.
    unsafe { str_from_raw(obj.data, obj.len) }
}

/// Safe RAII wrapper around `*const VeyxonStrObj` for internal Rust collections.
#[derive(Debug)]
pub struct StrHandle(*const VeyxonStrObj);

impl StrHandle {
    /// # Safety
    /// `p` must be a valid live `VeyxonStrObj` pointer whose refcount will be incremented.
    pub unsafe fn from_borrowed(p: *const VeyxonStrObj) -> Self {
        // SAFETY: Caller guarantees `p` is valid; retain increments strong count.
        unsafe { retain_str_ptr(p) };
        Self(if p.is_null() { empty_str_ptr() } else { p })
    }

    pub fn from_owned_string(s: String) -> Self {
        Self::from_str(&s)
    }

    pub fn from_str(s: &str) -> Self {
        Self(alloc_heap_str_bytes(s.as_bytes()))
    }

    pub fn into_raw(self) -> *const VeyxonStrObj {
        let md = ManuallyDrop::new(self);
        md.0
    }

    pub fn as_str(&self) -> Cow<'_, str> {
        // SAFETY: `StrHandle` owns a strong reference while alive.
        unsafe { str_ref(self.0) }
    }
}

impl Clone for StrHandle {
    fn clone(&self) -> Self {
        // SAFETY: `self.0` is live for `&self`.
        unsafe { retain_str_ptr(self.0) };
        Self(self.0)
    }
}

impl Drop for StrHandle {
    fn drop(&mut self) {
        // SAFETY: Releases this handle's owned reference.
        unsafe { release_str_ptr(self.0) };
    }
}

impl PartialEq for StrHandle {
    fn eq(&self, other: &Self) -> bool {
        self.as_str().as_bytes() == other.as_str().as_bytes()
    }
}

impl Eq for StrHandle {}

/// Generic Atomic-Reference-Counted Copy-on-Write container for heap collections.
pub struct ArcBox<T> {
    pub rc: AtomicUsize,
    pub data: UnsafeCell<T>,
}

impl<T> ArcBox<T> {
    pub fn into_raw(val: T) -> *mut Self {
        let ptr = alloc_box_value(Self {
            rc: AtomicUsize::new(1),
            data: UnsafeCell::new(val),
        });
        record_alloc();
        ptr
    }

    /// # Safety
    /// `p` must be null or point to a live `ArcBox<T>`.
    pub unsafe fn retain(p: *const Self) {
        if !p.is_null() {
            // SAFETY: Caller guarantees live `ArcBox`.
            unsafe { (*p).rc.fetch_add(1, Ordering::Relaxed) };
        }
    }

    /// # Safety
    /// `p` must be null or point to a live `ArcBox<T>` whose strong refcount >= 1.
    pub unsafe fn release(p: *mut Self) {
        if p.is_null() {
            return;
        }
        // SAFETY: Caller transfers one strong reference.
        if unsafe { (*p).rc.fetch_sub(1, Ordering::Release) } == 1 {
            fence(Ordering::Acquire);
            // SAFETY: Strong refcount just dropped to 0.
            drop(unsafe { Box::from_raw(p) });
            record_free();
        }
    }

    /// Copy-on-Write helper: mutates `*slot` in place when `rc == 1`, or detaches into a
    /// fresh unique clone before mutating when `rc > 1`.
    ///
    /// # Safety
    /// `slot` must point to a valid mutable slot holding a non-null live `ArcBox<T>`,
    /// with no aliasing `&mut` / `&` references into `(*slot).data` during this call.
    pub unsafe fn ensure_unique<'a>(slot: &'a mut *mut Self) -> &'a mut T
    where
        T: Clone,
    {
        let cur = *slot;
        // SAFETY: Caller guarantees `*slot` points to a live `ArcBox`.
        if unsafe { (*cur).rc.load(Ordering::Acquire) } > 1 {
            // SAFETY: Shared read only; cloned to create isolated `rc == 1` instance.
            let cloned = unsafe { (&*(*cur).data.get()).clone() };
            let fresh = Self::into_raw(cloned);
            // SAFETY: Relinquish this slot's reference to `cur`.
            unsafe { Self::release(cur) };
            *slot = fresh;
        }
        // SAFETY: `rc == 1` and exclusive mutable access guaranteed sequentially.
        unsafe { &mut *(*(*slot)).data.get() }
    }

    /// # Safety
    /// `p` must point to a live `ArcBox<T>` with no concurrent mutable access.
    pub unsafe fn borrow<'a>(p: *const Self) -> &'a T {
        // SAFETY: Caller guarantees live `ArcBox` and no aliasing mutable borrow.
        unsafe { &*(*p).data.get() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_overflow_is_reported_without_touching_counters() {
        let before = veyxon_rt_live_allocs();
        let mut v: Vec<u8> = Vec::new();
        assert!(!try_reserve_vec_exact(&mut v, usize::MAX));
        assert_eq!(v.capacity(), 0);
        assert_eq!(veyxon_rt_live_allocs(), before);

        let mut handles: Vec<u64> = Vec::new();
        assert!(!try_reserve_vec_exact(&mut handles, usize::MAX / 8));
        assert_eq!(handles.capacity(), 0);
        assert_eq!(veyxon_rt_live_allocs(), before);
    }
}
