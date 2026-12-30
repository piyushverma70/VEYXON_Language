use veyxon_diag::Span;
use veyxon_runtime::Value;
use veyxon_std::{call_std, is_std_module, lookup_signature};

#[test]
fn std_modules_and_signatures_exist() {
    assert!(is_std_module("math"));
    assert!(is_std_module("string"));
    assert!(is_std_module("time"));
    assert!(!is_std_module("unknown"));

    assert!(lookup_signature("math.abs").is_some());
    assert!(lookup_signature("math.min").is_some());
    assert!(lookup_signature("math.max").is_some());
    assert!(lookup_signature("math.sqrt").is_some());
    assert!(lookup_signature("math.pow").is_some());
    assert!(lookup_signature("string.length").is_some());
    assert!(lookup_signature("string.upper").is_some());
    assert!(lookup_signature("string.lower").is_some());
    assert!(lookup_signature("string.contains").is_some());
    assert!(lookup_signature("time.now").is_some());
    assert!(lookup_signature("list.push").is_some());
    assert!(lookup_signature("list.pop").is_some());
    assert!(lookup_signature("list.remove").is_some());
    assert!(lookup_signature("list.length").is_some());
    assert!(lookup_signature("map.new").is_some());
    assert!(lookup_signature("map.set").is_some());
    assert!(lookup_signature("map.get").is_some());
    assert!(lookup_signature("map.contains").is_some());
    assert!(lookup_signature("map.remove").is_some());
    assert!(lookup_signature("map.length").is_some());
    assert!(lookup_signature("map.keys").is_some());
    assert!(lookup_signature("map.values").is_some());
}

#[test]
fn math_functions_and_edge_cases() {
    let s = Span::new(1, 1, 1);
    assert_eq!(
        call_std("t.ve", "math.abs", &[Value::Int(-5)], s).unwrap(),
        Value::Int(5)
    );
    assert_eq!(
        call_std("t.ve", "math.abs", &[Value::Float(-2.5)], s).unwrap(),
        Value::Float(2.5)
    );
    assert_eq!(
        call_std("t.ve", "math.min", &[Value::Int(3), Value::Int(7)], s).unwrap(),
        Value::Int(3)
    );
    assert_eq!(
        call_std(
            "t.ve",
            "math.max",
            &[Value::Float(1.2), Value::Float(4.5)],
            s
        )
        .unwrap(),
        Value::Float(4.5)
    );
    assert_eq!(
        call_std("t.ve", "math.sqrt", &[Value::Int(25)], s).unwrap(),
        Value::Float(5.0)
    );
    assert_eq!(
        call_std("t.ve", "math.pow", &[Value::Int(2), Value::Int(3)], s).unwrap(),
        Value::Float(8.0)
    );

    // Edge cases
    assert_eq!(
        call_std("t.ve", "math.sqrt", &[Value::Int(-1)], s)
            .unwrap_err()
            .code,
        "R005"
    );
    assert_eq!(
        call_std("t.ve", "math.abs", &[Value::Int(i32::MIN)], s)
            .unwrap_err()
            .code,
        "R005"
    );
    // v1.1.0: int-to-float promotion makes mixed numeric args valid.
    assert_eq!(
        call_std("t.ve", "math.min", &[Value::Int(1), Value::Float(2.0)], s).unwrap(),
        Value::Float(1.0)
    );
}

#[test]
fn string_and_time_functions() {
    let s = Span::new(1, 1, 1);
    assert_eq!(
        call_std(
            "t.ve",
            "string.length",
            &[Value::String("VEYXON".into())],
            s
        )
        .unwrap(),
        Value::Int(6)
    );
    assert_eq!(
        call_std("t.ve", "string.upper", &[Value::String("hello".into())], s).unwrap(),
        Value::String("HELLO".into())
    );
    assert_eq!(
        call_std("t.ve", "string.lower", &[Value::String("VEYXON".into())], s).unwrap(),
        Value::String("veyxon".into())
    );
    assert_eq!(
        call_std(
            "t.ve",
            "string.contains",
            &[
                Value::String("hello veyxon".into()),
                Value::String("veyxon".into())
            ],
            s
        )
        .unwrap(),
        Value::Bool(true)
    );
    let ts = call_std("t.ve", "time.now", &[], s).unwrap();
    assert!(matches!(ts, Value::Float(n) if n > 0.0));
    assert_eq!(
        call_std("t.ve", "time.now", &[Value::Int(1)], s)
            .unwrap_err()
            .code,
        "R003"
    );
    assert_eq!(
        call_std("t.ve", "string.upper", &[Value::Int(5)], s)
            .unwrap_err()
            .code,
        "R003"
    );
}

