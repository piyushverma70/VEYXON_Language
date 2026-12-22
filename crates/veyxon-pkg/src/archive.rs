use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use tar::{Archive, Builder, EntryType};

use crate::crypto::sha256_bytes;
use crate::error::{PkgError, PkgResult};
use crate::manifest::Manifest;

pub const MAX_COMPRESSED_ARCHIVE_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_UNCOMPRESSED_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;
pub const RATIO_CHECK_MIN_BYTES: u64 = 1024 * 1024;
pub const MAX_DECOMPRESSION_RATIO: u64 = 50;
static NEXT_STAGE: AtomicU64 = AtomicU64::new(0);

struct ExtractionLock(PathBuf);

impl Drop for ExtractionLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn extraction_lock(staging_parent: &Path, destination: &Path) -> PkgResult<ExtractionLock> {
    let key = sha256_bytes(destination.to_string_lossy().as_bytes());
    let path = staging_parent.join(format!("extract-{key}.lock"));
    // See cache.rs lock_extraction: Windows delete-pending lock files
    // can yield PermissionDenied instead of AlreadyExists; retry both.
    for _ in 0..3000 {
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => return Ok(ExtractionLock(path)),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::AlreadyExists | io::ErrorKind::PermissionDenied
                ) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(e) => {
                return Err(PkgError::new(
                    "PKG008",
                    format!(
                        "Cannot lock extraction destination '{}': {e}",
                        destination.display()
                    ),
                    "Check cache staging permissions.",
                ))
            }
        }
    }
    Err(PkgError::new("PKG008", format!("Timed out waiting to extract '{}'.", destination.display()), "Retry after the other package operation finishes; remove a stale lock only when no installer is running."))
}

/// Safely extract an untrusted `.tar.gz` archive into `dest_dir` via an atomic staging directory.
pub fn extract_tar_gz_secure(
    archive_path: &Path,
    staging_parent: &Path,
    dest_dir: &Path,
    expected_name: Option<&str>,
    expected_version: Option<&str>,
) -> PkgResult<()> {
    let meta = fs::metadata(archive_path).map_err(|e| {
        PkgError::new(
            "PKG011",
            format!("Cannot stat archive '{}': {}", archive_path.display(), e),
            "Check that the downloaded archive exists.",
        )
    })?;
    let compressed_size = meta.len();
    if compressed_size > MAX_COMPRESSED_ARCHIVE_BYTES {
        return Err(PkgError::new(
            "PKG011",
            format!(
                "Archive '{}' exceeds maximum compressed size ({} > {} bytes).",
                archive_path.display(),
                compressed_size,
                MAX_COMPRESSED_ARCHIVE_BYTES
            ),
            "Reduce package archive size below 16 MiB.",
        ));
    }

    fs::create_dir_all(staging_parent).map_err(|e| {
        PkgError::new(
            "PKG008",
            format!(
                "Failed to create staging parent '{}': {}",
                staging_parent.display(),
                e
            ),
            "Check cache directory permissions.",
        )
    })?;

    let _destination_lock = extraction_lock(staging_parent, dest_dir)?;
    if dest_dir.exists() {
        return Err(PkgError::new(
            "PKG008",
            format!(
                "Extraction destination '{}' already exists.",
                dest_dir.display()
            ),
            "Verify or remove the existing destination before extracting.",
        ));
    }
    let stage_dir = (0..128)
        .find_map(|_| {
            let id = NEXT_STAGE.fetch_add(1, Ordering::Relaxed);
            let path = staging_parent.join(format!("stage-{}-{id}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => Some(Ok(path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => None,
                Err(e) => Some(Err(e)),
            }
        })
        .transpose()
        .map_err(|e| {
            PkgError::new(
                "PKG008",
                format!("Failed to create unique extraction staging directory: {e}"),
                "Check cache directory permissions.",
            )
        })?
        .ok_or_else(|| {
            PkgError::new(
                "PKG008",
                "Could not allocate a unique staging directory.",
                "Retry extraction.",
            )
        })?;

    let result = extract_into_stage(
        archive_path,
        compressed_size,
        &stage_dir,
        expected_name,
        expected_version,
    );
    if let Err(err) = result {
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(err);
    }

    if let Some(parent) = dest_dir.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            let _ = fs::remove_dir_all(&stage_dir);
            PkgError::new(
                "PKG008",
                format!(
                    "Failed to create cache directory '{}': {}",
                    parent.display(),
                    e
                ),
                "Check cache directory permissions.",
            )
        })?;
    }
    if let Err(e) = fs::rename(&stage_dir, dest_dir) {
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(PkgError::new(
            "PKG008",
            format!(
                "Failed to finalize extracted package '{}': {}",
                dest_dir.display(),
                e
            ),
            "Check cache directory permissions.",
        ));
    }
    Ok(())
}

