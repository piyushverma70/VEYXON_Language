//! Existing-install detection for the Welcome screen.
//!
//! Windows: read-only scan of the standard Uninstall registry keys
//! (HKCU = per-user, HKLM = per-machine) via `reg.exe query`, matching
//! DisplayName entries for VEYXON (the MSI registers under its ProductCode
//! GUID; legacy script installs used a plain `VEYXON` key). Fallback on
//! every platform: probe the default install folders for the CLI binary.
//!
//! Privacy (DPDP): local read-only checks only. No telemetry, no personal
//! data collection, no network calls.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExistingInstall {
    /// DisplayVersion from the registry, when known.
    pub version: Option<String>,
    /// InstallLocation from the registry, or the probed folder.
    pub install_dir: Option<PathBuf>,
    pub per_machine: bool,
}

/// What the Welcome screen offers when an existing install is found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExistingChoice {
    /// Install this version over the existing one (upgrade or reinstall).
    Upgrade,
    Repair,
    Uninstall,
}

/// Parse a dotted numeric version ("1.0.0", "1.1") into comparable parts.
/// Non-numeric suffixes are ignored ("1.1.0-beta" -> [1, 1, 0]).
pub(crate) fn parse_version(v: &str) -> Vec<u64> {
    v.trim()
        .trim_start_matches('v')
        .split('.')
        .map(|part| {
            part.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<u64>()
                .unwrap_or(0)
        })
        .collect()
}

/// True when `existing` is older than `current` (so this is an upgrade,
/// not a reinstall of the same version).
pub(crate) fn is_upgrade(existing: Option<&str>, current: &str) -> bool {
    let Some(existing) = existing else {
        return true;
    };
    let (a, b) = (parse_version(existing), parse_version(current));
    let len = a.len().max(b.len());
    for i in 0..len {
        let (x, y) = (
            a.get(i).copied().unwrap_or(0),
            b.get(i).copied().unwrap_or(0),
        );
        if x != y {
            return x < y;
        }
    }
    false
}

/// Parse `reg.exe query <Uninstall key> /s` output and return the VEYXON
/// entry, if any. Pure function so it is unit-testable off Windows.
///
/// Output shape:
/// ```text
/// HKEY_CURRENT_USER\...\Uninstall\{GUID}
///     DisplayName    REG_SZ    VEYXON 1.0.0 - Created by Piyush Verma
///     DisplayVersion    REG_SZ    1.0.0
///     InstallLocation    REG_SZ    C:\Users\...\Programs\VEYXON\
/// ```
#[cfg_attr(not(windows), allow(dead_code))] // used by registry scan + tests
pub(crate) fn parse_uninstall_dump(dump: &str, per_machine: bool) -> Option<ExistingInstall> {
    let mut found: Option<ExistingInstall> = None;
    let mut name: Option<String> = None;
    let mut version: Option<String> = None;
    let mut location: Option<String> = None;

    let flush = |name: &mut Option<String>,
                 version: &mut Option<String>,
                 location: &mut Option<String>,
                 found: &mut Option<ExistingInstall>| {
        if let Some(n) = name.take() {
            if n.to_ascii_uppercase().starts_with("VEYXON") && found.is_none() {
                *found = Some(ExistingInstall {
                    version: version.take(),
                    install_dir: location
                        .take()
                        .map(|l| PathBuf::from(l.trim().trim_end_matches(['\\', '/'])))
                        .filter(|p| !p.as_os_str().is_empty()),
                    per_machine,
                });
                return;
            }
        }
        *version = None;
        *location = None;
    };

    for line in dump.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("HKEY_") {
            flush(&mut name, &mut version, &mut location, &mut found);
            continue;
        }
        // Value lines: "<Name>    REG_SZ    <value>" (value may contain spaces).
        for key in ["DisplayName", "DisplayVersion", "InstallLocation"] {
            if let Some(rest) = trimmed.strip_prefix(key) {
                let rest = rest.trim_start();
                if let Some(value) = rest
                    .strip_prefix("REG_SZ")
                    .or_else(|| rest.strip_prefix("REG_EXPAND_SZ"))
                {
                    let value = value.trim().to_string();
                    match key {
                        "DisplayName" => name = Some(value),
                        "DisplayVersion" => version = Some(value),
                        _ => location = Some(value),
                    }
                }
            }
        }
    }
    flush(&mut name, &mut version, &mut location, &mut found);
    found
}

