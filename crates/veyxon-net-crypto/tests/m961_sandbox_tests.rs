use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{RootCertStore, ServerConfig, ServerConnection, StreamOwned};
use veyxon_net_crypto::http::{
    default_root_store, get_with_policy, request_with_roots_and_lookup_for_test,
    request_with_roots_and_policy,
};
use veyxon_net_crypto::net::{
    resolve_host_with_policy, tcp_send_with_policy, udp_send_with_policy,
};
use veyxon_net_crypto::policy::{
    CliAllowNet, ManifestNetworkSpec, NetworkOp, NetworkPolicy, ALLOW_ENV, BLOCK_PRIVATE_ENV,
    DENY_ENV, POLICY_ENV,
};

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn clear_env() {
    for k in [POLICY_ENV, ALLOW_ENV, DENY_ENV, BLOCK_PRIVATE_ENV] {
        std::env::remove_var(k);
    }
}

fn with_env<T>(vars: &[(&str, &str)], f: impl FnOnce() -> T) -> T {
    let _g = ENV_LOCK.lock().unwrap();
    clear_env();
    for (k, v) in vars {
        std::env::set_var(k, v);
    }
    let res = f();
    clear_env();
    res
}

fn base_spec() -> ManifestNetworkSpec {
    ManifestNetworkSpec {
        policy: "allow".to_string(),
        allow: vec!["api.example.com:443".to_string()],
        deny: Vec::new(),
        allow_private: false,
        allow_dns: true,
        allow_http: true,
        allow_tcp: false,
        allow_udp: false,
        allow_redirects: false,
        allow_wildcards: false,
    }
}

#[test]
fn permission_matrix_operations_ports_and_deny_precedence() {
    // Default-deny blocks everything.
    let deny = NetworkPolicy::default_deny();
    assert_eq!(
        deny.check_host(NetworkOp::Http, "api.example.com", Some(443))
            .unwrap_err()
            .code,
        "R024"
    );
    assert_eq!(
        deny.check_host(NetworkOp::Dns, "api.example.com", None)
            .unwrap_err()
            .code,
        "R024"
    );
    assert_eq!(
        deny.check_host(NetworkOp::Tcp, "api.example.com", Some(443))
            .unwrap_err()
            .code,
        "R024"
    );
    assert_eq!(
        deny.check_host(NetworkOp::Udp, "api.example.com", Some(443))
            .unwrap_err()
            .code,
        "R024"
    );

    // policy = "allow" with empty allowlist fails closed.
    let mut empty_allow = base_spec();
    empty_allow.allow.clear();
    let empty_pol = NetworkPolicy::from_manifest_spec(&empty_allow).unwrap();
    assert_eq!(
        empty_pol
            .check_host(NetworkOp::Http, "api.example.com", Some(443))
            .unwrap_err()
            .code,
        "R024"
    );

    // Exact host:port match, port mismatch, host mismatch, and operation flags.
    let mut spec = base_spec();
    spec.allow = vec![
        "api.example.com:443".to_string(),
        "dns.example.com".to_string(),
    ];
    spec.deny = vec![
        "blocked.example.com".to_string(),
        "api.example.com:443".to_string(),
    ];
    let pol = NetworkPolicy::from_manifest_spec(&spec).unwrap();
    // Explicit deny beats explicit allow.
    assert_eq!(
        pol.check_host(NetworkOp::Http, "api.example.com", Some(443))
            .unwrap_err()
            .code,
        "R024"
    );
    assert_eq!(
        pol.check_host(NetworkOp::Http, "blocked.example.com", Some(443))
            .unwrap_err()
            .code,
        "R024"
    );

    // Remove api.example.com from deny to test allowed host & port vs disabled TCP/UDP.
    spec.deny = vec!["blocked.example.com".to_string()];
    let pol = NetworkPolicy::from_manifest_spec(&spec).unwrap();
    pol.check_host(NetworkOp::Http, "API.EXAMPLE.COM", Some(443))
        .unwrap();
    assert_eq!(
        pol.check_host(NetworkOp::Http, "api.example.com", Some(80))
            .unwrap_err()
            .code,
        "R024"
    );
    assert_eq!(
        pol.check_host(NetworkOp::Http, "other.example.com", Some(443))
            .unwrap_err()
            .code,
        "R024"
    );
    assert_eq!(
        pol.check_host(NetworkOp::Tcp, "api.example.com", Some(443))
            .unwrap_err()
            .code,
        "R024"
    );
    assert_eq!(
        pol.check_host(NetworkOp::Udp, "api.example.com", Some(443))
            .unwrap_err()
            .code,
        "R024"
    );
    // DNS requires host-only allow entry.
    assert_eq!(
        pol.check_host(NetworkOp::Dns, "api.example.com", None)
            .unwrap_err()
            .code,
        "R024"
    );
    pol.check_host(NetworkOp::Dns, "dns.example.com", None)
        .unwrap();

    // Standalone opt-in cannot bypass private-IP blocking.
    let sa_deny = NetworkPolicy::from_standalone(None, None).unwrap();
    assert_eq!(
        sa_deny
            .check_host(NetworkOp::Http, "example.com", Some(443))
            .unwrap_err()
            .code,
        "R024"
    );
    let sa_allow = NetworkPolicy::from_standalone(Some(&CliAllowNet::AllPublic), None).unwrap();
    sa_allow
        .check_host(NetworkOp::Http, "example.com", Some(443))
        .unwrap();
    assert_eq!(
        sa_allow
            .check_host(NetworkOp::Http, "127.0.0.1", Some(80))
            .unwrap_err()
            .code,
        "R024"
    );
}

