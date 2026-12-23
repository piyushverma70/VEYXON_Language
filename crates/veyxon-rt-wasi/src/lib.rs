//! Lightweight WASI 0.2 (`wasm32-wasip2`) C-ABI runtime for VEYXON.
//!
//! Provides WASI-compatible stdout/stderr formatting, clocks, UTF-8 case conversion,
//! collection formatting (`show_list` / `show_map`), and diagnostic traps matching
//! `veyxon-runtime` / `veyxon-backend-wasm` semantics with zero external dependencies.

use std::alloc::{alloc, dealloc, Layout};
use std::io::{self, Write};
use std::panic::{self, AssertUnwindSafe};
use std::slice;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

mod tensor;

static LIVE_ALLOCS: AtomicI32 = AtomicI32::new(0);
static ALLOC_COUNT: AtomicI32 = AtomicI32::new(0);

const ALLOC_HDR_MAGIC: u32 = 0x5659_524E; // "VYRN"

pub(crate) fn wasi_guard<R>(f: impl FnOnce() -> R) -> R {
    match panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(value) => value,
        Err(_) => trap_wasi(10, "Unexpected internal panic inside WASI runtime."),
    }
}

fn try_push_str(out: &mut String, text: &str) -> bool {
    if out.len().checked_add(text.len()).is_none() {
        return false;
    }
    if out.try_reserve(text.len()).is_err() {
        return false;
    }
    out.push_str(text);
    true
}

fn push_str_or_trap(out: &mut String, text: &str) {
    if !try_push_str(out, text) {
        trap_wasi(31, "WASI string formatting allocation failed.");
    }
}

fn try_case_map(text: &str, upper: bool) -> Option<String> {
    let mut cap: usize = 0;
    if upper {
        for ch in text.chars() {
            for mapped in ch.to_uppercase() {
                cap = cap.checked_add(mapped.len_utf8())?;
            }
        }
    } else {
        for ch in text.chars() {
            for mapped in ch.to_lowercase() {
                cap = cap.checked_add(mapped.len_utf8())?;
            }
        }
    }
    let mut out = String::new();
    out.try_reserve_exact(cap).ok()?;
    for ch in text.chars() {
        if upper {
            out.extend(ch.to_uppercase());
        } else {
            out.extend(ch.to_lowercase());
        }
    }
    Some(out)
}

/// Anchor symbol referenced by the generated WASI component entry shim so `rustc`
/// always links `veyxon_rt_wasi` into the final component. Also configures the
/// tensor aggregate budget from `VEYXON_TENSOR_BUDGET_BYTES` when host-granted.
pub fn veyxon_wasi_init() {
    if let Err(err) = veyxon_tensor::configure_budget_from_env() {
        trap_wasi(31, &format!("{} (help: {})", err.message, err.hint));
    }
}

#[no_mangle]
pub extern "C" fn veyxon_wasi_live_allocs() -> i32 {
    LIVE_ALLOCS.load(Ordering::Relaxed)
}

#[no_mangle]
pub extern "C" fn veyxon_wasi_alloc_count() -> i32 {
    ALLOC_COUNT.load(Ordering::Relaxed)
}

/// Allocate an 8-byte-aligned block via Rust's WASI allocator with an 8-byte header `(size, magic)`.
#[no_mangle]
pub extern "C" fn veyxon_wasi_alloc(req: i32) -> *mut u8 {
    if req < 0 {
        eprintln!("error[R005]: Negative allocation size in WASI runtime.");
        std::process::exit(1);
    }
    let payload = (req as usize).max(8);
    let total = match payload.checked_add(8) {
        Some(t) => t,
        None => {
            eprintln!("error[R005]: WASI allocation size overflow.");
            std::process::exit(1);
        }
    };
    let layout = match Layout::from_size_align(total, 8) {
        Ok(l) => l,
        Err(_) => {
            eprintln!("error[R005]: Invalid WASI allocation layout.");
            std::process::exit(1);
        }
    };
    // SAFETY: `total >= 16` and `align == 8` is a valid non-zero layout.
    let raw = unsafe { alloc(layout) };
    if raw.is_null() {
        eprintln!("error[R005]: WASI linear memory exhausted.");
        std::process::exit(1);
    }
    // SAFETY: `raw` has at least 16 bytes; header sits in `[0..8]`.
    unsafe {
        (raw as *mut u32).write(payload as u32);
        (raw.add(4) as *mut u32).write(ALLOC_HDR_MAGIC);
    }
    LIVE_ALLOCS.fetch_add(1, Ordering::Relaxed);
    ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
    // SAFETY: Payload begins immediately after the 8-byte header.
    unsafe { raw.add(8) }
}

