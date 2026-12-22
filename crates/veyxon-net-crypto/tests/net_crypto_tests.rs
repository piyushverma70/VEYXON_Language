use std::io::{Read, Write};
use std::net::{TcpListener, UdpSocket};
use std::sync::{Arc, Mutex};
use std::thread;

use ed25519_dalek::{Signer, SigningKey};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{RootCertStore, ServerConfig, ServerConnection, StreamOwned};
use veyxon_net_crypto::crypto::{
    constant_time_eq, ed25519_verify, hex_encode, hmac_sha256_hex, random_hex, sha256_hex,
    sha512_hex,
};
use veyxon_net_crypto::http::{get, get_status, post, request_with_roots, MAX_HTTP_BODY_BYTES};
use veyxon_net_crypto::net::{resolve_host, tcp_send, udp_send};

static ENV_LOCK: Mutex<()> = Mutex::new(());

#[cfg(not(target_os = "wasi"))]
fn test_tls_crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

#[cfg(target_os = "wasi")]
fn test_tls_crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

#[test]
fn crypto_known_vectors_ed25519_random_and_constant_time() {
    // NIST / RFC 4634 empty & "abc" SHA-256
    assert_eq!(
        sha256_hex("").unwrap(),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex("abc").unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    // NIST SHA-512 ("abc" & empty)
    assert_eq!(
        sha512_hex("").unwrap(),
        "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"
    );
    assert_eq!(
        sha512_hex("abc").unwrap(),
        "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
    );

    // RFC 4231 Test Case 2: key = "Jefe", data = "what do ya want for nothing?"
    assert_eq!(
        hmac_sha256_hex("Jefe", "what do ya want for nothing?").unwrap(),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );

    // Ed25519 verify: valid, invalid signature, wrong pubkey, malformed hex
    let sk = SigningKey::from_bytes(&[9u8; 32]);
    let pk_hex = hex_encode(&sk.verifying_key().to_bytes());
    let sig_hex = hex_encode(&sk.sign(b"veyxon-msg").to_bytes());
    assert!(ed25519_verify("veyxon-msg", &sig_hex, &pk_hex).unwrap());
    assert!(!ed25519_verify("tampered", &sig_hex, &pk_hex).unwrap());

    let other_sk = SigningKey::from_bytes(&[10u8; 32]);
    let other_pk_hex = hex_encode(&other_sk.verifying_key().to_bytes());
    assert!(!ed25519_verify("veyxon-msg", &sig_hex, &other_pk_hex).unwrap());

    assert_eq!(
        ed25519_verify("veyxon-msg", "zz", &pk_hex)
            .unwrap_err()
            .code,
        "R026"
    );
    assert_eq!(
        ed25519_verify("veyxon-msg", &sig_hex, "abcd")
            .unwrap_err()
            .code,
        "R026"
    );

    // CSPRNG random_hex length & invalid bounds
    let r1 = random_hex(32).unwrap();
    let r2 = random_hex(32).unwrap();
    assert_eq!(r1.len(), 64);
    assert_ne!(r1, r2);
    assert!(random_hex(0).is_err());
    assert!(random_hex(5000).is_err());

    // Constant-time equality
    assert!(constant_time_eq("secret-token", "secret-token").unwrap());
    assert!(!constant_time_eq("secret-token", "secret-tokem").unwrap());
    assert!(!constant_time_eq("short", "longer").unwrap());
}

#[test]
fn net_tcp_udp_loopback_resolve_and_policy_enforcement() {
    let _guard = ENV_LOCK.lock().unwrap();

    let ips = resolve_host("localhost").unwrap();
    assert!(!ips.is_empty());

    // TCP loopback echo server
    let tcp_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let tcp_port = tcp_listener.local_addr().unwrap().port();
    let tcp_handle = thread::spawn(move || {
        if let Ok((mut stream, _)) = tcp_listener.accept() {
            let mut buf = String::new();
            let _ = stream.read_to_string(&mut buf);
            let _ = stream.write_all(format!("echo:{}", buf).as_bytes());
        }
    });
    let resp = tcp_send("127.0.0.1", tcp_port as i32, "ping", 2000).unwrap();
    assert_eq!(resp, "echo:ping");
    tcp_handle.join().unwrap();

    // UDP loopback echo server
    let udp_srv = UdpSocket::bind("127.0.0.1:0").unwrap();
    let udp_port = udp_srv.local_addr().unwrap().port();
    let udp_handle = thread::spawn(move || {
        let mut buf = [0u8; 256];
        if let Ok((n, peer)) = udp_srv.recv_from(&mut buf) {
            let msg = String::from_utf8_lossy(&buf[..n]);
            let _ = udp_srv.send_to(format!("udp:{}", msg).as_bytes(), peer);
        }
    });
    let uresp = udp_send("127.0.0.1", udp_port as i32, "hello", 2000).unwrap();
    assert_eq!(uresp, "udp:hello");
    udp_handle.join().unwrap();

    // Policy deny test
    std::env::set_var("VEYXON_NET_POLICY", "deny");
    let err = tcp_send("127.0.0.1", tcp_port as i32, "x", 500).unwrap_err();
    assert_eq!(err.code, "R024");
    std::env::remove_var("VEYXON_NET_POLICY");

    // Invalid port
    assert_eq!(tcp_send("127.0.0.1", 0, "x", 500).unwrap_err().code, "R024");
}

#[test]
fn net_resolve_uses_port_independent_policy_and_rejects_malformed_config() {
    let _guard = ENV_LOCK.lock().unwrap();
    for var in [
        "VEYXON_NET_POLICY",
        "VEYXON_NET_ALLOW",
        "VEYXON_NET_DENY",
        "VEYXON_NET_BLOCK_PRIVATE",
    ] {
        std::env::remove_var(var);
    }

    // Port-specific allow rule cannot authorize port-independent DNS resolution.
    std::env::set_var("VEYXON_NET_ALLOW", "localhost:443");
    let err = resolve_host("localhost").unwrap_err();
    assert_eq!(err.code, "R024");
    assert!(err.hint.contains("host-only"));

    // Host-only allow rule permits DNS resolution and all ports.
    std::env::set_var("VEYXON_NET_ALLOW", "localhost");
    assert!(!resolve_host("localhost").unwrap().is_empty());

    // Port-specific deny rule does not block DNS resolution by itself.
    std::env::set_var("VEYXON_NET_ALLOW", "localhost");
    std::env::set_var("VEYXON_NET_DENY", "localhost:443");
    assert!(!resolve_host("localhost").unwrap().is_empty());

    // Deny always wins over allow, including DNS resolution.
    std::env::set_var("VEYXON_NET_DENY", "localhost");
    assert_eq!(resolve_host("localhost").unwrap_err().code, "R024");
    std::env::remove_var("VEYXON_NET_DENY");

    // Malformed policy configuration is rejected safely before DNS lookup.
    std::env::set_var("VEYXON_NET_ALLOW", "localhost:notaport");
    assert_eq!(resolve_host("localhost").unwrap_err().code, "R024");
    std::env::remove_var("VEYXON_NET_ALLOW");
    std::env::set_var("VEYXON_NET_POLICY", "bogus");
    assert_eq!(resolve_host("localhost").unwrap_err().code, "R024");
    std::env::remove_var("VEYXON_NET_POLICY");
    std::env::set_var("VEYXON_NET_BLOCK_PRIVATE", "maybe");
    assert_eq!(resolve_host("localhost").unwrap_err().code, "R024");
    std::env::remove_var("VEYXON_NET_BLOCK_PRIVATE");
}

#[test]
fn http_and_https_tls_verification_and_security_rejections() {
    let _guard = ENV_LOCK.lock().unwrap();

    // 1. Local HTTP GET / POST / redirect / status / oversized response
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let _srv = thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut buf = Vec::new();
            let mut tmp = [0u8; 1024];
            let hdr_end;
            loop {
                let n = stream.read(&mut tmp).unwrap_or(0);
                if n == 0 {
                    hdr_end = None;
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    hdr_end = Some(pos + 4);
                    break;
                }
            }
            let req_hdr = String::from_utf8_lossy(&buf[..hdr_end.unwrap_or(buf.len())]).to_string();
            if req_hdr.starts_with("POST /echo ") {
                let cl: usize = req_hdr
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            v.trim().parse().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                let start = hdr_end.unwrap_or(buf.len());
                while buf.len() < start + cl {
                    let n = stream.read(&mut tmp).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                let body = String::from_utf8_lossy(&buf[start..buf.len().min(start + cl)]);
                let resp = format!(
                    "HTTP/1.1 201 Created\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            } else if req_hdr.starts_with("GET /hello ") {
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nworld",
                );
            } else if req_hdr.starts_with("GET /redir ") {
                let _ = stream.write_all(b"HTTP/1.1 302 Found\r\nLocation: /hello\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            } else if req_hdr.starts_with("GET /redir-private ") {
                std::env::set_var("VEYXON_NET_BLOCK_PRIVATE", "1");
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{}/hello\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    port
                );
                let _ = stream.write_all(resp.as_bytes());
            } else if req_hdr.starts_with("GET /redir-host ") {
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{}/hello\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    port
                );
                let _ = stream.write_all(resp.as_bytes());
            } else if req_hdr.starts_with("GET /big ") {
                let big = "a".repeat(MAX_HTTP_BODY_BYTES + 128);
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    big.len()
                );
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.write_all(big.as_bytes());
            } else if req_hdr.starts_with("GET /not-found ") {
                let _ = stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 8\r\nConnection: close\r\n\r\nnot found",
                );
            } else if req_hdr.starts_with("POST /failure ") {
                let _ = stream.write_all(
                    b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 5\r\nConnection: close\r\n\r\nerror",
                );
            }
        }
    });

    let base = format!("http://127.0.0.1:{}", port);
    assert_eq!(get(&format!("{}/hello", base)).unwrap(), "world");
    assert_eq!(
        post(&format!("{}/echo", base), "payload", "text/plain").unwrap(),
        "payload"
    );
    assert_eq!(get_status(&format!("{}/redir", base)).unwrap(), 200);

    // Redirect target is independently resolved and validated: a redirect to a
    // restricted IP is rejected when VEYXON_NET_BLOCK_PRIVATE becomes active.
    let redir_private = get(&format!("http://localhost:{}/redir-private", port)).unwrap_err();
    std::env::remove_var("VEYXON_NET_BLOCK_PRIVATE");
    assert_eq!(redir_private.code, "R024");
    assert!(
        redir_private.message.contains("127.0.0.1"),
        "unexpected redirect restriction error: {}",
        redir_private.message
    );

    // Redirect to a different hostname must pass policy again.
    std::env::set_var("VEYXON_NET_ALLOW", format!("localhost:{}", port));
    let redir_host_err = get(&format!("http://localhost:{}/redir-host", port)).unwrap_err();
    std::env::remove_var("VEYXON_NET_ALLOW");
    assert_eq!(redir_host_err.code, "R024");
    assert!(redir_host_err.message.contains("VEYXON_NET_ALLOW"));
    std::env::set_var(
        "VEYXON_NET_ALLOW",
        format!("localhost:{},127.0.0.1:{}", port, port),
    );
    let redir_ok = get(&format!("http://localhost:{}/redir-host", port)).unwrap();
    std::env::remove_var("VEYXON_NET_ALLOW");
    assert_eq!(redir_ok, "world");

    assert_eq!(get(&format!("{}/big", base)).unwrap_err().code, "R025");
    assert_eq!(get_status(&format!("{}/not-found", base)).unwrap(), 404);
    assert_eq!(
        veyxon_net_crypto::http::post_status(&format!("{}/failure", base), "", "text/plain")
            .unwrap(),
        500
    );
    // Unsupported URL scheme
    assert_eq!(get("ftp://127.0.0.1/file").unwrap_err().code, "R025");

    // 2. HTTPS with test certificate: trusted root succeeds, untrusted fails, hostname mismatch fails, downgrade redirect rejected
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let cert_der = CertificateDer::from(certified.cert.der().to_vec());
    let key_der =
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(certified.key_pair.serialize_der()));

    let mut test_roots = RootCertStore::empty();
    test_roots.add(cert_der.clone()).unwrap();

    let tls_srv_cfg = Arc::new(
        ServerConfig::builder_with_provider(test_tls_crypto_provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert_der], key_der)
            .unwrap(),
    );

    let tls_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let tls_port = tls_listener.local_addr().unwrap().port();
    let tls_handle = thread::spawn(move || {
        for _ in 0..4 {
            if let Ok((tcp, _)) = tls_listener.accept() {
                let cfg = tls_srv_cfg.clone();
                thread::spawn(move || {
                    if let Ok(conn) = ServerConnection::new(cfg) {
                        let mut tls = StreamOwned::new(conn, tcp);
                        let mut buf = [0u8; 1024];
                        let n = tls.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        if req.starts_with("GET /downgrade ") {
                            let _ = tls.write_all(b"HTTP/1.1 302 Found\r\nLocation: http://localhost/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        } else {
                            let _ = tls.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\ntls-ok");
                        }
                        let _ = tls.flush();
                    }
                });
            }
        }
    });

    // Trusted test root + matching hostname "localhost" -> succeeds
    let ok = request_with_roots(
        "GET",
        &format!("https://localhost:{}/ok", tls_port),
        None,
        None,
        3000,
        test_roots.clone(),
    )
    .unwrap();
    assert_eq!(ok.status, 200);
    assert_eq!(ok.body, "tls-ok");

    // Empty/default root store -> untrusted self-signed cert rejected
    assert_eq!(
        get(&format!("https://localhost:{}/ok", tls_port))
            .unwrap_err()
            .code,
        "R025"
    );

    // Hostname mismatch ("127.0.0.1" when cert is only for "localhost") -> rejected even with trusted root
    assert_eq!(
        request_with_roots(
            "GET",
            &format!("https://127.0.0.1:{}/ok", tls_port),
            None,
            None,
            3000,
            test_roots.clone(),
        )
        .unwrap_err()
        .code,
        "R025"
    );

    // HTTPS -> HTTP downgrade redirect -> rejected
    let down_err = request_with_roots(
        "GET",
        &format!("https://localhost:{}/downgrade", tls_port),
        None,
        None,
        3000,
        test_roots,
    )
    .unwrap_err();
    assert_eq!(down_err.code, "R025");
    assert!(down_err.message.contains("downgrade"));

    drop(tls_handle);
}
