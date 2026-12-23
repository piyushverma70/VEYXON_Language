//! Native homogeneous `List<T>` runtime with ARC + Copy-on-Write.

use crate::mem::{
    alloc_fatal, fatal_runtime_error, ffi_guard, format_f32, format_f64, str_from_raw, str_ref,
    try_reserve_vec_exact, ArcBox, StrHandle, VeyxonStrObj,
};
use crate::strings::VeyxonStrBuilder;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeElemTag {
    I32 = 0,
    F64 = 1,
    Bool = 2,
    String = 3,
    I64 = 4,
    F32 = 5,
    /// Nested list element (`List<List<T>>`); payload is a list pointer.
    List = 6,
}

impl NativeElemTag {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::I32),
            1 => Some(Self::F64),
            2 => Some(Self::Bool),
            3 => Some(Self::String),
            4 => Some(Self::I64),
            5 => Some(Self::F32),
            6 => Some(Self::List),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ListStorage {
    I32(Vec<i32>),
    I64(Vec<i64>),
    F32(Vec<f32>),
    F64(Vec<f64>),
    Bool(Vec<bool>),
    Str(Vec<StrHandle>),
    List(Vec<ListHandle>),
}

/// Owned ARC handle to a nested list, mirroring `StrHandle` semantics.
pub struct ListHandle(*mut VeyxonListBox);

impl ListHandle {
    /// # Safety
    /// `p` must be a valid live `VeyxonListBox` pointer (or null, treated
    /// as an empty i32 list); its refcount will be incremented.
    pub unsafe fn from_borrowed(p: *mut VeyxonListBox) -> Self {
        if p.is_null() {
            return Self(ArcBox::into_raw(ListStorage::I32(Vec::new())));
        }
        // SAFETY: Caller guarantees `p` is live.
        unsafe { ArcBox::retain(p) };
        Self(p)
    }

    pub fn into_raw(self) -> *mut VeyxonListBox {
        let md = std::mem::ManuallyDrop::new(self);
        md.0
    }

    pub fn storage(&self) -> &ListStorage {
        // SAFETY: Handle owns a strong reference while alive.
        unsafe { ArcBox::borrow(self.0) }
    }
}

impl Clone for ListHandle {
    fn clone(&self) -> Self {
        // SAFETY: `self.0` is live for `&self`.
        unsafe { ArcBox::retain(self.0) };
        Self(self.0)
    }
}

impl Drop for ListHandle {
    fn drop(&mut self) {
        // SAFETY: Releases this handle's owned reference.
        unsafe { ArcBox::release(self.0) };
    }
}

impl std::fmt::Debug for ListHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ListHandle({})", self.storage().format_display())
    }
}

impl PartialEq for ListHandle {
    fn eq(&self, other: &Self) -> bool {
        self.storage() == other.storage()
    }
}

impl ListStorage {
    pub fn try_new(tag: NativeElemTag, cap: usize) -> Result<Self, ()> {
        fn empty_with_cap<T>(cap: usize) -> Result<Vec<T>, ()> {
            let mut v = Vec::new();
            if try_reserve_vec_exact(&mut v, cap) {
                Ok(v)
            } else {
                Err(())
            }
        }
        match tag {
            NativeElemTag::I32 => Ok(Self::I32(empty_with_cap(cap)?)),
            NativeElemTag::I64 => Ok(Self::I64(empty_with_cap(cap)?)),
            NativeElemTag::F32 => Ok(Self::F32(empty_with_cap(cap)?)),
            NativeElemTag::F64 => Ok(Self::F64(empty_with_cap(cap)?)),
            NativeElemTag::Bool => Ok(Self::Bool(empty_with_cap(cap)?)),
            NativeElemTag::String => Ok(Self::Str(empty_with_cap(cap)?)),
            NativeElemTag::List => Ok(Self::List(empty_with_cap(cap)?)),
        }
    }

    pub fn new(tag: NativeElemTag, cap: usize) -> Self {
        Self::try_new(tag, cap).unwrap_or_else(|_| alloc_fatal())
    }

