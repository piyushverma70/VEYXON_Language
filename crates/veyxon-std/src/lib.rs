use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use veyxon_diag::{Diagnostic, Span};
pub use veyxon_net_crypto::policy::{CliAllowNet, ManifestNetworkSpec, NetworkOp, NetworkPolicy};
use veyxon_runtime::core_std;
use veyxon_runtime::{promote_numeric_pair, MapKey, Value};
pub use veyxon_tensor::Dtype as TensorDtypeExport;
use veyxon_tensor::{Dtype as TensorDtype, Scalar as TensorScalar, Tensor};

pub mod ai;
pub mod ui;
pub mod web;

/// Static type tag used to expose standard library signatures to `veyxon-sema` / `veyxon-ir` / `veyxon-vm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdType {
    I32,
    F64,
    String,
    Bool,
    Number,         // Accepts any numeric type (i32/i64/f32/f64, promoted per call)
    AnyList,        // Accepts List<T>
    AnyMap,         // Accepts Map<K, V>
    ListElem,       // Matches element type of arg 0 List<T>
    MapKey,         // Matches key type of arg 0 Map<K, V>
    MapVal,         // Matches value type of arg 0 Map<K, V>
    ListKeys,       // Returns List<K> from arg 0 Map<K, V>
    ListVals,       // Returns List<V> from arg 0 Map<K, V>
    StringList,     // Returns List<String>
    StringMap,      // Map<String, String> (json.parse result)
    EmptyMap,       // Returns empty Map<K, V> (requires context annotation)
    I32List,        // Accepts/returns List<i32>
    AnyTensor,      // Accepts Tensor<i32|f32|f64>
    TensorI32,      // Accepts Tensor<i32>
    TensorF32,      // Accepts Tensor<f32>
    TensorF64,      // Accepts Tensor<f64>
    TensorElem,     // Returns Tensor<dtype of arg 0>
    TensorScalar,   // Returns i32 for Tensor<i32>, f64 for Tensor<f32|f64>
    TensorDataList, // Accepts List<i32> or List<f64>
    EmptyTensor,    // Tensor constructor requiring context annotation
    Unit,
}

/// Static signature descriptor for a standard library function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StdFnSig {
    pub module: &'static str,
    pub name: &'static str,
    pub params: &'static [StdType],
    pub matching_args: bool,
    pub mutates_first_arg: bool,
    pub ret: Option<StdType>, // None means same as first argument (abs/min/max)
}

pub const STD_MODULES: &[&str] = &[
    "math", "string", "time", "list", "map", "io", "convert", "json", "fs", "env", "net", "http",
    "crypto", "tensor", "web", "ai", "ui",
];

pub fn is_std_module(name: &str) -> bool {
    STD_MODULES.contains(&name)
}

/// Every standard library function name, for "Did you mean ...?" hints.
pub const STD_FUNCTIONS: &[&str] = &[
    "ai.ask",
    "ai.ask_at",
    "convert.to_int",
    "convert.to_number",
    "convert.to_string",
    "crypto.constant_time_eq",
    "crypto.random_hex",
    "env.exists",
    "env.get",
    "fs.exists",
    "fs.list_dir",
    "fs.read_text",
    "fs.size",
    "fs.write_text",
    "http.get",
    "http.get_status",
    "http.get_with_timeout",
    "http.post",
    "http.post_status",
    "io.input",
    "json.is_valid",
    "json.parse",
    "json.stringify",
    "list.contains",
    "list.length",
    "list.pop",
    "list.push",
    "list.remove",
    "list.reverse",
    "map.contains",
    "map.get",
    "map.keys",
    "map.length",
    "map.new",
    "map.remove",
    "map.set",
    "map.values",
    "math.abs",
    "math.max",
    "math.min",
    "math.pow",
    "math.sqrt",
    "net.resolve",
    "net.tcp_send",
    "net.udp_send",
    "string.contains",
    "string.ends_with",
    "string.length",
    "string.lower",
    "string.replace",
    "string.reverse",
    "string.starts_with",
    "string.trim",
    "string.upper",
    "tensor.add",
    "tensor.at",
    "tensor.div",
    "tensor.dtype",
    "tensor.from_list",
    "tensor.full",
    "tensor.matmul",
    "tensor.mul",
    "tensor.numel",
    "tensor.ones",
    "tensor.rank",
    "tensor.reshape",
    "tensor.shape",
    "tensor.sub",
    "tensor.sum",
    "tensor.zeros",
    "time.now",
    "ui.button",
    "ui.close",
    "ui.get",
    "ui.input",
    "ui.label",
    "ui.next",
    "ui.set",
    "ui.window",
    "web.close",
    "web.file",
    "web.html",
    "web.json",
    "web.listen",
    "web.next",
    "web.not_found",
    "web.port",
    "web.respond",
    "web.text",
];