fn extract_into_stage(
    archive_path: &Path,
    compressed_size: u64,
    stage_dir: &Path,
    expected_name: Option<&str>,
    expected_version: Option<&str>,
) -> PkgResult<()> {
    let file = File::open(archive_path).map_err(|e| {
        PkgError::new(
            "PKG011",
            format!("Failed to open archive '{}': {}", archive_path.display(), e),
            "Verify the archive file is readable.",
        )
    })?;
    let gz = GzDecoder::new(file);
    let mut archive = Archive::new(gz);
    let mut seen_paths = HashSet::new();
    let mut total_uncompressed: u64 = 0;

    let entries = archive.entries().map_err(|e| {
        PkgError::new(
            "PKG011",
            format!("Corrupt tar.gz archive '{}': {}", archive_path.display(), e),
            "Re-download or recreate the package archive.",
        )
    })?;

    for entry_res in entries {
        let mut entry = entry_res.map_err(|e| {
            PkgError::new(
                "PKG011",
                format!(
                    "Malformed archive entry in '{}': {}",
                    archive_path.display(),
                    e
                ),
                "The package archive may be truncated or corrupted.",
            )
        })?;

        let entry_type = entry.header().entry_type();
        if entry_type == EntryType::Symlink || entry_type == EntryType::Link {
            return Err(PkgError::new(
                "PKG011",
                "Archive contains a symbolic link or hard link, which is forbidden for security.",
                "Remove symlinks and hardlinks from the package archive.",
            ));
        }
        if !matches!(
            entry_type,
            EntryType::Regular | EntryType::Directory | EntryType::Continuous
        ) {
            return Err(PkgError::new(
                "PKG011",
                format!("Archive contains unsupported entry type {:?}.", entry_type),
                "Package archives may only contain regular files and directories.",
            ));
        }

        let raw_bytes = entry.path_bytes();
        let raw_str = std::str::from_utf8(&raw_bytes).map_err(|_| {
            PkgError::new(
                "PKG011",
                "Archive entry path is not valid UTF-8.",
                "Use valid UTF-8 relative paths in package archives.",
            )
        })?;
        let rel_path = validate_archive_rel_path(raw_str)?;
        if rel_path.as_os_str().is_empty() {
            continue;
        }
        // Case-folded portable key also rejects collisions on Windows filesystems.
        let norm_key = rel_path.to_string_lossy().replace('\\', "/").to_lowercase();
        if !seen_paths.insert(norm_key.clone()) {
            return Err(PkgError::new(
                "PKG011",
                format!("Archive contains duplicate entry '{}'.", norm_key),
                "Ensure each file path appears at most once in the package archive.",
            ));
        }

        let target_path = stage_dir.join(&rel_path);
        if entry_type == EntryType::Directory {
            fs::create_dir_all(&target_path).map_err(|e| {
                PkgError::new(
                    "PKG008",
                    format!(
                        "Failed to create directory '{}': {}",
                        target_path.display(),
                        e
                    ),
                    "Check cache directory permissions.",
                )
            })?;
            continue;
        }

        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                PkgError::new(
                    "PKG008",
                    format!(
                        "Failed to create parent directory '{}': {}",
                        parent.display(),
                        e
                    ),
                    "Check cache directory permissions.",
                )
            })?;
        }

        let remaining = MAX_UNCOMPRESSED_ARCHIVE_BYTES.saturating_sub(total_uncompressed);
        let mut out_file = File::create(&target_path).map_err(|e| {
            PkgError::new(
                "PKG008",
                format!(
                    "Failed to create extracted file '{}': {}",
                    target_path.display(),
                    e
                ),
                "Check cache directory permissions.",
            )
        })?;

        let mut limited = (&mut entry).take(remaining.saturating_add(1));
        let written = io::copy(&mut limited, &mut out_file).map_err(|e| {
            PkgError::new(
                "PKG011",
                format!("Failed to extract '{}': {}", norm_key, e),
                "The archive may be corrupted or truncated.",
            )
        })?;

        total_uncompressed = total_uncompressed.saturating_add(written);
        if total_uncompressed > MAX_UNCOMPRESSED_ARCHIVE_BYTES {
            return Err(PkgError::new(
                "PKG011",
                format!(
                    "Archive uncompressed size exceeds limit ({} bytes).",
                    MAX_UNCOMPRESSED_ARCHIVE_BYTES
                ),
                "Reduce package size or reject oversized archives.",
            ));
        }

        if total_uncompressed > RATIO_CHECK_MIN_BYTES {
            let denom = compressed_size.max(1);
            if total_uncompressed / denom > MAX_DECOMPRESSION_RATIO {
                return Err(PkgError::new(
                    "PKG011",
                    format!(
                        "Archive decompression ratio exceeds {}x limit (possible zip bomb).",
                        MAX_DECOMPRESSION_RATIO
                    ),
                    "Reject suspiciously compressed archives.",
                ));
            }
        }
    }

    let manifest = Manifest::load_from_dir(stage_dir)?;
    if let Some(exp_name) = expected_name {
        if manifest.package.name != exp_name {
            return Err(PkgError::new(
                "PKG011",
                format!(
                    "Archive manifest package name '{}' does not match expected '{}'.",
                    manifest.package.name, exp_name
                ),
                "Verify package metadata matches the requested dependency.",
            ));
        }
    }
    if let Some(exp_ver) = expected_version {
        if manifest.package.version != exp_ver {
            return Err(PkgError::new(
                "PKG011",
                format!(
                    "Archive manifest version '{}' does not match expected '{}'.",
                    manifest.package.version, exp_ver
                ),
                "Verify package version matches registry metadata.",
            ));
        }
    }

    Ok(())
}

