use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::cache::PackageCache;
use crate::crypto::{sha256_dir, sha256_file, validate_sha256_hex};
use crate::error::{PkgError, PkgResult};
use crate::manifest::{write_file_atomic, Manifest};
use crate::registry::LocalRegistry;
use crate::registry::SignatureCheck;
use crate::resolver::{resolve_dependencies, ResolvedGraph, ResolvedSource};

pub const LOCKFILE_NAME: &str = "veyxon.lock";
pub const LEGACY_LOCKFILE_NAME: &str = "vyron.lock";
pub const LOCKFILE_VERSION: u32 = 1;

#[derive(Debug, Clone)]
pub struct VerifiedProject {
    pub lockfile: Lockfile,
    pub signed_packages: usize,
    pub unsigned_dev_packages: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Lockfile {
    pub version: u32,
    #[serde(default)]
    pub root_dependencies: Vec<String>,
    #[serde(default, rename = "package")]
    pub packages: Vec<LockedPackage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LockedPackage {
    pub name: String,
    pub version: String,
    pub source: String,
    pub checksum: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    #[serde(default)]
    pub dependencies: Vec<String>,
}

impl Lockfile {
    pub fn from_resolved(graph: &ResolvedGraph, project_root: &Path) -> PkgResult<Self> {
        let canonical_root = fs::canonicalize(project_root).map_err(|e| {
            PkgError::new(
                "PKG008",
                format!(
                    "Cannot canonicalize project root '{}': {e}",
                    project_root.display()
                ),
                "Check project path permissions.",
            )
        })?;
        let mut packages: Vec<LockedPackage> = graph
            .packages
            .values()
            .map(|p| -> PkgResult<LockedPackage> {
                let (source, key_id, signature) = match &p.source {
                    ResolvedSource::Path { abs_dir, .. } => {
                        let rel = relative_path(&canonical_root, abs_dir).ok_or_else(|| {
                            PkgError::new(
                                "PKG013",
                                format!(
                                    "Path dependency '{}' is on a different filesystem root.",
                                    p.name
                                ),
                                "Keep path dependencies on the same volume as the project.",
                            )
                        })?;
                        (
                            format!("path+{}", rel.to_string_lossy().replace('\\', "/")),
                            None,
                            None,
                        )
                    }
                    ResolvedSource::Registry {
                        registry_name,
                        key_id,
                        signature_hex,
                        ..
                    } => (
                        format!("registry+{}", registry_name),
                        key_id.clone(),
                        signature_hex.clone(),
                    ),
                };
                let mut deps = p.dependencies.clone();
                deps.sort();
                Ok(LockedPackage {
                    name: p.name.clone(),
                    version: p.version.clone(),
                    source,
                    checksum: format!("sha256:{}", p.checksum_sha256),
                    key_id,
                    signature,
                    dependencies: deps,
                })
            })
            .collect::<PkgResult<_>>()?;
        packages.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.version.cmp(&b.version)));
        let mut root_dependencies = graph.root_deps.clone();
        root_dependencies.sort();
        Ok(Self {
            version: LOCKFILE_VERSION,
            root_dependencies,
            packages,
        })
    }

    pub fn load_from_dir(dir: &Path) -> PkgResult<Self> {
        let primary = dir.join(LOCKFILE_NAME);
        let legacy = dir.join(LEGACY_LOCKFILE_NAME);
        let path = if primary.is_file() {
            primary
        } else if legacy.is_file() {
            eprintln!(
                "warning: legacy lockfile '{}' is deprecated; run 'veyxon pkg install' to generate '{}'.",
                legacy.display(),
                LOCKFILE_NAME
            );
            legacy
        } else {
            primary
        };
        let raw = fs::read_to_string(&path).map_err(|e| {
            PkgError::new(
                "PKG013",
                format!("Could not read lockfile '{}': {}", path.display(), e),
                "Run 'veyxon pkg install' to generate veyxon.lock.",
            )
        })?;
        let lock: Lockfile = toml::from_str(&raw).map_err(|e| {
            PkgError::new(
                "PKG013",
                format!("Corrupted lockfile '{}': {}", path.display(), e),
                "Run 'veyxon pkg update' to regenerate veyxon.lock.",
            )
        })?;
        if lock.version != LOCKFILE_VERSION {
            return Err(PkgError::new(
                "PKG013",
                format!(
                    "Unsupported lockfile version {} (expected {}).",
                    lock.version, LOCKFILE_VERSION
                ),
                "Run 'veyxon pkg update' to upgrade veyxon.lock.",
            ));
        }
        lock.validate()?;
        Ok(lock)
    }