#[test]
fn private_ip_dns_rebinding_mixed_answers_and_shorthand_obfuscations_blocked() {
    let mut spec = base_spec();
    spec.allow = vec![
        "target.test".to_string(),
        "127.0.0.1".to_string(),
        "::1".to_string(),
    ];
    let pol = NetworkPolicy::from_manifest_spec(&spec).unwrap();

    // Shorthand numeric IP obfuscations & trailing dots rejected before DNS.
    for bad in ["target.test.", "127.1", "2130706433", "0x7f000001"] {
        assert_eq!(
            pol.check_host(NetworkOp::Http, bad, Some(443))
                .unwrap_err()
                .code,
            "R024",
            "{}",
            bad
        );
    }

    // Restricted DNS answers rejected (loopback, RFC1918, metadata, ULA, multicast, unspecified, v4-mapped, mixed).
    let restricted_ips = [
        "127.0.0.1",
        "10.1.2.3",
        "172.16.0.5",
        "192.168.1.10",
        "169.254.169.254",
        "0.0.0.0",
        "224.0.0.1",
        "::1",
        "fc00::1",
        "fe80::1",
        "::ffff:127.0.0.1",
        "::ffff:169.254.169.254",
    ];
    for ip in restricted_ips {
        let lookup = move |_h: &str, p: u16| Ok(vec![SocketAddr::new(ip.parse().unwrap(), p)]);
        let err = pol
            .resolve_and_validate_with_lookup(NetworkOp::Http, "target.test", 443, &lookup)
            .unwrap_err();
        assert_eq!(err.code, "R024", "expected R024 for {}", ip);
    }

    let mixed_lookup = |_h: &str, p: u16| {
        Ok(vec![
            SocketAddr::new("93.184.216.34".parse().unwrap(), p),
            SocketAddr::new("127.0.0.1".parse().unwrap(), p),
        ])
    };
    assert_eq!(
        pol.resolve_and_validate_with_lookup(NetworkOp::Http, "target.test", 443, &mixed_lookup)
            .unwrap_err()
            .code,
        "R024"
    );

    // Public IP allowed and DNS pinning calls lookup exactly once.
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let rebind_lookup = move |_h: &str, p: u16| -> io::Result<Vec<SocketAddr>> {
        let n = c.fetch_add(1, Ordering::SeqCst);
        let ip = if n == 0 { "93.184.216.34" } else { "127.0.0.1" };
        Ok(vec![SocketAddr::new(ip.parse().unwrap(), p)])
    };
    let addrs = pol
        .resolve_and_validate_with_lookup(NetworkOp::Http, "target.test", 443, &rebind_lookup)
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(addrs[0].ip().to_string(), "93.184.216.34");
}

#[test]
fn wildcard_strict_label_boundary_matching() {
    let mut spec = base_spec();
    spec.allow = vec!["*.example.com:443".to_string()];
    assert_eq!(
        NetworkPolicy::from_manifest_spec(&spec).unwrap_err().code,
        "R024"
    );

    spec.allow_wildcards = true;
    let pol = NetworkPolicy::from_manifest_spec(&spec).unwrap();
    pol.check_host(NetworkOp::Http, "api.example.com", Some(443))
        .unwrap();
    pol.check_host(NetworkOp::Http, "v2.api.example.com", Some(443))
        .unwrap();

    for rejected in ["example.com", "evil-example.com", "example.com.evil.test"] {
        assert_eq!(
            pol.check_host(NetworkOp::Http, rejected, Some(443))
                .unwrap_err()
                .code,
            "R024",
            "wildcard must not match {}",
            rejected
        );
    }
}