/// Free a block previously returned by `veyxon_wasi_alloc`.
///
/// # Safety
///
/// `ptr` must be either null or a non-freed pointer previously returned by `veyxon_wasi_alloc`.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_free(ptr: *mut u8) {
    if ptr.is_null() {
        return;
    }
    // SAFETY: Valid blocks from `veyxon_wasi_alloc` have an 8-byte header at `ptr - 8`.
    let raw = unsafe { ptr.sub(8) };
    let (payload, magic) = unsafe {
        (
            (raw as *const u32).read() as usize,
            (raw.add(4) as *const u32).read(),
        )
    };
    if magic != ALLOC_HDR_MAGIC || payload < 8 {
        eprintln!("error[R010]: Invalid or double free in WASI heap.");
        std::process::exit(1);
    }
    // Clear magic before deallocating to catch double-frees.
    unsafe {
        (raw.add(4) as *mut u32).write(0);
    }
    let total = match payload.checked_add(8) {
        Some(t) => t,
        None => {
            eprintln!("error[R010]: Corrupt WASI allocation header size.");
            std::process::exit(1);
        }
    };
    let layout = Layout::from_size_align(total, 8).unwrap_or_else(|_| std::process::abort());
    // SAFETY: Matches exact `Layout` used in `veyxon_wasi_alloc`.
    unsafe { dealloc(raw, layout) };
    LIVE_ALLOCS.fetch_sub(1, Ordering::Relaxed);
}

/// Format an `f64` using VEYXON's canonical display rules (`-0.0`, `42.0` for whole numbers).
pub fn format_f64(n: f64) -> String {
    if n == 0.0 && n.is_sign_negative() {
        return "-0.0".to_string();
    }
    if n.is_finite() && n.fract() == 0.0 {
        format!("{:.1}", n)
    } else {
        format!("{}", n)
    }
}

pub fn format_f32(n: f32) -> String {
    if n == 0.0 && n.is_sign_negative() {
        return "-0.0".to_string();
    }
    if n.is_finite() && n.fract() == 0.0 {
        format!("{:.1}", n)
    } else {
        format!("{}", n)
    }
}

/// Entrypoint runner for the generated WASI component `main()`.
///
/// # Safety
///
/// `entry` must be safe to call at this point (e.g. compiled VEYXON `vy_main`).
pub unsafe fn run(entry: unsafe extern "C" fn()) {
    // SAFETY: Caller guarantees `entry` is safe to invoke.
    unsafe { entry() };
    if let Err(e) = io::stdout().flush() {
        eprintln!("error[R001]: Failed to flush WASI stdout: {}", e);
        std::process::exit(1);
    }
}

unsafe fn read_utf8_bytes<'a>(ptr: *const u8, len: i32) -> &'a [u8] {
    if ptr.is_null() || len <= 0 {
        return &[];
    }
    // SAFETY: Caller passes a valid linear-memory pointer and non-negative byte length.
    unsafe { slice::from_raw_parts(ptr, len as usize) }
}

fn write_line(s: &str) {
    write_line_inner(s);
}

pub(crate) fn write_line_tensor(s: &str) {
    write_line_inner(s);
}

fn write_line_inner(s: &str) {
    let mut out = io::stdout().lock();
    if let Err(e) = writeln!(out, "{}", s) {
        eprintln!("error[R001]: Failed to write WASI stdout: {}", e);
        std::process::exit(1);
    }
}

#[no_mangle]
pub extern "C" fn veyxon_host_show_i32(val: i32) {
    wasi_guard(|| write_line(&val.to_string()));
}

#[no_mangle]
pub extern "C" fn veyxon_host_show_i64(val: i64) {
    wasi_guard(|| write_line(&val.to_string()));
}

#[no_mangle]
pub extern "C" fn veyxon_host_show_f32(val: f32) {
    wasi_guard(|| write_line(&format_f32(val)));
}

#[no_mangle]
pub extern "C" fn veyxon_host_show_f64(val: f64) {
    wasi_guard(|| write_line(&format_f64(val)));
}

#[no_mangle]
pub extern "C" fn veyxon_host_show_bool(val: i32) {
    wasi_guard(|| write_line(if val != 0 { "true" } else { "false" }));
}