pub fn lookup_signature(callee: &str) -> Option<StdFnSig> {
    match callee {
        "math.abs" => Some(StdFnSig {
            module: "math",
            name: "abs",
            params: &[StdType::Number],
            matching_args: true,
            mutates_first_arg: false,
            ret: None,
        }),
        "math.min" => Some(StdFnSig {
            module: "math",
            name: "min",
            params: &[StdType::Number, StdType::Number],
            matching_args: true,
            mutates_first_arg: false,
            ret: None,
        }),
        "math.max" => Some(StdFnSig {
            module: "math",
            name: "max",
            params: &[StdType::Number, StdType::Number],
            matching_args: true,
            mutates_first_arg: false,
            ret: None,
        }),
        "math.sqrt" => Some(StdFnSig {
            module: "math",
            name: "sqrt",
            params: &[StdType::Number],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::F64),
        }),
        "math.pow" => Some(StdFnSig {
            module: "math",
            name: "pow",
            params: &[StdType::Number, StdType::Number],
            matching_args: true,
            mutates_first_arg: false,
            ret: Some(StdType::F64),
        }),
        "string.length" => Some(StdFnSig {
            module: "string",
            name: "length",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::I32),
        }),
        "string.upper" => Some(StdFnSig {
            module: "string",
            name: "upper",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "string.lower" => Some(StdFnSig {
            module: "string",
            name: "lower",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "string.contains" => Some(StdFnSig {
            module: "string",
            name: "contains",
            params: &[StdType::String, StdType::String],
            matching_args: true,
            mutates_first_arg: false,
            ret: Some(StdType::Bool),
        }),
        "string.trim" => Some(StdFnSig {
            module: "string",
            name: "trim",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "string.reverse" => Some(StdFnSig {
            module: "string",
            name: "reverse",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "string.starts_with" => Some(StdFnSig {
            module: "string",
            name: "starts_with",
            params: &[StdType::String, StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Bool),
        }),
        "string.ends_with" => Some(StdFnSig {
            module: "string",
            name: "ends_with",
            params: &[StdType::String, StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Bool),
        }),
        "string.replace" => Some(StdFnSig {
            module: "string",
            name: "replace",
            params: &[StdType::String, StdType::String, StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "time.now" => Some(StdFnSig {
            module: "time",
            name: "now",
            params: &[],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::F64),
        }),
        "list.length" => Some(StdFnSig {
            module: "list",
            name: "length",
            params: &[StdType::AnyList],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::I32),
        }),
        "list.push" => Some(StdFnSig {
            module: "list",
            name: "push",
            params: &[StdType::AnyList, StdType::ListElem],
            matching_args: false,
            mutates_first_arg: true,
            ret: Some(StdType::Unit),
        }),
        "list.pop" => Some(StdFnSig {
            module: "list",
            name: "pop",
            params: &[StdType::AnyList],
            matching_args: false,
            mutates_first_arg: true,
            ret: Some(StdType::ListElem),
        }),
        "list.remove" => Some(StdFnSig {
            module: "list",
            name: "remove",
            params: &[StdType::AnyList, StdType::I32],
            matching_args: false,
            mutates_first_arg: true,
            ret: Some(StdType::ListElem),
        }),
        "list.reverse" => Some(StdFnSig {
            module: "list",
            name: "reverse",
            params: &[StdType::AnyList],
            matching_args: false,
            mutates_first_arg: true,
            ret: Some(StdType::Unit),
        }),
        "list.contains" => Some(StdFnSig {
            module: "list",
            name: "contains",
            params: &[StdType::AnyList, StdType::ListElem],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Bool),
        }),
        "map.new" => Some(StdFnSig {
            module: "map",
            name: "new",
            params: &[],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::EmptyMap),
        }),
        "map.set" => Some(StdFnSig {
            module: "map",
            name: "set",
            params: &[StdType::AnyMap, StdType::MapKey, StdType::MapVal],
            matching_args: false,
            mutates_first_arg: true,
            ret: Some(StdType::Unit),
        }),
        "map.get" => Some(StdFnSig {
            module: "map",
            name: "get",
            params: &[StdType::AnyMap, StdType::MapKey],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::MapVal),
        }),
        "map.contains" => Some(StdFnSig {
            module: "map",
            name: "contains",
            params: &[StdType::AnyMap, StdType::MapKey],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Bool),
        }),
        "map.remove" => Some(StdFnSig {
            module: "map",
            name: "remove",
            params: &[StdType::AnyMap, StdType::MapKey],
            matching_args: false,
            mutates_first_arg: true,
            ret: Some(StdType::Bool),
        }),
        "map.length" => Some(StdFnSig {
            module: "map",
            name: "length",
            params: &[StdType::AnyMap],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::I32),
        }),
        "map.keys" => Some(StdFnSig {
            module: "map",
            name: "keys",
            params: &[StdType::AnyMap],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::ListKeys),
        }),
        "map.values" => Some(StdFnSig {
            module: "map",
            name: "values",
            params: &[StdType::AnyMap],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::ListVals),
        }),
        "io.input" => Some(StdFnSig {
            module: "io",
            name: "input",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "convert.to_number" => Some(StdFnSig {
            module: "convert",
            name: "to_number",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::F64),
        }),
        "convert.to_int" => Some(StdFnSig {
            module: "convert",
            name: "to_int",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::I32),
        }),
        "convert.to_string" => Some(StdFnSig {
            module: "convert",
            name: "to_string",
            params: &[StdType::Number],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "json.parse" => Some(StdFnSig {
            module: "json",
            name: "parse",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::StringMap),
        }),
        "json.stringify" => Some(StdFnSig {
            module: "json",
            name: "stringify",
            params: &[StdType::AnyMap],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "json.is_valid" => Some(StdFnSig {
            module: "json",
            name: "is_valid",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Bool),
        }),
        "fs.read_text" => Some(StdFnSig {
            module: "fs",
            name: "read_text",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "fs.write_text" => Some(StdFnSig {
            module: "fs",
            name: "write_text",
            params: &[StdType::String, StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Unit),
        }),
        "fs.exists" => Some(StdFnSig {
            module: "fs",
            name: "exists",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Bool),
        }),
        "fs.list_dir" => Some(StdFnSig {
            module: "fs",
            name: "list_dir",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::StringList),
        }),
        "fs.size" => Some(StdFnSig {
            module: "fs",
            name: "size",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::I32),
        }),
        "env.get" => Some(StdFnSig {
            module: "env",
            name: "get",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "env.exists" => Some(StdFnSig {
            module: "env",
            name: "exists",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Bool),
        }),
        "crypto.sha256_hex" => Some(StdFnSig {
            module: "crypto",
            name: "sha256_hex",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "crypto.sha512_hex" => Some(StdFnSig {
            module: "crypto",
            name: "sha512_hex",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "crypto.hmac_sha256_hex" => Some(StdFnSig {
            module: "crypto",
            name: "hmac_sha256_hex",
            params: &[StdType::String, StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "crypto.random_hex" => Some(StdFnSig {
            module: "crypto",
            name: "random_hex",
            params: &[StdType::I32],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "crypto.ed25519_verify" => Some(StdFnSig {
            module: "crypto",
            name: "ed25519_verify",
            params: &[StdType::String, StdType::String, StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Bool),
        }),
        "crypto.constant_time_eq" => Some(StdFnSig {
            module: "crypto",
            name: "constant_time_eq",
            params: &[StdType::String, StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Bool),
        }),
        "tensor.zeros" => Some(StdFnSig {
            module: "tensor",
            name: "zeros",
            params: &[StdType::I32List],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::EmptyTensor),
        }),
        "tensor.ones" => Some(StdFnSig {
            module: "tensor",
            name: "ones",
            params: &[StdType::I32List],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::EmptyTensor),
        }),
        "tensor.full" => Some(StdFnSig {
            module: "tensor",
            name: "full",
            params: &[StdType::I32List, StdType::Number],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::EmptyTensor),
        }),
        "tensor.from_list" => Some(StdFnSig {
            module: "tensor",
            name: "from_list",
            params: &[StdType::TensorDataList, StdType::I32List],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::EmptyTensor),
        }),
        "tensor.to_f32" => Some(StdFnSig {
            module: "tensor",
            name: "to_f32",
            params: &[StdType::TensorF64],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::TensorF32),
        }),
        "tensor.to_f64" => Some(StdFnSig {
            module: "tensor",
            name: "to_f64",
            params: &[StdType::TensorF32],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::TensorF64),
        }),
        "tensor.add" => Some(StdFnSig {
            module: "tensor",
            name: "add",
            params: &[StdType::AnyTensor, StdType::AnyTensor],
            matching_args: true,
            mutates_first_arg: false,
            ret: Some(StdType::TensorElem),
        }),
        "tensor.sub" => Some(StdFnSig {
            module: "tensor",
            name: "sub",
            params: &[StdType::AnyTensor, StdType::AnyTensor],
            matching_args: true,
            mutates_first_arg: false,
            ret: Some(StdType::TensorElem),
        }),
        "tensor.mul" => Some(StdFnSig {
            module: "tensor",
            name: "mul",
            params: &[StdType::AnyTensor, StdType::AnyTensor],
            matching_args: true,
            mutates_first_arg: false,
            ret: Some(StdType::TensorElem),
        }),
        "tensor.div" => Some(StdFnSig {
            module: "tensor",
            name: "div",
            params: &[StdType::AnyTensor, StdType::AnyTensor],
            matching_args: true,
            mutates_first_arg: false,
            ret: Some(StdType::TensorElem),
        }),
        "tensor.matmul" => Some(StdFnSig {
            module: "tensor",
            name: "matmul",
            params: &[StdType::AnyTensor, StdType::AnyTensor],
            matching_args: true,
            mutates_first_arg: false,
            ret: Some(StdType::TensorElem),
        }),
        "tensor.reshape" => Some(StdFnSig {
            module: "tensor",
            name: "reshape",
            params: &[StdType::AnyTensor, StdType::I32List],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::TensorElem),
        }),
        "tensor.sum" => Some(StdFnSig {
            module: "tensor",
            name: "sum",
            params: &[StdType::AnyTensor],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::TensorScalar),
        }),
        "tensor.shape" => Some(StdFnSig {
            module: "tensor",
            name: "shape",
            params: &[StdType::AnyTensor],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::I32List),
        }),
        "tensor.rank" => Some(StdFnSig {
            module: "tensor",
            name: "rank",
            params: &[StdType::AnyTensor],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::I32),
        }),
        "tensor.numel" => Some(StdFnSig {
            module: "tensor",
            name: "numel",
            params: &[StdType::AnyTensor],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::I32),
        }),
        "tensor.dtype" => Some(StdFnSig {
            module: "tensor",
            name: "dtype",
            params: &[StdType::AnyTensor],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "tensor.at" => Some(StdFnSig {
            module: "tensor",
            name: "at",
            params: &[StdType::AnyTensor, StdType::I32List],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::TensorScalar),
        }),
        "net.resolve" => Some(StdFnSig {
            module: "net",
            name: "resolve",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::StringList),
        }),
        "net.tcp_send" => Some(StdFnSig {
            module: "net",
            name: "tcp_send",
            params: &[StdType::String, StdType::I32, StdType::String, StdType::I32],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "net.udp_send" => Some(StdFnSig {
            module: "net",
            name: "udp_send",
            params: &[StdType::String, StdType::I32, StdType::String, StdType::I32],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "http.get" => Some(StdFnSig {
            module: "http",
            name: "get",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "http.get_status" => Some(StdFnSig {
            module: "http",
            name: "get_status",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::I32),
        }),
        "http.get_with_timeout" => Some(StdFnSig {
            module: "http",
            name: "get_with_timeout",
            params: &[StdType::String, StdType::I32],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "http.post" => Some(StdFnSig {
            module: "http",
            name: "post",
            params: &[StdType::String, StdType::String, StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "http.post_status" => Some(StdFnSig {
            module: "http",
            name: "post_status",
            params: &[StdType::String, StdType::String, StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::I32),
        }),
        "ai.ask" => Some(StdFnSig {
            module: "ai",
            name: "ask",
            params: &[StdType::String, StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "ai.ask_at" => Some(StdFnSig {
            module: "ai",
            name: "ask_at",
            params: &[StdType::String, StdType::String, StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "ui.window" => Some(StdFnSig {
            module: "ui",
            name: "window",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Unit),
        }),
        "ui.label" => Some(StdFnSig {
            module: "ui",
            name: "label",
            params: &[StdType::String, StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Unit),
        }),
        "ui.button" => Some(StdFnSig {
            module: "ui",
            name: "button",
            params: &[StdType::String, StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Unit),
        }),
        "ui.input" => Some(StdFnSig {
            module: "ui",
            name: "input",
            params: &[StdType::String, StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Unit),
        }),
        "ui.get" => Some(StdFnSig {
            module: "ui",
            name: "get",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "ui.set" => Some(StdFnSig {
            module: "ui",
            name: "set",
            params: &[StdType::String, StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Unit),
        }),
        "ui.next" => Some(StdFnSig {
            module: "ui",
            name: "next",
            params: &[],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::String),
        }),
        "ui.close" => Some(StdFnSig {
            module: "ui",
            name: "close",
            params: &[],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Unit),
        }),
        "web.listen" => Some(StdFnSig {
            module: "web",
            name: "listen",
            params: &[StdType::I32],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Unit),
        }),
        "web.port" => Some(StdFnSig {
            module: "web",
            name: "port",
            params: &[],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::I32),
        }),
        "web.next" => Some(StdFnSig {
            module: "web",
            name: "next",
            params: &[],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::StringMap),
        }),
        "web.respond" => Some(StdFnSig {
            module: "web",
            name: "respond",
            params: &[StdType::I32, StdType::String, StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Unit),
        }),
        "web.html" => Some(StdFnSig {
            module: "web",
            name: "html",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Unit),
        }),
        "web.text" => Some(StdFnSig {
            module: "web",
            name: "text",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Unit),
        }),
        "web.json" => Some(StdFnSig {
            module: "web",
            name: "json",
            params: &[StdType::AnyMap],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Unit),
        }),
        "web.file" => Some(StdFnSig {
            module: "web",
            name: "file",
            params: &[StdType::String],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Unit),
        }),
        "web.not_found" => Some(StdFnSig {
            module: "web",
            name: "not_found",
            params: &[],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Unit),
        }),
        "web.close" => Some(StdFnSig {
            module: "web",
            name: "close",
            params: &[],
            matching_args: false,
            mutates_first_arg: false,
            ret: Some(StdType::Unit),
        }),
        _ => None,
    }
}

/// Execute a standard library function call by qualified name under default-deny network policy.
/// Coerce a lookup key to the map's established key type (e.g. an i32
/// literal key into a `Map<i64, _>`), matching IR lowering conversion.
fn coerce_map_key(
    map: &std::collections::BTreeMap<veyxon_runtime::MapKey, Value>,
    key_val: &Value,
) -> Option<veyxon_runtime::MapKey> {
    if let Some((first_k, _)) = map.iter().next() {
        if let Some(coerced) = key_val
            .coerce_to_type_name(first_k.type_name())
            .and_then(|v| veyxon_runtime::MapKey::from_value(&v))
        {
            return Some(coerced);
        }
    }
    veyxon_runtime::MapKey::from_value(key_val)
}

/// Deep value equality for `list.contains` (strings and nested lists
/// compare by content; floats compare with `==`).
fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Int64(x), Value::Int64(y)) => x == y,
        (Value::Float32(x), Value::Float32(y)) => x == y,
        (Value::Float(x), Value::Float(y)) => x == y,
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::List(x), Value::List(y)) => {
            let (x, y) = (x.borrow(), y.borrow());
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(u, v)| values_equal(u, v))
        }
        (Value::Unit, Value::Unit) => true,
        _ => false,
    }
}

pub fn call_std(file: &str, callee: &str, args: &[Value], span: Span) -> Result<Value, Diagnostic> {
    call_std_with_dtype(file, callee, args, None, span)
}

/// Execute a standard library call with an optional contextual tensor dtype hint
/// under the fail-closed default-deny network policy.
pub fn call_std_with_dtype(
    file: &str,
    callee: &str,
    args: &[Value],
    dtype_hint: Option<TensorDtype>,
    span: Span,
) -> Result<Value, Diagnostic> {
    call_std_with_policy(
        file,
        callee,
        args,
        dtype_hint,
        &NetworkPolicy::default_deny(),
        span,
    )
}

/// Execute a standard library call with an optional contextual tensor dtype hint
/// and an explicit immutable `NetworkPolicy`.
pub fn call_std_with_policy(
    file: &str,
    callee: &str,
    args: &[Value],
    dtype_hint: Option<TensorDtype>,
    net_policy: &NetworkPolicy,
    span: Span,
) -> Result<Value, Diagnostic> {
    match callee {
        "math.abs" => match &args {
            [Value::Int(n)] => n.checked_abs().map(Value::Int).ok_or_else(|| {
                Diagnostic::error(
                    "R005",
                    file,
                    span,
                    format!("Integer overflow in 'math.abs({})'.", n),
                    "i32::MIN cannot be negated as i32.",
                )
            }),
            [Value::Int64(n)] => n.checked_abs().map(Value::Int64).ok_or_else(|| {
                Diagnostic::error(
                    "R005",
                    file,
                    span,
                    format!("Integer overflow in 'math.abs({})'.", n),
                    "i64::MIN cannot be negated as i64.",
                )
            }),
            [Value::Float32(n)] => Ok(Value::Float32(n.abs())),
            [Value::Float(n)] => Ok(Value::Float(n.abs())),
            _ => err_args(file, span, callee, "1 number (i32, i64, f32, or f64)"),
        },
        "math.min" | "math.max" => {
            let is_min = callee == "math.min";
            match &args {
                [a, b] => match promote_numeric_pair(a, b) {
                    Some((Value::Int(x), Value::Int(y))) => {
                        Ok(Value::Int(if is_min { x.min(y) } else { x.max(y) }))
                    }
                    Some((Value::Int64(x), Value::Int64(y))) => {
                        Ok(Value::Int64(if is_min { x.min(y) } else { x.max(y) }))
                    }
                    Some((Value::Float32(x), Value::Float32(y))) => {
                        Ok(Value::Float32(if is_min { x.min(y) } else { x.max(y) }))
                    }
                    Some((Value::Float(x), Value::Float(y))) => {
                        Ok(Value::Float(if is_min { x.min(y) } else { x.max(y) }))
                    }
                    _ => err_args(file, span, callee, "2 numbers (mixed numerics promote)"),
                },
                _ => err_args(file, span, callee, "2 numbers (mixed numerics promote)"),
            }
        }
        "math.sqrt" => match &args {
            [v] if v.is_numeric() => {
                let n = match v.convert_numeric("f64") {
                    Some(Value::Float(n)) => n,
                    _ => unreachable!(),
                };
                if n < 0.0 || n.is_nan() {
                    return Err(Diagnostic::error(
                        "R005",
                        file,
                        span,
                        format!("Cannot take square root of '{}'.", v.display_text()),
                        "Pass a non-negative number to 'math.sqrt'.",
                    ));
                }
                Ok(Value::Float(n.sqrt()))
            }
            _ => err_args(file, span, callee, "1 non-negative number"),
        },
        "math.pow" => {
            let (base, exp) = match &args {
                [a, b] if a.is_numeric() && b.is_numeric() => {
                    let to_f64 = |v: &Value| match v.convert_numeric("f64") {
                        Some(Value::Float(n)) => n,
                        _ => unreachable!(),
                    };
                    (to_f64(a), to_f64(b))
                }
                _ => return err_args(file, span, callee, "2 numbers (mixed numerics promote)"),
            };
            let result = base.powf(exp);
            if result.is_nan() {
                return Err(Diagnostic::error(
                    "R005",
                    file,
                    span,
                    format!("Invalid exponentiation 'math.pow({}, {})'.", base, exp),
                    "Check that the base and exponent produce a real number.",
                ));
            }
            Ok(Value::Float(result))
        }
        "string.length" => match &args {
            [Value::String(s)] => {
                let count = if s.is_ascii() {
                    s.len()
                } else {
                    s.chars().count()
                };
                let len = i32::try_from(count).map_err(|_| {
                    Diagnostic::error(
                        "R005",
                        file,
                        span,
                        "String length exceeds i32 range.",
                        "Use a shorter string.",
                    )
                })?;
                Ok(Value::Int(len))
            }
            _ => err_args(file, span, callee, "1 String"),
        },
        "string.upper" => match &args {
            [Value::String(s)] => Ok(Value::String(s.to_uppercase())),
            _ => err_args(file, span, callee, "1 String"),
        },
        "string.lower" => match &args {
            [Value::String(s)] => Ok(Value::String(s.to_lowercase())),
            _ => err_args(file, span, callee, "1 String"),
        },
        "string.contains" => match &args {
            [Value::String(haystack), Value::String(needle)] => {
                Ok(Value::Bool(haystack.contains(needle.as_str())))
            }
            _ => err_args(file, span, callee, "2 Strings"),
        },
        "string.trim" => match &args {
            [Value::String(s)] => Ok(Value::String(s.trim().to_string())),
            _ => err_args(file, span, callee, "1 String"),
        },
        "string.reverse" => match &args {
            [Value::String(s)] => Ok(Value::String(s.chars().rev().collect())),
            _ => err_args(file, span, callee, "1 String"),
        },
        "string.starts_with" => match &args {
            [Value::String(s), Value::String(prefix)] => {
                Ok(Value::Bool(s.starts_with(prefix.as_str())))
            }
            _ => err_args(file, span, callee, "2 Strings"),
        },
        "string.ends_with" => match &args {
            [Value::String(s), Value::String(suffix)] => {
                Ok(Value::Bool(s.ends_with(suffix.as_str())))
            }
            _ => err_args(file, span, callee, "2 Strings"),
        },
        "string.replace" => match &args {
            [Value::String(s), Value::String(from), Value::String(to)] => {
                if from.is_empty() {
                    Ok(Value::String(s.clone()))
                } else {
                    Ok(Value::String(s.replace(from.as_str(), to.as_str())))
                }
            }
            _ => err_args(file, span, callee, "3 Strings"),
        },
        "time.now" => {
            if !args.is_empty() {
                return err_args(file, span, callee, "0 arguments");
            }
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|e| {
                    Diagnostic::error(
                        "R010",
                        file,
                        span,
                        format!("System clock error in 'time.now()': {}.", e),
                        "Check that the system clock is set correctly.",
                    )
                })?
                .as_secs_f64();
            Ok(Value::Float(secs))
        }
        "list.length" => match &args {
            [Value::List(rc)] => {
                let len = i32::try_from(rc.borrow().len()).map_err(|_| {
                    Diagnostic::error(
                        "R005",
                        file,
                        span,
                        "List length exceeds i32 range.",
                        "Use a shorter list.",
                    )
                })?;
                Ok(Value::Int(len))
            }
            _ => err_args(file, span, callee, "1 List"),
        },
        "list.push" => match &args {
            [Value::List(rc), val] => {
                let mut items = rc.borrow_mut();
                // Established element type: prefer a non-empty inner list
                // over an empty one (whose type name is bare "List").
                let established = items
                    .iter()
                    .max_by_key(|v| v.type_name().len())
                    .map(|v| v.type_name());
                let val = match established.as_deref() {
                    Some(first_ty) => match val.coerce_to_type_name(first_ty) {
                        Some(v) => v,
                        None => {
                            return Err(Diagnostic::error(
                                "R003",
                                file,
                                span,
                                format!(
                                    "Type mismatch in 'list.push': expected '{}', got '{}'.",
                                    first_ty,
                                    val.type_name()
                                ),
                                "Push an element matching the list's element type.",
                            ));
                        }
                    },
                    None => val.clone(),
                };
                items.push(val);
                Ok(Value::Unit)
            }
            _ => err_args(file, span, callee, "a List and a matching element"),
        },
        "list.pop" => match &args {
            [Value::List(rc)] => {
                let mut items = rc.borrow_mut();
                items.pop().ok_or_else(|| {
                    Diagnostic::error(
                        "R013",
                        file,
                        span,
                        "Cannot pop from an empty list.",
                        "Check 'list.length(items) > 0' before calling 'list.pop(items)'.",
                    )
                })
            }
            _ => err_args(file, span, callee, "1 List"),
        },
        "list.remove" => match &args {
            [Value::List(rc), Value::Int(idx)] => {
                let mut items = rc.borrow_mut();
                if *idx < 0 {
                    return Err(Diagnostic::error(
                        "R013",
                        file,
                        span,
                        format!(
                            "Negative index '{}' in 'list.remove' is not supported.",
                            idx
                        ),
                        "Use a zero-based non-negative index.",
                    ));
                }
                let u = *idx as usize;
                if u >= items.len() {
                    return Err(Diagnostic::error(
                        "R013",
                        file,
                        span,
                        format!(
                            "Index {} is out of bounds for 'list.remove' (length {}).",
                            idx,
                            items.len()
                        ),
                        if items.is_empty() {
                            "Cannot remove from an empty list.".to_string()
                        } else {
                            format!("Use an index between 0 and {}.", items.len() - 1)
                        },
                    ));
                }
                Ok(items.remove(u))
            }
            _ => err_args(file, span, callee, "a List and an i32 index"),
        },
        "list.reverse" => match &args {
            [Value::List(rc)] => {
                rc.borrow_mut().reverse();
                Ok(Value::Unit)
            }
            _ => err_args(file, span, callee, "1 List"),
        },
        "list.contains" => match &args {
            [Value::List(rc), needle] => Ok(Value::Bool(
                rc.borrow().iter().any(|v| values_equal(v, needle)),
            )),
            _ => err_args(file, span, callee, "a List and a matching element"),
        },
        "map.new" => {
            if !args.is_empty() {
                return err_args(file, span, callee, "0 arguments");
            }
            Ok(Value::map(BTreeMap::new()))
        }
        "map.set" => match &args {
            [Value::Map(rc), key_val, val] => {
                let Some(key0) = MapKey::from_value(key_val) else {
                    return Err(Diagnostic::error(
                        "R003",
                        file,
                        span,
                        format!("Unsupported map key type '{}'.", key_val.type_name()),
                        "Map keys must be i32, i64, String, or Bool.",
                    ));
                };
                if matches!(val, Value::Map(_) | Value::Unit | Value::Tensor(_)) {
                    return Err(Diagnostic::error(
                        "R003",
                        file,
                        span,
                        format!("Unsupported map value type '{}'.", val.type_name()),
                        "Map values must be i32, i64, f32, f64, String, Bool, or List<T>.",
                    ));
                }
                let mut map = rc.borrow_mut();
                // Coerce key/value to the map's established types (e.g.
                // i32 key into Map<i64, _>, i32 value into Map<_, f64>).
                let (key, val_owned);
                let val = if let Some((first_k, first_v)) = map.iter().next() {
                    key = match key_val
                        .coerce_to_type_name(first_k.type_name())
                        .and_then(|v| MapKey::from_value(&v))
                    {
                        Some(k) => k,
                        None => key0,
                    };
                    val_owned = val
                        .coerce_to_type_name(&first_v.type_name())
                        .unwrap_or_else(|| val.clone());
                    &val_owned
                } else {
                    key = key0;
                    val
                };
                if let Some((first_k, first_v)) = map.iter().next() {
                    if first_k.type_name() != key.type_name() {
                        return Err(Diagnostic::error(
                            "R003",
                            file,
                            span,
                            format!(
                                "Map key type mismatch: expected '{}', got '{}'.",
                                first_k.type_name(),
                                key.type_name()
                            ),
                            "Use keys matching the map's key type.",
                        ));
                    }
                    if first_v.type_name() != val.type_name() {
                        return Err(Diagnostic::error(
                            "R003",
                            file,
                            span,
                            format!(
                                "Map value type mismatch: expected '{}', got '{}'.",
                                first_v.type_name(),
                                val.type_name()
                            ),
                            "Use values matching the map's value type.",
                        ));
                    }
                }
                map.insert(key, val.clone());
                Ok(Value::Unit)
            }
            _ => err_args(file, span, callee, "a Map, key, and value"),
        },
        "map.get" => match &args {
            [Value::Map(rc), key_val] => {
                let Some(key) = coerce_map_key(&rc.borrow(), key_val) else {
                    return Err(Diagnostic::error(
                        "R003",
                        file,
                        span,
                        format!("Unsupported map key type '{}'.", key_val.type_name()),
                        "Map keys must be i32, i64, String, or Bool.",
                    ));
                };
                let map = rc.borrow();
                map.get(&key).cloned().ok_or_else(|| {
                    Diagnostic::error(
                        "R016",
                        file,
                        span,
                        format!("Key {} was not found in the map.", key),
                        "Check 'map.contains(m, key)' before calling 'map.get(m, key)'.",
                    )
                })
            }
            _ => err_args(file, span, callee, "a Map and key"),
        },
        "map.contains" => match &args {
            [Value::Map(rc), key_val] => {
                let Some(key) = coerce_map_key(&rc.borrow(), key_val) else {
                    return Err(Diagnostic::error(
                        "R003",
                        file,
                        span,
                        format!("Unsupported map key type '{}'.", key_val.type_name()),
                        "Map keys must be i32, i64, String, or Bool.",
                    ));
                };
                Ok(Value::Bool(rc.borrow().contains_key(&key)))
            }
            _ => err_args(file, span, callee, "a Map and key"),
        },
        "map.remove" => match &args {
            [Value::Map(rc), key_val] => {
                let Some(key) = coerce_map_key(&rc.borrow(), key_val) else {
                    return Err(Diagnostic::error(
                        "R003",
                        file,
                        span,
                        format!("Unsupported map key type '{}'.", key_val.type_name()),
                        "Map keys must be i32, i64, String, or Bool.",
                    ));
                };
                Ok(Value::Bool(rc.borrow_mut().remove(&key).is_some()))
            }
            _ => err_args(file, span, callee, "a Map and key"),
        },
        "map.length" => match &args {
            [Value::Map(rc)] => {
                let len = i32::try_from(rc.borrow().len()).map_err(|_| {
                    Diagnostic::error(
                        "R005",
                        file,
                        span,
                        "Map length exceeds i32 range.",
                        "Use a smaller map.",
                    )
                })?;
                Ok(Value::Int(len))
            }
            _ => err_args(file, span, callee, "1 Map"),
        },
        "map.keys" => match &args {
            [Value::Map(rc)] => {
                let keys: Vec<Value> = rc.borrow().keys().map(MapKey::to_value).collect();
                Ok(Value::list(keys))
            }
            _ => err_args(file, span, callee, "1 Map"),
        },
        "map.values" => match &args {
            [Value::Map(rc)] => {
                let vals: Vec<Value> = rc.borrow().values().cloned().collect();
                Ok(Value::list(vals))
            }
            _ => err_args(file, span, callee, "1 Map"),
        },
        "crypto.sha256_hex" => match &args {
            [Value::String(s)] => veyxon_net_crypto::crypto::sha256_hex(s)
                .map(Value::String)
                .map_err(|e| Diagnostic::error(e.code, file, span, e.message, e.hint)),
            _ => err_args(file, span, callee, "1 String"),
        },
        "crypto.sha512_hex" => match &args {
            [Value::String(s)] => veyxon_net_crypto::crypto::sha512_hex(s)
                .map(Value::String)
                .map_err(|e| Diagnostic::error(e.code, file, span, e.message, e.hint)),
            _ => err_args(file, span, callee, "1 String"),
        },
        "crypto.hmac_sha256_hex" => match &args {
            [Value::String(k), Value::String(d)] => veyxon_net_crypto::crypto::hmac_sha256_hex(k, d)
                .map(Value::String)
                .map_err(|e| Diagnostic::error(e.code, file, span, e.message, e.hint)),
            _ => err_args(file, span, callee, "2 Strings (key, data)"),
        },
        "crypto.random_hex" => match &args {
            [Value::Int(n)] => veyxon_net_crypto::crypto::random_hex(*n)
                .map(Value::String)
                .map_err(|e| Diagnostic::error(e.code, file, span, e.message, e.hint)),
            _ => err_args(file, span, callee, "1 i32"),
        },
        "crypto.ed25519_verify" => match &args {
            [Value::String(msg), Value::String(sig), Value::String(pk)] => {
                veyxon_net_crypto::crypto::ed25519_verify(msg, sig, pk)
                    .map(Value::Bool)
                    .map_err(|e| Diagnostic::error(e.code, file, span, e.message, e.hint))
            }
            _ => err_args(file, span, callee, "3 Strings (message, sig_hex, pubkey_hex)"),
        },
        "crypto.constant_time_eq" => match &args {
            [Value::String(a), Value::String(b)] => veyxon_net_crypto::crypto::constant_time_eq(a, b)
                .map(Value::Bool)
                .map_err(|e| Diagnostic::error(e.code, file, span, e.message, e.hint)),
            _ => err_args(file, span, callee, "2 Strings"),
        },
        "net.resolve" => match &args {
            [Value::String(host)] => veyxon_net_crypto::net::resolve_host_with_policy(host, net_policy)
                .map(|ips| Value::list(ips.into_iter().map(Value::String).collect()))
                .map_err(|e| Diagnostic::error(e.code, file, span, e.message, e.hint)),
            _ => err_args(file, span, callee, "1 String (host)"),
        },
        "net.tcp_send" => match &args {
            [Value::String(host), Value::Int(port), Value::String(payload), Value::Int(timeout_ms)] => {
                veyxon_net_crypto::net::tcp_send_with_policy(host, *port, payload, *timeout_ms, net_policy)
                    .map(Value::String)
                    .map_err(|e| Diagnostic::error(e.code, file, span, e.message, e.hint))
            }
            _ => err_args(file, span, callee, "String host, i32 port, String payload, i32 timeout_ms"),
        },
        "net.udp_send" => match &args {
            [Value::String(host), Value::Int(port), Value::String(payload), Value::Int(timeout_ms)] => {
                veyxon_net_crypto::net::udp_send_with_policy(host, *port, payload, *timeout_ms, net_policy)
                    .map(Value::String)
                    .map_err(|e| Diagnostic::error(e.code, file, span, e.message, e.hint))
            }
            _ => err_args(file, span, callee, "String host, i32 port, String payload, i32 timeout_ms"),
        },
        "http.get" => match &args {
            [Value::String(url)] => veyxon_net_crypto::http::get_with_policy(url, net_policy)
                .map(Value::String)
                .map_err(|e| Diagnostic::error(e.code, file, span, e.message, e.hint)),
            _ => err_args(file, span, callee, "1 String (url)"),
        },
        "http.get_status" => match &args {
            [Value::String(url)] => veyxon_net_crypto::http::get_status_with_policy(url, net_policy)
                .map(Value::Int)
                .map_err(|e| Diagnostic::error(e.code, file, span, e.message, e.hint)),
            _ => err_args(file, span, callee, "1 String (url)"),
        },
        "http.get_with_timeout" => match &args {
            [Value::String(url), Value::Int(timeout_ms)] => {
                veyxon_net_crypto::http::get_with_timeout_with_policy(url, *timeout_ms, net_policy)
                    .map(Value::String)
                    .map_err(|e| Diagnostic::error(e.code, file, span, e.message, e.hint))
            }
            _ => err_args(file, span, callee, "String url, i32 timeout_ms"),
        },
        "http.post" => match &args {
            [Value::String(url), Value::String(body), Value::String(ct)] => {
                veyxon_net_crypto::http::post_with_policy(url, body, ct, net_policy)
                    .map(Value::String)
                    .map_err(|e| Diagnostic::error(e.code, file, span, e.message, e.hint))
            }
            _ => err_args(file, span, callee, "3 Strings (url, body, content_type)"),
        },
        "ai.ask" => match &args {
            [Value::String(model), Value::String(prompt)] => {
                ai::ask(file, span, None, model, prompt, net_policy)
            }
            _ => err_args(file, span, callee, "2 Strings (model, prompt)"),
        },
        "ai.ask_at" => match &args {
            [Value::String(url), Value::String(model), Value::String(prompt)] => {
                ai::ask(file, span, Some(url), model, prompt, net_policy)
            }
            _ => err_args(file, span, callee, "3 Strings (url, model, prompt)"),
        },
        "ui.window" => match &args {
            [Value::String(title)] => ui::window(file, span, title),
            _ => err_args(file, span, callee, "1 String (title)"),
        },
        "ui.label" => match &args {
            [Value::String(id), Value::String(text)] => ui::label(file, span, id, text),
            _ => err_args(file, span, callee, "2 Strings (id, text)"),
        },
        "ui.button" => match &args {
            [Value::String(id), Value::String(text)] => ui::button(file, span, id, text),
            _ => err_args(file, span, callee, "2 Strings (id, text)"),
        },
        "ui.input" => match &args {
            [Value::String(id), Value::String(text)] => ui::input(file, span, id, text),
            _ => err_args(file, span, callee, "2 Strings (id, text)"),
        },
        "ui.get" => match &args {
            [Value::String(id)] => ui::get(file, span, id),
            _ => err_args(file, span, callee, "1 String (id)"),
        },
        "ui.set" => match &args {
            [Value::String(id), Value::String(text)] => ui::set(file, span, id, text),
            _ => err_args(file, span, callee, "2 Strings (id, text)"),
        },
        "ui.next" => match &args {
            [] => ui::next(file, span),
            _ => err_args(file, span, callee, "no arguments"),
        },
        "ui.close" => match &args {
            [] => ui::close(file, span),
            _ => err_args(file, span, callee, "no arguments"),
        },
        "web.listen" => match &args {
            [Value::Int(port)] => web::listen(file, span, *port),
            _ => err_args(file, span, callee, "1 i32 (port)"),
        },
        "web.port" => match &args {
            [] => web::port(file, span),
            _ => err_args(file, span, callee, "no arguments"),
        },
        "web.next" => match &args {
            [] => web::next(file, span),
            _ => err_args(file, span, callee, "no arguments"),
        },
        "web.respond" => match &args {
            [Value::Int(status), Value::String(ct), Value::String(body)] => {
                web::respond(file, span, *status, ct, body.as_bytes())
            }
            _ => err_args(file, span, callee, "i32 status, String content_type, String body"),
        },
        "web.html" => match &args {
            [Value::String(body)] => web::respond(file, span, 200, "text/html; charset=utf-8", body.as_bytes()),
            _ => err_args(file, span, callee, "1 String (html)"),
        },
        "web.text" => match &args {
            [Value::String(body)] => web::respond(file, span, 200, "text/plain; charset=utf-8", body.as_bytes()),
            _ => err_args(file, span, callee, "1 String (text)"),
        },
        "web.json" => match &args {
            [map] => web::respond_json(file, span, map),
            _ => err_args(file, span, callee, "1 Map<String, String>"),
        },
        "web.file" => match &args {
            [Value::String(path)] => web::respond_file(file, span, path),
            _ => err_args(file, span, callee, "1 String (path)"),
        },
        "web.not_found" => match &args {
            [] => web::respond(file, span, 404, "text/plain; charset=utf-8", b"404 Not Found"),
            _ => err_args(file, span, callee, "no arguments"),
        },
        "web.close" => match &args {
            [] => Ok(web::close()),
            _ => err_args(file, span, callee, "no arguments"),
        },
        "http.post_status" => match &args {
            [Value::String(url), Value::String(body), Value::String(ct)] => {
                veyxon_net_crypto::http::post_status_with_policy(url, body, ct, net_policy)
                    .map(Value::Int)
                    .map_err(|e| Diagnostic::error(e.code, file, span, e.message, e.hint))
            }
            _ => err_args(file, span, callee, "3 Strings (url, body, content_type)"),
        },
        "tensor.zeros" | "tensor.ones" => match &args {
            [Value::List(shape_rc)] => {
                let Some(dtype) = dtype_hint else {
                    return tensor_ctor_annotation_error(file, span, callee);
                };
                let shape = extract_i64_list(shape_rc, file, span, callee)?;
                let res = if callee == "tensor.zeros" {
                    Tensor::zeros(dtype, &shape)
                } else {
                    Tensor::ones(dtype, &shape)
                };
                tensor_result(file, span, callee, res)
            }
            _ => err_args(file, span, callee, "1 List<i32> shape"),
        },
        "tensor.full" => match &args {
            [Value::List(shape_rc), val] => {
                let Some(dtype) = dtype_hint else {
                    return tensor_ctor_annotation_error(file, span, callee);
                };
                let shape = extract_i64_list(shape_rc, file, span, callee)?;
                let res = match val {
                    Value::Int(n) => Tensor::full_i32(dtype, &shape, *n),
                    Value::Int64(n) => match i32::try_from(*n) {
                        Ok(v) => Tensor::full_i32(dtype, &shape, v),
                        Err(_) => Tensor::full_f64(dtype, &shape, *n as f64),
                    },
                    Value::Float32(n) => Tensor::full_f64(dtype, &shape, f64::from(*n)),
                    Value::Float(n) => Tensor::full_f64(dtype, &shape, *n),
                    _ => {
                        return err_args(
                            file,
                            span,
                            callee,
                            "List<i32> shape and i32/f64 fill value",
                        );
                    }
                };
                tensor_result(file, span, callee, res)
            }
            _ => err_args(file, span, callee, "List<i32> shape and i32/f64 value"),
        },
        "tensor.from_list" => match &args {
            [Value::List(data_rc), Value::List(shape_rc)] => {
                let Some(dtype) = dtype_hint else {
                    return tensor_ctor_annotation_error(file, span, callee);
                };
                let shape = extract_i64_list(shape_rc, file, span, callee)?;
                let mut ints: Vec<i32> = Vec::new();
                let mut floats: Vec<f64> = Vec::new();
                let mut is_float = false;
                let mut kind_known = false;
                for v in data_rc.borrow().iter() {
                    match v {
                        Value::Int(n) => {
                            if kind_known && is_float {
                                return Err(Diagnostic::error(
                                    "R003",
                                    file,
                                    span,
                                    "Mixed element types in 'tensor.from_list' data.",
                                    "Use a homogeneous List<i32> or List<f64>.",
                                ));
                            }
                            kind_known = true;
                            ints.push(*n);
                        }
                        Value::Float32(n) => {
                            if kind_known && !is_float {
                                return Err(Diagnostic::error(
                                    "R003",
                                    file,
                                    span,
                                    "Mixed element types in 'tensor.from_list' data.",
                                    "Use a homogeneous List<i32> or List<f64>.",
                                ));
                            }
                            kind_known = true;
                            is_float = true;
                            floats.push(f64::from(*n));
                        }
                        Value::Float(n) => {
                            if kind_known && !is_float {
                                return Err(Diagnostic::error(
                                    "R003",
                                    file,
                                    span,
                                    "Mixed element types in 'tensor.from_list' data.",
                                    "Use a homogeneous List<i32> or List<f64>.",
                                ));
                            }
                            kind_known = true;
                            is_float = true;
                            floats.push(*n);
                        }
                        other => {
                            return Err(Diagnostic::error(
                                "R003",
                                file,
                                span,
                                format!(
                                    "Unsupported element type '{}' in 'tensor.from_list' data.",
                                    other.type_name()
                                ),
                                "Use a List<i32> or List<f64> for tensor data.",
                            ));
                        }
                    }
                }
                let res = if is_float {
                    Tensor::from_f64(&floats, dtype, &shape)
                } else {
                    Tensor::from_i32(&ints, dtype, &shape)
                };
                tensor_result(file, span, callee, res)
            }
            _ => err_args(file, span, callee, "a List<i32|f64> and List<i32> shape"),
        },
        "tensor.to_f32" => match &args {
            [Value::Tensor(t)] => tensor_result(file, span, callee, t.to_f32()),
            _ => err_args(file, span, callee, "1 Tensor<f64>"),
        },
        "tensor.to_f64" => match &args {
            [Value::Tensor(t)] => tensor_result(file, span, callee, t.to_f64()),
            _ => err_args(file, span, callee, "1 Tensor<f32>"),
        },
        "tensor.add" => match &args {
            [Value::Tensor(a), Value::Tensor(b)] => {
                tensor_result(file, span, callee, Tensor::add(a, b))
            }
            _ => err_args(file, span, callee, "2 Tensor values"),
        },
        "tensor.sub" => match &args {
            [Value::Tensor(a), Value::Tensor(b)] => {
                tensor_result(file, span, callee, Tensor::sub(a, b))
            }
            _ => err_args(file, span, callee, "2 Tensor values"),
        },
        "tensor.mul" => match &args {
            [Value::Tensor(a), Value::Tensor(b)] => {
                tensor_result(file, span, callee, Tensor::mul(a, b))
            }
            _ => err_args(file, span, callee, "2 Tensor values"),
        },
        "tensor.div" => match &args {
            [Value::Tensor(a), Value::Tensor(b)] => {
                tensor_result(file, span, callee, Tensor::div(a, b))
            }
            _ => err_args(file, span, callee, "2 Tensor values"),
        },
        "tensor.matmul" => match &args {
            [Value::Tensor(a), Value::Tensor(b)] => {
                tensor_result(file, span, callee, Tensor::matmul(a, b))
            }
            _ => err_args(file, span, callee, "2 Tensor values"),
        },
        "tensor.reshape" => match &args {
            [Value::Tensor(t), Value::List(shape_rc)] => {
                let shape = extract_i64_list(shape_rc, file, span, callee)?;
                tensor_result(file, span, callee, Tensor::reshape(t, &shape))
            }
            _ => err_args(file, span, callee, "1 Tensor and 1 List<i32> shape"),
        },
        "tensor.sum" => match &args {
            [Value::Tensor(t)] => match t.sum() {
                Ok(v) => Ok(tensor_scalar_value(v)),
                Err(e) => Err(tensor_diag(file, span, e)),
            },
            _ => err_args(file, span, callee, "1 Tensor"),
        },
        "tensor.shape" => match &args {
            [Value::Tensor(t)] => Ok(Value::list(
                t.shape()
                    .iter()
                    .map(|&d| Value::Int(d as i32))
                    .collect(),
            )),
            _ => err_args(file, span, callee, "1 Tensor"),
        },
        "tensor.rank" => match &args {
            [Value::Tensor(t)] => Ok(Value::Int(t.rank() as i32)),
            _ => err_args(file, span, callee, "1 Tensor"),
        },
        "tensor.numel" => match &args {
            [Value::Tensor(t)] => Ok(Value::Int(t.numel() as i32)),
            _ => err_args(file, span, callee, "1 Tensor"),
        },
        "tensor.dtype" => match &args {
            [Value::Tensor(t)] => Ok(Value::String(t.dtype_name().to_string())),
            _ => err_args(file, span, callee, "1 Tensor"),
        },
        "tensor.at" => match &args {
            [Value::Tensor(t), Value::List(idx_rc)] => {
                let indices = extract_i64_list(idx_rc, file, span, callee)?;
                match t.at(&indices) {
                    Ok(v) => Ok(tensor_scalar_value(v)),
                    Err(e) => Err(tensor_diag(file, span, e)),
                }
            }
            _ => err_args(file, span, callee, "1 Tensor and 1 List<i32> indices"),
        },
        "io.input" => match &args {
            [Value::String(prompt)] => {
                use std::io::Write as _;
                print!("{}", prompt);
                let _ = std::io::stdout().flush();
                let mut line = String::new();
                match std::io::stdin().read_line(&mut line) {
                    Ok(0) => Err(Diagnostic::error(
                        "R036",
                        file,
                        span,
                        "No input available: standard input reached end-of-file in 'io.input'.",
                        "Run the program in a terminal and type a line, or pipe input into it.",
                    )),
                    Ok(_) => {
                        if line.ends_with('\n') {
                            line.pop();
                            if line.ends_with('\r') {
                                line.pop();
                            }
                        }
                        Ok(Value::String(line))
                    }
                    Err(e) => Err(Diagnostic::error(
                        "R036",
                        file,
                        span,
                        format!("Could not read input in 'io.input': {}.", e),
                        "Run the program in a terminal and type a line, or pipe input into it.",
                    )),
                }
            }
            _ => err_args(file, span, callee, "1 String prompt"),
        },
        "convert.to_number" => match &args {
            [Value::String(s)] => core_std::parse_number(s).map(Value::Float).map_err(|e| {
                Diagnostic::error(
                    "R037",
                    file,
                    span,
                    format!("Cannot convert to a number in 'convert.to_number': {}", e),
                    "Pass numeric text such as \"42\" or \"2.5\", for example from 'io.input'.",
                )
            }),
            _ => err_args(file, span, callee, "1 String"),
        },
        "convert.to_int" => match &args {
            [Value::String(s)] => core_std::parse_int(s).map(Value::Int).map_err(|e| {
                Diagnostic::error(
                    "R037",
                    file,
                    span,
                    format!("Cannot convert to an integer in 'convert.to_int': {}", e),
                    "Pass integer text such as \"42\" or \"-7\"; float text like \"42.0\" is not accepted.",
                )
            }),
            _ => err_args(file, span, callee, "1 String"),
        },
        "convert.to_string" => match &args {
            [v] if v.is_numeric() => Ok(Value::String(v.display_text())),
            _ => err_args(file, span, callee, "1 number (i32, i64, f32, or f64)"),
        },
        "json.parse" => match &args {
            [Value::String(s)] => core_std::json_parse_object(s)
                .map(|map| {
                    Value::map(
                        map.into_iter()
                            .map(|(k, v)| (MapKey::String(k), Value::String(v)))
                            .collect(),
                    )
                })
                .map_err(|e| {
                    Diagnostic::error(
                        "R038",
                        file,
                        span,
                        format!("Cannot parse JSON in 'json.parse': {}", e),
                        "Pass a JSON object such as \"{\\\"name\\\": \\\"value\\\"}\".",
                    )
                }),
            _ => err_args(file, span, callee, "1 String"),
        },
        "json.stringify" => match &args {
            [Value::Map(rc)] => {
                let mut map = BTreeMap::new();
                for (k, v) in rc.borrow().iter() {
                    match (k, v) {
                        (MapKey::String(key), Value::String(val)) => {
                            map.insert(key.clone(), val.clone());
                        }
                        _ => {
                            return Err(Diagnostic::error(
                                "R003",
                                file,
                                span,
                                format!(
                                    "Type mismatch in 'json.stringify': expected 'Map<String, String>', got '{}'.",
                                    args[0].type_name()
                                ),
                                "Pass a Map<String, String>, for example the result of 'json.parse'.",
                            ));
                        }
                    }
                }
                Ok(Value::String(core_std::json_stringify_object(&map)))
            }
            _ => err_args(file, span, callee, "1 Map<String, String>"),
        },
        "json.is_valid" => match &args {
            [Value::String(s)] => Ok(Value::Bool(core_std::json_is_valid(s))),
            _ => err_args(file, span, callee, "1 String"),
        },
        "fs.read_text" => match &args {
            [Value::String(path)] => {
                let resolved = sandbox_path(file, span, path)?;
                use std::io::Read as _;
                let meta = std::fs::metadata(&resolved).map_err(|e| fs_error(file, span, callee, path, &e))?;
                if meta.is_dir() {
                    return Err(fs_error_msg(
                        file,
                        span,
                        format!("'{}' is a folder, not a file, in 'fs.read_text'.", path),
                        "Pass the path of a text file inside the program folder.",
                    ));
                }
                if meta.len() > FS_MAX_TEXT_BYTES {
                    return Err(fs_error_msg(
                        file,
                        span,
                        format!(
                            "File '{}' is too large to read as text ({} bytes); the limit is {} bytes.",
                            path,
                            meta.len(),
                            FS_MAX_TEXT_BYTES
                        ),
                        "Read a smaller text file (10 MiB or less).",
                    ));
                }
                let mut content = String::new();
                std::fs::File::open(&resolved)
                    .and_then(|f| f.take(FS_MAX_TEXT_BYTES + 1).read_to_string(&mut content))
                    .map_err(|e| fs_error(file, span, callee, path, &e))?;
                if content.len() as u64 > FS_MAX_TEXT_BYTES {
                    return Err(fs_error_msg(
                        file,
                        span,
                        format!("File '{}' is too large to read as text; the limit is {} bytes.", path, FS_MAX_TEXT_BYTES),
                        "Read a smaller text file (10 MiB or less).",
                    ));
                }
                Ok(Value::String(content))
            }
            _ => err_args(file, span, callee, "1 String path"),
        },
        "fs.write_text" => match &args {
            [Value::String(path), Value::String(content)] => {
                let resolved = sandbox_path(file, span, path)?;
                if resolved.is_dir() {
                    return Err(fs_error_msg(
                        file,
                        span,
                        format!("'{}' is a folder, not a file, in 'fs.write_text'.", path),
                        "Pass the path of a text file inside the program folder.",
                    ));
                }
                match resolved.parent() {
                    Some(parent) if parent.is_dir() => {}
                    _ => {
                        return Err(fs_error_msg(
                            file,
                            span,
                            format!("Parent folder of '{}' does not exist in 'fs.write_text'.", path),
                            "Create the folder first; 'fs.write_text' does not create folders.",
                        ));
                    }
                }
                std::fs::write(&resolved, content)
                    .map(|_| Value::Unit)
                    .map_err(|e| fs_error(file, span, callee, path, &e))
            }
            _ => err_args(file, span, callee, "String path and String content"),
        },
        "fs.exists" => match &args {
            [Value::String(path)] => {
                let resolved = sandbox_path(file, span, path)?;
                Ok(Value::Bool(resolved.exists()))
            }
            _ => err_args(file, span, callee, "1 String path"),
        },
        "fs.list_dir" => match &args {
            [Value::String(path)] => {
                let resolved = sandbox_path(file, span, path)?;
                let entries = std::fs::read_dir(&resolved)
                    .map_err(|e| fs_error(file, span, callee, path, &e))?;
                let mut names: Vec<String> = Vec::new();
                for entry in entries {
                    let entry = entry.map_err(|e| fs_error(file, span, callee, path, &e))?;
                    names.push(entry.file_name().to_string_lossy().into_owned());
                }
                names.sort();
                Ok(Value::list(names.into_iter().map(Value::String).collect()))
            }
            _ => err_args(file, span, callee, "1 String path"),
        },
        "fs.size" => match &args {
            [Value::String(path)] => {
                let resolved = sandbox_path(file, span, path)?;
                let meta = std::fs::metadata(&resolved)
                    .map_err(|e| fs_error(file, span, callee, path, &e))?;
                i32::try_from(meta.len()).map(Value::Int).map_err(|_| {
                    fs_error_msg(
                        file,
                        span,
                        format!("Size of '{}' exceeds the i32 range in 'fs.size'.", path),
                        "Use 'fs.size' on a file smaller than 2 GiB.",
                    )
                })
            }
            _ => err_args(file, span, callee, "1 String path"),
        },
        "env.get" => match &args {
            [Value::String(name)] => {
                if !core_std::env_allowed(name) {
                    return Err(env_denied(file, span, callee, name));
                }
                match std::env::var(name) {
                    Ok(value) => Ok(Value::String(value)),
                    Err(std::env::VarError::NotPresent) => Err(Diagnostic::error(
                        "R023",
                        file,
                        span,
                        format!("Environment variable '{}' is allowed but not set.", name),
                        "Set the variable before running, or check 'env.exists' first.",
                    )),
                    Err(std::env::VarError::NotUnicode(_)) => Err(Diagnostic::error(
                        "R023",
                        file,
                        span,
                        format!("Environment variable '{}' does not contain valid UTF-8 text.", name),
                        "Set the variable to UTF-8 text before running.",
                    )),
                }
            }
            _ => err_args(file, span, callee, "1 String name"),
        },
        "env.exists" => match &args {
            [Value::String(name)] => {
                if !core_std::env_allowed(name) {
                    return Err(env_denied(file, span, callee, name));
                }
                Ok(Value::Bool(std::env::var_os(name).is_some()))
            }
            _ => err_args(file, span, callee, "1 String name"),
        },
        _ => Err(Diagnostic::error(
            "R007",
            file,
            span,
            format!("Unknown standard library function '{}'.", callee),
            "Check the module name and function spelling.",
        )),
    }
}

/// Maximum file size `fs.read_text` will load (10 MiB).
const FS_MAX_TEXT_BYTES: u64 = 10 * 1024 * 1024;

fn sandbox_path(file: &str, span: Span, path: &str) -> Result<std::path::PathBuf, Diagnostic> {
    core_std::fs_sandbox_path(path).map_err(|e| {
        Diagnostic::error(
            "R021",
            file,
            span,
            e,
            "Use a relative path inside the program folder, such as \"data.txt\" or \"notes/today.txt\".",
        )
    })
}

fn fs_error(file: &str, span: Span, callee: &str, path: &str, err: &std::io::Error) -> Diagnostic {
    let hint = if err.kind() == std::io::ErrorKind::NotFound {
        "Check that the path exists inside the program folder, or create it with 'fs.write_text' first."
    } else if err.kind() == std::io::ErrorKind::InvalidData {
        "The file is not valid UTF-8 text; 'fs.read_text' reads text files only."
    } else {
        "Check the path and file permissions inside the program folder."
    };
    Diagnostic::error(
        "R022",
        file,
        span,
        format!("Filesystem error in '{}' for '{}': {}.", callee, path, err),
        hint,
    )
}

fn fs_error_msg(file: &str, span: Span, message: String, hint: &str) -> Diagnostic {
    Diagnostic::error("R022", file, span, message, hint)
}

fn env_denied(file: &str, span: Span, callee: &str, name: &str) -> Diagnostic {
    Diagnostic::error(
        "R021",
        file,
        span,
        format!(
            "Environment variable '{}' is not allowed in '{}'.",
            name, callee
        ),
        "Allow it explicitly by listing it in VEYXON_ALLOW_ENV, for example VEYXON_ALLOW_ENV=NAME.",
    )
}

fn tensor_diag(file: &str, span: Span, err: veyxon_tensor::TensorError) -> Diagnostic {
    Diagnostic::error(err.code, file, span, err.message, err.hint)
}

fn tensor_result(
    file: &str,
    span: Span,
    _callee: &str,
    res: Result<Tensor, veyxon_tensor::TensorError>,
) -> Result<Value, Diagnostic> {
    res.map(Value::Tensor)
        .map_err(|e| tensor_diag(file, span, e))
}

fn tensor_ctor_annotation_error(file: &str, span: Span, callee: &str) -> Result<Value, Diagnostic> {
    Err(Diagnostic::error(
        "R031",
        file,
        span,
        format!(
            "Tensor constructor '{}' requires a Tensor<f32|f64|i32> annotation.",
            callee
        ),
        "Annotate the variable, e.g.: x: Tensor<f32> = tensor.zeros([2, 3])",
    ))
}

fn extract_i64_list(
    rc: &std::rc::Rc<veyxon_runtime::TrackedCell<Vec<Value>, false>>,
    file: &str,
    span: Span,
    callee: &str,
) -> Result<Vec<i64>, Diagnostic> {
    let items = rc.borrow();
    let mut out = Vec::with_capacity(items.len());
    for v in items.iter() {
        match v {
            Value::Int(n) => out.push(*n as i64),
            other => {
                return Err(Diagnostic::error(
                    "R003",
                    file,
                    span,
                    format!(
                        "Expected List<i32> in '{}', found element of type '{}'.",
                        callee,
                        other.type_name()
                    ),
                    "Pass a List<i32> of integer values.",
                ));
            }
        }
    }
    Ok(out)
}

fn tensor_scalar_value(v: TensorScalar) -> Value {
    match v {
        TensorScalar::I32(n) => Value::Int(n),
        TensorScalar::F64(n) => Value::Float(n),
    }
}

fn err_args(file: &str, span: Span, callee: &str, expected: &str) -> Result<Value, Diagnostic> {
    Err(Diagnostic::error(
        "R003",
        file,
        span,
        format!("Invalid arguments for '{}': expected {}.", callee, expected),
        format!("Pass {} to '{}'.", expected, callee),
    ))
}
