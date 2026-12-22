# VEYXON Browser WebAssembly Network Prototype Example (`wasm32-web`)
# Built with: veyxon build examples/wasm/browser_fetch.vy --target wasm32-web --release
# Hosted via VeyxonWasm.create({ capabilities: { network: { allowedOrigins: [...] } } }) for fetch.

use string

notice = "Browser fetch capability ready"
show string.upper(notice)
show "Network fetch requires explicit allowedOrigins allowlist"
