use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256, Sha512};
use subtle::ConstantTimeEq;

use crate::error::NetCryptoError;

pub const MAX_CRYPTO_INPUT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_RANDOM_BYTES: usize = 4096;

type HmacSha256 = Hmac<Sha256>;

fn check_input_size(data: &[u8], op: &str) -> Result<(), NetCryptoError> {
    if data.len() > MAX_CRYPTO_INPUT_BYTES {
        return Err(NetCryptoError::new(
            "R026",
            format!(
                "Input size ({} bytes) exceeds maximum {} bytes in '{}'.",
                data.len(),
                MAX_CRYPTO_INPUT_BYTES,
                op
            ),
            "Keep cryptographic input payloads under 16 MiB.",
        ));
    }
    Ok(())
}

pub fn sha256_hex(input: &str) -> Result<String, NetCryptoError> {
    check_input_size(input.as_bytes(), "crypto.sha256_hex")?;
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    Ok(hex_encode(&hasher.finalize()))
}

pub fn sha512_hex(input: &str) -> Result<String, NetCryptoError> {
    check_input_size(input.as_bytes(), "crypto.sha512_hex")?;
    let mut hasher = Sha512::new();
    hasher.update(input.as_bytes());
    Ok(hex_encode(&hasher.finalize()))
}

pub fn hmac_sha256_hex(key: &str, data: &str) -> Result<String, NetCryptoError> {
    check_input_size(key.as_bytes(), "crypto.hmac_sha256_hex")?;
    check_input_size(data.as_bytes(), "crypto.hmac_sha256_hex")?;
    let mut mac = HmacSha256::new_from_slice(key.as_bytes()).map_err(|e| {
        NetCryptoError::new(
            "R026",
            format!("Failed to initialize HMAC-SHA256: {}", e),
            "Provide a valid key string.",
        )
    })?;
    mac.update(data.as_bytes());
    Ok(hex_encode(&mac.finalize().into_bytes()))
}

pub fn random_hex(byte_count: i32) -> Result<String, NetCryptoError> {
    if byte_count <= 0 || (byte_count as usize) > MAX_RANDOM_BYTES {
        return Err(NetCryptoError::new(
            "R026",
            format!(
                "Invalid byte count {} for 'crypto.random_hex': must be 1..={}.",
                byte_count, MAX_RANDOM_BYTES
            ),
            "Request between 1 and 4096 random bytes.",
        ));
    }
    let mut buf = vec![0u8; byte_count as usize];
    getrandom::getrandom(&mut buf).map_err(|e| {
        NetCryptoError::new(
            "R026",
            format!("OS CSPRNG failure in 'crypto.random_hex': {}", e),
            "Ensure operating system entropy source is available.",
        )
    })?;
    Ok(hex_encode(&buf))
}

pub fn ed25519_verify(
    message: &str,
    sig_hex: &str,
    pubkey_hex: &str,
) -> Result<bool, NetCryptoError> {
    check_input_size(message.as_bytes(), "crypto.ed25519_verify")?;

    let pk_bytes = hex_decode(pubkey_hex).map_err(|e| {
        NetCryptoError::new(
            "R026",
            format!("Malformed Ed25519 public key hex: {}", e),
            "Provide a 64-character hex-encoded Ed25519 public key.",
        )
    })?;
    let pk_arr: [u8; 32] = pk_bytes.try_into().map_err(|_| {
        NetCryptoError::new(
            "R026",
            "Ed25519 public key must be exactly 32 bytes (64 hex chars).",
            "Provide a 32-byte Ed25519 public key.",
        )
    })?;
    let verifying_key = VerifyingKey::from_bytes(&pk_arr).map_err(|e| {
        NetCryptoError::new(
            "R026",
            format!("Invalid Ed25519 public key: {}", e),
            "Verify the public key bytes represent a valid Ed25519 point.",
        )
    })?;

    let sig_bytes = hex_decode(sig_hex).map_err(|e| {
        NetCryptoError::new(
            "R026",
            format!("Malformed Ed25519 signature hex: {}", e),
            "Provide a 128-character hex-encoded Ed25519 signature.",
        )
    })?;
    let sig_arr: [u8; 64] = sig_bytes.try_into().map_err(|_| {
        NetCryptoError::new(
            "R026",
            "Ed25519 signature must be exactly 64 bytes (128 hex chars).",
            "Provide a 64-byte Ed25519 signature.",
        )
    })?;
    let signature = Signature::from_bytes(&sig_arr);

    Ok(verifying_key
        .verify_strict(message.as_bytes(), &signature)
        .is_ok())
}

pub fn constant_time_eq(a: &str, b: &str) -> Result<bool, NetCryptoError> {
    check_input_size(a.as_bytes(), "crypto.constant_time_eq")?;
    check_input_size(b.as_bytes(), "crypto.constant_time_eq")?;
    if a.len() != b.len() {
        return Ok(false);
    }
    Ok(bool::from(a.as_bytes().ct_eq(b.as_bytes())))
}

pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn hex_decode(s: &str) -> Result<Vec<u8>, String> {
    let s = s.trim();
    if s.len() % 2 != 0 {
        return Err("odd hex string length".to_string());
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let bytes = s.as_bytes();
    for i in (0..bytes.len()).step_by(2) {
        let hi = from_hex_nibble(bytes[i])?;
        let lo = from_hex_nibble(bytes[i + 1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn from_hex_nibble(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(format!("invalid hex character '{}'", b as char)),
    }
}
