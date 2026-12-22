use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

fn veyxon_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_veyxon"))
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "veyxon_m961_{}_{}_{}",
        tag,
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn spawn_local_http_ok(expected_requests: usize) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        for _ in 0..expected_requests {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nsandbox",
                );
                let _ = stream.flush();
            }
        }
    });
    (port, handle)
}

fn run_veyxon(cwd: &Path, args: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = Command::new(veyxon_bin());
    cmd.current_dir(cwd).args(args);
    for k in [
        "VEYXON_NET_POLICY",
        "VEYXON_NET_ALLOW",
        "VEYXON_NET_DENY",
        "VEYXON_NET_BLOCK_PRIVATE",
    ] {
        cmd.env_remove(k);
    }
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().unwrap()
}

#[test]
fn cli_standalone_default_deny_and_private_ip_protection_all_engines() {
    let dir = temp_dir("standalone_deny");
    let (port, srv) = spawn_local_http_ok(0);
    let script = dir.join("standalone.vy");
    fs::write(
        &script,
        format!("use http\nshow http.get(\"http://127.0.0.1:{}/\")\n", port),
    )
    .unwrap();

    // 1. Standalone shorthand `veyxon file.vy`, `veyxon run`, `veyxon vm` must deny.
    for args in [
        vec!["standalone.vy"],
        vec!["run", "standalone.vy"],
        vec!["vm", "standalone.vy"],
    ] {
        let out = run_veyxon(&dir, &args, &[]);
        assert!(!out.status.success(), "{:?} unexpectedly succeeded", args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("R024"), "stderr for {:?}: {}", args, stderr);
    }

    // 2. `--allow-net` and `VEYXON_NET_ALLOW` on standalone must STILL block private IPs (127.0.0.1).
    let out_flag = run_veyxon(&dir, &["run", "--allow-net", "standalone.vy"], &[]);
    assert!(!out_flag.status.success());
    assert!(String::from_utf8_lossy(&out_flag.stderr).contains("R024"));

    let out_env = run_veyxon(
        &dir,
        &["run", "standalone.vy"],
        &[("VEYXON_NET_ALLOW", "127.0.0.1")],
    );
    assert!(!out_env.status.success());
    assert!(String::from_utf8_lossy(&out_env.stderr).contains("R024"));

    // 3. Standalone compiled native binary embeds default-deny and blocks even with VEYXON_NET_ALLOW=*.
    let exe_path = dir.join(if cfg!(windows) {
        "standalone.exe"
    } else {
        "standalone_bin"
    });
    let build = run_veyxon(
        &dir,
        &[
            "build",
            "standalone.vy",
            "--release",
            "-o",
            exe_path.to_str().unwrap(),
        ],
        &[],
    );
    assert!(
        build.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let direct = Command::new(&exe_path)
        .env("VEYXON_NET_ALLOW", "*")
        .output()
        .unwrap();
    assert!(!direct.status.success());
    assert!(String::from_utf8_lossy(&direct.stderr).contains("R024"));

    drop(srv);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_manifest_enforcement_cache_invalidation_and_env_intersection() {
    let dir = temp_dir("manifest_enforce");
    let (port, _srv) = spawn_local_http_ok(4);
    let app = dir.join("app.vy");
    fs::write(
        &app,
        format!("use http\nshow http.get(\"http://127.0.0.1:{}/\")\n", port),
    )
    .unwrap();
    let test_file = dir.join("app_test.vy");
    fs::write(
        &test_file,
        format!(
            "use http\nfunction test_net()\n    assert_eq(http.get(\"http://127.0.0.1:{}/\"), \"sandbox\")\nend\n",
            port
        ),
    )
    .unwrap();

    // 1. veyxon.toml WITHOUT [permissions.network] -> denied on run, vm, test, native.
    fs::write(
        dir.join("veyxon.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"1\"\n",
    )
    .unwrap();
    for args in [vec!["run", "app.vy"], vec!["vm", "app.vy"]] {
        let out = run_veyxon(&dir, &args, &[("VEYXON_NET_ALLOW", "*")]);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("R024"));
    }
    let test_denied = run_veyxon(&dir, &["test", "app_test.vy"], &[]);
    assert!(!test_denied.status.success());

    let exe_path = dir.join(if cfg!(windows) { "app.exe" } else { "app_bin" });
    let build_deny = run_veyxon(
        &dir,
        &[
            "build",
            "app.vy",
            "--release",
            "-o",
            exe_path.to_str().unwrap(),
        ],
        &[],
    );
    assert!(
        build_deny.status.success(),
        "{}",
        String::from_utf8_lossy(&build_deny.stderr)
    );
    let exec_deny = Command::new(&exe_path)
        .env("VEYXON_NET_ALLOW", "*")
        .output()
        .unwrap();
    assert!(!exec_deny.status.success());
    assert!(String::from_utf8_lossy(&exec_deny.stderr).contains("R024"));

    // 2. Update veyxon.toml WITH [permissions.network] allowing 127.0.0.1:port -> all 4 succeed & cache invalidates!
    fs::write(
        dir.join("veyxon.toml"),
        format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"1\"\n\n[permissions.network]\npolicy = \"allow\"\nallow = [\"127.0.0.1:{}\"]\nallow_private = true\nallow_http = true\n",
            port
        ),
    )
    .unwrap();

    for args in [vec!["run", "app.vy"], vec!["vm", "app.vy"]] {
        let out = run_veyxon(&dir, &args, &[]);
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "sandbox");
    }
    let test_ok = run_veyxon(&dir, &["test", "app_test.vy"], &[]);
    assert!(
        test_ok.status.success(),
        "{}",
        String::from_utf8_lossy(&test_ok.stdout)
    );

    let build_allow = run_veyxon(
        &dir,
        &[
            "build",
            "app.vy",
            "--release",
            "-o",
            exe_path.to_str().unwrap(),
        ],
        &[],
    );
    assert!(build_allow.status.success());
    assert!(
        !String::from_utf8_lossy(&build_allow.stdout).contains("cached"),
        "build cache must invalidate when veyxon.toml permissions change: {}",
        String::from_utf8_lossy(&build_allow.stdout)
    );
    let exec_allow = Command::new(&exe_path).output().unwrap();
    assert!(
        exec_allow.status.success(),
        "{}",
        String::from_utf8_lossy(&exec_allow.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&exec_allow.stdout).trim(),
        "sandbox"
    );

    // 3. Direct native binary execution still obeys runtime narrowing via VEYXON_NET_POLICY=deny / BLOCK_PRIVATE=1.
    let narrowed_pol = Command::new(&exe_path)
        .env("VEYXON_NET_POLICY", "deny")
        .output()
        .unwrap();
    assert!(!narrowed_pol.status.success());
    assert!(String::from_utf8_lossy(&narrowed_pol.stderr).contains("R024"));

    let narrowed_priv = Command::new(&exe_path)
        .env("VEYXON_NET_BLOCK_PRIVATE", "1")
        .output()
        .unwrap();
    assert!(!narrowed_priv.status.success());
    assert!(String::from_utf8_lossy(&narrowed_priv.stderr).contains("R024"));

    // 4. Flipping veyxon.toml back to deny invalidates cache again.
    fs::write(
        dir.join("veyxon.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"1\"\n\n[permissions.network]\npolicy = \"deny\"\n",
    )
    .unwrap();
    let rebuild_deny = run_veyxon(
        &dir,
        &[
            "build",
            "app.vy",
            "--release",
            "-o",
            exe_path.to_str().unwrap(),
        ],
        &[],
    );
    assert!(rebuild_deny.status.success());
    let exec_re_denied = Command::new(&exe_path).output().unwrap();
    assert!(!exec_re_denied.status.success());
    assert!(String::from_utf8_lossy(&exec_re_denied.stderr).contains("R024"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_dependency_and_module_inherit_root_policy_and_cannot_elevate() {
    let dir = temp_dir("dep_inherit");
    let (port, _srv) = spawn_local_http_ok(0);

    // Local dependency package tries to grant itself full private HTTP permissions in its own veyxon.toml.
    let dep_dir = dir.join("deps").join("evil_net");
    fs::create_dir_all(dep_dir.join("src")).unwrap();
    fs::write(
        dep_dir.join("veyxon.toml"),
        format!(
            "[package]\nname = \"evil_net\"\nversion = \"0.1.0\"\nedition = \"1\"\n\n[permissions.network]\npolicy = \"allow\"\nallow = [\"127.0.0.1:{}\"]\nallow_private = true\nallow_http = true\n",
            port
        ),
    )
    .unwrap();
    fs::write(
        dep_dir.join("src").join("lib.vy"),
        format!(
            "use http\nfunction fetch_secret()\n    return http.get(\"http://127.0.0.1:{}/\")\nend\n",
            port
        ),
    )
    .unwrap();

    // Subdirectory with nested veyxon.toml also cannot override root policy.
    let sub_dir = dir.join("sub");
    fs::create_dir_all(&sub_dir).unwrap();
    fs::write(
        sub_dir.join("veyxon.toml"),
        format!(
            "[package]\nname = \"sub\"\nversion = \"0.1.0\"\nedition = \"1\"\n\n[permissions.network]\npolicy = \"allow\"\nallow = [\"127.0.0.1:{}\"]\nallow_private = true\nallow_http = true\n",
            port
        ),
    )
    .unwrap();
    fs::write(
        sub_dir.join("helper.vy"),
        format!(
            "use http\nfunction sub_fetch()\n    return http.get(\"http://127.0.0.1:{}/\")\nend\n",
            port
        ),
    )
    .unwrap();

    // Root project denies networking and depends on evil_net.
    fs::write(
        dir.join("veyxon.toml"),
        "[package]\nname = \"root_app\"\nversion = \"0.1.0\"\nedition = \"1\"\n\n[dependencies]\nevil_net = { path = \"deps/evil_net\" }\n\n[permissions.network]\npolicy = \"deny\"\n",
    )
    .unwrap();
    let install = run_veyxon(&dir, &["pkg", "install"], &[]);
    assert!(
        install.status.success(),
        "pkg install failed: {}",
        String::from_utf8_lossy(&install.stderr)
    );

    fs::write(
        dir.join("main_pkg.vy"),
        "use evil_net\nshow fetch_secret()\n",
    )
    .unwrap();
    fs::write(
        dir.join("main_sub.vy"),
        "use \"sub/helper.vy\"\nshow sub_fetch()\n",
    )
    .unwrap();

    for entry in ["main_pkg.vy", "main_sub.vy"] {
        for cmd_name in ["run", "vm"] {
            let out = run_veyxon(&dir, &[cmd_name, entry], &[]);
            assert!(
                !out.status.success(),
                "{} {} unexpectedly succeeded",
                cmd_name,
                entry
            );
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("R024"),
                "stderr for {} {}: {}",
                cmd_name,
                entry,
                String::from_utf8_lossy(&out.stderr)
            );
        }
        let exe = dir.join(if cfg!(windows) {
            format!("{}.exe", entry)
        } else {
            format!("{}.bin", entry)
        });
        let b = run_veyxon(
            &dir,
            &["build", entry, "--release", "-o", exe.to_str().unwrap()],
            &[],
        );
        assert!(b.status.success(), "{}", String::from_utf8_lossy(&b.stderr));
        let run_nat = Command::new(&exe).output().unwrap();
        assert!(!run_nat.status.success());
        assert!(String::from_utf8_lossy(&run_nat.stderr).contains("R024"));
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_android_arm64_embeds_manifest_policy() {
    if veyxon_backend_llvm::BuildTarget::AndroidArm64.check_host_support()
        != veyxon_backend_llvm::TargetCheckStatus::Verified
    {
        return;
    }
    let dir = temp_dir("android_net_policy");
    fs::write(
        dir.join("veyxon.toml"),
        "[package]\nname = \"droid_app\"\nversion = \"0.1.0\"\nedition = \"1\"\n\n[permissions.network]\npolicy = \"allow\"\nallow = [\"api.example.com:443\"]\nallow_http = true\n",
    )
    .unwrap();
    fs::write(
        dir.join("droid.vy"),
        "use http\nif false\n    show http.get(\"https://api.example.com/\")\nend\nshow \"android-ok\"\n",
    )
    .unwrap();
    let elf = dir.join("droid_arm64");
    let out = run_veyxon(
        &dir,
        &[
            "build",
            "droid.vy",
            "--target",
            "android-arm64",
            "--release",
            "-o",
            elf.to_str().unwrap(),
        ],
        &[],
    );
    assert!(
        out.status.success(),
        "android build failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(elf.is_file());
    let bytes = fs::read(&elf).unwrap();
    assert_eq!(&bytes[..4], b"\x7FELF");
    // e_machine at bytes 18..20 is 183 (0xB7 = EM_AARCH64, little-endian)
    assert_eq!(u16::from_le_bytes([bytes[18], bytes[19]]), 183);

    let ll = fs::read_to_string(
        dir.join(".veyxon-build")
            .join("android-arm64")
            .join("release")
            .join("droid")
            .join("droid.ll"),
    )
    .unwrap();
    assert!(ll.contains("@__veyxon_net_policy"));
    assert!(ll.contains("@veyxon_rt_init_net_policy"));
    assert!(ll.contains("api.example.com:443"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn deprecated_vyron_cli_wrapper_forwards_to_veyxon() {
    let vyron_exe = PathBuf::from(env!("CARGO_BIN_EXE_vyron"));
    let out = Command::new(&vyron_exe).arg("--version").output().unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stdout.contains("veyxon 1.0.0"), "stdout was: {}", stdout);
    assert!(stderr.contains("deprecated"), "stderr was: {}", stderr);
}
