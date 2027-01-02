//! AI models (`use ai`), v1.4 MVP.
//!
//! Beginner API over any OpenAI-compatible chat-completions endpoint:
//!
//! ```text
//! use ai
//! answer = ai.ask("gpt-4o-mini", "Explain gravity in one line")
//! show answer
//! ```
//!
//! The API key is the user's own, read from the `VEYXON_AI_KEY`
//! environment variable (never from source code). The endpoint defaults
//! to OpenAI and can be changed with `VEYXON_AI_URL` or per call with
//! `ai.ask_at(url, model, prompt)` — any OpenAI-compatible provider
//! (including a local model server) works. Network permission rules
//! apply exactly like `http.*` (manifest or `--allow-net`).
//!
//! Limits (honest): one prompt at a time, no streaming, no chat
//! history, text in / text out. Interpreter/VM only; native
//! `veyxon build` reports the std call as unsupported.

use veyxon_diag::{Diagnostic, Span};
use veyxon_net_crypto::policy::NetworkPolicy;
use veyxon_runtime::Value;

pub const DEFAULT_AI_URL: &str = "https://api.openai.com/v1/chat/completions";
const AI_TIMEOUT_MS: i32 = 60_000;

fn err(file: &str, span: Span, msg: String, hint: &str) -> Diagnostic {
    Diagnostic::error("R031", file, span, msg, hint)
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

pub fn build_request_body(model: &str, prompt: &str) -> String {
    format!(
        "{{\"model\":\"{}\",\"messages\":[{{\"role\":\"user\",\"content\":\"{}\"}}]}}",
        json_escape(model),
        json_escape(prompt)
    )
}

/// Extract the first `"content": "..."` string value from a
/// chat-completions response. Small hand parser (no serde in the
/// runtime): handles JSON string escapes including \uXXXX surrogate
/// pairs. Returns None when the field is absent or malformed.
pub fn extract_content(body: &str) -> Option<String> {
    let bytes = body.as_bytes();
    let needle = b"\"content\"";
    let mut i = 0;
    while i + needle.len() <= bytes.len() {
        if &bytes[i..i + needle.len()] == needle {
            let mut j = i + needle.len();
            while j < bytes.len() && (bytes[j] as char).is_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b':' {
                j += 1;
                while j < bytes.len() && (bytes[j] as char).is_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'"' {
                    return parse_json_string(body, j + 1).map(|(s, _)| s);
                }
            }
        }
        i += 1;
    }
    None
}

fn parse_json_string(s: &str, start: usize) -> Option<(String, usize)> {
    let bytes = s.as_bytes();
    let mut out = String::new();
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => return Some((out, i + 1)),
            b'\\' => {
                i += 1;
                match *bytes.get(i)? {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'u' => {
                        let hex = |k: usize| -> Option<u32> {
                            u32::from_str_radix(s.get(k..k + 4)?, 16).ok()
                        };
                        let mut code = hex(i + 1)?;
                        i += 4;
                        if (0xD800..0xDC00).contains(&code) && s.get(i + 1..i + 3) == Some("\\u") {
                            if let Some(lo) = hex(i + 3) {
                                if (0xDC00..0xE000).contains(&lo) {
                                    code = 0x10000 + ((code - 0xD800) << 10) + (lo - 0xDC00);
                                    i += 6;
                                }
                            }
                        }
                        out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                    }
                    _ => return None,
                }
                i += 1;
            }
            _ => {
                let ch_len = utf8_len(bytes[i]);
                out.push_str(s.get(i..i + ch_len)?);
                i += ch_len;
            }
        }
    }
    None
}

fn utf8_len(b: u8) -> usize {
    if b < 0x80 {
        1
    } else if b >> 5 == 0b110 {
        2
    } else if b >> 4 == 0b1110 {
        3
    } else {
        4
    }
}

fn api_key(file: &str, span: Span) -> Result<String, Diagnostic> {
    match std::env::var("VEYXON_AI_KEY") {
        Ok(k) if !k.trim().is_empty() => Ok(k),
        _ => Err(err(
            file,
            span,
            "No AI API key found in 'ai.ask'.".to_string(),
            "Set your own key before running: VEYXON_AI_KEY=<your key>. Never write the key inside .ve code.",
        )),
    }
}

pub fn ask(
    file: &str,
    span: Span,
    url: Option<&str>,
    model: &str,
    prompt: &str,
    policy: &NetworkPolicy,
) -> Result<Value, Diagnostic> {
    if model.trim().is_empty() || prompt.trim().is_empty() {
        return Err(err(
            file,
            span,
            "Model and prompt must not be empty in 'ai.ask'.".to_string(),
            "Example: ai.ask(\"gpt-4o-mini\", \"Explain gravity in one line\")",
        ));
    }
    let key = api_key(file, span)?;
    let endpoint = match url {
        Some(u) => u.to_string(),
        None => std::env::var("VEYXON_AI_URL").unwrap_or_else(|_| DEFAULT_AI_URL.to_string()),
    };
    let body = build_request_body(model, prompt);
    let auth = format!("Bearer {}", key.trim());
    let resp = veyxon_net_crypto::http::post_json_with_headers_policy(
        &endpoint,
        &body,
        &[("Authorization", &auth)],
        AI_TIMEOUT_MS,
        policy,
    )
    .map_err(|e| Diagnostic::error(e.code, file, span, e.message, e.hint))?;
    if resp.status != 200 {
        // Provider error bodies can echo request details; show only a
        // short slice and never the key (it is not in the body).
        let snippet: String = resp.body.chars().take(200).collect();
        return Err(err(
            file,
            span,
            format!("AI provider answered HTTP {}: {}", resp.status, snippet),
            "Check the model name, your key, and your provider balance.",
        ));
    }
    match extract_content(&resp.body) {
        Some(text) => Ok(Value::String(text)),
        None => Err(err(
            file,
            span,
            "AI provider reply had no answer text.".to_string(),
            "Use an OpenAI-compatible chat-completions endpoint (ai.ask_at).",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_escapes_quotes_and_newlines() {
        let b = build_request_body("m\"1", "say \"hi\"\nbye");
        assert!(b.contains(r#""model":"m\"1""#));
        assert!(b.contains(r#""content":"say \"hi\"\nbye""#));
    }

    #[test]
    fn extract_reads_answer_with_escapes() {
        let body =
            r#"{"choices":[{"message":{"role":"assistant","content":"Line1\nLine2 \"ok\" 😀"}}]}"#;
        assert_eq!(extract_content(body).unwrap(), "Line1\nLine2 \"ok\" 😀");
    }

    #[test]
    fn extract_none_without_content() {
        assert!(extract_content(r#"{"error":{"message":"bad key"}}"#).is_none());
        assert!(extract_content("not json").is_none());
    }
}
