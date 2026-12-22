use std::env;
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    eprintln!("warning: the 'vyron' CLI command is deprecated; use 'veyxon' instead.");
    let exe_name = if cfg!(windows) {
        "veyxon.exe"
    } else {
        "veyxon"
    };
    let program = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(exe_name)))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| exe_name.into());

    match Command::new(&program).args(env::args_os().skip(1)).status() {
        Ok(status) => match status.code() {
            Some(code) => ExitCode::from((code & 0xff) as u8),
            None => ExitCode::from(1),
        },
        Err(e) => {
            eprintln!(
                "error: failed to forward deprecated 'vyron' command to '{}': {}",
                program.display(),
                e
            );
            ExitCode::from(1)
        }
    }
}
