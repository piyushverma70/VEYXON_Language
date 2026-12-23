# VEYXON Networking Runtime Design (M9.2 Hardened)

**Status:** Implemented prototype (Milestone 8.10; security hardened in Milestone 9.2)
**Shared Core:** `crates/veyxon-net-crypto` (`net.rs`, `http.rs`, `policy.rs`)
**Supported Backends:** Windows Native, Linux Native, Android ARM64 Native, Interpreter, Bytecode VM  
**Restricted Backends:** Browser WASM (`WASM001` — uses explicit `app.network` capability `fetch` instead), WASI P2 (`WASM001`)

---

## 1. Synchronous Networking API (`use net`)

VEYXON does not yet have `async`/`await` syntax or opaque owned socket handle types. To avoid dangling/unclosed socket descriptors, M8.10 provides bounded, self-closing synchronous operations:

| Function | Signature | Behavior |
| --- | --- | --- |
| `net.resolve` | `(host: String) -> List<String>` | Resolves DNS to unique IPv4/IPv6 strings after a port-independent host policy check |
| `net.tcp_send` | `(host: String, port: i32, payload: String, timeout_ms: i32) -> String` | Connects with `timeout_ms` only to policy-validated resolved addresses, sends `payload`, shuts down write half, reads bounded UTF-8 response (max 1 MiB), closes socket |
| `net.udp_send` | `(host: String, port: i32, payload: String, timeout_ms: i32) -> String` | Binds matching IPv4/IPv6 ephemeral socket, sends datagram to a validated resolved address, receives bounded UTF-8 response (max 64 KiB), closes socket |

- **Deferred:** Persistent `TcpListener` / `TcpStream` / `UdpSocket` handles await VEYXON resource-ownership/RAII or `async`/`await` design (`OPEN`).

---

## 2. Capability Security & Runtime Policy

Runtime network policy is process-wide and environment-variable driven:

- `VEYXON_NET_POLICY=deny`: blocks all `net.*`, DNS resolution, and `http.*` calls (`R024`). `allow` (or unset/empty) does not deny globally. Any other value is rejected as malformed policy configuration (`R024`).
- `VEYXON_NET_ALLOW`: comma-separated allowlist of `*`, `host`, `host:port`, `[IPv6]`, `[IPv6]:port`, or `*:port` entries. An empty/unset value disables the allowlist (default allows all hosts unless denied). When set, a destination must match an allow rule.
  - A host-only rule (`example.com`, `*`) matches every port and also permits port-independent DNS resolution.
  - A port-specific rule (`example.com:443`, `*:443`) matches only that TCP/UDP/HTTP port. It does **not** permit `net.resolve` because DNS resolution has no application port.
- `VEYXON_NET_DENY`: comma-separated denylist using the same entry syntax. A host-only rule blocks every port and DNS resolution; a port-specific rule blocks only that port (DNS resolution remains allowed, but connections to that port are denied).
- **Precedence:** `VEYXON_NET_POLICY=deny` wins over all rules; any matching `VEYXON_NET_DENY` rule wins over `VEYXON_NET_ALLOW`. If both allow and deny match a destination, the connection or resolution is denied.
- **Malformed configuration:** empty list entries (for example a trailing comma), invalid ports (`0`, non-numeric, `>65535`), unsupported wildcards (for example `*.example.com`), malformed bracket/IPv6 entries, whitespace inside entries, and unknown policy flag values are rejected with `R024` before DNS resolution or connection.
- **`net.resolve`:** performs a port-independent host policy check (`check_host_policy(host, None)`), never a check against an arbitrary port such as 80 or 443. It is allowed when no allowlist is set (and the host is not denied), or when a host-only/`*` allow rule matches; it is denied when the allowlist contains only port-specific entries.
- `VEYXON_NET_BLOCK_PRIVATE`: disabled by default to permit authorized local development. Accepts `1`/`true` (enabled), `0`/`false`/empty (disabled); other values are rejected with `R024`. When enabled, **every** resolved address must be public; a mixed public/private or restricted DNS answer is rejected. This applies to TCP, UDP, HTTP, HTTPS, every redirect target, and `net.resolve`.

### Restricted IP ranges (`VEYXON_NET_BLOCK_PRIVATE=1`)

The classifier is documented in `veyxon_net_crypto::policy::is_restricted_ip`:

