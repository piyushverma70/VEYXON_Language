use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ed25519_dalek::SigningKey;
use flate2::write::GzEncoder;
use flate2::Compression;
use tar::{Builder, EntryType, Header};
use veyxon_pkg::archive::{create_tar_gz_from_dir, extract_tar_gz_secure};
use veyxon_pkg::cache::PackageCache;
use veyxon_pkg::crypto::{hex_encode, sha256_file, sign_package_metadata};
use veyxon_pkg::lockfile::{
    format_dependency_tree, install_project, update_project, verify_project, LOCKFILE_NAME,
};
use veyxon_pkg::manifest::{init_manifest, DependencySpec, Manifest, RegistryConfig};
use veyxon_pkg::registry::{
    KeyStatus, LocalRegistry, PackageIndex, PackageSignature, RegistryKey, RegistryKeyring,
    RegistryVersionEntry,
};
use veyxon_pkg::resolver::resolve_dependencies;
use veyxon_pkg::{add_dependency, remove_dependency};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "veyxon_pkg_test_{}_{}_{}",
            prefix,
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_vy_pkg(dir: &Path, name: &str, version: &str, deps_toml: &str, code: &str) {
    fs::create_dir_all(dir.join("src")).unwrap();
    let manifest = format!(
        "[package]\nname = \"{}\"\nversion = \"{}\"\nedition = \"1\"\n\n{}\n",
        name, version, deps_toml
    );
    fs::write(dir.join("veyxon.toml"), manifest).unwrap();
    fs::write(dir.join("src").join("lib.ve"), code).unwrap();
}

fn test_signing_key(seed: u8) -> (SigningKey, String) {
    let sk = SigningKey::from_bytes(&[seed; 32]);
    let pk_hex = hex_encode(&sk.verifying_key().to_bytes());
    (sk, pk_hex)
}

fn build_signed_registry(
    reg_dir: &Path,
    key_id: &str,
    sk: &SigningKey,
    pk_hex: &str,
    status: KeyStatus,
    packages: &[(&str, &str, &str, BTreeMap<String, DependencySpec>)],
) {
    fs::create_dir_all(reg_dir.join("index")).unwrap();
    fs::create_dir_all(reg_dir.join("tarballs")).unwrap();

    let keyring = RegistryKeyring {
        keys: vec![RegistryKey {
            key_id: key_id.to_string(),
            algorithm: "ed25519".to_string(),
            public_key_hex: pk_hex.to_string(),
            status,
        }],
    };
    fs::write(
        reg_dir.join("keys.json"),
        serde_json::to_string_pretty(&keyring).unwrap(),
    )
    .unwrap();

    let mut by_name: BTreeMap<String, Vec<RegistryVersionEntry>> = BTreeMap::new();
    let stage = reg_dir.join("_pkg_src");
    for (name, ver, code, deps) in packages {
        let pkg_dir = stage.join(format!("{}-{}", name, ver));
        let _ = fs::remove_dir_all(&pkg_dir);
        fs::create_dir_all(pkg_dir.join("src")).unwrap();
        let m = Manifest {
            package: veyxon_pkg::manifest::PackageSection {
                name: (*name).to_string(),
                version: (*ver).to_string(),
                edition: "1".to_string(),
                entry: None,
                description: None,
                authors: Vec::new(),
                license: None,
                repository: None,
            },
            dependencies: deps.clone(),
            registries: BTreeMap::new(),
            permissions: Default::default(),
        };
        m.save_atomic(&pkg_dir).unwrap();
        fs::write(pkg_dir.join("src").join("lib.ve"), code).unwrap();

        let rel_tb = format!("tarballs/{}-{}.tar.gz", name, ver);
        let tb_path = reg_dir.join(&rel_tb);
        create_tar_gz_from_dir(&pkg_dir, &tb_path).unwrap();
        let sha = sha256_file(&tb_path).unwrap();
        let sig_hex = sign_package_metadata(sk, name, ver, &sha, &rel_tb, false, deps);

        by_name
            .entry((*name).to_string())
            .or_default()
            .push(RegistryVersionEntry {
                version: (*ver).to_string(),
                repository: None,
                tarball: rel_tb,
                sha256: sha,
                yanked: false,
                dependencies: deps.clone(),
                signatures: vec![PackageSignature {
                    key_id: key_id.to_string(),
                    ed25519_sig_hex: sig_hex,
                }],
            });
    }
    let _ = fs::remove_dir_all(&stage);

    for (name, versions) in by_name {
        let index = PackageIndex {
            name: name.clone(),
            versions,
        };
        fs::write(
            reg_dir.join("index").join(format!("{}.json", name)),
            serde_json::to_string_pretty(&index).unwrap(),
        )
        .unwrap();
    }
}

