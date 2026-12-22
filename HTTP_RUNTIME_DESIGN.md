# VEYXON HTTP/HTTPS Client Design (M9.2 Hardened)

**Status:** Implemented prototype (Milestone 8.10; security hardened in Milestone 9.2)
**Shared Core:** `crates/veyxon-net-crypto` (`http.rs`, backed by `ureq 2.12` + `rustls 0.23` + `ring` + `webpki-roots`)

---

## 1. API (`use http`)

| Function | Signature | Behavior |
| --- | --- | --- |
| `http.get` | `(url: String) -> String` | HTTP/HTTPS GET (10s default timeout), returns UTF-8 body |
| `http.get_status` | `(url: String) -> i32` | HTTP/HTTPS GET, returns status code |
| `http.get_with_timeout` | `(url: String, timeout_ms: i32) -> String` | HTTP/HTTPS GET with explicit timeout (`1..=120000` ms) |
| `http.post` | `(url: String, body: String, content_type: String) -> String` | HTTP/HTTPS POST with `Content-Type` header, returns UTF-8 body |
| `http.post_status` | `(url: String, body: String, content_type: String) -> i32` | HTTP/HTTPS POST, returns status code |

> **Deferred (`OPEN`):** Structured `HttpResponse` objects with arbitrary response header maps await VEYXON record/struct types or `Result<T, E>` (`Q-005` / `Q-006`).

---

## 2. TLS & Security Guarantees

- **TLS 1.2 & TLS 1.3:** Provided by `rustls` (`ring` crypto provider) with `webpki-roots` root certificates.
- **Strict Verification:** Certificate chain and hostname verification are always enabled and cannot be disabled. The original URL hostname is preserved for SNI and certificate verification even when connections are pinned to pre-validated IP addresses.
- **Single-Resolution DNS Pinning:** Each URL and redirect hop resolves DNS once through `policy::resolve_and_validate*`, validates the complete address set (including mixed public/private answers when `VEYXON_NET_BLOCK_PRIVATE=1`), and builds a per-hop `ureq` agent whose custom resolver returns only those validated addresses with the requested port. A second lookup is rejected, and any resolver failure fails the request instead of falling back to the system resolver.
- **No Downgrade:** HTTPS URLs never fall back to plaintext HTTP, and `301`/`302`/`303`/`307`/`308` redirects from `https://` to `http://` are rejected (`R025`).
- **Redirect Re-validation:** Every redirect hop (max 5) re-parses scheme/host/port, re-runs allow/deny policy, independently resolves DNS, validates all addresses, and pins a fresh connection. A redirect to a restricted IP or a hostname not allowed by policy is rejected before connection.
- **Bounds:** Only `http://` and `https://` schemes are accepted; ports must be `1..=65535`; response bodies are capped at **4 MiB**; request/read/write timeouts are preserved.
- **Proxy note:** A configured proxy netloc does not match the pinned target host and is refused by the pinned resolver (fail-closed; no unvalidated proxy fallback).
