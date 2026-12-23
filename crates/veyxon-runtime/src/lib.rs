pub mod core_std;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::ops::Deref;
use std::rc::Rc;

use veyxon_diag::{Diagnostic, Span};
use veyxon_syntax::{Param, Stmt};
use veyxon_tensor::Tensor;

/// Thread-local development/test instrumentation for collection allocations and copies.
/// Disabled by default so normal CLI/release execution incurs zero counter mutation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemoryStats {
    pub lists_allocated: usize,
    pub maps_allocated: usize,
    pub lists_dropped: usize,
    pub maps_dropped: usize,
    pub live_lists: usize,
    pub live_maps: usize,
    pub detach_clones: usize,
    pub detach_reuses: usize,
}

thread_local! {
    static TRACK_ENABLED: Cell<bool> = const { Cell::new(false) };
    static MEM_STATS: Cell<MemoryStats> = const { Cell::new(MemoryStats {
        lists_allocated: 0,
        maps_allocated: 0,
        lists_dropped: 0,
        maps_dropped: 0,
        live_lists: 0,
        live_maps: 0,
        detach_clones: 0,
        detach_reuses: 0,
    }) };
}

pub fn set_memory_tracking(enabled: bool) {
    TRACK_ENABLED.with(|f| f.set(enabled));
}

pub fn reset_memory_stats() {
    MEM_STATS.with(|s| s.set(MemoryStats::default()));
}

pub fn memory_stats() -> MemoryStats {
    MEM_STATS.with(|s| s.get())
}

#[inline]
fn record_mem(f: impl FnOnce(&mut MemoryStats)) {
    TRACK_ENABLED.with(|enabled| {
        if enabled.get() {
            MEM_STATS.with(|s| {
                let mut stats = s.get();
                f(&mut stats);
                s.set(stats);
            });
        }
    });
}

/// Zero-sized instrumented `RefCell` wrapper for `List` and `Map` heap storage.
#[derive(Debug, PartialEq)]
pub struct TrackedCell<T, const IS_MAP: bool>(RefCell<T>);

impl<T, const IS_MAP: bool> TrackedCell<T, IS_MAP> {
    fn new(inner: T) -> Self {
        record_mem(|s| {
            if IS_MAP {
                s.maps_allocated += 1;
                s.live_maps += 1;
            } else {
                s.lists_allocated += 1;
                s.live_lists += 1;
            }
        });
        Self(RefCell::new(inner))
    }
}

impl<T, const IS_MAP: bool> Deref for TrackedCell<T, IS_MAP> {
    type Target = RefCell<T>;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T, const IS_MAP: bool> Drop for TrackedCell<T, IS_MAP> {
    fn drop(&mut self) {
        record_mem(|s| {
            if IS_MAP {
                s.maps_dropped += 1;
                s.live_maps = s.live_maps.saturating_sub(1);
            } else {
                s.lists_dropped += 1;
                s.live_lists = s.live_lists.saturating_sub(1);
            }
        });
    }
}

/// Deterministic key type for `Map<K, V>` (`BTreeMap` requires `Ord`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MapKey {
    Int(i32),
    Int64(i64),
    String(String),
    Bool(bool),
}

impl MapKey {
    pub fn from_value(val: &Value) -> Option<Self> {
        match val {
            Value::Int(n) => Some(Self::Int(*n)),
            Value::Int64(n) => Some(Self::Int64(*n)),
            Value::String(s) => Some(Self::String(s.clone())),
            Value::Bool(b) => Some(Self::Bool(*b)),
            _ => None,
        }
    }

    pub fn to_value(&self) -> Value {
        match self {
            MapKey::Int(n) => Value::Int(*n),
            MapKey::Int64(n) => Value::Int64(*n),
            MapKey::String(s) => Value::String(s.clone()),
            MapKey::Bool(b) => Value::Bool(*b),
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            MapKey::Int(_) => "i32",
            MapKey::Int64(_) => "i64",
            MapKey::String(_) => "String",
            MapKey::Bool(_) => "Bool",
        }
    }
}

