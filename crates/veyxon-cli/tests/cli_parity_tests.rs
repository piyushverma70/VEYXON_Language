use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn veyxon_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_veyxon"))
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "veyxon_cli_parity_{}_{}_{}",
        tag,
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_cmd(cwd: &Path, args: &[&str]) -> std::process::Output {
    Command::new(veyxon_bin())
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn cli_check_run_and_vm_parity_for_unannotated_functions() {
    let dir = temp_dir("unannotated_fn");

    // 1. Uncalled unannotated function -> check, run, and vm must all reject with S019.
    let uncalled_one = dir.join("uncalled_one.ve");
    fs::write(
        &uncalled_one,
        "function f(x)\n    return x + 1\nend\nshow 1\n",
    )
    .unwrap();
    for args in [
        vec!["check", "uncalled_one.ve"],
        vec!["run", "uncalled_one.ve"],
        vec!["vm", "uncalled_one.ve"],
    ] {
        let out = run_cmd(&dir, &args);
        assert!(
            !out.status.success(),
            "{:?} unexpectedly succeeded (stdout={})",
            args,
            String::from_utf8_lossy(&out.stdout)
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("S019") && !stderr.contains("IR001"),
            "unexpected stderr for {:?}: {}",
            args,
            stderr
        );
    }

    // 2. Uncalled invalid unannotated body -> must not be silently ignored on any path.
    let uncalled_bad = dir.join("uncalled_bad.ve");
    fs::write(
        &uncalled_bad,
        "function bad(x)\n    return x + \"hi\"\nend\nshow 1\n",
    )
    .unwrap();
    for args in [
        vec!["check", "uncalled_bad.ve"],
        vec!["run", "uncalled_bad.ve"],
        vec!["vm", "uncalled_bad.ve"],
    ] {
        let out = run_cmd(&dir, &args);
        assert!(!out.status.success(), "{:?} unexpectedly succeeded", args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("S019"), "stderr for {:?}: {}", args, stderr);
    }

    // 3. Called unannotated function -> check, run, and vm must all succeed with identical output.
    let called = dir.join("called.ve");
    fs::write(
        &called,
        "function f(x)\n    return x + 1\nend\nshow f(41)\n",
    )
    .unwrap();
    let chk = run_cmd(&dir, &["check", "called.ve"]);
    assert!(
        chk.status.success(),
        "{}",
        String::from_utf8_lossy(&chk.stderr)
    );
    let run_out = run_cmd(&dir, &["run", "called.ve"]);
    assert!(
        run_out.status.success(),
        "{}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let vm_out = run_cmd(&dir, &["vm", "called.ve"]);
    assert!(
        vm_out.status.success(),
        "{}",
        String::from_utf8_lossy(&vm_out.stderr)
    );
    assert_eq!(run_out.stdout, vm_out.stdout);
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "42");

    // 4. Uncalled annotated and zero-parameter functions -> check, run, and vm must all succeed.
    let typed = dir.join("uncalled_typed.ve");
    fs::write(
        &typed,
        "function f(x: i32)\n    return x + 1\nend\nfunction five()\n    return 5\nend\nshow 1\n",
    )
    .unwrap();
    let chk_t = run_cmd(&dir, &["check", "uncalled_typed.ve"]);
    assert!(
        chk_t.status.success(),
        "{}",
        String::from_utf8_lossy(&chk_t.stderr)
    );
    let run_t = run_cmd(&dir, &["run", "uncalled_typed.ve"]);
    assert!(
        run_t.status.success(),
        "{}",
        String::from_utf8_lossy(&run_t.stderr)
    );
    let vm_t = run_cmd(&dir, &["vm", "uncalled_typed.ve"]);
    assert!(
        vm_t.status.success(),
        "{}",
        String::from_utf8_lossy(&vm_t.stderr)
    );
    assert_eq!(run_t.stdout, vm_t.stdout);
    assert_eq!(String::from_utf8_lossy(&run_t.stdout).trim(), "1");

    let _ = fs::remove_dir_all(&dir);
}
