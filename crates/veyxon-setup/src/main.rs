//! VEYXON self-contained Windows MSI bootstrapper and optional IDE integration wizard.

// GUI subsystem on Windows: double-clicking the setup shows no console
// window flash. When launched from a terminal with CLI arguments we
// re-attach to the parent console (see `attach_parent_console`) so
// --help / silent / error output still appears there.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg_attr(not(feature = "gui"), allow(dead_code))] // Welcome-screen only
mod detect;
mod editors;
#[cfg(feature = "gui")]
mod gui;

use editors::{discover_editors, install_vsix_into_editor, DetectedEditor};
use std::env;
use std::fs;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

static EMBEDDED_MSI: &[u8] = include_bytes!(env!("VEYXON_EMBEDDED_MSI"));
pub(crate) const IS_STUB: &str = env!("VEYXON_IS_STUB");
pub(crate) const VERSION_STR: &str = env!("VEYXON_SETUP_VERSION");
const VSIX_FILENAME: &str = "veyxon-extension-1.2.3.vsix";
const LEGACY_ARP_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\VEYXON";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SetupAction {
    Install,
    Uninstall,
    Repair,
    ProbeEditors,
    Help,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SetupOptions {
    pub action: SetupAction,
    pub silent: bool,
    pub passive: bool,
    pub per_machine: bool,
    pub install_dir: Option<String>,
    pub install_editors: Option<bool>,
    pub add_to_path: bool,
    pub create_shortcuts: bool,
}

fn parse_args<I, S>(args: I) -> Result<SetupOptions, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut opts = SetupOptions {
        action: SetupAction::Install,
        silent: false,
        passive: false,
        per_machine: false,
        install_dir: None,
        install_editors: None,
        add_to_path: true,
        create_shortcuts: true,
    };

    let raw: Vec<String> = args.into_iter().map(|s| s.as_ref().to_string()).collect();
    let mut i = 0;
    while i < raw.len() {
        let a = &raw[i];
        let low = a.to_ascii_lowercase();
        match low.as_str() {
            "/?" | "-h" | "--help" => opts.action = SetupAction::Help,
            "--probe-editors" => opts.action = SetupAction::ProbeEditors,
            "/q" | "/qn" | "/quiet" | "/s" | "-silent" | "--silent" => opts.silent = true,
            "/qb" | "/passive" | "--passive" => opts.passive = true,
            "/x" | "/uninstall" | "--uninstall" => opts.action = SetupAction::Uninstall,
            "/f" | "/repair" | "--repair" => opts.action = SetupAction::Repair,
            "--per-machine" | "/per-machine" => opts.per_machine = true,
            "--install-editors" => opts.install_editors = Some(true),
            "--no-editors" => opts.install_editors = Some(false),
            "--install-dir" => {
                i += 1;
                if i >= raw.len() {
                    return Err("Missing directory after --install-dir".to_string());
                }
                opts.install_dir = Some(raw[i].clone());
            }
            _ => {
                if let Some(rest) = a.strip_prefix("INSTALLFOLDER=").or_else(|| {
                    a.get(..14)
                        .filter(|p| p.eq_ignore_ascii_case("INSTALLFOLDER="))
                        .map(|_| &a[14..])
                }) {
                    opts.install_dir = Some(rest.trim_matches('"').to_string());
                } else if let Some(rest) = a.strip_prefix("ALLUSERS=").or_else(|| {
                    a.get(..9)
                        .filter(|p| p.eq_ignore_ascii_case("ALLUSERS="))
                        .map(|_| &a[9..])
                }) {
                    if rest.trim() == "1" {
                        opts.per_machine = true;
                    }
                } else if let Some(rest) = a.strip_prefix("--install-dir=") {
                    opts.install_dir = Some(rest.trim_matches('"').to_string());
                } else {
                    return Err(format!("Unrecognized argument: {}", a));
                }
            }
        }
        i += 1;
    }
    Ok(opts)
}