#[test]
fn init_and_manifest_validation_rejects_bad_fields() {
    let tmp = TempDir::new("init");
    let m = init_manifest(&tmp.path, Some("hello_app")).unwrap();
    assert_eq!(m.package.name, "hello_app");
    assert_eq!(m.package.version, "0.1.0");
    assert_eq!(m.package.edition, "1");

    // Duplicate init must fail.
    assert!(init_manifest(&tmp.path, Some("hello_app")).is_err());

    // Unknown field must be rejected.
    let bad_unknown =
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"1\"\nunknown_field = 123\n";
    assert!(Manifest::parse_str(bad_unknown, Path::new("veyxon.toml")).is_err());

    // Reserved stdlib name must be rejected.
    let bad_reserved = "[package]\nname = \"math\"\nversion = \"0.1.0\"\nedition = \"1\"\n";
    assert!(Manifest::parse_str(bad_reserved, Path::new("veyxon.toml")).is_err());

    // Mixing path and version must be rejected.
    let bad_mix = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"1\"\n[dependencies]\nfoo = { path = \"../foo\", version = \"^1.0\" }\n";
    assert!(Manifest::parse_str(bad_mix, Path::new("veyxon.toml")).is_err());
}

#[test]
fn local_dependencies_add_remove_install_tree_verify_and_module_load() {
    let tmp = TempDir::new("local_deps");
    let cache = PackageCache::new(tmp.path.join("cache"));

    let base_dir = tmp.path.join("base_math");
    write_vy_pkg(
        &base_dir,
        "base_math",
        "0.2.0",
        "",
        "function square(x)\n    return x * x\nend\n",
    );

    let utils_dir = tmp.path.join("math_utils");
    write_vy_pkg(
        &utils_dir,
        "math_utils",
        "0.1.0",
        "[dependencies]\nbase_math = { path = \"../base_math\" }",
        "use base_math\nfunction add_sq(a, b)\n    return square(a) + square(b)\nend\n",
    );

    let app_dir = tmp.path.join("my_app");
    fs::create_dir_all(&app_dir).unwrap();
    init_manifest(&app_dir, Some("my_app")).unwrap();
    add_dependency(&app_dir, "math_utils", Some("../math_utils"), None, None).unwrap();

    // Install once -> creates veyxon.lock
    let (graph, wrote1) = install_project(&app_dir, &cache).unwrap();
    assert!(wrote1);
    assert_eq!(graph.packages.len(), 2);
    assert!(app_dir.join(LOCKFILE_NAME).is_file());
    let pristine_lock = fs::read_to_string(app_dir.join(LOCKFILE_NAME)).unwrap();
    assert!(pristine_lock.contains("source = \"path+../math_utils\""));
    fs::write(
        app_dir.join(LOCKFILE_NAME),
        pristine_lock.replace("path+../math_utils", "path+../../outside"),
    )
    .unwrap();
    assert!(verify_project(&app_dir, &cache).is_err());
    fs::write(app_dir.join(LOCKFILE_NAME), &pristine_lock).unwrap();
    let mut wrong_version = veyxon_pkg::Lockfile::load_from_dir(&app_dir).unwrap();
    wrong_version
        .packages
        .iter_mut()
        .find(|package| package.name == "math_utils")
        .unwrap()
        .version = "99.0.0".to_string();
    wrong_version.save_if_changed(&app_dir).unwrap();
    assert!(verify_project(&app_dir, &cache).is_err());
    fs::write(app_dir.join(LOCKFILE_NAME), &pristine_lock).unwrap();

    // Tree formatting shows direct & transitive deps.
    let tree = format_dependency_tree(&graph);
    assert!(tree.contains("my_app v0.1.0"));
    assert!(tree.contains("math_utils v0.1.0"));
    assert!(tree.contains("base_math v0.2.0"));

    // Repeated install does not rewrite veyxon.lock
    let (_, wrote2) = install_project(&app_dir, &cache).unwrap();
    assert!(!wrote2);

    // Verify succeeds
    verify_project(&app_dir, &cache).unwrap();

    // Module resolution discovers both direct and transitive package entry files.
    let main_vy = app_dir.join("main.ve");
    fs::write(&main_vy, "use math_utils\nshow add_sq(3, 4)\n").unwrap();
    let resolved_pkgs = veyxon_pkg::resolve_project_packages(&main_vy)
        .unwrap()
        .unwrap();
    assert!(resolved_pkgs.contains_key("math_utils"));
    assert!(resolved_pkgs.contains_key("base_math"));

    // Tampering with local dependency fails verify_project
    fs::write(
        base_dir.join("src").join("lib.ve"),
        "function square(x)\n    return x\nend\n",
    )
    .unwrap();
    assert!(verify_project(&app_dir, &cache).is_err());

    // Remove dependency
    remove_dependency(&app_dir, "math_utils").unwrap();
    let m_after = Manifest::load_from_dir(&app_dir).unwrap();
    assert!(!m_after.dependencies.contains_key("math_utils"));
}