pub fn validate_archive_rel_path(raw: &str) -> PkgResult<PathBuf> {
    if raw.is_empty() {
        return Err(PkgError::new(
            "PKG011",
            "Archive contains an empty entry path.",
            "Remove empty paths from the archive.",
        ));
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(PkgError::new(
            "PKG011",
            format!("Archive contains absolute path '{}'.", raw),
            "Package archives must only use relative paths.",
        ));
    }
    // Reject Windows drive prefixes (e.g. C:foo, C:\foo) and UNC paths even on Linux.
    let bytes = raw.as_bytes();
    if (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        || raw.starts_with("//")
        || raw.starts_with("\\\\")
    {
        return Err(PkgError::new(
            "PKG011",
            format!("Archive contains Windows drive or UNC path '{}'.", raw),
            "Package archives must only use relative paths.",
        ));
    }

    let normalized = raw.replace('\\', "/");
    let mut out = PathBuf::new();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(PkgError::new(
                "PKG011",
                format!("Archive contains directory traversal path '{}'.", raw),
                "Reject archives with '..' path components.",
            ));
        }
        if seg.contains(':') || seg.ends_with('.') || seg.ends_with(' ') {
            return Err(PkgError::new(
                "PKG011",
                format!(
                    "Archive contains a non-portable path component in '{}'.",
                    raw
                ),
                "Avoid colons and trailing dots or spaces in package paths.",
            ));
        }
        if seg.contains('\0') {
            return Err(PkgError::new(
                "PKG011",
                "Archive path contains NUL byte.",
                "Use valid relative paths.",
            ));
        }
        out.push(seg);
    }

    for comp in out.components() {
        match comp {
            Component::Normal(_) => {}
            _ => {
                return Err(PkgError::new(
                    "PKG011",
                    format!("Archive contains disallowed path component in '{}'.", raw),
                    "Use normal relative path components only.",
                ));
            }
        }
    }

    Ok(out)
}

