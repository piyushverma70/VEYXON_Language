//! Core standard-library primitives shared by the interpreter, VM, and
//! native runtime: number parsing, JSON, sandboxed filesystem paths, and
//! environment-variable allowlisting.
//!
//! Everything here is dependency-free and fail-closed: JSON input is size,
//! depth, and key-count limited; filesystem paths cannot escape the sandbox
//! root (including through symlinks); environment access is deny-by-default.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// Maximum accepted JSON input size (1 MiB).
pub const JSON_MAX_INPUT_BYTES: usize = 1024 * 1024;
/// Maximum JSON nesting depth.
pub const JSON_MAX_DEPTH: usize = 32;
/// Maximum total number of object keys in one JSON document.
pub const JSON_MAX_KEYS: usize = 10_000;

/// Parse a finite `f64` from text. Surrounding whitespace is ignored;
/// empty input, invalid text, `NaN`, and infinities are rejected.
pub fn parse_number(s: &str) -> Result<f64, String> {
    let t = s.trim();
    if t.is_empty() {
        return Err("Cannot convert empty text to a number.".to_string());
    }
    let n: f64 = t
        .parse()
        .map_err(|_| format!("'{}' is not a valid number.", t))?;
    if !n.is_finite() {
        return Err(format!(
            "'{}' is not a finite number; NaN and infinity are not allowed.",
            t
        ));
    }
    Ok(n)
}

/// Parse an `i32` from integer text only. Surrounding whitespace is
/// ignored; float text such as `"42.0"` is rejected.
pub fn parse_int(s: &str) -> Result<i32, String> {
    let t = s.trim();
    if t.is_empty() {
        return Err("Cannot convert empty text to an integer.".to_string());
    }
    let digits = t.strip_prefix(['+', '-']).unwrap_or(t);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "'{}' is not a valid integer; use integer text such as \"42\" or \"-7\".",
            t
        ));
    }
    t.parse::<i32>()
        .map_err(|_| format!("'{}' is outside the i32 range.", t))
}

// ---------------------------------------------------------------------------
// JSON
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum JsonValue {
    Str(String),
    /// Raw number text, exactly as written in the input.
    Num(String),
    Bool(bool),
    Null,
    Arr(Vec<JsonValue>),
    Obj(Vec<(String, JsonValue)>),
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
    keys_seen: usize,
}

impl<'a> JsonParser<'a> {
    fn new(text: &'a str) -> Result<Self, String> {
        if text.len() > JSON_MAX_INPUT_BYTES {
            return Err(format!(
                "JSON input is too large ({} bytes); the limit is {} bytes.",
                text.len(),
                JSON_MAX_INPUT_BYTES
            ));
        }
        Ok(Self {
            bytes: text.as_bytes(),
            pos: 0,
            keys_seen: 0,
        })
    }

    fn error(&self, what: &str) -> String {
        format!("Invalid JSON at byte {}: {}.", self.pos, what)
    }

    fn skip_ws(&mut self) {
        while matches!(self.bytes.get(self.pos), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn expect(&mut self, b: u8) -> Result<(), String> {
        if self.peek() == Some(b) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.error(&format!("expected '{}'", b as char)))
        }
    }