/// Print a UTF-8 string to WASI stdout.
///
/// # Safety
///
/// If `len > 0`, `ptr` must point to at least `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_host_show_str(ptr: *const u8, len: i32) {
    wasi_guard(|| {
        // SAFETY: `ptr` and `len` originate from VEYXON string objects in linear memory.
        let bytes = unsafe { read_utf8_bytes(ptr, len) };
        let text = String::from_utf8_lossy(bytes);
        write_line(&text);
    });
}

unsafe fn write_fmt_buf(dst: *mut u8, cap: i32, text: &str) -> i32 {
    let src = text.as_bytes();
    if dst.is_null() || cap < 0 || src.len() > cap as usize {
        eprintln!("error[R005]: Formatted string exceeds WASI scratch buffer.");
        std::process::exit(1);
    }
    // SAFETY: `dst` has at least `cap >= src.len()` writable bytes and does not overlap `src`.
    unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), dst, src.len()) };
    src.len() as i32
}

/// Format an `i32` into `dst` (up to `cap` bytes), returning byte count written.
///
/// # Safety
///
/// `dst` must be writable for at least `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_host_fmt_i32(val: i32, dst: *mut u8, cap: i32) -> i32 {
    wasi_guard(|| {
        let s = val.to_string();
        // SAFETY: `dst` and `cap` are validated in `write_fmt_buf`.
        unsafe { write_fmt_buf(dst, cap, &s) }
    })
}

/// Format an `i64` into `dst` (up to `cap` bytes), returning byte count written.
///
/// # Safety
///
/// `dst` must be writable for at least `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_host_fmt_i64(val: i64, dst: *mut u8, cap: i32) -> i32 {
    wasi_guard(|| {
        let s = val.to_string();
        // SAFETY: `dst` and `cap` are validated in `write_fmt_buf`.
        unsafe { write_fmt_buf(dst, cap, &s) }
    })
}

/// Format an `f32` into `dst` (up to `cap` bytes), returning byte count written.
///
/// # Safety
///
/// `dst` must be writable for at least `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_host_fmt_f32(val: f32, dst: *mut u8, cap: i32) -> i32 {
    wasi_guard(|| {
        let s = format_f32(val);
        // SAFETY: `dst` and `cap` are validated in `write_fmt_buf`.
        unsafe { write_fmt_buf(dst, cap, &s) }
    })
}

/// Format an `f64` into `dst` (up to `cap` bytes), returning byte count written.
///
/// # Safety
///
/// `dst` must be writable for at least `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_host_fmt_f64(val: f64, dst: *mut u8, cap: i32) -> i32 {
    wasi_guard(|| {
        let s = format_f64(val);
        // SAFETY: `dst` and `cap` are validated in `write_fmt_buf`.
        unsafe { write_fmt_buf(dst, cap, &s) }
    })
}

#[no_mangle]
pub extern "C" fn veyxon_host_fmod(a: f64, b: f64) -> f64 {
    a % b
}

#[no_mangle]
pub extern "C" fn veyxon_host_pow(a: f64, b: f64) -> f64 {
    a.powf(b)
}

#[no_mangle]
pub extern "C" fn veyxon_host_time_now() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(_) => 0.0,
    }
}

/// Type alias for VEYXON's `@vy_alloc_str(i32) -> ptr` callback.
pub type AllocStrFn = unsafe extern "C" fn(i32) -> *mut u8;

unsafe fn alloc_write_str(converted: &str, alloc_str: AllocStrFn) -> *mut u8 {
    let out_bytes = converted.as_bytes();
    let out_len = i32::try_from(out_bytes.len()).unwrap_or_else(|_| {
        eprintln!("error[R005]: Transformed string length exceeds i32 range.");
        std::process::exit(1);
    });
    // SAFETY: `alloc_str` returns a `%VeyxonWasmStr` object with `8 + out_len` writable bytes.
    let obj = unsafe { alloc_str(out_len) };
    if !out_bytes.is_empty() && !obj.is_null() {
        // SAFETY: Data payload begins at `obj + 8` and holds `out_len` writable bytes.
        unsafe { std::ptr::copy_nonoverlapping(out_bytes.as_ptr(), obj.add(8), out_bytes.len()) };
    }
    obj
}

