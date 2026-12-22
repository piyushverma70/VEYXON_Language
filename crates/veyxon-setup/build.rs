use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=VEYXON_MSI_PATH");
    println!("cargo:rerun-if-env-changed=VEYXON_RELEASE_VERSION");

    let rel_ver = env::var("VEYXON_RELEASE_VERSION").unwrap_or_else(|_| "1.1.1".to_string());
    println!("cargo:rustc-env=VEYXON_SETUP_VERSION={}", rel_ver);

    if let Ok(msi_path) = env::var("VEYXON_MSI_PATH") {
        let p = PathBuf::from(&msi_path);
        assert!(
            p.is_file(),
            "VEYXON_MSI_PATH points to missing file: {}",
            p.display()
        );
        let abs = fs::canonicalize(&p).unwrap_or(p);
        println!("cargo:rerun-if-changed={}", abs.display());
        println!("cargo:rustc-env=VEYXON_EMBEDDED_MSI={}", abs.display());
        println!("cargo:rustc-env=VEYXON_IS_STUB=0");
    } else {
        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
        let stub = out_dir.join("veyxon_stub.msi");
        let _ = fs::write(&stub, b"VEYXON_MSI_STUB");
        println!("cargo:rustc-env=VEYXON_EMBEDDED_MSI={}", stub.display());
        println!("cargo:rustc-env=VEYXON_IS_STUB=1");
    }
}