    fn parse_document(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        let value = self.parse_value(0)?;
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(self.error("unexpected trailing characters"));
        }
        Ok(value)
    }

    fn parse_value(&mut self, depth: usize) -> Result<JsonValue, String> {
        if depth > JSON_MAX_DEPTH {
            return Err(format!(
                "JSON is nested too deeply; the limit is {} levels.",
                JSON_MAX_DEPTH
            ));
        }
        match self.peek() {
            Some(b'{') => self.parse_object(depth),
            Some(b'[') => self.parse_array(depth),
            Some(b'"') => Ok(JsonValue::Str(self.parse_string()?)),
            Some(b't') => self.parse_literal("true", JsonValue::Bool(true)),
            Some(b'f') => self.parse_literal("false", JsonValue::Bool(false)),
            Some(b'n') => self.parse_literal("null", JsonValue::Null),
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            _ => Err(self.error("expected a JSON value")),
        }
    }

    fn parse_literal(&mut self, lit: &str, value: JsonValue) -> Result<JsonValue, String> {
        if self.bytes[self.pos..].starts_with(lit.as_bytes()) {
            self.pos += lit.len();
            Ok(value)
        } else {
            Err(self.error(&format!("expected '{}'", lit)))
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JsonValue, String> {
        self.expect(b'{')?;
        let mut entries = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Obj(entries));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(self.error("expected an object key string"));
            }
            let key = self.parse_string()?;
            self.keys_seen += 1;
            if self.keys_seen > JSON_MAX_KEYS {
                return Err(format!(
                    "JSON has too many object keys; the limit is {}.",
                    JSON_MAX_KEYS
                ));
            }
            self.skip_ws();
            self.expect(b':')?;
            self.skip_ws();
            let value = self.parse_value(depth + 1)?;
            entries.push((key, value));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonValue::Obj(entries));
                }
                _ => return Err(self.error("expected ',' or '}' in object")),
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<JsonValue, String> {
        self.expect(b'[')?;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Arr(items));
        }
        loop {
            self.skip_ws();
            items.push(self.parse_value(depth + 1)?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Arr(items));
                }
                _ => return Err(self.error("expected ',' or ']' in array")),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let Some(b) = self.peek() else {
                return Err(self.error("unterminated string"));
            };
            match b {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    let esc = self
                        .peek()
                        .ok_or_else(|| self.error("unterminated escape"))?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => out.push(self.parse_unicode_escape()?),
                        _ => return Err(self.error("invalid string escape")),
                    }
                }
                0x00..=0x1F => {
                    return Err(self.error("unescaped control character in string"));
                }
                _ => {
                    // Copy one full UTF-8 character (input is a &str).
                    let rest = &self.bytes[self.pos..];
                    let ch_len = utf8_len(rest[0]);
                    let s = std::str::from_utf8(&rest[..ch_len.min(rest.len())])
                        .map_err(|_| self.error("invalid UTF-8 in string"))?;
                    out.push_str(s);
                    self.pos += ch_len;
                }
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u32, String> {
        let mut value: u32 = 0;
        for _ in 0..4 {
            let b = self
                .peek()
                .ok_or_else(|| self.error("truncated \\u escape"))?;
            let digit = (b as char)
                .to_digit(16)
                .ok_or_else(|| self.error("invalid hex digit in \\u escape"))?;
            value = value * 16 + digit;
            self.pos += 1;
        }
        Ok(value)
    }

    fn parse_unicode_escape(&mut self) -> Result<char, String> {
        let first = self.parse_hex4()?;
        if (0xD800..0xDC00).contains(&first) {
            // High surrogate: a "\uDC00"-style low surrogate must follow.
            if self.bytes[self.pos..].starts_with(b"\\u") {
                self.pos += 2;
                let second = self.parse_hex4()?;
                if (0xDC00..0xE000).contains(&second) {
                    let cp = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
                    return char::from_u32(cp).ok_or_else(|| self.error("invalid unicode escape"));
                }
            }
            return Err(self.error("unpaired surrogate in \\u escape"));
        }
        if (0xDC00..0xE000).contains(&first) {
            return Err(self.error("unpaired surrogate in \\u escape"));
        }
        char::from_u32(first).ok_or_else(|| self.error("invalid unicode escape"))
    }

    fn parse_number(&mut self) -> Result<JsonValue, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(self.error("invalid number")),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.error("invalid number: digit required after '.'"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.error("invalid number: digit required in exponent"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let raw = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| self.error("invalid number"))?
            .to_string();
        Ok(JsonValue::Num(raw))
    }
}

fn utf8_len(first: u8) -> usize {
    if first < 0x80 {
        1
    } else if first >> 5 == 0b110 {
        2
    } else if first >> 4 == 0b1110 {
        3
    } else {
        4
    }
}