- **IPv4 blocked:** `0.0.0.0/8`, `10.0.0.0/8`, `100.64.0.0/10` (carrier-grade NAT), `127.0.0.0/8`, `169.254.0.0/16`, `172.16.0.0/12`, `192.0.0.0/24`, `192.0.2.0/24`, `192.88.99.0/24`, `192.168.0.0/16`, `198.18.0.0/15`, `198.51.100.0/24`, `203.0.113.0/24`, `224.0.0.0/4` (multicast), and `240.0.0.0/4` (including `255.255.255.255`).
- **IPv6 blocked:** `::/96` (including `::` and `::1`, with IPv4-compatible addresses classified by their embedded IPv4), `::ffff:0:0/96` (IPv4-mapped addresses classified by embedded IPv4), `64:ff9b::/96` and `64:ff9b:1::/48` (NAT64), `100::/64`, `2001::/32` (Teredo), `2001:2::/48`, `2001:10::/28`, `2001:20::/28`, `2001:db8::/32`, `2002::/16` (6to4), `fc00::/7` (unique local), `fe80::/10` (link-local), `fec0::/10` (site-local), and `ff00::/8` (multicast).

Compatibility note: `VEYXON_NET_BLOCK_PRIVATE` remains off by default, so default networking behavior is unchanged. When an operator opts in, M9.2 intentionally blocks the additional special-purpose ranges above (CGNAT, IPv6 link-local, IPv4-mapped IPv6, documentation/benchmarking/reserved ranges, etc.) that earlier releases did not classify; configure explicit allow rules only for public destinations or leave the flag disabled for local development.

### HTTP/HTTPS DNS pinning (H-06)

`http.*` resolves each URL/redirect hostname once, validates the full address set, and passes only those validated addresses to a per-hop `ureq` agent through a custom resolver. The resolver refuses unexpected lookups (including proxy netloc lookups), so `ureq` cannot perform a second uncontrolled DNS lookup during connection establishment. The URL hostname is preserved for the HTTP `Host` header and for Rustls SNI/certificate hostname verification; certificate verification is never disabled.

### Manifest permissions (`L-03` — Implemented in M9.6.1 under `D-024` / `D-025`)

*Historical M9.2 record:* In M9.2, `[permissions.network]` in `veyxon.toml` was formally deferred (`L-03`), and the strict manifest parser (`#[serde(deny_unknown_fields)]` in `crates/veyxon-pkg/src/manifest.rs`) rejected unknown sections so no decorative manifest field could imply an unenforced security boundary.

*M9.6.1 implementation (`D-024` / `D-025`):* Per-program manifest-level network sandboxing (`[permissions.network]` in `veyxon.toml`) and standalone default-deny enforcement are **implemented and security-tested** across Interpreter, Bytecode VM, Test Runner, and Native LLVM executables (Windows, Linux, Android ARM64).

- **Compile-Time vs Runtime:** `veyxon pkg` does not execute user networking code during dependency resolution/installation.

---

## M9.6.1 Manifest-Level Network Sandbox (`D-024` / `D-025`, `P-032`)

### A. Verified Network Entry Points & Current Architecture

Every VEYXON-managed network operation (`net.resolve`, `net.tcp_send`, `net.udp_send`, `http.get`, `http.get_status`, `http.get_with_timeout`, `http.post`, `http.post_status`) routes through `crates/veyxon-net-crypto`:
- **Interpreter (`veyxon-interp`) & Bytecode VM (`veyxon-vm`):** Dispatch through `crates/veyxon-std/src/lib.rs` -> `veyxon_net_crypto::{net, http}`.
- **Native LLVM (`veyxon-backend-llvm` + `veyxon-rt-native`):** Dispatch through C-ABI wrappers in `crates/veyxon-rt-native/src/stdlib.rs` -> `veyxon_net_crypto::{net, http}`.
- **Browser WebAssembly (`wasm32-web`):** `use net` and `use http` are rejected at compile time (`WASM001`). The JS host (`crates/veyxon-backend-wasm/src/host.rs`, `veyxon-wasm-web-host-v3`) provides an opt-in, deny-by-default `capabilities.network` `fetch` adapter (`allowedOrigins`, `allowedMethods`, `allowedHeaders`, `maxBytes`, `timeoutMs`, `credentials: "omit"`, `error[B001]`).
- **WASI 0.2 (`wasm32-wasip2`):** `use net` and `use http` are rejected at compile time (`WASM001`); WASI `net` is deferred.

### B. Technical Design (15-Point Security Analysis)

1. **Manifest Permission Syntax (`veyxon.toml`, `D-025`):**
   ```toml
   [permissions.network]
   policy = "deny"              # "deny" (default) | "allow"
   allow = ["api.example.com:443", "192.0.2.10:8080"]
   deny = ["169.254.169.254"]
   allow_private = false        # default: block loopback, RFC1918, link-local, metadata, ULA, multicast
   allow_dns = true             # permit net.resolve for policy-approved destinations
   allow_http = true            # permit http.*
   allow_tcp = false            # permit net.tcp_send
   allow_udp = false            # permit net.udp_send
   allow_redirects = false      # default: HTTP redirects disabled
   allow_wildcards = false      # default: wildcard domains disabled
   ```
