//! Minimal website framework (`use web`), v1.3 MVP.
//!
//! Beginner request-loop API (VEYXON has no function values yet, so there
//! are no handler callbacks):
//!
//! ```text
//! use web
//! use map
//! web.listen(8080)
//! while true
//!     req = web.next()
//!     if map.get(req, "path") == "/"
//!         web.html("<h1>Hello</h1>")
//!     else
//!         web.not_found()
//!     end
//! end
//! ```
//!
//! Limits (honest): one request at a time, localhost only, HTTP/1.1
//! without keep-alive/TLS, interpreter/VM only (native build reports
//! the std call as unsupported).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Mutex;

use veyxon_diag::{Diagnostic, Span};
use veyxon_runtime::{core_std, MapKey, Value};

struct Server {
    listener: TcpListener,
    current: Option<TcpStream>,
}

static SERVER: Mutex<Option<Server>> = Mutex::new(None);

const MAX_HEAD_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 1024 * 1024;

fn err(file: &str, span: Span, msg: String, hint: &str) -> Diagnostic {
    Diagnostic::error("R030", file, span, msg, hint)
}

pub fn listen(file: &str, span: Span, port: i32) -> Result<Value, Diagnostic> {
    if !(0..=65535).contains(&port) {
        return Err(err(
            file,
            span,
            format!("Invalid port {} in 'web.listen'.", port),
            "Use a port between 0 and 65535, for example 8080.",
        ));
    }
    let listener = TcpListener::bind(("127.0.0.1", port as u16)).map_err(|e| {
        err(
            file,
            span,
            format!("Cannot start website on port {}: {}", port, e),
            "Pick another port, for example web.listen(8081).",
        )
    })?;
    let actual = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    *SERVER.lock().unwrap() = Some(Server {
        listener,
        current: None,
    });
    println!("VEYXON website running at http://127.0.0.1:{}/", actual);
    Ok(Value::Unit)
}

pub fn port(file: &str, span: Span) -> Result<Value, Diagnostic> {
    let guard = SERVER.lock().unwrap();
    match guard.as_ref() {
        Some(s) => Ok(Value::Int(
            s.listener
                .local_addr()
                .map(|a| a.port() as i32)
                .unwrap_or(0),
        )),
        None => Err(err(
            file,
            span,
            "'web.port' called before 'web.listen'.".into(),
            "Call web.listen(8080) first.",
        )),
    }
}

pub fn next(file: &str, span: Span) -> Result<Value, Diagnostic> {
    // Accept outside the lock so respond() is never blocked by accept().
    let listener = {
        let guard = SERVER.lock().unwrap();
        match guard.as_ref() {
            Some(s) => s.listener.try_clone().map_err(|e| {
                err(
                    file,
                    span,
                    format!("Website server error: {}", e),
                    "Restart the program.",
                )
            })?,
            None => {
                return Err(err(
                    file,
                    span,
                    "'web.next' called before 'web.listen'.".into(),
                    "Call web.listen(8080) first.",
                ))
            }
        }
    };
    let (mut stream, _) = listener.accept().map_err(|e| {
        err(
            file,
            span,
            format!("Cannot accept request: {}", e),
            "Restart the program.",
        )
    })?;
    let req = read_request(&mut stream).unwrap_or_default();
    if let Some(s) = SERVER.lock().unwrap().as_mut() {
        s.current = Some(stream);
    }
    let mut map = BTreeMap::new();
    for (k, v) in [
        ("method", req.method),
        ("path", req.path),
        ("query", req.query),
        ("body", req.body),
    ] {
        map.insert(MapKey::String(k.into()), Value::String(v));
    }
    Ok(Value::map(map))
}

#[derive(Default)]
struct Request {
    method: String,
    path: String,
    query: String,
    body: String,
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(pos) = find(&buf, b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > MAX_HEAD_BYTES {
            return None;
        }
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.lines();
    let mut parts = lines.next()?.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target, String::new()),
    };
    let content_length = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
        .unwrap_or(0)
        .min(MAX_BODY_BYTES);
    let mut body = buf[head_end..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_length);
    Some(Request {
        method,
        path,
        query,
        body: String::from_utf8_lossy(&body).to_string(),
    })
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn reason(status: i32) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        500 => "Internal Server Error",
        _ => "Status",
    }
}

pub fn respond(
    file: &str,
    span: Span,
    status: i32,
    content_type: &str,
    body: &[u8],
) -> Result<Value, Diagnostic> {
    let mut guard = SERVER.lock().unwrap();
    let stream = guard
        .as_mut()
        .and_then(|s| s.current.take())
        .ok_or_else(|| {
            err(
                file,
                span,
                "No request to answer. Call 'web.next' first.".into(),
                "Answer each web.next() request with one web.html/json/text/file call.",
            )
        })?;
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        status,
        reason(status),
        content_type,
        body.len()
    );
    let mut stream = stream;
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
    Ok(Value::Unit)
}

pub fn respond_json(file: &str, span: Span, value: &Value) -> Result<Value, Diagnostic> {
    let Value::Map(rc) = value else {
        return Err(err(
            file,
            span,
            "'web.json' expects a Map<String, String>.".into(),
            "Pass a map, for example json.parse(\"{\\\"ok\\\": \\\"yes\\\"}\").",
        ));
    };
    let mut map = BTreeMap::new();
    for (k, v) in rc.borrow().iter() {
        if let (MapKey::String(key), Value::String(val)) = (k, v) {
            map.insert(key.clone(), val.clone());
        }
    }
    let body = core_std::json_stringify_object(&map);
    respond(file, span, 200, "application/json", body.as_bytes())
}

pub fn respond_file(file: &str, span: Span, path: &str) -> Result<Value, Diagnostic> {
    let resolved = core_std::fs_sandbox_path(path).map_err(|e| {
        Diagnostic::error(
            "R021",
            file,
            span,
            e,
            "Use a relative path inside the program folder, such as \"public/index.html\".",
        )
    })?;
    match std::fs::read(&resolved) {
        Ok(bytes) => respond(file, span, 200, content_type(path), &bytes),
        Err(_) => respond(
            file,
            span,
            404,
            "text/plain; charset=utf-8",
            b"404 Not Found",
        ),
    }
}

fn content_type(path: &str) -> &'static str {
    match path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "svg" => "image/svg+xml",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

pub fn close() -> Value {
    *SERVER.lock().unwrap() = None;
    Value::Unit
}