    pub fn to_toml_string(&self) -> PkgResult<String> {
        toml::to_string_pretty(self).map_err(|e| {
            PkgError::new(
                "PKG013",
                format!("Failed to serialize lockfile: {}", e),
                "Check lockfile data.",
            )
        })
    }

    pub fn save_if_changed(&self, dir: &Path) -> PkgResult<bool> {
        let path = dir.join(LOCKFILE_NAME);
        let serialized = self.to_toml_string()?;
        if path.is_file() {
            if let Ok(existing) = fs::read_to_string(&path) {
                if existing == serialized {
                    return Ok(false);
                }
            }
        }
        write_file_atomic(&path, serialized.as_bytes())?;
        Ok(true)
    }

    pub fn matches_manifest_roots(&self, manifest: &Manifest) -> bool {
        let mut expected: Vec<String> = manifest.dependencies.keys().cloned().collect();
        expected.sort();
        let mut actual = self.root_dependencies.clone();
        actual.sort();
        expected == actual
    }

    fn validate(&self) -> PkgResult<()> {
        use crate::manifest::validate_package_name;
        use semver::Version;
        use std::collections::{HashMap, HashSet};

        let mut packages = HashMap::new();
        for pkg in &self.packages {
            validate_package_name(&pkg.name)?;
            Version::parse(&pkg.version).map_err(|e| {
                PkgError::new(
                    "PKG013",
                    format!("Invalid locked version '{}': {e}", pkg.version),
                    "Regenerate veyxon.lock.",
                )
            })?;
            let checksum = pkg.checksum.strip_prefix("sha256:").ok_or_else(|| {
                PkgError::new(
                    "PKG013",
                    format!("Invalid checksum '{}' in veyxon.lock.", pkg.checksum),
                    "Use sha256:<64 lowercase hex characters>.",
                )
            })?;
            validate_sha256_hex(checksum).map_err(|e| {
                PkgError::new(
                    "PKG013",
                    format!("Invalid checksum in veyxon.lock: {e}"),
                    "Use sha256:<64 lowercase hex characters>.",
                )
            })?;
            if pkg
                .source
                .strip_prefix("path+")
                .is_some_and(|p| !safe_relative_path(p))
                || pkg
                    .source
                    .strip_prefix("registry+")
                    .is_some_and(str::is_empty)
                || (!pkg.source.starts_with("path+") && !pkg.source.starts_with("registry+"))
            {
                return Err(PkgError::new(
                    "PKG013",
                    format!(
                        "Invalid source '{}' for locked package '{}'.",
                        pkg.source, pkg.name
                    ),
                    "Use path+<relative path> or registry+<registry name>.",
                ));
            }
            if packages.insert(pkg.name.as_str(), pkg).is_some() {
                return Err(PkgError::new(
                    "PKG013",
                    format!("Duplicate package '{}' in veyxon.lock.", pkg.name),
                    "Each package name must appear exactly once.",
                ));
            }
            match (&pkg.key_id, &pkg.signature) {
                (Some(key_id), Some(signature))
                    if !key_id.is_empty()
                        && key_id.len() <= 128
                        && !key_id.chars().any(char::is_control)
                        && signature.len() == 128
                        && signature
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) => {}
                (None, None) => {}
                _ => {
                    return Err(PkgError::new(
                        "PKG013",
                        format!("Invalid or incomplete signature metadata for '{}'.", pkg.name),
                        "Use a bounded key ID and a 128-character lowercase Ed25519 signature, or omit both for an unsigned development registry.",
                    ));
                }
            }
            let mut deps = HashSet::new();
            for dep in &pkg.dependencies {
                validate_package_name(dep)?;
                if !deps.insert(dep) {
                    return Err(PkgError::new(
                        "PKG013",
                        format!("Duplicate dependency '{}' for '{}'.", dep, pkg.name),
                        "Remove duplicate dependency edges.",
                    ));
                }
            }
        }
        let mut roots = HashSet::new();
        for root in &self.root_dependencies {
            validate_package_name(root)?;
            if !roots.insert(root) {
                return Err(PkgError::new(
                    "PKG013",
                    format!("Duplicate root dependency '{}' in veyxon.lock.", root),
                    "Remove duplicate root dependencies.",
                ));
            }
            if !packages.contains_key(root.as_str()) {
                return Err(PkgError::new(
                    "PKG013",
                    format!("Root dependency '{}' is missing from veyxon.lock.", root),
                    "Run 'veyxon pkg update'.",
                ));
            }
        }
        for pkg in &self.packages {
            for dep in &pkg.dependencies {
                if !packages.contains_key(dep.as_str()) {
                    return Err(PkgError::new(
                        "PKG013",
                        format!(
                            "Locked dependency '{}' required by '{}' is missing.",
                            dep, pkg.name
                        ),
                        "Run 'veyxon pkg update'.",
                    ));
                }
            }
        }
        let mut reachable = HashSet::new();
        let mut pending = self.root_dependencies.clone();
        while let Some(name) = pending.pop() {
            if reachable.insert(name.clone()) {
                pending.extend(packages[name.as_str()].dependencies.iter().cloned());
            }
        }
        if reachable.len() != packages.len() {
            return Err(PkgError::new(
                "PKG013",
                "veyxon.lock contains packages unreachable from its root dependencies.",
                "Run 'veyxon pkg update'.",
            ));
        }
        Ok(())
    }
}

