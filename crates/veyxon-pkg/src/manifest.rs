use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};

use crate::error::{PkgError, PkgResult};

pub const MANIFEST_FILE: &str = "veyxon.toml";
pub const LEGACY_MANIFEST_FILE: &str = "vyron.toml";
pub const SUPPORTED_EDITION: &str = "1";

pub const RESERVED_STD_MODULES: &[&str] = &[
    "math", "string", "time", "list", "map", "fs", "env", "net", "http", "crypto", "tensor",
];

pub fn is_reserved_std_module(name: &str) -> bool {
    RESERVED_STD_MODULES.contains(&name)
}

const RESERVED_KEYWORDS: &[&str] = &[
    "if", "else", "end", "var", "function", "return", "show", "repeat", "times", "while", "for",
    "in", "break", "continue", "use", "true", "false", "and", "or", "not",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub package: PackageSection,
    #[serde(default)]
    pub dependencies: BTreeMap<String, DependencySpec>,
    #[serde(default)]
    pub registries: BTreeMap<String, RegistryConfig>,
    #[serde(default, skip_serializing_if = "PermissionsSection::is_empty")]
    pub permissions: PermissionsSection,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct PermissionsSection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<NetworkPermissions>,
}

impl PermissionsSection {
    pub fn is_empty(&self) -> bool {
        self.network.is_none()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NetworkPermissions {
    #[serde(default = "default_deny_policy")]
    pub policy: String,
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub deny: Vec<String>,
    #[serde(default)]
    pub allow_private: bool,
    #[serde(default)]
    pub allow_dns: bool,
    #[serde(default)]
    pub allow_http: bool,
    #[serde(default)]
    pub allow_tcp: bool,
    #[serde(default)]
    pub allow_udp: bool,
    #[serde(default)]
    pub allow_redirects: bool,
    #[serde(default)]
    pub allow_wildcards: bool,
}

fn default_deny_policy() -> String {
    "deny".to_string()
}

impl Default for NetworkPermissions {
    fn default() -> Self {
        Self {
            policy: default_deny_policy(),
            allow: Vec::new(),
            deny: Vec::new(),
            allow_private: false,
            allow_dns: false,
            allow_http: false,
            allow_tcp: false,
            allow_udp: false,
            allow_redirects: false,
            allow_wildcards: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PackageSection {
    pub name: String,
    pub version: String,
    pub edition: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum DependencySpec {
    Simple(String),
    Detailed(DetailedDependency),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DetailedDependency {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RegistryConfig {
    pub url: String,
    #[serde(default = "default_true")]
    pub require_signatures: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NormalizedDep {
    Path {
        path: String,
    },
    Registry {
        req: VersionReq,
        req_raw: String,
        registry: Option<String>,
    },
}

pub fn validate_package_name(name: &str) -> PkgResult<()> {
    if name.is_empty() || name.len() > 64 {
        return Err(PkgError::new(
            "PKG001",
            format!(
                "Invalid package name '{}': length must be 1..=64 characters.",
                name
            ),
            "Use a lowercase identifier starting with a letter, e.g. 'math_utils'.",
        ));
    }
    let mut chars = name.chars();
    let first = chars.next().unwrap();
    if !first.is_ascii_lowercase() {
        return Err(PkgError::new(
            "PKG001",
            format!(
                "Invalid package name '{}': must start with a lowercase ASCII letter.",
                name
            ),
            "Rename the package to start with 'a'..'z', e.g. 'my_pkg'.",
        ));
    }
    if !chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
        return Err(PkgError::new(
            "PKG001",
            format!(
                "Invalid package name '{}': only lowercase ASCII letters, digits, and '_' are allowed.",
                name
            ),
            "Replace hyphens or special characters with '_' so 'use <name>' stays valid.",
        ));
    }
    if is_reserved_std_module(name) || RESERVED_KEYWORDS.contains(&name) {
        return Err(PkgError::new(
            "PKG001",
            format!(
                "Package name '{}' conflicts with a VEYXON standard library module or keyword.",
                name
            ),
            "Choose a distinct package name that does not shadow built-in modules or keywords.",
        ));
    }
    Ok(())
}

impl Manifest {
    pub fn parse_str(raw: &str, origin: &Path) -> PkgResult<Self> {
        let manifest: Manifest = toml::from_str(raw).map_err(|e| {
            PkgError::new(
                "PKG002",
                format!("Malformed manifest '{}': {}", origin.display(), e),
                "Check [package], [dependencies], and [registries] fields in veyxon.toml.",
            )
        })?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn load_from_dir(dir: &Path) -> PkgResult<Self> {
        let primary = dir.join(MANIFEST_FILE);
        let legacy = dir.join(LEGACY_MANIFEST_FILE);
        let path = if primary.is_file() {
            primary
        } else if legacy.is_file() {
            eprintln!(
                "warning: legacy manifest '{}' is deprecated; rename it to '{}'.",
                legacy.display(),
                MANIFEST_FILE
            );
            legacy
        } else {
            primary
        };
        let raw = fs::read_to_string(&path).map_err(|e| {
            PkgError::new(
                "PKG003",
                format!("Could not read manifest '{}': {}", path.display(), e),
                "Run 'veyxon pkg init' to create a veyxon.toml in this directory.",
            )
        })?;
        Self::parse_str(&raw, &path)
    }

    pub fn validate(&self) -> PkgResult<()> {
        validate_package_name(&self.package.name)?;

        Version::parse(&self.package.version).map_err(|e| {
            PkgError::new(
                "PKG002",
                format!(
                    "Invalid package version '{}' in veyxon.toml: {}",
                    self.package.version, e
                ),
                "Use Semantic Versioning, e.g. '0.1.0'.",
            )
        })?;

        if self.package.edition != SUPPORTED_EDITION {
            return Err(PkgError::new(
                "PKG002",
                format!(
                    "Unsupported VEYXON edition '{}' in veyxon.toml (expected '{}').",
                    self.package.edition, SUPPORTED_EDITION
                ),
                "Set edition = \"1\" in [package].",
            ));
        }

        if let Some(ref entry) = self.package.entry {
            let p = Path::new(entry);
            if p.is_absolute() || entry.contains("..") || !entry.ends_with(".vy") {
                return Err(PkgError::new(
                    "PKG002",
                    format!("Invalid package entry path '{}'.", entry),
                    "Use a relative '.vy' path inside the package directory, e.g. 'src/lib.vy'.",
                ));
            }
        }

        for (dep_name, spec) in &self.dependencies {
            validate_package_name(dep_name)?;
            if dep_name == &self.package.name {
                return Err(PkgError::new(
                    "PKG005",
                    format!("Package '{}' cannot depend on itself.", dep_name),
                    "Remove the self-referential dependency from [dependencies].",
                ));
            }
            let norm = spec.normalize(dep_name)?;
            if let NormalizedDep::Registry {
                registry: Some(ref reg_name),
                ..
            } = norm
            {
                if !self.registries.contains_key(reg_name) {
                    return Err(PkgError::new(
                        "PKG002",
                        format!(
                            "Dependency '{}' references undefined registry '{}'.",
                            dep_name, reg_name
                        ),
                        format!("Add [registries.{}] to veyxon.toml.", reg_name),
                    ));
                }
            }
        }

        for (reg_name, reg) in &self.registries {
            if reg.url.trim().is_empty() {
                return Err(PkgError::new(
                    "PKG002",
                    format!("Registry '{}' has an empty URL.", reg_name),
                    "Specify a valid local directory, file://, or https:// registry URL.",
                ));
            }
        }

        if let Some(ref net) = self.permissions.network {
            validate_network_permissions(net)?;
        }

        Ok(())
    }

    pub fn save_atomic(&self, dir: &Path) -> PkgResult<()> {
        self.validate()?;
        let body = toml::to_string_pretty(self).map_err(|e| {
            PkgError::new(
                "PKG002",
                format!("Failed to serialize veyxon.toml: {}", e),
                "Check manifest field values.",
            )
        })?;
        write_file_atomic(&dir.join(MANIFEST_FILE), body.as_bytes())
    }
}

impl DependencySpec {
    pub fn normalize(&self, dep_name: &str) -> PkgResult<NormalizedDep> {
        match self {
            DependencySpec::Simple(req_str) => {
                let req = VersionReq::parse(req_str).map_err(|e| {
                    PkgError::new(
                        "PKG002",
                        format!(
                            "Invalid version constraint '{}' for '{}': {}",
                            req_str, dep_name, e
                        ),
                        "Use a valid SemVer requirement like '^1.0.0', '=1.2.3', or '>=1.0, <2.0'.",
                    )
                })?;
                Ok(NormalizedDep::Registry {
                    req,
                    req_raw: req_str.clone(),
                    registry: None,
                })
            }
            DependencySpec::Detailed(d) => match (&d.path, &d.version) {
                (Some(path), None) => {
                    if d.registry.is_some() {
                        return Err(PkgError::new(
                            "PKG002",
                            format!(
                                "Path dependency '{}' cannot also specify a 'registry'.",
                                dep_name
                            ),
                            "Remove 'registry' from the path dependency.",
                        ));
                    }
                    if path.trim().is_empty() {
                        return Err(PkgError::new(
                            "PKG002",
                            format!("Path dependency '{}' has an empty 'path'.", dep_name),
                            "Provide a valid relative or local directory path.",
                        ));
                    }
                    Ok(NormalizedDep::Path { path: path.clone() })
                }
                (None, Some(req_str)) => {
                    let req = VersionReq::parse(req_str).map_err(|e| {
                        PkgError::new(
                            "PKG002",
                            format!(
                                "Invalid version constraint '{}' for '{}': {}",
                                req_str, dep_name, e
                            ),
                            "Use a valid SemVer requirement like '^1.0.0'.",
                        )
                    })?;
                    Ok(NormalizedDep::Registry {
                        req,
                        req_raw: req_str.clone(),
                        registry: d.registry.clone(),
                    })
                }
                (Some(_), Some(_)) => Err(PkgError::new(
                    "PKG002",
                    format!(
                        "Dependency '{}' cannot specify both 'path' and 'version'.",
                        dep_name
                    ),
                    "Choose either a local 'path' dependency or a registry 'version' requirement.",
                )),
                (None, None) => Err(PkgError::new(
                    "PKG002",
                    format!(
                        "Dependency '{}' must specify either 'path' or 'version'.",
                        dep_name
                    ),
                    "Add path = \"../...\" or version = \"^0.1.0\".",
                )),
            },
        }
    }
}

pub fn init_manifest(dir: &Path, explicit_name: Option<&str>) -> PkgResult<Manifest> {
    let manifest_path = dir.join(MANIFEST_FILE);
    let legacy_path = dir.join(LEGACY_MANIFEST_FILE);
    if manifest_path.exists() || legacy_path.exists() {
        let existing = if manifest_path.exists() {
            manifest_path
        } else {
            legacy_path
        };
        return Err(PkgError::new(
            "PKG004",
            format!("Manifest '{}' already exists.", existing.display()),
            "Edit the existing veyxon.toml (or migrate vyron.toml) or run 'veyxon pkg add' directly.",
        ));
    }

    let raw_name = match explicit_name {
        Some(n) => n.to_string(),
        None => dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("veyxon_app")
            .to_ascii_lowercase()
            .replace('-', "_"),
    };
    validate_package_name(&raw_name)?;

    let manifest = Manifest {
        package: PackageSection {
            name: raw_name,
            version: "0.1.0".to_string(),
            edition: SUPPORTED_EDITION.to_string(),
            entry: None,
            description: None,
            authors: Vec::new(),
            license: None,
            repository: None,
        },
        dependencies: BTreeMap::new(),
        registries: BTreeMap::new(),
        permissions: PermissionsSection::default(),
    };
    manifest.save_atomic(dir)?;
    Ok(manifest)
}

pub fn resolve_package_entry(pkg_root: &Path, manifest: &Manifest) -> PkgResult<PathBuf> {
    let canon_root = fs::canonicalize(pkg_root).map_err(|e| {
        PkgError::new(
            "PKG006",
            format!(
                "Could not resolve package root '{}': {}",
                pkg_root.display(),
                e
            ),
            "Verify the package directory exists.",
        )
    })?;

    let candidates: Vec<String> = if let Some(ref entry) = manifest.package.entry {
        vec![entry.clone()]
    } else {
        vec![
            "src/lib.vy".to_string(),
            "main.vy".to_string(),
            format!("{}.vy", manifest.package.name),
        ]
    };

    for rel in &candidates {
        let candidate = canon_root.join(rel);
        if candidate.is_file() {
            let canon_entry = fs::canonicalize(&candidate).map_err(|e| {
                PkgError::new(
                    "PKG006",
                    format!(
                        "Failed to canonicalize entry '{}': {}",
                        candidate.display(),
                        e
                    ),
                    "Ensure the entry file is accessible.",
                )
            })?;
            if !canon_entry.starts_with(&canon_root) {
                return Err(PkgError::new(
                    "PKG011",
                    format!(
                        "Package entry '{}' escapes package root '{}'.",
                        rel,
                        pkg_root.display()
                    ),
                    "Keep the package entry file inside the package directory.",
                ));
            }
            return Ok(canon_entry);
        }
    }

    Err(PkgError::new(
        "PKG006",
        format!(
            "Could not find entry '.vy' file for package '{}' in '{}' (tried: {}).",
            manifest.package.name,
            pkg_root.display(),
            candidates.join(", ")
        ),
        "Create 'src/lib.vy' or set 'entry = \"...\"' in [package] of veyxon.toml.",
    ))
}

pub fn find_manifest_dir(start: &Path) -> Option<PathBuf> {
    let start_dir = if start.is_dir() {
        start.to_path_buf()
    } else {
        start.parent()?.to_path_buf()
    };
    let mut cur = fs::canonicalize(start_dir).ok()?;
    loop {
        if cur.join(MANIFEST_FILE).is_file() || cur.join(LEGACY_MANIFEST_FILE).is_file() {
            return Some(cur);
        }
        if !cur.pop() {
            return None;
        }
    }
}

pub fn write_file_atomic(target: &Path, bytes: &[u8]) -> PkgResult<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    static WRITE_LOCK: Mutex<()> = Mutex::new(());
    let _write_guard = WRITE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| {
        PkgError::new(
            "PKG008",
            format!("Failed to create directory '{}': {}", parent.display(), e),
            "Check directory permissions.",
        )
    })?;
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let (tmp_path, mut tmp_file) = (0..128)
        .find_map(|_| {
            let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(".{file_name}.tmp.{}.{}", std::process::id(), id));
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => Some(Ok((path, file))),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
                Err(e) => Some(Err(e)),
            }
        })
        .transpose()
        .map_err(|e| {
            PkgError::new(
                "PKG008",
                format!(
                    "Failed to create temporary file beside '{}': {e}",
                    target.display()
                ),
                "Check disk space and permissions.",
            )
        })?
        .ok_or_else(|| {
            PkgError::new(
                "PKG008",
                "Could not allocate a unique temporary file.",
                "Retry the write.",
            )
        })?;
    tmp_file
        .write_all(bytes)
        .and_then(|_| tmp_file.sync_all())
        .map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            PkgError::new(
                "PKG008",
                format!(
                    "Failed to write temporary file '{}': {e}",
                    tmp_path.display()
                ),
                "Check disk space and permissions.",
            )
        })?;
    drop(tmp_file);
    if let Err(e) = replace_file_atomic(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(PkgError::new(
            "PKG008",
            format!(
                "Failed to rename '{}' to '{}': {}",
                tmp_path.display(),
                target.display(),
                e
            ),
            "Check filesystem permissions.",
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn replace_file_atomic(source: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "Kernel32")]
    extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }
    fn extended(path: &Path) -> std::io::Result<Vec<u16>> {
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let parent = fs::canonicalize(parent)?;
        let absolute = parent.join(path.file_name().unwrap_or_default());
        let text = absolute.to_string_lossy();
        let prefixed = if text.starts_with(r"\\?\") {
            text.into_owned()
        } else if let Some(unc) = text.strip_prefix(r"\\") {
            format!(r"\\?\UNC\{unc}")
        } else {
            format!(r"\\?\{text}")
        };
        Ok(std::ffi::OsStr::new(&prefixed)
            .encode_wide()
            .chain(Some(0))
            .collect())
    }
    let from = extended(source)?;
    let to = extended(target)?;
    // Same-directory MoveFileExW with replacement is one filesystem rename and
    // handles both initially absent and already-present targets.
    // SAFETY: both buffers are NUL-terminated UTF-16 paths valid for this call.
    let result = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0x1 | 0x8) };
    if result != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
fn replace_file_atomic(source: &Path, target: &Path) -> std::io::Result<()> {
    fs::rename(source, target)
}

fn validate_network_permissions(net: &NetworkPermissions) -> PkgResult<()> {
    let pol = net.policy.trim();
    if !pol.eq_ignore_ascii_case("allow") && !pol.eq_ignore_ascii_case("deny") {
        return Err(PkgError::new(
            "PKG002",
            format!(
                "Invalid [permissions.network] policy '{}': expected 'allow' or 'deny'.",
                net.policy
            ),
            "Set policy = \"deny\" or policy = \"allow\" in [permissions.network].",
        ));
    }
    for entry in &net.allow {
        validate_manifest_host_entry(
            entry.trim(),
            "[permissions.network].allow",
            net.allow_wildcards,
        )?;
    }
    for entry in &net.deny {
        validate_manifest_host_entry(
            entry.trim(),
            "[permissions.network].deny",
            net.allow_wildcards,
        )?;
    }
    Ok(())
}

fn validate_manifest_host_entry(raw: &str, field: &str, allow_wildcards: bool) -> PkgResult<()> {
    use std::net::{IpAddr, Ipv6Addr};

    let bad = |msg: String, hint: &str| PkgError::new("PKG002", msg, hint);
    if raw.is_empty()
        || raw.chars().any(|c| c.is_whitespace() || c == '\0')
        || raw.contains('/')
        || raw.contains('@')
        || raw.contains('\\')
    {
        return Err(bad(
            format!("Malformed {} entry '{}'.", field, raw),
            "Use 'host', 'host:port', '[IPv6]', or '[IPv6]:port'.",
        ));
    }

    let validate_port = |p: &str| -> PkgResult<()> {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad(
                format!("Invalid port '{}' in {} entry '{}'.", p, field, raw),
                "Use a numeric port between 1 and 65535.",
            ));
        }
        let n = p.parse::<u16>().map_err(|_| {
            bad(
                format!("Invalid port '{}' in {} entry '{}'.", p, field, raw),
                "Use a numeric port between 1 and 65535.",
            )
        })?;
        if n == 0 {
            return Err(bad(
                format!("Invalid port 0 in {} entry '{}'.", field, raw),
                "Use a numeric port between 1 and 65535.",
            ));
        }
        Ok(())
    };

    let validate_host = |h: &str| -> PkgResult<()> {
        if h == "*" {
            if allow_wildcards {
                return Ok(());
            }
            return Err(bad(
                format!("Wildcard host '*' is disabled in {}.", field),
                "Set allow_wildcards = true in [permissions.network] to enable wildcards.",
            ));
        }
        let target = if let Some(suffix) = h.strip_prefix("*.") {
            if !allow_wildcards {
                return Err(bad(
                    format!("Wildcard host pattern '{}' is disabled in {}.", h, field),
                    "Set allow_wildcards = true in [permissions.network] to enable subdomain wildcards.",
                ));
            }
            if suffix.parse::<IpAddr>().is_ok() {
                return Err(bad(
                    format!("Invalid wildcard IP pattern '{}' in {}.", h, field),
                    "Wildcards apply only to DNS domain suffixes.",
                ));
            }
            suffix
        } else {
            if h.contains('*') {
                return Err(bad(
                    format!("Invalid wildcard host pattern '{}' in {}.", h, field),
                    "Only exact '*.domain' patterns are permitted when allow_wildcards = true.",
                ));
            }
            if h.parse::<IpAddr>().is_ok() {
                return Ok(());
            }
            h
        };
        if target.is_empty()
            || target.len() > 253
            || target.contains('*')
            || target.starts_with('.')
            || target.ends_with('.')
            || target
                .bytes()
                .any(|b| !(b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.'))
        {
            return Err(bad(
                format!("Invalid host pattern '{}' in {}.", h, field),
                "Use a valid ASCII hostname or IP address without trailing dots.",
            ));
        }
        let mut last_label = "";
        for label in target.split('.') {
            if label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
            {
                return Err(bad(
                    format!("Invalid host pattern '{}' in {}.", h, field),
                    "Use a valid hostname without empty labels or leading/trailing hyphens.",
                ));
            }
            last_label = label;
        }
        if last_label.bytes().all(|b| b.is_ascii_digit())
            || (last_label.starts_with("0x") || last_label.starts_with("0X"))
                && last_label.len() > 2
                && last_label[2..].bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(bad(
                format!("Invalid non-canonical numeric host '{}' in {}.", h, field),
                "Use a standard dotted-quad IPv4 address or DNS hostname.",
            ));
        }
        Ok(())
    };

    if let Some(rest) = raw.strip_prefix('[') {
        let Some(end) = rest.find(']') else {
            return Err(bad(
                format!("Malformed IPv6 entry '{}' in {}.", raw, field),
                "Close '[' bracket around IPv6 literal.",
            ));
        };
        let host = &rest[..end];
        let after = &rest[end + 1..];
        if host.parse::<Ipv6Addr>().is_err() {
            return Err(bad(
                format!("Invalid IPv6 address '{}' in {}.", raw, field),
                "Use a valid IPv6 literal.",
            ));
        }
        if let Some(p) = after.strip_prefix(':') {
            validate_port(p)?;
        } else if !after.is_empty() {
            return Err(bad(
                format!("Malformed IPv6 entry '{}' in {}.", raw, field),
                "Use '[IPv6]' or '[IPv6]:port'.",
            ));
        }
    } else if raw.matches(':').count() == 1 {
        let (h, p) = raw.split_once(':').expect("one colon");
        validate_host(h)?;
        validate_port(p)?;
    } else if raw.contains(':') {
        if raw.parse::<Ipv6Addr>().is_err() {
            return Err(bad(
                format!("Invalid IPv6 entry '{}' in {}.", raw, field),
                "Use a valid IPv6 literal.",
            ));
        }
    } else {
        validate_host(raw)?;
    }
    Ok(())
}