impl fmt::Display for MapKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MapKey::Int(n) => write!(f, "{}", n),
            MapKey::Int64(n) => write!(f, "{}", n),
            MapKey::String(s) => write!(f, "{:?}", s),
            MapKey::Bool(b) => write!(f, "{}", b),
        }
    }
}

/// Runtime values supported by VEYXON.
///
/// Collections use `Rc<TrackedCell<...>>` so read-only calls, indexing, and `for`
/// loops avoid copying elements, while variable bindings isolate shared handles
/// (`into_detached` reuses unique `Rc`s in O(1) and clones only when aliased).
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i32),
    Int64(i64),
    Float32(f32),
    Float(f64),
    String(String),
    Bool(bool),
    List(Rc<TrackedCell<Vec<Value>, false>>),
    Map(Rc<TrackedCell<BTreeMap<MapKey, Value>, true>>),
    Tensor(Tensor),
    Unit,
}

impl Value {
    pub fn list(items: Vec<Value>) -> Self {
        Self::List(Rc::new(TrackedCell::new(items)))
    }

    pub fn map(entries: BTreeMap<MapKey, Value>) -> Self {
        Self::Map(Rc::new(TrackedCell::new(entries)))
    }

    /// Consume `self` and return an isolated binding handle.
    /// When `Rc::strong_count == 1`, the existing allocation is moved in O(1)
    /// without cloning elements.
    pub fn into_detached(self) -> Self {
        match self {
            Value::List(rc) => {
                if Rc::strong_count(&rc) == 1 {
                    record_mem(|s| s.detach_reuses += 1);
                    Value::List(rc)
                } else {
                    record_mem(|s| s.detach_clones += 1);
                    Value::list(rc.borrow().clone())
                }
            }
            Value::Map(rc) => {
                if Rc::strong_count(&rc) == 1 {
                    record_mem(|s| s.detach_reuses += 1);
                    Value::Map(rc)
                } else {
                    record_mem(|s| s.detach_clones += 1);
                    Value::map(rc.borrow().clone())
                }
            }
            other => other,
        }
    }

    /// Create an independent collection copy from a borrowed value when binding to
    /// a new variable so mutating one variable never leaks into an alias.
    pub fn detach_for_binding(&self) -> Self {
        match self {
            Value::List(rc) => {
                record_mem(|s| s.detach_clones += 1);
                Value::list(rc.borrow().clone())
            }
            Value::Map(rc) => {
                record_mem(|s| s.detach_clones += 1);
                Value::map(rc.borrow().clone())
            }
            other => other.clone(),
        }
    }

    pub fn type_name(&self) -> String {
        match self {
            Value::Int(_) => "i32".to_string(),
            Value::Int64(_) => "i64".to_string(),
            Value::Float32(_) => "f32".to_string(),
            Value::Float(_) => "f64".to_string(),
            Value::String(_) => "String".to_string(),
            Value::Bool(_) => "Bool".to_string(),
            Value::List(rc) => {
                let items = rc.borrow();
                match items.first() {
                    Some(v) => format!("List<{}>", v.type_name()),
                    None => "List".to_string(),
                }
            }
            Value::Map(rc) => {
                let map = rc.borrow();
                match map.iter().next() {
                    Some((k, v)) => format!("Map<{}, {}>", k.type_name(), v.type_name()),
                    None => "Map".to_string(),
                }
            }
            Value::Tensor(t) => format!("Tensor<{}>", t.dtype_name()),
            Value::Unit => "Unit".to_string(),
        }
    }

