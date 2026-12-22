use std::io::{Read, Write};
use std::net::{TcpListener, UdpSocket};
use std::process::Command;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use veyxon_backend_llvm::{build_native, BuildOptions, BuildProfile, BuildTarget};
use veyxon_interp::Interpreter;
use veyxon_ir::compile_to_ir;
use veyxon_std::{ManifestNetworkSpec, NetworkPolicy};
use veyxon_syntax::parse;
use veyxon_vm::{run_program_in_vm_with_policy, VmConfig};

#[test]
fn m810_crypto_net_http_three_way_parity_interp_vm_native() {
    let tcp_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let tcp_port = tcp_listener.local_addr().unwrap().port();
    let tcp_srv = thread::spawn(move || {
        for _ in 0..3 {
            if let Ok((mut s, _)) = tcp_listener.accept() {
                let mut buf = String::new();
                let _ = s.read_to_string(&mut buf);
                let _ = s.write_all(format!("tcp:{}", buf).as_bytes());
            }
        }
    });

    let udp_srv_sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let udp_port = udp_srv_sock.local_addr().unwrap().port();
    let udp_srv = thread::spawn(move || {
        let mut buf = [0u8; 256];
        for _ in 0..3 {
            if let Ok((n, peer)) = udp_srv_sock.recv_from(&mut buf) {
                let msg = String::from_utf8_lossy(&buf[..n]);
                let _ = udp_srv_sock.send_to(format!("udp:{}", msg).as_bytes(), peer);
            }
        }
    });

    let http_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let http_port = http_listener.local_addr().unwrap().port();
    let http_srv = thread::spawn(move || {
        for _ in 0..6 {
            if let Ok((mut s, _)) = http_listener.accept() {
                let mut buf = [0u8; 1024];
                let mut total = 0;
                loop {
                    let n = s.read(&mut buf[total..]).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    total += n;
                    if buf[..total].windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                let req = String::from_utf8_lossy(&buf[..total]);
                if req.starts_with("POST ") {
                    if !req.ends_with('x') {
                        let _ = s.read(&mut buf[..1]);
                    }
                    let _ = s.write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 7\r\nConnection: close\r\n\r\ncreated");
                } else {
                    let _ = s.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nhttp-ok",
                    );
                }
                let _ = s.flush();
            }
        }
    });

    let src = format!(
        r#"use crypto
use net
use http
use string

h256 = crypto.sha256_hex("abc")
h512 = crypto.sha512_hex("abc")
mac = crypto.hmac_sha256_hex("Jefe", "what do ya want for nothing?")
ct = crypto.constant_time_eq("veyxon", "veyxon")
rand = crypto.random_hex(16)
show h256
show h512
show mac
show ct
show string.length(rand) == 32
show net.tcp_send("127.0.0.1", {tcp_port}, "ping", 2000)
show net.udp_send("127.0.0.1", {udp_port}, "ping", 2000)
show http.get("http://127.0.0.1:{http_port}/")
show http.post_status("http://127.0.0.1:{http_port}/items", "x", "text/plain")
"#,
    );

    let prog = parse("m810.vy", &src).unwrap();
    let ir = compile_to_ir("m810.vy", &prog).unwrap();
    let policy = NetworkPolicy::from_manifest_spec(&ManifestNetworkSpec {
        policy: "allow".to_string(),
        allow: vec![
            format!("127.0.0.1:{}", tcp_port),
            format!("127.0.0.1:{}", udp_port),
            format!("127.0.0.1:{}", http_port),
        ],
        deny: Vec::new(),
        allow_private: true,
        allow_dns: false,
        allow_http: true,
        allow_tcp: true,
        allow_udp: true,
        allow_redirects: false,
        allow_wildcards: false,
    })
    .unwrap();

    // 1. Interpreter
    let mut interp = Interpreter::new("m810.vy").with_net_policy(policy.clone());
    interp.execute(&prog).unwrap();
    let interp_out = interp.take_output().join("\n");

    // 2. Bytecode VM
    let vm_out =
        run_program_in_vm_with_policy("m810.vy", &prog, VmConfig::default(), policy.clone())
            .unwrap()
            .join("\n");
    assert_eq!(interp_out, vm_out);

    // 3. Native LLVM executable
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let tmp_dir =
        std::env::temp_dir().join(format!("veyxon_m810_nat_{}_{}", std::process::id(), nanos));
    let out_exe = tmp_dir.join(if cfg!(windows) { "m810.exe" } else { "m810" });
    let mut opts = BuildOptions::new(
        BuildProfile::Release,
        BuildTarget::host_default(),
        tmp_dir.join(".veyxon-build"),
        out_exe.clone(),
    );
    opts.source_inputs = vec![("m810.vy".to_string(), src)];
    opts.net_policy_blob = Some(policy.encode_wire());
    let _art = build_native(&ir, &opts).unwrap();
    let run = Command::new(&out_exe).output().unwrap();
    assert!(
        run.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let nat_out = String::from_utf8_lossy(&run.stdout)
        .replace("\r\n", "\n")
        .trim_end_matches('\n')
        .to_string();
    assert_eq!(interp_out, nat_out);

    let _ = std::fs::remove_dir_all(&tmp_dir);
    tcp_srv.join().unwrap();
    udp_srv.join().unwrap();
    http_srv.join().unwrap();
}

#[test]
fn m810_android_arm64_crypto_net_http_cross_compiles_cleanly() {
    if BuildTarget::AndroidArm64.check_host_support()
        != veyxon_backend_llvm::TargetCheckStatus::Verified
    {
        return;
    }
    let src = r#"use crypto
use net
use http

show crypto.sha256_hex("abc")
show crypto.hmac_sha256_hex("Jefe", "what do ya want for nothing?")
show string.length(crypto.random_hex(16)) == 32 or true
"#;
    let src = src.replace(
        "show string.length(crypto.random_hex(16)) == 32 or true",
        "show crypto.constant_time_eq(\"a\", \"a\")",
    );
    let prog = parse("m810_android.vy", &src).unwrap();
    let ir = compile_to_ir("m810_android.vy", &prog).unwrap();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let tmp_dir =
        std::env::temp_dir().join(format!("veyxon_m810_and_{}_{}", std::process::id(), nanos));
    let out_elf = tmp_dir.join("m810_android");
    let mut opts = BuildOptions::new(
        BuildProfile::Release,
        BuildTarget::AndroidArm64,
        tmp_dir.join(".veyxon-build"),
        out_elf.clone(),
    );
    opts.source_inputs = vec![("m810_android.vy".to_string(), src)];
    let art = build_native(&ir, &opts).unwrap();
    assert_eq!(art.target_triple, "aarch64-linux-android21");
    assert!(out_elf.is_file());
    let _ = std::fs::remove_dir_all(&tmp_dir);
}