    pub fn len(&self) -> usize {
        match self {
            ListStorage::I32(v) => v.len(),
            ListStorage::I64(v) => v.len(),
            ListStorage::F32(v) => v.len(),
            ListStorage::F64(v) => v.len(),
            ListStorage::Bool(v) => v.len(),
            ListStorage::Str(v) => v.len(),
            ListStorage::List(v) => v.len(),
        }
    }

    pub fn format_display(&self) -> String {
        let mut parts = Vec::with_capacity(self.len());
        match self {
            ListStorage::I32(v) => {
                for n in v {
                    parts.push(n.to_string());
                }
            }
            ListStorage::I64(v) => {
                for n in v {
                    parts.push(n.to_string());
                }
            }
            ListStorage::F32(v) => {
                for n in v {
                    parts.push(format_f32(*n));
                }
            }
            ListStorage::F64(v) => {
                for n in v {
                    parts.push(format_f64(*n));
                }
            }
            ListStorage::Bool(v) => {
                for b in v {
                    parts.push(if *b { "true" } else { "false" }.to_string());
                }
            }
            ListStorage::Str(v) => {
                for s in v {
                    parts.push(format!("{:?}", s.as_str()));
                }
            }
            ListStorage::List(v) => {
                for inner in v {
                    parts.push(inner.storage().format_display());
                }
            }
        }
        format!("[{}]", parts.join(", "))
    }

    fn push_raw(&mut self, raw: u64) -> bool {
        match self {
            ListStorage::I32(v) => {
                if !try_reserve_vec_exact(v, 1) {
                    return false;
                }
                v.push(raw as i32);
            }
            ListStorage::F64(v) => {
                if !try_reserve_vec_exact(v, 1) {
                    return false;
                }
                v.push(f64::from_bits(raw));
            }
            ListStorage::Bool(v) => {
                if !try_reserve_vec_exact(v, 1) {
                    return false;
                }
                v.push(raw != 0);
            }
            ListStorage::Str(v) => {
                if !try_reserve_vec_exact(v, 1) {
                    return false;
                }
                // SAFETY: Caller passes valid borrowed `VeyxonStrObj` pointer packed in `raw`.
                let h = unsafe { StrHandle::from_borrowed(raw as usize as *const VeyxonStrObj) };
                v.push(h);
            }
            ListStorage::I64(v) => {
                if !try_reserve_vec_exact(v, 1) {
                    return false;
                }
                v.push(raw as i64);
            }
            ListStorage::F32(v) => {
                if !try_reserve_vec_exact(v, 1) {
                    return false;
                }
                v.push(f32::from_bits(raw as u32));
            }
            ListStorage::List(v) => {
                if !try_reserve_vec_exact(v, 1) {
                    return false;
                }
                // SAFETY: Caller passes valid borrowed list pointer packed in `raw`.
                let h = unsafe { ListHandle::from_borrowed(raw as usize as *mut VeyxonListBox) };
                v.push(h);
            }
        }
        true
    }

    fn get_raw(&self, idx: usize) -> u64 {
        match self {
            ListStorage::I32(v) => (v[idx] as u32) as u64,
            ListStorage::I64(v) => v[idx] as u64,
            ListStorage::F32(v) => u64::from(v[idx].to_bits()),
            ListStorage::F64(v) => v[idx].to_bits(),
            ListStorage::Bool(v) => u64::from(v[idx]),
            ListStorage::Str(v) => v[idx].clone().into_raw() as usize as u64,
            ListStorage::List(v) => v[idx].clone().into_raw() as usize as u64,
        }
    }

    fn set_raw(&mut self, idx: usize, raw: u64) {
        match self {
            ListStorage::I32(v) => v[idx] = raw as i32,
            ListStorage::I64(v) => v[idx] = raw as i64,
            ListStorage::F32(v) => v[idx] = f32::from_bits(raw as u32),
            ListStorage::F64(v) => v[idx] = f64::from_bits(raw),
            ListStorage::Bool(v) => v[idx] = raw != 0,
            ListStorage::Str(v) => {
                // SAFETY: Caller passes valid borrowed `VeyxonStrObj` pointer packed in `raw`.
                v[idx] = unsafe { StrHandle::from_borrowed(raw as usize as *const VeyxonStrObj) };
            }
            ListStorage::List(v) => {
                // SAFETY: Caller passes valid borrowed list pointer packed in `raw`.
                v[idx] = unsafe { ListHandle::from_borrowed(raw as usize as *mut VeyxonListBox) };
            }
        }
    }

