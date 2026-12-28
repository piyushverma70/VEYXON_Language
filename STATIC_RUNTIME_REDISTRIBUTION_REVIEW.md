# Static Runtime Redistribution Technical Review

**Status:** `TECHNICAL REVIEW — EXTERNAL LEGAL REVIEW PENDING` (Not legal advice or legal clearance)<br>
**Reviewed By:** Technical Release Audit (21 December 2026)<br>
**Founder and intended sole owner (VEYXON materials):** Piyush Verma

> **Disclaimer:** This is a **technical license inventory and review** based on `Cargo.lock` and `scripts/package-third-party-notices.py`. It is **not** formal legal advice, legal certification, or a legal clearance certificate.

---

## 1. Scope of Static Runtime (`veyxon-rt-native`)

When a user compiles a `.ve` program with `veyxon build`, `veyxon-backend-llvm` links the generated object file against:
1. **`libveyxon_rt_native.a`** (built from `crates/veyxon-rt-native`, dual-licensed `MIT OR Apache-2.0`; copyright retained by Piyush Verma for original VEYXON code).
2. **External Cargo dependencies** linked into `veyxon-rt-native` (`64` target-scoped normal dependencies validated for `x86_64-pc-windows-gnu` and `x86_64-unknown-linux-gnu`; third-party components retain their respective owners and licenses).
3. **Host C / OS runtime** provided by the user's independently installed toolchain (MinGW-w64 `gcc`/CRT on Windows, `glibc`/`libm`/`libpthread`/`libdl` on Linux, Bionic on Android). VEYXON installers do **not** redistribute LLVM, MinGW-w64, or Android NDK.

---

## 2. Key Dependency License Inventory (`Cargo.lock`)

| Dependency Group | Example Crates | SPDX License Expression | Copyleft? |
| --- | --- | --- | --- |
| First-party runtime | `veyxon-rt-native`, `veyxon-net-crypto`, `veyxon-tensor` | `MIT OR Apache-2.0` | No |
| Standard permissive Rust crates | `ureq`, `rustls`, `sha2`, `hmac`, `url`, `getrandom`, `libc` | `MIT OR Apache-2.0` / `Apache-2.0 OR MIT` / `MIT` | No |
| Elliptic curve / Ed25519 | `ed25519-dalek` (`2.2.0`), `curve25519-dalek` (`4.1.3`) | `BSD-3-Clause` | No |
| TLS cryptography | `ring` (`0.17.14`), `aws-lc-rs` (`1.20.0`), `aws-lc-sys` (`0.48.0`) | `ISC` / `Apache-2.0` / `MIT` / `BSD-3-Clause` compound expressions | No |
| Root certificates | `webpki-roots` (`0.26.11`, `1.0.12`) | `CDLA-Permissive-2.0` | No |
| Unicode tables | `icu_*`, `litemap`, `tinystr`, `potential_utf` | `Unicode-3.0` | No |
| Disjunctive option | `r-efi` (`7.2.0`) | `MIT OR Apache-2.0 OR LGPL-2.1-or-later` (elect `MIT` or `Apache-2.0`) | No (under `MIT`/`Apache-2.0`) |

- **Strong copyleft (`GPL` / `AGPL`) crates:** `0` (`python scripts/verify-third-party-notices.py` verified `159` locked packages).

---

## 3. Redistribution Requirements Identified

1. **Binary Redistribution of VEYXON Installers:** `LICENSE`, `LICENSING_HISTORY.md`, `THIRD_PARTY_NOTICES.md`, and `third-party-notices/` (containing full license, copyright, and `NOTICE` files collected by `scripts/package-third-party-notices.py`) are bundled into Windows EXE/MSI and Linux `.tar.gz`/`.deb` packages.
2. **End-User Compiled Executables (`veyxon build`):** End-user binaries statically link `libveyxon_rt_native.a` (which includes `MIT`, `Apache-2.0`, `BSD-3-Clause`, `ISC`, `Unicode-3.0`, and `CDLA-Permissive-2.0` components). Redistributors of compiled VEYXON binaries must satisfy notice/attribution obligations of those permissive licenses (e.g., retaining copyright notices and `Apache-2.0` `NOTICE` files where applicable).

---

## 4. Unresolved Questions Requiring External Legal Review (`EXTERNAL REVIEW`)

1. **Automated Notice Emission for `veyxon build` Users:** Whether VEYXON should automatically emit a `THIRD_PARTY_NOTICES` file alongside `veyxon build` output binaries for commercial end-users redistributing compiled `.exe`/ELF artifacts.
2. **Compound Crypto Notice Scope (`ring` / `aws-lc-sys` / BoringSSL-derived bits):** Counsel confirmation that `scripts/package-third-party-notices.py` captures all required OpenSSL/BoringSSL/ISC attribution texts for static binary redistribution.
3. **MinGW-w64 Runtime Boundary:** Confirming user-installed MinGW-w64 `libgcc`/`winpthreads` runtime linking expectations for end-users compiling on Windows.
