use std::env;
use std::path::PathBuf;
use std::process;

use veyxon_pkg::{
    add_dependency, format_dependency_tree, init_manifest, install_project, publish_package_from,
    remove_dependency, resolve_dependencies, update_project, verify_project, Manifest,
    PackageCache,
};

pub fn run_pkg(args: &[String]) {
    if args.is_empty() {
        print_pkg_usage();
        process::exit(2);
    }

    let sub = args[0].as_str();
    let rest = &args[1..];
    let cwd = env::current_dir().unwrap_or_else(|e| {
        eprintln!("error: failed to determine current directory: {}", e);
        process::exit(1);
    });

    let res: Result<(), String> = match sub {
        "help" | "--help" | "-h" => {
            print_pkg_usage_stdout();
            return;
        }
        "init" => handle_init(&cwd, rest),
        "add" => handle_add(&cwd, rest),
        "remove" => handle_remove(&cwd, rest),
        "install" => handle_install(&cwd),
        "update" => handle_update(&cwd),
        "tree" => handle_tree(&cwd),
        "verify" => handle_verify(&cwd),
        "cache" => handle_cache(rest),
        "publish" => handle_publish(&cwd, rest),
        other => Err(format!(
            "unknown 'veyxon pkg' subcommand '{}'. Run 'veyxon pkg --help' for usage.",
            other
        )),
    };

    if let Err(err) = res {
        eprintln!("{}", err);
        process::exit(1);
    }
}

fn handle_init(cwd: &PathBuf, args: &[String]) -> Result<(), String> {
    let mut name: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--name" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "missing value after --name".to_string())?;
                name = Some(val.clone());
            }
            other => {
                return Err(format!(
                    "unexpected argument '{}' for 'veyxon pkg init'",
                    other
                ))
            }
        }
        i += 1;
    }

    let manifest = init_manifest(cwd, name.as_deref()).map_err(|e| e.to_string())?;
    println!(
        "Initialized VEYXON package '{}' v{} in veyxon.toml",
        manifest.package.name, manifest.package.version
    );
    Ok(())
}

fn handle_add(cwd: &PathBuf, args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err(
            "usage: veyxon pkg add <package> (--path <dir> | --version <req>) [--registry <name>]"
                .to_string(),
        );
    }
    let pkg_name = args[0].as_str();
    let mut path: Option<String> = None;
    let mut version: Option<String> = None;
    let mut registry: Option<String> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--path" => {
                i += 1;
                path = Some(
                    args.get(i)
                        .ok_or_else(|| "missing directory after --path".to_string())?
                        .clone(),
                );
            }
            "--version" => {
                i += 1;
                version = Some(
                    args.get(i)
                        .ok_or_else(|| "missing version constraint after --version".to_string())?
                        .clone(),
                );
            }
            "--registry" => {
                i += 1;
                registry = Some(
                    args.get(i)
                        .ok_or_else(|| "missing registry name after --registry".to_string())?
                        .clone(),
                );
            }
            other => {
                return Err(format!(
                    "unexpected argument '{}' for 'veyxon pkg add'",
                    other
                ))
            }
        }
        i += 1;
    }

    let project_root = veyxon_pkg::find_manifest_dir(cwd).unwrap_or_else(|| cwd.clone());
    add_dependency(
        &project_root,
        pkg_name,
        path.as_deref(),
        version.as_deref(),
        registry.as_deref(),
    )
    .map_err(|e| e.to_string())?;
    println!("Added dependency '{}' to veyxon.toml", pkg_name);
    Ok(())
}

fn handle_remove(cwd: &PathBuf, args: &[String]) -> Result<(), String> {
    if args.len() != 1 {
        return Err("usage: veyxon pkg remove <package>".to_string());
    }
    let project_root = veyxon_pkg::find_manifest_dir(cwd).unwrap_or_else(|| cwd.clone());
    remove_dependency(&project_root, &args[0]).map_err(|e| e.to_string())?;
    println!("Removed dependency '{}' from veyxon.toml", args[0]);
    Ok(())
}

fn handle_install(cwd: &PathBuf) -> Result<(), String> {
    let project_root = veyxon_pkg::find_manifest_dir(cwd).unwrap_or_else(|| cwd.clone());
    let cache = PackageCache::from_env().map_err(|e| e.to_string())?;
    let (graph, wrote_lock) = install_project(&project_root, &cache).map_err(|e| e.to_string())?;
    let status = if wrote_lock {
        "updated veyxon.lock"
    } else {
        "veyxon.lock unchanged"
    };
    println!(
        "Installed {} package(s) for '{}' ({})",
        graph.packages.len(),
        graph.root_name,
        status
    );
    Ok(())
}

