# Security Policy

VEYXON is an early-stage prototype. Do not assume that it is production-ready or that every component has received an independent security audit.

## Reporting a vulnerability

**Please do not publish an unpatched vulnerability in a public issue or pull request.**

1. Use GitHub's **Report a vulnerability** / private vulnerability reporting feature for this repository when it is available.
2. If that private reporting option is not available, contact the maintainer Piyush Verma through the [GitHub profile](https://github.com/piyushverma70) or the approved public email `piyushverma5534@gmail.com` and request a private channel before sending technical details.
3. Include the affected component, relevant commit or version, impact, reproduction steps, and any proposed mitigation. Avoid attaching real secrets or personal data.

There is no guaranteed response-time commitment at this stage. The maintainer will assess reports and coordinate disclosure after a fix or mitigation is available.

## Scope and limitations

- The current repository is an evolving prototype; APIs and behavior may change.
- Network access through VEYXON-managed APIs is default-deny for standalone programs. Per-program permissions can be declared in the project manifest under `[permissions.network]` (allow/deny host lists), and `VEYXON_NET_*` environment policy can further restrict, never widen, what the manifest allows.
- This policy governs only VEYXON-managed networking APIs. It does not isolate arbitrary native FFI code, linked libraries, or direct operating-system syscalls; a program that reaches native code is outside this sandbox.
- The native runtime assumes sequential (single-threaded) access to shared list/map handles; concurrent mutation from multiple threads is not currently supported.
- Some allocation paths are not recoverable under true out-of-memory conditions.
- FFI callers must obey handle ownership and lifetime contracts; forged or already-freed handles are not guaranteed to be detected.

Please report a security issue privately even when it appears to be covered by one of these limitations.