unsafe fn transform_case(ptr: *const u8, len: i32, upper: bool, alloc_str: AllocStrFn) -> *mut u8 {
    // SAFETY: `ptr` and `len` come from a valid VEYXON `%VeyxonWasmStr` payload.
    let bytes = unsafe { read_utf8_bytes(ptr, len) };
    let input = String::from_utf8_lossy(bytes);
    let converted = match try_case_map(&input, upper) {
        Some(text) => text,
        None => trap_wasi(31, "WASI string case-conversion allocation failed."),
    };
    // SAFETY: `alloc_str` contract is upheld by the caller.
    unsafe { alloc_write_str(&converted, alloc_str) }
}

unsafe fn read_input_str<'a>(ptr: *const u8, len: i32) -> std::borrow::Cow<'a, str> {
    // SAFETY: `ptr` and `len` come from a valid VEYXON `%VeyxonWasmStr` payload.
    let bytes = unsafe { read_utf8_bytes(ptr, len) };
    String::from_utf8_lossy(bytes)
}

/// Convert a UTF-8 string to uppercase using `alloc_str`.
///
/// # Safety
///
/// `ptr`/`len` must be a valid byte slice and `alloc_str` must return a valid `%VeyxonWasmStr` object.
#[no_mangle]
pub unsafe extern "C" fn veyxon_host_str_upper_alloc(
    ptr: *const u8,
    len: i32,
    alloc_str: AllocStrFn,
) -> *mut u8 {
    wasi_guard(|| {
        // SAFETY: Delegated pointer/length & allocator contract checked in `transform_case`.
        unsafe { transform_case(ptr, len, true, alloc_str) }
    })
}

/// Convert a UTF-8 string to lowercase using `alloc_str`.
///
/// # Safety
///
/// `ptr`/`len` must be a valid byte slice and `alloc_str` must return a valid `%VeyxonWasmStr` object.
#[no_mangle]
pub unsafe extern "C" fn veyxon_host_str_lower_alloc(
    ptr: *const u8,
    len: i32,
    alloc_str: AllocStrFn,
) -> *mut u8 {
    wasi_guard(|| {
        // SAFETY: Delegated pointer/length & allocator contract checked in `transform_case`.
        unsafe { transform_case(ptr, len, false, alloc_str) }
    })
}

/// Trim Unicode whitespace from both ends using `alloc_str`.
///
/// # Safety
///
/// `ptr`/`len` must be a valid byte slice and `alloc_str` must return a valid `%VeyxonWasmStr` object.
#[no_mangle]
pub unsafe extern "C" fn veyxon_host_str_trim_alloc(
    ptr: *const u8,
    len: i32,
    alloc_str: AllocStrFn,
) -> *mut u8 {
    wasi_guard(|| {
        // SAFETY: Delegated pointer/length & allocator contract.
        let input = unsafe { read_input_str(ptr, len) };
        // SAFETY: `alloc_str` contract is upheld by the caller.
        unsafe { alloc_write_str(input.trim(), alloc_str) }
    })
}

/// Reverse a UTF-8 string by Unicode scalar value using `alloc_str`.
///
/// # Safety
///
/// `ptr`/`len` must be a valid byte slice and `alloc_str` must return a valid `%VeyxonWasmStr` object.
#[no_mangle]
pub unsafe extern "C" fn veyxon_host_str_reverse_alloc(
    ptr: *const u8,
    len: i32,
    alloc_str: AllocStrFn,
) -> *mut u8 {
    wasi_guard(|| {
        // SAFETY: Delegated pointer/length & allocator contract.
        let input = unsafe { read_input_str(ptr, len) };
        let mut out = String::new();
        if out.try_reserve_exact(input.len()).is_err() {
            trap_wasi(31, "WASI string reverse allocation failed.");
        }
        out.extend(input.chars().rev());
        // SAFETY: `alloc_str` contract is upheld by the caller.
        unsafe { alloc_write_str(&out, alloc_str) }
    })
}

