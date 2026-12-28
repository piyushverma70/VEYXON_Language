# VEYXON Open-Source License & Legal Readiness Audit

**Project:** VEYXON (`VEYXON — Created by Piyush Verma`)<br>
**Repository:** `piyushverma70/VEYXON_Language` (in-place rename target of `piyushverma70/VYRON_Language`)<br>
**Audit Date:** 2026-12-21<br>
**Current Gate Verdict:** Internal technical & founder-approved governance records **COMPLETE** (stable `v1.0.0` published **21 December 2026** with founder approval). Ownership is recorded in [OWNERSHIP.md](./OWNERSHIP.md) (PR #20) and [FOUNDER_OWNERSHIP_DECLARATION.md](./FOUNDER_OWNERSHIP_DECLARATION.md) (`FINAL — Founder-Approved`, unsigned declaration record): founder and intended sole owner **Piyush Verma** declares personal ownership, sole human authorship with AI tools used under his direction, and that his historical Git identities are his own. VybronX has permission to use and promote VEYXON, not ownership; MIT/Apache-2.0 public usage rights remain intact, and third-party components retain their respective owners and licenses. This is a founder declaration, not a legally executed copyright assignment or independent legal verification. Paid legal review (`EXTERNAL REVIEW`), trademark registration, and code-signing certificates are planned for a future phase; none are marked complete. Stable `v1.0.0` was published on 21 December 2026 with founder approval.

> **Disclaimer:** This document records technical repository evidence (SPDX metadata, lockfiles, asset provenance, Git commit records, and packaging verification). It is **not** formal legal advice and does not substitute for qualified intellectual-property counsel.

---

## 1. Status Classification Key

- **COMPLETE:** Supported by actual repository/packaging evidence (free internal work).
- **PENDING:** Founder review, signature, or repository action required (free internal work).
- **EXTERNAL REVIEW:** Potentially requires qualified legal counsel or paid registration services.
- **DEFERRED:** Intentionally postponed (e.g., paid code-signing certificates).

---

## 2. First-Party Licensing & Crate Metadata

| Item | Status | Evidence & Notes |
| --- | --- | --- |
| Workspace licence | **VERIFIED** | From v1.2.4 the VEYXON Custom Licence applies (root [LICENSE](./LICENSE), [LICENSING_HISTORY.md](./LICENSING_HISTORY.md), [README.md](./README.md)); versions up to v1.2.3 remain MIT OR Apache-2.0 with legacy texts in [docs/licenses/](./docs/licenses/). |
| IDE extensions license metadata | **VERIFIED** | [editors/veyxon-language-support/package.json](./editors/veyxon-language-support/package.json) (`veyxon-extension`) declares the VEYXON Custom Licence from v1.2.4 and bundles `ASSET_PROVENANCE.md` and `LICENSE` into the VSIX (earlier `veyxon-extension-1.0.0.vsix` shipped under MIT OR Apache-2.0) (`1.0.0-rc.1` shipped separate VSIX packages preserved untouched). |
| Installer tooling audit (`WiX 3.14.1` & `veyxon-setup`) | **VERIFIED** | Canonical Windows `.msi` is built using WiX Toolset `3.14.1` (`MS-RL`, pre-OSMF; pure XML `Product`/`Component`/`Environment`/`Shortcut` tables only — no `WixUIExtension` or `WixUtilExtension` MS-RL DLLs linked into the `.msi`). The self-contained `.exe` bootstrapper (`crates/veyxon-setup`) is authored in Rust with `std` only under `MIT OR Apache-2.0`. |
| Contributor / external PR policy | **VERIFIED** | [CONTRIBUTING.md](./CONTRIBUTING.md) states external code contributions are currently closed; no external contributor PRs or CLAs have been accepted. |
| Release binary code signing | **DEFERRED** | Windows (`setup.exe`, `.msi`) and Linux (`.deb`, `.tar.gz`) binaries are unsigned per [UNSIGNED_BINARY_POLICY.md](./UNSIGNED_BINARY_POLICY.md); planned for a future phase. Verified via consolidated `SHA256SUMS.txt`. |

---

## 3. Cargo Dependency & Copyleft Compliance (`Cargo.lock`)

Verified via `cargo metadata --format-version 1 --locked` and `python scripts/verify-third-party-notices.py`:
- **Total locked packages:** `159` (`18` workspace crates + `141` external crates, `17` direct external dependencies).
- **Strong copyleft (`GPL` / `AGPL`) dependencies:** `0` packages (**VERIFIED**).
- **License breakdown across all `141` external crates (SPDX expressions):**
  - Permissive dual/standard: `MIT OR Apache-2.0` (`76`), `Unicode-3.0` (`18`), `Apache-2.0 OR MIT` (`13`), `MIT` (`8`), `MIT/Apache-2.0` (`4`), `BSD-3-Clause` (`3`), `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` (`3`), `ISC` (`2`), `0BSD OR MIT OR Apache-2.0` (`1`), `CC0-1.0 OR MIT-0 OR Apache-2.0` (`1`), `MIT OR Apache-2.0 OR BSD-1-Clause` (`1`), `Unlicense OR MIT` (`1`), `MIT OR Zlib OR Apache-2.0` (`1`), `(MIT OR Apache-2.0) AND Unicode-3.0` (`1`), `Zlib` (`1`).
  - Cryptography & root store licenses: `aws-lc-rs v1.20.0`, `aws-lc-sys v0.48.0`, `ring v0.17.14`, `untrusted v0.9.0` (`ISC` / `Apache-2.0` / `BSD-3-Clause` compound expressions), and `webpki-roots` (`0.26.11`, `1.0.12` — `CDLA-Permissive-2.0`).
  - Disjunctive copyleft option: `r-efi v7.2.0` (`MIT OR Apache-2.0 OR LGPL-2.1-or-later`) — electing `MIT` or `Apache-2.0` avoids LGPL obligations.

| Check | Status | Details |
| --- | --- | --- |
| `THIRD_PARTY_NOTICES.md` lockfile parity | **VERIFIED** | `python scripts/verify-third-party-notices.py` validates all `159` rows against `Cargo.lock`. |
| Target-scoped notice bundling | **VERIFIED** | `scripts/package-third-party-notices.py` bundles license, copyright, and `NOTICE` texts from exact crate sources (`64` runtime target dependencies validated for Windows x64 GNU) into Windows `.exe`/`.msi`, Linux `.tar.gz`/`.deb`, and CI archives. |
| Cargo SBOM generation | **VERIFIED** | `scripts/release/generate-checksums.py` emits a common `veyxon-<ver>-sbom-cargo.json` with package name, version, SPDX license, repository URL, and source registry metadata. Independently installed LLVM, MinGW/GCC, Android NDK, Wasmtime, or external IDEs are not included in this Cargo SBOM. |
| Native toolchain boundary (`LLVM`, `MinGW-w64`, `NDK`, `Wasmtime`) | **COMPLETE / EXTERNAL REVIEW** | VEYXON installers do **not** redistribute LLVM, MinGW-w64 GCC, Android NDK, or Wasmtime (`INSTALL.md` documents user-installed prerequisites). End-user compiled native binaries link against `libveyxon_rt_native.a` and host CRT; see [STATIC_RUNTIME_REDISTRIBUTION_REVIEW.md](./STATIC_RUNTIME_REDISTRIBUTION_REVIEW.md) for items needing counsel review. |

---

## 4. Bundled Assets & Provenance Audit

| Asset Group | Status | Details |
| --- | --- | --- |
| Extension & brand icons (`file.svg`, `folder.svg`, `folder-open.svg`, `veyxon.svg`, `assets/brand/veyxon-logo.svg`) | **VERIFIED** | Clean-room geometric SVG assets tracked in [ASSET_PROVENANCE.md](./ASSET_PROVENANCE.md) with zero external artwork, fonts, or raster images. Historical Git commits before replacement remain in public history (see Section 5). |
| Fonts, raster images, bundled runtimes | **VERIFIED** | None tracked or bundled in the repository or installers. |
| `.ve` examples, benchmarks & docs | **VERIFIED / ACTION REQUIRED** | Authored in-repo; covered by repository rights-holder attribution confirmation in Section 5. |

---

## 5. Copyright, Git History & Chain-of-Title Ownership

| Item | Status | Findings & Required Evidence |
| --- | --- | --- |
| Git author identity split (`git log HEAD`) | **COMPLETE (Record) / PENDING (Decision)** | History contains **70** commits by `Piyush Verma <piyushverma5534@gmail.com>`, **51** by `VybronX <vybronx@gmail.com>`, and **1** by `piyushverma70`. [OWNERSHIP.md](./OWNERSHIP.md) (PR #20) and [INTELLECTUAL_PROPERTY_AND_PROVENANCE.md](./INTELLECTUAL_PROPERTY_AND_PROVENANCE.md) record the founder's declaration that these identities are his own. This is founder attestation, not independent legal verification. Git history was not rewritten and identities were not consolidated; founder decides whether to retain history or consolidate before `v1.0.0`. |
| Written rights-holder & employment/IP clearance | **PENDING / EXTERNAL REVIEW** | Ownership declaration recorded in [OWNERSHIP.md](./OWNERSHIP.md) and [FOUNDER_OWNERSHIP_DECLARATION.md](./FOUNDER_OWNERSHIP_DECLARATION.md) (`FINAL — Founder-Approved` policy/declaration record, unsigned, 21 Dec 2026). Founder attestation (21 Dec 2026): The founder, Piyush Verma, attests that VEYXON was independently developed using his personal time and resources, without external sponsorship or sponsored funding. This statement records the founder's declaration and is not a legally executed copyright assignment, independent legal verification, or third-party certification. Whether any college assignment, employer agreement, internship, or institutional policy could create an ownership claim remains pending separate founder confirmation; no waiver or clearance is claimed. Paid legal review is **EXTERNAL REVIEW / DEFERRED** as a planned future phase. |
| Historical Git commits (`.agents/`, pre-cleanup SVG icons, earlier paths) | **PENDING / EXTERNAL REVIEW** | Current working tree is clean (`OPEN_SOURCE_READINESS.md`), but historical commits remain reachable on GitHub until an explicit maintainer-approved history policy decision (keep vs. rewrite) is executed. |

---

## 6. VEYXON Trademark Checklist ([TRADEMARKS.md](./TRADEMARKS.md), planned for a future phase)

Formal trademark filing and paid legal review for **VEYXON** (*vey-xon*) are planned for a future phase; they are not mandatory stable-release blockers as a planned future phase and clearance is NOT claimed complete. No documented preliminary name-conflict screening evidence exists in this repository; preliminary screening remains pending and no trademark clearance or availability is claimed:

- [ ] **Nice Class 9 (Downloadable Software & Developer Tools):** Search USPTO TESS, EUIPO, WIPO Global Brand Database, and India IP Registry (IP India) for `VEYXON`. (**EXTERNAL REVIEW / DEFERRED**)
- [ ] **Nice Class 42 (Software Design, Cloud/WebAssembly/AI Tooling & Docs Services):** Search overlapping registrations. (**EXTERNAL REVIEW / DEFERRED**)
- [ ] **Nice Class 41 (Educational Materials & Language Documentation):** Screen developer documentation/guides. (**EXTERNAL REVIEW / DEFERRED**)
- [ ] **Namespace & Registry Conflict Screening:** Verify availability across crates.io (`veyxon-*`), npm/VS Code Marketplace, and domains. (**PENDING** — free internal check)
- [ ] **Brand Usage Policy:** [TRADEMARKS.md](./TRADEMARKS.md) finalized (**COMPLETE** as founder-approved internal policy, 21 Dec 2026; registration **DEFERRED**; clearance **NOT CLAIMED**).

---

## 7. Release Gate Summary

1. **`VEYXON v1.0.0` Stable:** **PUBLISHED (21 December 2026)** — Dual licenses, notices, founder-approved ownership/IP/contributor/trademark/unsigned policies (21 Dec 2026), SHA-256 checksums, and Cargo SBOM verified. Windows binaries are unsigned ([UNSIGNED_BINARY_POLICY.md](./UNSIGNED_BINARY_POLICY.md)); SmartScreen warnings may appear. Checksums prove integrity, not publisher identity; the Cargo SBOM covers Cargo dependencies only, not external build tools.
2. **Stable `VEYXON 1.0.0` (`v1.0.0`):** **PENDING FOUNDER GATE** — publish only after: fresh candidate artifacts from latest verified `main`; successful CI; candidate install/upgrade/uninstall verification; founder Windows installer and VS Code/Antigravity extension testing; no unresolved genuine ownership/IP conflict or confirmed critical/high security issue; and explicit founder approval before tag/release. Paid legal review ([STATIC_RUNTIME_REDISTRIBUTION_REVIEW.md](./STATIC_RUNTIME_REDISTRIBUTION_REVIEW.md) — `EXTERNAL REVIEW`), trademark registration, and code-signing certificates are **DEFERRED** as a planned future phase, not mandatory conditions.