fn escape_json_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_compact(value: &JsonValue, out: &mut String) {
    match value {
        JsonValue::Str(s) => escape_json_string(s, out),
        JsonValue::Num(raw) => out.push_str(raw),
        JsonValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JsonValue::Null => out.push_str("null"),
        JsonValue::Arr(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_compact(item, out);
            }
            out.push(']');
        }
        JsonValue::Obj(entries) => {
            out.push('{');
            for (i, (k, v)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                escape_json_string(k, out);
                out.push(':');
                write_compact(v, out);
            }
            out.push('}');
        }
    }
}

/// Parse a top-level JSON object into a string map. String values are kept
/// as-is; numbers, booleans, and `null` become their JSON text; nested
/// objects/arrays become compact JSON text. Duplicate keys: last wins.
pub fn json_parse_object(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut parser = JsonParser::new(text)?;
    let value = parser.parse_document()?;
    let JsonValue::Obj(entries) = value else {
        return Err("JSON top level must be an object such as {\"name\": \"value\"}.".to_string());
    };
    let mut map = BTreeMap::new();
    for (key, value) in entries {
        let text_value = match value {
            JsonValue::Str(s) => s,
            other => {
                let mut out = String::new();
                write_compact(&other, &mut out);
                out
            }
        };
        map.insert(key, text_value);
    }
    Ok(map)
}

/// Serialize a string map as a JSON object with every value quoted and
/// escaped as a JSON string. Keys are emitted in sorted order.
pub fn json_stringify_object(map: &BTreeMap<String, String>) -> String {
    let mut out = String::from("{");
    for (i, (k, v)) in map.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        escape_json_string(k, &mut out);
        out.push(':');
        escape_json_string(v, &mut out);
    }
    out.push('}');
    out
}

/// Whether `text` is any valid JSON value, under the same size, depth, and
/// key-count limits as [`json_parse_object`].
pub fn json_is_valid(text: &str) -> bool {
    match JsonParser::new(text) {
        Ok(mut parser) => parser.parse_document().is_ok(),
        Err(_) => false,
    }
}

// ---------------------------------------------------------------------------
// Filesystem sandbox
// ---------------------------------------------------------------------------

fn sandbox_root() -> Result<PathBuf, String> {
    let root = match std::env::var_os("VEYXON_FS_ROOT") {
        Some(v) if !v.is_empty() => {
            let p = PathBuf::from(v);
            if p.is_absolute() {
                p
            } else {
                std::env::current_dir()
                    .map_err(|e| format!("Cannot determine the current folder: {}.", e))?
                    .join(p)
            }
        }
        _ => std::env::current_dir()
            .map_err(|e| format!("Cannot determine the current folder: {}.", e))?,
    };
    root.canonicalize().map_err(|e| {
        format!(
            "Sandbox root '{}' is not accessible: {}.",
            root.display(),
            e
        )
    })
}