/// Replace every non-overlapping occurrence of `from` with `to` using
/// `alloc_str`. An empty `from` leaves the original string unchanged.
///
/// # Safety
///
/// Each pointer/length pair must be a valid byte slice and `alloc_str` must
/// return a valid `%VeyxonWasmStr` object.
#[no_mangle]
pub unsafe extern "C" fn veyxon_host_str_replace_alloc(
    ptr: *const u8,
    len: i32,
    from_ptr: *const u8,
    from_len: i32,
    to_ptr: *const u8,
    to_len: i32,
    alloc_str: AllocStrFn,
) -> *mut u8 {
    wasi_guard(|| {
        // SAFETY: Delegated pointer/length & allocator contract.
        let input = unsafe { read_input_str(ptr, len) };
        // SAFETY: Delegated pointer/length & allocator contract.
        let from = unsafe { read_input_str(from_ptr, from_len) };
        // SAFETY: Delegated pointer/length & allocator contract.
        let to = unsafe { read_input_str(to_ptr, to_len) };
        if from.is_empty() {
            // SAFETY: `alloc_str` contract is upheld by the caller.
            return unsafe { alloc_write_str(&input, alloc_str) };
        }
        let mut out = String::new();
        let mut last = 0;
        for (idx, matched) in input.match_indices(from.as_ref()) {
            if !try_push_str(&mut out, &input[last..idx]) || !try_push_str(&mut out, &to) {
                trap_wasi(31, "WASI string replace allocation failed.");
            }
            last = idx + matched.len();
        }
        if !try_push_str(&mut out, &input[last..]) {
            trap_wasi(31, "WASI string replace allocation failed.");
        }
        // SAFETY: `alloc_str` contract is upheld by the caller.
        unsafe { alloc_write_str(&out, alloc_str) }
    })
}

