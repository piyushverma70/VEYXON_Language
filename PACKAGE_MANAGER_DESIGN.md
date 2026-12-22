# VEYXON Package Manager Design (`PROPOSED` — Milestone 8.8)

**Status:** `PROPOSED` (Milestone 8.8 Foundation)  
**Crate:** `crates/veyxon-pkg`<br>
**CLI Namespace:** `veyxon pkg <subcommand>`

> Note: All manifest fields, lockfile schemas, registry protocols, and package import integrations introduced in Milestone 8.8 are **PROPOSED** pending founder review. Confirmed language decisions (`D-001`–`D-021`) remain unchanged.

---

## 1. Package Identity & Naming Rules

- **Package Name:** `[a-z][a-z0-9_]{0,63}` (lowercase ASCII letters, digits, underscores; starts with a letter; max 64 chars).
- **Reserved Names:** Standard library module names (`math`, `string`, `time`, `list`, `map`, `fs`, `env`) and VEYXON keywords (`if`, `else`, `end`, `var`, `function`, `return`, `show`, `repeat`, `times`, `while`, `for`, `in`, `break`, `continue`, `use`, `true`, `false`, `and`, `or`, `not`) are rejected to prevent ambiguous `use <name>` resolution.
- **Versioning:** [Semantic Versioning 2.0.0](https://semver.org/) (`MAJOR.MINOR.PATCH`, optional pre-release/build metadata) via the `semver` crate.

---

## 2. Project Manifest (`veyxon.toml`)

Manifests are parsed strictly (`#[serde(deny_unknown_fields)]`): unknown or malformed fields produce explicit diagnostics and are never silently ignored.

```toml
[package]
name = "hello_app"       # Mandatory: valid package identifier
version = "0.1.0"        # Mandatory: valid SemVer 2.0.0 string
edition = "1"            # Mandatory: currently "1"
entry = "src/lib.vy"     # Optional: defaults to src/lib.vy, then main.vy, then <name>.vy
description = "..."      # Optional metadata
authors = ["..."]        # Optional metadata
license = "MIT"          # Optional metadata
repository = "https://..." # Optional metadata

[dependencies]
math_utils = { path = "../math_utils" }
json_kit = "^1.2.0"
crypto_kit = { version = ">=1.0.0, <2.0.0", registry = "local" }

[registries.local]
url = "file:///path/to/registry"
require_signatures = true
```

### Mandatory vs Optional Fields
- **`[package]`**: `name`, `version`, `edition` are **mandatory**. `entry`, `description`, `authors`, `license`, `repository` are **optional**.
- **`[dependencies]`**: optional table; each entry is either a SemVer requirement string or a table specifying either `path` (local path dependency) or `version` (registry dependency, with optional `registry` name). Mixing `path` and `version` in a single dependency spec is rejected.
- **`[registries]`**: optional named registry table (`url` mandatory, `require_signatures` optional boolean defaulting to `true`).

---

## 3. Dependency Resolution & Graph

- **Deterministic Resolution:** Dependencies are iterated in sorted `BTreeMap` order. Candidate versions are sorted descending (highest compatible SemVer first) so resolution is 100% deterministic.
- **Transitive Dependencies:** Resolved recursively across both local path packages and registry packages.
- **Conflict Detection:** If two dependents require incompatible version constraints or different sources for the same package name, resolution fails with a diagnostic naming both requesters and their constraints.
- **Cycle Detection:** Depth-first traversal maintains an active resolution stack; any cycle `A -> B -> A` is rejected with the full cycle path.
- **Duplicate Identifiers:** Duplicate dependency keys in `veyxon.toml` are rejected at parse time.

---

## 4. Lockfile (`veyxon.lock`)

`veyxon.lock` records the exact resolved dependency graph in deterministic sorted order (`BTreeMap` / sorted `[[package]]` entries):

```toml
version = 1

[[package]]
name = "math_utils"
version = "0.1.0"
source = "path+../math_utils"
checksum = "sha256:..."
dependencies = []
```

- **Atomic Updates:** Written to a temporary sibling file (`.veyxon.lock.tmp.<pid>`) and renamed atomically.
- **Reproducibility:** `veyxon pkg install` validates and reuses an existing `veyxon.lock` whose root dependencies match `veyxon.toml` without rewriting it. `veyxon pkg update` explicitly re-resolves versions and updates `veyxon.lock`. `veyxon pkg verify` recomputes SHA-256 checksums (and Ed25519 signatures for signed registry packages) and fails on any mismatch or missing file.

---

## 5. Secure Package Cache

- **Location:** Configurable via `VEYXON_PKG_CACHE` environment variable; otherwise defaults to OS user cache (`%LOCALAPPDATA%\veyxon\pkg-cache` on Windows, `$XDG_CACHE_HOME/veyxon/pkg-cache` or `$HOME/.cache/veyxon/pkg-cache` on Unix). Never hardcodes developer-specific drive letters.
- **Content-Addressed Layout:**
  - `<cache>/tarballs/<sha256>.tar.gz` — verified compressed package archives.
  - `<cache>/extracted/<name>-<version>-<sha256_16>/` — read-only/isolated extracted package trees.
  - `<cache>/staging/` — temporary atomic extraction directories, cleaned up on failure.
- **Safety:** Duplicate downloads are avoided when a cached tarball matches the expected SHA-256. Corrupt cache entries are detected and rejected. No install scripts or package code are ever executed during installation.

---

## 6. Registry Foundation & Cryptographic Trust Model

### Registry Metadata Format
- `<registry_root>/keys.json`: Trusted public keys (`key_id`, `algorithm: "ed25519"`, `public_key_hex`, `status: "active" | "rotated" | "revoked"`).
- `<registry_root>/index/<name>.json`: Version list with `version`, `tarball` (relative path or HTTPS URL), `sha256`, `yanked`, `dependencies`, and `signatures` (`[{ key_id, ed25519_sig_hex }]`).

### Cryptographic Verification (`sha2` + `ed25519-dalek`)
1. **Integrity:** Every downloaded/local archive and local path package directory has its deterministic SHA-256 digest computed and verified.
2. **Authenticity:** For registry packages, the canonical signing message is:
   `veyxon-pkg-v1:<name>:<version>:<sha256_hex>`
   verified using Ed25519 against explicitly trusted public keys from the registry trust store (`keys.json` / user-configured trusted keys).
3. **Trust Policy:**
   - Never embed private signing keys in the VEYXON repository.
   - Never trust a package merely because its checksum came from the same untrusted download.
   - Revoked keys (`status = "revoked"`) are unconditionally rejected.
   - Rotated keys remain valid for verifying existing packages unless explicitly revoked.
   - Missing signatures are rejected whenever `require_signatures = true` (the default); signature verification is never silently downgraded.
4. **Transport:** Supports `file://` / local directory registries for reproducible offline/CI testing and defines the `https://` registry protocol (remote HTTPS client deferred until a public/self-hosted test registry is needed, avoiding unverified network dependencies in offline CI).

---

## 7. Untrusted Archive Extraction Security

All `.tar.gz` archives are treated as untrusted input and validated entry-by-entry before any file is written:
- Reject path traversal (`..` components).
- Reject absolute paths (`/etc/passwd`, `\Windows\...`).
- Reject Windows drive prefixes (`C:\...`) and UNC paths (`\\...`).
- Reject symbolic links, hard links, FIFOs, and device nodes.
- Reject duplicate archive entry paths.
- Enforce maximum compressed size (16 MiB), maximum uncompressed total size (64 MiB), and decompression ratio guard (max 50x above 1 MiB) to mitigate zip bombs.
- Extract strictly inside an atomic staging directory within the package cache, then atomically rename into `<cache>/extracted/`. Clean up staging on any failure.

---

## 8. CLI Commands & Module/LSP Integration

- `veyxon pkg init [--name <name>]` — creates a valid `veyxon.toml`.
- `veyxon pkg add <name> (--path <dir> | --version <req>) [--registry <reg>]` — adds/validates dependency in `veyxon.toml`.
- `veyxon pkg remove <name>` — removes dependency from `veyxon.toml`.
- `veyxon pkg install` — resolves (or reuses `veyxon.lock`), verifies, caches, and extracts dependencies.
- `veyxon pkg update` — re-resolves compatible versions and updates `veyxon.lock`.
- `veyxon pkg tree` — prints the resolved dependency tree.
- `veyxon pkg verify` — verifies `veyxon.lock` integrity and signatures against installed/cached packages.
- `veyxon pkg cache <path|clean>` — inspects or cleans the package cache.

### Module System Integration (`use <package>`)
- Existing `use "relative.vy"` and `use <std>` (`math`, `string`, `time`, `list`, `map`, `fs`, `env`) continue unchanged.
- `use <package>` checks if `<package>` is a declared dependency in the nearest ancestor `veyxon.toml` (resolved via `veyxon.lock` or local manifest), loads its entry `.vy` file (and its internal relative imports bounded to that package's root), and makes its top-level functions available to `veyxon-sema`, `veyxon-interp`, `veyxon-ir`, `veyxon-vm`, `veyxon-backend-llvm`, `veyxon-backend-wasm`, and `veyxon-lsp` (diagnostics + Go to Definition).