    pub fn write_display(&self, out: &mut String) {
        use std::fmt::Write as _;
        match self {
            Value::Int(n) => {
                let _ = write!(out, "{}", n);
            }
            Value::Int64(n) => {
                let _ = write!(out, "{}", n);
            }
            Value::Float32(n) => {
                if n.fract() == 0.0 {
                    let _ = write!(out, "{:.1}", n);
                } else {
                    let _ = write!(out, "{}", n);
                }
            }
            Value::Float(n) => {
                if n.fract() == 0.0 {
                    let _ = write!(out, "{:.1}", n);
                } else {
                    let _ = write!(out, "{}", n);
                }
            }
            Value::String(s) => out.push_str(s),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::List(rc) => {
                out.push('[');
                for (i, v) in rc.borrow().iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    match v {
                        Value::String(s) => {
                            let _ = write!(out, "{:?}", s);
                        }
                        other => other.write_display(out),
                    }
                }
                out.push(']');
            }
            Value::Map(rc) => {
                out.push('{');
                for (i, (k, v)) in rc.borrow().iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    let _ = write!(out, "{}: ", k);
                    match v {
                        Value::String(s) => {
                            let _ = write!(out, "{:?}", s);
                        }
                        other => other.write_display(out),
                    }
                }
                out.push('}');
            }
            Value::Tensor(t) => out.push_str(&t.display_text()),
            Value::Unit => out.push_str("()"),
        }
    }

    pub fn display_text(&self) -> String {
        if let Value::String(s) = self {
            return s.clone();
        }
        let mut out = String::new();
        self.write_display(&mut out);
        out
    }

    /// Strict validation against an explicit type annotation.
    pub fn matches_type(&self, type_name: &str) -> bool {
        if let Some(elem) = type_name
            .strip_prefix("List<")
            .and_then(|s| s.strip_suffix('>'))
        {
            return match self {
                Value::List(rc) => rc.borrow().iter().all(|v| v.matches_type(elem)),
                _ => false,
            };
        }
        if let Some((k_ty, v_ty)) = parse_map_type_str(type_name) {
            return match self {
                Value::Map(rc) => rc
                    .borrow()
                    .iter()
                    .all(|(k, v)| k.type_name() == k_ty && v.matches_type(v_ty)),
                _ => false,
            };
        }
        if let Some(dtype) = type_name
            .strip_prefix("Tensor<")
            .and_then(|s| s.strip_suffix('>'))
        {
            return match self {
                Value::Tensor(t) => t.dtype_name() == dtype,
                _ => false,
            };
        }
        match type_name {
            "i32" => matches!(self, Value::Int(_)),
            "i64" => matches!(self, Value::Int64(_)),
            "f32" => matches!(self, Value::Float32(_)),
            "f64" => matches!(self, Value::Float(_)),
            "String" => matches!(self, Value::String(_)),
            "Bool" => matches!(self, Value::Bool(_)),
            "Unit" => matches!(self, Value::Unit),
            _ => false,
        }
    }
}

impl Value {
    /// Numeric rank for promotion: i32 < i64 and f32 < f64, any float
    /// outranks any int of the "same width class" via `promoted_type_name`.
    pub fn is_numeric(&self) -> bool {
        matches!(
            self,
            Value::Int(_) | Value::Int64(_) | Value::Float32(_) | Value::Float(_)
        )
    }

    /// Convert a numeric value to the named numeric type, if this value is
    /// numeric. Returns `None` for non-numeric values or target names.
    /// Conversions follow the language promotion rules (widening, plus
    /// f64 -> f32 when an explicit f32 annotation demands it).
    pub fn convert_numeric(&self, target: &str) -> Option<Value> {
        match (self, target) {
            (Value::Int(n), "i32") => Some(Value::Int(*n)),
            (Value::Int(n), "i64") => Some(Value::Int64(i64::from(*n))),
            (Value::Int(n), "f32") => Some(Value::Float32(*n as f32)),
            (Value::Int(n), "f64") => Some(Value::Float(f64::from(*n))),
            (Value::Int64(n), "i64") => Some(Value::Int64(*n)),
            (Value::Int64(n), "f32") => Some(Value::Float32(*n as f32)),
            (Value::Int64(n), "f64") => Some(Value::Float(*n as f64)),
            (Value::Float32(n), "f32") => Some(Value::Float32(*n)),
            (Value::Float32(n), "f64") => Some(Value::Float(f64::from(*n))),
            (Value::Float(n), "f32") => Some(Value::Float32(*n as f32)),
            (Value::Float(n), "f64") => Some(Value::Float(*n)),
            _ => None,
        }
    }