unsafe fn format_list_elem(data: *const u8, idx: usize, elem_kind: i32) -> String {
    if elem_kind >= 100 {
        // Nested list element: 32-bit pointer to inner list header.
        let p = unsafe { data.add(idx * 4) as *const u32 };
        let list_addr = unsafe { p.read_unaligned() } as usize;
        let (len, inner_data) = unsafe { list_len_and_data(list_addr as *const u8) };
        let mut out = String::from("[");
        for i in 0..len {
            if i > 0 {
                out.push_str(", ");
            }
            out.push_str(&unsafe { format_list_elem(inner_data, i, elem_kind - 100) });
        }
        out.push(']');
        return out;
    }
    match elem_kind {
        0 => {
            // i32 (4 bytes)
            let p = unsafe { data.add(idx * 4) as *const i32 };
            let v = unsafe { p.read_unaligned() };
            v.to_string()
        }
        1 => {
            // f64 (8 bytes)
            let p = unsafe { data.add(idx * 8) as *const f64 };
            let v = unsafe { p.read_unaligned() };
            format_f64(v)
        }
        2 => {
            // String ptr (32-bit wasm32 pointer -> usize; works on 64-bit host tests via pointer-sized read? No, wasm32 is 4 bytes!)
            let p = unsafe { data.add(idx * 4) as *const u32 };
            let str_addr = unsafe { p.read_unaligned() } as usize;
            let str_ptr = str_addr as *const u8;
            if str_ptr.is_null() {
                "\"\"".to_string()
            } else {
                let len_ptr = unsafe { str_ptr.add(4) as *const i32 };
                let slen = unsafe { len_ptr.read_unaligned() };
                let sbytes = unsafe { read_utf8_bytes(str_ptr.add(8), slen) };
                format!("{:?}", String::from_utf8_lossy(sbytes))
            }
        }
        4 => {
            // i64 (8 bytes)
            let p = unsafe { data.add(idx * 8) as *const i64 };
            let v = unsafe { p.read_unaligned() };
            v.to_string()
        }
        5 => {
            // f32 (4 bytes)
            let p = unsafe { data.add(idx * 4) as *const f32 };
            let v = unsafe { p.read_unaligned() };
            format_f32(v)
        }
        _ => {
            // Bool (1 byte)
            let b = unsafe { *data.add(idx) };
            if b != 0 {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
    }
}

pub(crate) unsafe fn list_len_and_data(list_ptr: *const u8) -> (usize, *const u8) {
    if list_ptr.is_null() {
        return (0, std::ptr::null());
    }
    // `%VeyxonWasmList = { i32 rc, i32 len, i32 cap, ptr data }` on wasm32 (4-byte ptr at +12).
    let len = unsafe { (list_ptr.add(4) as *const i32).read_unaligned() }.max(0) as usize;
    let data_addr = unsafe { (list_ptr.add(12) as *const u32).read_unaligned() } as usize;
    (len, data_addr as *const u8)
}

/// Print a `%VeyxonWasmList` to stdout.
///
/// # Safety
///
/// `list_ptr` must be null or point to a valid `%VeyxonWasmList` header and backing array.
#[no_mangle]
pub unsafe extern "C" fn veyxon_host_show_list(list_ptr: *const u8, elem_kind: i32) {
    wasi_guard(|| {
        // SAFETY: `list_ptr` points to a valid `%VeyxonWasmList`.
        let (len, data) = unsafe { list_len_and_data(list_ptr) };
        let mut out = String::from("[");
        for i in 0..len {
            if i > 0 {
                push_str_or_trap(&mut out, ", ");
            }
            // SAFETY: `i < len` and `data` holds `len` elements of `elem_kind`.
            let elem = unsafe { format_list_elem(data, i, elem_kind) };
            push_str_or_trap(&mut out, &elem);
        }
        push_str_or_trap(&mut out, "]");
        write_line(&out);
    });
}

/// Print a `%VeyxonWasmMap` (represented as parallel sorted key/value lists) to stdout.
///
/// # Safety
///
/// `keys_ptr` and `vals_ptr` must be null or point to valid `%VeyxonWasmList` objects.
#[no_mangle]
pub unsafe extern "C" fn veyxon_host_show_map(
    keys_ptr: *const u8,
    vals_ptr: *const u8,
    key_kind: i32,
    val_kind: i32,
) {
    wasi_guard(|| {
        // SAFETY: `keys_ptr` and `vals_ptr` point to parallel sorted `%VeyxonWasmList`s.
        let (klen, kdata) = unsafe { list_len_and_data(keys_ptr) };
        let (vlen, vdata) = unsafe { list_len_and_data(vals_ptr) };
        let len = klen.min(vlen);
        let mut out = String::from("{");
        for i in 0..len {
            if i > 0 {
                push_str_or_trap(&mut out, ", ");
            }
            let k = unsafe { format_list_elem(kdata, i, key_kind) };
            let v = unsafe { format_list_elem(vdata, i, val_kind) };
            push_str_or_trap(&mut out, &k);
            push_str_or_trap(&mut out, ": ");
            push_str_or_trap(&mut out, &v);
        }
        push_str_or_trap(&mut out, "}");
        write_line(&out);
    });
}

/// Emit a VEYXON runtime diagnostic trap (`error[RXXX]`) and terminate with exit code 1.
///
/// # Safety
///
/// `file_ptr`/`file_len` and `msg_ptr`/`msg_len` must be valid readable UTF-8 byte slices when non-null.
#[no_mangle]
pub unsafe extern "C" fn veyxon_host_trap(
    code: i32,
    file_ptr: *const u8,
    file_len: i32,
    line: i32,
    col: i32,
    msg_ptr: *const u8,
    msg_len: i32,
) -> ! {
    // SAFETY: File and message slices originate from VEYXON constant strings.
    let file_bytes = unsafe { read_utf8_bytes(file_ptr, file_len) };
    let msg_bytes = unsafe { read_utf8_bytes(msg_ptr, msg_len) };
    let file = if file_bytes.is_empty() {
        "<wasi>"
    } else {
        std::str::from_utf8(file_bytes).unwrap_or("<wasi>")
    };
    let msg = if msg_bytes.is_empty() {
        "Runtime trap."
    } else {
        std::str::from_utf8(msg_bytes).unwrap_or("Runtime trap.")
    };
    eprintln!(
        "error[R{:03}] at {}:{}:{}: {}",
        code.max(0),
        file,
        line,
        col,
        msg
    );
    let _ = io::stdout().flush();
    std::process::exit(1);
}

fn trap_wasi(code: i32, msg: &str) -> ! {
    eprintln!("error[R{:03}]: {}", code.max(0), msg);
    let _ = io::stdout().flush();
    std::process::exit(1);
}

unsafe fn validate_utf8_arg<'a>(ptr: *const u8, len: i32, op: &str, kind: &str) -> &'a str {
    // SAFETY: Caller passes a valid linear-memory pointer and non-negative byte length.
    let bytes = unsafe { read_utf8_bytes(ptr, len) };
    let Ok(s) = std::str::from_utf8(bytes) else {
        trap_wasi(21, &format!("Invalid UTF-8 {} in '{}'.", kind, op));
    };
    if s.is_empty() || s.contains('\0') {
        trap_wasi(21, &format!("Invalid or empty {} in '{}'.", kind, op));
    }
    s
}

pub(crate) unsafe fn alloc_text_obj(text: &str, alloc_str: AllocStrFn) -> *mut u8 {
    let bytes = text.as_bytes();
    let out_len = i32::try_from(bytes.len())
        .unwrap_or_else(|_| trap_wasi(5, "String length exceeds i32 range in WASI runtime."));
    // SAFETY: `alloc_str` returns a `%VeyxonWasmStr` object with `8 + out_len` writable bytes.
    let obj = unsafe { alloc_str(out_len) };
    if !bytes.is_empty() && !obj.is_null() {
        // SAFETY: Data payload begins at `obj + 8` and holds `out_len` writable bytes.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), obj.add(8), bytes.len()) };
    }
    obj
}

fn trap_fs_error(err: &io::Error, op: &str, path: &str) -> ! {
    match err.kind() {
        io::ErrorKind::PermissionDenied => trap_wasi(
            21,
            &format!(
                "Permission denied in '{}' for '{}' (grant capability with --dir).",
                op, path
            ),
        ),
        io::ErrorKind::NotFound => trap_wasi(
            22,
            &format!(
                "Path '{}' not found or not accessible in '{}' (grant capability with --dir).",
                path, op
            ),
        ),
        _ => trap_wasi(
            22,
            &format!("Filesystem error in '{}' for '{}': {}.", op, path, err),
        ),
    }
}

/// Read a UTF-8 text file within a preopened WASI directory.
///
/// # Safety
///
/// `path_ptr`/`path_len` must be a valid UTF-8 byte slice and `alloc_str` must return a valid `%VeyxonWasmStr`.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_fs_read_text(
    path_ptr: *const u8,
    path_len: i32,
    alloc_str: AllocStrFn,
) -> *mut u8 {
    wasi_guard(|| {
        // SAFETY: `path_ptr`/`path_len` validated by caller contract.
        let path = unsafe { validate_utf8_arg(path_ptr, path_len, "fs.read_text", "path") };
        let bytes = std::fs::read(path).unwrap_or_else(|e| trap_fs_error(&e, "fs.read_text", path));
        let text = String::from_utf8(bytes).unwrap_or_else(|_| {
            trap_wasi(
                22,
                &format!("File '{}' is not valid UTF-8 in 'fs.read_text'.", path),
            )
        });
        // SAFETY: `alloc_str` contract upheld by caller.
        unsafe { alloc_text_obj(&text, alloc_str) }
    })
}

/// Write UTF-8 text to a file within a writable preopened WASI directory.
///
/// # Safety
///
/// `path_ptr`/`path_len` and `content_ptr`/`content_len` must be valid readable byte slices.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_fs_write_text(
    path_ptr: *const u8,
    path_len: i32,
    content_ptr: *const u8,
    content_len: i32,
) {
    wasi_guard(|| {
        // SAFETY: `path_ptr`/`path_len` and `content_ptr`/`content_len` validated by caller contract.
        let path = unsafe { validate_utf8_arg(path_ptr, path_len, "fs.write_text", "path") };
        let content = unsafe { read_utf8_bytes(content_ptr, content_len) };
        if let Err(e) = std::fs::write(path, content) {
            trap_fs_error(&e, "fs.write_text", path);
        }
    });
}