#[test]
fn detects_circular_dependencies_and_version_conflicts() {
    let tmp = TempDir::new("cycles_conflicts");
    let cache = PackageCache::new(tmp.path.join("cache"));

    // Circular local dependencies: pkg_a -> pkg_b -> pkg_a
    let pkg_a = tmp.path.join("pkg_a");
    let pkg_b = tmp.path.join("pkg_b");
    write_vy_pkg(
        &pkg_a,
        "pkg_a",
        "0.1.0",
        "[dependencies]\npkg_b = { path = \"../pkg_b\" }",
        "function fa()\n    return 1\nend\n",
    );
    write_vy_pkg(
        &pkg_b,
        "pkg_b",
        "0.1.0",
        "[dependencies]\npkg_a = { path = \"../pkg_a\" }",
        "function fb()\n    return 2\nend\n",
    );
    let m_a = Manifest::load_from_dir(&pkg_a).unwrap();
    let err = resolve_dependencies(&pkg_a, &m_a, &cache).unwrap_err();
    assert_eq!(err.code, "PKG005");
    assert!(err.message.contains("Circular dependency"));

    // Registry version conflict: app wants core ^1.0 and helper wants core ^2.0
    let (sk, pk_hex) = test_signing_key(7);
    let reg_dir = tmp.path.join("reg");
    let mut helper_deps = BTreeMap::new();
    helper_deps.insert(
        "core_lib".to_string(),
        DependencySpec::Simple("^2.0.0".to_string()),
    );
    build_signed_registry(
        &reg_dir,
        "key-1",
        &sk,
        &pk_hex,
        KeyStatus::Active,
        &[
            (
                "core_lib",
                "1.2.1",
                "function c()\n    return 1\nend\n",
                BTreeMap::new(),
            ),
            (
                "core_lib",
                "2.0.0",
                "function c()\n    return 2\nend\n",
                BTreeMap::new(),
            ),
            (
                "helper_lib",
                "1.0.0",
                "use core_lib\nfunction h()\n    return c()\nend\n",
                helper_deps,
            ),
        ],
    );

    let app_dir = tmp.path.join("conflict_app");
    fs::create_dir_all(&app_dir).unwrap();
    let reg_url = reg_dir.display().to_string().replace('\\', "/");
    fs::write(
        app_dir.join("veyxon.toml"),
        format!(
            "[package]\nname = \"conflict_app\"\nversion = \"0.1.0\"\nedition = \"1\"\n\n[dependencies]\ncore_lib = \"^1.0.0\"\nhelper_lib = \"^1.0.0\"\n\n[registries.default]\nurl = \"{}\"\nrequire_signatures = true\n",
            reg_url
        ),
    )
    .unwrap();
    let app_manifest = Manifest::load_from_dir(&app_dir).unwrap();
    let err = resolve_dependencies(&app_dir, &app_manifest, &cache).unwrap_err();
    assert_eq!(err.code, "PKG005");
    assert!(err.message.contains("Version conflict"));
}