#[test]
fn redirects_disabled_by_default_and_revalidated_per_hop_when_enabled() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut buf = [0u8; 1024];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let resp = if req.starts_with("GET /ok ") {
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_string()
            } else if req.starts_with("GET /redir-ok ") {
                "HTTP/1.1 302 Found\r\nLocation: /ok\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
            } else if req.starts_with("GET /redir-bad-host ") {
                format!("HTTP/1.1 302 Found\r\nLocation: http://evil.test:{}/ok\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", port)
            } else if req.starts_with("GET /redir-metadata ") {
                "HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
            } else if req.starts_with("GET /loop ") {
                "HTTP/1.1 302 Found\r\nLocation: /loop\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
            } else {
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_string()
            };
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    // Redirect disabled by default (allow_redirects = false).
    let mut spec = base_spec();
    spec.allow = vec![format!("127.0.0.1:{}", port)];
    spec.allow_private = true;
    let no_redir = NetworkPolicy::from_manifest_spec(&spec).unwrap();
    let err =
        get_with_policy(&format!("http://127.0.0.1:{}/redir-ok", port), &no_redir).unwrap_err();
    assert_eq!(err.code, "R024");

    // Redirect enabled: safe origin redirect works; disallowed host, metadata IP, and loop fail.
    spec.allow_redirects = true;
    let with_redir = NetworkPolicy::from_manifest_spec(&spec).unwrap();
    assert_eq!(
        get_with_policy(&format!("http://127.0.0.1:{}/redir-ok", port), &with_redir).unwrap(),
        "ok"
    );
    assert_eq!(
        get_with_policy(
            &format!("http://127.0.0.1:{}/redir-bad-host", port),
            &with_redir
        )
        .unwrap_err()
        .code,
        "R024"
    );
    assert_eq!(
        get_with_policy(
            &format!("http://127.0.0.1:{}/redir-metadata", port),
            &with_redir
        )
        .unwrap_err()
        .code,
        "R024"
    );
    assert_eq!(
        get_with_policy(&format!("http://127.0.0.1:{}/loop", port), &with_redir)
            .unwrap_err()
            .code,
        "R025"
    );

    // Redirect to a private IP (127.0.0.1) is blocked when allow_private = false even under allow = ["*"].
    let mut pub_spec = base_spec();
    pub_spec.allow = vec!["*".to_string()];
    pub_spec.allow_wildcards = true;
    pub_spec.allow_redirects = true;
    pub_spec.allow_private = false;
    let pub_pol = NetworkPolicy::from_manifest_spec(&pub_spec).unwrap();
    assert_eq!(
        pub_pol
            .check_host(NetworkOp::Http, "127.0.0.1", Some(port))
            .unwrap_err()
            .code,
        "R024"
    );
    assert_eq!(
        pub_pol
            .check_host(NetworkOp::Http, "169.254.169.254", Some(80))
            .unwrap_err()
            .code,
        "R024"
    );
    // Hop-by-hop mock lookup validates rebinding / redirect safety.
    let hop_lookup = |_h: &str, p: u16| Ok(vec![SocketAddr::new("127.0.0.1".parse().unwrap(), p)]);
    assert_eq!(
        request_with_roots_and_lookup_for_test(
            "GET",
            &format!("http://public.test:{}/ok", port),
            None,
            None,
            1000,
            default_root_store(),
            &hop_lookup,
            &pub_pol,
        )
        .unwrap_err()
        .code,
        "R024"
    );

    // HTTPS -> HTTP downgrade rejected even when allow_redirects = true.
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let cert_der = CertificateDer::from(certified.cert.der().to_vec());
    let key_der =
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(certified.key_pair.serialize_der()));
    let mut test_roots = RootCertStore::empty();
    test_roots.add(cert_der.clone()).unwrap();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let tls_cfg = Arc::new(
        ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert_der], key_der)
            .unwrap(),
    );
    let tls_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let tls_port = tls_listener.local_addr().unwrap().port();
    thread::spawn(move || {
        if let Ok((tcp, _)) = tls_listener.accept() {
            if let Ok(conn) = ServerConnection::new(tls_cfg) {
                let mut tls = StreamOwned::new(conn, tcp);
                let mut b = [0u8; 512];
                let _ = tls.read(&mut b);
                let _ = tls.write_all(b"HTTP/1.1 302 Found\r\nLocation: http://localhost/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                let _ = tls.flush();
            }
        }
    });
    let mut tls_spec = base_spec();
    tls_spec.allow = vec![format!("localhost:{}", tls_port), "localhost".to_string()];
    tls_spec.allow_private = true;
    tls_spec.allow_redirects = true;
    let tls_pol = NetworkPolicy::from_manifest_spec(&tls_spec).unwrap();
    let down = request_with_roots_and_policy(
        "GET",
        &format!("https://localhost:{}/downgrade", tls_port),
        None,
        None,
        3000,
        test_roots,
        &tls_pol,
    )
    .unwrap_err();
    assert_eq!(down.code, "R025");
    assert!(down.message.contains("downgrade"));

    // Verify TCP/UDP/Resolve enforcement through net_*_with_policy helpers.
    let tcp_l = TcpListener::bind("127.0.0.1:0").unwrap();
    let tcp_p = tcp_l.local_addr().unwrap().port();
    thread::spawn(move || {
        if let Ok((mut s, _)) = tcp_l.accept() {
            let mut msg = String::new();
            let _ = s.read_to_string(&mut msg);
            let _ = s.write_all(b"pong");
        }
    });
    let udp_s = UdpSocket::bind("127.0.0.1:0").unwrap();
    let udp_p = udp_s.local_addr().unwrap().port();
    thread::spawn(move || {
        let mut b = [0u8; 64];
        if let Ok((_, peer)) = udp_s.recv_from(&mut b) {
            let _ = udp_s.send_to(b"upong", peer);
        }
    });
    let mut net_spec = base_spec();
    net_spec.allow = vec![
        format!("127.0.0.1:{}", tcp_p),
        format!("127.0.0.1:{}", udp_p),
        "localhost".to_string(),
    ];
    net_spec.allow_private = true;
    net_spec.allow_tcp = false;
    net_spec.allow_udp = false;
    let no_sock = NetworkPolicy::from_manifest_spec(&net_spec).unwrap();
    assert_eq!(
        tcp_send_with_policy("127.0.0.1", tcp_p as i32, "ping", 1000, &no_sock)
            .unwrap_err()
            .code,
        "R024"
    );
    assert_eq!(
        udp_send_with_policy("127.0.0.1", udp_p as i32, "ping", 1000, &no_sock)
            .unwrap_err()
            .code,
        "R024"
    );

    net_spec.allow_tcp = true;
    net_spec.allow_udp = true;
    let sock_ok = NetworkPolicy::from_manifest_spec(&net_spec).unwrap();
    assert_eq!(
        tcp_send_with_policy("127.0.0.1", tcp_p as i32, "ping", 1000, &sock_ok).unwrap(),
        "pong"
    );
    assert_eq!(
        udp_send_with_policy("127.0.0.1", udp_p as i32, "ping", 1000, &sock_ok).unwrap(),
        "upong"
    );
    assert!(!resolve_host_with_policy("localhost", &sock_ok)
        .unwrap()
        .is_empty());

    // Unused helper import check
    let _ = default_root_store();
    let _ = request_with_roots_and_lookup_for_test;
}

