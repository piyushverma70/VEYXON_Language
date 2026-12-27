//! Embed a Windows VERSIONINFO resource (FileVersion/ProductVersion) into
//! veyxon.exe. Windows GNU targets only; a no-op everywhere else. Uses
//! windres from the MinGW toolchain, so no extra build dependency is
//! needed. If windres is unavailable the build continues with a warning
//! rather than failing.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target = env::var("TARGET").unwrap_or_default();
    if !target.contains("windows") {
        return;
    }
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string());
    let mut parts: Vec<u32> = version
        .split(['.', '-'])
        .filter_map(|p| p.parse().ok())
        .collect();
    parts.resize(4, 0);
    let (a, b, c, d) = (parts[0], parts[1], parts[2], parts[3]);

    let rc = format!(
        "1 VERSIONINFO\n\
         FILEVERSION {a},{b},{c},{d}\n\
         PRODUCTVERSION {a},{b},{c},{d}\n\
         FILEFLAGSMASK 0x3fL\n\
         FILEFLAGS 0x0L\n\
         FILEOS 0x40004L\n\
         FILETYPE 0x1L\n\
         FILESUBTYPE 0x0L\n\
         BEGIN\n\
         \x20   BLOCK \"StringFileInfo\"\n\
         \x20   BEGIN\n\
         \x20       BLOCK \"040904b0\"\n\
         \x20       BEGIN\n\
         \x20           VALUE \"CompanyName\", \"Piyush Verma\"\n\
         \x20           VALUE \"FileDescription\", \"VEYXON Programming Language CLI\"\n\
         \x20           VALUE \"FileVersion\", \"{version}\"\n\
         \x20           VALUE \"InternalName\", \"veyxon\"\n\
         \x20           VALUE \"LegalCopyright\", \"Copyright (c) Piyush Verma\"\n\
         \x20           VALUE \"OriginalFilename\", \"veyxon.exe\"\n\
         \x20           VALUE \"ProductName\", \"VEYXON\"\n\
         \x20           VALUE \"ProductVersion\", \"{version}\"\n\
         \x20       END\n\
         \x20   END\n\
         \x20   BLOCK \"VarFileInfo\"\n\
         \x20   BEGIN\n\
         \x20       VALUE \"Translation\", 0x409, 1200\n\
         \x20   END\n\
         END\n"
    );

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR set by cargo"));
    let rc_path = out_dir.join("veyxon-version.rc");
    let obj_path = out_dir.join("veyxon-version.o");
    if fs::write(&rc_path, rc).is_err() {
        println!("cargo:warning=could not write version resource script; skipping");
        return;
    }
    for windres in ["windres", "x86_64-w64-mingw32-windres"] {
        let status = Command::new(windres)
            .arg(&rc_path)
            .arg("-O")
            .arg("coff")
            .arg("-o")
            .arg(&obj_path)
            .status();
        if let Ok(status) = status {
            if status.success() && obj_path.is_file() {
                println!("cargo:rustc-link-arg={}", obj_path.display());
                return;
            }
        }
    }
    println!(
        "cargo:warning=windres not found or failed; veyxon.exe will lack version metadata"
    );
}
