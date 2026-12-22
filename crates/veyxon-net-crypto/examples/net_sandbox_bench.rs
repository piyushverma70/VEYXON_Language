use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Instant;

use veyxon_net_crypto::http::{get, get_with_policy};
use veyxon_net_crypto::net::{
    resolve_host, resolve_host_with_policy, tcp_send, tcp_send_with_policy,
};
use veyxon_net_crypto::policy::{
    check_host_policy, ManifestNetworkSpec, NetworkOp, NetworkPolicy, POLICY_ENV,
};

fn ns_per_op(start: Instant, iters: usize) -> f64 {
    start.elapsed().as_nanos() as f64 / iters as f64
}

fn spawn_tcp_echo(count: usize) -> (u16, thread::JoinHandle<()>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let h = thread::spawn(move || {
        for _ in 0..count {
            if let Ok((mut s, _)) = l.accept() {
                let mut buf = [0u8; 64];
                let n = s.read(&mut buf).unwrap_or(0);
                let _ = s.write_all(&buf[..n]);
            }
        }
    });
    (port, h)
}

fn spawn_http_ok(count: usize) -> (u16, thread::JoinHandle<()>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let h = thread::spawn(move || {
        for _ in 0..count {
            if let Ok((mut s, _)) = l.accept() {
                let mut buf = [0u8; 512];
                let _ = s.read(&mut buf);
                let _ = s.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                );
                let _ = s.flush();
            }
        }
    });
    (port, h)
}

fn handle_client_noop(_s: TcpStream) {}

fn main() {
    let _ = handle_client_noop;
    let tcp_iters = 200usize;
    let http_iters = 100usize;
    let dns_iters = 200usize;
    let deny_iters = 10_000usize;
    let startup_iters = 5_000usize;

    let (tcp_port, tcp_h) = spawn_tcp_echo(tcp_iters * 2);
    let (http_port, http_h) = spawn_http_ok(http_iters * 2);

    let spec = ManifestNetworkSpec {
        policy: "allow".to_string(),
        allow: vec![
            format!("127.0.0.1:{}", tcp_port),
            format!("127.0.0.1:{}", http_port),
            "localhost".to_string(),
        ],
        deny: vec!["blocked.example.com".to_string()],
        allow_private: true,
        allow_dns: true,
        allow_http: true,
        allow_tcp: true,
        allow_udp: false,
        allow_redirects: false,
        allow_wildcards: false,
    };
    let policy = NetworkPolicy::from_manifest_spec(&spec)
        .unwrap()
        .intersect_env()
        .unwrap();

    // 1. Allowed HTTP request (baseline env-per-call vs immutable NetworkPolicy)
    let http_url = format!("http://127.0.0.1:{}/", http_port);
    let t0 = Instant::now();
    for _ in 0..http_iters {
        assert_eq!(get(&http_url).unwrap(), "ok");
    }
    let http_base_ns = ns_per_op(t0, http_iters);

    let t1 = Instant::now();
    for _ in 0..http_iters {
        assert_eq!(get_with_policy(&http_url, &policy).unwrap(), "ok");
    }
    let http_new_ns = ns_per_op(t1, http_iters);

    // 2. Allowed TCP operation
    let t2 = Instant::now();
    for _ in 0..tcp_iters {
        assert_eq!(
            tcp_send("127.0.0.1", tcp_port as i32, "ping", 1000).unwrap(),
            "ping"
        );
    }
    let tcp_base_ns = ns_per_op(t2, tcp_iters);

    let t3 = Instant::now();
    for _ in 0..tcp_iters {
        assert_eq!(
            tcp_send_with_policy("127.0.0.1", tcp_port as i32, "ping", 1000, &policy).unwrap(),
            "ping"
        );
    }
    let tcp_new_ns = ns_per_op(t3, tcp_iters);

    // 3. DNS resolution (localhost)
    let t4 = Instant::now();
    for _ in 0..dns_iters {
        assert!(!resolve_host("localhost").unwrap().is_empty());
    }
    let dns_base_ns = ns_per_op(t4, dns_iters);

    let t5 = Instant::now();
    for _ in 0..dns_iters {
        assert!(!resolve_host_with_policy("localhost", &policy)
            .unwrap()
            .is_empty());
    }
    let dns_new_ns = ns_per_op(t5, dns_iters);

    // 4. Rejected network operation (env policy=deny vs immutable default_deny)
    std::env::set_var(POLICY_ENV, "deny");
    let t6 = Instant::now();
    for _ in 0..deny_iters {
        assert!(check_host_policy("blocked.example.com", Some(443)).is_err());
    }
    let deny_base_ns = ns_per_op(t6, deny_iters);
    std::env::remove_var(POLICY_ENV);

    let deny_pol = NetworkPolicy::default_deny();
    let t7 = Instant::now();
    for _ in 0..deny_iters {
        assert!(deny_pol
            .check_host(NetworkOp::Http, "blocked.example.com", Some(443))
            .is_err());
    }
    let deny_new_ns = ns_per_op(t7, deny_iters);

    // 5. Startup policy build + wire decode + env intersect cost
    let wire = policy.encode_wire();
    let t8 = Instant::now();
    for _ in 0..startup_iters {
        let _ = NetworkPolicy::from_manifest_spec(&spec)
            .unwrap()
            .intersect_env()
            .unwrap();
    }
    let manifest_startup_ns = ns_per_op(t8, startup_iters);

    let t9 = Instant::now();
    for _ in 0..startup_iters {
        let _ = NetworkPolicy::decode_wire(&wire)
            .unwrap()
            .intersect_env()
            .unwrap();
    }
    let native_startup_ns = ns_per_op(t9, startup_iters);

    let pct = |b: f64, n: f64| ((n - b) / b) * 100.0;
    println!("BENCH_HTTP_BASE_US={:.2}", http_base_ns / 1000.0);
    println!("BENCH_HTTP_NEW_US={:.2}", http_new_ns / 1000.0);
    println!("BENCH_HTTP_PCT={:+.2}%", pct(http_base_ns, http_new_ns));
    println!("BENCH_TCP_BASE_US={:.2}", tcp_base_ns / 1000.0);
    println!("BENCH_TCP_NEW_US={:.2}", tcp_new_ns / 1000.0);
    println!("BENCH_TCP_PCT={:+.2}%", pct(tcp_base_ns, tcp_new_ns));
    println!("BENCH_DNS_BASE_US={:.2}", dns_base_ns / 1000.0);
    println!("BENCH_DNS_NEW_US={:.2}", dns_new_ns / 1000.0);
    println!("BENCH_DNS_PCT={:+.2}%", pct(dns_base_ns, dns_new_ns));
    println!("BENCH_DENY_BASE_NS={:.1}", deny_base_ns);
    println!("BENCH_DENY_NEW_NS={:.1}", deny_new_ns);
    println!("BENCH_DENY_PCT={:+.2}%", pct(deny_base_ns, deny_new_ns));
    println!(
        "BENCH_MANIFEST_STARTUP_US={:.2}",
        manifest_startup_ns / 1000.0
    );
    println!(
        "BENCH_NATIVE_WIRE_STARTUP_US={:.2}",
        native_startup_ns / 1000.0
    );

    tcp_h.join().unwrap();
    http_h.join().unwrap();
}