/// Check whether a path exists within an accessible preopened WASI directory.
///
/// # Safety
///
/// `path_ptr`/`path_len` must be a valid readable byte slice.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_fs_exists(path_ptr: *const u8, path_len: i32) -> i32 {
    wasi_guard(|| {
        // SAFETY: `path_ptr`/`path_len` validated by caller contract.
        let path = unsafe { validate_utf8_arg(path_ptr, path_len, "fs.exists", "path") };
        i32::from(std::fs::metadata(path).is_ok())
    })
}

/// Return file size in bytes (as `i32`) for a file within a preopened WASI directory.
///
/// # Safety
///
/// `path_ptr`/`path_len` must be a valid readable byte slice.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_fs_size(path_ptr: *const u8, path_len: i32) -> i32 {
    wasi_guard(|| {
        // SAFETY: `path_ptr`/`path_len` validated by caller contract.
        let path = unsafe { validate_utf8_arg(path_ptr, path_len, "fs.size", "path") };
        let meta = std::fs::metadata(path).unwrap_or_else(|e| trap_fs_error(&e, "fs.size", path));
        i32::try_from(meta.len()).unwrap_or_else(|_| {
            trap_wasi(
                5,
                &format!("File '{}' exceeds i32 byte size range in 'fs.size'.", path),
            )
        })
    })
}