#[test]
fn env_intersection_narrows_never_widens_and_wire_roundtrip_fails_closed() {
    let mut spec = base_spec();
    spec.allow = vec![
        "a.example.com:443".to_string(),
        "b.example.com:443".to_string(),
    ];
    spec.allow_private = true;
    let manifest_pol = NetworkPolicy::from_manifest_spec(&spec).unwrap();

    // VEYXON_NET_ALLOW cannot widen manifest to c.example.com, and narrows to only a.example.com.
    with_env(
        &[(ALLOW_ENV, "a.example.com:443,c.example.com:443")],
        || {
            let eff = manifest_pol.intersect_env().unwrap();
            eff.check_host(NetworkOp::Http, "a.example.com", Some(443))
                .unwrap();
            assert_eq!(
                eff.check_host(NetworkOp::Http, "b.example.com", Some(443))
                    .unwrap_err()
                    .code,
                "R024"
            );
            assert_eq!(
                eff.check_host(NetworkOp::Http, "c.example.com", Some(443))
                    .unwrap_err()
                    .code,
                "R024"
            );
        },
    );

    // VEYXON_NET_DENY + VEYXON_NET_BLOCK_PRIVATE narrow manifest; VEYXON_NET_POLICY=deny disables all.
    with_env(
        &[(DENY_ENV, "b.example.com"), (BLOCK_PRIVATE_ENV, "1")],
        || {
            let eff = manifest_pol.intersect_env().unwrap();
            assert!(!eff.allow_private());
            assert_eq!(
                eff.check_host(NetworkOp::Http, "b.example.com", Some(443))
                    .unwrap_err()
                    .code,
                "R024"
            );
        },
    );
    with_env(&[(POLICY_ENV, "deny")], || {
        let eff = manifest_pol.intersect_env().unwrap();
        assert_eq!(
            eff.check_host(NetworkOp::Http, "a.example.com", Some(443))
                .unwrap_err()
                .code,
            "R024"
        );
    });

    // Wire round-trip preserves exact policy; corrupt wire fails closed.
    let wire = manifest_pol.encode_wire();
    let decoded = NetworkPolicy::decode_wire(&wire).unwrap();
    assert_eq!(manifest_pol, decoded);
    assert_eq!(
        NetworkPolicy::decode_wire("CORRUPT").unwrap_err().code,
        "R024"
    );
    assert_eq!(NetworkPolicy::decode_wire("").unwrap_err().code, "R024");
}
