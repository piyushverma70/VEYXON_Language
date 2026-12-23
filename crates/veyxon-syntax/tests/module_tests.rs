use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use veyxon_syntax::load_project;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn make_temp_dir(label: &str) -> PathBuf {
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "veyxon_mod_test_{}_{}_{}",
        std::process::id(),
        label,
        id
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_file(dir: &Path, name: &str, content: &str) -> PathBuf {
    let p = dir.join(name);
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(&p, content).expect("write file");
    p
}

#[test]
fn load_basic_and_nested_modules_deduplicated() {
    let entry = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/modules/main.ve");
    let loaded = load_project(&entry).expect("examples/modules/main.ve should load");
    // math_utils.ve, greeting.ve, main.ve — math_utils.ve loaded exactly once!
    assert_eq!(loaded.module_files.len(), 3);
    assert!(loaded.module_files[0].ends_with("math_utils.ve"));
    assert!(loaded.module_files[1].ends_with("greeting.ve"));
    assert!(loaded.module_files[2].ends_with("main.ve"));
}

#[test]
fn load_multiple_imports_and_skip_imported_top_level_stmts() {
    let dir = make_temp_dir("multi");
    write_file(
        &dir,
        "a.ve",
        "show \"should not run\"\nfunction fa()\nreturn 1\nend\n",
    );
    write_file(&dir, "b.ve", "function fb()\nreturn 2\nend\n");
    let main = write_file(
        &dir,
        "main.ve",
        "use \"a.ve\"\nuse \"b.ve\"\nshow fa() + fb()\n",
    );
    let loaded = load_project(&main).expect("should load multiple imports");
    assert_eq!(loaded.module_files.len(), 3);
    // Only 2 imported Function decls + 1 entry Show stmt (no imported Show stmt).
    assert_eq!(loaded.program.statements.len(), 3);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn error_missing_imported_file() {
    let dir = make_temp_dir("missing");
    let main = write_file(&dir, "main.ve", "use \"does_not_exist.ve\"\n");
    let (errs, _) = load_project(&main).expect_err("should fail on missing import");
    assert_eq!(errs[0].code, "M001");
    assert!(errs[0].message.contains("does_not_exist.ve"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn error_invalid_import_extension() {
    let dir = make_temp_dir("ext");
    write_file(&dir, "bad.txt", "hello");
    let main = write_file(&dir, "main.ve", "use \"bad.txt\"\n");
    let (errs, _) = load_project(&main).expect_err("should reject non-.ve import");
    assert_eq!(errs[0].code, "M002");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn error_circular_import() {
    let dir = make_temp_dir("cycle");
    write_file(&dir, "a.ve", "use \"b.ve\"\nfunction fa()\nreturn 1\nend\n");
    write_file(&dir, "b.ve", "use \"a.ve\"\nfunction fb()\nreturn 2\nend\n");
    let main = write_file(&dir, "main.ve", "use \"a.ve\"\nshow fa()\n");
    let (errs, _) = load_project(&main).expect_err("should detect cycle");
    assert_eq!(errs[0].code, "M004");
    assert!(errs[0].message.contains("Circular import"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn error_duplicate_function_names() {
    let dir = make_temp_dir("dupfn");
    write_file(&dir, "a.ve", "function same()\nreturn 1\nend\n");
    write_file(&dir, "b.ve", "function same()\nreturn 2\nend\n");
    let main = write_file(&dir, "main.ve", "use \"a.ve\"\nuse \"b.ve\"\nshow same()\n");
    let (errs, _) = load_project(&main).expect_err("should reject duplicate function");
    assert_eq!(errs[0].code, "M005");
    assert!(errs[0].message.contains("Duplicate function 'same'"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn error_path_escape_outside_project_root() {
    let parent = make_temp_dir("escape");
    write_file(&parent, "secret.ve", "function leak()\nreturn 42\nend\n");
    let project = parent.join("app");
    fs::create_dir_all(&project).expect("create app dir");
    let main = write_file(&project, "main.ve", "use \"../secret.ve\"\nshow leak()\n");
    let (errs, _) = load_project(&main).expect_err("should block path escape");
    assert_eq!(errs[0].code, "M003");
    assert!(errs[0].message.contains("escapes the project root"));
    let _ = fs::remove_dir_all(&parent);
}