    fn pop_raw(&mut self) -> Option<u64> {
        match self {
            ListStorage::I32(v) => v.pop().map(|x| (x as u32) as u64),
            ListStorage::I64(v) => v.pop().map(|x| x as u64),
            ListStorage::F32(v) => v.pop().map(|x| u64::from(x.to_bits())),
            ListStorage::F64(v) => v.pop().map(f64::to_bits),
            ListStorage::Bool(v) => v.pop().map(u64::from),
            ListStorage::Str(v) => v.pop().map(|h| h.into_raw() as usize as u64),
            ListStorage::List(v) => v.pop().map(|h| h.into_raw() as usize as u64),
        }
    }

    fn reverse_in_place(&mut self) {
        match self {
            ListStorage::I32(v) => v.reverse(),
            ListStorage::I64(v) => v.reverse(),
            ListStorage::F32(v) => v.reverse(),
            ListStorage::F64(v) => v.reverse(),
            ListStorage::Bool(v) => v.reverse(),
            ListStorage::Str(v) => v.reverse(),
            ListStorage::List(v) => v.reverse(),
        }
    }

    /// Deep-equality membership test against a packed element (same packing
    /// as `push_raw`). Strings compare by bytes, nested lists recursively by
    /// storage equality, and floats with `==` (so NaN never matches and
    /// `-0.0` matches `0.0`).
    fn contains_raw(&self, raw: u64) -> bool {
        match self {
            ListStorage::I32(v) => v.contains(&(raw as i32)),
            ListStorage::I64(v) => v.contains(&(raw as i64)),
            ListStorage::F32(v) => {
                let needle = f32::from_bits(raw as u32);
                v.iter().any(|x| *x == needle)
            }
            ListStorage::F64(v) => {
                let needle = f64::from_bits(raw);
                v.iter().any(|x| *x == needle)
            }
            ListStorage::Bool(v) => v.contains(&(raw != 0)),
            ListStorage::Str(v) => {
                // SAFETY: Caller passes valid borrowed `VeyxonStrObj` pointer
                // packed in `raw` (null is treated as the empty string).
                let needle = unsafe { str_ref(raw as usize as *const VeyxonStrObj) };
                v.iter().any(|s| s.as_str().as_bytes() == needle.as_bytes())
            }
            ListStorage::List(v) => {
                let needle_ptr = raw as usize as *mut VeyxonListBox;
                if needle_ptr.is_null() {
                    // Defensive: a null nested list is an empty list.
                    return v.iter().any(|inner| inner.storage().len() == 0);
                }
                // SAFETY: Caller passes a valid borrowed list pointer packed
                // in `raw`; it stays live for the duration of the call.
                let needle = unsafe { ArcBox::borrow(needle_ptr) };
                v.iter().any(|inner| inner.storage() == needle)
            }
        }
    }

    fn remove_raw(&mut self, idx: usize) -> u64 {
        match self {
            ListStorage::I32(v) => (v.remove(idx) as u32) as u64,
            ListStorage::I64(v) => v.remove(idx) as u64,
            ListStorage::F32(v) => u64::from(v.remove(idx).to_bits()),
            ListStorage::F64(v) => v.remove(idx).to_bits(),
            ListStorage::Bool(v) => u64::from(v.remove(idx)),
            ListStorage::Str(v) => v.remove(idx).into_raw() as usize as u64,
            ListStorage::List(v) => v.remove(idx).into_raw() as usize as u64,
        }
    }
}

pub type VeyxonListBox = ArcBox<ListStorage>;