2. **Default-Deny for Manifest & Standalone Programs (`D-025`):** Both `veyxon.toml` projects (when `[permissions.network]` is omitted) and standalone `.ve` programs without `veyxon.toml` are **default-deny** and receive no automatic network access. Explicit opt-in is required (`[permissions.network]` in `veyxon.toml`, or `--allow-net` / `VEYXON_NET_ALLOW` for standalone scripts). Explicit opt-in **never** overrides `allow_private = false` or an explicit `deny` rule.
3. **Allowed Network Operations:** Granular booleans (`allow_dns`, `allow_http`, `allow_tcp`, `allow_udp`) gate `net.resolve`, `http.*`, `net.tcp_send`, and `net.udp_send` independently before any socket or DNS call occurs.
4. **Host / Domain & Wildcard Restrictions (`D-025`):** Exact hostnames, IPv4/IPv6 literals, and optional `:port` rules. Wildcard domain matching is **disabled by default** (`allow_wildcards = false`). When explicitly enabled (`allow_wildcards = true`), only strict label-boundary subdomain patterns (e.g., `*.example.com`) are permitted—never matching the apex domain (`example.com`), bare `*` unless explicitly opted in, or unrelated domains.
5. **Port & Protocol Restrictions:** Valid ports `1..=65535`; scheme-to-operation separation (`http://`/`https://` in `http.*`, no `HTTPS -> HTTP` downgrade; raw TCP/UDP gated by `allow_tcp`/`allow_udp`).
6. **DNS Resolution & IP Validation:** DNS resolution is permitted only for policy-approved destinations. Single-resolution DNS pinning (`policy::resolve_and_validate`) validates **all** returned `SocketAddr`s (blocking mixed public+private answers when `allow_private = false`) before connecting.
7. **Redirect Handling & DNS Rebinding (`D-025`):** HTTP redirects are **disabled by default** (`allow_redirects = false`). When explicitly enabled (`allow_redirects = true`), `http.rs` re-runs URL parsing, `HTTPS -> HTTP` downgrade rejection, host/port policy checks, and single-resolution DNS pinning on every redirect hop (`MAX_HTTP_REDIRECTS = 5`) via `build_pinned_agent`, preventing second-lookup DNS rebinding and open-redirect policy bypasses. `net.rs` (`tcp_send`/`udp_send`) connects directly to the validated `SocketAddr` slice without re-resolving.
8. **Localhost & Private-Network Access (`D-025`):** `allow_private = false` by default. Reuses `policy::is_restricted_ip` to block `127.0.0.0/8`, `::1`, RFC1918, CGNAT `100.64.0.0/10`, link-local `169.254.0.0/16` (cloud metadata), ULA `fc00::/7`, IPv4-mapped IPv6, multicast, and unspecified addresses—including via DNS resolution or redirects. Accessing private destinations requires an explicit, validated opt-in (`allow_private = true` + matching `allow` rule).
9. **Interaction with `--allow-net` & `VEYXON_NET_*` Controls:** **Most-restrictive-wins intersection.** `VEYXON_NET_POLICY=deny`, `VEYXON_NET_DENY`, or `VEYXON_NET_BLOCK_PRIVATE=1` can further restrict a manifest or CLI grant, and `--allow-net` / `VEYXON_NET_ALLOW` can never widen a manifest's `deny` list, grant hosts omitted from a manifest's `allow` list, or bypass `allow_private = false`.
10. **Permission Inheritance for Modules & Dependencies (`D-025`):** The entry project's root `veyxon.toml` is the **single permission authority**. All imported `.ve` modules and `use <pkg>` dependencies inherit that policy and cannot grant themselves additional network permissions. The exact same policy applies across Interpreter, VM, and Native execution.
11. **Runtime Error Behavior:** Denied operations fail deterministically with structured diagnostic `R024` (naming the blocked operation, host/port, and policy source) without leaking partial response data.
12. **Interpreter / VM / Native Enforcement Parity:**
    - Interpreter (`veyxon-interp`) and VM (`veyxon-vm`) receive an immutable per-execution `Arc<NetworkPolicy>` constructed once from the root `veyxon.toml` (or standalone opt-in) and intersected with `VEYXON_NET_*` before execution—preventing cross-execution or concurrent test policy leakage.
    - `veyxon build` embeds the canonical wire-serialized `NetworkPolicy` (`@__veyxon_net_policy`) into compiled native binaries (Windows, Linux, Android) and initializes an immutable `OnceLock<Arc<NetworkPolicy>>` via `@veyxon_rt_init_net_policy` before `@vy_entry()` (and invalidates `.veyxon-build` cache keys when policy changes). Direct binary execution outside `veyxon` CLI enforces the embedded policy intersected with `VEYXON_NET_*` and fails closed on corrupt policy blobs.
