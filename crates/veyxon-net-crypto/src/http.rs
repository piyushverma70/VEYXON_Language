use std::io::Read;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use rustls::{ClientConfig, RootCertStore};
use ureq::AgentBuilder;

use crate::error::NetCryptoError;
use crate::policy::{
    resolve_and_validate, resolve_and_validate_with_lookup, validate_timeout_ms, NetworkOp,
    NetworkPolicy,
};

pub const DEFAULT_HTTP_TIMEOUT_MS: i32 = 10_000;
pub const MAX_HTTP_BODY_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_HTTP_REDIRECTS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: i32,
    pub body: String,
}

pub fn default_root_store() -> RootCertStore {
    let mut store = RootCertStore::empty();
    store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    store
}

pub fn get(url: &str) -> Result<String, NetCryptoError> {
    Ok(request_with_roots(
        "GET",
        url,
        None,
        None,
        DEFAULT_HTTP_TIMEOUT_MS,
        default_root_store(),
    )?
    .body)
}

pub fn get_status(url: &str) -> Result<i32, NetCryptoError> {
    Ok(request_with_roots(
        "GET",
        url,
        None,
        None,
        DEFAULT_HTTP_TIMEOUT_MS,
        default_root_store(),
    )?
    .status)
}

pub fn get_with_timeout(url: &str, timeout_ms: i32) -> Result<String, NetCryptoError> {
    Ok(request_with_roots("GET", url, None, None, timeout_ms, default_root_store())?.body)
}

pub fn post(url: &str, body: &str, content_type: &str) -> Result<String, NetCryptoError> {
    Ok(request_with_roots(
        "POST",
        url,
        Some(body),
        Some(content_type),
        DEFAULT_HTTP_TIMEOUT_MS,
        default_root_store(),
    )?
    .body)
}

pub fn post_status(url: &str, body: &str, content_type: &str) -> Result<i32, NetCryptoError> {
    Ok(request_with_roots(
        "POST",
        url,
        Some(body),
        Some(content_type),
        DEFAULT_HTTP_TIMEOUT_MS,
        default_root_store(),
    )?
    .status)
}

pub fn get_with_policy(url: &str, policy: &NetworkPolicy) -> Result<String, NetCryptoError> {
    Ok(request_with_roots_and_policy(
        "GET",
        url,
        None,
        None,
        DEFAULT_HTTP_TIMEOUT_MS,
        default_root_store(),
        policy,
    )?
    .body)
}

pub fn get_status_with_policy(url: &str, policy: &NetworkPolicy) -> Result<i32, NetCryptoError> {
    Ok(request_with_roots_and_policy(
        "GET",
        url,
        None,
        None,
        DEFAULT_HTTP_TIMEOUT_MS,
        default_root_store(),
        policy,
    )?
    .status)
}

pub fn get_with_timeout_with_policy(
    url: &str,
    timeout_ms: i32,
    policy: &NetworkPolicy,
) -> Result<String, NetCryptoError> {
    Ok(request_with_roots_and_policy(
        "GET",
        url,
        None,
        None,
        timeout_ms,
        default_root_store(),
        policy,
    )?
    .body)
}

pub fn post_with_policy(
    url: &str,
    body: &str,
    content_type: &str,
    policy: &NetworkPolicy,
) -> Result<String, NetCryptoError> {
    Ok(request_with_roots_and_policy(
        "POST",
        url,
        Some(body),
        Some(content_type),
        DEFAULT_HTTP_TIMEOUT_MS,
        default_root_store(),
        policy,
    )?
    .body)
}

pub fn post_status_with_policy(
    url: &str,
    body: &str,
    content_type: &str,
    policy: &NetworkPolicy,
) -> Result<i32, NetCryptoError> {
    Ok(request_with_roots_and_policy(
        "POST",
        url,
        Some(body),
        Some(content_type),
        DEFAULT_HTTP_TIMEOUT_MS,
        default_root_store(),
        policy,
    )?
    .status)
}

