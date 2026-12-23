use std::collections::BTreeMap;
use std::rc::Rc;

use veyxon_diag::Span;
use veyxon_runtime::{
    memory_stats, reset_memory_stats, set_memory_tracking, Environment, MapKey, Value,
};

struct TrackingGuard;

impl TrackingGuard {
    fn start() -> Self {
        reset_memory_stats();
        set_memory_tracking(true);
        Self
    }
}

impl Drop for TrackingGuard {
    fn drop(&mut self) {
        set_memory_tracking(false);
        reset_memory_stats();
    }
}

#[test]
fn into_detached_reuses_unique_collections_and_isolates_shared_ones() {
    let _guard = TrackingGuard::start();
    let span = Span::new(1, 1, 1);

    // Fresh literal (strong_count == 1) is moved with zero element cloning.
    let fresh = Value::list(vec![Value::Int(10), Value::Int(20)]);
    let moved = fresh.into_detached();
    let stats_after_move = memory_stats();
    assert_eq!(stats_after_move.lists_allocated, 1);
    assert_eq!(stats_after_move.detach_reuses, 1);
    assert_eq!(stats_after_move.detach_clones, 0);
    assert_eq!(stats_after_move.live_lists, 1);

    // Binding `a` consumes `moved` (still 1 allocation total!).
    let mut env = Environment::new("mem.ve");
    env.define_var("a".into(), moved, false, None, span)
        .unwrap();
    assert_eq!(memory_stats().lists_allocated, 1);
    assert_eq!(memory_stats().detach_reuses, 2);

    // Copying `a` into `var b` sees strong_count == 2 and clones to isolate `a`.
    let a_val = env.get("a", span).unwrap();
    if let Value::List(ref rc) = a_val {
        assert_eq!(Rc::strong_count(rc), 2);
    }
    env.define_var("b".into(), a_val, true, None, span).unwrap();
    let s = memory_stats();
    assert_eq!(s.lists_allocated, 2);
    assert_eq!(s.detach_clones, 1);
    assert_eq!(s.live_lists, 2);

    drop(env);
    let end = memory_stats();
    assert_eq!(end.live_lists, 0);
    assert_eq!(end.lists_dropped, 2);
}

#[test]
fn assign_preserves_inferred_collection_type_after_emptying() {
    let _guard = TrackingGuard::start();
    let span = Span::new(1, 1, 1);
    let mut env = Environment::new("empty_assign.ve");

    env.define_var(
        "xs".into(),
        Value::list(vec![Value::Int(1)]),
        true,
        None,
        span,
    )
    .unwrap();

    // Simulate popping the only element so `xs` becomes `[]`.
    if let Value::List(rc) = env.get("xs", span).unwrap() {
        rc.borrow_mut().pop();
    }

    // Reassigning a compatible `List<i32>` must succeed cleanly.
    env.assign("xs", Value::list(vec![Value::Int(2), Value::Int(3)]), span)
        .unwrap();

    // Reassigning a mismatched `List<String>` must still be rejected (`R003`).
    let err = env
        .assign("xs", Value::list(vec![Value::String("bad".into())]), span)
        .expect_err("must reject mismatched element type after emptying");
    assert_eq!(err.code, "R003");

    // Reassigning a Map to an emptied Map variable also stays type-checked.
    let mut initial = BTreeMap::new();
    initial.insert(MapKey::String("k".into()), Value::Int(1));
    env.define_var("m".into(), Value::map(initial), true, None, span)
        .unwrap();
    if let Value::Map(rc) = env.get("m", span).unwrap() {
        rc.borrow_mut().clear();
    }
    let mut next_map = BTreeMap::new();
    next_map.insert(MapKey::String("ok".into()), Value::Int(9));
    env.assign("m", Value::map(next_map), span).unwrap();

    drop(env);
    let end = memory_stats();
    assert_eq!(end.live_lists, 0);
    assert_eq!(end.live_maps, 0);
}

#[test]
fn scope_pop_and_repeated_allocation_leave_zero_live_collections() {
    let _guard = TrackingGuard::start();
    let span = Span::new(1, 1, 1);
    let mut env = Environment::new("scopes.ve");

    for i in 0..200 {
        env.push_scope();
        env.define_var(
            "tmp_list".into(),
            Value::list(vec![Value::Int(i), Value::Int(i + 1)]),
            true,
            None,
            span,
        )
        .unwrap();
        let mut m = BTreeMap::new();
        m.insert(MapKey::Int(i), Value::Bool(true));
        env.define_var("tmp_map".into(), Value::map(m), false, None, span)
            .unwrap();
        assert_eq!(memory_stats().live_lists, 1);
        assert_eq!(memory_stats().live_maps, 1);
        env.pop_scope();
        assert_eq!(memory_stats().live_lists, 0);
        assert_eq!(memory_stats().live_maps, 0);
    }

    let end = memory_stats();
    assert_eq!(end.lists_allocated, 200);
    assert_eq!(end.lists_dropped, 200);
    assert_eq!(end.maps_allocated, 200);
    assert_eq!(end.maps_dropped, 200);
}