fn alloc_null_handle(op: &str) -> ! {
    fatal_runtime_error(
        "R035",
        "<native-runtime>",
        1,
        1,
        &format!("Null list handle passed to '{}'.", op),
        "Pass a valid live list handle; only release(null) is a no-op.",
    )
}

fn check_index_bounds(
    idx: i32,
    len: usize,
    op_name: Option<&str>,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> usize {
    // SAFETY: Caller guarantees readable file slice.
    let file = unsafe { str_from_raw(file_ptr, file_len) };
    if idx < 0 {
        let msg = match op_name {
            Some(op) => format!("Negative index '{}' in '{}' is not supported.", idx, op),
            None => format!("Negative list index '{}' is not supported.", idx),
        };
        fatal_runtime_error(
            "R013",
            &file,
            line,
            col,
            &msg,
            "Use a zero-based non-negative index (0 or greater).",
        );
    }
    let u = idx as usize;
    if u >= len {
        let msg = match op_name {
            Some(op) => format!(
                "Index {} is out of bounds for '{}' (length {}).",
                idx, op, len
            ),
            None => format!(
                "List index {} is out of bounds for list of length {}.",
                idx, len
            ),
        };
        let hint = if len == 0 {
            "The list is empty; no valid indexes exist.".to_string()
        } else {
            format!("Use an index between 0 and {}.", len - 1)
        };
        fatal_runtime_error("R013", &file, line, col, &msg, &hint);
    }
    u
}

#[no_mangle]
pub extern "C" fn veyxon_rt_list_new(elem_tag: u8, cap: usize) -> *mut VeyxonListBox {
    ffi_guard(|| {
        let tag = NativeElemTag::from_u8(elem_tag).unwrap_or(NativeElemTag::I32);
        let storage = ListStorage::try_new(tag, cap).unwrap_or_else(|_| alloc_fatal());
        ArcBox::into_raw(storage)
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_list_retain(list: *const VeyxonListBox) {
    // SAFETY: Caller guarantees valid live `VeyxonListBox` or null.
    unsafe { ArcBox::retain(list) };
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_list_release(list: *mut VeyxonListBox) {
    ffi_guard(|| {
        // SAFETY: Caller transfers one reference or null.
        unsafe { ArcBox::release(list) };
    });
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_list_eq(a: *const VeyxonListBox, b: *const VeyxonListBox) -> u8 {
    ffi_guard(|| {
        if a.is_null() || b.is_null() {
            return u8::from(a.is_null() && b.is_null());
        }
        // SAFETY: Borrowed live lists.
        let la = unsafe { ArcBox::borrow(a) };
        let lb = unsafe { ArcBox::borrow(b) };
        u8::from(la == lb)
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_list_length(
    list: *const VeyxonListBox,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> i32 {
    ffi_guard(|| {
        if list.is_null() {
            alloc_null_handle("list.length");
        }
        // SAFETY: Borrowed live list.
        let storage = unsafe { ArcBox::borrow(list) };
        match i32::try_from(storage.len()) {
            Ok(n) => n,
            Err(_) => {
                // SAFETY: Valid diagnostic slice.
                let file = unsafe { str_from_raw(file_ptr, file_len) };
                fatal_runtime_error(
                    "R005",
                    &file,
                    line,
                    col,
                    "List length exceeds i32 range.",
                    "Use a shorter list.",
                );
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_list_get(
    list: *const VeyxonListBox,
    idx: i32,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> u64 {
    ffi_guard(|| {
        if list.is_null() {
            alloc_null_handle("list.get");
        }
        // SAFETY: Borrowed live list.
        let storage = unsafe { ArcBox::borrow(list) };
        let u = check_index_bounds(idx, storage.len(), None, file_ptr, file_len, line, col);
        storage.get_raw(u)
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_list_push(slot: *mut *mut VeyxonListBox, raw_val: u64) {
    ffi_guard(|| {
        // SAFETY: `slot` points to mutable `alloca` slot holding live `VeyxonListBox`.
        if slot.is_null() {
            alloc_null_handle("list.push");
        }
        let slot_ref = unsafe { &mut *slot };
        if slot_ref.is_null() {
            alloc_null_handle("list.push");
        }
        let storage = unsafe { ArcBox::ensure_unique(slot_ref) };
        if !storage.push_raw(raw_val) {
            alloc_fatal();
        }
    });
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_list_set(
    slot: *mut *mut VeyxonListBox,
    idx: i32,
    raw_val: u64,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) {
    ffi_guard(|| {
        if slot.is_null() {
            alloc_null_handle("list.set");
        }
        // SAFETY: `slot` points to mutable `alloca` slot holding live `VeyxonListBox`.
        let slot_ref = unsafe { &mut *slot };
        if slot_ref.is_null() {
            alloc_null_handle("list.set");
        }
        let storage = unsafe { ArcBox::ensure_unique(slot_ref) };
        let u = check_index_bounds(idx, storage.len(), None, file_ptr, file_len, line, col);
        storage.set_raw(u, raw_val);
    });
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_list_pop(
    slot: *mut *mut VeyxonListBox,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> u64 {
    ffi_guard(|| {
        if slot.is_null() {
            alloc_null_handle("list.pop");
        }
        // SAFETY: `slot` points to mutable `alloca` slot holding live `VeyxonListBox`.
        let slot_ref = unsafe { &mut *slot };
        if slot_ref.is_null() {
            alloc_null_handle("list.pop");
        }
        let storage = unsafe { ArcBox::ensure_unique(slot_ref) };
        match storage.pop_raw() {
            Some(v) => v,
            None => {
                // SAFETY: Valid diagnostic slice.
                let file = unsafe { str_from_raw(file_ptr, file_len) };
                fatal_runtime_error(
                    "R013",
                    &file,
                    line,
                    col,
                    "Cannot pop from an empty list.",
                    "Check 'list.length(items) > 0' before calling 'list.pop(items)'.",
                );
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_list_remove(
    slot: *mut *mut VeyxonListBox,
    idx: i32,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> u64 {
    ffi_guard(|| {
        if slot.is_null() {
            alloc_null_handle("list.remove");
        }
        // SAFETY: `slot` points to mutable `alloca` slot holding live `VeyxonListBox`.
        let slot_ref = unsafe { &mut *slot };
        if slot_ref.is_null() {
            alloc_null_handle("list.remove");
        }
        let storage = unsafe { ArcBox::ensure_unique(slot_ref) };
        let u = check_index_bounds(
            idx,
            storage.len(),
            Some("list.remove"),
            file_ptr,
            file_len,
            line,
            col,
        );
        storage.remove_raw(u)
    })
}

/// Reverse a list in place, detaching from shared aliases first (COW).
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_list_reverse(slot: *mut *mut VeyxonListBox) {
    ffi_guard(|| {
        if slot.is_null() {
            alloc_null_handle("list.reverse");
        }
        // SAFETY: `slot` points to mutable `alloca` slot holding live `VeyxonListBox`.
        let slot_ref = unsafe { &mut *slot };
        if slot_ref.is_null() {
            alloc_null_handle("list.reverse");
        }
        let storage = unsafe { ArcBox::ensure_unique(slot_ref) };
        storage.reverse_in_place();
    });
}

/// Deep-equality membership test; `raw_val` uses the `list.push` packing.
#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_list_contains(list: *const VeyxonListBox, raw_val: u64) -> u8 {
    ffi_guard(|| {
        if list.is_null() {
            alloc_null_handle("list.contains");
        }
        // SAFETY: Borrowed live list; `raw_val` packing matches its element type.
        let storage = unsafe { ArcBox::borrow(list) };
        u8::from(storage.contains_raw(raw_val))
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_sb_push_list(
    sb: *mut VeyxonStrBuilder,
    list: *const VeyxonListBox,
) {
    ffi_guard(|| {
        if sb.is_null() || list.is_null() {
            return;
        }
        // SAFETY: Valid live builder and list.
        let text = unsafe { ArcBox::borrow(list) }.format_display();
        // SAFETY: Exclusive mutable builder access.
        unsafe { (*sb).buf.push_str(&text) };
    });
}
