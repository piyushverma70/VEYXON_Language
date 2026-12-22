use veyxon_sema::check_source;

#[test]
fn check_show_rejects_unit_and_accepts_printable_values() {
    let unit_show = check_source(
        "show_unit.vy",
        "use list\nvar xs: List<i32> = [1]\nshow list.push(xs, 2)",
    )
    .expect_err("Show must reject Unit values");
    assert!(unit_show.iter().any(|d| d.code == "S011"));
    assert!(unit_show[0].message.contains("Unit"));

    let function_unit = check_source("show_fn.vy", "function noop()\nend\nshow noop()")
        .expect_err("Show must reject Unit function result");
    assert!(function_unit.iter().any(|d| d.code == "S011"));

    let printable = check_source(
        "show_ok.vy",
        "use map\nshow 1\nshow 1.5\nshow true\nshow \"ok\"\nshow [1, 2]\nvar m: Map<i32, String> = map.new()\nshow m",
    )
    .expect("printable Show values should pass");
    assert!(printable.is_fully_resolved());
}

#[test]
fn check_rejects_non_finite_float_literals_and_accepts_finite_ones() {
    let huge = format!("x = {}.0", "9".repeat(400));
    let errs = check_source("huge_float.vy", &huge).expect_err("overflowing float must fail");
    assert!(errs.iter().any(|d| d.code == "S006"));
    assert!(errs.iter().any(|d| d.message.contains("out of range")));

    let finite = check_source(
        "finite_float.vy",
        "x: f64 = 3.5\ny: f64 = -0.25\nshow x + y",
    )
    .expect("finite float literals should pass");
    assert!(finite.is_fully_resolved());
}
