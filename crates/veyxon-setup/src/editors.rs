//! Verified IDE CLI discovery and VSIX integration for Windows installers.

use std::collections::HashSet;
use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorKind {
    VsCode,
    Antigravity,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedEditor {
    pub kind: EditorKind,
    pub display_name: &'static str,
    pub cli_path: PathBuf,
    pub version_line: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOutcome {
    pub display_name: &'static str,
    pub cli_path: PathBuf,
    pub success: bool,
    pub detail: String,
}

fn format_cmd_batch_invocation(program: &Path, args: &[&std::ffi::OsStr]) -> String {
    let mut inner = format!("\"{}\"", program.to_string_lossy().replace('"', "\"\""));
    for a in args {
        let s = a.to_string_lossy();
        inner.push(' ');
        if s.contains(' ') || s.contains('\t') || s.contains('"') || s.contains('&') {
            inner.push('"');
            inner.push_str(&s.replace('"', "\"\""));
            inner.push('"');
        } else {
            inner.push_str(&s);
        }
    }
    // cmd.exe /D /S /C strips only the outermost quotes around the full command string.
    format!("\"{}\"", inner)
}

fn new_hidden_command(program: &Path, args: &[&std::ffi::OsStr]) -> Command {
    let is_batch = program
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
        .unwrap_or(false);

    let mut cmd = if is_batch {
        let mut c = Command::new("cmd.exe");
        #[cfg(windows)]
        {
            c.arg("/D").arg("/S").arg("/C");
            c.raw_arg(format_cmd_batch_invocation(program, args));
        }
        #[cfg(not(windows))]
        {
            c.arg("/D").arg("/C").arg(program).args(args);
        }
        c
    } else {
        let mut c = Command::new(program);
        c.args(args);
        c
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

pub fn run_bounded(mut cmd: Command, timeout: Duration) -> Result<(i32, String, String), String> {
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to launch process: {}", e))?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                let out = child
                    .wait_with_output()
                    .map_err(|e| format!("failed waiting for output: {}", e))?;
                return Ok((
                    out.status.code().unwrap_or(1),
                    String::from_utf8_lossy(&out.stdout).to_string(),
                    String::from_utf8_lossy(&out.stderr).to_string(),
                ));
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("timed out after {}s", timeout.as_secs()));
                }
                thread::sleep(Duration::from_millis(40));
            }
            Err(e) => return Err(format!("process poll error: {}", e)),
        }
    }
}

pub fn is_valid_editor_version_output(kind: &EditorKind, stdout: &str, stderr: &str) -> bool {
    let combined = format!("{}\n{}", stdout, stderr);
    // Reject the Antigravity agent CLI (`agy.exe`), which has no extension install CLI.
    if combined.contains("--hub-port") || combined.contains("Usage of agy") {
        return false;
    }
    let first = stdout
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if first.is_empty() {
        return false;
    }
    match kind {
        EditorKind::VsCode | EditorKind::Antigravity => {
            first.chars().next().is_some_and(|c| c.is_ascii_digit())
        }
    }
}

