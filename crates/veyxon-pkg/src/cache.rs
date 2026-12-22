use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::archive::{
    extract_tar_gz_secure, validate_archive_rel_path, MAX_COMPRESSED_ARCHIVE_BYTES,
    MAX_DECOMPRESSION_RATIO, MAX_UNCOMPRESSED_ARCHIVE_BYTES, RATIO_CHECK_MIN_BYTES,
};
use crate::crypto::{sha256_dir_all, sha256_file, sha256_tree_metadata, validate_sha256_hex};
use crate::error::{PkgError, PkgResult};

pub const CACHE_ENV_VAR: &str = "VEYXON_PKG_CACHE";
pub const LEGACY_CACHE_ENV_VAR: &str = "VYRON_PKG_CACHE";

struct CacheEntryLock(PathBuf);

impl Drop for CacheEntryLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[derive(Debug, Clone)]
pub struct PackageCache {
    root: PathBuf,
}

impl PackageCache {
    pub fn from_env() -> PkgResult<Self> {
        let root = resolve_cache_dir()?;
        Ok(Self { root })
    }

    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn tarballs_dir(&self) -> PathBuf {
        self.root.join("tarballs")
    }

    pub fn extracted_root(&self) -> PathBuf {
        self.root.join("extracted")
    }

    pub fn staging_dir(&self) -> PathBuf {
        self.root.join("staging")
    }

    pub fn tarball_path(&self, sha256_hex: &str) -> PathBuf {
        let name = if crate::crypto::validate_sha256_hex(sha256_hex).is_ok() {
            sha256_hex
        } else {
            "invalid-sha256"
        };
        self.tarballs_dir().join(format!("{}.tar.gz", name))
    }

    pub fn extracted_dir(&self, name: &str, version: &str, sha256_hex: &str) -> PathBuf {
        let safe_name = if crate::manifest::validate_package_name(name).is_ok() {
            name
        } else {
            "invalid-name"
        };
        let safe_version = if semver::Version::parse(version).is_ok() {
            version
        } else {
            "invalid-version"
        };
        let prefix = if crate::crypto::validate_sha256_hex(sha256_hex).is_ok() {
            &sha256_hex[..16]
        } else {
            "invalid-sha256"
        };
        self.extracted_root()
            .join(format!("{}-{}-{}", safe_name, safe_version, prefix))
    }

    /// Store a verified tarball atomically if not already cached with matching SHA-256.
    pub fn store_verified_tarball(
        &self,
        source_tarball: &Path,
        expected_sha256: &str,
    ) -> PkgResult<PathBuf> {
        validate_sha256_hex(expected_sha256).map_err(|e| {
            PkgError::new(
                "PKG009",
                format!("Invalid package SHA-256: {e}"),
                "Use a 64-character lowercase hexadecimal digest.",
            )
        })?;
        let dest = self.tarball_path(expected_sha256);
        if dest.is_file() {
            let actual = sha256_file(&dest)?;
            if actual == expected_sha256 {
                return Ok(dest);
            }
            // Corrupt cached tarball: remove and re-populate.
            let _ = fs::remove_file(&dest);
        }

        let actual_src = sha256_file(source_tarball)?;
        if actual_src != expected_sha256 {
            return Err(PkgError::new(
                "PKG009",
                format!(
                    "SHA-256 mismatch for tarball '{}': expected {}, got {}.",
                    source_tarball.display(),
                    expected_sha256,
                    actual_src
                ),
                "Do not use corrupted or tampered package archives.",
            ));
        }

        fs::create_dir_all(self.tarballs_dir()).map_err(|e| {
            PkgError::new(
                "PKG008",
                format!("Failed to create cache tarballs dir: {}", e),
                "Check cache directory permissions.",
            )
        })?;
        let tmp =
            self.tarballs_dir()
                .join(format!(".{}.tmp.{}", expected_sha256, std::process::id()));
        fs::copy(source_tarball, &tmp).map_err(|e| {
            PkgError::new(
                "PKG008",
                format!("Failed to copy tarball to cache: {}", e),
                "Check disk space and permissions.",
            )
        })?;
        if let Err(e) = fs::rename(&tmp, &dest) {
            let _ = fs::remove_file(&tmp);
            if dest.is_file() && sha256_file(&dest).ok().as_deref() == Some(expected_sha256) {
                return Ok(dest);
            }
            return Err(PkgError::new(
                "PKG008",
                format!(
                    "Failed to finalize cached tarball '{}': {}",
                    dest.display(),
                    e
                ),
                "Check cache directory permissions.",
            ));
        }
        Ok(dest)
    }

