//! Native deterministic `Map<K, V>` runtime (`BTreeMap`) with ARC + Copy-on-Write.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::lists::{ListHandle, ListStorage, NativeElemTag, VeyxonListBox};
use crate::mem::{
    alloc_fatal, fatal_runtime_error, ffi_guard, str_from_raw, str_ref, try_reserve_vec_exact,
    write_f32_fmt, write_f64_fmt, ArcBox, StrHandle, VeyxonStrObj,
};
use crate::strings::VeyxonStrBuilder;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeKeyTag {
    I32 = 0,
    String = 1,
    Bool = 2,
    I64 = 3,
}

impl NativeKeyTag {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::I32),
            1 => Some(Self::String),
            2 => Some(Self::Bool),
            3 => Some(Self::I64),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum NativeMapVal {
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
    Bool(bool),
    Str(StrHandle),
    List(ListHandle),
}

impl NativeMapVal {
    /// # Safety
    /// If `tag == NativeElemTag::String`, `raw` must encode a valid borrowed `*const VeyxonStrObj`.
    unsafe fn from_raw(tag: NativeElemTag, raw: u64) -> Self {
        match tag {
            NativeElemTag::I32 => Self::I32(raw as i32),
            NativeElemTag::I64 => Self::I64(raw as i64),
            NativeElemTag::F32 => Self::F32(f32::from_bits(raw as u32)),
            NativeElemTag::F64 => Self::F64(f64::from_bits(raw)),
            NativeElemTag::Bool => Self::Bool(raw != 0),
            NativeElemTag::String => {
                // SAFETY: Valid borrowed string pointer in `raw`.
                let h = unsafe { StrHandle::from_borrowed(raw as usize as *const VeyxonStrObj) };
                Self::Str(h)
            }
            NativeElemTag::List => {
                // SAFETY: Valid borrowed list pointer in `raw`.
                let h = unsafe { ListHandle::from_borrowed(raw as usize as *mut VeyxonListBox) };
                Self::List(h)
            }
        }
    }

    fn to_raw_ret(&self) -> u64 {
        match self {
            NativeMapVal::I32(n) => (*n as u32) as u64,
            NativeMapVal::I64(n) => *n as u64,
            NativeMapVal::F32(n) => u64::from(n.to_bits()),
            NativeMapVal::F64(n) => n.to_bits(),
            NativeMapVal::Bool(b) => u64::from(*b),
            NativeMapVal::Str(h) => h.clone().into_raw() as usize as u64,
            NativeMapVal::List(h) => h.clone().into_raw() as usize as u64,
        }
    }

