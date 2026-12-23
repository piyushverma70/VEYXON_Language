use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use veyxon_diag::{Diagnostic, Span};
use veyxon_pkg::manifest::is_reserved_std_module;
use veyxon_pkg::PackageTarget;

use crate::ast::{Program, Stmt};

/// Result of loading an entry `.vy` file together with all imported modules.
#[derive(Debug, Clone)]
pub struct LoadedProject {
    pub entry_file: String,
    pub program: Program,
    /// Ordered list of canonical module paths loaded (dependencies first, entry last).
    pub module_files: Vec<PathBuf>,
    /// Source contents keyed by the file string recorded in diagnostics.
    pub sources: HashMap<String, String>,
    /// Source file label where each top-level function was declared.
    pub func_files: HashMap<String, String>,
}

impl LoadedProject {
    pub fn source_for(&self, file: &str) -> &str {
        self.sources.get(file).map(String::as_str).unwrap_or("")
    }
}

struct ModuleLoader {
    project_root: PathBuf,
    packages: BTreeMap<String, PackageTarget>,
    loading_stack: Vec<PathBuf>,
    loaded: HashSet<PathBuf>,
    module_order: Vec<PathBuf>,
    imported_functions: Vec<Stmt>,
    std_imports: Vec<Stmt>,
    seen_std_modules: HashSet<String>,
    func_origins: HashMap<String, (String, Span)>,
    sources: HashMap<String, String>,
    diagnostics: Vec<Diagnostic>,
}

/// Load a `.vy` entry file and recursively resolve `use "..."` imports.
///
/// Provisional Milestone 4.1 rules (PROPOSED):
/// - Imports resolve relative to the importing file.
/// - Canonical paths must remain within the entry file's directory (`project_root`).
/// - Only `.vy` files may be imported.
/// - Each module is loaded once in dependency-first order; cycles are rejected.
/// - Imported files contribute top-level `function` declarations only;
///   their other top-level statements are NOT executed.
/// - Conflicting function names across modules or entry file are errors.
pub fn load_project(
    entry_path: &Path,
) -> Result<LoadedProject, (Vec<Diagnostic>, HashMap<String, String>)> {
    let mut sources = HashMap::new();

    if !has_vy_extension(entry_path) {
        let label = entry_path.display().to_string();
        let d = Diagnostic::error(
            "M002",
            label,
            Span::new(1, 1, 1),
            format!(
                "Unsupported file extension for '{}'. VEYXON source files must use '.vy'.",
                entry_path.display()
            ),
            "Rename the file to use the '.vy' extension.",
        );
        return Err((vec![d], sources));
    }

    let canonical_entry = match fs::canonicalize(entry_path) {
        Ok(p) => p,
        Err(err) => {
            let label = entry_path.display().to_string();
            let d = Diagnostic::error(
                "M001",
                label,
                Span::new(1, 1, 1),
                format!(
                    "Could not find entry file '{}': {}.",
                    entry_path.display(),
                    err
                ),
                "Check that the file path exists and is readable.",
            );
            return Err((vec![d], sources));
        }
    };

    let project_root = canonical_entry
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    let entry_label = entry_path.display().to_string();
    let packages = match veyxon_pkg::resolve_project_packages(&canonical_entry) {
        Ok(Some(pkgs)) => pkgs,
        Ok(None) => BTreeMap::new(),
        Err(err) => {
            let d = Diagnostic::error(
                err.code,
                entry_label,
                Span::new(1, 1, 1),
                err.message,
                err.hint,
            );
            return Err((vec![d], sources));
        }
    };

    let mut loader = ModuleLoader {
        project_root: project_root.clone(),
        packages,
        loading_stack: Vec::new(),
        loaded: HashSet::new(),
        module_order: Vec::new(),
        imported_functions: Vec::new(),
        std_imports: Vec::new(),
        seen_std_modules: HashSet::new(),
        func_origins: HashMap::new(),
        sources: HashMap::new(),
        diagnostics: Vec::new(),
    };

    let entry_stmts = loader.load_file(
        &canonical_entry,
        &entry_label,
        &project_root,
        None,
        true,
        None,
    );
    sources = loader.sources;

    if !loader.diagnostics.is_empty() {
        return Err((loader.diagnostics, sources));
    }

    let mut statements = loader.std_imports;
    statements.extend(loader.imported_functions);
    statements.extend(entry_stmts);

    let func_files = loader
        .func_origins
        .into_iter()
        .map(|(name, (file, _))| (name, file))
        .collect();

    Ok(LoadedProject {
        entry_file: entry_label,
        program: Program { statements },
        module_files: loader.module_order,
        sources,
        func_files,
    })
}