#[test]
fn signed_registry_resolution_update_revocation_and_cache_recovery() {
    let tmp = TempDir::new("signed_reg");
    let cache = PackageCache::new(tmp.path.join("cache"));
    let (sk, pk_hex) = test_signing_key(42);
    let reg_dir = tmp.path.join("reg");

    build_signed_registry(
        &reg_dir,
        "main-key",
        &sk,
        &pk_hex,
        KeyStatus::Active,
        &[
            (
                "greeter",
                "1.0.0",
                "function greet()\n    return \"hi v1\"\nend\n",
                BTreeMap::new(),
            ),
            (
                "greeter",
                "1.2.1",
                "function greet()\n    return \"hi v1.2\"\nend\n",
                BTreeMap::new(),
            ),
        ],
    );

    let app_dir = tmp.path.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let reg_url = reg_dir.display().to_string().replace('\\', "/");
    fs::write(
        app_dir.join("veyxon.toml"),
        format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"1\"\n\n[dependencies]\ngreeter = \"^1.0.0\"\n\n[registries.default]\nurl = \"{}\"\nrequire_signatures = true\n",
            reg_url
        ),
    )
    .unwrap();

    let (graph, wrote) = install_project(&app_dir, &cache).unwrap();
    assert!(wrote);
    assert_eq!(graph.packages["greeter"].version, "1.2.1");
    verify_project(&app_dir, &cache).unwrap();
    let registry_index: PackageIndex =
        serde_json::from_slice(&fs::read(reg_dir.join("index/greeter.json")).unwrap()).unwrap();
    let registry_archive = reg_dir.join(
        &registry_index
            .versions
            .iter()
            .find(|entry| entry.version == "1.2.1")
            .unwrap()
            .tarball,
    );
    let registry_archive_bytes = fs::read(&registry_archive).unwrap();
    fs::remove_file(&registry_archive).unwrap();
    assert!(install_project(&app_dir, &cache).is_ok()); // verified cached tarball is sufficient
    fs::write(&registry_archive, registry_archive_bytes).unwrap();
    let manifest_path = app_dir.join("veyxon.toml");
    let manifest_bytes = fs::read(&manifest_path).unwrap();
    let manifest_text = String::from_utf8(manifest_bytes.clone()).unwrap();
    fs::write(
        &manifest_path,
        manifest_text
            .split("\n[registries.default]")
            .next()
            .unwrap(),
    )
    .unwrap();
    assert!(verify_project(&app_dir, &cache).is_err()); // configured registry is mandatory
    fs::write(&manifest_path, &manifest_bytes).unwrap();

    let index_path = reg_dir.join("index/greeter.json");
    let index_bytes = fs::read(&index_path).unwrap();
    let mut index: PackageIndex = serde_json::from_slice(&index_bytes).unwrap();
    index.versions.clear();
    fs::write(&index_path, serde_json::to_vec(&index).unwrap()).unwrap();
    assert!(verify_project(&app_dir, &cache).is_err()); // locked version must exist
    fs::write(&index_path, &index_bytes).unwrap();
    let keyring_path = reg_dir.join("keys.json");
    let keyring_bytes = fs::read(&keyring_path).unwrap();
    fs::write(
        &keyring_path,
        serde_json::to_vec(&RegistryKeyring::default()).unwrap(),
    )
    .unwrap();
    assert!(verify_project(&app_dir, &cache).is_err()); // signature key cannot be skipped
    fs::write(&keyring_path, &keyring_bytes).unwrap();
    let main_vy = app_dir.join("main.ve");
    fs::write(&main_vy, "use greeter\n").unwrap();
    let locked_targets = veyxon_pkg::resolve_project_packages_with_cache(&main_vy, &cache)
        .unwrap()
        .unwrap();
    assert_eq!(
        Manifest::load_from_dir(&locked_targets["greeter"].package_root)
            .unwrap()
            .package
            .version,
        "1.2.1"
    );

    // Existing extracted files are untrusted and verify is read-only.
    let extracted = &graph.packages["greeter"].package_root;
    fs::write(
        extracted.join("src/lib.ve"),
        "function greet()\n return \"tampered\"\nend\n",
    )
    .unwrap();
    assert!(verify_project(&app_dir, &cache).is_err());
    assert!(veyxon_pkg::resolve_project_packages_with_cache(&main_vy, &cache).is_err());
    fs::write(
        extracted.join("src/lib.ve"),
        "function greet()\n    return \"hi v1.2\"\nend\n",
    )
    .unwrap();
    assert!(verify_project(&app_dir, &cache).is_ok());
    fs::write(extracted.join("injected.ve"), "show 1\n").unwrap();
    assert!(verify_project(&app_dir, &cache).is_err());
    fs::remove_file(extracted.join("injected.ve")).unwrap();
    fs::remove_file(extracted.join("src/lib.ve")).unwrap();
    assert!(verify_project(&app_dir, &cache).is_err());
    install_project(&app_dir, &cache).unwrap();
    assert_eq!(
        fs::read_to_string(extracted.join("src/lib.ve")).unwrap(),
        "function greet()\n    return \"hi v1.2\"\nend\n"
    );
    fs::remove_dir_all(extracted).unwrap();
    let concurrent: Vec<_> = (0..8)
        .map(|_| {
            let cache = cache.clone();
            let sha = graph.packages["greeter"].checksum_sha256.clone();
            std::thread::spawn(move || cache.ensure_extracted("greeter", "1.2.1", &sha))
        })
        .collect();
    for worker in concurrent {
        assert!(worker.join().unwrap().is_ok());
    }

    // Update when a new compatible 1.3.0 is published
    let old_index_path = reg_dir.join("index/greeter.json");
    let old_index: PackageIndex =
        serde_json::from_slice(&fs::read(&old_index_path).unwrap()).unwrap();
    let old_1_2 = old_index
        .versions
        .iter()
        .find(|entry| entry.version == "1.2.1")
        .unwrap()
        .clone();
    let old_tarball_path = reg_dir.join(&old_1_2.tarball);
    let old_tarball_bytes = fs::read(&old_tarball_path).unwrap();
    build_signed_registry(
        &reg_dir,
        "main-key",
        &sk,
        &pk_hex,
        KeyStatus::Active,
        &[
            (
                "greeter",
                "1.0.0",
                "function greet()\n    return \"hi v1\"\nend\n",
                BTreeMap::new(),
            ),
            (
                "greeter",
                "1.2.1",
                "function greet()\n    return \"hi v1.2\"\nend\n",
                BTreeMap::new(),
            ),
            (
                "greeter",
                "1.3.0",
                "function greet()\n    return \"hi v1.3\"\nend\n",
                BTreeMap::new(),
            ),
        ],
    );
    // Keep the already-published version byte-for-byte stable while adding 1.3.0.
    fs::write(&old_tarball_path, old_tarball_bytes).unwrap();
    let mut new_index: PackageIndex =
        serde_json::from_slice(&fs::read(&old_index_path).unwrap()).unwrap();
    *new_index
        .versions
        .iter_mut()
        .find(|entry| entry.version == "1.2.1")
        .unwrap() = old_1_2;
    fs::write(
        &old_index_path,
        serde_json::to_vec_pretty(&new_index).unwrap(),
    )
    .unwrap();
    let pinned = veyxon_pkg::resolve_project_packages_with_cache(&main_vy, &cache)
        .unwrap()
        .unwrap();
    assert_eq!(
        Manifest::load_from_dir(&pinned["greeter"].package_root)
            .unwrap()
            .package
            .version,
        "1.2.1"
    );
    fs::write(
        app_dir.join("veyxon.toml"),
        fs::read_to_string(app_dir.join("veyxon.toml"))
            .unwrap()
            .replace("^1.0.0", "^2.0.0"),
    )
    .unwrap();
    assert!(veyxon_pkg::resolve_project_packages_with_cache(&main_vy, &cache).is_err());
    fs::write(
        app_dir.join("veyxon.toml"),
        fs::read_to_string(app_dir.join("veyxon.toml"))
            .unwrap()
            .replace("^2.0.0", "^1.0.0"),
    )
    .unwrap();
    let (updated, wrote_upd) = update_project(&app_dir, &cache).unwrap();
    assert!(wrote_upd);
    assert_eq!(updated.packages["greeter"].version, "1.3.0");

    // Corrupt cached tarball -> verify fails, cache clean + install recovers!
    let sha = &updated.packages["greeter"].checksum_sha256;
    let cached_tb = cache.tarball_path(sha);
    fs::write(&cached_tb, b"corrupted bytes").unwrap();
    assert!(verify_project(&app_dir, &cache).is_err());
    cache.clean().unwrap();
    let (_, _) = install_project(&app_dir, &cache).unwrap();
    verify_project(&app_dir, &cache).unwrap();

    // Revoking the signing key must cause verify & resolution to fail!
    let revoked_path = reg_dir.join("keys.json");
    let mut revoked: RegistryKeyring =
        serde_json::from_slice(&fs::read(&revoked_path).unwrap()).unwrap();
    revoked.keys[0].status = KeyStatus::Revoked;
    fs::write(&revoked_path, serde_json::to_vec(&revoked).unwrap()).unwrap();
    let err = verify_project(&app_dir, &cache).unwrap_err();
    assert_eq!(err.code, "PKG010");
    assert!(err.message.contains("REVOKED"));
}

