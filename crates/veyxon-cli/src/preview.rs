//! `veyxon preview <file.ve>` — build the browser WASM bundle (reusing the
//! exact `veyxon build --target wasm32-web` path) and serve it on localhost
//! with a small std-only HTTP server, then open it in the default browser.
//!
//! The server binds 127.0.0.1 only, serves only files inside the build
//! bundle directory, and runs until Ctrl+C. No external crates.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::{self, Command};
use std::thread;

pub const DEFAULT_PORT: u16 = 4173;
/// How many ports to try after the requested one when it is taken.
const PORT_FALLBACK_TRIES: u16 = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewOptions {
    pub file: String,
    pub port: u16,
    pub port_explicit: bool,
    pub open_browser: bool,
    pub release: bool,
}

pub fn print_preview_usage() {
    print_preview_usage_to(&mut std::io::stderr());
}

pub fn print_preview_usage_stdout() {
    print_preview_usage_to(&mut std::io::stdout());
}

fn print_preview_usage_to(out: &mut dyn std::io::Write) {
    use std::io::Write as _;
    let _ = writeln!(out, "Usage:");
    let _ = writeln!(
        out,
        "  veyxon preview <file.ve> [--port <N>] [--no-open] [--release]"
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Builds the browser WASM bundle (same as 'veyxon build --target wasm32-web'),"
    );
    let _ = writeln!(
        out,
        "serves it at http://127.0.0.1:<port>/ and opens your browser. Ctrl+C stops."
    );
    let _ = writeln!(out, "Options:");
    let _ = writeln!(
        out,
        "  --port <N>   Port to serve on (default: {}); if taken, the next free",
        DEFAULT_PORT
    );
    let _ = writeln!(out, "               port is used and printed");
    let _ = writeln!(
        out,
        "  --no-open    Do not open the browser; just print the URL"
    );
    let _ = writeln!(
        out,
        "  --release    Build optimized (-O2) instead of the debug default"
    );
}

pub fn parse_preview_args(args: &[String]) -> Result<PreviewOptions, String> {
    let mut file: Option<String> = None;
    let mut port = DEFAULT_PORT;
    let mut port_explicit = false;
    let mut open_browser = true;
    let mut release = false;
    let mut i = 0;
    while i < args.len() {
        let cur = args[i].as_str();
        match cur {
            "--no-open" => open_browser = false,
            "--release" => release = true,
            "--debug" => release = false,
            "--port" => {
                i += 1;
                if i >= args.len() {
                    return Err("error: '--port' requires a port number (1-65535).".to_string());
                }
                port = parse_port(&args[i])?;
                port_explicit = true;
            }
            flag if flag.starts_with("--port=") => {
                port = parse_port(&flag["--port=".len()..])?;
                port_explicit = true;
            }
            flag if flag.starts_with('-') => {
                return Err(format!("error: unknown preview option '{}'.", flag));
            }
            path => {
                if file.is_some() {
                    return Err(format!("error: unexpected extra preview input '{}'.", path));
                }
                file = Some(path.to_string());
            }
        }
        i += 1;
    }
    let Some(file) = file else {
        return Err("error: 'veyxon preview' requires a '.ve' source file.".to_string());
    };
    if !file.ends_with(".ve") {
        return Err(format!(
            "error: unsupported file extension for '{}'. VEYXON source files must use the '.ve' extension.",
            file
        ));
    }
    Ok(PreviewOptions {
        file,
        port,
        port_explicit,
        open_browser,
        release,
    })
}

fn parse_port(raw: &str) -> Result<u16, String> {
    match raw.parse::<u16>() {
        Ok(0) | Err(_) => Err(format!(
            "error: invalid '--port' value '{}' (expected 1-65535).",
            raw
        )),
        Ok(p) => Ok(p),
    }
}