impl ModuleLoader {
    fn load_file(
        &mut self,
        canonical_path: &Path,
        display_name: &str,
        sandbox_root: &Path,
        pkg_prefix: Option<&str>,
        is_entry: bool,
        import_site: Option<(&str, Span)>,
    ) -> Vec<Stmt> {
        if self.loaded.contains(canonical_path) {
            return Vec::new();
        }

        if let Some(cycle_start) = self.loading_stack.iter().position(|p| p == canonical_path) {
            let mut chain: Vec<String> = self.loading_stack[cycle_start..]
                .iter()
                .map(|p| short_name(p))
                .collect();
            chain.push(short_name(canonical_path));
            let (err_file, err_span) = import_site
                .map(|(f, s)| (f.to_string(), s))
                .unwrap_or_else(|| (display_name.to_string(), Span::new(1, 1, 1)));
            self.diagnostics.push(Diagnostic::error(
                "M004",
                err_file,
                err_span,
                format!("Circular import detected: {}.", chain.join(" -> ")),
                "Break the import cycle by moving shared functions into a separate module.",
            ));
            return Vec::new();
        }

        let source = match fs::read_to_string(canonical_path) {
            Ok(content) => content,
            Err(err) => {
                let (err_file, err_span) = import_site
                    .map(|(f, s)| (f.to_string(), s))
                    .unwrap_or_else(|| (display_name.to_string(), Span::new(1, 1, 1)));
                self.diagnostics.push(Diagnostic::error(
                    "M001",
                    err_file,
                    err_span,
                    format!("Could not read module '{}': {}.", display_name, err),
                    "Verify the imported file exists and is readable.",
                ));
                return Vec::new();
            }
        };

        self.sources
            .insert(display_name.to_string(), source.clone());

        let program = match crate::parse(display_name, &source) {
            Ok(p) => p,
            Err(mut errs) => {
                self.diagnostics.append(&mut errs);
                return Vec::new();
            }
        };

        self.loading_stack.push(canonical_path.to_path_buf());
        let base_dir = canonical_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.project_root.clone());

        let mut entry_kept = Vec::new();

