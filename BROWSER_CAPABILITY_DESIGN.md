# VEYXON Browser Capability Controls Design (`wasm32-web`)

> **Status:** `PROPOSED` prototype implemented in Milestone 8.6 (`P-026`). Does **not** add `async`/`await` syntax or modify `wasm32-wasip2`, Native, Interpreter, or VM semantics.

## 1. Threat Model & Official Browser Security Boundaries

JavaScript host restrictions **complement** — and never replace — the browser's own security boundaries (Same-Origin Policy, CORS, CSP, storage quotas, and user-gesture permission prompts).

### 1.1 Origin Private File System (OPFS)
- **Reference:** [MDN Storage API](https://developer.mozilla.org/en-US/docs/Web/API/Storage_API), [MDN OPFS](https://developer.mozilla.org/en-US/docs/Web/API/Origin_private_file_system)
- **Origin Isolation:** OPFS is scoped strictly to the document's origin (`scheme + host + port`). It **never** grants access to arbitrary files on the user's computer.
- **Quotas & Eviction:** Subject to browser storage quotas (`navigator.storage.estimate()`) and best-effort eviction unless `navigator.storage.persist()` is granted. Writes can fail with `QuotaExceededError`.
- **Sync vs Async:** `FileSystemFileHandle.createSyncAccessHandle()` is only available inside Dedicated Web Workers; on the main thread, OPFS uses async `getFile()` / `createWritable()`.
- **Host Controls:** All path segments are validated (rejecting empty paths, leading `/`, `..`, `.`, `\`, `:`, and control/NUL characters), and read/write sizes are bounded.

### 1.2 File System Access API
- **Reference:** [MDN File System Access API](https://developer.mozilla.org/en-US/docs/Web/API/File_System_Access_API)
- **User Gesture & Explicit Selection:** `window.showOpenFilePicker()` / `window.showDirectoryPicker()` require transient user activation (e.g., a button click) and show a browser-native picker. The application cannot silently browse the user's disk.
- **Permissions & Revocation:** Handles are checked with `queryPermission` / `requestPermission({ mode: "read" })`. Users or browsers may deny or revoke permission at any time.
- **Browser Support:** Available in Chromium-based browsers on secure contexts (`https:` or `http://localhost` / `127.0.0.1`); Firefox and Safari do not support `showOpenFilePicker` broadly and must fail gracefully with `error[B002]`.

### 1.3 Controlled Network (`fetch`)
- **Reference:** [MDN Fetch API](https://developer.mozilla.org/en-US/docs/Web/API/Fetch_API), [MDN CORS](https://developer.mozilla.org/en-US/docs/Web/HTTP/CORS), [MDN AbortController](https://developer.mozilla.org/en-US/docs/Web/API/AbortController)
- **Browser Policy:** `fetch()` is always constrained by CORS and the page's Content Security Policy (`connect-src`).
- **Host Policy Controls:**
  - Disabled by default (`capabilities.network = false`).
  - Explicit `allowedOrigins` allowlist (`new URL(url).origin` must match).
  - URL scheme restricted to `http:` / `https:` with `redirect: "error"` (prevents redirects to unlisted origins).
  - HTTP method allowlist (defaults to `["GET", "HEAD"]` when omitted; an explicit `[]` rejects all methods).
  - Explicit header allowlist (`allowedHeaders`); `Authorization` is rejected on `http:` URLs (`CWE-319`).
  - `credentials: "omit"` by default.
  - Configurable `maxRequestBytes` (default 64 KiB) and `maxResponseBytes` (default 1 MiB, enforced on both `Content-Length` and streamed chunks).
  - `AbortController` timeout enforcement (`timeoutMs`, default 5000 ms).

## 2. Capability Configuration API (`PROPOSED`)

```javascript
const app = await VeyxonWasm.create({
  source: "./app.wasm",
  onOutput: (line) => console.log(line),
  capabilities: {
    storage: false,     // false | true | { maxBytes?: number }
    fileAccess: false,  // false | true | { maxBytes?: number }
    network: false,     // false | { allowedOrigins: string[], allowedMethods?: string[], allowedHeaders?: string[], maxRequestBytes?: number, maxResponseBytes?: number, timeoutMs?: number }
  },
});
```

- All optional capabilities default to `false`.
- `app.storage`, `app.fileAccess`, and `app.network` are `null` when disabled; `app.capabilities` is `Object.freeze(...)`.
- `VeyxonWasm.run(source, onOutput)` remains 100% backward-compatible with M8.1–M8.5 (`capabilities` all `false`).

## 3. WASM-to-JS Host ABI & Deferred Async Integration

- `HOST_ABI_VERSION` is bumped to `"veyxon-wasm-web-host-v3"`.
- Existing `"veyxon"` core imports (`show_*`, `fmt_*`, `fmod`, `pow`, `time_now`, `str_*`, `trap`) remain unchanged.
- `veyxon_cap` import namespace exposes capability-query (`has_storage`, `has_file_access`, `has_network`) and bounded UTF-8 buffer helpers **only** for capabilities enabled in `options.capabilities` (disabled entries trap with `error[B001]`).
- **Async Deferral:** Because VEYXON `vy_main()` is synchronous and VEYXON has no `async`/`await` syntax yet (`Q-022` / future async milestone), async browser I/O (`OPFS`, `showOpenFilePicker`, `fetch`) executes in the JS capability host (`app.storage`, `app.fileAccess`, `app.network`) and passes bounded UTF-8 results into WASM exports/memory rather than blocking the browser main thread.

## 4. Backend Compatibility Matrix

| Backend | Storage | File Access | Network |
| --- | --- | --- | --- |
| Interpreter | Disabled (`R021` for `fs`) | Disabled (`R021`) | Not implemented |
| Bytecode VM | Disabled (`R021` for `fs`) | Disabled (`R021`) | Not implemented |
| Native LLVM | Disabled (`LLVM001` for `fs`) | Disabled (`LLVM001`) | Not implemented |
| `wasm32-web` | **OPFS prototype** (`app.storage`, opt-in) | **User-picker prototype** (`app.fileAccess`, opt-in) | **Restricted `fetch`** (`app.network`, opt-in) |
| `wasm32-wasip2` | WASI `fs` (`--dir` preopens) | WASI `--dir` permissions | Deferred (`M8.6+`) |