/// List sorted entry names in a directory within a preopened WASI directory as `%VeyxonWasmList`.
///
/// # Safety
///
/// `path_ptr`/`path_len` must be a valid readable byte slice and `alloc_str` must return a valid `%VeyxonWasmStr`.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_fs_list_dir(
    path_ptr: *const u8,
    path_len: i32,
    alloc_str: AllocStrFn,
) -> *mut u8 {
    wasi_guard(|| {
        // SAFETY: `path_ptr`/`path_len` validated by caller contract.
        let path = unsafe { validate_utf8_arg(path_ptr, path_len, "fs.list_dir", "path") };
        let rd = std::fs::read_dir(path).unwrap_or_else(|e| trap_fs_error(&e, "fs.list_dir", path));
        let mut names = Vec::new();
        for entry_res in rd {
            let entry = entry_res.unwrap_or_else(|e| trap_fs_error(&e, "fs.list_dir", path));
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
        names.sort();

        let count = i32::try_from(names.len())
            .unwrap_or_else(|_| trap_wasi(5, "Directory entry count exceeds i32 range."));
        let obj = veyxon_wasi_alloc(16);
        // SAFETY: `obj` is a 16-byte `%VeyxonWasmList = { i32 rc, i32 len, i32 cap, ptr data }`.
        unsafe {
            (obj as *mut i32).write_unaligned(1);
            (obj.add(4) as *mut i32).write_unaligned(count);
            (obj.add(8) as *mut i32).write_unaligned(count);
            if names.is_empty() {
                (obj.add(12) as *mut u32).write_unaligned(0);
            } else {
                let bytes_len = names
                    .len()
                    .checked_mul(4)
                    .unwrap_or_else(|| trap_wasi(5, "Directory list buffer size overflow."));
                let elem_bytes = i32::try_from(bytes_len)
                    .unwrap_or_else(|_| trap_wasi(5, "Directory list buffer exceeds i32 range."));
                let data = veyxon_wasi_alloc(elem_bytes);
                for (i, name) in names.iter().enumerate() {
                    let s_obj = alloc_text_obj(name, alloc_str);
                    (data.add(i * 4) as *mut u32).write_unaligned(s_obj as usize as u32);
                }
                (obj.add(12) as *mut u32).write_unaligned(data as usize as u32);
            }
        }
        obj
    })
}

/// Check whether an environment variable is set in the WASI runtime environment.
///
/// # Safety
///
/// `name_ptr`/`name_len` must be a valid readable byte slice.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_env_exists(name_ptr: *const u8, name_len: i32) -> i32 {
    wasi_guard(|| {
        // SAFETY: `name_ptr`/`name_len` validated by caller contract.
        let name = unsafe { validate_utf8_arg(name_ptr, name_len, "env.exists", "variable name") };
        i32::from(std::env::var_os(name).is_some())
    })
}

/// Get a UTF-8 environment variable value from the WASI runtime environment.
///
/// # Safety
///
/// `name_ptr`/`name_len` must be a valid readable byte slice and `alloc_str` must return a valid `%VeyxonWasmStr`.
#[no_mangle]
pub unsafe extern "C" fn veyxon_wasi_env_get(
    name_ptr: *const u8,
    name_len: i32,
    alloc_str: AllocStrFn,
) -> *mut u8 {
    wasi_guard(|| {
        // SAFETY: `name_ptr`/`name_len` validated by caller contract.
        let name = unsafe { validate_utf8_arg(name_ptr, name_len, "env.get", "variable name") };
        match std::env::var(name) {
            Ok(val) => {
                // SAFETY: `alloc_str` contract upheld by caller.
                unsafe { alloc_text_obj(&val, alloc_str) }
            }
            Err(std::env::VarError::NotPresent) => trap_wasi(
                23,
                &format!(
                    "Environment variable '{}' is not set or not permitted (pass with --env).",
                    name
                ),
            ),
            Err(std::env::VarError::NotUnicode(_)) => trap_wasi(
                23,
                &format!("Environment variable '{}' is not valid UTF-8.", name),
            ),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasi_guard_probe_child() {
        if std::env::var("VEYXON_WASI_GUARD_PROBE").is_ok() {
            wasi_guard(|| {
                panic!("intentional WASI guard probe panic");
            });
            std::process::exit(0);
        }
    }

    #[test]
    fn wasi_guard_contains_panics_as_r010() {
        let exe = std::env::current_exe().expect("current test exe");
        let out = std::process::Command::new(&exe)
            .args(["--exact", "tests::wasi_guard_probe_child", "--nocapture"])
            .env("VEYXON_WASI_GUARD_PROBE", "1")
            .output()
            .expect("spawn WASI guard probe");
        assert!(
            !out.status.success(),
            "probe unexpectedly succeeded; stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("error[R010]"), "stderr={}", stderr);
        assert!(
            stderr.contains("Unexpected internal panic"),
            "stderr={}",
            stderr
        );
    }
}