        for stmt in program.statements {
            match stmt {
                Stmt::Use { path, span } => {
                    self.resolve_and_load_import(
                        &base_dir,
                        sandbox_root,
                        pkg_prefix,
                        display_name,
                        &path,
                        span,
                    );
                }
                Stmt::UseStd { module, span } => {
                    if is_reserved_std_module(&module) {
                        if self.packages.contains_key(&module) {
                            self.diagnostics.push(Diagnostic::error(
                                "M007",
                                display_name,
                                span,
                                format!(
                                    "Ambiguous module '{}': matches both standard library and a declared package.",
                                    module
                                ),
                                "Rename the package in veyxon.toml so it does not shadow a built-in module.",
                            ));
                        } else if self.seen_std_modules.insert(module.clone()) {
                            self.std_imports.push(Stmt::UseStd { module, span });
                        }
                    } else if let Some(pkg) = self.packages.get(&module).cloned() {
                        let prefix = format!("pkg:{}", pkg.name);
                        let pkg_display = format!(
                            "{}/{}",
                            prefix,
                            pkg.entry_file
                                .strip_prefix(&pkg.package_root)
                                .map(|r| r.display().to_string())
                                .unwrap_or_else(|_| short_name(&pkg.entry_file))
                        );
                        let _ = self.load_file(
                            &pkg.entry_file,
                            &pkg_display,
                            &pkg.package_root,
                            Some(&prefix),
                            false,
                            Some((display_name, span)),
                        );
                    } else if self.seen_std_modules.insert(module.clone()) {
                        self.std_imports.push(Stmt::UseStd { module, span });
                    }
                }
                Stmt::Function {
                    ref name, ref span, ..
                } => {
                    if name.starts_with("__veyxon_") && self.func_origins.contains_key(name) {
                        // Identical v1.2 desugar prelude helper from another
                        // module; keep the first copy.
                    } else if let Some((prev_file, prev_span)) = self.func_origins.get(name) {
                        self.diagnostics.push(Diagnostic::error(
                            "M005",
                            display_name,
                            *span,
                            format!(
                                "Duplicate function '{}' (already declared in '{}' at line {}).",
                                name, prev_file, prev_span.line
                            ),
                            "Rename one of the functions so each top-level function name is unique.",
                        ));
                    } else {
                        self.func_origins
                            .insert(name.clone(), (display_name.to_string(), *span));
                        if is_entry {
                            entry_kept.push(stmt);
                        } else {
                            self.imported_functions.push(stmt);
                        }
                    }
                }
                other => {
                    if is_entry {
                        entry_kept.push(other);
                    }
                    // Imported modules intentionally do not execute top-level statements
                    // in Milestone 4.1 (PROPOSED provisional limitation).
                }
            }
        }

        self.loading_stack.pop();
        self.loaded.insert(canonical_path.to_path_buf());
        self.module_order.push(canonical_path.to_path_buf());
        entry_kept
    }

    fn resolve_and_load_import(
        &mut self,
        base_dir: &Path,
        sandbox_root: &Path,
        pkg_prefix: Option<&str>,
        importing_file: &str,
        raw_path: &str,
        span: Span,
    ) {
        let candidate = base_dir.join(raw_path);

        if !has_vy_extension(&candidate) {
            self.diagnostics.push(Diagnostic::error(
                "M002",
                importing_file,
                span,
                format!(
                    "Unsupported import extension in '{}'. Only '.vy' files can be imported.",
                    raw_path
                ),
                "Change the import path to a '.vy' file inside the project directory.",
            ));
            return;
        }

        let canonical = match fs::canonicalize(&candidate) {
            Ok(p) => p,
            Err(_) => {
                self.diagnostics.push(Diagnostic::error(
                    "M001",
                    importing_file,
                    span,
                    format!("Imported module '{}' was not found.", raw_path),
                    format!(
                        "Check that '{}' exists relative to '{}'.",
                        raw_path, importing_file
                    ),
                ));
                return;
            }
        };

        if !canonical.starts_with(sandbox_root) {
            self.diagnostics.push(Diagnostic::error(
                "M003",
                importing_file,
                span,
                format!(
                    "Import '{}' escapes the project root directory and is not allowed.",
                    raw_path
                ),
                "Keep imported '.vy' files inside the entry file's directory tree.",
            ));
            return;
        }

        if !canonical.is_file() {
            self.diagnostics.push(Diagnostic::error(
                "M001",
                importing_file,
                span,
                format!("Imported path '{}' is not a file.", raw_path),
                "Import a specific '.vy' file instead of a directory.",
            ));
            return;
        }

        let rel_name = canonical
            .strip_prefix(sandbox_root)
            .map(|rel| rel.display().to_string())
            .unwrap_or_else(|_| raw_path.to_string());
        let display_name = match pkg_prefix {
            Some(prefix) => format!("{}/{}", prefix, rel_name),
            None => rel_name,
        };

        let _ = self.load_file(
            &canonical,
            &display_name,
            sandbox_root,
            pkg_prefix,
            false,
            Some((importing_file, span)),
        );
    }
}

fn has_vy_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("vy"))
}

fn short_name(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("module")
        .to_string()
}