#[test]
fn rejects_malicious_lockfile_graphs_and_signed_registry_metadata_tampering() {
    let tmp = TempDir::new("lock_metadata");
    let cache = PackageCache::new(tmp.path.join("cache"));
    assert_eq!(
        cache.tarball_path("../outside").file_name().unwrap(),
        "invalid-sha256.tar.gz"
    );
    assert!(cache
        .extracted_dir("../outside", "../../version", "../digest")
        .starts_with(cache.extracted_root()));
    for path in [
        "../escape.tar.gz",
        "/absolute.tar.gz",
        "C:drive.tar.gz",
        "a//b",
        "a\\b",
    ] {
        assert!(veyxon_pkg::registry::validate_tarball_rel_path(path).is_err());
    }
    let locks = [
        r#"version = 1
root_dependencies = ["dep"]
[[package]]
name = "../escape"
version = "1.0.0"
source = "path+../escape"
checksum = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
"#,
        r#"version = 1
root_dependencies = ["dep"]
[[package]]
name = "dep"
version = "1.0.0"
source = "registry+default"
checksum = "sha256:BAD"
"#,
        r#"version = 1
root_dependencies = ["dep"]
[[package]]
name = "dep"
version = "1.0.0"
source = "registry+default"
checksum = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
dependencies = ["missing"]
"#,
        r#"version = 1
root_dependencies = ["dep"]
[[package]]
name = "dep"
version = "1.0.0"
source = "registry+default"
checksum = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
[[package]]
name = "dep"
version = "1.0.0"
source = "registry+default"
checksum = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
"#,
        r#"version = 1
root_dependencies = ["dep"]
"#,
        r#"version = 1
root_dependencies = ["dep"]
[[package]]
name = "dep"
version = "1.0.0"
source = "registry+default"
checksum = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
[[package]]
name = "orphan"
version = "1.0.0"
source = "registry+default"
checksum = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
"#,
    ];
    for (i, raw) in locks.iter().enumerate() {
        let dir = tmp.path.join(format!("bad_lock_{i}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(LOCKFILE_NAME), raw).unwrap();
        assert!(
            veyxon_pkg::Lockfile::load_from_dir(&dir).is_err(),
            "lock case {i}"
        );
    }

    let (sk, pk_hex) = test_signing_key(91);
    let registry_root = tmp.path.join("signed_registry");
    build_signed_registry(
        &registry_root,
        "test-key",
        &sk,
        &pk_hex,
        KeyStatus::Active,
        &[(
            "signed_pkg",
            "1.0.0",
            "function f()\n return 1\nend\n",
            BTreeMap::new(),
        )],
    );
    let reg = LocalRegistry::from_config(
        "default",
        &RegistryConfig {
            url: registry_root.display().to_string(),
            require_signatures: true,
        },
        &tmp.path,
    )
    .unwrap();
    let keyring = reg.load_keyring().unwrap();
    let mut entry = reg
        .load_package_index("signed_pkg")
        .unwrap()
        .versions
        .remove(0);
    assert!(reg
        .verify_entry_signature("signed_pkg", &entry, &keyring)
        .is_ok());
    let locked_signature = entry.signatures[0].clone();
    let (second_signer, second_public) = test_signing_key(92);
    let second_signature = sign_package_metadata(
        &second_signer,
        "signed_pkg",
        &entry.version,
        &entry.sha256,
        &entry.tarball,
        entry.yanked,
        &entry.dependencies,
    );
    let mut two_keys = keyring.clone();
    two_keys.keys.push(RegistryKey {
        key_id: "second-key".to_string(),
        algorithm: "ed25519".to_string(),
        public_key_hex: second_public,
        status: KeyStatus::Active,
    });
    entry.signatures.insert(
        0,
        PackageSignature {
            key_id: "second-key".to_string(),
            ed25519_sig_hex: second_signature,
        },
    );
    assert!(matches!(
        reg.verify_entry_signature_pinned(
            "signed_pkg",
            &entry,
            &two_keys,
            Some((&locked_signature.key_id, &locked_signature.ed25519_sig_hex)),
        )
        .unwrap(),
        veyxon_pkg::registry::SignatureCheck::Verified { key_id, .. } if key_id == "test-key"
    ));
    entry.signatures[1].ed25519_sig_hex = locked_signature.ed25519_sig_hex.to_ascii_uppercase();
    assert!(matches!(
        reg.verify_entry_signature_pinned(
            "signed_pkg",
            &entry,
            &two_keys,
            Some((&locked_signature.key_id, &locked_signature.ed25519_sig_hex)),
        )
        .unwrap(),
        veyxon_pkg::registry::SignatureCheck::Verified { signature_hex, .. }
            if signature_hex == locked_signature.ed25519_sig_hex
    ));
    entry.signatures.remove(0);
    entry.tarball.push_str(".alternate");
    assert!(reg
        .verify_entry_signature("signed_pkg", &entry, &keyring)
        .is_err());
    entry = reg
        .load_package_index("signed_pkg")
        .unwrap()
        .versions
        .remove(0);
    let first = entry.sha256.chars().next().unwrap();
    entry
        .sha256
        .replace_range(..1, if first == 'b' { "a" } else { "b" });
    assert!(reg
        .verify_entry_signature("signed_pkg", &entry, &keyring)
        .is_err());
    entry = reg
        .load_package_index("signed_pkg")
        .unwrap()
        .versions
        .remove(0);
    entry.version = "1.0.1".to_string();
    assert!(reg
        .verify_entry_signature("signed_pkg", &entry, &keyring)
        .is_err());
    entry = reg
        .load_package_index("signed_pkg")
        .unwrap()
        .versions
        .remove(0);
    entry.yanked = true;
    assert!(reg
        .verify_entry_signature("signed_pkg", &entry, &keyring)
        .is_err());
    entry = reg
        .load_package_index("signed_pkg")
        .unwrap()
        .versions
        .remove(0);
    entry.dependencies.insert(
        "injected".to_string(),
        DependencySpec::Simple("^1.0.0".to_string()),
    );
    assert!(reg
        .verify_entry_signature("signed_pkg", &entry, &keyring)
        .is_err());
    assert!(reg
        .verify_entry_signature("signed_pkg", &entry, &RegistryKeyring::default())
        .is_err());
    let mut unsigned = entry;
    unsigned.signatures.clear();
    assert!(reg
        .verify_entry_signature("signed_pkg", &unsigned, &keyring)
        .is_err());
    let dev_reg = LocalRegistry {
        name: "dev".to_string(),
        root: reg.root.clone(),
        require_signatures: false,
        base_url: None,
    };
    assert!(matches!(
        dev_reg
            .verify_entry_signature("signed_pkg", &unsigned, &keyring)
            .unwrap(),
        veyxon_pkg::registry::SignatureCheck::UnsignedDevRegistry
    ));
}

#[test]
fn atomic_manifest_writes_and_archive_staging_reject_collisions() {
    use std::sync::Arc;
    let tmp = TempDir::new("atomic_archive");
    let target = Arc::new(tmp.path.join("manifest.toml"));
    fs::write(target.as_ref(), b"old").unwrap();
    let threads: Vec<_> = (0..8)
        .map(|i| {
            let target = Arc::clone(&target);
            std::thread::spawn(move || {
                veyxon_pkg::manifest::write_file_atomic(&target, format!("writer-{i}").as_bytes())
                    .unwrap();
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let final_text = fs::read_to_string(target.as_ref()).unwrap();
    assert!((0..8).any(|i| final_text == format!("writer-{i}")));
    assert_eq!(fs::read_dir(&tmp.path).unwrap().count(), 1);

    let archive = tmp.path.join("case-collision.tar.gz");
    write_malicious_tar_gz(&archive, |builder| {
        for name in ["src/Name.ve", "src/name.ve"] {
            let mut header = Header::new_gnu();
            header.set_size(1);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, name, &b"x"[..]).unwrap();
        }
    });
    let dest = tmp.path.join("extracted");
    assert!(extract_tar_gz_secure(&archive, &tmp.path.join("staging"), &dest, None, None).is_err());
    assert!(!dest.exists());
    assert_eq!(fs::read_dir(tmp.path.join("staging")).unwrap().count(), 0);

    let package = tmp.path.join("pkg_src");
    write_vy_pkg(&package, "archive_pkg", "1.0.0", "", "show 1\n");
    let valid = tmp.path.join("valid.tar.gz");
    create_tar_gz_from_dir(&package, &valid).unwrap();
    let existing = tmp.path.join("already_there");
    fs::create_dir_all(&existing).unwrap();
    fs::write(existing.join("sentinel"), b"untouched").unwrap();
    assert!(
        extract_tar_gz_secure(&valid, &tmp.path.join("staging"), &existing, None, None).is_err()
    );
    assert_eq!(fs::read(existing.join("sentinel")).unwrap(), b"untouched");
}

fn write_malicious_tar_gz(out_path: &Path, make_entry: impl FnOnce(&mut Builder<GzEncoder<File>>)) {
    let f = File::create(out_path).unwrap();
    let gz = GzEncoder::new(f, Compression::default());
    let mut builder = Builder::new(gz);
    make_entry(&mut builder);
    let gz = builder.into_inner().unwrap();
    gz.finish().unwrap();
}

#[test]
fn rejects_malicious_archives_traversal_absolute_drive_symlink_duplicate_and_zipbomb() {
    let tmp = TempDir::new("malicious_archives");
    let staging = tmp.path.join("staging");

    // 1. Directory traversal (../)
    let trav = tmp.path.join("traversal.tar.gz");
    write_malicious_tar_gz(&trav, |b| {
        let mut h = Header::new_gnu();
        let data = b"evil";
        h.set_size(data.len() as u64);
        h.set_cksum();
        // Bypass builder path check via raw header name bytes
        h.as_gnu_mut().unwrap().name[..10].copy_from_slice(b"../evil.ve");
        b.append(&h, &data[..]).unwrap();
    });
    let err =
        extract_tar_gz_secure(&trav, &staging, &tmp.path.join("out1"), None, None).unwrap_err();
    assert_eq!(err.code, "PKG011");

    // 2. Absolute path
    let abs = tmp.path.join("abs.tar.gz");
    write_malicious_tar_gz(&abs, |b| {
        let mut h = Header::new_gnu();
        let data = b"evil";
        h.set_size(data.len() as u64);
        h.set_cksum();
        h.as_gnu_mut().unwrap().name[..11].copy_from_slice(b"/etc/passwd");
        b.append(&h, &data[..]).unwrap();
    });
    let err =
        extract_tar_gz_secure(&abs, &staging, &tmp.path.join("out2"), None, None).unwrap_err();
    assert_eq!(err.code, "PKG011");

    // 3. Windows drive path
    let drv = tmp.path.join("drive.tar.gz");
    write_malicious_tar_gz(&drv, |b| {
        let mut h = Header::new_gnu();
        let data = b"evil";
        h.set_size(data.len() as u64);
        h.set_cksum();
        h.as_gnu_mut().unwrap().name[..10].copy_from_slice(b"C:\\evil.ve");
        b.append(&h, &data[..]).unwrap();
    });
    let err =
        extract_tar_gz_secure(&drv, &staging, &tmp.path.join("out3"), None, None).unwrap_err();
    assert_eq!(err.code, "PKG011");

    // 4. Symlink entry
    let sym = tmp.path.join("symlink.tar.gz");
    write_malicious_tar_gz(&sym, |b| {
        let mut h = Header::new_gnu();
        h.set_entry_type(EntryType::Symlink);
        h.set_size(0);
        h.set_cksum();
        b.append_link(&mut h, "link_out", "/etc/passwd").unwrap();
    });
    let err =
        extract_tar_gz_secure(&sym, &staging, &tmp.path.join("out4"), None, None).unwrap_err();
    assert_eq!(err.code, "PKG011");

    // 5. Duplicate archive entries
    let dup = tmp.path.join("dup.tar.gz");
    write_malicious_tar_gz(&dup, |b| {
        let data = b"a";
        let mut h1 = Header::new_gnu();
        h1.set_size(data.len() as u64);
        h1.set_mode(0o644);
        h1.set_cksum();
        b.append_data(&mut h1, "src/lib.ve", &data[..]).unwrap();
        let mut h2 = Header::new_gnu();
        h2.set_size(data.len() as u64);
        h2.set_mode(0o644);
        h2.set_cksum();
        b.append_data(&mut h2, "src/lib.ve", &data[..]).unwrap();
    });
    let err =
        extract_tar_gz_secure(&dup, &staging, &tmp.path.join("out5"), None, None).unwrap_err();
    assert_eq!(err.code, "PKG011");
    assert!(err.message.contains("duplicate"));

    // 6. Decompression ratio (zip bomb): 2 MiB of zeros compresses to ~2 KiB (> 50x)
    let bomb = tmp.path.join("bomb.tar.gz");
    write_malicious_tar_gz(&bomb, |b| {
        let zeros = vec![0u8; 2 * 1024 * 1024];
        let mut h = Header::new_gnu();
        h.set_size(zeros.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append_data(&mut h, "big.bin", &zeros[..]).unwrap();
    });
    let err =
        extract_tar_gz_secure(&bomb, &staging, &tmp.path.join("out6"), None, None).unwrap_err();
    assert_eq!(err.code, "PKG011");
    assert!(err.message.contains("ratio"));

    // Staging directory must have no leftover staging folders after failures.
    let leftover = fs::read_dir(&staging).map(|it| it.count()).unwrap_or(0);
    assert_eq!(leftover, 0);
}

#[test]
fn publish_then_install_roundtrip() {
    let tmp = TempDir::new("publish-roundtrip");
    let pkg = tmp.path.join("hello_lib");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(pkg.join("veyxon.toml"),
        "[package]\nname = \"hello_lib\"\nversion = \"0.1.0\"\nedition = \"1\"\nentry = \"lib.ve\"\n").unwrap();
    fs::write(pkg.join("lib.ve"), "fn greet(name)\n    return name\nend\n").unwrap();
    let reg_dir = tmp.path.join("registry");
    let entry = veyxon_pkg::publish_package(&pkg, &reg_dir).unwrap();
    assert_eq!(entry.tarball, "packages/hello_lib-0.1.0.tar.gz");
    assert_eq!(entry.sha256.len(), 64);
    // Duplicate version is immutable.
    assert!(veyxon_pkg::publish_package(&pkg, &reg_dir).is_err());

    let app = tmp.path.join("app");
    fs::create_dir_all(&app).unwrap();
    fs::write(app.join("veyxon.toml"), format!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"1\"\nentry = \"main.ve\"\n\n[dependencies]\nhello_lib = \"0.1.0\"\n\n[registries.local]\nurl = \"{}\"\nrequire_signatures = false\n",
        reg_dir.display().to_string().replace('\\', "/"))).unwrap();
    fs::write(app.join("main.ve"), "print(1)\n").unwrap();
    let cache = PackageCache::new(tmp.path.join("cache"));
    install_project(&app, &cache).unwrap();
    let extracted = cache.extracted_dir("hello_lib", "0.1.0", &entry.sha256);
    assert!(extracted.join("lib.ve").is_file());
}
