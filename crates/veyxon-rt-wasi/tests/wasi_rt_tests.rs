use veyxon_rt_wasi::{
    format_f64, veyxon_host_fmod, veyxon_host_fmt_f64, veyxon_host_fmt_i32, veyxon_host_pow,
    veyxon_host_time_now, veyxon_wasi_alloc, veyxon_wasi_alloc_count, veyxon_wasi_env_exists,
    veyxon_wasi_env_get, veyxon_wasi_free, veyxon_wasi_fs_exists, veyxon_wasi_fs_read_text,
    veyxon_wasi_fs_size, veyxon_wasi_fs_write_text, veyxon_wasi_live_allocs,
};

unsafe extern "C" fn test_alloc_str(byte_len: i32) -> *mut u8 {
    let p = veyxon_wasi_alloc(byte_len + 8);
    // SAFETY: `p` has `8 + byte_len` bytes.
    unsafe {
        (p as *mut i32).write_unaligned(1);
        (p.add(4) as *mut i32).write_unaligned(byte_len);
    }
    p
}

#[test]
fn wasi_runtime_formatting_and_math_parity() {
    assert_eq!(format_f64(-0.0), "-0.0");
    assert_eq!(format_f64(42.0), "42.0");
    assert_eq!(format_f64(3.25), "3.25");
    assert_eq!(format_f64(0.0000001), "0.0000001");

    assert_eq!(veyxon_host_pow(2.0, 10.0), 1024.0);
    assert_eq!(veyxon_host_pow(1.0, f64::INFINITY), 1.0);
    assert!((veyxon_host_fmod(7.5, 2.0) - 1.5).abs() < 1e-12);
    assert!(veyxon_host_time_now() > 1_700_000_000.0);

    let mut buf = [0u8; 64];
    // SAFETY: `buf` is valid and writable for 64 bytes.
    let n1 = unsafe { veyxon_host_fmt_i32(-123, buf.as_mut_ptr(), buf.len() as i32) };
    assert_eq!(&buf[..n1 as usize], b"-123");
    // SAFETY: `buf` is valid and writable for 64 bytes.
    let n2 = unsafe { veyxon_host_fmt_f64(-0.0, buf.as_mut_ptr(), buf.len() as i32) };
    assert_eq!(&buf[..n2 as usize], b"-0.0");

    let before_live = veyxon_wasi_live_allocs();
    let before_cnt = veyxon_wasi_alloc_count();
    let p = veyxon_wasi_alloc(64);
    assert!(!p.is_null());
    assert_eq!(veyxon_wasi_live_allocs(), before_live + 1);
    assert_eq!(veyxon_wasi_alloc_count(), before_cnt + 1);
    // SAFETY: `p` was just allocated by `veyxon_wasi_alloc(64)`.
    unsafe { veyxon_wasi_free(p) };
    assert_eq!(veyxon_wasi_live_allocs(), before_live);

    // FS & Env C-ABI smoke test
    let dir = std::env::temp_dir().join(format!("veyxon_wasi_rt_fs_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let fpath = dir.join("sample.txt");
    let fpath_s = fpath.to_string_lossy().into_owned();
    let content = "hello WASI\n";

    // SAFETY: `fpath_s` and `content` are valid UTF-8 byte slices.
    unsafe {
        assert_eq!(
            veyxon_wasi_fs_exists(fpath_s.as_ptr(), fpath_s.len() as i32),
            0
        );
        veyxon_wasi_fs_write_text(
            fpath_s.as_ptr(),
            fpath_s.len() as i32,
            content.as_ptr(),
            content.len() as i32,
        );
        assert_eq!(
            veyxon_wasi_fs_exists(fpath_s.as_ptr(), fpath_s.len() as i32),
            1
        );
        assert_eq!(
            veyxon_wasi_fs_size(fpath_s.as_ptr(), fpath_s.len() as i32),
            content.len() as i32
        );
        let read_obj =
            veyxon_wasi_fs_read_text(fpath_s.as_ptr(), fpath_s.len() as i32, test_alloc_str);
        let rlen = (read_obj.add(4) as *const i32).read_unaligned() as usize;
        let rbytes = std::slice::from_raw_parts(read_obj.add(8), rlen);
        assert_eq!(rbytes, content.as_bytes());
        veyxon_wasi_free(read_obj);
    }
    let _ = std::fs::remove_dir_all(&dir);

    let missing_env = "VEYXON_M85_DEFINITELY_MISSING_VAR";
    // SAFETY: `missing_env` is a valid UTF-8 byte slice.
    unsafe {
        assert_eq!(
            veyxon_wasi_env_exists(missing_env.as_ptr(), missing_env.len() as i32),
            0
        );
    }
    std::env::set_var("VEYXON_M85_UNIT_VAR", "ok-42");
    let present_env = "VEYXON_M85_UNIT_VAR";
    // SAFETY: `present_env` is a valid UTF-8 byte slice.
    unsafe {
        assert_eq!(
            veyxon_wasi_env_exists(present_env.as_ptr(), present_env.len() as i32),
            1
        );
        let env_obj = veyxon_wasi_env_get(
            present_env.as_ptr(),
            present_env.len() as i32,
            test_alloc_str,
        );
        let elen = (env_obj.add(4) as *const i32).read_unaligned() as usize;
        let ebytes = std::slice::from_raw_parts(env_obj.add(8), elen);
        assert_eq!(ebytes, b"ok-42");
        veyxon_wasi_free(env_obj);
    }
    assert_eq!(veyxon_wasi_live_allocs(), before_live);
}
