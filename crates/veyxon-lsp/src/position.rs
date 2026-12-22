use std::path::{Path, PathBuf};

use lsp_types::{Position, Range, Uri};
use veyxon_diag::Span;

/// Convert a VEYXON 1-based `(line, char_col, char_len)` `Span` into a 0-based UTF-16 LSP `Range`.
pub fn span_to_lsp_range(source: &str, span: Span) -> Range {
    let target_line = span.line.saturating_sub(1);
    let line_text = source.lines().nth(target_line).unwrap_or("");
    let start_char_idx = span.column.saturating_sub(1);
    let char_len = span.len.max(1);

    let mut start_utf16: u32 = 0;
    let mut end_utf16: u32 = 0;
    let mut chars_seen = 0usize;

    for ch in line_text.chars() {
        let u16_len = ch.len_utf16() as u32;
        if chars_seen < start_char_idx {
            start_utf16 += u16_len;
            end_utf16 += u16_len;
        } else if chars_seen < start_char_idx + char_len {
            end_utf16 += u16_len;
        } else {
            break;
        }
        chars_seen += 1;
    }

    if end_utf16 == start_utf16 {
        end_utf16 = start_utf16 + 1;
    }

    Range::new(
        Position::new(target_line as u32, start_utf16),
        Position::new(target_line as u32, end_utf16),
    )
}

/// Convert a 0-based UTF-16 LSP `Position` into VEYXON 1-based `(line, char_col)`.
pub fn lsp_position_to_line_char(source: &str, pos: Position) -> (usize, usize) {
    let target_line = pos.line as usize;
    let line_text = source.lines().nth(target_line).unwrap_or("");
    let mut utf16_acc: u32 = 0;
    let mut char_col = 0usize;

    for ch in line_text.chars() {
        let u16_len = ch.len_utf16() as u32;
        if utf16_acc + u16_len > pos.character {
            break;
        }
        utf16_acc += u16_len;
        char_col += 1;
    }

    (target_line + 1, char_col + 1)
}

fn is_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

/// Extract `(identifier_at_cursor, optional_module_qualifier_before_dot)` at `pos`.
pub fn word_at_position(source: &str, pos: Position) -> (String, Option<String>) {
    let line_text = source.lines().nth(pos.line as usize).unwrap_or("");
    let (_, char_col_1based) = lsp_position_to_line_char(source, pos);
    let chars: Vec<char> = line_text.chars().collect();
    let cursor = char_col_1based.saturating_sub(1).min(chars.len());

    let mut start = cursor;
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = cursor;
    while end < chars.len() && is_ident_char(chars[end]) {
        end += 1;
    }

    let ident: String = chars[start..end].iter().collect();

    // Check if preceded by `<qualifier>.`
    let qualifier = if start > 0 && chars[start - 1] == '.' {
        let dot_idx = start - 1;
        let mut q_start = dot_idx;
        while q_start > 0 && is_ident_char(chars[q_start - 1]) {
            q_start -= 1;
        }
        if q_start < dot_idx {
            Some(chars[q_start..dot_idx].iter().collect())
        } else {
            None
        }
    } else {
        None
    };

    (ident, qualifier)
}

/// Convert a `file://` LSP `Uri` into a local `PathBuf`.
pub fn uri_to_path_buf(uri: &Uri) -> Option<PathBuf> {
    let raw = uri.as_str();
    let rest = raw.strip_prefix("file://")?;
    let decoded = percent_decode(rest);
    #[cfg(windows)]
    {
        // Strip leading slash before Windows drive letter (`file:///F:/...` -> `F:/...`).
        let trimmed = if decoded.starts_with('/') && decoded.as_bytes().get(2) == Some(&b':') {
            &decoded[1..]
        } else {
            &decoded
        };
        Some(PathBuf::from(trimmed.replace('/', "\\")))
    }
    #[cfg(not(windows))]
    {
        Some(PathBuf::from(decoded))
    }
}

/// Convert a local filesystem `Path` into a `file://` LSP `Uri`.
pub fn path_to_uri(path: &Path) -> Option<Uri> {
    let abs = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let s = abs.to_string_lossy().replace('\\', "/");
    let clean = s.strip_prefix("//?/").unwrap_or(&s);
    let uri_str = if clean.starts_with('/') {
        format!("file://{}", percent_encode_path(clean))
    } else {
        format!("file:///{}", percent_encode_path(clean))
    };
    uri_str.parse::<Uri>().ok()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_encode_path(path: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(path.len());
    for &b in path.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~' | b':') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{:02X}", b);
        }
    }
    out
}