    pub fn ensure_extracted(
        &self,
        name: &str,
        version: &str,
        expected_sha256: &str,
    ) -> PkgResult<PathBuf> {
        crate::manifest::validate_package_name(name)?;
        semver::Version::parse(version).map_err(|e| {
            PkgError::new(
                "PKG013",
                format!("Invalid package version '{version}': {e}"),
                "Use a valid SemVer package version.",
            )
        })?;
        validate_sha256_hex(expected_sha256).map_err(|e| {
            PkgError::new(
                "PKG009",
                format!("Invalid package SHA-256: {e}"),
                "Use a 64-character lowercase hexadecimal digest.",
            )
        })?;
        let tarball = self.tarball_path(expected_sha256);
        if !tarball.is_file() {
            return Err(PkgError::new(
                "PKG009",
                format!(
                    "Cached tarball for '{}@{}' (sha256:{}) is missing.",
                    name, version, expected_sha256
                ),
                "Run 'veyxon pkg install' to restore the package cache.",
            ));
        }
        let actual = sha256_file(&tarball)?;
        if actual != expected_sha256 {
            return Err(PkgError::new(
                "PKG009",
                format!(
                    "Cached tarball for '{}@{}' failed SHA-256 verification (expected {}, got {}).",
                    name, version, expected_sha256, actual
                ),
                "Run 'veyxon pkg cache clean' and 'veyxon pkg install'.",
            ));
        }

        let _entry_lock = self.lock_extraction(name, version, expected_sha256)?;
        let dest = self.extracted_dir(name, version, expected_sha256);
        match fs::symlink_metadata(&dest) {
            Ok(meta) => {
                if meta.is_dir()
                    && !meta.file_type().is_symlink()
                    && self
                        .verify_extracted(name, version, expected_sha256)
                        .is_ok()
                {
                    return Ok(dest);
                }
                let remove = if meta.is_dir() && !meta.file_type().is_symlink() {
                    fs::remove_dir_all(&dest)
                } else {
                    fs::remove_file(&dest)
                };
                remove.map_err(|e| {
                    PkgError::new(
                        "PKG009",
                        format!(
                            "Cannot replace corrupted extracted cache '{}': {e}",
                            dest.display()
                        ),
                        "Remove the damaged cache entry and reinstall.",
                    )
                })?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(PkgError::new(
                    "PKG009",
                    format!("Cannot inspect extracted cache '{}': {e}", dest.display()),
                    "Check cache permissions.",
                ))
            }
        }

        extract_tar_gz_secure(
            &tarball,
            &self.staging_dir(),
            &dest,
            Some(name),
            Some(version),
        )?;
        Ok(dest)
    }