/// POST JSON with extra headers (for example `Authorization: Bearer ...`
/// for AI providers). Header names/values are validated; the
/// Authorization header is dropped if a redirect changes host, so a
/// key can never leak to a different server.
pub fn post_json_with_headers_policy(
    url: &str,
    body: &str,
    headers: &[(&str, &str)],
    timeout_ms: i32,
    policy: &NetworkPolicy,
) -> Result<HttpResponse, NetCryptoError> {
    for (name, value) in headers {
        let name_ok =
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        let value_ok = !value.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0);
        if !name_ok || !value_ok {
            return Err(NetCryptoError::new(
                "R025",
                format!("Invalid HTTP header '{}'.", name),
                "Header names use letters, digits and '-'; values must not contain line breaks.",
            ));
        }
    }
    request_with_roots_impl(
        "POST",
        url,
        Some(body),
        Some("application/json"),
        timeout_ms,
        default_root_store(),
        None,
        Some(policy),
        headers,
    )
}

fn netloc_matches_expected(netloc: &str, host: &str, port: u16) -> bool {
    let stripped = host.trim_start_matches('[').trim_end_matches(']');
    netloc.eq_ignore_ascii_case(&format!("{}:{}", host, port))
        || netloc.eq_ignore_ascii_case(&format!("[{}]:{}", stripped, port))
        || netloc.eq_ignore_ascii_case(&format!("{}:{}", stripped, port))
}

fn build_pinned_agent(
    timeout: Duration,
    tls_config: Arc<ClientConfig>,
    host: &str,
    port: u16,
    validated_addrs: Vec<SocketAddr>,
) -> ureq::Agent {
    let pinned: Arc<Vec<SocketAddr>> = Arc::new(
        validated_addrs
            .into_iter()
            .map(|a| SocketAddr::new(a.ip(), port))
            .collect(),
    );
    let expected_host = host.to_string();
    AgentBuilder::new()
        .timeout_connect(timeout)
        .timeout_read(timeout)
        .timeout_write(timeout)
        .redirects(0)
        .resolver(move |netloc: &str| {
            if !netloc_matches_expected(netloc, &expected_host, port) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!(
                        "Policy-pinned HTTP resolver refused an unexpected DNS lookup for '{}'.",
                        netloc
                    ),
                ));
            }
            Ok(pinned
                .iter()
                .map(|a| SocketAddr::new(a.ip(), port))
                .collect())
        })
        .tls_config(tls_config)
        .build()
}

/// Execute a synchronous HTTP/HTTPS request with explicit root certificates,
/// strict TLS verification, bounded response size, and policy-checked redirects.
///
/// Each hop resolves DNS exactly once, validates the complete address set, and
/// pins the connection to those addresses through a custom ureq resolver. The
/// original URL hostname is kept for the HTTP Host header and TLS SNI/certificate
/// verification.
pub fn request_with_roots(
    method: &str,
    url: &str,
    body: Option<&str>,
    content_type: Option<&str>,
    timeout_ms: i32,
    roots: RootCertStore,
) -> Result<HttpResponse, NetCryptoError> {
    request_with_roots_impl(
        method,
        url,
        body,
        content_type,
        timeout_ms,
        roots,
        None,
        None,
        &[],
    )
}

pub fn request_with_roots_and_policy(
    method: &str,
    url: &str,
    body: Option<&str>,
    content_type: Option<&str>,
    timeout_ms: i32,
    roots: RootCertStore,
    policy: &NetworkPolicy,
) -> Result<HttpResponse, NetCryptoError> {
    request_with_roots_impl(
        method,
        url,
        body,
        content_type,
        timeout_ms,
        roots,
        None,
        Some(policy),
        &[],
    )
}