/// Resolve `path` inside the filesystem sandbox and return the real path to
/// use. The sandbox root is `$VEYXON_FS_ROOT` when set, otherwise the
/// current folder. Relative paths are taken from the root; absolute paths
/// are allowed only inside the root. `..` escaping the root and symlink
/// escapes are rejected: the longest existing prefix is canonicalized and
/// compared against the canonical root, so a not-yet-created file is
/// checked through its existing parent.
pub fn fs_sandbox_path(path: &str) -> Result<PathBuf, String> {
    if path.trim().is_empty() {
        return Err("Path must not be empty.".to_string());
    }
    let root = sandbox_root()?;
    let given = Path::new(path);

    // Lexically normalize, rejecting any `..` that climbs out of the root.
    let mut candidate = if given.is_absolute() {
        PathBuf::new()
    } else {
        root.clone()
    };
    let floor = candidate.components().count();
    for component in given.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if candidate.components().count() <= floor {
                    if given.is_absolute() {
                        // ".." at the filesystem root stays at the root;
                        // the containment check below decides.
                        continue;
                    }
                    return Err(format!(
                        "Path '{}' escapes the sandbox folder with '..'.",
                        path
                    ));
                }
                candidate.pop();
            }
            Component::RootDir | Component::Prefix(_) | Component::Normal(_) => {
                candidate.push(component.as_os_str());
            }
        }
    }
    if given.is_absolute() && candidate.as_os_str().is_empty() {
        candidate.push(Component::RootDir.as_os_str());
    }

    // Canonicalize the longest existing prefix (a broken symlink counts as
    // existing, so it cannot smuggle a write outside) and verify
    // containment; append the not-yet-existing remainder unchanged.
    let mut existing = candidate.as_path();
    let mut remainder: Vec<std::ffi::OsString> = Vec::new();
    while existing.symlink_metadata().is_err() {
        match existing.file_name() {
            Some(name) => {
                remainder.push(name.to_os_string());
                existing = existing.parent().unwrap_or(Path::new("/"));
            }
            None => break,
        }
    }
    let canonical = existing.canonicalize().map_err(|e| {
        format!(
            "Path '{}' cannot be resolved inside the sandbox: {}.",
            path, e
        )
    })?;
    if !canonical.starts_with(&root) {
        return Err(format!(
            "Path '{}' is outside the sandbox folder; only files inside the program folder are accessible.",
            path
        ));
    }
    let mut resolved = canonical;
    for part in remainder.iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