/// Bind 127.0.0.1:`port`, falling forward to the next free port when taken.
/// Returns the listener and the actual port bound.
pub fn bind_with_fallback(port: u16) -> std::io::Result<(TcpListener, u16)> {
    let mut last_err: Option<std::io::Error> = None;
    for offset in 0..=PORT_FALLBACK_TRIES {
        let candidate = match port.checked_add(offset) {
            Some(p) => p,
            None => break,
        };
        match TcpListener::bind(("127.0.0.1", candidate)) {
            Ok(listener) => {
                let actual = listener.local_addr().map(|a| a.port()).unwrap_or(candidate);
                return Ok((listener, actual));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => last_err = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last_err.unwrap_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::AddrInUse,
            format!("no free port near {}", port),
        )
    }))
}

pub fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("ico") => "image/x-icon",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && (bytes[i + 1] as char).is_ascii_hexdigit()
            && (bytes[i + 2] as char).is_ascii_hexdigit()
        {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("0");
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Map a request URI to a file inside `root`, or `None` when the path would
/// escape the bundle directory (traversal, absolute paths, NUL, ...).
/// `/` maps to `index_name` (the generated host page).
pub fn resolve_request_path(root: &Path, uri: &str, index_name: &str) -> Option<PathBuf> {
    let path_part = uri.split(['?', '#']).next().unwrap_or("/");
    let decoded = percent_decode(path_part);
    if decoded.contains('\0') {
        return None;
    }
    let trimmed = decoded.trim_start_matches('/');
    let rel = if trimmed.is_empty() {
        index_name.to_string()
    } else {
        trimmed.to_string()
    };
    let mut resolved = root.to_path_buf();
    for component in Path::new(&rel).components() {
        match component {
            Component::Normal(part) => resolved.push(part),
            // Reject "..", ".", root/prefix components outright.
            _ => return None,
        }
    }
    Some(resolved)
}

/// Parse the request line: returns (method, uri) for well-formed requests.
pub fn parse_request_line(line: &str) -> Option<(String, String)> {
    let mut parts = line.split_whitespace();
    let method = parts.next()?;
    let uri = parts.next()?;
    let version = parts.next()?;
    if !version.starts_with("HTTP/") || !uri.starts_with('/') {
        return None;
    }
    Some((method.to_string(), uri.to_string()))
}

fn write_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
    let header = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        status,
        content_type,
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn handle_connection(mut stream: TcpStream, root: PathBuf, index_name: String) {
    // Bound the request head so a stuck client cannot hold a thread forever.
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    // Drain headers (bounded).
    let mut total = request_line.len();
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(n) => {
                total += n;
                if line == "\r\n" || line == "\n" || total > 64 * 1024 {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    // Discard any request body bytes already buffered; we never use them.
    let _ = reader.take(0).read_to_end(&mut Vec::new());

    let Some((method, uri)) = parse_request_line(request_line.trim()) else {
        write_response(&mut stream, "400 Bad Request", "text/plain", b"bad request");
        return;
    };
    if method != "GET" && method != "HEAD" {
        write_response(
            &mut stream,
            "405 Method Not Allowed",
            "text/plain",
            b"method not allowed",
        );
        return;
    }
    let Some(path) = resolve_request_path(&root, &uri, &index_name) else {
        write_response(&mut stream, "403 Forbidden", "text/plain", b"forbidden");
        return;
    };
    match fs::read(&path) {
        Ok(body) if path.is_file() => {
            if method == "HEAD" {
                write_response(&mut stream, "200 OK", content_type(&path), &[]);
            } else {
                write_response(&mut stream, "200 OK", content_type(&path), &body);
            }
        }
        _ => write_response(&mut stream, "404 Not Found", "text/plain", b"not found"),
    }
}

/// Serve `root` (with `index_name` at `/`) until the process is stopped.
pub fn serve(listener: TcpListener, root: PathBuf, index_name: String) {
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let root = root.clone();
                let index_name = index_name.clone();
                thread::spawn(move || handle_connection(stream, root, index_name));
            }
            Err(_) => continue,
        }
    }
}