    /// Coerce this value to an annotated type name when the language allows
    /// an implicit numeric conversion (including nested list elements).
    /// Returns `None` when no implicit conversion applies.
    pub fn coerce_to_type_name(&self, type_name: &str) -> Option<Value> {
        if self.matches_type(type_name) {
            return Some(self.clone());
        }
        // Bare "List" is the type name of an empty list whose element type
        // is not yet established; any list value fits it.
        if type_name == "List" && matches!(self, Value::List(_)) {
            return Some(self.clone());
        }
        if let Some(elem) = type_name
            .strip_prefix("List<")
            .and_then(|s| s.strip_suffix('>'))
        {
            if let Value::List(rc) = self {
                let mut out = Vec::with_capacity(rc.borrow().len());
                for item in rc.borrow().iter() {
                    out.push(item.coerce_to_type_name(elem)?);
                }
                return Some(Value::list(out));
            }
            return None;
        }
        self.convert_numeric(type_name)
    }
}

/// Common numeric type name for binary promotion, or `None` if either side
/// is not numeric. Rules: int+int widens to the wider int, float+float to
/// the wider float, int+float takes the float operand's type.
pub fn promoted_numeric_type_name(a: &str, b: &str) -> Option<&'static str> {
    let rank = |t: &str| match t {
        "i32" => Some((0, 32)),
        "i64" => Some((0, 64)),
        "f32" => Some((1, 32)),
        "f64" => Some((1, 64)),
        _ => None,
    };
    let (a_float, a_bits) = rank(a)?;
    let (b_float, b_bits) = rank(b)?;
    Some(match (a_float.max(b_float), a_bits.max(b_bits)) {
        (0, 32) => "i32",
        (0, _) => "i64",
        (1, 32) => "f32",
        _ => "f64",
    })
}

/// Failure modes of checked numeric arithmetic shared by all engines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArithError {
    Overflow,
    DivZero,
}

/// Promote a numeric pair to their common type. `None` if either side is
/// not numeric.
pub fn promote_numeric_pair(l: &Value, r: &Value) -> Option<(Value, Value)> {
    let common = promoted_numeric_type_name(&l.type_name(), &r.type_name())?;
    Some((l.convert_numeric(common)?, r.convert_numeric(common)?))
}

/// Checked arithmetic (`+ - * / %`) with numeric promotion. Integer
/// overflow and division by zero are errors, never silent wrapping.
/// `None` means the operands are not both numeric.
pub fn numeric_arith(op: char, l: &Value, r: &Value) -> Option<Result<Value, ArithError>> {
    let (l, r) = promote_numeric_pair(l, r)?;
    macro_rules! checked {
        ($a:expr, $b:expr) => {
            match op {
                '+' => $a.checked_add($b).ok_or(ArithError::Overflow),
                '-' => $a.checked_sub($b).ok_or(ArithError::Overflow),
                '*' => $a.checked_mul($b).ok_or(ArithError::Overflow),
                '/' => {
                    if $b == 0 {
                        Err(ArithError::DivZero)
                    } else {
                        $a.checked_div($b).ok_or(ArithError::Overflow)
                    }
                }
                '%' => {
                    if $b == 0 {
                        Err(ArithError::DivZero)
                    } else {
                        $a.checked_rem($b).ok_or(ArithError::Overflow)
                    }
                }
                _ => return None,
            }
        };
    }
    let result = match (l, r) {
        (Value::Int(a), Value::Int(b)) => checked!(a, b).map(Value::Int),
        (Value::Int64(a), Value::Int64(b)) => checked!(a, b).map(Value::Int64),
        (Value::Float32(a), Value::Float32(b)) => float_arith(op, a, b).map(Value::Float32),
        (Value::Float(a), Value::Float(b)) => float_arith(op, a, b).map(Value::Float),
        _ => return None,
    };
    Some(result)
}