/// A folder counts as an existing install when it holds the CLI binary.
pub(crate) fn existing_from_dir(dir: &Path, per_machine: bool) -> Option<ExistingInstall> {
    let exe = if cfg!(windows) {
        "veyxon.exe"
    } else {
        "veyxon"
    };
    if dir.join("bin").join(exe).is_file() {
        Some(ExistingInstall {
            version: None,
            install_dir: Some(dir.to_path_buf()),
            per_machine,
        })
    } else {
        None
    }
}

#[cfg(windows)]
fn query_uninstall_key(root: &str, per_machine: bool) -> Option<ExistingInstall> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("reg.exe")
        .args([
            "query",
            &format!(r"{root}\Software\Microsoft\Windows\CurrentVersion\Uninstall"),
            "/s",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_uninstall_dump(&String::from_utf8_lossy(&out.stdout), per_machine)
}

/// Detect an existing VEYXON install, if any. Per-user wins over
/// per-machine (that is the scope this installer defaults to).
pub(crate) fn detect_existing_install(
    per_user_dir: &Path,
    per_machine_dir: &Path,
) -> Option<ExistingInstall> {
    #[cfg(windows)]
    {
        if let Some(found) = query_uninstall_key("HKCU", false) {
            return Some(found);
        }
        if let Some(found) = query_uninstall_key("HKLM", true) {
            return Some(found);
        }
    }
    existing_from_dir(per_user_dir, false).or_else(|| existing_from_dir(per_machine_dir, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP: &str = "\r\n\
HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{11111111-2222-3333-4444-555555555555}\r\n\
    DisplayName    REG_SZ    Some Other App\r\n\
    DisplayVersion    REG_SZ    9.9.9\r\n\
\r\n\
HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{B6C4E8A1-0000-0000-0000-000000000000}\r\n\
    DisplayName    REG_SZ    VEYXON 1.0.0 - Created by Piyush Verma\r\n\
    DisplayVersion    REG_SZ    1.0.0\r\n\
    InstallLocation    REG_SZ    C:\\Users\\Test User\\AppData\\Local\\Programs\\VEYXON\\\r\n\
    UninstallString    REG_SZ    MsiExec.exe /X{GUID}\r\n";

    #[test]
    fn parses_veyxon_entry_from_registry_dump() {
        let found = parse_uninstall_dump(DUMP, false).expect("VEYXON entry");
        assert_eq!(found.version.as_deref(), Some("1.0.0"));
        assert_eq!(
            found.install_dir.as_deref(),
            Some(Path::new(
                r"C:\Users\Test User\AppData\Local\Programs\VEYXON"
            ))
        );
        assert!(!found.per_machine);
    }

    #[test]
    fn no_veyxon_entry_means_no_existing_install() {
        let dump =
            "HKEY_LOCAL_MACHINE\\...\\Uninstall\\{X}\r\n    DisplayName    REG_SZ    Other\r\n";
        assert_eq!(parse_uninstall_dump(dump, true), None);
        assert_eq!(parse_uninstall_dump("", false), None);
    }

    #[test]
    fn version_compare_distinguishes_upgrade_from_reinstall() {
        assert!(is_upgrade(Some("1.0.0"), "1.1.0"));
        assert!(is_upgrade(Some("0.9"), "1.0.0"));
        assert!(is_upgrade(None, "1.1.0"));
        assert!(!is_upgrade(Some("1.1.0"), "1.1.0"));
        assert!(!is_upgrade(Some("1.2.0"), "1.1.0"));
        assert!(!is_upgrade(Some("v1.1.0"), "1.1.0"));
    }

    #[test]
    fn dir_probe_requires_cli_binary() {
        let base = std::env::temp_dir().join(format!("veyxon-detect-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(existing_from_dir(&base, false), None);
        std::fs::create_dir_all(base.join("bin")).unwrap();
        let exe = if cfg!(windows) {
            "veyxon.exe"
        } else {
            "veyxon"
        };
        std::fs::write(base.join("bin").join(exe), b"x").unwrap();
        let found = existing_from_dir(&base, true).expect("install found");
        assert!(found.per_machine);
        assert_eq!(found.install_dir.as_deref(), Some(base.as_path()));
        let _ = std::fs::remove_dir_all(&base);
    }
}