/// Platform browser opener. Returns Err with a human message on failure;
/// the caller still prints the URL so the user can open it manually.
pub fn open_browser(url: &str) -> Result<(), String> {
    let mut cmd = if cfg!(target_os = "windows") {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", "", url]);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(url);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    cmd.stdout(process::Stdio::null())
        .stderr(process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not open browser: {}", e))
}

fn print_diagnostics(diags: &[veyxon_diag::Diagnostic], sources: &HashMap<String, String>) {
    for d in diags {
        let src = sources.get(&d.file).map(String::as_str).unwrap_or("");
        eprint!("{}", d.format_with_source(src));
    }
}

pub fn run_preview(args: &[String]) {
    for arg in args {
        if arg == "--help" || arg == "-h" {
            print_preview_usage_stdout();
            return;
        }
    }
    let opts = match parse_preview_args(args) {
        Ok(o) => o,
        Err(msg) => {
            eprintln!("{}", msg);
            print_preview_usage();
            process::exit(2);
        }
    };

    // Build via the exact browser-WASM path used by `veyxon build`.
    let loaded = match veyxon_syntax::load_project(Path::new(&opts.file)) {
        Ok(p) => p,
        Err((diags, sources)) => {
            print_diagnostics(&diags, &sources);
            process::exit(1);
        }
    };
    let ir = match veyxon_ir::compile_to_ir_with_files(
        &loaded.entry_file,
        &loaded.program,
        &loaded.func_files,
    ) {
        Ok(ir) => ir,
        Err(diags) => {
            print_diagnostics(&diags, &loaded.sources);
            process::exit(1);
        }
    };
    let stem = Path::new(&opts.file)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("veyxon_app");
    let profile = if opts.release {
        veyxon_backend_llvm::BuildProfile::Release
    } else {
        veyxon_backend_llvm::BuildProfile::Debug
    };
    let target = veyxon_backend_wasm::WasmTarget::Wasm32Web;
    let output_wasm = veyxon_backend_wasm::default_wasm_output_path(
        Path::new(".veyxon-build"),
        target,
        profile,
        stem,
    );
    let mut build_opts = veyxon_backend_wasm::WasmBuildOptions::new(
        profile,
        target,
        PathBuf::from(".veyxon-build"),
        output_wasm,
    );
    let mut source_inputs: Vec<(String, String)> = loaded
        .sources
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    source_inputs.sort_by(|a, b| a.0.cmp(&b.0));
    build_opts.source_inputs = source_inputs;

    let artifacts = match veyxon_backend_wasm::build_wasm_with_progress(&ir, &build_opts, |msg| {
        println!("{}", msg)
    }) {
        Ok(a) => a,
        Err(diags) => {
            print_diagnostics(&diags, &loaded.sources);
            eprintln!(
                "hint: run 'veyxon doctor' to check the browser WASM toolchain, \
                     or 'veyxon setup wasm' for guided setup."
            );
            process::exit(1);
        }
    };

    let Some(html_path) = artifacts.html_path.clone() else {
        eprintln!("error: browser WASM build produced no host page to preview.");
        process::exit(1);
    };
    let bundle_dir = html_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let index_name = html_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("index.html")
        .to_string();

    let (listener, actual_port) = match bind_with_fallback(opts.port) {
        Ok(v) => v,
        Err(e) => {
            eprintln!(
                "error: could not bind a local preview port near {}: {}",
                opts.port, e
            );
            process::exit(1);
        }
    };
    if actual_port != opts.port {
        println!(
            "note: port {} was in use; using {} instead.",
            opts.port, actual_port
        );
    }
    let url = format!("http://127.0.0.1:{}/", actual_port);
    println!("preview: {} -> {}", opts.file, url);
    println!("serving {} (Ctrl+C to stop)", bundle_dir.display());
    if opts.open_browser {
        if let Err(msg) = open_browser(&url) {
            eprintln!("{}; open {} manually.", msg, url);
        }
    }
    serve(listener, bundle_dir, index_name);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as IoRead, Write as IoWrite};

    #[test]
    fn parse_args_defaults_and_flags() {
        let opts = parse_preview_args(&["app.ve".to_string()]).unwrap();
        assert_eq!(opts.port, DEFAULT_PORT);
        assert!(opts.open_browser && !opts.release && !opts.port_explicit);

        let args: Vec<String> = ["--port=9000", "--no-open", "--release", "app.ve"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let opts = parse_preview_args(&args).unwrap();
        assert_eq!(opts.port, 9000);
        assert!(!opts.open_browser && opts.release && opts.port_explicit);
    }

    #[test]
    fn parse_args_rejects_bad_input() {
        assert!(parse_preview_args(&[]).is_err());
        assert!(parse_preview_args(&["app.txt".to_string()]).is_err());
        assert!(
            parse_preview_args(&["--port".to_string(), "0".to_string(), "a.ve".to_string()])
                .is_err()
        );
        assert!(
            parse_preview_args(&["--port".to_string(), "abc".to_string(), "a.ve".to_string()])
                .is_err()
        );
        assert!(parse_preview_args(&["--bogus".to_string(), "a.ve".to_string()]).is_err());
    }

    #[test]
    fn content_types_cover_the_bundle() {
        assert_eq!(
            content_type(Path::new("index.html")),
            "text/html; charset=utf-8"
        );
        assert_eq!(
            content_type(Path::new("app.js")),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(content_type(Path::new("app.wasm")), "application/wasm");
        assert_eq!(content_type(Path::new("x.bin")), "application/octet-stream");
    }

    #[test]
    fn resolve_path_maps_index_and_blocks_traversal() {
        let root = Path::new("/tmp/bundle");
        assert_eq!(
            resolve_request_path(root, "/", "index.html"),
            Some(PathBuf::from("/tmp/bundle/index.html"))
        );
        assert_eq!(
            resolve_request_path(root, "/app.wasm?v=2", "index.html"),
            Some(PathBuf::from("/tmp/bundle/app.wasm"))
        );
        assert_eq!(
            resolve_request_path(root, "/../secret.txt", "index.html"),
            None
        );
        assert_eq!(
            resolve_request_path(root, "/%2e%2e/secret.txt", "index.html"),
            None
        );
        assert_eq!(resolve_request_path(root, "/a/../../b", "index.html"), None);
    }

    #[test]
    fn request_line_parsing() {
        assert_eq!(
            parse_request_line("GET /app.wasm HTTP/1.1"),
            Some(("GET".to_string(), "/app.wasm".to_string()))
        );
        assert_eq!(parse_request_line("garbage"), None);
        assert_eq!(parse_request_line("GET http://evil/ HTTP/1.1"), None);
    }

    #[test]
    fn bind_fallback_skips_taken_port() {
        let (first, port) = bind_with_fallback(0).unwrap_or_else(|_| {
            // Port 0 is rejected by parse, but bind itself accepts it; use a
            // high port if the platform refuses.
            bind_with_fallback(49_173).unwrap()
        });
        let (_second, second_port) = bind_with_fallback(port).unwrap();
        assert_ne!(second_port, port);
        drop(first);
    }

    #[test]
    fn server_serves_index_wasm_and_404() {
        let dir = std::env::temp_dir().join(format!(
            "veyxon_preview_test_{}_{}",
            process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("index.html"), "<h1>hi</h1>").unwrap();
        fs::write(dir.join("app.wasm"), [0x00, 0x61, 0x73, 0x6d]).unwrap();

        let (listener, port) = bind_with_fallback(49_273).unwrap();
        let root = dir.clone();
        thread::spawn(move || serve(listener, root, "index.html".to_string()));

        let get = |path: &str| -> String {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream
                .write_all(format!("GET {} HTTP/1.1\r\nHost: x\r\n\r\n", path).as_bytes())
                .unwrap();
            let mut buf = Vec::new();
            stream.read_to_end(&mut buf).unwrap();
            String::from_utf8_lossy(&buf).into_owned()
        };

        let index = get("/");
        assert!(
            index.contains("200 OK") && index.contains("<h1>hi</h1>"),
            "{}",
            index
        );
        let wasm = get("/app.wasm");
        assert!(wasm.contains("application/wasm"), "{}", wasm);
        assert!(get("/nope.txt").contains("404"));
        assert!(get("/../secret").contains("403"));

        let _ = fs::remove_dir_all(&dir);
    }
}
