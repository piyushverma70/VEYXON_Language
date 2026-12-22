use std::fmt;

/// Byte-and-line source span within a `.vy` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub line: usize,
    pub column: usize,
    pub len: usize,
}

impl Span {
    pub fn new(line: usize, column: usize, len: usize) -> Self {
        Self {
            line,
            column,
            len: len.max(1),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Severity::Error => write!(f, "error"),
            Severity::Warning => write!(f, "warning"),
        }
    }
}

/// Structured, beginner-friendly diagnostic message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: &'static str,
    pub severity: Severity,
    pub message: String,
    pub file: String,
    pub span: Span,
    pub suggestion: String,
}

impl Diagnostic {
    pub fn error(
        code: &'static str,
        file: impl Into<String>,
        span: Span,
        message: impl Into<String>,
        suggestion: impl Into<String>,
    ) -> Self {
        Self {
            code,
            severity: Severity::Error,
            message: message.into(),
            file: file.into(),
            span,
            suggestion: suggestion.into(),
        }
    }

    /// Render the diagnostic with file location, source line, caret underline, and fix hint.
    pub fn format_with_source(&self, source: &str) -> String {
        let mut out = format!(
            "{}[{}]: {}\n  --> {}:{}:{}\n",
            self.severity, self.code, self.message, self.file, self.span.line, self.span.column
        );

        if let Some(line_text) = source.lines().nth(self.span.line.saturating_sub(1)) {
            let line_num = self.span.line.to_string();
            let pad = " ".repeat(line_num.len());
            let caret_pad = " ".repeat(self.span.column.saturating_sub(1));
            let carets = "^".repeat(self.span.len.max(1));
            out.push_str(&format!("  {} |\n", pad));
            out.push_str(&format!("  {} | {}\n", line_num, line_text));
            out.push_str(&format!("  {} | {}{}\n", pad, caret_pad, carets));
        }

        if !self.suggestion.is_empty() {
            out.push_str(&format!("  help: {}\n", self.suggestion));
        }

        out
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}[{}]: {} ({}:{}:{}) - help: {}",
            self.severity,
            self.code,
            self.message,
            self.file,
            self.span.line,
            self.span.column,
            self.suggestion
        )
    }
}

impl std::error::Error for Diagnostic {}