fn relative_path(from: &Path, to: &Path) -> Option<std::path::PathBuf> {
    let a: Vec<_> = from.components().collect();
    let b: Vec<_> = to.components().collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    if common == 0
        && (a
            .first()
            .is_some_and(|c| matches!(c, std::path::Component::Prefix(_)))
            || b.first()
                .is_some_and(|c| matches!(c, std::path::Component::Prefix(_))))
    {
        return None;
    }
    let mut out = std::path::PathBuf::new();
    for c in &a[common..] {
        if matches!(c, std::path::Component::Normal(_)) {
            out.push("..");
        }
    }
    for c in &b[common..] {
        if let std::path::Component::Normal(s) = c {
            out.push(s);
        }
    }
    Some(out)
}

fn safe_relative_path(raw: &str) -> bool {
    if raw.is_empty()
        || raw.contains('\0')
        || raw.contains('\\')
        || raw.starts_with('/')
        || (raw.len() >= 2 && raw.as_bytes()[0].is_ascii_alphabetic() && raw.as_bytes()[1] == b':')
    {
        return false;
    }
    raw.split('/').all(|c| !c.is_empty() && c != ".")
}

pub fn install_project(
    project_root: &Path,
    cache: &PackageCache,
) -> PkgResult<(ResolvedGraph, bool)> {
    let manifest = Manifest::load_from_dir(project_root)?;
    let lock_path = project_root.join(LOCKFILE_NAME);

    if lock_path.is_file() {
        let existing = Lockfile::load_from_dir(project_root)?;
        if existing.matches_manifest_roots(&manifest) {
            hydrate_missing_cache_from_lockfile(project_root, &manifest, &existing, cache)?;
            verify_lockfile_against_project(project_root, &manifest, &existing, cache)?;
            let graph = graph_from_lockfile(project_root, &manifest, &existing, cache)?;
            return Ok((graph, false));
        }
    }

    let graph = resolve_dependencies(project_root, &manifest, cache)?;
    let lockfile = Lockfile::from_resolved(&graph, project_root)?;
    let wrote = lockfile.save_if_changed(project_root)?;
    Ok((graph, wrote))
}

