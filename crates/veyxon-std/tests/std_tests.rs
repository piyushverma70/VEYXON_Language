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
        call_std("t.vy", "math.abs", &[Value::Int(-5)], s).unwrap(),
        Value::Int(5)
    );
    assert_eq!(
        call_std("t.vy", "math.abs", &[Value::Float(-2.5)], s).unwrap(),
        Value::Float(2.5)
    );
    assert_eq!(
        call_std("t.vy", "math.min", &[Value::Int(3), Value::Int(7)], s).unwrap(),
        Value::Int(3)
    );
    assert_eq!(
        call_std(
            "t.vy",
            "math.max",
            &[Value::Float(1.2), Value::Float(4.5)],
            s
        )
        .unwrap(),
        Value::Float(4.5)
    );
    assert_eq!(
        call_std("t.vy", "math.sqrt", &[Value::Int(25)], s).unwrap(),
        Value::Float(5.0)
    );
    assert_eq!(
        call_std("t.vy", "math.pow", &[Value::Int(2), Value::Int(3)], s).unwrap(),
        Value::Float(8.0)
    );

    // Edge cases
    assert_eq!(
        call_std("t.vy", "math.sqrt", &[Value::Int(-1)], s)
            .unwrap_err()
            .code,
        "R005"
    );
    assert_eq!(
        call_std("t.vy", "math.abs", &[Value::Int(i32::MIN)], s)
            .unwrap_err()
            .code,
        "R005"
    );
    // v1.1.0: int-to-float promotion makes mixed numeric args valid.
    assert_eq!(
        call_std("t.vy", "math.min", &[Value::Int(1), Value::Float(2.0)], s).unwrap(),
        Value::Float(1.0)
    );
}

#[test]
fn string_and_time_functions() {
    let s = Span::new(1, 1, 1);
    assert_eq!(
        call_std(
            "t.vy",
            "string.length",
            &[Value::String("VEYXON".into())],
            s
        )
        .unwrap(),
        Value::Int(6)
    );
    assert_eq!(
        call_std("t.vy", "string.upper", &[Value::String("hello".into())], s).unwrap(),
        Value::String("HELLO".into())
    );
    assert_eq!(
        call_std("t.vy", "string.lower", &[Value::String("VEYXON".into())], s).unwrap(),
        Value::String("veyxon".into())
    );
    assert_eq!(
        call_std(
            "t.vy",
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
    let ts = call_std("t.vy", "time.now", &[], s).unwrap();
    assert!(matches!(ts, Value::Float(n) if n > 0.0));
    assert_eq!(
        call_std("t.vy", "time.now", &[Value::Int(1)], s)
            .unwrap_err()
            .code,
        "R003"
    );
    assert_eq!(
        call_std("t.vy", "string.upper", &[Value::Int(5)], s)
            .unwrap_err()
            .code,
        "R003"
    );
}
