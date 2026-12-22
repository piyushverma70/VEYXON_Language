//! Native math and time standard library C-ABI implementations.

use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use veyxon_net_crypto::policy::NetworkPolicy;

use crate::lists::{ListStorage, VeyxonListBox};
use crate::mem::{
    alloc_fatal, alloc_heap_str, fatal_runtime_error, ffi_guard, str_from_raw, str_ref,
    try_reserve_vec_exact, ArcBox, StrHandle, VeyxonStrObj,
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