fn build_msiexec_args(msi_path: &Path, opts: &SetupOptions) -> Vec<String> {
    let mut args = Vec::new();
    match opts.action {
        SetupAction::Install | SetupAction::Repair => args.push("/i".to_string()),
        SetupAction::Uninstall => args.push("/x".to_string()),
        SetupAction::ProbeEditors | SetupAction::Help => {}
    }
    args.push(msi_path.to_string_lossy().to_string());
    if opts.action == SetupAction::Repair {
        // Repair through the cached package and recache it as the install
        // source (REINSTALLMODE 'v'). Plain /fa against a fresh extraction
        // still resolves files from the original InstallSource, which no
        // longer exists for installs made from a deleted temp directory
        // (Error 1706/1603).
        args.push("REINSTALL=ALL".to_string());
        args.push("REINSTALLMODE=vomus".to_string());
    }

    if opts.silent {
        args.push("/qn".to_string());
        args.push("REBOOT=ReallySuppress".to_string());
    } else if opts.passive {
        args.push("/passive".to_string());
        args.push("REBOOT=ReallySuppress".to_string());
    } else {
        // Default: run the MSI quietly (/qn) for install, repair and
        // uninstall alike. The GUI's circular loader is the progress UI;
        // the white Windows Installer window must never appear. Only an
        // explicit --passive (above) may show MSI's own progress window.
        args.push("/qn".to_string());
        args.push("REBOOT=ReallySuppress".to_string());
    }

    if opts.action == SetupAction::Install || opts.action == SetupAction::Repair {
        if opts.per_machine {
            args.push("ALLUSERS=1".to_string());
            args.push("MSIINSTALLPERUSER=".to_string());
        } else {
            args.push("ALLUSERS=2".to_string());
            args.push("MSIINSTALLPERUSER=1".to_string());
        }
        if !opts.add_to_path {
            args.push("VEYXON_NOPATH=1".to_string());
        }
        if !opts.create_shortcuts {
            args.push("VEYXON_NOSHORTCUTS=1".to_string());
        }
        if let Some(dir) = &opts.install_dir {
            if !dir.trim().is_empty() {
                args.push(format!("INSTALLFOLDER={}", dir));
            }
        }
    }
    args
}

pub(crate) fn default_install_dir(opts: &SetupOptions) -> PathBuf {
    if let Some(dir) = &opts.install_dir {
        return PathBuf::from(dir);
    }
    if opts.per_machine {
        per_machine_install_dir()
    } else {
        per_user_install_dir()
    }
}

