use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use semver::Version;
use serde::{Deserialize, Serialize};

use crate::crypto::validate_sha256_hex;
use crate::crypto::verify_package_signature;
use crate::error::{PkgError, PkgResult};
use crate::manifest::{validate_package_name, DependencySpec, RegistryConfig};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum KeyStatus {
    Active,
    Rotated,
    Revoked,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RegistryKey {
    pub key_id: String,
    pub algorithm: String,
    pub public_key_hex: String,
    pub status: KeyStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct RegistryKeyring {
    #[serde(default)]
    pub keys: Vec<RegistryKey>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PackageSignature {
    pub key_id: String,
    pub ed25519_sig_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RegistryVersionEntry {
    pub version: String,
    /// Source git repository of the package. Official packages live in this
    /// repo's registry/ folder; user packages live in their own git repo and
    /// their index entry points back to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    pub tarball: String,
    pub sha256: String,
    #[serde(default)]
    pub yanked: bool,
    #[serde(default)]
    pub dependencies: BTreeMap<String, DependencySpec>,
    #[serde(default)]
    pub signatures: Vec<PackageSignature>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PackageIndex {
    pub name: String,
    pub versions: Vec<RegistryVersionEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureCheck {
    Verified {
        key_id: String,
        signature_hex: String,
    },
    /// Only allowed when the registry explicitly sets `require_signatures = false`.
    UnsignedDevRegistry,
}

#[derive(Debug, Clone)]
pub struct LocalRegistry {
    pub name: String,
    pub root: PathBuf,
    pub require_signatures: bool,
    /// Set for HTTPS registries (e.g. a GitHub raw-content index).
    pub base_url: Option<String>,
}

/// Official registry: separate public repo holding index + official packages.
pub const DEFAULT_REGISTRY_URL: &str =
    "https://raw.githubusercontent.com/piyushverma70/veyxon-registry/main";

fn https_get(url: &str) -> PkgResult<Vec<u8>> {
    use std::io::Read as _;
    let resp = ureq::get(url).call().map_err(|e| {
        PkgError::new(
            "PKG012",
            format!("Registry download failed for '{}': {}", url, e),
            "Check the registry URL and your network connection.",
        )
    })?;
    let mut buf = Vec::new();
    resp.into_reader()
        .take(64 * 1024 * 1024)
        .read_to_end(&mut buf)
        .map_err(|e| {
            PkgError::new(
                "PKG012",
                format!("Registry download failed for '{}': {}", url, e),
                "Check the registry URL and your network connection.",
            )
        })?;
    Ok(buf)
}

impl LocalRegistry {
    pub fn from_config(name: &str, cfg: &RegistryConfig, project_root: &Path) -> PkgResult<Self> {
        let url = cfg.url.trim();
        if url.starts_with("http://") {
            return Err(PkgError::new(
                "PKG012",
                format!(
                    "Insecure HTTP registry URL '{}' for registry '{}' is forbidden.",
                    url, name
                ),
                "Use an 'https://' registry URL or a local 'file://' / directory registry.",
            ));
        }
        if url.starts_with("https://") {
            return Ok(Self {
                name: name.to_string(),
                root: PathBuf::new(),
                require_signatures: cfg.require_signatures,
                base_url: Some(url.trim_end_matches('/').to_string()),
            });
        }

        let raw_path = if let Some(stripped) = url.strip_prefix("file://") {
            #[cfg(windows)]
            let cleaned = stripped.strip_prefix('/').unwrap_or(stripped);
            #[cfg(not(windows))]
            let cleaned = stripped;
            PathBuf::from(cleaned)
        } else {
            let p = PathBuf::from(url);
            if p.is_relative() {
                project_root.join(p)
            } else {
                p
            }
        };

        let root = fs::canonicalize(&raw_path).map_err(|e| {
            PkgError::new(
                "PKG012",
                format!(
                    "Could not open local registry '{}' at '{}': {}",
                    name,
                    raw_path.display(),
                    e
                ),
                "Verify the registry path exists and is readable.",
            )
        })?;

        Ok(Self {
            name: name.to_string(),
            root,
            require_signatures: cfg.require_signatures,
            base_url: None,
        })
    }

    pub fn load_keyring(&self) -> PkgResult<RegistryKeyring> {
        if let Some(base) = &self.base_url {
            return match https_get(&format!("{}/keys.json", base)) {
                Ok(raw) => serde_json::from_slice(&raw).map_err(|e| {
                    PkgError::new(
                        "PKG012",
                        format!("Malformed registry keyring: {}", e),
                        "Fix keys.json formatting.",
                    )
                }),
                Err(_) => Ok(RegistryKeyring::default()),
            };
        }
        let keys_path = self.root.join("keys.json");
        if !keys_path.is_file() {
            return Ok(RegistryKeyring::default());
        }
        let raw = fs::read_to_string(&keys_path).map_err(|e| {
            PkgError::new(
                "PKG012",
                format!(
                    "Failed to read registry keyring '{}': {}",
                    keys_path.display(),
                    e
                ),
                "Check keys.json permissions and syntax.",
            )
        })?;
        serde_json::from_str(&raw).map_err(|e| {
            PkgError::new(
                "PKG012",
                format!(
                    "Malformed registry keyring '{}': {}",
                    keys_path.display(),
                    e
                ),
                "Fix keys.json formatting.",
            )
        })
    }

    pub fn load_package_index(&self, pkg_name: &str) -> PkgResult<PackageIndex> {
        validate_package_name(pkg_name)?;
        if let Some(base) = &self.base_url {
            let raw = https_get(&format!("{}/index/{}.json", base, pkg_name))?;
            let index: PackageIndex = serde_json::from_slice(&raw).map_err(|e| {
                PkgError::new(
                    "PKG012",
                    format!("Malformed package index: {}", e),
                    "Fix index JSON formatting.",
                )
            })?;
            if index.name != pkg_name {
                return Err(PkgError::new(
                    "PKG012",
                    format!(
                        "Registry index reports mismatched package name '{}'.",
                        index.name
                    ),
                    "Ensure index filename and 'name' field match.",
                ));
            }
            return Ok(index);
        }
        let index_path = self.root.join("index").join(format!("{}.json", pkg_name));
        let raw = fs::read_to_string(&index_path).map_err(|e| {
            PkgError::new(
                "PKG007",
                format!(
                    "Package '{}' was not found in registry '{}': {}",
                    pkg_name, self.name, e
                ),
                "Check the package name and registry index.",
            )
        })?;
        let index: PackageIndex = serde_json::from_str(&raw).map_err(|e| {
            PkgError::new(
                "PKG012",
                format!("Malformed package index '{}': {}", index_path.display(), e),
                "Fix index JSON formatting.",
            )
        })?;
        if index.name != pkg_name {
            return Err(PkgError::new(
                "PKG012",
                format!(
                    "Registry index '{}' reports mismatched package name '{}'.",
                    index_path.display(),
                    index.name
                ),
                "Ensure index filename and 'name' field match.",
            ));
        }
        Ok(index)
    }

    pub fn resolve_tarball_path(&self, rel_tarball: &str) -> PkgResult<PathBuf> {
        validate_tarball_rel_path(rel_tarball)?;
        if let Some(base) = &self.base_url {
            let bytes = https_get(&format!("{}/{}", base, rel_tarball))?;
            let dir = std::env::temp_dir().join("veyxon-registry-downloads");
            fs::create_dir_all(&dir).map_err(|e| {
                PkgError::new(
                    "PKG012",
                    format!("Could not create download dir: {}", e),
                    "Check temp directory permissions.",
                )
            })?;
            let file_name = rel_tarball.rsplit('/').next().unwrap_or("package.tar.gz");
            let path = dir.join(file_name);
            fs::write(&path, &bytes).map_err(|e| {
                PkgError::new(
                    "PKG012",
                    format!("Could not save downloaded tarball: {}", e),
                    "Check temp directory permissions.",
                )
            })?;
            return Ok(path);
        }
        let full = fs::canonicalize(self.root.join(rel_tarball)).map_err(|e| {
            PkgError::new(
                "PKG007",
                format!("Registry tarball '{}' not found: {}", rel_tarball, e),
                "Verify the tarball exists in the registry.",
            )
        })?;
        if !full.starts_with(&self.root) {
            return Err(PkgError::new(
                "PKG011",
                format!("Registry tarball '{}' escapes registry root.", rel_tarball),
                "Keep tarball files inside the registry directory.",
            ));
        }
        Ok(full)
    }

    /// Verify package metadata signature and return the actual verification status.
    /// Older digest-only signatures do not verify against the v2 canonical payload.
    pub fn verify_entry_signature(
        &self,
        pkg_name: &str,
        entry: &RegistryVersionEntry,
        keyring: &RegistryKeyring,
    ) -> PkgResult<SignatureCheck> {
        self.verify_entry_signature_pinned(pkg_name, entry, keyring, None)
    }

    /// Verify signatures for resolution, or require a lockfile's exact signer
    /// when `pinned_signature` is present.
    pub fn verify_entry_signature_pinned(
        &self,
        pkg_name: &str,
        entry: &RegistryVersionEntry,
        keyring: &RegistryKeyring,
        pinned_signature: Option<(&str, &str)>,
    ) -> PkgResult<SignatureCheck> {
        validate_package_name(pkg_name)?;
        Version::parse(&entry.version).map_err(|e| {
            PkgError::new(
                "PKG012",
                format!(
                    "Package '{}' in registry '{}' has invalid SemVer version '{}': {}",
                    pkg_name, self.name, entry.version, e
                ),
                "Use a valid Semantic Versioning string in the registry index.",
            )
        })?;
        validate_sha256_hex(&entry.sha256).map_err(|e| {
            PkgError::new(
                "PKG009",
                format!(
                    "Package '{}@{}' in registry '{}' has invalid SHA-256 '{}': {}",
                    pkg_name, entry.version, self.name, entry.sha256, e
                ),
                "Registry indexes must use a 64-character lowercase SHA-256 hex digest.",
            )
        })?;
        validate_tarball_rel_path(&entry.tarball)?;
        for (dep_name, spec) in &entry.dependencies {
            validate_package_name(dep_name)?;
            spec.normalize(dep_name)?;
        }

        if entry.signatures.is_empty() {
            if self.require_signatures {
                return Err(PkgError::new(
                    "PKG010",
                    format!(
                        "Package '{}@{}' in registry '{}' has no signature, and signature verification is required.",
                        pkg_name, entry.version, self.name
                    ),
                    "Sign the package with a trusted Ed25519 key or disable require_signatures only for local unsigned dev registries.",
                ));
            }
            return Ok(SignatureCheck::UnsignedDevRegistry);
        }

        let mut verified: Option<SignatureCheck> = None;
        let mut revoked_key = None;
        for sig in &entry.signatures {
            if let Some((key_id, signature)) = pinned_signature {
                if sig.key_id != key_id || !sig.ed25519_sig_hex.eq_ignore_ascii_case(signature) {
                    continue;
                }
            }
            let key = keyring
                .keys
                .iter()
                .find(|k| k.key_id == sig.key_id)
                .ok_or_else(|| {
                    PkgError::new(
                        "PKG010",
                        format!(
                            "Package '{}@{}' signed by unknown key '{}'.",
                            pkg_name, entry.version, sig.key_id
                        ),
                        "Add the trusted Ed25519 public key to the registry keyring.",
                    )
                });
            let key = match key {
                Ok(key) => key,
                Err(_err) if pinned_signature.is_none() => continue,
                Err(err) => return Err(err),
            };

            if key.algorithm != "ed25519" {
                let err = PkgError::new(
                    "PKG010",
                    format!("Unsupported signature algorithm '{}'.", key.algorithm),
                    "Only 'ed25519' keys are supported.",
                );
                if pinned_signature.is_some() {
                    return Err(err);
                } else {
                    continue;
                }
            }
            if key.status == KeyStatus::Revoked {
                revoked_key = Some(key.key_id.clone());
                let err = PkgError::new(
                    "PKG010",
                    format!(
                        "Signing key '{}' for '{}@{}' has been REVOKED.",
                        key.key_id, pkg_name, entry.version
                    ),
                    "Do not install packages signed by revoked keys; obtain a release signed by an active key.",
                );
                if pinned_signature.is_some() {
                    return Err(err);
                } else {
                    continue;
                }
            }

            if let Err(err) = verify_package_signature(
                &key.public_key_hex,
                &sig.ed25519_sig_hex,
                pkg_name,
                &entry.version,
                &entry.sha256,
                &entry.tarball,
                entry.yanked,
                &entry.dependencies,
            ) {
                if pinned_signature.is_some() {
                    return Err(err);
                } else {
                    continue;
                }
            }
            if verified.is_none() {
                verified = Some(SignatureCheck::Verified {
                    key_id: sig.key_id.clone(),
                    signature_hex: sig.ed25519_sig_hex.to_ascii_lowercase(),
                });
            }
            if pinned_signature.is_some() {
                break;
            }
        }
        verified.ok_or_else(|| {
            if let Some(key_id) = revoked_key {
                PkgError::new(
                    "PKG010",
                    format!(
                        "Signing key '{key_id}' for '{pkg_name}@{}' has been REVOKED.",
                        entry.version
                    ),
                    "Do not install packages signed by revoked keys.",
                )
            } else {
                PkgError::new(
                    "PKG010",
                    format!(
                        "No trusted valid signature was found for '{}@{}'.",
                        pkg_name, entry.version
                    ),
                    "Sign the package with an active trusted key or restore the locked signature.",
                )
            }
        })
    }
}

/// Reject absolute, drive-prefixed, UNC, backslash, NUL, or traversal tarball paths
/// before any filesystem operation.
pub fn validate_tarball_rel_path(rel_tarball: &str) -> PkgResult<()> {
    if rel_tarball.is_empty()
        || rel_tarball.contains('\0')
        || rel_tarball.contains('\\')
        || rel_tarball.starts_with('/')
        || rel_tarball.starts_with("//")
        || (rel_tarball.len() >= 2
            && rel_tarball.as_bytes()[0].is_ascii_alphabetic()
            && rel_tarball.as_bytes()[1] == b':')
    {
        return Err(PkgError::new(
            "PKG011",
            format!(
                "Registry tarball path '{}' must be a safe relative path.",
                rel_tarball
            ),
            "Use a normalized relative path within the registry root.",
        ));
    }
    let p = Path::new(rel_tarball);
    for seg in rel_tarball.split('/') {
        if seg.is_empty()
            || seg == "."
            || seg == ".."
            || seg.contains(':')
            || seg.ends_with('.')
            || seg.ends_with(' ')
        {
            return Err(PkgError::new(
                "PKG011",
                format!(
                    "Registry tarball path '{}' contains an invalid path component.",
                    rel_tarball
                ),
                "Keep tarball paths inside the registry directory without traversal or empty components.",
            ));
        }
    }
    for comp in p.components() {
        if !matches!(comp, Component::Normal(_)) {
            return Err(PkgError::new(
                "PKG011",
                format!(
                    "Registry tarball path '{}' escapes registry root.",
                    rel_tarball
                ),
                "Keep tarball paths inside the registry directory.",
            ));
        }
    }
    Ok(())
}

/// Publish a package directory into a registry directory (GitHub-repo based
/// index: commit the registry dir, serve it over HTTPS raw content).
/// Creates `packages/<name>-<version>.tar.gz` and upserts `index/<name>.json`.
/// Returns the index entry written. Duplicate versions are rejected.
pub fn publish_package(package_dir: &Path, registry_dir: &Path) -> PkgResult<RegistryVersionEntry> {
    publish_package_from(package_dir, registry_dir, None)
}

pub fn publish_package_from(
    package_dir: &Path,
    registry_dir: &Path,
    repository: Option<&str>,
) -> PkgResult<RegistryVersionEntry> {
    let manifest = crate::manifest::Manifest::load_from_dir(package_dir)?;
    let name = manifest.package.name.clone();
    let version = manifest.package.version.clone();
    validate_package_name(&name)?;
    Version::parse(&version).map_err(|e| {
        PkgError::new(
            "PKG012",
            format!("Package version '{}' is not valid SemVer: {}", version, e),
            "Set a valid version in veyxon.toml.",
        )
    })?;
    let index_path = registry_dir.join("index").join(format!("{}.json", name));
    let mut index = if index_path.is_file() {
        let raw = fs::read_to_string(&index_path).map_err(|e| {
            PkgError::new(
                "PKG012",
                format!("Could not read index '{}': {}", index_path.display(), e),
                "Check permissions.",
            )
        })?;
        serde_json::from_str::<PackageIndex>(&raw).map_err(|e| {
            PkgError::new(
                "PKG012",
                format!("Malformed package index '{}': {}", index_path.display(), e),
                "Fix index JSON.",
            )
        })?
    } else {
        PackageIndex {
            name: name.clone(),
            versions: Vec::new(),
        }
    };
    if index.versions.iter().any(|v| v.version == version) {
        return Err(PkgError::new(
            "PKG004",
            format!("Version {} of '{}' is already published.", version, name),
            "Bump the version in veyxon.toml; published versions are immutable.",
        ));
    }
    let rel_tarball = format!("packages/{}-{}.tar.gz", name, version);
    let tarball_path = registry_dir.join(&rel_tarball);
    crate::archive::create_tar_gz_from_dir(package_dir, &tarball_path)?;
    let sha256 = crate::crypto::sha256_file(&tarball_path)?;
    let entry = RegistryVersionEntry {
        version,
        repository: repository.map(|r| r.to_string()),
        tarball: rel_tarball,
        sha256,
        yanked: false,
        dependencies: manifest.dependencies.clone(),
        signatures: Vec::new(),
    };
    index.versions.push(entry.clone());
    if let Some(parent) = index_path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            PkgError::new(
                "PKG012",
                format!("Could not create index dir: {}", e),
                "Check permissions.",
            )
        })?;
    }
    let json = serde_json::to_string_pretty(&index).map_err(|e| {
        PkgError::new(
            "PKG012",
            format!("Could not serialize index: {}", e),
            "Report this bug.",
        )
    })?;
    fs::write(&index_path, json + "\n").map_err(|e| {
        PkgError::new(
            "PKG012",
            format!("Could not write index '{}': {}", index_path.display(), e),
            "Check permissions.",
        )
    })?;
    Ok(entry)
}