fn handle_update(cwd: &PathBuf) -> Result<(), String> {
    let project_root = veyxon_pkg::find_manifest_dir(cwd).unwrap_or_else(|| cwd.clone());
    let cache = PackageCache::from_env().map_err(|e| e.to_string())?;
    let (graph, wrote_lock) = update_project(&project_root, &cache).map_err(|e| e.to_string())?;
    let status = if wrote_lock {
        "updated veyxon.lock"
    } else {
        "already up to date"
    };
    println!(
        "Updated {} package(s) for '{}' ({})",
        graph.packages.len(),
        graph.root_name,
        status
    );
    Ok(())
}

fn handle_tree(cwd: &PathBuf) -> Result<(), String> {
    let project_root = veyxon_pkg::find_manifest_dir(cwd).unwrap_or_else(|| cwd.clone());
    let manifest = Manifest::load_from_dir(&project_root).map_err(|e| e.to_string())?;
    let cache = PackageCache::from_env().map_err(|e| e.to_string())?;
    let graph =
        resolve_dependencies(&project_root, &manifest, &cache).map_err(|e| e.to_string())?;
    print!("{}", format_dependency_tree(&graph));
    Ok(())
}

fn handle_verify(cwd: &PathBuf) -> Result<(), String> {
    let project_root = veyxon_pkg::find_manifest_dir(cwd).unwrap_or_else(|| cwd.clone());
    let cache = PackageCache::from_env().map_err(|e| e.to_string())?;
    let report = verify_project(&project_root, &cache).map_err(|e| e.to_string())?;
    let signature_status = if report.unsigned_dev_packages == 0 {
        format!("{} registry signature(s) verified", report.signed_packages)
    } else {
        format!(
            "{} registry signature(s) verified; {} explicitly unsigned development package(s)",
            report.signed_packages, report.unsigned_dev_packages
        )
    };
    println!(
        "Verified {} locked package(s) in veyxon.lock (SHA-256; {})",
        report.lockfile.packages.len(),
        signature_status
    );
    Ok(())
}

fn handle_publish(cwd: &PathBuf, args: &[String]) -> Result<(), String> {
    let mut registry_dir = PathBuf::from("registry");
    let mut repository: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--registry-dir" => {
                i += 1;
                registry_dir = PathBuf::from(args.get(i).ok_or("--registry-dir needs a path")?);
            }
            "--repository" => {
                i += 1;
                repository = Some(args.get(i).ok_or("--repository needs a git URL")?.clone());
            }
            other => return Err(format!("unknown publish option '{}'", other)),
        }
        i += 1;
    }
    let reg = if registry_dir.is_absolute() {
        registry_dir
    } else {
        cwd.join(registry_dir)
    };
    let entry =
        publish_package_from(cwd, &reg, repository.as_deref()).map_err(|e| e.to_string())?;
    println!("Published {} (sha256 {})", entry.tarball, entry.sha256);
    println!(
        "Index updated in {}. Commit the registry directory to publish.",
        reg.display()
    );
    Ok(())
}

fn handle_cache(args: &[String]) -> Result<(), String> {
    let cache = PackageCache::from_env().map_err(|e| e.to_string())?;
    match args.first().map(String::as_str) {
        None | Some("path") => {
            println!("{}", cache.root().display());
            Ok(())
        }
        Some("clean") => {
            cache.clean().map_err(|e| e.to_string())?;
            println!("Cleaned package cache at {}", cache.root().display());
            Ok(())
        }
        Some(other) => Err(format!(
            "unknown 'veyxon pkg cache' action '{}'. Expected 'path' or 'clean'.",
            other
        )),
    }
}

fn print_pkg_usage() {
    print_pkg_usage_to(&mut std::io::stderr());
}

fn print_pkg_usage_stdout() {
    print_pkg_usage_to(&mut std::io::stdout());
}

fn print_pkg_usage_to(out: &mut dyn std::io::Write) {
    use std::io::Write as _;
    let _ = writeln!(out, "VEYXON Package Manager (`veyxon pkg`)");
    let _ = writeln!(out, "Usage:");
    let _ = writeln!(
        out,
        "  veyxon pkg init [--name <name>]                      Create veyxon.toml"
    );
    let _ = writeln!(
        out,
        "  veyxon pkg add <pkg> --path <dir>                    Add local path dependency"
    );
    let _ = writeln!(
        out,
        "  veyxon pkg add <pkg> --version <req> [--registry r]  Add registry dependency"
    );
    let _ = writeln!(
        out,
        "  veyxon pkg remove <pkg>                              Remove dependency"
    );
    let _ =
        writeln!(out,
        "  veyxon pkg install                                   Resolve & install via veyxon.lock"
    );
    let _ =
        writeln!(out,
        "  veyxon pkg update                                    Re-resolve & update veyxon.lock"
    );
    let _ = writeln!(
        out,
        "  veyxon pkg tree                                      Display dependency tree"
    );
    let _ = writeln!(
        out,
        "  veyxon pkg verify                                    Verify SHA-256 & signatures"
    );
    let _ = writeln!(
        out,
        "  veyxon pkg cache [path|clean]                        Inspect or clean package cache"
    );
}