    fn lock_extraction(&self, name: &str, version: &str, sha: &str) -> PkgResult<CacheEntryLock> {
        let stage = self.staging_dir();
        fs::create_dir_all(&stage).map_err(|e| {
            PkgError::new(
                "PKG008",
                format!(
                    "Cannot create cache staging directory '{}': {e}",
                    stage.display()
                ),
                "Check cache permissions.",
            )
        })?;
        let key = crate::crypto::sha256_bytes(format!("{name}\0{version}\0{sha}").as_bytes());
        let lock = stage.join(format!("cache-{key}.lock"));
        // Windows: a lock file being deleted by its owner can briefly
        // reject create_new with PermissionDenied (delete-pending /
        // sharing violation) instead of AlreadyExists; retry briefly on
        // Windows without masking genuine persistent permission errors.
        let mut perm_denied_retries = 0u32;
        for _ in 0..3000 {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&lock)
            {
                Ok(_) => return Ok(CacheEntryLock(lock)),
                Err(e) if is_transient_cache_lock_error(&e, &mut perm_denied_retries) => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(e) => {
                    return Err(PkgError::new(
                        "PKG008",
                        format!("Cannot lock extracted package cache: {e}"),
                        "Check cache staging permissions.",
                    ))
                }
            }
        }
        Err(PkgError::new("PKG008", format!("Timed out waiting to extract '{name}@{version}'."), "Retry after the other package operation finishes; remove a stale lock only when no installer is running."))
    }

    /// Check the extracted tree against its verified tarball without repairing or
    /// modifying the cache. Used by verify, compiler and LSP resolution.
    pub fn verify_extracted(
        &self,
        name: &str,
        version: &str,
        expected_sha256: &str,
    ) -> PkgResult<PathBuf> {
        crate::manifest::validate_package_name(name)?;
        semver::Version::parse(version).map_err(|e| {
            PkgError::new(
                "PKG013",
                format!("Invalid package version '{version}': {e}"),
                "Use a valid SemVer package version.",
            )
        })?;
        validate_sha256_hex(expected_sha256).map_err(|e| {
            PkgError::new(
                "PKG009",
                format!("Invalid package SHA-256: {e}"),
                "Use a 64-character lowercase hexadecimal digest.",
            )
        })?;
        let dest = self.extracted_dir(name, version, expected_sha256);
        let is_real_dir = fs::symlink_metadata(&dest)
            .map(|m| m.is_dir() && !m.file_type().is_symlink())
            .unwrap_or(false);
        if !is_real_dir || !dest.join("veyxon.toml").is_file() {
            return Err(PkgError::new(
                "PKG009",
                format!("Extracted cache for '{name}@{version}' is missing or has been modified."),
                "Run 'veyxon pkg install' to restore the verified package cache.",
            ));
        }
        let tarball = self.tarball_path(expected_sha256);
        if sha256_file(&tarball)? != expected_sha256 {
            return Err(PkgError::new(
                "PKG009",
                format!("Cached tarball for '{name}@{version}' failed SHA-256 verification."),
                "Run 'veyxon pkg cache clean' and 'veyxon pkg install'.",
            ));
        }
        let expected = archive_tree_sha(&tarball)?;
        if sha256_dir_all(&dest)? != expected {
            return Err(PkgError::new(
                "PKG009",
                format!("Extracted cache for '{name}@{version}' has been modified."),
                "Run 'veyxon pkg install' to restore the verified package cache.",
            ));
        }
        Ok(dest)
    }

    pub fn clean(&self) -> PkgResult<()> {
        if self.root.exists() {
            fs::remove_dir_all(&self.root).map_err(|e| {
                PkgError::new(
                    "PKG008",
                    format!("Failed to clean cache '{}': {}", self.root.display(), e),
                    "Ensure no running process is locking cached files.",
                )
            })?;
        }
        Ok(())
    }
}

