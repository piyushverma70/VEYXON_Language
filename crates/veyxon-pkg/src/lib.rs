pub mod archive;
pub mod cache;
pub mod crypto;
pub mod error;
pub mod lockfile;
pub mod manifest;
pub mod registry;
pub mod resolver;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::lockfile::resolve_locked_project;
pub use cache::PackageCache;
pub use error::{PkgError, PkgResult};
pub use lockfile::{
    format_dependency_tree, install_project, update_project, verify_project, Lockfile,
    LOCKFILE_NAME,
};
pub use manifest::{
    find_manifest_dir, init_manifest, resolve_package_entry, validate_package_name, DependencySpec,
    DetailedDependency, Manifest, RegistryConfig, MANIFEST_FILE,
};
pub use registry::{publish_package, publish_package_from, DEFAULT_REGISTRY_URL};
pub use resolver::{resolve_dependencies, ResolvedGraph, ResolvedPackage, ResolvedSource};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageTarget {
    pub name: String,
    pub entry_file: PathBuf,
    pub package_root: PathBuf,
}

pub fn add_dependency(
    project_root: &Path,
    name: &str,
    path: Option<&str>,
    version: Option<&str>,
    registry: Option<&str>,
) -> PkgResult<Manifest> {
    validate_package_name(name)?;
    let mut manifest = Manifest::load_from_dir(project_root)?;
    if manifest.dependencies.contains_key(name) {
        return Err(PkgError::new(
            "PKG004",
            format!("Dependency '{}' is already declared in veyxon.toml.", name),
            "Remove it first with 'veyxon pkg remove' if you want to replace its specification.",
        ));
    }

    let spec = match (path, version) {
        (Some(p), None) => {
            if registry.is_some() {
                return Err(PkgError::new(
                    "PKG002",
                    "Cannot combine --path with --registry.",
                    "Use either --path for a local dependency or --version for a registry dependency.",
                ));
            }
            let dep_dir = project_root.join(p);
            let canon = fs::canonicalize(&dep_dir).map_err(|e| {
                PkgError::new(
                    "PKG006",
                    format!("Local dependency path '{}' does not exist: {}", p, e),
                    "Check the relative path to the local package directory.",
                )
            })?;
            let dep_manifest = Manifest::load_from_dir(&canon)?;
            if dep_manifest.package.name != name {
                return Err(PkgError::new(
                    "PKG002",
                    format!(
                        "Package at '{}' is named '{}', expected '{}'.",
                        p, dep_manifest.package.name, name
                    ),
                    "Use the package's actual [package].name when adding it.",
                ));
            }
            DependencySpec::Detailed(DetailedDependency {
                version: None,
                path: Some(p.replace('\\', "/")),
                registry: None,
            })
        }
        (None, Some(v)) => {
            if let Some(reg) = registry {
                DependencySpec::Detailed(DetailedDependency {
                    version: Some(v.to_string()),
                    path: None,
                    registry: Some(reg.to_string()),
                })
            } else {
                DependencySpec::Simple(v.to_string())
            }
        }
        _ => {
            return Err(PkgError::new(
                "PKG002",
                "Specify either --path <dir> or --version <semver> when adding a dependency.",
                "Example: veyxon pkg add math_utils --path ../math_utils",
            ));
        }
    };

    manifest.dependencies.insert(name.to_string(), spec);
    manifest.save_atomic(project_root)?;
    Ok(manifest)
}

pub fn remove_dependency(project_root: &Path, name: &str) -> PkgResult<Manifest> {
    let mut manifest = Manifest::load_from_dir(project_root)?;
    if manifest.dependencies.remove(name).is_none() {
        return Err(PkgError::new(
            "PKG007",
            format!("Dependency '{}' is not present in veyxon.toml.", name),
            "Run 'veyxon pkg tree' to inspect current dependencies.",
        ));
    }
    manifest.save_atomic(project_root)?;
    Ok(manifest)
}

/// Discover installed/local package entry points for a `.ve` file by locating the nearest ancestor `veyxon.toml`.
pub fn resolve_project_packages(
    entry_file: &Path,
) -> PkgResult<Option<BTreeMap<String, PackageTarget>>> {
    let Some(project_root) = find_manifest_dir(entry_file) else {
        return Ok(None);
    };
    let manifest = Manifest::load_from_dir(&project_root)?;
    if manifest.dependencies.is_empty() && !project_root.join(LOCKFILE_NAME).is_file() {
        return Ok(Some(BTreeMap::new()));
    }
    let cache = PackageCache::from_env()?;
    resolve_project_packages_from_root(&project_root, &cache)
}

/// Same locked resolution path with an explicit cache, useful to embed the
/// package loader without relying on process environment configuration.
pub fn resolve_project_packages_with_cache(
    entry_file: &Path,
    cache: &PackageCache,
) -> PkgResult<Option<BTreeMap<String, PackageTarget>>> {
    let Some(project_root) = find_manifest_dir(entry_file) else {
        return Ok(None);
    };
    resolve_project_packages_from_root(&project_root, cache)
}

fn resolve_project_packages_from_root(
    project_root: &Path,
    cache: &PackageCache,
) -> PkgResult<Option<BTreeMap<String, PackageTarget>>> {
    let manifest = Manifest::load_from_dir(&project_root)?;
    if manifest.dependencies.is_empty() && !project_root.join(LOCKFILE_NAME).is_file() {
        return Ok(Some(BTreeMap::new()));
    }
    let graph = resolve_locked_project(project_root, cache)?;
    let mut out = BTreeMap::new();
    for (name, pkg) in graph.packages {
        out.insert(
            name.clone(),
            PackageTarget {
                name,
                entry_file: pkg.entry_file,
                package_root: pkg.package_root,
            },
        );
    }
    Ok(Some(out))
}