fn hydrate_missing_cache_from_lockfile(
    project_root: &Path,
    manifest: &Manifest,
    lockfile: &Lockfile,
    cache: &PackageCache,
) -> PkgResult<()> {
    let mut registries = BTreeMap::new();
    for (name, cfg) in &manifest.registries {
        registries.insert(
            name.clone(),
            LocalRegistry::from_config(name, cfg, project_root)?,
        );
    }

    for pkg in &lockfile.packages {
        let Some(reg_name) = pkg.source.strip_prefix("registry+") else {
            continue;
        };
        let expected_sha = pkg.checksum.strip_prefix("sha256:").ok_or_else(|| {
            PkgError::new(
                "PKG009",
                format!("Invalid checksum '{}' in veyxon.lock.", pkg.checksum),
                "Checksum must start with 'sha256:'.",
            )
        })?;
        let reg = registries.get(reg_name).ok_or_else(|| {
            PkgError::new(
                "PKG007",
                format!(
                    "Registry '{}' referenced in veyxon.lock is not configured.",
                    reg_name
                ),
                "Add [registries.<name>] to veyxon.toml.",
            )
        })?;
        let keyring = reg.load_keyring()?;
        let index = reg.load_package_index(&pkg.name)?;
        let entry = index
            .versions
            .iter()
            .find(|v| v.version == pkg.version)
            .ok_or_else(|| {
                PkgError::new(
                    "PKG007",
                    format!(
                        "Locked version '{}@{}' no longer exists in registry '{}'.",
                        pkg.name, pkg.version, reg_name
                    ),
                    "Run 'veyxon pkg update' to resolve an available version.",
                )
            })?;
        if entry.sha256 != expected_sha {
            return Err(PkgError::new(
                "PKG009",
                format!(
                    "Registry checksum for '{}@{}' ({}) does not match veyxon.lock ({}).",
                    pkg.name, pkg.version, entry.sha256, expected_sha
                ),
                "Do not install packages whose registry checksum changed unexpectedly.",
            ));
        }
        reg.verify_entry_signature(&pkg.name, entry, &keyring)?;
        let cached = cache.tarball_path(expected_sha);
        let cached_valid =
            cached.is_file() && sha256_file(&cached).ok().as_deref() == Some(expected_sha);
        if !cached_valid {
            let tb_src = reg.resolve_tarball_path(&entry.tarball)?;
            cache.store_verified_tarball(&tb_src, expected_sha)?;
        }
        cache.ensure_extracted(&pkg.name, &pkg.version, expected_sha)?;
    }
    Ok(())
}

fn graph_from_lockfile(
    project_root: &Path,
    manifest: &Manifest,
    lockfile: &Lockfile,
    cache: &PackageCache,
) -> PkgResult<ResolvedGraph> {
    let mut packages = BTreeMap::new();
    for pkg in &lockfile.packages {
        let expected_sha = pkg
            .checksum
            .strip_prefix("sha256:")
            .unwrap_or(&pkg.checksum);
        let (source, package_root) = if let Some(rel) = pkg.source.strip_prefix("path+") {
            let abs = fs::canonicalize(project_root.join(rel)).map_err(|e| {
                PkgError::new(
                    "PKG006",
                    format!(
                        "Missing locked path dependency '{}' at '{}': {}",
                        pkg.name, rel, e
                    ),
                    "Verify the local path dependency exists.",
                )
            })?;
            (
                ResolvedSource::Path {
                    rel_path: rel.to_string(),
                    abs_dir: abs.clone(),
                },
                abs,
            )
        } else {
            let reg_name = pkg.source.strip_prefix("registry+").unwrap_or("default");
            let extracted = cache.extracted_dir(&pkg.name, &pkg.version, expected_sha);
            (
                ResolvedSource::Registry {
                    registry_name: reg_name.to_string(),
                    tarball_rel: String::new(),
                    cached_dir: extracted.clone(),
                    key_id: pkg.key_id.clone(),
                    signature_hex: pkg.signature.clone(),
                },
                extracted,
            )
        };
        let pkg_manifest = Manifest::load_from_dir(&package_root)?;
        if pkg_manifest.package.name != pkg.name || pkg_manifest.package.version != pkg.version {
            return Err(PkgError::new(
                "PKG013",
                format!(
                    "Locked package '{}@{}' does not match package manifest '{}@{}'.",
                    pkg.name, pkg.version, pkg_manifest.package.name, pkg_manifest.package.version
                ),
                "Run 'veyxon pkg update' to regenerate veyxon.lock.",
            ));
        }
        let entry_file = crate::manifest::resolve_package_entry(&package_root, &pkg_manifest)?;
        packages.insert(
            pkg.name.clone(),
            crate::resolver::ResolvedPackage {
                name: pkg.name.clone(),
                version: pkg.version.clone(),
                source,
                checksum_sha256: expected_sha.to_string(),
                entry_file,
                package_root,
                dependencies: pkg.dependencies.clone(),
            },
        );
    }
    let mut root_deps: Vec<String> = manifest.dependencies.keys().cloned().collect();
    root_deps.sort();
    Ok(ResolvedGraph {
        root_name: manifest.package.name.clone(),
        root_version: manifest.package.version.clone(),
        root_deps,
        packages,
    })
}

