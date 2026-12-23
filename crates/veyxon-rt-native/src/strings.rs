//! Native UTF-8 String C-ABI operations and interpolation builder.

use std::cell::RefCell;
use std::slice;

use crate::mem::{
    alloc_fatal, alloc_heap_str_bytes, bytes_from_raw, concat_str_objs, empty_str_ptr,
    fatal_runtime_error, ffi_guard, release_str_ptr, retain_str_ptr, str_from_raw, str_ref,
    write_f32_fmt, write_f64_fmt, VeyxonStrObj,
};

pub struct VeyxonStrBuilder {
    pub(crate) buf: String,
}

thread_local! {
    static SB_POOL: RefCell<Option<Box<VeyxonStrBuilder>>> = const { RefCell::new(None) };
}

fn try_push_str(buf: &mut String, text: &str) -> bool {
    if buf.len().checked_add(text.len()).is_none() {
        return false;
    }
    if buf.try_reserve(text.len()).is_err() {
        return false;
    }
    buf.push_str(text);
    true
}

fn try_map_case(text: &str, upper: bool) -> Option<String> {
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

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_str_retain(s: *const VeyxonStrObj) {
    // SAFETY: Caller upholds valid or null `VeyxonStrObj`.
    unsafe { retain_str_ptr(s) };
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_str_release(s: *const VeyxonStrObj) {
    ffi_guard(|| {
        // SAFETY: Caller transfers one owned ref (or null / immortal).
        unsafe { release_str_ptr(s) };
    });
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_str_eq(a: *const VeyxonStrObj, b: *const VeyxonStrObj) -> u8 {
    if a == b {
        return 1;
    }
    // SAFETY: Caller passes valid borrowed `VeyxonStrObj` pointers (or null).
    let ba = if a.is_null() {
        &[]
    } else {
        let oa = unsafe { &*a };
        unsafe { bytes_from_raw(oa.data, oa.len) }
    };
    let bb = if b.is_null() {
        &[]
    } else {
        let ob = unsafe { &*b };
        unsafe { bytes_from_raw(ob.data, ob.len) }
    };
    u8::from(ba == bb)
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_str_concat(
    a: *const VeyxonStrObj,
    b: *const VeyxonStrObj,
) -> *const VeyxonStrObj {
    ffi_guard(|| {
        // Single-allocation concat with growth capacity; uniquely-owned
        // left operands extend in place (see `concat_str_objs`).
        // SAFETY: Borrowed inputs valid for duration of call.
        unsafe { concat_str_objs(a, b) }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_str_len(
    s: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> i32 {
    ffi_guard(|| {
        // SAFETY: Borrowed `VeyxonStrObj` and diagnostic file slice.
        let text = unsafe { str_ref(s) };
        let count = if text.is_ascii() {
            text.len()
        } else {
            text.chars().count()
        };
        match i32::try_from(count) {
            Ok(n) => n,
            Err(_) => {
                // SAFETY: Valid diagnostic file slice.
                let file = unsafe { str_from_raw(file_ptr, file_len) };
                fatal_runtime_error(
                    "R005",
                    &file,
                    line,
                    col,
                    "String length exceeds i32 range.",
                    "Use a shorter string.",
                );
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_str_upper(s: *const VeyxonStrObj) -> *const VeyxonStrObj {
    ffi_guard(|| {
        // SAFETY: Borrowed input.
        let text = unsafe { str_ref(s) };
        match try_map_case(&text, true) {
            Some(out) => alloc_heap_str_bytes(out.as_bytes()),
            None => alloc_fatal(),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_str_lower(s: *const VeyxonStrObj) -> *const VeyxonStrObj {
    ffi_guard(|| {
        // SAFETY: Borrowed input.
        let text = unsafe { str_ref(s) };
        match try_map_case(&text, false) {
            Some(out) => alloc_heap_str_bytes(out.as_bytes()),
            None => alloc_fatal(),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_str_contains(
    haystack: *const VeyxonStrObj,
    needle: *const VeyxonStrObj,
) -> u8 {
    ffi_guard(|| {
        // SAFETY: Borrowed inputs.
        let h = unsafe { str_ref(haystack) };
        let n = unsafe { str_ref(needle) };
        u8::from(h.contains(n.as_ref()))
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_str_trim(s: *const VeyxonStrObj) -> *const VeyxonStrObj {
    ffi_guard(|| {
        // SAFETY: Borrowed input.
        let text = unsafe { str_ref(s) };
        alloc_heap_str_bytes(text.trim().as_bytes())
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_str_reverse(s: *const VeyxonStrObj) -> *const VeyxonStrObj {
    ffi_guard(|| {
        // SAFETY: Borrowed input.
        let text = unsafe { str_ref(s) };
        let mut out = String::new();
        if out.try_reserve_exact(text.len()).is_err() {
            alloc_fatal();
        }
        // Reverse by Unicode scalar value (`char`), not by byte or grapheme.
        out.extend(text.chars().rev());
        alloc_heap_str_bytes(out.as_bytes())
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_str_starts_with(
    s: *const VeyxonStrObj,
    prefix: *const VeyxonStrObj,
) -> u8 {
    ffi_guard(|| {
        // SAFETY: Borrowed inputs.
        let text = unsafe { str_ref(s) };
        let prefix = unsafe { str_ref(prefix) };
        u8::from(text.starts_with(prefix.as_ref()))
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_str_ends_with(
    s: *const VeyxonStrObj,
    suffix: *const VeyxonStrObj,
) -> u8 {
    ffi_guard(|| {
        // SAFETY: Borrowed inputs.
        let text = unsafe { str_ref(s) };
        let suffix = unsafe { str_ref(suffix) };
        u8::from(text.ends_with(suffix.as_ref()))
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_str_replace(
    s: *const VeyxonStrObj,
    from: *const VeyxonStrObj,
    to: *const VeyxonStrObj,
) -> *const VeyxonStrObj {
    ffi_guard(|| {
        // SAFETY: Borrowed inputs.
        let text = unsafe { str_ref(s) };
        let from = unsafe { str_ref(from) };
        let to = unsafe { str_ref(to) };
        if from.is_empty() {
            // An empty pattern leaves the original string unchanged.
            return alloc_heap_str_bytes(text.as_bytes());
        }
        let mut out = String::new();
        let mut last = 0;
        for (idx, matched) in text.match_indices(from.as_ref()) {
            if !try_push_str(&mut out, &text[last..idx]) || !try_push_str(&mut out, &to) {
                alloc_fatal();
            }
            last = idx + matched.len();
        }
        if !try_push_str(&mut out, &text[last..]) {
            alloc_fatal();
        }
        alloc_heap_str_bytes(out.as_bytes())
    })
}

#[no_mangle]
pub extern "C" fn veyxon_rt_sb_new() -> *mut VeyxonStrBuilder {
    ffi_guard(|| {
        let mut boxed = SB_POOL
            .try_with(|pool| pool.borrow_mut().take())
            .ok()
            .flatten()
            .unwrap_or_else(|| {
                let mut buf = String::new();
                if buf.try_reserve(64).is_err() {
                    alloc_fatal();
                }
                Box::new(VeyxonStrBuilder { buf })
            });
        boxed.buf.clear();
        Box::into_raw(boxed)
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_sb_push_lit(
    sb: *mut VeyxonStrBuilder,
    ptr: *const u8,
    len: usize,
) {
    ffi_guard(|| {
        if sb.is_null() {
            return;
        }
        // SAFETY: Exclusive builder handle and valid literal byte slice.
        let text = unsafe { str_from_raw(ptr, len) };
        // SAFETY: Valid live builder pointer.
        if !try_push_str(unsafe { &mut (*sb).buf }, &text) {
            alloc_fatal();
        }
    });
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_sb_push_str(sb: *mut VeyxonStrBuilder, s: *const VeyxonStrObj) {
    ffi_guard(|| {
        if sb.is_null() {
            return;
        }
        // SAFETY: Valid builder and borrowed string pointer.
        let text = unsafe { str_ref(s) };
        // SAFETY: Exclusive builder access.
        if !try_push_str(unsafe { &mut (*sb).buf }, &text) {
            alloc_fatal();
        }
    });
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_sb_push_i32(sb: *mut VeyxonStrBuilder, v: i32) {
    ffi_guard(|| {
        if !sb.is_null() {
            use std::fmt::Write;
            // SAFETY: Exclusive builder access. An i32 formats in at most 11 bytes.
            let buf = unsafe { &mut (*sb).buf };
            if buf.try_reserve(16).is_err() {
                alloc_fatal();
            }
            let _ = write!(buf, "{}", v);
        }
    });
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_sb_push_i64(sb: *mut VeyxonStrBuilder, v: i64) {
    ffi_guard(|| {
        if !sb.is_null() {
            use std::fmt::Write;
            // SAFETY: Exclusive builder access. An i64 formats in at most 20 bytes.
            let buf = unsafe { &mut (*sb).buf };
            if buf.try_reserve(24).is_err() {
                alloc_fatal();
            }
            let _ = write!(buf, "{}", v);
        }
    });
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_sb_push_f32(sb: *mut VeyxonStrBuilder, v: f32) {
    ffi_guard(|| {
        if !sb.is_null() {
            // SAFETY: Exclusive builder access.
            let buf = unsafe { &mut (*sb).buf };
            if buf.try_reserve(32).is_err() {
                alloc_fatal();
            }
            write_f32_fmt(buf, v);
        }
    });
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_sb_push_f64(sb: *mut VeyxonStrBuilder, v: f64) {
    ffi_guard(|| {
        if !sb.is_null() {
            // SAFETY: Exclusive builder access.
            let buf = unsafe { &mut (*sb).buf };
            if buf.try_reserve(32).is_err() {
                alloc_fatal();
            }
            write_f64_fmt(buf, v);
        }
    });
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_sb_push_bool(sb: *mut VeyxonStrBuilder, v: u8) {
    ffi_guard(|| {
        if !sb.is_null() {
            // SAFETY: Exclusive builder access.
            let buf = unsafe { &mut (*sb).buf };
            if !try_push_str(buf, if v != 0 { "true" } else { "false" }) {
                alloc_fatal();
            }
        }
    });
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_sb_finish(sb: *mut VeyxonStrBuilder) -> *const VeyxonStrObj {
    ffi_guard(|| {
        if sb.is_null() {
            return empty_str_ptr();
        }
        // SAFETY: Caller transfers ownership of `VeyxonStrBuilder`.
        let mut boxed = unsafe { Box::from_raw(sb) };
        let out = alloc_heap_str_bytes(boxed.buf.as_bytes());
        boxed.buf.clear();
        if boxed.buf.capacity() > 4096 {
            boxed.buf.shrink_to(1024);
        }
        let _ = SB_POOL.try_with(|pool| {
            let mut slot = pool.borrow_mut();
            if slot.is_none() {
                *slot = Some(boxed);
            }
        });
        out
    })
}

/// Helper used by trap sites accepting literal byte slices cleanly via `bytes_from_raw`.
#[allow(dead_code)]
pub unsafe fn slice_to_owned_str(ptr: *const u8, len: usize) -> String {
    // SAFETY: Caller guarantees readable bytes.
    let raw = unsafe { bytes_from_raw(ptr, len) };
    let _ = slice::from_ref(&raw);
    String::from_utf8_lossy(raw).into_owned()
}