#[test]
fn string_and_list_helpers_v122() {
    let s = Span::new(1, 1, 1);
    let call = |name: &str, args: Vec<Value>| call_std("t.ve", name, &args, s).unwrap();
    let text = |v: &str| Value::String(v.to_string());
    assert_eq!(call("string.trim", vec![text("  hi  ")]), text("hi"));
    assert_eq!(call("string.reverse", vec![text("abc")]), text("cba"));
    assert_eq!(
        call("string.starts_with", vec![text("hello"), text("he")]),
        Value::Bool(true)
    );
    assert_eq!(
        call("string.ends_with", vec![text("hello"), text("lo")]),
        Value::Bool(true)
    );
    assert_eq!(
        call("string.replace", vec![text("a-b-a"), text("a"), text("x")]),
        text("x-b-x")
    );
    assert_eq!(
        call("string.replace", vec![text("abc"), text(""), text("x")]),
        text("abc")
    );
    let list = Value::list(vec![Value::Int(1), Value::Int(2), Value::Int(3)]);
    assert_eq!(
        call("list.contains", vec![list.clone(), Value::Int(2)]),
        Value::Bool(true)
    );
    assert_eq!(
        call("list.contains", vec![list.clone(), Value::Int(9)]),
        Value::Bool(false)
    );
    call("list.reverse", vec![list.clone()]);
    assert_eq!(
        format!("{list:?}"),
        format!(
            "{:?}",
            Value::list(vec![Value::Int(3), Value::Int(2), Value::Int(1)])
        )
    );
    for name in [
        "string.trim",
        "string.reverse",
        "string.starts_with",
        "string.ends_with",
        "string.replace",
        "list.reverse",
        "list.contains",
    ] {
        assert!(lookup_signature(name).is_some(), "{name}");
        assert!(veyxon_std::STD_FUNCTIONS.contains(&name), "{name}");
    }
}

#[test]
fn web_framework_serves_html_json_echo_and_404() {
    use std::io::{Read, Write};
    let s = Span::new(1, 1, 1);
    assert!(is_std_module("web"));
    for name in ["web.listen", "web.next", "web.html", "web.json", "web.file"] {
        assert!(lookup_signature(name).is_some(), "{name}");
    }
    call_std("t.ve", "web.listen", &[Value::Int(0)], s).unwrap();
    let port = match call_std("t.ve", "web.port", &[], s).unwrap() {
        Value::Int(p) => p,
        other => panic!("port: {other:?}"),
    };
    let server = std::thread::spawn(move || {
        let s = Span::new(1, 1, 1);
        for _ in 0..4 {
            let req = call_std("t.ve", "web.next", &[], s).unwrap();
            let get = |k: &str| {
                call_std(
                    "t.ve",
                    "map.get",
                    &[req.clone(), Value::String(k.into())],
                    s,
                )
                .unwrap()
            };
            match get("path") {
                Value::String(p) if p == "/" => {
                    call_std(
                        "t.ve",
                        "web.html",
                        &[Value::String("<h1>Hi</h1>".into())],
                        s,
                    )
                    .unwrap();
                }
                Value::String(p) if p == "/api" => {
                    let data = call_std(
                        "t.ve",
                        "json.parse",
                        &[Value::String("{\"ok\":\"yes\"}".into())],
                        s,
                    )
                    .unwrap();
                    call_std("t.ve", "web.json", &[data], s).unwrap();
                }
                Value::String(p) if p == "/echo" => {
                    let body = get("body");
                    call_std("t.ve", "web.text", &[body], s).unwrap();
                }
                _ => {
                    call_std("t.ve", "web.not_found", &[], s).unwrap();
                }
            }
        }
        call_std("t.ve", "web.close", &[], s).unwrap();
    });
    let request = |raw: &str| -> String {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port as u16)).unwrap();
        stream.write_all(raw.as_bytes()).unwrap();
        let mut out = String::new();
        stream.read_to_string(&mut out).unwrap();
        out
    };
    let home = request("GET / HTTP/1.1\r\nHost: x\r\n\r\n");
    assert!(
        home.contains("200 OK") && home.contains("<h1>Hi</h1>"),
        "{home}"
    );
    let api = request("GET /api HTTP/1.1\r\nHost: x\r\n\r\n");
    assert!(
        api.contains("application/json") && api.contains("\"ok\":\"yes\""),
        "{api}"
    );
    let echo = request("POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\n\r\nhello");
    assert!(echo.contains("200 OK") && echo.ends_with("hello"), "{echo}");
    let missing = request("GET /nope HTTP/1.1\r\nHost: x\r\n\r\n");
    assert!(missing.contains("404 Not Found"), "{missing}");
    server.join().unwrap();
}