pub fn request_with_roots_and_lookup_for_test(
    method: &str,
    url: &str,
    body: Option<&str>,
    content_type: Option<&str>,
    timeout_ms: i32,
    roots: RootCertStore,
    lookup: &(dyn Fn(&str, u16) -> std::io::Result<Vec<SocketAddr>> + Send + Sync),
    policy: &NetworkPolicy,
) -> Result<HttpResponse, NetCryptoError> {
    request_with_roots_impl(
        method,
        url,
        body,
        content_type,
        timeout_ms,
        roots,
        Some(lookup),
        Some(policy),
        &[],
    )
}

#[allow(clippy::too_many_arguments)]
fn request_with_roots_impl(
    method: &str,
    url: &str,
    body: Option<&str>,
    content_type: Option<&str>,
    timeout_ms: i32,
    roots: RootCertStore,
    lookup: Option<&(dyn Fn(&str, u16) -> std::io::Result<Vec<SocketAddr>> + Send + Sync)>,
    policy: Option<&NetworkPolicy>,
    headers: &[(&str, &str)],
) -> Result<HttpResponse, NetCryptoError> {
    if let Some(pol) = policy {
        pol.check_operation(NetworkOp::Http)?;
    }
    let timeout = Duration::from_millis(validate_timeout_ms(timeout_ms, "http")?);
    let tls_config = Arc::new(
        ClientConfig::builder_with_provider(tls_crypto_provider())
            .with_safe_default_protocol_versions()
            .map_err(|e| {
                NetCryptoError::new(
                    "R025",
                    format!("Failed to configure TLS versions: {}", e),
                    "Check the configured rustls crypto provider.",
                )
            })?
            .with_root_certificates(roots)
            .with_no_client_auth(),
    );

    let mut current_url = url.trim().to_string();
    let mut current_method = method.to_string();
    let mut current_body = body.map(str::to_string);
    let mut was_https = current_url.to_ascii_lowercase().starts_with("https://");
    let first_host = parse_and_validate_url(&current_url)?.1;

    for hop in 0..=MAX_HTTP_REDIRECTS {
        let (is_https, host, port) = parse_and_validate_url(&current_url)?;
        if was_https && !is_https {
            return Err(NetCryptoError::new(
                "R025",
                format!(
                    "Refusing insecure HTTPS-to-HTTP redirect downgrade to '{}'.",
                    current_url
                ),
                "HTTPS URLs must not redirect to plaintext HTTP.",
            ));
        }
        was_https |= is_https;

        let validated_addrs = match (policy, lookup) {
            (Some(pol), Some(l)) => {
                pol.resolve_and_validate_with_lookup(NetworkOp::Http, &host, port, l)?
            }
            (Some(pol), None) => pol.resolve_and_validate(NetworkOp::Http, &host, port)?,
            (None, Some(l)) => resolve_and_validate_with_lookup(&host, port, l)?,
            (None, None) => resolve_and_validate(&host, port)?,
        };
        let agent = build_pinned_agent(timeout, tls_config.clone(), &host, port, validated_addrs);

        let mut req = agent.request(&current_method, &current_url);
        for (name, value) in headers {
            if name.eq_ignore_ascii_case("authorization") && !host.eq_ignore_ascii_case(&first_host)
            {
                continue;
            }
            req = req.set(name, value);
        }
        if let Some(ct) = content_type {
            if !ct.trim().is_empty() && current_body.is_some() {
                req = req.set("Content-Type", ct);
            }
        }

        let resp_res = match current_body.as_deref() {
            Some(b) if current_method == "POST" => req.send_string(b),
            _ => req.call(),
        };

        let resp = match resp_res {
            Ok(r) => r,
            Err(ureq::Error::Status(_code, r)) => r,
            Err(ureq::Error::Transport(t)) => {
                return Err(NetCryptoError::new(
                    "R025",
                    format!("HTTP/TLS request to '{}' failed: {}", current_url, t),
                    "Check URL, TLS certificate validity, hostname, and timeout.",
                ));
            }
        };

        let status = resp.status() as i32;
        if (300..400).contains(&status) {
            if let Some(loc) = resp.header("location") {
                if let Some(pol) = policy {
                    if !pol.allow_redirects() {
                        return Err(NetCryptoError::new(
                            "R024",
                            format!(
                                "HTTP redirect to '{}' is denied by network policy (allow_redirects = false).",
                                loc
                            ),
                            "Set allow_redirects = true in [permissions.network] if redirects are intentionally required.",
                        ));
                    }
                }
                if hop >= MAX_HTTP_REDIRECTS {
                    return Err(NetCryptoError::new(
                        "R025",
                        format!(
                            "Exceeded maximum HTTP redirect limit ({}).",
                            MAX_HTTP_REDIRECTS
                        ),
                        "Check the target URL for redirect loops.",
                    ));
                }
                current_url = resolve_redirect_url(&current_url, loc)?;
                if status == 301 || status == 302 || status == 303 {
                    current_method = "GET".to_string();
                    current_body = None;
                }
                continue;
            }
        }

        let mut buf = Vec::new();
        let mut reader = resp.into_reader().take((MAX_HTTP_BODY_BYTES + 1) as u64);
        reader.read_to_end(&mut buf).map_err(|e| {
            NetCryptoError::new(
                "R025",
                format!("Failed to read HTTP response body: {}", e),
                "Verify the server completed the response within timeout_ms.",
            )
        })?;
        if buf.len() > MAX_HTTP_BODY_BYTES {
            return Err(NetCryptoError::new(
                "R025",
                format!("HTTP response exceeded {} byte limit.", MAX_HTTP_BODY_BYTES),
                "Keep HTTP response bodies under 4 MiB.",
            ));
        }
        let text = String::from_utf8(buf).map_err(|_| {
            NetCryptoError::new(
                "R025",
                "HTTP response body is not valid UTF-8.",
                "Ensure the endpoint returns UTF-8 text.",
            )
        })?;

        return Ok(HttpResponse { status, body: text });
    }

    Err(NetCryptoError::new(
        "R025",
        "HTTP redirect resolution failed.",
        "Check target URL.",
    ))
}

