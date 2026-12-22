use veyxon_diag::{Diagnostic, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WasmTarget {
    /// Browser / Node.js WebAssembly (`wasm32-unknown-unknown`) via lightweight JS host imports.
    Wasm32Web,
    /// WASI 0.2 Component Model (`wasm32-wasip2`) via `veyxon-rt-wasi` + `wasmtime`.
    Wasm32Wasip2,
    /// Unspecified WASI alias (`wasm32-wasi`) rejected in favor of explicit `--target wasm32-wasip2`.
    Wasm32Wasi,
}

impl WasmTarget {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "wasm32-web" | "wasm32-unknown-unknown" => Some(Self::Wasm32Web),
            "wasm32-wasip2" => Some(Self::Wasm32Wasip2),
            "wasm32-wasi" | "wasm32-wasip1" | "wasi" => Some(Self::Wasm32Wasi),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Wasm32Web => "wasm32-web",
            Self::Wasm32Wasip2 => "wasm32-wasip2",
            Self::Wasm32Wasi => "wasm32-wasi",
        }
    }

    pub fn cache_dir_name(self) -> &'static str {
        match self {
            Self::Wasm32Web => "wasm-web",
            Self::Wasm32Wasip2 => "wasm-wasip2",
            Self::Wasm32Wasi => "wasm-wasi",
        }
    }

    pub fn triple(self) -> &'static str {
        match self {
            Self::Wasm32Web => "wasm32-unknown-unknown",
            Self::Wasm32Wasip2 => "wasm32-wasip2",
            Self::Wasm32Wasi => "wasm32-wasip1",
        }
    }

    pub fn ensure_supported(self, file: &str, span: Span) -> Result<(), Vec<Diagnostic>> {
        match self {
            Self::Wasm32Web | Self::Wasm32Wasip2 => Ok(()),
            Self::Wasm32Wasi => Err(vec![Diagnostic::error(
                "WASM005",
                file,
                span,
                "Generic target 'wasm32-wasi' is not enabled; specify the explicit WASI 0.2 Component Model target.",
                "Use '--target wasm32-wasip2' for WASI 0.2 components or '--target wasm32-web' for browser/Node WebAssembly.",
            )]),
        }
    }
}

pub fn wasm_target_registry_summary() -> &'static str {
    "wasm32-web (wasm32-unknown-unknown), wasm32-wasip2 (WASI 0.2 Component Model)"
}
