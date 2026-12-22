# VEYXON Cryptography Runtime Design (`PROPOSED` — Milestone 8.10)

**Status:** `PROPOSED` (Milestone 8.10 Foundation)  
**Shared Core:** `crates/veyxon-net-crypto` (`crypto.rs`, reusing `sha2`, `ed25519-dalek` from `veyxon-pkg` plus `hmac`, `getrandom`, `subtle`)

---

## 1. Proposed API (`use crypto`)

| Function | Signature (`PROPOSED`) | Implementation |
| --- | --- | --- |
| `crypto.sha256_hex` | `(input: String) -> String` | SHA-256 lowercase hex digest (`sha2`) |
| `crypto.sha512_hex` | `(input: String) -> String` | SHA-512 lowercase hex digest (`sha2`) |
| `crypto.hmac_sha256_hex` | `(key: String, data: String) -> String` | HMAC-SHA256 lowercase hex MAC (`hmac`) |
| `crypto.random_hex` | `(byte_count: i32) -> String` | OS CSPRNG (`getrandom`), `1..=4096` bytes -> hex |
| `crypto.ed25519_verify` | `(message: String, sig_hex: String, pubkey_hex: String) -> Bool` | Ed25519 signature verification (`ed25519-dalek`) |
| `crypto.constant_time_eq` | `(a: String, b: String) -> Bool` | Constant-time byte comparison (`subtle::ConstantTimeEq`) |

---

## 2. Security & Encoding Rules

- **Encoding:** Lowercase hexadecimal strings are used until VEYXON introduces a dedicated `Bytes` type (`P-004` / `LANGUAGE_SPECIFICATION.md`).
- **OS Entropy:** `crypto.random_hex` calls `getrandom::getrandom` directly and fails with `R026` if OS entropy is unavailable.
- **Input Limits:** Hashing, HMAC, and signature inputs are capped at **16 MiB**.
- **Explicit Exclusions:** No custom encryption/TLS, no MD5/SHA-1 defaults, no plain SHA-256 password hashing (Argon2/scrypt requires a separate design), and no private signing-key exposure.