    fn write_display(&self, out: &mut String) {
        match self {
            NativeMapVal::I32(n) => {
                let _ = write!(out, "{}", n);
            }
            NativeMapVal::I64(n) => {
                let _ = write!(out, "{}", n);
            }
            NativeMapVal::F32(n) => write_f32_fmt(out, *n),
            NativeMapVal::F64(n) => write_f64_fmt(out, *n),
            NativeMapVal::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            NativeMapVal::Str(s) => {
                let _ = write!(out, "{:?}", s.as_str());
            }
            NativeMapVal::List(h) => out.push_str(&h.storage().format_display()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum MapEntries {
    I32(BTreeMap<i32, NativeMapVal>),
    I64(BTreeMap<i64, NativeMapVal>),
    Str(BTreeMap<String, NativeMapVal>),
    Bool(BTreeMap<bool, NativeMapVal>),
}

impl MapEntries {
    fn new(key_tag: NativeKeyTag) -> Self {
        match key_tag {
            NativeKeyTag::I32 => Self::I32(BTreeMap::new()),
            NativeKeyTag::I64 => Self::I64(BTreeMap::new()),
            NativeKeyTag::String => Self::Str(BTreeMap::new()),
            NativeKeyTag::Bool => Self::Bool(BTreeMap::new()),
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::I32(m) => m.len(),
            Self::I64(m) => m.len(),
            Self::Str(m) => m.len(),
            Self::Bool(m) => m.len(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MapStorage {
    pub key_tag: NativeKeyTag,
    pub val_tag: NativeElemTag,
    pub entries: MapEntries,
}

impl MapStorage {
    pub fn format_display(&self) -> String {
        let mut out = String::from("{");
        match &self.entries {
            MapEntries::I32(m) => {
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    let _ = write!(out, "{}: ", k);
                    v.write_display(&mut out);
                }
            }
            MapEntries::I64(m) => {
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    let _ = write!(out, "{}: ", k);
                    v.write_display(&mut out);
                }
            }
            MapEntries::Str(m) => {
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    let _ = write!(out, "{:?}: ", k);
                    v.write_display(&mut out);
                }
            }
            MapEntries::Bool(m) => {
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    let _ = write!(out, "{}: ", k);
                    v.write_display(&mut out);
                }
            }
        }
        out.push('}');
        out
    }
}

pub type VeyxonMapBox = ArcBox<MapStorage>;

fn map_null_handle(op: &str) -> ! {
    fatal_runtime_error(
        "R035",
        "<native-runtime>",
        1,
        1,
        &format!("Null map handle passed to '{}'.", op),
        "Pass a valid live map handle; only release(null) is a no-op.",
    )
}

fn try_owned_str(s: &str) -> Option<String> {
    let mut out = String::new();
    out.try_reserve_exact(s.len()).ok()?;
    out.push_str(s);
    Some(out)
}

#[no_mangle]
pub extern "C" fn veyxon_rt_map_new(key_tag: u8, val_tag: u8) -> *mut VeyxonMapBox {
    ffi_guard(|| {
        let k = NativeKeyTag::from_u8(key_tag).unwrap_or(NativeKeyTag::String);
        let v = NativeElemTag::from_u8(val_tag).unwrap_or(NativeElemTag::I32);
        ArcBox::into_raw(MapStorage {
            key_tag: k,
            val_tag: v,
            entries: MapEntries::new(k),
        })
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_map_retain(map: *const VeyxonMapBox) {
    // SAFETY: Valid live `VeyxonMapBox` or null.
    unsafe { ArcBox::retain(map) };
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_map_release(map: *mut VeyxonMapBox) {
    ffi_guard(|| {
        // SAFETY: Caller transfers one ref or null.
        unsafe { ArcBox::release(map) };
    });
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_map_eq(a: *const VeyxonMapBox, b: *const VeyxonMapBox) -> u8 {
    ffi_guard(|| {
        if a == b {
            return 1;
        }
        if a.is_null() || b.is_null() {
            return 0;
        }
        // SAFETY: Borrowed live maps.
        let ma = unsafe { ArcBox::borrow(a) };
        let mb = unsafe { ArcBox::borrow(b) };
        u8::from(ma == mb)
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_map_set(
    slot: *mut *mut VeyxonMapBox,
    key_raw: u64,
    val_raw: u64,
) {
    ffi_guard(|| {
        if slot.is_null() {
            map_null_handle("map.set");
        }
        // SAFETY: `slot` points to mutable `alloca` slot holding live `VeyxonMapBox`.
        let slot_ref = unsafe { &mut *slot };
        if slot_ref.is_null() {
            map_null_handle("map.set");
        }
        let map = unsafe { ArcBox::ensure_unique(slot_ref) };
        let val = unsafe { NativeMapVal::from_raw(map.val_tag, val_raw) };
        match &mut map.entries {
            MapEntries::I32(m) => {
                m.insert(key_raw as i32, val);
            }
            MapEntries::I64(m) => {
                m.insert(key_raw as i64, val);
            }
            MapEntries::Bool(m) => {
                m.insert(key_raw != 0, val);
            }
            MapEntries::Str(m) => {
                // SAFETY: Caller passes valid borrowed `VeyxonStrObj` pointer packed in `key_raw`.
                let ks = unsafe { str_ref(key_raw as usize as *const VeyxonStrObj) };
                if let Some(existing) = m.get_mut(ks.as_ref()) {
                    *existing = val;
                } else {
                    let key = match try_owned_str(&ks) {
                        Some(k) => k,
                        None => alloc_fatal(),
                    };
                    m.insert(key, val);
                }
            }
        }
    });
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_map_get(
    map: *const VeyxonMapBox,
    key_raw: u64,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> u64 {
    ffi_guard(|| {
        if map.is_null() {
            map_null_handle("map.get");
        }
        // SAFETY: Borrowed live map and key.
        let storage = unsafe { ArcBox::borrow(map) };
        let (found, missing_disp) = match &storage.entries {
            MapEntries::I32(m) => {
                let k = key_raw as i32;
                match m.get(&k) {
                    Some(v) => (Some(v.to_raw_ret()), String::new()),
                    None => (None, k.to_string()),
                }
            }
            MapEntries::I64(m) => {
                let k = key_raw as i64;
                match m.get(&k) {
                    Some(v) => (Some(v.to_raw_ret()), String::new()),
                    None => (None, k.to_string()),
                }
            }
            MapEntries::Bool(m) => {
                let k = key_raw != 0;
                match m.get(&k) {
                    Some(v) => (Some(v.to_raw_ret()), String::new()),
                    None => (None, k.to_string()),
                }
            }
            MapEntries::Str(m) => {
                // SAFETY: Caller passes valid borrowed `VeyxonStrObj` pointer packed in `key_raw`.
                let ks = unsafe { str_ref(key_raw as usize as *const VeyxonStrObj) };
                match m.get(ks.as_ref()) {
                    Some(v) => (Some(v.to_raw_ret()), String::new()),
                    None => (None, format!("{:?}", ks.as_ref())),
                }
            }
        };
        if let Some(ret) = found {
            return ret;
        }
        // SAFETY: Valid diagnostic slice.
        let file = unsafe { str_from_raw(file_ptr, file_len) };
        fatal_runtime_error(
            "R016",
            &file,
            line,
            col,
            &format!("Key {} was not found in the map.", missing_disp),
            "Check 'map.contains(m, key)' before calling 'map.get(m, key)'.",
        );
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_map_contains(map: *const VeyxonMapBox, key_raw: u64) -> u8 {
    ffi_guard(|| {
        if map.is_null() {
            map_null_handle("map.contains");
        }
        // SAFETY: Borrowed live map and key.
        let storage = unsafe { ArcBox::borrow(map) };
        let present = match &storage.entries {
            MapEntries::I32(m) => m.contains_key(&(key_raw as i32)),
            MapEntries::I64(m) => m.contains_key(&(key_raw as i64)),
            MapEntries::Bool(m) => m.contains_key(&(key_raw != 0)),
            MapEntries::Str(m) => {
                // SAFETY: Caller passes valid borrowed `VeyxonStrObj` pointer packed in `key_raw`.
                let ks = unsafe { str_ref(key_raw as usize as *const VeyxonStrObj) };
                m.contains_key(ks.as_ref())
            }
        };
        u8::from(present)
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_map_remove(slot: *mut *mut VeyxonMapBox, key_raw: u64) -> u8 {
    ffi_guard(|| {
        if slot.is_null() {
            map_null_handle("map.remove");
        }
        // SAFETY: `slot` points to mutable `alloca` slot holding live `VeyxonMapBox`.
        let slot_ref = unsafe { &mut *slot };
        if slot_ref.is_null() {
            map_null_handle("map.remove");
        }
        let map = unsafe { ArcBox::ensure_unique(slot_ref) };
        let removed = match &mut map.entries {
            MapEntries::I32(m) => m.remove(&(key_raw as i32)).is_some(),
            MapEntries::I64(m) => m.remove(&(key_raw as i64)).is_some(),
            MapEntries::Bool(m) => m.remove(&(key_raw != 0)).is_some(),
            MapEntries::Str(m) => {
                // SAFETY: Caller passes valid borrowed `VeyxonStrObj` pointer packed in `key_raw`.
                let ks = unsafe { str_ref(key_raw as usize as *const VeyxonStrObj) };
                m.remove(ks.as_ref()).is_some()
            }
        };
        u8::from(removed)
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_map_length(
    map: *const VeyxonMapBox,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> i32 {
    ffi_guard(|| {
        if map.is_null() {
            map_null_handle("map.length");
        }
        // SAFETY: Borrowed live map.
        let storage = unsafe { ArcBox::borrow(map) };
        match i32::try_from(storage.entries.len()) {
            Ok(n) => n,
            Err(_) => {
                // SAFETY: Valid diagnostic slice.
                let file = unsafe { str_from_raw(file_ptr, file_len) };
                fatal_runtime_error(
                    "R005",
                    &file,
                    line,
                    col,
                    "Map length exceeds i32 range.",
                    "Use a smaller map.",
                );
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_map_keys(map: *const VeyxonMapBox) -> *mut VeyxonListBox {
    ffi_guard(|| {
        if map.is_null() {
            map_null_handle("map.keys");
        }
        // SAFETY: Borrowed live map.
        let storage = unsafe { ArcBox::borrow(map) };
        let list = match &storage.entries {
            MapEntries::I32(m) => {
                let mut out = Vec::new();
                if !try_reserve_vec_exact(&mut out, m.len()) {
                    alloc_fatal();
                }
                out.extend(m.keys().copied());
                ListStorage::I32(out)
            }
            MapEntries::I64(m) => {
                let mut out = Vec::new();
                if !try_reserve_vec_exact(&mut out, m.len()) {
                    alloc_fatal();
                }
                out.extend(m.keys().copied());
                ListStorage::I64(out)
            }
            MapEntries::Bool(m) => {
                let mut out = Vec::new();
                if !try_reserve_vec_exact(&mut out, m.len()) {
                    alloc_fatal();
                }
                out.extend(m.keys().copied());
                ListStorage::Bool(out)
            }
            MapEntries::Str(m) => {
                let mut out = Vec::new();
                if !try_reserve_vec_exact(&mut out, m.len()) {
                    alloc_fatal();
                }
                for s in m.keys() {
                    out.push(StrHandle::from_str(s));
                }
                ListStorage::Str(out)
            }
        };
        ArcBox::into_raw(list)
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_map_values(map: *const VeyxonMapBox) -> *mut VeyxonListBox {
    ffi_guard(|| {
        if map.is_null() {
            map_null_handle("map.values");
        }
        // SAFETY: Borrowed live map.
        let storage = unsafe { ArcBox::borrow(map) };
        fn collect_vals<'a>(
            len: usize,
            val_tag: NativeElemTag,
            vals: impl Iterator<Item = &'a NativeMapVal>,
        ) -> ListStorage {
            match val_tag {
                NativeElemTag::I32 => {
                    let mut out = Vec::new();
                    if !try_reserve_vec_exact(&mut out, len) {
                        alloc_fatal();
                    }
                    out.extend(vals.filter_map(|v| match v {
                        NativeMapVal::I32(n) => Some(*n),
                        _ => None,
                    }));
                    ListStorage::I32(out)
                }
                NativeElemTag::F64 => {
                    let mut out = Vec::new();
                    if !try_reserve_vec_exact(&mut out, len) {
                        alloc_fatal();
                    }
                    out.extend(vals.filter_map(|v| match v {
                        NativeMapVal::F64(n) => Some(*n),
                        _ => None,
                    }));
                    ListStorage::F64(out)
                }
                NativeElemTag::I64 => {
                    let mut out = Vec::new();
                    if !try_reserve_vec_exact(&mut out, len) {
                        alloc_fatal();
                    }
                    out.extend(vals.filter_map(|v| match v {
                        NativeMapVal::I64(n) => Some(*n),
                        _ => None,
                    }));
                    ListStorage::I64(out)
                }
                NativeElemTag::F32 => {
                    let mut out = Vec::new();
                    if !try_reserve_vec_exact(&mut out, len) {
                        alloc_fatal();
                    }
                    out.extend(vals.filter_map(|v| match v {
                        NativeMapVal::F32(n) => Some(*n),
                        _ => None,
                    }));
                    ListStorage::F32(out)
                }
                NativeElemTag::Bool => {
                    let mut out = Vec::new();
                    if !try_reserve_vec_exact(&mut out, len) {
                        alloc_fatal();
                    }
                    out.extend(vals.filter_map(|v| match v {
                        NativeMapVal::Bool(b) => Some(*b),
                        _ => None,
                    }));
                    ListStorage::Bool(out)
                }
                NativeElemTag::List => {
                    let mut out = Vec::new();
                    if !try_reserve_vec_exact(&mut out, len) {
                        alloc_fatal();
                    }
                    for v in vals {
                        if let NativeMapVal::List(h) = v {
                            out.push(h.clone());
                        }
                    }
                    ListStorage::List(out)
                }
                NativeElemTag::String => {
                    let mut out = Vec::new();
                    if !try_reserve_vec_exact(&mut out, len) {
                        alloc_fatal();
                    }
                    for v in vals {
                        if let NativeMapVal::Str(s) = v {
                            out.push(s.clone());
                        }
                    }
                    ListStorage::Str(out)
                }
            }
        }
        let list = match &storage.entries {
            MapEntries::I32(m) => collect_vals(m.len(), storage.val_tag, m.values()),
            MapEntries::I64(m) => collect_vals(m.len(), storage.val_tag, m.values()),
            MapEntries::Str(m) => collect_vals(m.len(), storage.val_tag, m.values()),
            MapEntries::Bool(m) => collect_vals(m.len(), storage.val_tag, m.values()),
        };
        ArcBox::into_raw(list)
    })
}

#[no_mangle]
pub unsafe extern "C" fn veyxon_rt_sb_push_map(
    sb: *mut VeyxonStrBuilder,
    map: *const VeyxonMapBox,
) {
    ffi_guard(|| {
        if sb.is_null() || map.is_null() {
            return;
        }
        // SAFETY: Valid live builder and map.
        let text = unsafe { ArcBox::borrow(map) }.format_display();
        // SAFETY: Exclusive mutable builder access.
        unsafe { (*sb).buf.push_str(&text) };
    });
}
