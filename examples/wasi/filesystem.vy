# VEYXON WASI 0.2 Capability-Scoped Filesystem Example
# Run with:
#   wasmtime run --dir "<host_dir>::/sandbox" .veyxon-build/wasm-wasip2/release/filesystem.wasm

use fs
use list

path = "/sandbox/hello.txt"
fs.write_text(path, "Hello WASI FS!")

show fs.exists(path)
show fs.size(path)
show fs.read_text(path)

entries = fs.list_dir("/sandbox")
show list.length(entries)
show entries
