//! Modular C-ABI native runtime for VEYXON executables (Milestone 7.3).
//!
//! Covers buffered stdout/diagnostics, immortal & ARC UTF-8 strings, ARC+COW
//! homogeneous `List<T>`, ARC+COW deterministic `Map<K, V>`, and standard library helpers.

pub mod lists;
pub mod maps;
pub mod mem;
pub mod stdlib;
pub mod strings;
pub mod tensors;

pub use lists::ListHandle;
use lists::VeyxonListBox;
use maps::VeyxonMapBox;
pub use mem::{
    fatal_runtime_error, format_f32, format_f64, format_runtime_error, veyxon_rt_live_allocs,
    ArcBox, StrHandle, VeyxonStrObj, IMMORTAL_RC,
};
use mem::{
    ffi_guard, flush_stdout_safe, init_stdout_buf, str_from_raw, str_ref, write_f32_line_safe,
    write_f64_line_safe, write_i32_line_safe, write_i64_line_safe, write_line_safe,
};

#[no_mangle]
pub extern "C" fn veyxon_rt_init() {
    ffi_guard(|| {
        init_stdout_buf();
        if let Err(e) = veyxon_tensor::configure_budget_from_env() {
            fatal_runtime_error(e.code, "<native-runtime>", 1, 1, &e.message, &e.hint);
        }
    });
}

#[no_mangle]
pub extern "C" fn veyxon_rt_shutdown() {
    ffi_guard(flush_stdout_safe);
}

#[no_mangle]
pub extern "C" fn veyxon_rt_show_i32(val: i32) {
    ffi_guard(|| write_i32_line_safe(val));
}

#[no_mangle]
pub extern "C" fn veyxon_rt_show_i64(val: i64) {
    ffi_guard(|| write_i64_line_safe(val));
}

#[no_mangle]
pub extern "C" fn veyxon_rt_show_f32(val: f32) {
    ffi_guard(|| write_f32_line_safe(val));
}

#[no_mangle]
pub extern "C" fn veyxon_rt_show_f64(val: f64) {
    ffi_guard(|| write_f64_line_safe(val));
}

#[no_mangle]
pub extern "C" fn veyxon_rt_show_bool(val: u8) {
    ffi_guard(|| write_line_safe(if val != 0 { "true" } else { "false" }));
}

/// Print a `VeyxonStrObj` followed by a newline.
///
/// # Safety
/// `s` must be null or point to a valid static or live heap `VeyxonStrObj`.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_show_str(s: *const VeyxonStrObj) {
    ffi_guard(|| {
        // SAFETY: Caller passes valid borrowed string pointer.
        let text = unsafe { str_ref(s) };
        write_line_safe(&text);
    });
}

/// Print a `VeyxonListBox` in VEYXON display syntax (`[a, b, ...]`).
///
/// # Safety
/// `list` must point to a valid live `VeyxonListBox`.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_show_list(list: *const VeyxonListBox) {
    ffi_guard(|| {
        if list.is_null() {
            write_line_safe("[]");
            return;
        }
        // SAFETY: Borrowed live list.
        let text = unsafe { ArcBox::borrow(list) }.format_display();
        write_line_safe(&text);
    });
}

/// Print a `VeyxonMapBox` in VEYXON display syntax (`{k: v, ...}`).
///
/// # Safety
/// `map` must point to a valid live `VeyxonMapBox`.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_show_map(map: *const VeyxonMapBox) {
    ffi_guard(|| {
        if map.is_null() {
            write_line_safe("{}");
            return;
        }
        // SAFETY: Borrowed live map.
        let text = unsafe { ArcBox::borrow(map) }.format_display();
        write_line_safe(&text);
    });
}

/// Report a division or remainder by zero error (`R006`) and terminate.
///
/// # Safety
/// `file_ptr` (when `file_len > 0`) must point to `file_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_trap_div_zero(
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
    is_mod: u8,
) -> ! {
    // SAFETY: Caller upholds C-ABI slice contract.
    let file = unsafe { str_from_raw(file_ptr, file_len) };
    let (msg, hint) = if is_mod != 0 {
        (
            "Remainder by zero.",
            "Ensure the divisor is not zero before using '%'.",
        )
    } else {
        (
            "Division by zero.",
            "Ensure the divisor is not zero before dividing.",
        )
    };
    fatal_runtime_error("R006", &file, line, col, msg, hint)
}

/// Report an integer overflow error (`R005`) and terminate.
///
/// # Safety
/// `file_ptr` and `op_ptr` must be valid for `file_len` and `op_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_trap_overflow(
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
    op_ptr: *const u8,
    op_len: usize,
) -> ! {
    // SAFETY: Caller upholds C-ABI slice contracts.
    let file = unsafe { str_from_raw(file_ptr, file_len) };
    let op = unsafe { str_from_raw(op_ptr, op_len) };
    let msg = format!("Integer overflow in '{}' operation.", op);
    fatal_runtime_error(
        "R005",
        &file,
        line,
        col,
        &msg,
        "Result exceeds the integer range for its type (i32/i64).",
    )
}

/// Report a structured runtime panic and terminate cleanly.
///
/// # Safety
/// Pointer/length pairs for `code`, `file`, and `msg` must point to readable bytes.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_panic(
    code_ptr: *const u8,
    code_len: usize,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
    msg_ptr: *const u8,
    msg_len: usize,
) -> ! {
    // SAFETY: Caller upholds C-ABI slice contracts.
    let code = unsafe { str_from_raw(code_ptr, code_len) };
    let file = unsafe { str_from_raw(file_ptr, file_len) };
    let msg = unsafe { str_from_raw(msg_ptr, msg_len) };
    fatal_runtime_error(
        &code,
        &file,
        line,
        col,
        &msg,
        "Check the reported source location for invalid runtime state.",
    )
}
