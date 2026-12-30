use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use semver::{Version, VersionReq};

use crate::cache::PackageCache;
use crate::crypto::{sha256_dir, sha256_file};
use crate::error::{PkgError, PkgResult};
use crate::manifest::{resolve_package_entry, DependencySpec, Manifest, NormalizedDep};
use crate::registry::{LocalRegistry, RegistryKeyring, RegistryVersionEntry, SignatureCheck};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedSource {
    Path {
        rel_path: String,
        abs_dir: PathBuf,
    },
    Registry {
        registry_name: String,
        tarball_rel: String,
        cached_dir: PathBuf,
        key_id: Option<String>,
        signature_hex: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPackage {
    pub name: String,
    pub version: String,
    pub source: ResolvedSource,
    pub checksum_sha256: String,
    pub entry_file: PathBuf,
    pub package_root: PathBuf,
    pub dependencies: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ResolvedGraph {
    pub root_name: String,
    pub root_version: String,
    pub root_deps: Vec<String>,
    pub packages: BTreeMap<String, ResolvedPackage>,
}

#[derive(Debug, Clone)]
enum DepRequestSource {
    Path(PathBuf, String),
    Registry(String, VersionReq, String),
}

pub fn resolve_dependencies(
    project_root: &Path,
    root_manifest: &Manifest,
    cache: &PackageCache,
) -> PkgResult<ResolvedGraph> {
    let mut registries = BTreeMap::new();
    let mut keyrings = BTreeMap::new();
    // Default: official veyxon-registry repo index (no config needed).
    let mut configured = root_manifest.registries.clone();
    if configured.is_empty() {
        let url = std::env::var("VEYXON_REGISTRY_URL")
            .unwrap_or_else(|_| crate::registry::DEFAULT_REGISTRY_URL.to_string());
        configured.insert(
            "default".to_string(),
            crate::manifest::RegistryConfig {
                url,
                require_signatures: false,
            },
        );
    }
    for (reg_name, reg_cfg) in &configured {
        let reg = LocalRegistry::from_config(reg_name, reg_cfg, project_root)?;
        let kr = reg.load_keyring()?;
        registries.insert(reg_name.clone(), reg);
        keyrings.insert(reg_name.clone(), kr);
    }

    let mut ctx = ResolveContext {
        registries,
        keyrings,
        cache,
        resolved: BTreeMap::new(),
        constraints: HashMap::new(),
        stack: Vec::new(),
    };

    let mut root_deps = Vec::new();
    for (dep_name, spec) in &root_manifest.dependencies {
        root_deps.push(dep_name.clone());
        ctx.resolve_dep(&root_manifest.package.name, project_root, dep_name, spec)?;
    }
    root_deps.sort();

    Ok(ResolvedGraph {
        root_name: root_manifest.package.name.clone(),
        root_version: root_manifest.package.version.clone(),
        root_deps,
        packages: ctx.resolved,
    })
}

struct ResolveContext<'a> {
    registries: BTreeMap<String, LocalRegistry>,
    keyrings: BTreeMap<String, RegistryKeyring>,
    cache: &'a PackageCache,
    resolved: BTreeMap<String, ResolvedPackage>,
    constraints: HashMap<String, Vec<(String, DepRequestSource)>>,
    stack: Vec<String>,
}

impl<'a> ResolveContext<'a> {
    fn resolve_dep(
        &mut self,
        requester: &str,
        requester_dir: &Path,
        dep_name: &str,
        spec: &DependencySpec,
    ) -> PkgResult<()> {
        if let Some(pos) = self.stack.iter().position(|n| n == dep_name) {
            let mut cycle = self.stack[pos..].to_vec();
            cycle.push(dep_name.to_string());
            return Err(PkgError::new(
                "PKG005",
                format!("Circular dependency detected: {}.", cycle.join(" -> ")),
                "Break the dependency cycle between packages.",
            ));
        }

        let norm = spec.normalize(dep_name)?;
        let req_src = match norm {
            NormalizedDep::Path { path } => {
                let joined = requester_dir.join(&path);
                let canon = fs::canonicalize(&joined).map_err(|e| {
                    PkgError::new(
                        "PKG006",
                        format!(
                            "Dependency '{}' (requested by '{}') at path '{}' could not be found: {}",
                            dep_name, requester, path, e
                        ),
                        "Check that the local dependency path exists.",
                    )
                })?;
                DepRequestSource::Path(canon, path)
            }
            NormalizedDep::Registry {
                req,
                req_raw,
                registry,
            } => {
                let reg_name = match registry {
                    Some(r) => r,
                    None => {
                        if self.registries.contains_key("default") {
                            "default".to_string()
                        } else if self.registries.len() == 1 {
                            self.registries.keys().next().unwrap().clone()
                        } else {
                            return Err(PkgError::new(
                                "PKG007",
                                format!(
                                    "Dependency '{}' specifies version '{}' but no registry is configured.",
                                    dep_name, req_raw
                                ),
                                "Add a [registries.default] section to veyxon.toml or use a local { path = \"...\" } dependency.",
                            ));
                        }
                    }
                };
                DepRequestSource::Registry(reg_name, req, req_raw)
            }
        };

        self.constraints
            .entry(dep_name.to_string())
            .or_default()
            .push((requester.to_string(), req_src.clone()));

        if let Some(existing) = self.resolved.get(dep_name).cloned() {
            self.verify_existing_compatibility(dep_name, &existing, requester, &req_src)?;
            return Ok(());
        }

        self.stack.push(dep_name.to_string());
        let res = match req_src {
            DepRequestSource::Path(canon_dir, rel_path) => {
                self.resolve_path_package(dep_name, &canon_dir, &rel_path)
            }
            DepRequestSource::Registry(reg_name, _req, _req_raw) => {
                self.resolve_registry_package(dep_name, &reg_name)
            }
        };
        self.stack.pop();
        res
    }

    fn verify_existing_compatibility(
        &self,
        dep_name: &str,
        existing: &ResolvedPackage,
        requester: &str,
        req_src: &DepRequestSource,
    ) -> PkgResult<()> {
        match (&existing.source, req_src) {
            (ResolvedSource::Path { abs_dir, .. }, DepRequestSource::Path(req_dir, _)) => {
                if abs_dir != req_dir {
                    return Err(PkgError::new(
                        "PKG005",
                        format!(
                            "Conflicting path sources for '{}': already resolved to '{}', but '{}' requires '{}'.",
                            dep_name,
                            abs_dir.display(),
                            requester,
                            req_dir.display()
                        ),
                        "Align both dependencies to point to the same local package path.",
                    ));
                }
                Ok(())
            }
            (
                ResolvedSource::Registry { registry_name, .. },
                DepRequestSource::Registry(req_reg, req, req_raw),
            ) => {
                if registry_name != req_reg {
                    return Err(PkgError::new(
                        "PKG005",
                        format!(
                            "Conflicting registries for '{}': resolved from '{}', but '{}' requires '{}'.",
                            dep_name, registry_name, requester, req_reg
                        ),
                        "Use the same registry for all dependents of a package.",
                    ));
                }
                let ver = Version::parse(&existing.version).map_err(|e| {
                    PkgError::new(
                        "PKG002",
                        format!("Invalid resolved version '{}': {}", existing.version, e),
                        "Check package version.",
                    )
                })?;
                if !req.matches(&ver) {
                    let prior = self
                        .constraints
                        .get(dep_name)
                        .and_then(|v| v.first())
                        .map(|(r, _)| r.as_str())
                        .unwrap_or("another package");
                    return Err(PkgError::new(
                        "PKG005",
                        format!(
                            "Version conflict for '{}': '{}' requires '{}', which is incompatible with resolved '{}' (requested by '{}').",
                            dep_name, requester, req_raw, existing.version, prior
                        ),
                        "Update the incompatible version constraint in veyxon.toml.",
                    ));
                }
                Ok(())
            }
            _ => Err(PkgError::new(
                "PKG005",
                format!(
                    "Conflicting dependency sources for '{}': cannot mix local path and registry sources.",
                    dep_name
                ),
                "Use either path or registry consistently for this package.",
            )),
        }
    }

    fn resolve_path_package(
        &mut self,
        dep_name: &str,
        canon_dir: &Path,
        rel_path: &str,
    ) -> PkgResult<()> {
        let manifest = Manifest::load_from_dir(canon_dir)?;
        if manifest.package.name != dep_name {
            return Err(PkgError::new(
                "PKG002",
                format!(
                    "Package at '{}' is named '{}', expected '{}'.",
                    canon_dir.display(),
                    manifest.package.name,
                    dep_name
                ),
                "Match the dependency key in veyxon.toml to the target package's [package].name.",
            ));
        }
        let entry_file = resolve_package_entry(canon_dir, &manifest)?;
        let checksum = sha256_dir(canon_dir)?;

        let mut child_deps = Vec::new();
        for (child_name, child_spec) in &manifest.dependencies {
            child_deps.push(child_name.clone());
            self.resolve_dep(dep_name, canon_dir, child_name, child_spec)?;
        }
        child_deps.sort();

        self.resolved.insert(
            dep_name.to_string(),
            ResolvedPackage {
                name: dep_name.to_string(),
                version: manifest.package.version.clone(),
                source: ResolvedSource::Path {
                    rel_path: rel_path.replace('\\', "/"),
                    abs_dir: canon_dir.to_path_buf(),
                },
                checksum_sha256: checksum,
                entry_file,
                package_root: canon_dir.to_path_buf(),
                dependencies: child_deps,
            },
        );
        Ok(())
    }

    fn resolve_registry_package(&mut self, dep_name: &str, reg_name: &str) -> PkgResult<()> {
        let reg = self
            .registries
            .get(reg_name)
            .ok_or_else(|| {
                PkgError::new(
                    "PKG007",
                    format!("Registry '{}' is not configured.", reg_name),
                    "Add [registries.<name>] to veyxon.toml.",
                )
            })?
            .clone();
        let keyring = self.keyrings.get(reg_name).cloned().unwrap_or_default();

        let index = reg.load_package_index(dep_name)?;
        let reqs: Vec<(String, VersionReq, String)> = self
            .constraints
            .get(dep_name)
            .into_iter()
            .flatten()
            .filter_map(|(who, src)| match src {
                DepRequestSource::Registry(_, req, raw) => {
                    Some((who.clone(), req.clone(), raw.clone()))
                }
                _ => None,
            })
            .collect();

        let mut candidates: Vec<(Version, &RegistryVersionEntry)> = Vec::new();
        for entry in &index.versions {
            if entry.yanked {
                continue;
            }
            if let Ok(ver) = Version::parse(&entry.version) {
                if reqs.iter().all(|(_, req, _)| req.matches(&ver)) {
                    candidates.push((ver, entry));
                }
            }
        }
        // Highest compatible SemVer first for deterministic selection.
        candidates.sort_by(|a, b| b.0.cmp(&a.0));

        let (_, chosen) = candidates.into_iter().next().ok_or_else(|| {
            let summary: Vec<String> = reqs
                .iter()
                .map(|(w, _, r)| format!("{} ({})", r, w))
                .collect();
            PkgError::new(
                "PKG007",
                format!(
                    "No compatible non-yanked version of '{}' found in registry '{}' for constraints: {}.",
                    dep_name,
                    reg_name,
                    summary.join(", ")
                ),
                "Check available package versions or relax conflicting constraints.",
            )
        })?;

        let sig_info = reg.verify_entry_signature(dep_name, chosen, &keyring)?;
        let tarball_src = reg.resolve_tarball_path(&chosen.tarball)?;
        let actual_sha = sha256_file(&tarball_src)?;
        if actual_sha != chosen.sha256 {
            return Err(PkgError::new(
                "PKG009",
                format!(
                    "Checksum mismatch for '{}@{}' from registry '{}': expected {}, got {}.",
                    dep_name, chosen.version, reg_name, chosen.sha256, actual_sha
                ),
                "The registry tarball is corrupted or tampered with.",
            ));
        }

        self.cache
            .store_verified_tarball(&tarball_src, &chosen.sha256)?;
        let extracted_dir =
            self.cache
                .ensure_extracted(dep_name, &chosen.version, &chosen.sha256)?;

        let pkg_manifest = Manifest::load_from_dir(&extracted_dir)?;
        if pkg_manifest.package.name != dep_name
            || pkg_manifest.package.version != chosen.version
            || pkg_manifest.dependencies != chosen.dependencies
        {
            return Err(PkgError::new(
                "PKG009",
                format!(
                    "Extracted package manifest for '{}@{}' does not match signed registry metadata.",
                    dep_name, chosen.version
                ),
                "Reject packages whose archive manifest differs from its signed index entry.",
            ));
        }
        let entry_file = resolve_package_entry(&extracted_dir, &pkg_manifest)?;

        let mut child_deps = Vec::new();
        for (child_name, child_spec) in &chosen.dependencies {
            child_deps.push(child_name.clone());
            self.resolve_dep(dep_name, &extracted_dir, child_name, child_spec)?;
        }
        child_deps.sort();

        self.resolved.insert(
            dep_name.to_string(),
            ResolvedPackage {
                name: dep_name.to_string(),
                version: chosen.version.clone(),
                source: ResolvedSource::Registry {
                    registry_name: reg_name.to_string(),
                    tarball_rel: chosen.tarball.clone(),
                    cached_dir: extracted_dir.clone(),
                    key_id: match &sig_info {
                        SignatureCheck::Verified { key_id, .. } => Some(key_id.clone()),
                        SignatureCheck::UnsignedDevRegistry => None,
                    },
                    signature_hex: match sig_info {
                        SignatureCheck::Verified { signature_hex, .. } => Some(signature_hex),
                        SignatureCheck::UnsignedDevRegistry => None,
                    },
                },
                checksum_sha256: chosen.sha256.clone(),
                entry_file,
                package_root: extracted_dir,
                dependencies: child_deps,
            },
        );
        Ok(())
    }
}
