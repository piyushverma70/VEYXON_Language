use std::sync::atomic::AtomicUsize;
use std::sync::Mutex;

static ALLOC_TEST_LOCK: Mutex<()> = Mutex::new(());

use veyxon_rt_native::lists::{
    veyxon_rt_list_get, veyxon_rt_list_length, veyxon_rt_list_new, veyxon_rt_list_pop,
    veyxon_rt_list_push, veyxon_rt_list_release, veyxon_rt_list_remove, veyxon_rt_list_retain,
    veyxon_rt_list_set,
};
use veyxon_rt_native::maps::{
    veyxon_rt_map_contains, veyxon_rt_map_get, veyxon_rt_map_keys, veyxon_rt_map_length,
    veyxon_rt_map_new, veyxon_rt_map_release, veyxon_rt_map_remove, veyxon_rt_map_retain,
    veyxon_rt_map_set, veyxon_rt_map_values,
};
use veyxon_rt_native::strings::{
    veyxon_rt_sb_finish, veyxon_rt_sb_new, veyxon_rt_sb_push_i32, veyxon_rt_sb_push_lit,
    veyxon_rt_sb_push_str, veyxon_rt_str_concat, veyxon_rt_str_contains, veyxon_rt_str_eq,
    veyxon_rt_str_len, veyxon_rt_str_lower, veyxon_rt_str_release, veyxon_rt_str_upper,
};
use veyxon_rt_native::{
    format_f64, format_runtime_error, veyxon_rt_init, veyxon_rt_live_allocs, veyxon_rt_shutdown,
    VeyxonStrObj, IMMORTAL_RC,
};

fn static_str(s: &str) -> VeyxonStrObj {
    VeyxonStrObj {
        rc: AtomicUsize::new(IMMORTAL_RC),
        len: s.len(),
        cap: 0,
        data: s.as_ptr(),
    }
}

#[test]
fn formatting_matches_veyxon_runtime_rules() {
    assert_eq!(format_f64(5.0), "5.0");
    assert_eq!(format_f64(3.14), "3.14");
    assert_eq!(format_f64(0.0), "0.0");

    let diag = format_runtime_error(
        "R006",
        "app.ve",
        12,
        5,
        "Division by zero.",
        "Check divisor.",
    );
    assert!(diag.contains("error[R006] at app.ve:12:5: Division by zero."));
}

#[test]
fn c_abi_strings_unicode_concat_and_interpolation_release_cleanly() {
    let _guard = ALLOC_TEST_LOCK.lock().unwrap();
    veyxon_rt_init();
    let base = veyxon_rt_live_allocs();
    let f = b"test.ve";

    let hello = static_str("Hello ");
    let uni = static_str("Veyxon 🚀");
    let upper_exp = static_str("VEYXON 🚀");
    let lower_exp = static_str("veyxon 🚀");
    let joined_exp = static_str("Hello Veyxon 🚀");
    let needle = static_str("🚀");

    unsafe {
        assert_eq!(veyxon_rt_str_len(&uni, f.as_ptr(), f.len(), 1, 1), 8);
        assert_eq!(veyxon_rt_str_contains(&uni, &needle), 1);

        let cat = veyxon_rt_str_concat(&hello, &uni);
        assert_eq!(veyxon_rt_str_eq(cat, &joined_exp), 1);

        let up = veyxon_rt_str_upper(&uni);
        assert_eq!(veyxon_rt_str_eq(up, &upper_exp), 1);
        let lo = veyxon_rt_str_lower(up);
        assert_eq!(veyxon_rt_str_eq(lo, &lower_exp), 1);

        let sb = veyxon_rt_sb_new();
        veyxon_rt_sb_push_lit(sb, b"Hi ".as_ptr(), 3);
        veyxon_rt_sb_push_str(sb, &uni);
        veyxon_rt_sb_push_lit(sb, b" #".as_ptr(), 2);
        veyxon_rt_sb_push_i32(sb, 7);
        let built = veyxon_rt_sb_finish(sb);
        let built_exp = static_str("Hi Veyxon 🚀 #7");
        assert_eq!(veyxon_rt_str_eq(built, &built_exp), 1);

        veyxon_rt_str_release(cat);
        veyxon_rt_str_release(up);
        veyxon_rt_str_release(lo);
        veyxon_rt_str_release(built);
    }

    veyxon_rt_shutdown();
    assert_eq!(veyxon_rt_live_allocs(), base);
}