pub(crate) fn per_machine_install_dir() -> PathBuf {
    PathBuf::from(env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".to_string()))
        .join("VEYXON")
}

pub(crate) fn per_user_install_dir() -> PathBuf {
    PathBuf::from(
        env::var("LOCALAPPDATA").unwrap_or_else(|_| env::temp_dir().to_string_lossy().to_string()),
    )
    .join("Programs")
    .join("VEYXON")
}

fn is_msi_success(code: i32) -> bool {
    code == 0 || code == 3010
}

fn cleanup_legacy_rc1_manifest(target_dir: &Path) {
    // Migrate smoothly from non-MSI RC1 script installs without touching user files.
    let legacy_manifest = target_dir.join(".veyxon-install-manifest.json");
    if legacy_manifest.is_file() {
        let _ = fs::remove_file(&legacy_manifest);
        let _ = Command::new("reg.exe")
            .args(["delete", LEGACY_ARP_KEY, "/f"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn prompt_line(prompt: &str) -> String {
    print!("{}", prompt);
    let _ = io::stdout().flush();
    let mut line = String::new();
    let _ = io::stdin().lock().read_line(&mut line);
    line.trim().to_string()
}

fn select_editors_interactively(detected: &[DetectedEditor]) -> Vec<usize> {
    println!();
    println!("Detected supported editors:");
    for (idx, ed) in detected.iter().enumerate() {
        println!(
            "  [{}] {} ({}) -> {}",
            idx + 1,
            ed.display_name,
            ed.version_line,
            ed.cli_path.display()
        );
    }
    println!();
    println!(
        "Optional: Install VEYXON extension (LSP + syntax highlighting + optional VEYXON Icons)."
    );
    println!("Your global File Icon Theme and existing settings will NOT be overwritten.");
    let answer = prompt_line(
        "Install into [A] All detected, comma-separated numbers (e.g. 1,2), or [N] Skip [default: N]: ",
    );
    if answer.is_empty() || answer.eq_ignore_ascii_case("n") || answer.eq_ignore_ascii_case("no") {
        return Vec::new();
    }
    if answer.eq_ignore_ascii_case("a") || answer.eq_ignore_ascii_case("all") {
        return (0..detected.len()).collect();
    }
    let mut picks = Vec::new();
    for part in answer.split(',') {
        if let Ok(num) = part.trim().parse::<usize>() {
            if num >= 1 && num <= detected.len() && !picks.contains(&(num - 1)) {
                picks.push(num - 1);
            }
        }
    }
    picks
}

fn print_help() {
    println!(
        "VEYXON {} Windows Installer — Created by Piyush Verma\n\
         \n\
         Usage: veyxon-{}-windows-x64-setup.exe [OPTIONS]\n\
         \n\
         Options:\n\
         \x20 /quiet, /qn, -Silent    Silent MSI installation (no prompts, no hangs)\n\
         \x20 /passive                Passive progress bar only\n\
         \x20 --per-machine           Install for All Users (Program Files, requires admin)\n\
         \x20 --install-dir <DIR>     Custom installation folder (or INSTALLFOLDER=<DIR>)\n\
         \x20 --install-editors       Install combined VSIX into detected VS Code / Antigravity IDEs\n\
         \x20 --no-editors            Skip editor detection and VSIX installation\n\
         \x20 /repair, /f             Repair existing VEYXON installation\n\
         \x20 /uninstall, /x          Uninstall VEYXON via Windows Installer\n\
         \x20 /?, --help              Show this help",
        VERSION_STR, VERSION_STR
    );
}

pub(crate) struct InstallSummary {
    pub target_dir: PathBuf,
    pub editor_outcomes: Vec<editors::InstallOutcome>,
}

/// Runs the embedded MSI, then installs the VSIX into `selected_editors`.
/// Progress is reported as (fraction 0.0..=1.0, plain-language message).
/// No network access, no telemetry, no personal data collection.
pub(crate) fn execute_install(
    opts: &SetupOptions,
    selected_editors: &[DetectedEditor],
    progress: &mut dyn FnMut(f32, &str),
) -> Result<InstallSummary, String> {
    if IS_STUB == "1" {
        return Err(
            "This binary was compiled without an embedded MSI (VEYXON_IS_STUB=1); build via scripts/release/package-windows.ps1."
                .to_string(),
        );
    }
    progress(0.05, "Preparing installer...");
    // Extract the MSI to a stable per-user cache path, not a temp dir:
    // Windows Installer records this path as InstallSource, and repair
    // fails with Error 1706/1603 if the source package has been deleted.
    // Install and repair both (re-)extract to the same path; the cache is
    // removed only after a successful uninstall.
    let cache_dir = PathBuf::from(
        env::var("LOCALAPPDATA").unwrap_or_else(|_| env::temp_dir().to_string_lossy().to_string()),
    )
    .join("VEYXON")
    .join("installer-cache")
    .join(VERSION_STR.replace(['/', '\\', ' '], "_"));
    fs::create_dir_all(&cache_dir).map_err(|e| {
        format!(
            "failed to create installer cache directory '{}': {}",
            cache_dir.display(),
            e
        )
    })?;
    let msi_file = cache_dir.join(format!("veyxon-{}-windows-x64.msi", VERSION_STR));
    fs::write(&msi_file, EMBEDDED_MSI)
        .map_err(|e| format!("failed to extract embedded MSI: {}", e))?;

    let target_dir = default_install_dir(opts);
    if opts.action == SetupAction::Install {
        cleanup_legacy_rc1_manifest(&target_dir);
    }
    progress(
        0.15,
        match opts.action {
            SetupAction::Repair => "Repairing VEYXON…",
            SetupAction::Uninstall => "Removing VEYXON…",
            _ => "Installing VEYXON…",
        },
    );
    let msi_args = build_msiexec_args(&msi_file, opts);
    let status = Command::new("msiexec.exe")
        .args(&msi_args)
        .status()
        .map_err(|e| format!("failed to invoke msiexec.exe: {}", e))?;
    let code = status.code().unwrap_or(1);
    if is_msi_success(code) && opts.action == SetupAction::Uninstall {
        remove_installer_cache(&cache_dir);
    }
    if !is_msi_success(code) {
        return Err(format!(
            "Windows Installer (msiexec.exe) failed with exit code {}",
            code
        ));
    }
    progress(
        0.7,
        match opts.action {
            SetupAction::Repair => "VEYXON CLI repaired.",
            SetupAction::Uninstall => "VEYXON CLI removed.",
            _ => "VEYXON CLI installed.",
        },
    );

    let mut editor_outcomes = Vec::new();
    if opts.action == SetupAction::Install && !selected_editors.is_empty() {
        let vsix_path = target_dir.join("editors").join(VSIX_FILENAME);
        let total = selected_editors.len() as f32;
        for (i, editor) in selected_editors.iter().enumerate() {
            progress(
                0.7 + 0.25 * (i as f32 / total),
                &format!("Installing extension into {}...", editor.display_name),
            );
            editor_outcomes.push(install_vsix_into_editor(editor, &vsix_path));
        }
    }
    progress(1.0, "Done.");
    Ok(InstallSummary {
        target_dir,
        editor_outcomes,
    })
}

/// Removes the versioned installer cache after a successful uninstall,
/// then the `installer-cache` and `VEYXON` parent directories only if
/// they are empty. `remove_dir` fails on non-empty directories, so
/// unrelated user data under those parents is never deleted.
fn remove_installer_cache(cache_dir: &Path) {
    let _ = fs::remove_dir_all(cache_dir);
    if let Some(parent) = cache_dir.parent() {
        let _ = fs::remove_dir(parent);
        if let Some(grandparent) = parent.parent() {
            let _ = fs::remove_dir(grandparent);
        }
    }
}

fn run_setup() -> Result<i32, String> {
    let mut opts = parse_args(env::args().skip(1))?;
    if opts.action == SetupAction::Help {
        print_help();
        return Ok(0);
    }
    if opts.action == SetupAction::ProbeEditors {
        let detected = discover_editors();
        if detected.is_empty() {
            println!("No supported VS Code or Antigravity IDE installation detected.");
        } else {
            for ed in &detected {
                println!(
                    "{}\t{}\t{}",
                    ed.display_name,
                    ed.version_line,
                    ed.cli_path.display()
                );
            }
        }
        return Ok(0);
    }
    let interactive = !opts.silent && !opts.passive && io::stdin().is_terminal();
    #[cfg(feature = "gui")]
    if !opts.silent
        && !opts.passive
        && opts.action == SetupAction::Install
        && opts.install_dir.is_none()
        && !opts.per_machine
        && opts.install_editors.is_none()
    {
        match gui::run_gui(opts.clone()) {
            Ok(code) => return Ok(code),
            Err(err) => {
                // The graphical window could not open on this PC.
                // Never leave a double-click doing nothing, and never
                // hide the reason: show the error on screen (there is
                // no console on a double-click), then fall back to
                // the visible passive install.
                eprintln!("installer window unavailable ({err}); continuing with passive install");
                show_error_window(&format!(
                    "The VEYXON installer window could not open:\n\n{err}\n\nSetup will continue with a basic progress window instead."
                ));
                opts.passive = true;
            }
        }
    }
    if interactive
        && opts.action == SetupAction::Install
        && !opts.per_machine
        && opts.install_dir.is_none()
    {
        println!("============================================================");
        println!("  VEYXON {} Setup — Created by Piyush Verma", VERSION_STR);
        println!("============================================================");
        println!("  [1] Current User (%LOCALAPPDATA%\\Programs\\VEYXON) [Recommended]");
        println!("  [2] All Users (Program Files, requires Administrator privileges)");
        let scope = prompt_line("Select installation scope [1/2, default 1]: ");
        if scope == "2" {
            opts.per_machine = true;
        }
    }

    let selected: Vec<DetectedEditor> =
        if opts.action == SetupAction::Install && opts.install_editors == Some(true) {
            discover_editors()
        } else {
            Vec::new()
        };
    let summary = execute_install(&opts, &selected, &mut |_, msg| {
        if interactive {
            println!("{}", msg);
        }
    })?;

    if opts.action == SetupAction::Install && opts.install_editors.is_none() && interactive {
        // Terminal flow: offer editors after install, as in 1.0.0.
        let vsix_path = summary.target_dir.join("editors").join(VSIX_FILENAME);
        if vsix_path.is_file() {
            let detected = discover_editors();
            if detected.is_empty() {
                println!(
                    "No supported VS Code or Antigravity IDE installation detected. Combined VSIX saved at:\n  {}",
                    vsix_path.display()
                );
            } else {
                for idx in select_editors_interactively(&detected) {
                    let outcome = install_vsix_into_editor(&detected[idx], &vsix_path);
                    if outcome.success {
                        println!("[OK] {} — {}", outcome.display_name, outcome.detail);
                    } else {
                        eprintln!(
                            "[WARN] {} failed — {}",
                            outcome.display_name, outcome.detail
                        );
                    }
                }
            }
        }
    }
    for outcome in &summary.editor_outcomes {
        if outcome.success {
            println!("[OK] {} — {}", outcome.display_name, outcome.detail);
        } else {
            eprintln!(
                "[WARN] {} failed — {}",
                outcome.display_name, outcome.detail
            );
        }
    }
    if interactive {
        println!();
        let installed_exe = summary.target_dir.join("bin").join("veyxon.exe");
        if installed_exe.is_file() {
            println!("Installed CLI: {}", installed_exe.display());
        }
        println!(
            "Combined VSIX: {}",
            summary
                .target_dir
                .join("editors")
                .join(VSIX_FILENAME)
                .display()
        );
        println!("Open a new PowerShell window and run: veyxon --version");
        let _ = prompt_line("Press Enter to close...");
    }
    Ok(0)
}

/// With `windows_subsystem = "windows"` there is no console by default.
/// If the user passed CLI arguments (terminal / silent / script use),
/// attach to the parent process console so println!/eprintln! and the
/// interactive prompts work exactly as before. No arguments = pure GUI
/// launch = no console window, no flash. Failure (no parent console,
/// e.g. silent run from a service) is harmless and ignored.
#[cfg(windows)]
fn attach_parent_console_if_cli() {
    if env::args_os().len() <= 1 {
        return;
    }
    const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
    extern "system" {
        fn AttachConsole(dw_process_id: u32) -> i32;
    }
    // SAFETY: plain Win32 call; must run before any stdio use so the
    // standard handles resolve to the attached console.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(windows))]
fn attach_parent_console_if_cli() {}

/// Show an error on screen. On a double-click there is no console
/// (`windows_subsystem = "windows"`), so `eprintln!` alone would make
/// a failure look like nothing happened at all.
#[cfg(windows)]
fn show_error_window(message: &str) {
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
    extern "system" {
        fn MessageBoxW(
            hwnd: *mut std::ffi::c_void,
            text: *const u16,
            caption: *const u16,
            flags: u32,
        ) -> i32;
    }
    const MB_OK: u32 = 0x0000_0000;
    const MB_ICONERROR: u32 = 0x0000_0010;
    const MB_SETFOREGROUND: u32 = 0x0001_0000;
    // SAFETY: plain Win32 call with NUL-terminated UTF-16 strings
    // that outlive the call; null HWND = no owner window.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(message).as_ptr(),
            wide("VEYXON Setup").as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

#[cfg(not(windows))]
fn show_error_window(message: &str) {
    eprintln!("{message}");
}

fn main() -> ExitCode {
    attach_parent_console_if_cli();
    match run_setup() {
        Ok(0) => ExitCode::SUCCESS,
        Ok(code) => ExitCode::from((code & 0xff) as u8),
        Err(err) => {
            eprintln!("error: {}", err);
            // Double-click launch (no CLI arguments, no console):
            // the user must see why setup failed.
            if env::args_os().len() <= 1 {
                show_error_window(&format!("VEYXON Setup could not finish:\n\n{err}"));
            }
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interactive_install_is_quiet_by_default() {
        // Regression: the GUI install must never pop up the white
        // Windows Installer window; /qn keeps the MSI invisible and
        // the bootstrapper's circular loader shows progress instead.
        let opts = parse_args([] as [&str; 0]).expect("default install args parse");
        let args = build_msiexec_args(Path::new("veyxon.msi"), &opts);
        assert!(args.iter().any(|a| a == "/qn"), "args: {args:?}");
        assert!(!args.iter().any(|a| a == "/passive"), "args: {args:?}");
    }

    #[test]
    fn explicit_passive_still_shows_msi_progress() {
        let opts = SetupOptions {
            passive: true,
            ..parse_args([] as [&str; 0]).expect("default install args parse")
        };
        let args = build_msiexec_args(Path::new("veyxon.msi"), &opts);
        assert!(args.iter().any(|a| a == "/passive"), "args: {args:?}");
        assert!(!args.iter().any(|a| a == "/qn"), "args: {args:?}");
    }

    #[test]
    fn parses_quiet_and_per_machine_flags() {
        let o = parse_args(["/Q", "--per-machine", "--install-dir", r"D:\Tools\VEYXON"])
            .expect("valid args");
        assert_eq!(o.action, SetupAction::Install);
        assert!(o.silent);
        assert!(o.per_machine);
        assert_eq!(o.install_dir.as_deref(), Some(r"D:\Tools\VEYXON"));
    }

    #[test]
    fn parses_uninstall_and_msi_properties() {
        let o = parse_args(["/uninstall", "/qn"]).expect("valid args");
        assert_eq!(o.action, SetupAction::Uninstall);
        assert!(o.silent);

        let args = build_msiexec_args(Path::new(r"C:\Temp\veyxon.msi"), &o);
        assert_eq!(
            args,
            vec!["/x", r"C:\Temp\veyxon.msi", "/qn", "REBOOT=ReallySuppress"]
        );
    }

    #[test]
    fn repair_recaches_source_package() {
        let o = parse_args(["/repair", "/Q"]).expect("valid args");
        assert_eq!(o.action, SetupAction::Repair);
        let args = build_msiexec_args(Path::new(r"C:\Cache\veyxon.msi"), &o);
        assert_eq!(args[0], "/i");
        assert!(args.contains(&"REINSTALL=ALL".to_string()));
        assert!(args.contains(&"REINSTALLMODE=vomus".to_string()));
        assert!(!args.iter().any(|a| a == "/fa"));
    }

    #[test]
    fn silent_install_args_never_enable_ui() {
        let o = parse_args(["-Silent", r"INSTALLFOLDER=C:\Veyxon Dir"]).expect("valid args");
        let args = build_msiexec_args(Path::new(r"C:\Temp\v.msi"), &o);
        assert!(args.contains(&"/qn".to_string()));
        assert!(!args.contains(&"/passive".to_string()));
        assert!(args.contains(&"MSIINSTALLPERUSER=1".to_string()));
        assert!(args.contains(&r"INSTALLFOLDER=C:\Veyxon Dir".to_string()));
    }

    #[test]
    fn msi_success_codes_match_windows_installer() {
        assert!(is_msi_success(0));
        assert!(is_msi_success(3010));
        assert!(!is_msi_success(1602));
        assert!(!is_msi_success(1603));
    }
    #[test]
    fn uninstall_cache_cleanup_removes_empty_parents_only() {
        let base = env::temp_dir().join(format!("veyxon-cache-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let cache = base.join("VEYXON").join("installer-cache").join("1.2.3");
        fs::create_dir_all(&cache).expect("create cache");
        fs::write(cache.join("veyxon.msi"), b"msi").expect("write msi");
        remove_installer_cache(&cache);
        assert!(!base.join("VEYXON").exists(), "empty parents removed");

        // Unrelated user data under VEYXON must survive cleanup.
        let cache = base.join("VEYXON").join("installer-cache").join("1.2.3");
        fs::create_dir_all(&cache).expect("recreate cache");
        fs::write(base.join("VEYXON").join("keep.txt"), b"keep").expect("write sentinel");
        remove_installer_cache(&cache);
        assert!(!cache.exists());
        assert!(!base.join("VEYXON").join("installer-cache").exists());
        assert!(base.join("VEYXON").join("keep.txt").exists());
        let _ = fs::remove_dir_all(&base);
    }
}