fn query_uninstall_locations(name_filter: &str) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let hives = [
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall",
        r"HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall",
        r"HKLM\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    ];
    for hive in hives {
        let mut cmd = Command::new("reg.exe");
        cmd.args(["query", hive, "/s", "/f", name_filter, "/d"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        let Ok((0, out, _)) = run_bounded(cmd, Duration::from_secs(5)) else {
            continue;
        };
        for key_line in out.lines().filter(|l| l.starts_with("HKEY_")) {
            let mut q = Command::new("reg.exe");
            q.args(["query", key_line.trim(), "/v", "InstallLocation"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            #[cfg(windows)]
            q.creation_flags(CREATE_NO_WINDOW);
            if let Ok((0, vout, _)) = run_bounded(q, Duration::from_secs(3)) {
                for l in vout.lines() {
                    if let Some(idx) = l.find("REG_SZ") {
                        let raw = l[idx + 6..].trim().trim_matches('"');
                        if !raw.is_empty() {
                            roots.push(PathBuf::from(raw));
                        }
                    }
                }
            }
        }
    }
    roots
}

fn find_on_path(file_names: &[&str]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Some(path_val) = env::var_os("PATH") else {
        return found;
    };
    for dir in env::split_paths(&path_val) {
        for name in file_names {
            let cand = dir.join(name);
            if cand.is_file() {
                found.push(cand);
            }
        }
    }
    found
}

fn verify_candidate(
    kind: EditorKind,
    display_name: &'static str,
    cli_path: PathBuf,
) -> Option<DetectedEditor> {
    if !cli_path.is_file() {
        return None;
    }
    let cmd = new_hidden_command(&cli_path, &[std::ffi::OsStr::new("--version")]);
    let (code, stdout, stderr) = run_bounded(cmd, Duration::from_secs(12)).ok()?;
    if code != 0 || !is_valid_editor_version_output(&kind, &stdout, &stderr) {
        return None;
    }
    let version_line = stdout
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("unknown")
        .to_string();
    Some(DetectedEditor {
        kind,
        display_name,
        cli_path,
        version_line,
    })
}

pub fn discover_editors() -> Vec<DetectedEditor> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut push_unique = |list: &mut Vec<(EditorKind, &'static str, PathBuf)>,
                           kind: EditorKind,
                           name: &'static str,
                           p: PathBuf| {
        if p.is_file() {
            let key = p.to_string_lossy().to_ascii_lowercase();
            if seen.insert(key) {
                list.push((kind, name, p));
            }
        }
    };

    let mut candidates: Vec<(EditorKind, &'static str, PathBuf)> = Vec::new();

    // 1. Visual Studio Code (registry InstallLocation + standard directories + PATH)
    for root in query_uninstall_locations("Microsoft Visual Studio Code") {
        push_unique(
            &mut candidates,
            EditorKind::VsCode,
            "Visual Studio Code",
            root.join("bin").join("code.cmd"),
        );
    }
    if let Ok(local) = env::var("LOCALAPPDATA") {
        push_unique(
            &mut candidates,
            EditorKind::VsCode,
            "Visual Studio Code",
            PathBuf::from(&local)
                .join("Programs")
                .join("Microsoft VS Code")
                .join("bin")
                .join("code.cmd"),
        );
    }
    if let Ok(pf) = env::var("ProgramFiles") {
        push_unique(
            &mut candidates,
            EditorKind::VsCode,
            "Visual Studio Code",
            PathBuf::from(&pf)
                .join("Microsoft VS Code")
                .join("bin")
                .join("code.cmd"),
        );
    }
    for p in find_on_path(&["code.cmd"]) {
        push_unique(&mut candidates, EditorKind::VsCode, "Visual Studio Code", p);
    }

    // 2. Antigravity IDE (registry InstallLocation, '_' shim bin, standard dirs, PATH; never agy.exe agent CLI)
    for root in query_uninstall_locations("Antigravity") {
        push_unique(
            &mut candidates,
            EditorKind::Antigravity,
            "Antigravity IDE",
            root.join("_").join("bin").join("antigravity-ide.cmd"),
        );
        push_unique(
            &mut candidates,
            EditorKind::Antigravity,
            "Antigravity IDE",
            root.join("bin").join("antigravity-ide.cmd"),
        );
        push_unique(
            &mut candidates,
            EditorKind::Antigravity,
            "Antigravity IDE",
            root.join("bin").join("antigravity.cmd"),
        );
    }
    if let Ok(local) = env::var("LOCALAPPDATA") {
        let progs = PathBuf::from(&local).join("Programs");
        push_unique(
            &mut candidates,
            EditorKind::Antigravity,
            "Antigravity IDE",
            progs
                .join("Antigravity IDE")
                .join("_")
                .join("bin")
                .join("antigravity-ide.cmd"),
        );
        push_unique(
            &mut candidates,
            EditorKind::Antigravity,
            "Antigravity IDE",
            progs
                .join("Antigravity IDE")
                .join("bin")
                .join("antigravity-ide.cmd"),
        );
        push_unique(
            &mut candidates,
            EditorKind::Antigravity,
            "Antigravity IDE",
            progs
                .join("Antigravity")
                .join("bin")
                .join("antigravity.cmd"),
        );
    }
    for p in find_on_path(&["antigravity-ide.cmd", "antigravity.cmd"]) {
        push_unique(
            &mut candidates,
            EditorKind::Antigravity,
            "Antigravity IDE",
            p,
        );
    }

    let mut verified = Vec::new();
    for (kind, name, path) in candidates {
        if let Some(ed) = verify_candidate(kind, name, path) {
            verified.push(ed);
        }
    }
    verified
}

pub fn install_vsix_into_editor(editor: &DetectedEditor, vsix_path: &Path) -> InstallOutcome {
    if !vsix_path.is_file() {
        return InstallOutcome {
            display_name: editor.display_name,
            cli_path: editor.cli_path.clone(),
            success: false,
            detail: format!("VSIX file not found: {}", vsix_path.display()),
        };
    }
    let cmd = new_hidden_command(
        &editor.cli_path,
        &[
            std::ffi::OsStr::new("--install-extension"),
            vsix_path.as_os_str(),
            std::ffi::OsStr::new("--force"),
        ],
    );

    match run_bounded(cmd, Duration::from_secs(60)) {
        Ok((0, stdout, stderr)) => {
            let summary = stdout
                .lines()
                .chain(stderr.lines())
                .map(str::trim)
                .filter(|l| l.contains("successfully installed") || l.contains("already installed"))
                .last()
                .unwrap_or("Installed cleanly")
                .to_string();
            InstallOutcome {
                display_name: editor.display_name,
                cli_path: editor.cli_path.clone(),
                success: true,
                detail: summary,
            }
        }
        Ok((code, stdout, stderr)) => InstallOutcome {
            display_name: editor.display_name,
            cli_path: editor.cli_path.clone(),
            success: false,
            detail: format!(
                "exit={} stdout='{}' stderr='{}'",
                code,
                stdout.trim(),
                stderr.trim()
            ),
        },
        Err(e) => InstallOutcome {
            display_name: editor.display_name,
            cli_path: editor.cli_path.clone(),
            success: false,
            detail: e,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_agy_agent_cli_and_accepts_ide_versions() {
        assert!(!is_valid_editor_version_output(
            &EditorKind::Antigravity,
            "Usage of agy.exe:\n  --hub-port",
            ""
        ));
        assert!(is_valid_editor_version_output(
            &EditorKind::VsCode,
            "1.150.0\nabc123\nx64\n",
            ""
        ));
        assert!(is_valid_editor_version_output(
            &EditorKind::Antigravity,
            "1.107.0\ndef456\nx64\n",
            "[createInstance] extensionManagementService depends on antigravityAnalytics"
        ));
    }

    #[test]
    fn quotes_batch_commands_with_spaces_for_cmd_s_c() {
        let formatted = format_cmd_batch_invocation(
            Path::new(r"F:\Applications\Vs Code\bin\code.cmd"),
            &[
                std::ffi::OsStr::new("--install-extension"),
                std::ffi::OsStr::new(r"C:\Users\Test User\veyxon-extension-1.0.0.vsix"),
                std::ffi::OsStr::new("--force"),
            ],
        );
        assert_eq!(
            formatted,
            r#"""F:\Applications\Vs Code\bin\code.cmd" --install-extension "C:\Users\Test User\veyxon-extension-1.0.0.vsix" --force""#
        );
    }
}