13. **Browser & WASI Capability Handling:** Browser WASM remains governed by `VeyxonWasm.create({ capabilities.network })` (host-enforced `fetch`, `WASM001` for `net`/`http`); WASI 0.2 keeps `net`/`http` rejected (`WASM001`) until WASI capability-scoped `net` is added.
14. **FFI, Subprocess & OS-Level Threat Boundary (Honest Limitations):**
    - VEYXON has no inline `unsafe` FFI syntax, `os.exec`, or subprocess stdlib APIs.
    - However, a language-level manifest policy inside `veyxon-net-crypto` controls **VEYXON-managed network APIs only**. It **cannot** prevent arbitrary native FFI, linked C/Rust libraries, subprocesses, or direct OS syscalls if native code outside VEYXON's stdlib is linked or executed.
    - Stronger isolation against native/OS-level bypasses requires OS-level sandboxing (e.g., Windows AppContainer/Job Objects, Linux `seccomp-bpf`/network namespaces, Android SELinux/netd, or WASI/browser host isolation), which is distinct from VEYXON's internal manifest policy.
15. **Security-Focused Test Matrix (M9.6):** Default-deny with empty/missing `[permissions.network]`; explicit host/port allow & deny precedence; redirect to disallowed host or private IP (`127.0.0.1`, `169.254.169.254`); DNS rebinding / mixed public+private A/AAAA record rejection; HTTPS->HTTP downgrade rejection; `VEYXON_NET_*` intersection (cannot widen manifest); compiled native binary enforcement without `veyxon` CLI; Interpreter/VM/Native `R024` parity.

### C. Implemented M9.6.1 Architecture & Measured Overhead

- **Implemented Components:**
  - `crates/veyxon-pkg/src/manifest.rs`: `PermissionsSection` and `NetworkPermissions` (`#[serde(deny_unknown_fields)]`) with fail-closed validation of policy, ports, ASCII hostnames/IPv4/IPv6 (rejecting trailing dots, non-ASCII/IDNA, and numeric shorthand like `127.1`/`2130706433`), and wildcards (`allow_wildcards = false` by default).
  - `crates/veyxon-net-crypto/src/{policy.rs,net.rs,http.rs}`: Immutable `NetworkPolicy`, `from_manifest_spec`, `from_standalone`, `narrow_with_cli_allow`, `intersect_env`, `encode_wire`/`decode_wire`, per-op enforcement (`Dns`/`Http`/`Tcp`/`Udp`), default `allow_redirects = false`, hop-by-hop redirect validation, and strict label-boundary wildcard matching (`*.example.com` when opted in).
  - `crates/veyxon-std/src/lib.rs`, `crates/veyxon-interp/src/lib.rs`, `crates/veyxon-vm/src/{lib.rs,vm.rs}`: Per-execution `Arc<NetworkPolicy>` defaulting to `default_deny()`.
  - `crates/veyxon-backend-llvm/src/{builder.rs,codegen.rs}` & `crates/veyxon-rt-native/src/stdlib.rs`: `@__veyxon_net_policy` embedding + `@veyxon_rt_init_net_policy` startup enforcement + policy-aware build-cache keys.
  - `crates/veyxon-cli/src/main.rs`: Root manifest resolution and `--allow-net[=HOSTS]` handling across `veyxon <file.ve>`, `run`, `vm`, `test`, and `build`.
- **Measured Performance (`Windows x64 GNU`, `--release`, pre-parsed immutable `NetworkPolicy` vs legacy per-call env parsing):**
  - `net_sandbox_bench.exe`: HTTP GET `254.26 us -> 248.21 us` (`-2.38%`), TCP echo `214.08 us -> 214.73 us` (`+0.30%`), DNS `localhost` `166.06 us -> 138.46 us` (`-16.62%`), Denied check `895.0 ns -> 253.0 ns` (`-71.73%`), Manifest startup policy construction `1.59 us`, Native wire decode+intersect `2.01 us`.
  - CLI `veyxon run` (`examples/hello.ve` no-network vs `veyxon.toml` project): `9.912 ms -> 10.065 ms` (`+0.153 ms` manifest startup delta).