pub fn update_project(
    project_root: &Path,
    cache: &PackageCache,
) -> PkgResult<(ResolvedGraph, bool)> {
    let manifest = Manifest::load_from_dir(project_root)?;
    let graph = resolve_dependencies(project_root, &manifest, cache)?;
    let lockfile = Lockfile::from_resolved(&graph, project_root)?;
    let wrote = lockfile.save_if_changed(project_root)?;
    Ok((graph, wrote))
}

pub fn verify_project(project_root: &Path, cache: &PackageCache) -> PkgResult<VerifiedProject> {
    let manifest = Manifest::load_from_dir(project_root)?;
    let lockfile = Lockfile::load_from_dir(project_root)?;
    if !lockfile.matches_manifest_roots(&manifest) {
        return Err(PkgError::new(
            "PKG013",
            "veyxon.lock does not match [dependencies] in veyxon.toml.",
            "Run 'veyxon pkg install' or 'veyxon pkg update' to synchronize veyxon.lock.",
        ));
    }
    let (signed_packages, unsigned_dev_packages) =
        verify_lockfile_against_project(project_root, &manifest, &lockfile, cache)?;
    Ok(VerifiedProject {
        lockfile,
        signed_packages,
        unsigned_dev_packages,
    })
}

/// Resolve compiler/LSP targets strictly from an existing verified lockfile.
/// This path never selects versions, downloads packages, or repairs cache data.
pub fn resolve_locked_project(
    project_root: &Path,
    cache: &PackageCache,
) -> PkgResult<ResolvedGraph> {
    let manifest = Manifest::load_from_dir(project_root)?;
    let lockfile = Lockfile::load_from_dir(project_root)?;
    if !lockfile.matches_manifest_roots(&manifest) {
        return Err(PkgError::new(
            "PKG013",
            "veyxon.lock does not match [dependencies] in veyxon.toml.",
            "Run 'veyxon pkg install' or 'veyxon pkg update' to synchronize veyxon.lock.",
        ));
    }
    verify_lockfile_against_project(project_root, &manifest, &lockfile, cache)?;
    graph_from_lockfile(project_root, &manifest, &lockfile, cache)
}

