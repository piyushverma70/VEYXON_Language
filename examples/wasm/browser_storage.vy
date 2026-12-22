# VEYXON Browser WebAssembly Storage Prototype Example (`wasm32-web`)
# Built with: veyxon build examples/wasm/browser_storage.vy --target wasm32-web --release
# Hosted via VeyxonWasm.create({ capabilities: { storage: true } }) for OPFS operations.

use string

label = "OPFS storage capability ready"
show string.upper(label)
show "Origin-private storage requires explicit capabilities.storage = true"
