use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PkgError {
    pub code: &'static str,
    pub message: String,
    pub hint: String,
}

impl PkgError {
    pub fn new(code: &'static str, message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            hint: hint.into(),
        }
    }
}

impl fmt::Display for PkgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "error[{}]: {}\n  hint: {}",
            self.code, self.message, self.hint
        )
    }
}

impl std::error::Error for PkgError {}

pub type PkgResult<T> = Result<T, PkgError>;