/// Helper to create a deterministic `.tar.gz` archive from a package directory (used in tests and local registry packaging).
pub fn create_tar_gz_from_dir(src_dir: &Path, out_archive: &Path) -> PkgResult<()> {
    if let Some(parent) = out_archive.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            PkgError::new(
                "PKG008",
                format!(
                    "Failed to create output directory '{}': {}",
                    parent.display(),
                    e
                ),
                "Check directory permissions.",
            )
        })?;
    }
    let mut files = BTreeMap::new();
    collect_files_for_archive(src_dir, src_dir, &mut files)?;

    let out_file = File::create(out_archive).map_err(|e| {
        PkgError::new(
            "PKG008",
            format!(
                "Failed to create archive '{}': {}",
                out_archive.display(),
                e
            ),
            "Check file permissions.",
        )
    })?;
    let enc = GzEncoder::new(out_file, Compression::default());
    let mut builder = Builder::new(enc);
    for (rel, full) in files {
        let mut f = File::open(&full).map_err(|e| {
            PkgError::new(
                "PKG008",
                format!("Failed to read '{}': {}", full.display(), e),
                "Check file permissions.",
            )
        })?;
        builder.append_file(&rel, &mut f).map_err(|e| {
            PkgError::new(
                "PKG008",
                format!("Failed to append '{}' to archive: {}", rel, e),
                "Check archive writer.",
            )
        })?;
    }
    let enc = builder.into_inner().map_err(|e| {
        PkgError::new(
            "PKG008",
            format!("Failed to finish tar archive: {}", e),
            "Check disk space.",
        )
    })?;
    enc.finish().map_err(|e| {
        PkgError::new(
            "PKG008",
            format!("Failed to finish gzip stream: {}", e),
            "Check disk space.",
        )
    })?;
    Ok(())
}

fn collect_files_for_archive(
    root: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, PathBuf>,
) -> PkgResult<()> {
    let entries = fs::read_dir(dir).map_err(|e| {
        PkgError::new(
            "PKG008",
            format!("Failed to read '{}': {}", dir.display(), e),
            "Check directory permissions.",
        )
    })?;
    for entry in entries {
        let entry = entry.map_err(|e| {
            PkgError::new(
                "PKG008",
                format!("Failed to read entry in '{}': {}", dir.display(), e),
                "Check directory permissions.",
            )
        })?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name == ".veyxon-build" || name == ".git" || name == "target" {
            continue;
        }
        let meta = fs::symlink_metadata(&path).map_err(|e| {
            PkgError::new(
                "PKG008",
                format!("Failed to stat '{}': {}", path.display(), e),
                "Check permissions.",
            )
        })?;
        if meta.file_type().is_symlink() {
            return Err(PkgError::new(
                "PKG011",
                format!("Cannot package symlink '{}'.", path.display()),
                "Replace symlinks with regular files.",
            ));
        }
        if meta.is_dir() {
            collect_files_for_archive(root, &path, out)?;
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|_| {
                    PkgError::new(
                        "PKG011",
                        "Path escaped package root.",
                        "Keep files inside package directory.",
                    )
                })?
                .to_string_lossy()
                .replace('\\', "/");
            out.insert(rel, path);
        }
    }
    Ok(())
}