fn float_arith<T>(op: char, a: T, b: T) -> Result<T, ArithError>
where
    T: Copy + PartialEq + From<i8>,
    T: std::ops::Add<Output = T> + std::ops::Sub<Output = T> + std::ops::Mul<Output = T>,
    T: std::ops::Div<Output = T> + std::ops::Rem<Output = T>,
{
    if (op == '/' || op == '%') && b == T::from(0) {
        return Err(ArithError::DivZero);
    }
    Ok(match op {
        '+' => a + b,
        '-' => a - b,
        '*' => a * b,
        '/' => a / b,
        '%' => a % b,
        _ => unreachable!("unknown arithmetic op"),
    })
}

/// Numeric comparison (`== != < <= > >=`) with promotion.
pub fn numeric_cmp(op: &str, l: &Value, r: &Value) -> Option<bool> {
    let (l, r) = promote_numeric_pair(l, r)?;
    macro_rules! cmp {
        ($a:expr, $b:expr) => {
            match op {
                "==" => $a == $b,
                "!=" => $a != $b,
                "<" => $a < $b,
                "<=" => $a <= $b,
                ">" => $a > $b,
                ">=" => $a >= $b,
                _ => return None,
            }
        };
    }
    Some(match (l, r) {
        (Value::Int(a), Value::Int(b)) => cmp!(a, b),
        (Value::Int64(a), Value::Int64(b)) => cmp!(a, b),
        (Value::Float32(a), Value::Float32(b)) => cmp!(a, b),
        (Value::Float(a), Value::Float(b)) => cmp!(a, b),
        _ => return None,
    })
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.display_text())
    }
}

fn parse_map_type_str(s: &str) -> Option<(&str, &str)> {
    let inner = s.strip_prefix("Map<")?.strip_suffix('>')?;
    // Split at the first comma that is not inside nested '<...>'.
    let mut depth = 0i32;
    for (i, c) in inner.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth == 0 => {
                return Some((inner[..i].trim(), inner[i + 1..].trim()));
            }
            _ => {}
        }
    }
    None
}

pub fn is_known_type(name: &str) -> bool {
    if matches!(
        name,
        "i32" | "i64" | "f32" | "f64" | "String" | "Bool" | "Unit"
    ) {
        return true;
    }
    if let Some(elem) = name.strip_prefix("List<").and_then(|s| s.strip_suffix('>')) {
        // List elements: scalars or nested lists (List<List<T>>).
        return matches!(elem, "i32" | "i64" | "f32" | "f64" | "String" | "Bool")
            || (elem.starts_with("List<") && is_known_type(elem));
    }
    if let Some((k, v)) = parse_map_type_str(name) {
        return matches!(k, "i32" | "i64" | "String" | "Bool")
            && is_known_type(v)
            && v != "Unit"
            && !v.starts_with("Map<")
            && !v.starts_with("Tensor<");
    }
    if let Some(dtype) = name
        .strip_prefix("Tensor<")
        .and_then(|s| s.strip_suffix('>'))
    {
        return matches!(dtype, "i32" | "f32" | "f64");
    }
    false
}

/// Stored variable binding with mutability and optional declared type.
#[derive(Debug, Clone)]
pub struct Binding {
    pub value: Value,
    pub mutable: bool,
    pub declared_type: Option<String>,
}

/// User-defined function stored at runtime.
#[derive(Debug, Clone)]
pub struct FunctionValue {
    pub name: String,
    pub params: Vec<Param>,
    pub return_ty: Option<veyxon_syntax::TypeAnnotation>,
    pub body: Vec<Stmt>,
}