fn validate_dependency_constraints(
    project_root: &Path,
    requester_dir: &Path,
    requester: &str,
    dependencies: &BTreeMap<String, crate::manifest::DependencySpec>,
    lockfile: &Lockfile,
    manifest: &Manifest,
) -> PkgResult<()> {
    use crate::manifest::NormalizedDep;
    use semver::Version;
    for (name, spec) in dependencies {
        let pkg = lockfile
            .packages
            .iter()
            .find(|p| &p.name == name)
            .ok_or_else(|| {
                PkgError::new(
                    "PKG013",
                    format!(
                        "Dependency '{name}' required by '{requester}' is absent from veyxon.lock."
                    ),
                    "Run 'veyxon pkg update'.",
                )
            })?;
        match spec.normalize(name)? {
            NormalizedDep::Path { path } => {
                let expected = fs::canonicalize(requester_dir.join(&path)).map_err(|e| PkgError::new("PKG006", format!("Cannot resolve declared path dependency '{name}' from '{requester}': {e}"), "Restore the path dependency or update the manifest."))?;
                let locked_rel = pkg.source.strip_prefix("path+").ok_or_else(|| {
                    PkgError::new(
                        "PKG013",
                        format!("Locked source for path dependency '{name}' is not a path."),
                        "Run 'veyxon pkg update'.",
                    )
                })?;
                let locked = fs::canonicalize(project_root.join(locked_rel)).map_err(|e| {
                    PkgError::new(
                        "PKG013",
                        format!("Invalid locked path for '{name}': {e}"),
                        "Run 'veyxon pkg update'.",
                    )
                })?;
                if expected != locked {
                    return Err(PkgError::new("PKG013", format!("Locked path for '{name}' does not match the manifest dependency of '{requester}'."), "Run 'veyxon pkg update'."));
                }
                let path_manifest = Manifest::load_from_dir(&locked)?;
                if path_manifest.package.name != pkg.name
                    || path_manifest.package.version != pkg.version
                {
                    return Err(PkgError::new(
                        "PKG013",
                        format!(
                            "Locked package '{}@{}' does not match path manifest '{}@{}'.",
                            pkg.name,
                            pkg.version,
                            path_manifest.package.name,
                            path_manifest.package.version
                        ),
                        "Run 'veyxon pkg update' to regenerate veyxon.lock.",
                    ));
                }
            }
            NormalizedDep::Registry { req, registry, .. } => {
                let reg_name = registry
                    .or_else(|| {
                        if manifest.registries.contains_key("default") {
                            Some("default".to_string())
                        } else if manifest.registries.len() == 1 {
                            manifest.registries.keys().next().cloned()
                        } else {
                            None
                        }
                    })
                    .ok_or_else(|| {
                        PkgError::new(
                            "PKG007",
                            format!("No unique registry is configured for '{name}'."),
                            "Specify the registry in the dependency.",
                        )
                    })?;
                let locked_reg = pkg.source.strip_prefix("registry+").ok_or_else(|| {
                    PkgError::new(
                        "PKG013",
                        format!(
                            "Locked source for registry dependency '{name}' is not a registry."
                        ),
                        "Run 'veyxon pkg update'.",
                    )
                })?;
                let version = Version::parse(&pkg.version).map_err(|e| {
                    PkgError::new(
                        "PKG013",
                        format!("Invalid locked version for '{name}': {e}"),
                        "Run 'veyxon pkg update'.",
                    )
                })?;
                if locked_reg != reg_name || !req.matches(&version) {
                    return Err(PkgError::new("PKG013", format!("Locked version or registry for '{name}' does not satisfy '{requester}'."), "Run 'veyxon pkg update'."));
                }
            }
        }
    }
    Ok(())
}

