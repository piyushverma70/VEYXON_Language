use std::fmt;

/// Byte-and-line source span within a `.ve` file.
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

/// Closest candidate name for a typo, for "Did you mean ...?" hints.
/// Returns `None` when nothing is close enough to suggest confidently.
pub fn did_you_mean<'a>(
    name: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    fn distance(a: &str, b: &str) -> usize {
        let a: Vec<char> = a.chars().collect();
        let b: Vec<char> = b.chars().collect();
        let mut prev: Vec<usize> = (0..=b.len()).collect();
        for (i, ca) in a.iter().enumerate() {
            let mut cur = vec![i + 1];
            for (j, cb) in b.iter().enumerate() {
                let cost = usize::from(ca != cb);
                cur.push((prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1));
            }
            prev = cur;
        }
        let mut best = prev[b.len()];
        // Adjacent transposition ("shwo" -> "show") counts as one typo.
        if a.len() == b.len() {
            let diff: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i]).collect();
            if diff.len() == 2
                && diff[1] == diff[0] + 1
                && a[diff[0]] == b[diff[1]]
                && a[diff[1]] == b[diff[0]]
            {
                best = best.min(1);
            }
        }
        best
    }
    let limit = if name.chars().count() <= 4 { 1 } else { 2 };
    candidates
        .into_iter()
        .filter(|c| *c != name)
        .map(|c| (distance(name, c), c))
        .filter(|(d, _)| *d <= limit)
        .min_by_key(|(d, _)| *d)
        .map(|(_, c)| c)
}

#[cfg(test)]
mod did_you_mean_tests {
    use super::did_you_mean;
    #[test]
    fn suggests_close_names_only() {
        assert_eq!(
            did_you_mean("shwo", ["show", "function", "end"]),
            Some("show")
        );
        assert_eq!(did_you_mean("coutn", ["count", "total"]), Some("count"));
        assert_eq!(did_you_mean("zebra", ["show", "count"]), None);
        assert_eq!(did_you_mean("show", ["show"]), None);
    }
}
