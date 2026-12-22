# Unsigned Binary Policy

**Status:** `FINAL — Founder-Approved Policy` (Code signing intentionally planned for a future phase)<br>
**Founder and intended sole owner:** Piyush Verma<br>
**Approval Date:** 21 December 2026

---

## 1. Current Signing Status

- VEYXON Windows installers (`veyxon-*-windows-x64-setup.exe`, `veyxon-*-windows-x64.msi`) and Linux packages (`veyxon_*_amd64.deb`, `veyxon-*-linux-x86_64.tar.gz`) are **not digitally code-signed** (no Authenticode certificate or GPG signature).
- Windows SmartScreen or execution policies may warn users when running unsigned installers.

---

## 2. Rationale & Deferral Policy

- Commercial Authenticode / EV code-signing certificates require recurring paid fees. Code signing is **intentionally deferred** for a future release.

---

## 3. Integrity Verification & Honest Security Boundaries

- Every release bundle provides:
  - A consolidated `veyxon-<version>-SHA256SUMS.txt` checksum manifest.
  - A Cargo dependency SBOM (`veyxon-<version>-sbom-cargo.json`).
- **User Responsibility:** Download `SHA256SUMS.txt` directly from the official GitHub Release page and verify file hashes (`Get-FileHash -Algorithm SHA256` on Windows or `sha256sum -c` on Linux) before executing any installer.
- **No False Security Guarantee:** A matching SHA-256 hash verifies **file integrity** against the manifest; it does **not** provide cryptographic publisher identity or replace a code-signing certificate.
