use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::error::{PkgError, PkgResult};
use crate::manifest::DependencySpec;

/// Versioned canonical signing payload domain. The legacy `veyxon-pkg-v1`
/// digest-only format is intentionally not accepted.
pub const SIGNATURE_DOMAIN_PREFIX: &str = "veyxon-pkg-v2";

pub fn validate_sha256_hex(sha256_hex: &str) -> Result<(), String> {
    if sha256_hex.len() != 64 {
        return Err(format!(
            "SHA-256 must be exactly 64 lowercase hexadecimal characters, found {} characters",
            sha256_hex.len()
        ));
    }
    if !sha256_hex
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("SHA-256 must contain only lowercase hexadecimal characters".to_string());
    }
    Ok(())
}

pub fn sha256_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex_encode(&hasher.finalize())
}

pub fn sha256_file(path: &Path) -> PkgResult<String> {
    let mut file = File::open(path).map_err(|e| {
        PkgError::new(
            "PKG008",
            format!("Failed to open '{}' for hashing: {}", path.display(), e),
            "Check that the file exists and is readable.",
        )
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| {
            PkgError::new(
                "PKG008",
                format!("Failed to read '{}' for hashing: {}", path.display(), e),
                "Check filesystem permissions and disk health.",
            )
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_encode(&hasher.finalize()))
}

/// Deterministic SHA-256 over a local package directory's files (sorted relative paths).
/// Build/tool directories are excluded for developer path dependencies.
pub fn sha256_dir(root: &Path) -> PkgResult<String> {
    sha256_dir_internal(root, false)
}

/// Deterministic SHA-256 over every regular file in a directory tree.
/// Used for verifying extracted registry package cache entries.
pub fn sha256_dir_all(root: &Path) -> PkgResult<String> {
    let mut files = BTreeMap::new();
    collect_tree_metadata(root, root, &mut files)?;
    Ok(sha256_tree_metadata(&files))
}

pub type TreeDigestEntries = BTreeMap<String, (u64, [u8; 32])>;

pub fn sha256_tree_metadata(entries: &TreeDigestEntries) -> String {
    let mut hasher = Sha256::new();
    for (rel, (len, digest)) in entries {
        hasher.update(rel.as_bytes());
        hasher.update([0u8]);
        hasher.update(len.to_le_bytes());
        hasher.update(digest);
    }
    hex_encode(&hasher.finalize())
}

fn collect_tree_metadata(root: &Path, dir: &Path, out: &mut TreeDigestEntries) -> PkgResult<()> {
    for entry in fs::read_dir(dir).map_err(|e| {
        PkgError::new(
            "PKG008",
            format!("Failed to inspect package tree '{}': {e}", dir.display()),
            "Check cache permissions.",
        )
    })? {
        let entry = entry.map_err(|e| {
            PkgError::new(
                "PKG008",
                format!("Failed to inspect package tree: {e}"),
                "Check cache permissions.",
            )
        })?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|e| {
            PkgError::new(
                "PKG008",
                format!("Failed to inspect '{}': {e}", path.display()),
                "Check cache permissions.",
            )
        })?;
        if meta.file_type().is_symlink() {
            return Err(PkgError::new(
                "PKG011",
                format!(
                    "Symlink '{}' is not permitted inside a package.",
                    path.display()
                ),
                "Replace symlinks with regular files.",
            ));
        }
        if meta.is_dir() {
            collect_tree_metadata(root, &path, out)?;
        } else if meta.is_file() {
            let rel_path = path.strip_prefix(root).map_err(|_| {
                PkgError::new(
                    "PKG011",
                    "Package file escaped its root.",
                    "Keep files inside the package tree.",
                )
            })?;
            let mut parts = Vec::new();
            for component in rel_path.components() {
                let std::path::Component::Normal(part) = component else {
                    return Err(PkgError::new(
                        "PKG011",
                        "Package tree contains a non-normal path component.",
                        "Use normal relative paths.",
                    ));
                };
                parts.push(part.to_str().ok_or_else(|| {
                    PkgError::new(
                        "PKG011",
                        format!("Package path '{}' is not valid UTF-8.", path.display()),
                        "Use UTF-8 paths for portable package archives.",
                    )
                })?);
            }
            let rel = parts.join("/");
            let mut file = fs::File::open(&path).map_err(|e| {
                PkgError::new(
                    "PKG008",
                    format!("Failed to read '{}': {e}", path.display()),
                    "Check cache permissions.",
                )
            })?;
            let mut content = Sha256::new();
            let mut len = 0u64;
            let mut buf = [0u8; 8192];
            loop {
                let n = file.read(&mut buf).map_err(|e| {
                    PkgError::new(
                        "PKG008",
                        format!("Failed to read '{}': {e}", path.display()),
                        "Check cache permissions.",
                    )
                })?;
                if n == 0 {
                    break;
                }
                len = len.checked_add(n as u64).ok_or_else(|| {
                    PkgError::new(
                        "PKG009",
                        "Package file size overflow.",
                        "Repair the package cache.",
                    )
                })?;
                content.update(&buf[..n]);
            }
            let digest: [u8; 32] = content.finalize().into();
            if out.insert(rel, (len, digest)).is_some() {
                return Err(PkgError::new(
                    "PKG011",
                    "Package contains ambiguous filesystem paths.",
                    "Use unique UTF-8 relative paths.",
                ));
            }
        } else {
            return Err(PkgError::new(
                "PKG011",
                format!(
                    "Unsupported filesystem entry '{}' inside a package.",
                    path.display()
                ),
                "Use regular files and directories only.",
            ));
        }
    }
    Ok(())
}

fn sha256_dir_internal(root: &Path, include_tool_dirs: bool) -> PkgResult<String> {
    let mut files = BTreeMap::new();
    collect_dir_files(root, root, &mut files, include_tool_dirs)?;
    let mut hasher = Sha256::new();
    for (rel, full) in files {
        hasher.update(rel.as_bytes());
        hasher.update([0u8]);
        let bytes = fs::read(&full).map_err(|e| {
            PkgError::new(
                "PKG008",
                format!(
                    "Failed to read '{}' for package hashing: {}",
                    full.display(),
                    e
                ),
                "Ensure all package files are readable.",
            )
        })?;
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    Ok(hex_encode(&hasher.finalize()))
}
fn collect_dir_files(
    root: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, std::path::PathBuf>,
    include_tool_dirs: bool,
) -> PkgResult<()> {
    let entries = fs::read_dir(dir).map_err(|e| {
        PkgError::new(
            "PKG008",
            format!("Failed to read directory '{}': {}", dir.display(), e),
            "Check that the package directory exists and is readable.",
        )
    })?;
    for entry in entries {
        let entry = entry.map_err(|e| {
            PkgError::new(
                "PKG008",
                format!(
                    "Failed to read directory entry in '{}': {}",
                    dir.display(),
                    e
                ),
                "Check directory permissions.",
            )
        })?;
        let path = entry.path();
        let file_name = entry.file_name();
        let name = file_name.to_string_lossy();
        if !include_tool_dirs
            && (name == ".veyxon-build"
                || name == ".vyron-build"
                || name == ".git"
                || name == "target")
        {
            continue;
        }
        let meta = fs::symlink_metadata(&path).map_err(|e| {
            PkgError::new(
                "PKG008",
                format!("Failed to inspect '{}': {}", path.display(), e),
                "Check filesystem permissions.",
            )
        })?;
        if meta.file_type().is_symlink() {
            return Err(PkgError::new(
                "PKG011",
                format!(
                    "Symlink '{}' is not permitted inside a VEYXON package.",
                    path.display()
                ),
                "Replace symlinks with regular files inside the package root.",
            ));
        }
        if meta.is_dir() {
            collect_dir_files(root, &path, out, include_tool_dirs)?;
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|_| {
                    PkgError::new(
                        "PKG011",
                        format!(
                            "Path '{}' escaped package root '{}'.",
                            path.display(),
                            root.display()
                        ),
                        "Keep all package files inside the package directory.",
                    )
                })?
                .to_string_lossy()
                .replace('\\', "/");
            out.insert(rel, path);
        } else {
            return Err(PkgError::new(
                "PKG011",
                format!(
                    "Unsupported filesystem entry '{}' inside a VEYXON package.",
                    path.display()
                ),
                "Use regular files and directories only.",
            ));
        }
    }
    Ok(())
}

fn append_field(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
    out.extend_from_slice(bytes);
}

fn append_optional_field(out: &mut Vec<u8>, value: Option<&str>) {
    match value {
        Some(v) => {
            out.push(1);
            append_field(out, v.as_bytes());
        }
        None => out.push(0),
    }
}

fn append_dependency_spec(out: &mut Vec<u8>, spec: &DependencySpec) {
    match spec {
        DependencySpec::Simple(req) => {
            out.push(0);
            append_field(out, req.as_bytes());
        }
        DependencySpec::Detailed(detail) => {
            out.push(1);
            append_optional_field(out, detail.version.as_deref());
            append_optional_field(out, detail.path.as_deref());
            append_optional_field(out, detail.registry.as_deref());
        }
    }
}

/// Versioned, length-prefixed canonical payload covering all signed package metadata:
/// package name, version, archive SHA-256, tarball path, and the complete sorted
/// dependency map including version/path/registry constraints.
pub fn canonical_signing_payload(
    name: &str,
    version: &str,
    sha256_hex: &str,
    tarball: &str,
    yanked: bool,
    dependencies: &BTreeMap<String, DependencySpec>,
) -> Vec<u8> {
    let mut out = Vec::new();
    append_field(&mut out, SIGNATURE_DOMAIN_PREFIX.as_bytes());
    append_field(&mut out, name.as_bytes());
    append_field(&mut out, version.as_bytes());
    append_field(&mut out, sha256_hex.as_bytes());
    append_field(&mut out, tarball.as_bytes());
    out.push(u8::from(yanked));
    out.extend_from_slice(&(dependencies.len() as u64).to_be_bytes());
    for (dep_name, spec) in dependencies {
        append_field(&mut out, dep_name.as_bytes());
        append_dependency_spec(&mut out, spec);
    }
    out
}

pub fn sign_package_metadata(
    signing_key: &SigningKey,
    name: &str,
    version: &str,
    sha256_hex: &str,
    tarball: &str,
    yanked: bool,
    dependencies: &BTreeMap<String, DependencySpec>,
) -> String {
    let msg = canonical_signing_payload(name, version, sha256_hex, tarball, yanked, dependencies);
    let sig = signing_key.sign(&msg);
    hex_encode(&sig.to_bytes())
}

pub fn verify_package_signature(
    public_key_hex: &str,
    sig_hex: &str,
    name: &str,
    version: &str,
    sha256_hex: &str,
    tarball: &str,
    yanked: bool,
    dependencies: &BTreeMap<String, DependencySpec>,
) -> PkgResult<()> {
    let pk_bytes = hex_decode(public_key_hex).map_err(|e| {
        PkgError::new(
            "PKG010",
            format!("Invalid Ed25519 public key hex: {}", e),
            "Provide a valid 32-byte (64 hex chars) Ed25519 public key.",
        )
    })?;
    let pk_arr: [u8; 32] = pk_bytes.try_into().map_err(|_| {
        PkgError::new(
            "PKG010",
            "Ed25519 public key must be exactly 32 bytes.",
            "Provide a 64-character hex-encoded Ed25519 public key.",
        )
    })?;
    let verifying_key = VerifyingKey::from_bytes(&pk_arr).map_err(|e| {
        PkgError::new(
            "PKG010",
            format!("Malformed Ed25519 public key: {}", e),
            "Verify the trusted public key bytes.",
        )
    })?;

    let sig_bytes = hex_decode(sig_hex).map_err(|e| {
        PkgError::new(
            "PKG010",
            format!("Invalid Ed25519 signature hex: {}", e),
            "Provide a valid 64-byte (128 hex chars) Ed25519 signature.",
        )
    })?;
    let sig_arr: [u8; 64] = sig_bytes.try_into().map_err(|_| {
        PkgError::new(
            "PKG010",
            "Ed25519 signature must be exactly 64 bytes.",
            "Provide a 128-character hex-encoded Ed25519 signature.",
        )
    })?;
    let signature = Signature::from_bytes(&sig_arr);

    let msg = canonical_signing_payload(name, version, sha256_hex, tarball, yanked, dependencies);
    verifying_key.verify_strict(&msg, &signature).map_err(|_| {
        PkgError::new(
            "PKG010",
            format!(
                "Ed25519 signature verification failed for '{}@{}' (sha256: {}).",
                name, version, sha256_hex
            ),
            "The package metadata or archive may have been tampered with, signed with an untrusted key, or still use the retired v1 signing format.",
        )
    })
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