// Hash archive entries incrementally while applying the same portable path and
// resource limits as extraction; retain only each file's size and digest.
fn archive_tree_sha(tarball: &Path) -> PkgResult<String> {
    use flate2::read::GzDecoder;
    use sha2::{Digest, Sha256};
    use std::collections::{BTreeMap, HashSet};
    use std::fs::File;
    use std::io::Read;
    use tar::Archive;

    let compressed_size = fs::metadata(tarball)
        .map_err(|e| {
            PkgError::new(
                "PKG009",
                format!("Cannot inspect cached tarball '{}': {e}", tarball.display()),
                "Restore the verified package cache.",
            )
        })?
        .len();
    if compressed_size > MAX_COMPRESSED_ARCHIVE_BYTES {
        return Err(PkgError::new(
            "PKG011",
            "Cached package archive exceeds the compressed size limit.",
            "Restore the verified package cache.",
        ));
    }
    let file = File::open(tarball).map_err(|e| {
        PkgError::new(
            "PKG009",
            format!("Cannot read cached tarball '{}': {e}", tarball.display()),
            "Restore the verified package cache.",
        )
    })?;
    let mut archive = Archive::new(GzDecoder::new(file));
    let mut entries: crate::crypto::TreeDigestEntries = BTreeMap::new();
    let mut seen = HashSet::new();
    let mut total = 0u64;
    for entry_result in archive.entries().map_err(|e| {
        PkgError::new(
            "PKG011",
            format!("Malformed cached package archive: {e}"),
            "Restore the verified package cache.",
        )
    })? {
        let mut entry = entry_result.map_err(|e| {
            PkgError::new(
                "PKG011",
                format!("Malformed cached archive entry: {e}"),
                "Restore the verified package cache.",
            )
        })?;
        let entry_type = entry.header().entry_type();
        if matches!(entry_type, tar::EntryType::Symlink | tar::EntryType::Link)
            || !matches!(
                entry_type,
                tar::EntryType::Regular | tar::EntryType::Continuous | tar::EntryType::Directory
            )
        {
            return Err(PkgError::new(
                "PKG011",
                "Cached archive contains a forbidden entry type.",
                "Restore the verified package cache.",
            ));
        }
        let path_bytes = entry.path_bytes();
        let raw = std::str::from_utf8(&path_bytes).map_err(|_| {
            PkgError::new(
                "PKG011",
                "Cached archive contains a non-UTF-8 path.",
                "Restore the verified package cache.",
            )
        })?;
        let rel = validate_archive_rel_path(raw)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let name = rel
            .components()
            .map(|c| {
                c.as_os_str().to_str().ok_or_else(|| {
                    PkgError::new(
                        "PKG011",
                        "Cached archive path is not UTF-8.",
                        "Restore the verified package cache.",
                    )
                })
            })
            .collect::<PkgResult<Vec<_>>>()?
            .join("/");
        if !seen.insert(name.to_lowercase()) {
            return Err(PkgError::new(
                "PKG011",
                format!("Cached archive has a duplicate portable path '{name}'."),
                "Restore the verified package cache.",
            ));
        }
        if matches!(
            entry_type,
            tar::EntryType::Regular | tar::EntryType::Continuous
        ) {
            let mut content = Sha256::new();
            let size = entry.size();
            total = total.checked_add(size).ok_or_else(|| {
                PkgError::new(
                    "PKG011",
                    "Cached archive size overflow.",
                    "Restore the verified package cache.",
                )
            })?;
            if total > MAX_UNCOMPRESSED_ARCHIVE_BYTES {
                return Err(PkgError::new(
                    "PKG011",
                    "Cached package archive exceeds the uncompressed size limit.",
                    "Restore the verified package cache.",
                ));
            }
            let mut limited = (&mut entry).take(size.saturating_add(1));
            let mut copied = 0u64;
            let mut buffer = [0u8; 8192];
            loop {
                let n = limited.read(&mut buffer).map_err(|e| {
                    PkgError::new(
                        "PKG011",
                        format!("Cannot hash cached archive entry '{name}': {e}"),
                        "Restore the verified package cache.",
                    )
                })?;
                if n == 0 {
                    break;
                }
                copied = copied.saturating_add(n as u64);
                content.update(&buffer[..n]);
            }
            if copied != size {
                return Err(PkgError::new(
                    "PKG011",
                    format!("Cached archive entry '{name}' has an inconsistent size."),
                    "Restore the verified package cache.",
                ));
            }
            if total > RATIO_CHECK_MIN_BYTES
                && total / compressed_size.max(1) > MAX_DECOMPRESSION_RATIO
            {
                return Err(PkgError::new(
                    "PKG011",
                    "Cached package archive exceeds the decompression ratio limit.",
                    "Restore the verified package cache.",
                ));
            }
            entries.insert(name, (size, content.finalize().into()));
        }
    }
    Ok(sha256_tree_metadata(&entries))
}

