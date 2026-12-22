# VEYXON Project Charter

**Status:** Milestone 0 — Draft Baseline  
**Labels:** `CONFIRMED` (founder-directed) | `PROPOSED` (recommended) | `OPEN` (needs approval)

## 1. Vision — `CONFIRMED`

VEYXON aims to be a **simple, powerful, universal programming language** with a strong focus on **AI development**—approachable enough for beginners to write useful programs immediately, yet capable enough for professionals to build high-performance, secure, cross-platform software.

## 2. Mission — `PROPOSED`

Design and implement an ergonomic, statically typed, security-conscious programming language and modular toolchain (built in Rust) that evolves incrementally through real-world testing without overcommitting early to unvalidated complexity.

## 3. Core Goals — `CONFIRMED`

1. **Beginner-friendly syntax:** Short, readable, English-like code with minimal boilerplate.
2. **Professional capabilities:** Features and tooling suitable for serious production software.
3. **High performance and memory efficiency:** Architectural path toward fast, low-overhead native execution (not yet implemented or benchmarked).
4. **Static typing with automatic type inference:** Catch type errors early without forcing verbose annotations everywhere.
5. **Memory management:** Automatic memory management by default, with advanced low-level control options for experienced developers.
6. **Multi-paradigm support:** Procedural, object-oriented (OOP), functional, and data-oriented programming.
7. **Safe concurrency:** Support for async/await and parallel execution with safety-oriented defaults.
8. **Security-first design:** Safe defaults, explicit permissions/sandboxing, dependency integrity, and secure primitives.
9. **Modular standard library:** Extensive over time, organized into lean opt-in modules rather than a monolithic runtime.
10. **Broad domain applicability:** Full-stack web, Android, desktop, game development, AI/ML, cybersecurity, automation, and systems programming.

## 4. Target Platforms

| Tier | Platforms | Status |
| --- | --- | --- |
| Primary targets | Windows, Linux, Android, Web | `CONFIRMED` |
| Future possibilities | Servers, cloud, containers, IoT | `OPEN` (direction noted) |
| Excluded | macOS, iOS | `CONFIRMED` (not target platforms) |

## 5. Security and Quality Principles — `CONFIRMED`

- **Memory safety and safe defaults:** Prevent common classes of memory corruption by default; isolate any opt-in unsafe/low-level operations.
- **Dependency integrity and package verification:** Signed/checksummed packages, reproducible lockfiles, and supply-chain verification as part of the package manager design.
- **Sandboxing and permissions:** Capability/permission-oriented execution controls (e.g., filesystem, network, process access) designed into the runtime and tooling.
- **Safe concurrency:** Design primitives that discourage data races and make concurrency errors easier to detect and avoid.
- **Secure networking and cryptography:** Prefer well-audited, modern standards and safe-by-default TLS/crypto APIs rather than custom cryptographic algorithms.
- **Authorized cybersecurity and security research:** Provide clean scripting, networking, parsing, and automation primitives suitable for **authorized** security testing, defense, and research.
- **Friendly error messages:** Every compiler/runtime diagnostic should explain *what* went wrong, *where* it happened, and *how* to fix it.

### Honest Limitations (Non-Guarantees)

- VEYXON **cannot** promise that applications written in VEYXON are impossible to hack (application logic bugs, misconfigurations, compromised credentials, and third-party vulnerabilities remain possible).
- VEYXON **cannot** guarantee that every deadlock or logic-level concurrency bug can be statically prevented.
- Early interpreter milestones will prioritize correctness, clarity, and safety over peak runtime speed; performance targets are long-term engineering goals, not current results.

## 6. Project Scope & Non-Goals

### In Scope for Early Milestones (M0–M2) — `PROPOSED`
- Minimal, unambiguous core grammar and AST.
- Rust-based lexer, parser, interpreter, and REPL.
- Core static type inference prototype and friendly diagnostics.
- Automated test suite and minimal standard I/O.

### Out of Scope for Early Milestones — `PROPOSED`
- Native LLVM backend and WebAssembly backend (planned for later milestones).
- GUI frameworks, game engines, Android packaging, and AI/ML tensor runtimes.
- Full package registry infrastructure or paid cloud services.
- Self-hosting compiler (writing VEYXON in VEYXON).
- macOS and iOS support (`CONFIRMED` excluded).

## 7. Development Constraints & Realism — `CONFIRMED` / `PROPOSED`

- **Small team (`CONFIRMED`):** Favor modular, clean, well-tested code over premature optimization or sprawling frameworks.
- **Zero paid dependencies (`CONFIRMED`):** Use open-source tools, local builds, and free-tier/standard tooling (GitHub private repo, Cargo, Rust, later LLVM/WASM toolchains).
- **No premature implementation (`CONFIRMED`):** Milestone 0 establishes foundation documents only.
- **Evolutionary design (`PROPOSED`):** Keep language and IR boundaries clean so syntax, GC/memory strategy, and backends can evolve without rewriting the entire compiler.

## 8. Governance — `PROPOSED`

- Final approval on language syntax, semantics, and milestone scope rests with the **founder**.
- Changes to `CONFIRMED` decisions should be recorded in [DECISIONS_AND_OPEN_QUESTIONS.md](./DECISIONS_AND_OPEN_QUESTIONS.md) before implementation diverges.