/// Lexical environment stack for variables and top-level functions.
#[derive(Debug, Clone)]
pub struct Environment {
    file: String,
    scopes: Vec<HashMap<String, Binding>>,
    functions: HashMap<String, FunctionValue>,
}

impl Environment {
    pub fn new(file: impl Into<String>) -> Self {
        Self {
            file: file.into(),
            scopes: vec![HashMap::new()],
            functions: HashMap::new(),
        }
    }

    pub fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    pub fn pop_scope(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
        }
    }

    pub fn define_var(
        &mut self,
        name: String,
        value: Value,
        mutable: bool,
        declared_type: Option<String>,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let value = if let Some(ty) = &declared_type {
            if !is_known_type(ty) {
                return Err(Diagnostic::error(
                    "R004",
                    &self.file,
                    span,
                    format!("Unknown type '{}'.", ty),
                    "Supported types are: i32, i64, f32, f64, String, Bool, Unit, List<T>, Map<K, V>, Tensor<i32|f32|f64>.",
                ));
            }
            match value.coerce_to_type_name(ty) {
                Some(v) => v,
                None => {
                    return Err(Diagnostic::error(
                        "R003",
                        &self.file,
                        span,
                        format!(
                            "Type mismatch for '{}': expected '{}', got '{}' ({}).",
                            name,
                            ty,
                            value.type_name(),
                            value.display_text()
                        ),
                        format!("Provide a value of type '{}'.", ty),
                    ));
                }
            }
        } else {
            value
        };

        let tracked_type = declared_type.or_else(|| match &value {
            Value::List(rc) if !rc.borrow().is_empty() => Some(value.type_name()),
            Value::Map(rc) if !rc.borrow().is_empty() => Some(value.type_name()),
            Value::Tensor(_) => Some(value.type_name()),
            _ => None,
        });

        let current = self.scopes.last_mut().expect("always at least one scope");
        current.insert(
            name,
            Binding {
                value: value.into_detached(),
                mutable,
                declared_type: tracked_type,
            },
        );
        Ok(())
    }

    pub fn exists(&self, name: &str) -> bool {
        self.scopes.iter().rev().any(|s| s.contains_key(name))
    }

    pub fn is_mutable(&self, name: &str) -> Option<bool> {
        self.scopes
            .iter()
            .rev()
            .find_map(|s| s.get(name).map(|b| b.mutable))
    }

    pub fn assign(&mut self, name: &str, value: Value, span: Span) -> Result<(), Diagnostic> {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(binding) = scope.get_mut(name) {
                if !binding.mutable {
                    return Err(Diagnostic::error(
                        "R002",
                        &self.file,
                        span,
                        format!("Cannot reassign immutable variable '{}'.", name),
                        format!("Declare it as mutable using: var {} = ...", name),
                    ));
                }
                let expected = binding
                    .declared_type
                    .clone()
                    .unwrap_or_else(|| binding.value.type_name());
                let coerced = match expected.as_str() {
                    "List" => matches!(value, Value::List(_)).then(|| value.clone()),
                    "Map" => matches!(value, Value::Map(_)).then(|| value.clone()),
                    _ => value.coerce_to_type_name(&expected),
                };
                let Some(value) = coerced else {
                    return Err(Diagnostic::error(
                        "R003",
                        &self.file,
                        span,
                        format!(
                            "Type mismatch when assigning to '{}': expected '{}', got '{}' ({}).",
                            name,
                            expected,
                            value.type_name(),
                            value.display_text()
                        ),
                        format!("Assign a value of type '{}' to '{}'.", expected, name),
                    ));
                };
                if binding.declared_type.is_none() {
                    let inferred = value.type_name();
                    if (matches!(value, Value::List(_) | Value::Map(_))
                        && inferred != "List"
                        && inferred != "Map")
                        || matches!(value, Value::Tensor(_))
                    {
                        binding.declared_type = Some(inferred);
                    }
                }
                binding.value = value.into_detached();
                return Ok(());
            }
        }

        Err(Diagnostic::error(
            "R001",
            &self.file,
            span,
            format!("Undefined variable '{}'.", name),
            format!(
                "Define '{}' before using it, e.g., {} = <value>.",
                name, name
            ),
        ))
    }

    pub fn get(&self, name: &str, span: Span) -> Result<Value, Diagnostic> {
        for scope in self.scopes.iter().rev() {
            if let Some(binding) = scope.get(name) {
                return Ok(binding.value.clone());
            }
        }
        Err(Diagnostic::error(
            "R001",
            &self.file,
            span,
            format!("Undefined variable '{}'.", name),
            format!(
                "Define '{}' before using it, e.g., {} = <value>.",
                name, name
            ),
        ))
    }

    pub fn define_function(&mut self, func: FunctionValue) {
        self.functions.insert(func.name.clone(), func);
    }

    pub fn update_list_index(
        &mut self,
        name: &str,
        index: i32,
        new_val: Value,
        span: Span,
    ) -> Result<(), Diagnostic> {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(binding) = scope.get_mut(name) {
                if !binding.mutable {
                    return Err(Diagnostic::error(
                        "R002",
                        &self.file,
                        span,
                        format!("Cannot modify elements of immutable list '{}'.", name),
                        format!("Declare it as mutable using: var {} = ...", name),
                    ));
                }
                let expected_elem: Option<String> = binding
                    .declared_type
                    .as_deref()
                    .and_then(|ty| ty.strip_prefix("List<"))
                    .and_then(|s| s.strip_suffix('>'))
                    .map(str::to_string);
                let Value::List(ref rc) = binding.value else {
                    return Err(Diagnostic::error(
                        "R003",
                        &self.file,
                        span,
                        format!(
                            "Cannot index into '{}' of type '{}'.",
                            name,
                            binding.value.type_name()
                        ),
                        "Index assignment is only supported on List values.",
                    ));
                };
                let mut items = rc.borrow_mut();
                if index < 0 {
                    return Err(Diagnostic::error(
                        "R013",
                        &self.file,
                        span,
                        format!("Negative list index '{}' is not supported.", index),
                        "Use a zero-based non-negative index (0 or greater).",
                    ));
                }
                let idx = index as usize;
                if idx >= items.len() {
                    return Err(Diagnostic::error(
                        "R013",
                        &self.file,
                        span,
                        format!(
                            "List index {} is out of bounds for '{}' (length {}).",
                            index,
                            name,
                            items.len()
                        ),
                        if items.is_empty() {
                            "The list is empty; no valid indexes exist.".to_string()
                        } else {
                            format!("Use an index between 0 and {}.", items.len() - 1)
                        },
                    ));
                }
                let elem_type = expected_elem.unwrap_or_else(|| items[idx].type_name());
                let coerced = new_val.coerce_to_type_name(&elem_type);
                let Some(new_val) = coerced else {
                    return Err(Diagnostic::error(
                        "R003",
                        &self.file,
                        span,
                        format!(
                            "Type mismatch assigning into '{}': expected '{}', got '{}'.",
                            name,
                            elem_type,
                            new_val.type_name()
                        ),
                        format!("Assign a value of type '{}'.", elem_type),
                    ));
                };
                items[idx] = new_val;
                return Ok(());
            }
        }
        Err(Diagnostic::error(
            "R001",
            &self.file,
            span,
            format!("Undefined variable '{}'.", name),
            format!("Define '{}' before using it.", name),
        ))
    }

    pub fn get_function(&self, name: &str, span: Span) -> Result<FunctionValue, Diagnostic> {
        self.functions.get(name).cloned().ok_or_else(|| {
            Diagnostic::error(
                "R007",
                &self.file,
                span,
                format!("Undefined function '{}'.", name),
                format!(
                    "Declare 'function {}(...) ... end' before calling it.",
                    name
                ),
            )
        })
    }
}