pub fn resolve_cache_dir() -> PkgResult<PathBuf> {
    if let Ok(explicit) = env::var(CACHE_ENV_VAR) {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    if let Ok(legacy) = env::var(LEGACY_CACHE_ENV_VAR) {
        let trimmed = legacy.trim();
        if !trimmed.is_empty() {
            eprintln!(
                "warning: '{}' is deprecated; use '{}' instead.",
                LEGACY_CACHE_ENV_VAR, CACHE_ENV_VAR
            );
            return Ok(PathBuf::from(trimmed));
        }
    }
    if let Ok(local_app_data) = env::var("LOCALAPPDATA") {
        let trimmed = local_app_data.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed).join("veyxon").join("pkg-cache"));
        }
    }
    if let Ok(xdg_cache) = env::var("XDG_CACHE_HOME") {
        let trimmed = xdg_cache.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed).join("veyxon").join("pkg-cache"));
        }
    }
    if let Ok(home) = env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed)
                .join(".cache")
                .join("veyxon")
                .join("pkg-cache"));
        }
    }
    Err(PkgError::new(
        "PKG008",
        "Could not determine a package cache directory.",
        "Set the VEYXON_PKG_CACHE environment variable to a writable directory.",
    ))
}

#[cfg(any(windows, test))]
const MAX_CACHE_LOCK_PERMISSION_DENIED_RETRIES: u32 = 20;

fn is_transient_cache_lock_error(err: &std::io::Error, perm_denied_retries: &mut u32) -> bool {
    match err.kind() {
        std::io::ErrorKind::AlreadyExists => {
            *perm_denied_retries = 0;
            true
        }
        #[cfg(windows)]
        std::io::ErrorKind::PermissionDenied => {
            if *perm_denied_retries < MAX_CACHE_LOCK_PERMISSION_DENIED_RETRIES {
                *perm_denied_retries += 1;
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_lock_permission_denied_retries_cap_and_reset() {
        let already = std::io::Error::new(std::io::ErrorKind::AlreadyExists, "exists");
        let denied = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
        let other = std::io::Error::new(std::io::ErrorKind::NotFound, "missing");

        let mut retries = 0;
        assert!(!is_transient_cache_lock_error(&other, &mut retries));
        assert_eq!(retries, 0);

        if cfg!(windows) {
            // 1. Maximum 20 consecutive PermissionDenied retries on Windows.
            for expected in 1..=MAX_CACHE_LOCK_PERMISSION_DENIED_RETRIES {
                assert!(is_transient_cache_lock_error(&denied, &mut retries));
                assert_eq!(retries, expected);
            }
            // 2. 21st consecutive PermissionDenied returns false (immediate error).
            assert!(!is_transient_cache_lock_error(&denied, &mut retries));
            assert_eq!(retries, MAX_CACHE_LOCK_PERMISSION_DENIED_RETRIES);

            // 3. AlreadyExists resets the retry counter back to 0.
            assert!(is_transient_cache_lock_error(&already, &mut retries));
            assert_eq!(retries, 0);
            assert!(is_transient_cache_lock_error(&denied, &mut retries));
            assert_eq!(retries, 1);
        } else {
            // 4. Non-Windows fails immediately on PermissionDenied without retrying.
            assert!(!is_transient_cache_lock_error(&denied, &mut retries));
            assert_eq!(retries, 0);
            assert!(is_transient_cache_lock_error(&already, &mut retries));
            assert_eq!(retries, 0);
        }
    }
}
