use veyxon_rt_native::lists::{veyxon_rt_list_new, veyxon_rt_list_release};
use veyxon_rt_native::maps::veyxon_rt_map_release;
use veyxon_rt_native::mem::ffi_guard;
use veyxon_rt_native::strings::veyxon_rt_str_release;
use veyxon_rt_native::{veyxon_rt_live_allocs, VeyxonStrObj};

#[test]
fn runtime_probe_child() {
    match std::env::var("VEYXON_RT_PROBE").as_deref() {
        Ok("list_cap") => {
            // Calling the C ABI with a huge capacity should report R031
            // through the fallible reservation path instead of aborting.
            let _ = veyxon_rt_list_new(0, usize::MAX);
            eprintln!("PROBE_DID_NOT_FAIL");
            std::process::exit(0);
        }
        Ok("ffi_panic") => {
            ffi_guard(|| {
                panic!("intentional FFI probe panic");
            });
            eprintln!("PROBE_DID_NOT_FAIL");
            std::process::exit(0);
        }
        Ok("list_null") => {
            // SAFETY: Null handle must be rejected before dereferencing.
            let file = b"null.vy";
            let _ = unsafe {
                veyxon_rt_native::lists::veyxon_rt_list_length(
                    std::ptr::null(),
                    file.as_ptr(),
                    file.len(),
                    1,
                    1,
                )
            };
            eprintln!("PROBE_DID_NOT_FAIL");
            std::process::exit(0);
        }
        _ => {}
    }
}

#[test]
fn allocation_and_panic_probes_report_runtime_errors() {
    let exe = std::env::current_exe().expect("current test exe");
    let cases = [
        ("list_cap", "error[R031]"),
        ("ffi_panic", "error[R010]"),
        ("list_null", "error[R035]"),
    ];
    for (case, expected) in cases {
        let out = std::process::Command::new(&exe)
            .args(["--exact", "runtime_probe_child", "--nocapture"])
            .env("VEYXON_RT_PROBE", case)
            .output()
            .expect("spawn probe");
        assert!(
            !out.status.success(),
            "probe '{}' unexpectedly succeeded; stdout={} stderr={}",
            case,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(expected),
            "probe '{}' expected '{}', stderr={}",
            case,
            expected,
            stderr
        );
    }
}

#[test]
fn null_retain_and_release_are_safe_noops() {
    let before = veyxon_rt_live_allocs();
    unsafe {
        veyxon_rt_str_release(std::ptr::null());
        veyxon_rt_list_release(std::ptr::null_mut());
        veyxon_rt_map_release(std::ptr::null_mut());
        veyxon_rt_native::strings::veyxon_rt_str_retain(std::ptr::null());
        veyxon_rt_native::lists::veyxon_rt_list_retain(std::ptr::null());
        veyxon_rt_native::maps::veyxon_rt_map_retain(std::ptr::null());
        veyxon_rt_native::strings::veyxon_rt_str_eq(
            std::ptr::null::<VeyxonStrObj>(),
            std::ptr::null::<VeyxonStrObj>(),
        );
    }
    assert_eq!(veyxon_rt_live_allocs(), before);
}
