# VEYXON WASI 0.2 Capability-Scoped Environment Example
# Run with:
#   wasmtime run --env VEYXON_TEST=hello --env VEYXON_EMPTY= --env VEYXON_UNI=नमस्ते .veyxon-build/wasm-wasip2/release/environment.wasm

use env

show env.exists("VEYXON_TEST")
show env.get("VEYXON_TEST")
show env.exists("VEYXON_EMPTY")
show env.get("VEYXON_EMPTY")
show env.exists("VEYXON_UNI")
show env.get("VEYXON_UNI")
show env.exists("VEYXON_MISSING")