fn tls_crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    #[cfg(target_os = "wasi")]
    {
        // AWS-LC's C build needs a WASI C sysroot not provided by the current
        // WASI workflow, so retain Ring for this target.
        Arc::new(rustls::crypto::ring::default_provider())
    }
    #[cfg(not(target_os = "wasi"))]
    {
        Arc::new(rustls::crypto::aws_lc_rs::default_provider())
    }
}

fn parse_and_validate_url(url: &str) -> Result<(bool, String, u16), NetCryptoError> {
    let lower = url.to_ascii_lowercase();
    let (is_https, rest, default_port) = if lower.starts_with("https://") {
        (true, &url[8..], 443u16)
    } else if lower.starts_with("http://") {
        (false, &url[7..], 80u16)
    } else {
        return Err(NetCryptoError::new(
            "R025",
            format!("Unsupported URL scheme in '{}'.", url),
            "Only 'http://' and 'https://' URLs are supported.",
        ));
    };

    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err(NetCryptoError::new(
            "R025",
            format!("Invalid URL authority in '{}'.", url),
            "Provide a valid URL such as 'https://example.com/path'.",
        ));
    }

    let (host, port) = if authority.starts_with('[') {
        if let Some(end_bracket) = authority.find(']') {
            let h = &authority[..=end_bracket];
            let after = &authority[end_bracket + 1..];
            if let Some(p_str) = after.strip_prefix(':') {
                let p = p_str.parse::<u16>().map_err(|_| {
                    NetCryptoError::new(
                        "R025",
                        format!("Invalid port in URL '{}'.", url),
                        "Use a numeric port 1..=65535.",
                    )
                })?;
                if p == 0 {
                    return Err(NetCryptoError::new(
                        "R025",
                        format!("Invalid port in URL '{}'.", url),
                        "Use a numeric port 1..=65535.",
                    ));
                }
                (h.to_string(), p)
            } else if after.is_empty() {
                (h.to_string(), default_port)
            } else {
                return Err(NetCryptoError::new(
                    "R025",
                    format!("Malformed IPv6 host in URL '{}'.", url),
                    "Use '[IPv6]' followed by an optional port.",
                ));
            }
        } else {
            return Err(NetCryptoError::new(
                "R025",
                format!("Malformed IPv6 host in URL '{}'.", url),
                "Close the '[' bracket around IPv6 addresses.",
            ));
        }
    } else if let Some((h, p_str)) = authority.rsplit_once(':') {
        let p = p_str.parse::<u16>().map_err(|_| {
            NetCryptoError::new(
                "R025",
                format!("Invalid port in URL '{}'.", url),
                "Use a numeric port 1..=65535.",
            )
        })?;
        if p == 0 || h.is_empty() {
            return Err(NetCryptoError::new(
                "R025",
                format!("Invalid port in URL '{}'.", url),
                "Use a numeric port 1..=65535.",
            ));
        }
        (h.to_string(), p)
    } else {
        (authority.to_string(), default_port)
    };

    Ok((is_https, host, port))
}

