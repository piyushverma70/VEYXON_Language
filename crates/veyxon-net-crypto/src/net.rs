use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream, UdpSocket};
use std::time::Duration;

use crate::error::NetCryptoError;
use crate::policy::{
    resolve_and_validate, resolve_host_ips, validate_port, validate_timeout_ms, NetworkOp,
    NetworkPolicy,
};

pub const MAX_TCP_READ_BYTES: usize = 1024 * 1024;
pub const MAX_UDP_PACKET_BYTES: usize = 64 * 1024;

/// Resolve DNS with port-independent host policy checking (`net.resolve`).
pub fn resolve_host(host: &str) -> Result<Vec<String>, NetCryptoError> {
    let ips = resolve_host_ips(host)?;
    Ok(ips.into_iter().map(|ip| ip.to_string()).collect())
}

/// Resolve DNS under an explicit immutable `NetworkPolicy`.
pub fn resolve_host_with_policy(
    host: &str,
    policy: &NetworkPolicy,
) -> Result<Vec<String>, NetCryptoError> {
    let ips = policy.resolve_host_ips(host)?;
    Ok(ips.into_iter().map(|ip| ip.to_string()).collect())
}

pub fn tcp_send(
    host: &str,
    port: i32,
    payload: &str,
    timeout_ms: i32,
) -> Result<String, NetCryptoError> {
    tcp_send_impl(host, port, payload, timeout_ms, None)
}

pub fn tcp_send_with_policy(
    host: &str,
    port: i32,
    payload: &str,
    timeout_ms: i32,
    policy: &NetworkPolicy,
) -> Result<String, NetCryptoError> {
    tcp_send_impl(host, port, payload, timeout_ms, Some(policy))
}

fn tcp_send_impl(
    host: &str,
    port: i32,
    payload: &str,
    timeout_ms: i32,
    policy: Option<&NetworkPolicy>,
) -> Result<String, NetCryptoError> {
    let port = validate_port(port, "net.tcp_send")?;
    let timeout = Duration::from_millis(validate_timeout_ms(timeout_ms, "net.tcp_send")?);
    if payload.len() > MAX_TCP_READ_BYTES {
        return Err(NetCryptoError::new(
            "R025",
            format!(
                "TCP payload size ({} bytes) exceeds {} byte limit.",
                payload.len(),
                MAX_TCP_READ_BYTES
            ),
            "Keep TCP payloads under 1 MiB.",
        ));
    }

    let addrs = match policy {
        Some(p) => p.resolve_and_validate(NetworkOp::Tcp, host, port)?,
        None => resolve_and_validate(host, port)?,
    };
    let mut last_err = None;
    let mut stream_opt = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(s) => {
                stream_opt = Some(s);
                break;
            }
            Err(e) => last_err = Some(e),
        }
    }

    let mut stream = stream_opt.ok_or_else(|| {
        NetCryptoError::new(
            "R025",
            format!(
                "TCP connection to '{}:{}' failed: {}",
                host,
                port,
                last_err
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "no reachable address".to_string())
            ),
            "Verify the target host/port is listening and reachable.",
        )
    })?;

    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    stream.write_all(payload.as_bytes()).map_err(|e| {
        NetCryptoError::new(
            "R025",
            format!("TCP write failed: {}", e),
            "Check connection stability and timeout.",
        )
    })?;
    let _ = stream.shutdown(Shutdown::Write);

    let mut buf = Vec::new();
    let mut limited = (&mut stream).take((MAX_TCP_READ_BYTES + 1) as u64);
    limited.read_to_end(&mut buf).map_err(|e| {
        NetCryptoError::new(
            "R025",
            format!("TCP read failed: {}", e),
            "Check that the server closed its write stream or responded within timeout_ms.",
        )
    })?;

    if buf.len() > MAX_TCP_READ_BYTES {
        return Err(NetCryptoError::new(
            "R025",
            format!("TCP response exceeded {} byte limit.", MAX_TCP_READ_BYTES),
            "Keep TCP responses under 1 MiB.",
        ));
    }

    String::from_utf8(buf).map_err(|_| {
        NetCryptoError::new(
            "R025",
            "TCP response contains invalid UTF-8 bytes.",
            "Ensure the peer returns valid UTF-8 text.",
        )
    })
}

pub fn udp_send(
    host: &str,
    port: i32,
    payload: &str,
    timeout_ms: i32,
) -> Result<String, NetCryptoError> {
    udp_send_impl(host, port, payload, timeout_ms, None)
}

pub fn udp_send_with_policy(
    host: &str,
    port: i32,
    payload: &str,
    timeout_ms: i32,
    policy: &NetworkPolicy,
) -> Result<String, NetCryptoError> {
    udp_send_impl(host, port, payload, timeout_ms, Some(policy))
}

fn udp_send_impl(
    host: &str,
    port: i32,
    payload: &str,
    timeout_ms: i32,
    policy: Option<&NetworkPolicy>,
) -> Result<String, NetCryptoError> {
    let port = validate_port(port, "net.udp_send")?;
    let timeout = Duration::from_millis(validate_timeout_ms(timeout_ms, "net.udp_send")?);
    if payload.len() > MAX_UDP_PACKET_BYTES {
        return Err(NetCryptoError::new(
            "R025",
            format!(
                "UDP payload size ({} bytes) exceeds {} byte limit.",
                payload.len(),
                MAX_UDP_PACKET_BYTES
            ),
            "Keep UDP datagrams under 64 KiB.",
        ));
    }

    let addrs = match policy {
        Some(p) => p.resolve_and_validate(NetworkOp::Udp, host, port)?,
        None => resolve_and_validate(host, port)?,
    };
    let target = addrs[0];
    let bind_addr = if target.is_ipv6() {
        "[::]:0"
    } else {
        "0.0.0.0:0"
    };

    let socket = UdpSocket::bind(bind_addr).map_err(|e| {
        NetCryptoError::new(
            "R025",
            format!("Failed to bind local UDP socket: {}", e),
            "Check OS socket permissions.",
        )
    })?;
    let _ = socket.set_read_timeout(Some(timeout));
    let _ = socket.set_write_timeout(Some(timeout));

    socket.send_to(payload.as_bytes(), target).map_err(|e| {
        NetCryptoError::new(
            "R025",
            format!("UDP send to '{}' failed: {}", target, e),
            "Verify the destination address and port.",
        )
    })?;

    let mut buf = vec![0u8; MAX_UDP_PACKET_BYTES];
    let (n, _) = socket.recv_from(&mut buf).map_err(|e| {
        NetCryptoError::new(
            "R025",
            format!("UDP receive failed: {}", e),
            "Verify the UDP peer responds within timeout_ms.",
        )
    })?;
    buf.truncate(n);

    String::from_utf8(buf).map_err(|_| {
        NetCryptoError::new(
            "R025",
            "UDP response contains invalid UTF-8 bytes.",
            "Ensure the peer returns valid UTF-8 text.",
        )
    })
}