fn verify_lockfile_against_project(
    project_root: &Path,
    manifest: &Manifest,
    lockfile: &Lockfile,
    cache: &PackageCache,
) -> PkgResult<(usize, usize)> {
    let mut registries = BTreeMap::new();
    for (name, cfg) in &manifest.registries {
        registries.insert(
            name.clone(),
            LocalRegistry::from_config(name, cfg, project_root)?,
        );
    }

    validate_dependency_constraints(
        project_root,
        project_root,
        &manifest.package.name,
        &manifest.dependencies,
        lockfile,
        manifest,
    )?;
    let (mut signed, mut unsigned_dev) = (0, 0);
    for pkg in &lockfile.packages {
        let expected_sha = pkg.checksum.strip_prefix("sha256:").ok_or_else(|| {
            PkgError::new(
                "PKG009",
                format!(
                    "Invalid checksum format '{}' for '{}@{}' in veyxon.lock.",
                    pkg.checksum, pkg.name, pkg.version
                ),
                "Checksum must start with 'sha256:'.",
            )
        })?;

        if let Some(rel) = pkg.source.strip_prefix("path+") {
            let pkg_dir = fs::canonicalize(project_root.join(rel)).map_err(|e| {
                PkgError::new(
                    "PKG013",
                    format!("Invalid locked path '{}' for '{}': {e}", rel, pkg.name),
                    "Check the dependency path and regenerate veyxon.lock.",
                )
            })?;
            let actual_sha = sha256_dir(&pkg_dir)?;
            if actual_sha != expected_sha {
                return Err(PkgError::new(
                    "PKG009",
                    format!(
                        "Integrity check failed for path dependency '{}@{}': expected sha256:{}, got sha256:{}.",
                        pkg.name, pkg.version, expected_sha, actual_sha
                    ),
                    "Run 'veyxon pkg update' if the local dependency was intentionally modified.",
                ));
            }
            let pkg_manifest = Manifest::load_from_dir(&pkg_dir)?;
            let mut declared: Vec<_> = pkg_manifest.dependencies.keys().cloned().collect();
            let mut locked: Vec<_> = pkg.dependencies.clone();
            declared.sort();
            locked.sort();
            if declared != locked {
                return Err(PkgError::new(
                    "PKG013",
                    format!(
                        "Dependency graph for path package '{}' differs from its manifest.",
                        pkg.name
                    ),
                    "Run 'veyxon pkg update'.",
                ));
            }
            validate_dependency_constraints(
                project_root,
                &pkg_dir,
                &pkg.name,
                &pkg_manifest.dependencies,
                lockfile,
                manifest,
            )?;
        } else if let Some(reg_name) = pkg.source.strip_prefix("registry+") {
            let tarball = cache.tarball_path(expected_sha);
            if !tarball.is_file() {
                return Err(PkgError::new(
                    "PKG009",
                    format!(
                        "Missing cached tarball for '{}@{}' (sha256:{}).",
                        pkg.name, pkg.version, expected_sha
                    ),
                    "Run 'veyxon pkg install' to restore cached packages.",
                ));
            }
            let actual_sha = sha256_file(&tarball)?;
            if actual_sha != expected_sha {
                return Err(PkgError::new(
                    "PKG009",
                    format!(
                        "Corrupted cached tarball for '{}@{}': expected {}, got {}.",
                        pkg.name, pkg.version, expected_sha, actual_sha
                    ),
                    "Run 'veyxon pkg cache clean' and 'veyxon pkg install'.",
                ));
            }
            let extracted = cache.verify_extracted(&pkg.name, &pkg.version, expected_sha)?;
            if !extracted.is_dir() {
                return Err(PkgError::new(
                    "PKG009",
                    format!(
                        "Missing extracted package directory for '{}@{}'.",
                        pkg.name, pkg.version
                    ),
                    "Run 'veyxon pkg install'.",
                ));
            }

            let reg = registries.get(reg_name).ok_or_else(|| {
                PkgError::new(
                    "PKG007",
                    format!(
                        "Registry '{}' referenced in veyxon.lock is not configured.",
                        reg_name
                    ),
                    "Add [registries.<name>] to veyxon.toml.",
                )
            })?;
            let keyring = reg.load_keyring()?;
            let index = reg.load_package_index(&pkg.name)?;
            let entry = index
                .versions
                .iter()
                .find(|v| v.version == pkg.version)
                .ok_or_else(|| {
                    PkgError::new(
                        "PKG007",
                        format!(
                            "Locked version '{}@{}' is missing from registry '{}'.",
                            pkg.name, pkg.version, reg_name
                        ),
                        "Run 'veyxon pkg update' to select a published version.",
                    )
                })?;
            let extracted_manifest = Manifest::load_from_dir(&extracted)?;
            if extracted_manifest.package.name != pkg.name
                || extracted_manifest.package.version != pkg.version
                || extracted_manifest.dependencies != entry.dependencies
            {
                return Err(PkgError::new(
                    "PKG009",
                    format!(
                        "Extracted package manifest for '{}@{}' differs from signed registry metadata.",
                        pkg.name, pkg.version
                    ),
                    "Reject package archives that do not match their signed index entry.",
                ));
            }
            if entry.sha256 != expected_sha {
                return Err(PkgError::new(
                    "PKG009",
                    format!(
                        "Registry checksum for '{}@{}' differs from veyxon.lock.",
                        pkg.name, pkg.version
                    ),
                    "Do not use changed registry metadata.",
                ));
            }
            let mut entry_deps: Vec<_> = entry.dependencies.keys().cloned().collect();
            let mut locked_deps = pkg.dependencies.clone();
            entry_deps.sort();
            locked_deps.sort();
            if entry_deps != locked_deps {
                return Err(PkgError::new(
                    "PKG013",
                    format!(
                        "Dependency graph for '{}@{}' differs from the registry index.",
                        pkg.name, pkg.version
                    ),
                    "Run 'veyxon pkg update' to regenerate veyxon.lock.",
                ));
            }
            let extracted_dir = cache.extracted_dir(&pkg.name, &pkg.version, expected_sha);
            validate_dependency_constraints(
                project_root,
                &extracted_dir,
                &pkg.name,
                &entry.dependencies,
                lockfile,
                manifest,
            )?;
            match reg.verify_entry_signature_pinned(
                &pkg.name,
                entry,
                &keyring,
                pkg.key_id.as_deref().zip(pkg.signature.as_deref()),
            )? {
                SignatureCheck::Verified {
                    key_id,
                    signature_hex,
                } => {
                    if pkg.key_id.as_deref() != Some(&key_id)
                        || pkg.signature.as_deref() != Some(&signature_hex)
                    {
                        return Err(PkgError::new(
                            "PKG010",
                            format!(
                                "Signature metadata for '{}@{}' differs from veyxon.lock.",
                                pkg.name, pkg.version
                            ),
                            "Run 'veyxon pkg update' after verifying the registry entry.",
                        ));
                    }
                    signed += 1;
                }
                SignatureCheck::UnsignedDevRegistry => {
                    if pkg.key_id.is_some() || pkg.signature.is_some() {
                        return Err(PkgError::new(
                            "PKG010",
                            format!(
                                "Unexpected signature fields for unsigned package '{}@{}'.",
                                pkg.name, pkg.version
                            ),
                            "Regenerate veyxon.lock.",
                        ));
                    }
                    unsigned_dev += 1;
                }
            }
        } else {
            return Err(PkgError::new(
                "PKG013",
                format!(
                    "Unknown source '{}' in veyxon.lock for '{}'.",
                    pkg.source, pkg.name
                ),
                "Run 'veyxon pkg update' to regenerate veyxon.lock.",
            ));
        }
    }
    Ok((signed, unsigned_dev))
}

