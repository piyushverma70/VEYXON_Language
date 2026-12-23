//! Native math and time standard library C-ABI implementations.

use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use veyxon_net_crypto::policy::NetworkPolicy;
use veyxon_runtime::core_std;

use crate::lists::{ListStorage, NativeElemTag, VeyxonListBox};
use crate::maps::{MapEntries, MapStorage, NativeKeyTag, NativeMapVal, VeyxonMapBox};
use crate::mem::{
    alloc_fatal, alloc_heap_str, fatal_runtime_error, ffi_guard, flush_stdout_safe, format_f32,
    format_f64, str_from_raw, str_ref, try_reserve_vec_exact, ArcBox, StrHandle, VeyxonStrObj,
};

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_math_abs_i32(
    n: i32,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> i32 {
    ffi_guard(|| match n.checked_abs() {
        Some(v) => v,
        None => {
            // SAFETY: Valid diagnostic slice.
            let file = unsafe { str_from_raw(file_ptr, file_len) };
            fatal_runtime_error(
                "R005",
                &file,
                line,
                col,
                &format!("Integer overflow in 'math.abs({})'.", n),
                "i32::MIN cannot be negated as i32.",
            );
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_math_abs_i64(
    n: i64,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> i64 {
    ffi_guard(|| match n.checked_abs() {
        Some(v) => v,
        None => {
            // SAFETY: Valid diagnostic slice.
            let file = unsafe { str_from_raw(file_ptr, file_len) };
            fatal_runtime_error(
                "R005",
                &file,
                line,
                col,
                &format!("Integer overflow in 'math.abs({})'.", n),
                "i64::MIN cannot be negated as i64.",
            );
        }
    })
}

#[no_mangle]
pub extern "C" fn veyxon_rt_math_abs_f32(n: f32) -> f32 {
    n.abs()
}

#[no_mangle]
pub extern "C" fn veyxon_rt_math_abs_f64(n: f64) -> f64 {
    n.abs()
}

#[no_mangle]
pub extern "C" fn veyxon_rt_math_min_i32(a: i32, b: i32) -> i32 {
    a.min(b)
}

#[no_mangle]
pub extern "C" fn veyxon_rt_math_min_f64(a: f64, b: f64) -> f64 {
    a.min(b)
}

#[no_mangle]
pub extern "C" fn veyxon_rt_math_max_i32(a: i32, b: i32) -> i32 {
    a.max(b)
}

#[no_mangle]
pub extern "C" fn veyxon_rt_math_max_f64(a: f64, b: f64) -> f64 {
    a.max(b)
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_math_sqrt_i64(
    n: i64,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> f64 {
    ffi_guard(|| {
        if n < 0 {
            // SAFETY: Valid diagnostic slice.
            let file = unsafe { str_from_raw(file_ptr, file_len) };
            fatal_runtime_error(
                "R005",
                &file,
                line,
                col,
                &format!("Cannot take square root of negative number '{}'.", n),
                "Pass a non-negative number to 'math.sqrt'.",
            );
        }
        (n as f64).sqrt()
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_math_sqrt_f32(
    n: f32,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> f64 {
    ffi_guard(|| {
        if n < 0.0 || n.is_nan() {
            // SAFETY: Valid diagnostic slice.
            let file = unsafe { str_from_raw(file_ptr, file_len) };
            fatal_runtime_error(
                "R005",
                &file,
                line,
                col,
                &format!("Cannot take square root of '{}'.", n),
                "Pass a non-negative number to 'math.sqrt'.",
            );
        }
        f64::from(n).sqrt()
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_math_sqrt_i32(
    n: i32,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> f64 {
    ffi_guard(|| {
        if n < 0 {
            // SAFETY: Valid diagnostic slice.
            let file = unsafe { str_from_raw(file_ptr, file_len) };
            fatal_runtime_error(
                "R005",
                &file,
                line,
                col,
                &format!("Cannot take square root of negative number '{}'.", n),
                "Pass a non-negative number to 'math.sqrt'.",
            );
        }
        (n as f64).sqrt()
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_math_sqrt_f64(
    n: f64,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> f64 {
    ffi_guard(|| {
        if n < 0.0 || n.is_nan() {
            // SAFETY: Valid diagnostic slice.
            let file = unsafe { str_from_raw(file_ptr, file_len) };
            fatal_runtime_error(
                "R005",
                &file,
                line,
                col,
                &format!("Cannot take square root of '{}'.", n),
                "Pass a non-negative number to 'math.sqrt'.",
            );
        }
        n.sqrt()
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_math_pow_f64(
    base: f64,
    exp: f64,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> f64 {
    ffi_guard(|| {
        let result = base.powf(exp);
        if result.is_nan() {
            // SAFETY: Valid diagnostic slice.
            let file = unsafe { str_from_raw(file_ptr, file_len) };
            fatal_runtime_error(
                "R005",
                &file,
                line,
                col,
                &format!("Invalid exponentiation 'math.pow({}, {})'.", base, exp),
                "Check that the base and exponent produce a real number.",
            );
        }
        result
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_time_now(
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> f64 {
    ffi_guard(|| match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => {
            // SAFETY: Valid diagnostic slice.
            let file = unsafe { str_from_raw(file_ptr, file_len) };
            fatal_runtime_error(
                "R010",
                &file,
                line,
                col,
                &format!("System clock error in 'time.now()': {}.", e),
                "Check that the system clock is set correctly.",
            );
        }
    })
}

static NATIVE_NET_POLICY: OnceLock<Arc<NetworkPolicy>> = OnceLock::new();

fn active_net_policy() -> &'static NetworkPolicy {
    NATIVE_NET_POLICY.get().map(Arc::as_ref).unwrap_or_else(|| {
        static FALLBACK_DENY: OnceLock<NetworkPolicy> = OnceLock::new();
        FALLBACK_DENY.get_or_init(NetworkPolicy::default_deny)
    })
}

/// Initialize the immutable native network policy at process startup before `@vy_entry()`.
/// Fails closed on corrupt/invalid embedded policy or malformed environment controls.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_init_net_policy(ptr: *const u8, len: usize) {
    ffi_guard(|| {
        let bytes = if len == 0 {
            &[]
        } else if ptr.is_null() {
            fatal_runtime_error(
                "R024",
                "<embedded-policy>",
                1,
                1,
                "Embedded network policy pointer is null.",
                "Rebuild the executable with 'veyxon build'.",
            );
        } else {
            // SAFETY: LLVM codegen emits a static `[len x i8]` buffer for `@__veyxon_net_policy`.
            unsafe { std::slice::from_raw_parts(ptr, len) }
        };

        let raw = match std::str::from_utf8(bytes) {
            Ok(s) => s,
            Err(_) => {
                fatal_runtime_error(
                    "R024",
                    "<embedded-policy>",
                    1,
                    1,
                    "Embedded network policy is not valid UTF-8.",
                    "Rebuild the executable with 'veyxon build'.",
                );
            }
        };

        let base = match NetworkPolicy::decode_wire(raw) {
            Ok(p) => p,
            Err(e) => {
                fatal_runtime_error(e.code, "<embedded-policy>", 1, 1, &e.message, &e.hint);
            }
        };

        let effective = match base.intersect_env() {
            Ok(p) => p,
            Err(e) => {
                fatal_runtime_error(e.code, "<env-policy>", 1, 1, &e.message, &e.hint);
            }
        };

        let _ = NATIVE_NET_POLICY.set(Arc::new(effective));
    });
}

fn fail_net_crypto(
    err: veyxon_net_crypto::NetCryptoError,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> ! {
    // SAFETY: Caller passes valid diagnostic slice.
    let file = unsafe { str_from_raw(file_ptr, file_len) };
    fatal_runtime_error(err.code, &file, line, col, &err.message, &err.hint);
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_crypto_sha256_hex(
    s: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> *const VeyxonStrObj {
    ffi_guard(|| {
        let input = unsafe { str_ref(s) };
        match veyxon_net_crypto::crypto::sha256_hex(&input) {
            Ok(out) => alloc_heap_str(out),
            Err(e) => fail_net_crypto(e, file_ptr, file_len, line, col),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_crypto_sha512_hex(
    s: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> *const VeyxonStrObj {
    ffi_guard(|| {
        let input = unsafe { str_ref(s) };
        match veyxon_net_crypto::crypto::sha512_hex(&input) {
            Ok(out) => alloc_heap_str(out),
            Err(e) => fail_net_crypto(e, file_ptr, file_len, line, col),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_crypto_hmac_sha256_hex(
    key: *const VeyxonStrObj,
    data: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> *const VeyxonStrObj {
    ffi_guard(|| {
        let k = unsafe { str_ref(key) };
        let d = unsafe { str_ref(data) };
        match veyxon_net_crypto::crypto::hmac_sha256_hex(&k, &d) {
            Ok(out) => alloc_heap_str(out),
            Err(e) => fail_net_crypto(e, file_ptr, file_len, line, col),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_crypto_random_hex(
    count: i32,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> *const VeyxonStrObj {
    ffi_guard(|| match veyxon_net_crypto::crypto::random_hex(count) {
        Ok(out) => alloc_heap_str(out),
        Err(e) => fail_net_crypto(e, file_ptr, file_len, line, col),
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_crypto_ed25519_verify(
    msg: *const VeyxonStrObj,
    sig: *const VeyxonStrObj,
    pk: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> u8 {
    ffi_guard(|| {
        let m = unsafe { str_ref(msg) };
        let s = unsafe { str_ref(sig) };
        let p = unsafe { str_ref(pk) };
        match veyxon_net_crypto::crypto::ed25519_verify(&m, &s, &p) {
            Ok(valid) => u8::from(valid),
            Err(e) => fail_net_crypto(e, file_ptr, file_len, line, col),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_crypto_constant_time_eq(
    a: *const VeyxonStrObj,
    b: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> u8 {
    ffi_guard(|| {
        let sa = unsafe { str_ref(a) };
        let sb = unsafe { str_ref(b) };
        match veyxon_net_crypto::crypto::constant_time_eq(&sa, &sb) {
            Ok(eq) => u8::from(eq),
            Err(e) => fail_net_crypto(e, file_ptr, file_len, line, col),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_net_resolve(
    host: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> *mut VeyxonListBox {
    ffi_guard(|| {
        let h = unsafe { str_ref(host) };
        match veyxon_net_crypto::net::resolve_host_with_policy(&h, active_net_policy()) {
            Ok(ips) => {
                let mut items: Vec<StrHandle> = Vec::new();
                if !try_reserve_vec_exact(&mut items, ips.len()) {
                    alloc_fatal();
                }
                for ip in ips {
                    items.push(StrHandle::from_str(&ip));
                }
                ArcBox::into_raw(ListStorage::Str(items))
            }
            Err(e) => fail_net_crypto(e, file_ptr, file_len, line, col),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_net_tcp_send(
    host: *const VeyxonStrObj,
    port: i32,
    payload: *const VeyxonStrObj,
    timeout_ms: i32,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> *const VeyxonStrObj {
    ffi_guard(|| {
        let h = unsafe { str_ref(host) };
        let p = unsafe { str_ref(payload) };
        match veyxon_net_crypto::net::tcp_send_with_policy(
            &h,
            port,
            &p,
            timeout_ms,
            active_net_policy(),
        ) {
            Ok(out) => alloc_heap_str(out),
            Err(e) => fail_net_crypto(e, file_ptr, file_len, line, col),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_net_udp_send(
    host: *const VeyxonStrObj,
    port: i32,
    payload: *const VeyxonStrObj,
    timeout_ms: i32,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> *const VeyxonStrObj {
    ffi_guard(|| {
        let h = unsafe { str_ref(host) };
        let p = unsafe { str_ref(payload) };
        match veyxon_net_crypto::net::udp_send_with_policy(
            &h,
            port,
            &p,
            timeout_ms,
            active_net_policy(),
        ) {
            Ok(out) => alloc_heap_str(out),
            Err(e) => fail_net_crypto(e, file_ptr, file_len, line, col),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_http_get(
    url: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> *const VeyxonStrObj {
    ffi_guard(|| {
        let u = unsafe { str_ref(url) };
        match veyxon_net_crypto::http::get_with_policy(&u, active_net_policy()) {
            Ok(out) => alloc_heap_str(out),
            Err(e) => fail_net_crypto(e, file_ptr, file_len, line, col),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_http_get_status(
    url: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> i32 {
    ffi_guard(|| {
        let u = unsafe { str_ref(url) };
        match veyxon_net_crypto::http::get_status_with_policy(&u, active_net_policy()) {
            Ok(code) => code,
            Err(e) => fail_net_crypto(e, file_ptr, file_len, line, col),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_http_get_with_timeout(
    url: *const VeyxonStrObj,
    timeout_ms: i32,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> *const VeyxonStrObj {
    ffi_guard(|| {
        let u = unsafe { str_ref(url) };
        match veyxon_net_crypto::http::get_with_timeout_with_policy(
            &u,
            timeout_ms,
            active_net_policy(),
        ) {
            Ok(out) => alloc_heap_str(out),
            Err(e) => fail_net_crypto(e, file_ptr, file_len, line, col),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_http_post(
    url: *const VeyxonStrObj,
    body: *const VeyxonStrObj,
    ct: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> *const VeyxonStrObj {
    ffi_guard(|| {
        let u = unsafe { str_ref(url) };
        let b = unsafe { str_ref(body) };
        let c = unsafe { str_ref(ct) };
        match veyxon_net_crypto::http::post_with_policy(&u, &b, &c, active_net_policy()) {
            Ok(out) => alloc_heap_str(out),
            Err(e) => fail_net_crypto(e, file_ptr, file_len, line, col),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_http_post_status(
    url: *const VeyxonStrObj,
    body: *const VeyxonStrObj,
    ct: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> i32 {
    ffi_guard(|| {
        let u = unsafe { str_ref(url) };
        let b = unsafe { str_ref(body) };
        let c = unsafe { str_ref(ct) };
        match veyxon_net_crypto::http::post_status_with_policy(&u, &b, &c, active_net_policy()) {
            Ok(code) => code,
            Err(e) => fail_net_crypto(e, file_ptr, file_len, line, col),
        }
    })
}

// ---------------------------------------------------------------------------
// io / convert / json / fs / env (sandboxed, shared pure logic in core_std)
// ---------------------------------------------------------------------------

/// Fatal diagnostic at the caller's source location.
///
/// # Safety
/// `file_ptr` (when `file_len > 0`) must point to `file_len` readable bytes.
unsafe fn fail_at(
    code: &str,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
    message: &str,
    hint: &str,
) -> ! {
    // SAFETY: Caller passes valid diagnostic slice.
    let file = unsafe { str_from_raw(file_ptr, file_len) };
    fatal_runtime_error(code, &file, line, col, message, hint)
}

/// Resolve `path` inside the fs sandbox root (`VEYXON_FS_ROOT` or cwd);
/// paths escaping the root are rejected with `R021`.
///
/// # Safety
/// `file_ptr` (when `file_len > 0`) must point to `file_len` readable bytes.
unsafe fn sandbox_or_fail(
    path: &str,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> PathBuf {
    match core_std::fs_sandbox_path(path) {
        Ok(p) => p,
        Err(e) => unsafe {
            fail_at(
                "R021",
                file_ptr,
                file_len,
                line,
                col,
                &e,
                "Use a path inside the sandbox root (VEYXON_FS_ROOT or the current directory).",
            )
        },
    }
}

/// Map a filesystem IO error to the shared codes: permission `R021`,
/// not-found and other IO failures `R022` (same as the WASI runtime).
///
/// # Safety
/// `file_ptr` (when `file_len > 0`) must point to `file_len` readable bytes.
unsafe fn fs_io_fail(
    err: &io::Error,
    op: &str,
    path: &str,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> ! {
    let (code, message) = match err.kind() {
        io::ErrorKind::PermissionDenied => (
            "R021",
            format!("Permission denied in '{}' for '{}'.", op, path),
        ),
        io::ErrorKind::NotFound => ("R022", format!("Path '{}' not found in '{}'.", path, op)),
        _ => (
            "R022",
            format!("Filesystem error in '{}' for '{}': {}.", op, path, err),
        ),
    };
    // SAFETY: Caller passes valid diagnostic slice.
    unsafe {
        fail_at(
            code,
            file_ptr,
            file_len,
            line,
            col,
            &message,
            "Check the path exists inside the sandbox root (VEYXON_FS_ROOT or the current directory).",
        )
    }
}

/// Reject env access outside the `VEYXON_ALLOW_ENV` allowlist with `R021`.
///
/// # Safety
/// `file_ptr` (when `file_len > 0`) must point to `file_len` readable bytes.
unsafe fn env_allowed_or_fail(
    name: &str,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) {
    if !core_std::env_allowed(name) {
        // SAFETY: Caller passes valid diagnostic slice.
        unsafe {
            fail_at(
                "R021",
                file_ptr,
                file_len,
                line,
                col,
                &format!(
                    "Environment variable '{}' is not in the VEYXON_ALLOW_ENV allowlist.",
                    name
                ),
                "Add the variable name to VEYXON_ALLOW_ENV to allow access.",
            )
        }
    }
}

/// Print `prompt` (no newline), flush, and read one line from stdin.
/// End of input before any byte is read is fatal `R036`; the trailing
/// newline (and `\r` of CRLF) is stripped.
///
/// # Safety
/// `prompt` must be null or a valid live `VeyxonStrObj`; `file_ptr` valid
/// for `file_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_io_input(
    prompt: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> *const VeyxonStrObj {
    ffi_guard(|| {
        // SAFETY: Caller passes valid borrowed string pointer.
        let prompt = unsafe { str_ref(prompt) };
        flush_stdout_safe();
        let stdout = io::stdout();
        let mut out = stdout.lock();
        let _ = out.write_all(prompt.as_bytes());
        let _ = out.flush();
        drop(out);

        let mut buf = String::new();
        match io::stdin().lock().read_line(&mut buf) {
            Ok(0) => unsafe {
                fail_at(
                    "R036",
                    file_ptr,
                    file_len,
                    line,
                    col,
                    "End of input reached in 'io.input'.",
                    "Provide a line on stdin before calling 'io.input'.",
                )
            },
            Ok(_) => {
                if buf.ends_with('\n') {
                    buf.pop();
                    if buf.ends_with('\r') {
                        buf.pop();
                    }
                }
                alloc_heap_str(buf)
            }
            Err(e) => unsafe {
                fail_at(
                    "R036",
                    file_ptr,
                    file_len,
                    line,
                    col,
                    &format!("Failed to read input in 'io.input': {}.", e),
                    "Check that stdin is readable and contains valid UTF-8.",
                )
            },
        }
    })
}

/// # Safety
/// `s` must be null or a valid live `VeyxonStrObj`; `file_ptr` valid for
/// `file_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_convert_to_number(
    s: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> f64 {
    ffi_guard(|| {
        // SAFETY: Caller passes valid borrowed string pointer.
        let text = unsafe { str_ref(s) };
        match core_std::parse_number(&text) {
            Ok(n) => n,
            Err(e) => unsafe {
                fail_at(
                    "R037",
                    file_ptr,
                    file_len,
                    line,
                    col,
                    &e,
                    "Pass a valid numeric string, e.g. convert.to_number(\"3.14\").",
                )
            },
        }
    })
}

/// # Safety
/// `s` must be null or a valid live `VeyxonStrObj`; `file_ptr` valid for
/// `file_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_convert_to_int(
    s: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> i32 {
    ffi_guard(|| {
        // SAFETY: Caller passes valid borrowed string pointer.
        let text = unsafe { str_ref(s) };
        match core_std::parse_int(&text) {
            Ok(n) => n,
            Err(e) => unsafe {
                fail_at(
                    "R037",
                    file_ptr,
                    file_len,
                    line,
                    col,
                    &e,
                    "Pass a valid integer string, e.g. convert.to_int(\"42\").",
                )
            },
        }
    })
}

#[no_mangle]
pub extern "C" fn veyxon_rt_convert_to_string_i32(n: i32) -> *const VeyxonStrObj {
    ffi_guard(|| alloc_heap_str(n.to_string()))
}

#[no_mangle]
pub extern "C" fn veyxon_rt_convert_to_string_i64(n: i64) -> *const VeyxonStrObj {
    ffi_guard(|| alloc_heap_str(n.to_string()))
}

#[no_mangle]
pub extern "C" fn veyxon_rt_convert_to_string_f32(n: f32) -> *const VeyxonStrObj {
    ffi_guard(|| alloc_heap_str(format_f32(n)))
}

#[no_mangle]
pub extern "C" fn veyxon_rt_convert_to_string_f64(n: f64) -> *const VeyxonStrObj {
    ffi_guard(|| alloc_heap_str(format_f64(n)))
}

/// Parse a flat JSON object into `Map<String, String>`; invalid input is
/// fatal `R038`.
///
/// # Safety
/// `s` must be null or a valid live `VeyxonStrObj`; `file_ptr` valid for
/// `file_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_json_parse(
    s: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> *mut VeyxonMapBox {
    ffi_guard(|| {
        // SAFETY: Caller passes valid borrowed string pointer.
        let text = unsafe { str_ref(s) };
        match core_std::json_parse_object(&text) {
            Ok(obj) => {
                let entries = obj
                    .into_iter()
                    .map(|(k, v)| (k, NativeMapVal::Str(StrHandle::from_str(&v))))
                    .collect();
                ArcBox::into_raw(MapStorage {
                    key_tag: NativeKeyTag::String,
                    val_tag: NativeElemTag::String,
                    entries: MapEntries::Str(entries),
                })
            }
            Err(e) => unsafe {
                fail_at(
                    "R038",
                    file_ptr,
                    file_len,
                    line,
                    col,
                    &e,
                    "Pass a flat JSON object string, e.g. json.parse(\"{\\\"a\\\": \\\"b\\\"}\").",
                )
            },
        }
    })
}

/// Serialize a `Map<String, String>` to a JSON object string; any other
/// map shape is fatal `R003`.
///
/// # Safety
/// `map` must be null or a valid live `VeyxonMapBox`; `file_ptr` valid for
/// `file_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_json_stringify(
    map: *const VeyxonMapBox,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> *const VeyxonStrObj {
    ffi_guard(|| {
        let type_fail = |msg: &str| -> ! {
            // SAFETY: Caller passes valid diagnostic slice.
            unsafe {
                fail_at(
                    "R003",
                    file_ptr,
                    file_len,
                    line,
                    col,
                    msg,
                    "Pass a Map<String, String> to 'json.stringify'.",
                )
            }
        };
        if map.is_null() {
            type_fail("Null map passed to 'json.stringify'.");
        }
        // SAFETY: Borrowed live map.
        let storage = unsafe { ArcBox::borrow(map) };
        let MapEntries::Str(entries) = &storage.entries else {
            type_fail("'json.stringify' expects Map<String, String> keys.");
        };
        if storage.val_tag != NativeElemTag::String {
            type_fail("'json.stringify' expects Map<String, String> values.");
        }
        let mut obj: BTreeMap<String, String> = BTreeMap::new();
        for (k, v) in entries {
            match v {
                NativeMapVal::Str(s) => {
                    obj.insert(k.clone(), s.as_str().into_owned());
                }
                _ => type_fail("'json.stringify' expects Map<String, String> values."),
            }
        }
        alloc_heap_str(core_std::json_stringify_object(&obj))
    })
}

/// # Safety
/// `s` must be null or a valid live `VeyxonStrObj`.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_json_is_valid(s: *const VeyxonStrObj) -> u8 {
    ffi_guard(|| {
        // SAFETY: Caller passes valid borrowed string pointer.
        let text = unsafe { str_ref(s) };
        u8::from(core_std::json_is_valid(&text))
    })
}

/// # Safety
/// `path` must be null or a valid live `VeyxonStrObj`; `file_ptr` valid
/// for `file_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_fs_read_text(
    path: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> *const VeyxonStrObj {
    ffi_guard(|| {
        // SAFETY: Caller passes valid borrowed string pointer.
        let path = unsafe { str_ref(path) };
        // SAFETY: Caller passes valid diagnostic slice.
        let resolved = unsafe { sandbox_or_fail(&path, file_ptr, file_len, line, col) };
        let bytes = match std::fs::read(&resolved) {
            Ok(b) => b,
            Err(e) => unsafe {
                fs_io_fail(&e, "fs.read_text", &path, file_ptr, file_len, line, col)
            },
        };
        match String::from_utf8(bytes) {
            Ok(text) => alloc_heap_str(text),
            Err(_) => unsafe {
                fail_at(
                    "R022",
                    file_ptr,
                    file_len,
                    line,
                    col,
                    &format!("File '{}' is not valid UTF-8 in 'fs.read_text'.", path),
                    "Read only UTF-8 text files with 'fs.read_text'.",
                )
            },
        }
    })
}

/// # Safety
/// `path`/`content` must be null or valid live `VeyxonStrObj`s; `file_ptr`
/// valid for `file_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_fs_write_text(
    path: *const VeyxonStrObj,
    content: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) {
    ffi_guard(|| {
        // SAFETY: Caller passes valid borrowed string pointers.
        let path = unsafe { str_ref(path) };
        let content = unsafe { str_ref(content) };
        // SAFETY: Caller passes valid diagnostic slice.
        let resolved = unsafe { sandbox_or_fail(&path, file_ptr, file_len, line, col) };
        if let Err(e) = std::fs::write(&resolved, content.as_bytes()) {
            // SAFETY: Caller passes valid diagnostic slice.
            unsafe { fs_io_fail(&e, "fs.write_text", &path, file_ptr, file_len, line, col) }
        }
    });
}

/// Existence check inside the sandbox; a path escaping the root is fatal
/// `R021` (same as the interpreter), not `false`.
///
/// # Safety
/// `path` must be null or a valid live `VeyxonStrObj`.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_fs_exists(path: *const VeyxonStrObj) -> u8 {
    ffi_guard(|| {
        // SAFETY: Caller passes valid borrowed string pointer.
        let path = unsafe { str_ref(path) };
        // SAFETY: Placeholder diagnostic location; this ABI carries no span.
        let resolved = unsafe { sandbox_or_fail(&path, b"<native-runtime>".as_ptr(), 16, 1, 1) };
        u8::from(std::fs::metadata(&resolved).is_ok())
    })
}

/// Sorted entry names of a directory inside the sandbox, as `List<String>`.
///
/// # Safety
/// `path` must be null or a valid live `VeyxonStrObj`; `file_ptr` valid
/// for `file_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_fs_list_dir(
    path: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> *mut VeyxonListBox {
    ffi_guard(|| {
        // SAFETY: Caller passes valid borrowed string pointer.
        let path = unsafe { str_ref(path) };
        // SAFETY: Caller passes valid diagnostic slice.
        let resolved = unsafe { sandbox_or_fail(&path, file_ptr, file_len, line, col) };
        let rd = match std::fs::read_dir(&resolved) {
            Ok(rd) => rd,
            Err(e) => unsafe {
                fs_io_fail(&e, "fs.list_dir", &path, file_ptr, file_len, line, col)
            },
        };
        let mut names: Vec<String> = Vec::new();
        for entry in rd {
            match entry {
                Ok(entry) => names.push(entry.file_name().to_string_lossy().into_owned()),
                Err(e) => unsafe {
                    fs_io_fail(&e, "fs.list_dir", &path, file_ptr, file_len, line, col)
                },
            }
        }
        names.sort();
        let mut items: Vec<StrHandle> = Vec::new();
        if !try_reserve_vec_exact(&mut items, names.len()) {
            alloc_fatal();
        }
        for name in &names {
            items.push(StrHandle::from_str(name));
        }
        ArcBox::into_raw(ListStorage::Str(items))
    })
}

/// # Safety
/// `path` must be null or a valid live `VeyxonStrObj`; `file_ptr` valid
/// for `file_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_fs_size(
    path: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> i32 {
    ffi_guard(|| {
        // SAFETY: Caller passes valid borrowed string pointer.
        let path = unsafe { str_ref(path) };
        // SAFETY: Caller passes valid diagnostic slice.
        let resolved = unsafe { sandbox_or_fail(&path, file_ptr, file_len, line, col) };
        let meta = match std::fs::metadata(&resolved) {
            Ok(m) => m,
            Err(e) => unsafe { fs_io_fail(&e, "fs.size", &path, file_ptr, file_len, line, col) },
        };
        match i32::try_from(meta.len()) {
            Ok(n) => n,
            Err(_) => unsafe {
                fail_at(
                    "R005",
                    file_ptr,
                    file_len,
                    line,
                    col,
                    &format!("File '{}' exceeds i32 byte size range in 'fs.size'.", path),
                    "Use 'fs.size' on files smaller than 2 GiB.",
                )
            },
        }
    })
}

/// Allowlisted env lookup: not allowlisted is fatal `R021`, allowlisted
/// but unset (or non-UTF-8) is fatal `R023`.
///
/// # Safety
/// `name` must be null or a valid live `VeyxonStrObj`; `file_ptr` valid
/// for `file_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_env_get(
    name: *const VeyxonStrObj,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> *const VeyxonStrObj {
    ffi_guard(|| {
        // SAFETY: Caller passes valid borrowed string pointer.
        let name = unsafe { str_ref(name) };
        // SAFETY: Caller passes valid diagnostic slice.
        unsafe { env_allowed_or_fail(&name, file_ptr, file_len, line, col) };
        match std::env::var(name.as_ref()) {
            Ok(val) => alloc_heap_str(val),
            Err(std::env::VarError::NotPresent) => unsafe {
                fail_at(
                    "R023",
                    file_ptr,
                    file_len,
                    line,
                    col,
                    &format!("Environment variable '{}' is not set.", name),
                    "Set the variable or check 'env.exists' first.",
                )
            },
            Err(std::env::VarError::NotUnicode(_)) => unsafe {
                fail_at(
                    "R023",
                    file_ptr,
                    file_len,
                    line,
                    col,
                    &format!("Environment variable '{}' is not valid UTF-8.", name),
                    "Set the variable to a UTF-8 value.",
                )
            },
        }
    })
}

/// Allowlisted env presence check; a name outside the allowlist is fatal
/// `R021` (same as the interpreter), not `false`.
///
/// # Safety
/// `name` must be null or a valid live `VeyxonStrObj`.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_env_exists(name: *const VeyxonStrObj) -> u8 {
    ffi_guard(|| {
        // SAFETY: Caller passes valid borrowed string pointer.
        let name = unsafe { str_ref(name) };
        // SAFETY: Placeholder diagnostic location; this ABI carries no span.
        unsafe { env_allowed_or_fail(&name, b"<native-runtime>".as_ptr(), 16, 1, 1) };
        u8::from(std::env::var_os(name.as_ref()).is_some())
    })
}