#[test]
fn c_abi_list_cow_isolation_and_zero_leaks() {
    let _guard = ALLOC_TEST_LOCK.lock().unwrap();
    let base = veyxon_rt_live_allocs();
    let f = b"list.ve";

    unsafe {
        let mut s1 = veyxon_rt_list_new(0, 2); // i32 list
        veyxon_rt_list_push(&mut s1, 10);
        veyxon_rt_list_push(&mut s1, 20);

        // Share s1 -> s2 (COW alias)
        veyxon_rt_list_retain(s1);
        let mut s2 = s1;

        // Mutating s2 detaches, leaving s1 untouched
        veyxon_rt_list_push(&mut s2, 30);
        veyxon_rt_list_set(&mut s2, 0, 99, f.as_ptr(), f.len(), 1, 1);

        assert_eq!(veyxon_rt_list_length(s1, f.as_ptr(), f.len(), 1, 1), 2);
        assert_eq!(veyxon_rt_list_get(s1, 0, f.as_ptr(), f.len(), 1, 1), 10);
        assert_eq!(veyxon_rt_list_length(s2, f.as_ptr(), f.len(), 1, 1), 3);
        assert_eq!(veyxon_rt_list_get(s2, 0, f.as_ptr(), f.len(), 1, 1), 99);
        assert_eq!(veyxon_rt_list_pop(&mut s2, f.as_ptr(), f.len(), 1, 1), 30);
        assert_eq!(
            veyxon_rt_list_remove(&mut s2, 0, f.as_ptr(), f.len(), 1, 1),
            99
        );

        veyxon_rt_list_release(s1);
        veyxon_rt_list_release(s2);
    }

    assert_eq!(veyxon_rt_live_allocs(), base);
}

#[test]
fn c_abi_map_cow_deterministic_keys_values_and_zero_leaks() {
    let _guard = ALLOC_TEST_LOCK.lock().unwrap();
    let base = veyxon_rt_live_allocs();
    let f = b"map.ve";
    let k_b = static_str("Bob");
    let k_a = static_str("Alice");

    unsafe {
        let mut m1 = veyxon_rt_map_new(1, 0); // Map<String, i32>
        veyxon_rt_map_set(&mut m1, (&k_b as *const VeyxonStrObj) as usize as u64, 85);
        veyxon_rt_map_set(&mut m1, (&k_a as *const VeyxonStrObj) as usize as u64, 100);

        veyxon_rt_map_retain(m1);
        let mut m2 = m1;
        veyxon_rt_map_set(&mut m2, (&k_a as *const VeyxonStrObj) as usize as u64, 0);
        assert_eq!(
            veyxon_rt_map_get(
                m1,
                (&k_a as *const VeyxonStrObj) as usize as u64,
                f.as_ptr(),
                f.len(),
                1,
                1
            ),
            100
        );
        assert_eq!(
            veyxon_rt_map_get(
                m2,
                (&k_a as *const VeyxonStrObj) as usize as u64,
                f.as_ptr(),
                f.len(),
                1,
                1
            ),
            0
        );
        assert_eq!(
            veyxon_rt_map_contains(m1, (&k_b as *const VeyxonStrObj) as usize as u64),
            1
        );
        assert_eq!(
            veyxon_rt_map_remove(&mut m2, (&k_b as *const VeyxonStrObj) as usize as u64),
            1
        );
        assert_eq!(veyxon_rt_map_length(m2, f.as_ptr(), f.len(), 1, 1), 1);

        // Keys and values come out in deterministic sorted order ("Alice", "Bob")
        let keys = veyxon_rt_map_keys(m1);
        let vals = veyxon_rt_map_values(m1);
        assert_eq!(veyxon_rt_list_length(keys, f.as_ptr(), f.len(), 1, 1), 2);
        let k0 =
            veyxon_rt_list_get(keys, 0, f.as_ptr(), f.len(), 1, 1) as usize as *const VeyxonStrObj;
        assert_eq!(veyxon_rt_str_eq(k0, &k_a), 1);
        assert_eq!(veyxon_rt_list_get(vals, 0, f.as_ptr(), f.len(), 1, 1), 100);
        assert_eq!(veyxon_rt_list_get(vals, 1, f.as_ptr(), f.len(), 1, 1), 85);

        veyxon_rt_str_release(k0);
        veyxon_rt_list_release(keys);
        veyxon_rt_list_release(vals);
        veyxon_rt_map_release(m1);
        veyxon_rt_map_release(m2);
    }

    assert_eq!(veyxon_rt_live_allocs(), base);
}