fn resolve_redirect_url(base: &str, location: &str) -> Result<String, NetCryptoError> {
    let loc = location.trim();
    if loc.starts_with("//") {
        return Err(NetCryptoError::new(
            "R025",
            format!("Unsupported scheme-relative redirect Location '{}'.", loc),
            "Redirects must specify an explicit http:// or https:// URL, or an origin-relative '/path'.",
        ));
    }
    let lower = loc.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Ok(loc.to_string());
    }
    if loc.starts_with('/') {
        let scheme_end = base.find("://").ok_or_else(|| {
            NetCryptoError::new("R025", "Invalid base URL.", "Use http:// or https://.")
        })?;
        let after_scheme = &base[scheme_end + 3..];
        let origin_end = after_scheme
            .find(['/', '?', '#'])
            .map(|i| scheme_end + 3 + i)
            .unwrap_or(base.len());
        return Ok(format!("{}{}", &base[..origin_end], loc));
    }
    Err(NetCryptoError::new(
        "R025",
        format!("Unsupported redirect Location '{}'.", loc),
        "Redirects must target http://, https://, or an origin-relative '/' path.",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::TEST_ENV_LOCK;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    #[test]
    fn pinned_resolver_uses_one_validated_lookup_and_keeps_host_header() {
        let _env_guard = TEST_ENV_LOCK.lock().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]).into_owned();
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\npinned",
                )
                .unwrap();
            request
        });

        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let lookup: Arc<dyn Fn(&str, u16) -> std::io::Result<Vec<SocketAddr>> + Send + Sync> =
            Arc::new(move |_host: &str, p: u16| {
                let n = counter.fetch_add(1, Ordering::SeqCst);
                let ip = if n == 0 {
                    "127.0.0.1"
                } else {
                    // A second DNS answer would point elsewhere; the pinned
                    // connection must never perform that lookup.
                    "127.0.0.2"
                };
                Ok(vec![SocketAddr::new(ip.parse().unwrap(), p)])
            });

        let resp = request_with_roots_impl(
            "GET",
            &format!("http://rebind.test:{}/hello", port),
            None,
            None,
            3000,
            default_root_store(),
            Some(lookup.as_ref()),
            None,
            &[],
        )
        .unwrap();
        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, "pinned");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let request = server.join().unwrap();
        assert!(request.starts_with("GET /hello HTTP/1.1"));
        assert!(
            request
                .to_ascii_lowercase()
                .contains(&format!("host: rebind.test:{}", port)),
            "Host header lost original hostname: {}",
            request
        );
    }
}
