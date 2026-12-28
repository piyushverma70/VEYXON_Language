# Contributing to VEYXON

Thank you for your interest in VEYXON.

## Current contribution status

**The repository is public, but external code contributions are not being accepted yet.** VEYXON is source-available under the [VEYXON Custom Licence](./LICENSE) from v1.2.4 (versions up to v1.2.3 remain MIT OR Apache-2.0; see [LICENSING_HISTORY.md](./LICENSING_HISTORY.md)). Contributors must agree to the [Contributor Licence Agreement](./CLA.md) in their pull request. The maintainer has not opened the external contribution process. Do not submit code changes or assume pull requests will be accepted until that process is explicitly announced.

The project license does not override the separate licenses or notices of third-party dependencies and bundled components.

## Repository scope

This public repository contains the VEYXON language and developer-facing source, tooling, tests, examples, and documentation. Internal working notes, private agent instructions, private audit records, local machine setup, and unrelated workspace files belong in a separate private workspace and must not be added here.

## Public-release safety checklist

Before every commit, tag, release, or artifact upload:

- [ ] Inspect the staged file list and the complete staged diff.
- [ ] Check for secrets, tokens, private keys, private data, and internal files.
- [ ] Check for generated build output and unrelated files.
- [ ] Confirm third-party license and attribution requirements are met.
- [ ] Confirm workflows do not expose credentials and use least-privilege permissions.
- [ ] Review the final public commit before pushing.

`.gitignore` does not untrack committed files or remove them from Git history. If a credential is exposed, revoke or rotate it immediately.

## Preparing a future contribution

Once contributions are enabled:

1. Open an issue before substantial changes so the scope and design can be discussed.
2. Keep changes focused and consistent with the existing crate boundaries.
3. Preserve the repository's decision labels: `CONFIRMED`, `PROPOSED`, and `OPEN`.
4. Add or update tests for behavior changes.
5. Update the relevant design document, roadmap entry, or changelog when behavior or project direction changes.
6. Do not include credentials, private keys, tokens, personal data, internal working material, generated build output, or unrelated files.

## Local checks

Use the Rust toolchain documented by the project. The baseline checks are:

```sh
cargo fmt --all -- --check
cargo check --workspace
cargo test --workspace
```

Some native, browser-WASM, and WASI integration checks require the external LLVM, linker, Node.js, Wasmtime, and wasm-tools dependencies installed by the corresponding GitHub Actions workflows. Run the relevant workflow or reproduce its setup before claiming those targets are verified.

## Pull request checklist (for when PRs are enabled)

- [ ] The change has a linked issue or an agreed scope.
- [ ] Tests cover the behavior change.
- [ ] Formatting, workspace checks, and relevant target checks pass.
- [ ] Documentation and decision records are updated where needed.
- [ ] No secrets, generated binaries, or unrelated files are included.
- [ ] Performance claims include reproducible measurements and environment details.