pub fn format_dependency_tree(graph: &ResolvedGraph) -> String {
    let mut out = format!("{} v{}\n", graph.root_name, graph.root_version);
    let len = graph.root_deps.len();
    for (idx, dep) in graph.root_deps.iter().enumerate() {
        let is_last = idx + 1 == len;
        append_tree_node(&mut out, graph, dep, "", is_last);
    }
    out
}

fn append_tree_node(
    out: &mut String,
    graph: &ResolvedGraph,
    name: &str,
    prefix: &str,
    is_last: bool,
) {
    let branch = if is_last { "└── " } else { "├── " };
    let child_prefix = if is_last {
        format!("{}    ", prefix)
    } else {
        format!("{}│   ", prefix)
    };
    if let Some(pkg) = graph.packages.get(name) {
        let src_tag = match &pkg.source {
            ResolvedSource::Path { rel_path, .. } => format!("path: {}", rel_path),
            ResolvedSource::Registry { registry_name, .. } => {
                format!("registry: {}", registry_name)
            }
        };
        out.push_str(&format!(
            "{}{}{} v{} ({})\n",
            prefix, branch, pkg.name, pkg.version, src_tag
        ));
        let len = pkg.dependencies.len();
        for (idx, child) in pkg.dependencies.iter().enumerate() {
            append_tree_node(out, graph, child, &child_prefix, idx + 1 == len);
        }
    } else {
        out.push_str(&format!("{}{}{} (unresolved)\n", prefix, branch, name));
    }
}