/// Whether environment variable `name` may be read: only when it is listed
/// in the comma-separated `VEYXON_ALLOW_ENV` allowlist.
pub fn env_allowed(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    match std::env::var("VEYXON_ALLOW_ENV") {
        Ok(list) => list.split(',').any(|entry| entry.trim() == name),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Serializes tests that mutate process-global environment variables.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn parse_number_accepts_and_rejects() {
        assert_eq!(parse_number(" 42 "), Ok(42.0));
        assert_eq!(parse_number("-2.5"), Ok(-2.5));
        assert_eq!(parse_number("1e3"), Ok(1000.0));
        assert!(parse_number("").is_err());
        assert!(parse_number("   ").is_err());
        assert!(parse_number("abc").is_err());
        assert!(parse_number("12a").is_err());
        assert!(parse_number("NaN").is_err());
        assert!(parse_number("inf").is_err());
        assert!(parse_number("-infinity").is_err());
        assert!(parse_number("1e999").is_err());
    }

    #[test]
    fn parse_int_accepts_integer_text_only() {
        assert_eq!(parse_int(" 42 "), Ok(42));
        assert_eq!(parse_int("-7"), Ok(-7));
        assert_eq!(parse_int("+7"), Ok(7));
        assert!(parse_int("42.0").is_err());
        assert!(parse_int("4.5").is_err());
        assert!(parse_int("").is_err());
        assert!(parse_int("abc").is_err());
        assert!(parse_int("9999999999").is_err());
        assert!(parse_int("-").is_err());
    }

    #[test]
    fn json_parse_object_flattens_values() {
        let map = json_parse_object(
            r#"{"name":"Piyush","age":22,"ok":true,"none":null,"tags":["a",1],"nested":{"x":1},"name":"last"}"#,
        )
        .unwrap();
        assert_eq!(map["name"], "last");
        assert_eq!(map["age"], "22");
        assert_eq!(map["ok"], "true");
        assert_eq!(map["none"], "null");
        assert_eq!(map["tags"], r#"["a",1]"#);
        assert_eq!(map["nested"], r#"{"x":1}"#);
        assert_eq!(json_parse_object("{}").unwrap().len(), 0);
        assert!(json_parse_object("[1,2]").is_err());
        assert!(json_parse_object("\"text\"").is_err());
        assert!(json_parse_object("{bad}").is_err());
        assert!(json_parse_object("{\"a\":}").is_err());
        assert!(json_parse_object("{\"a\":1} extra").is_err());
        assert!(json_parse_object("{\"a\":01}").is_err());
    }

    #[test]
    fn json_string_escapes_round_trip() {
        let map = json_parse_object(r#"{"a":"x\"y\\z\n\u0041\uD83D\uDE00"}"#).unwrap();
        assert_eq!(map["a"], "x\"y\\z\nA\u{1F600}");
        let text = json_stringify_object(&map);
        assert_eq!(json_parse_object(&text).unwrap(), map);
        let mut m = BTreeMap::new();
        m.insert("b".to_string(), "2".to_string());
        m.insert("a".to_string(), "1".to_string());
        assert_eq!(json_stringify_object(&m), r#"{"a":"1","b":"2"}"#);
        assert_eq!(json_stringify_object(&BTreeMap::new()), "{}");
    }

    #[test]
    fn json_is_valid_and_limits() {
        assert!(json_is_valid("{\"a\":[1,2.5,true,null,\"x\"]}"));
        assert!(json_is_valid(" 42 "));
        assert!(json_is_valid("\"text\""));
        assert!(!json_is_valid(""));
        assert!(!json_is_valid("{"));
        assert!(!json_is_valid("[1,]"));
        assert!(!json_is_valid("NaN"));
        let deep = format!("{}{}", "[".repeat(40), "]".repeat(40));
        assert!(!json_is_valid(&deep));
        let ok_deep = format!("{}{}", "[".repeat(30), "]".repeat(30));
        assert!(json_is_valid(&ok_deep));
        let big = format!("\"{}\"", "x".repeat(JSON_MAX_INPUT_BYTES));
        assert!(!json_is_valid(&big));
        let many_keys = format!(
            "{{{}}}",
            (0..=JSON_MAX_KEYS)
                .map(|i| format!("\"k{}\":1", i))
                .collect::<Vec<_>>()
                .join(",")
        );
        assert!(!json_is_valid(&many_keys));
    }

    fn temp_root(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("veyxon-core-std-{}-{}", std::process::id(), tag));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sandbox_allows_inside_and_rejects_escape() {
        let _guard = ENV_LOCK.lock().unwrap();
        let root = temp_root("sandbox");
        std::fs::create_dir(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/a.txt"), "hi").unwrap();
        std::env::set_var("VEYXON_FS_ROOT", &root);

        assert!(fs_sandbox_path("sub/a.txt").is_ok());
        assert!(fs_sandbox_path("sub/new.txt").is_ok());
        assert!(fs_sandbox_path(".").is_ok());
        assert!(fs_sandbox_path("sub/../sub/a.txt").is_ok());
        let inside_abs = root.join("sub/a.txt");
        assert!(fs_sandbox_path(inside_abs.to_str().unwrap()).is_ok());

        assert!(fs_sandbox_path("../outside.txt").is_err());
        assert!(fs_sandbox_path("sub/../../outside.txt").is_err());
        assert!(fs_sandbox_path("/sandbox/a.txt").is_err());
        assert!(fs_sandbox_path("").is_err());

        #[cfg(unix)]
        {
            let outside = temp_root("outside");
            std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
            assert!(fs_sandbox_path("link/secret.txt").is_err());
            std::fs::write(outside.join("s.txt"), "x").unwrap();
            assert!(fs_sandbox_path("link/s.txt").is_err());
            let _ = std::fs::remove_dir_all(&outside);
        }

        std::env::remove_var("VEYXON_FS_ROOT");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn env_allowlist_is_deny_by_default() {
        let _guard = ENV_LOCK.lock().unwrap();
        std::env::remove_var("VEYXON_ALLOW_ENV");
        assert!(!env_allowed("VEYXON_TEST"));
        std::env::set_var("VEYXON_ALLOW_ENV", "FOO, VEYXON_TEST ,BAR");
        assert!(env_allowed("VEYXON_TEST"));
        assert!(env_allowed("FOO"));
        assert!(!env_allowed("OTHER"));
        assert!(!env_allowed(""));
        std::env::remove_var("VEYXON_ALLOW_ENV");
    }
}
