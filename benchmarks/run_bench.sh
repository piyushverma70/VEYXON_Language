#!/usr/bin/env bash
set -euo pipefail

RUNS="${1:-10}"
WARMUPS="${2:-2}"
VEYXON="${VEYXON_BIN:-./target/release/veyxon}"
TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/veyxon_bench_XXXXXX")"
trap 'rm -rf "$TMP_DIR" .veyxon-build' EXIT

echo "Host: $(uname -a)"
echo "LLVM: $(llvm-as --version | tr '\n' ' ')"
echo "GCC : $(gcc --version | head -n1)"
echo "Runs: $RUNS  Warmups: $WARMUPS"
echo ""

measure_once_ms() {
  python3 - "$@" <<'PYEOF'
import subprocess, sys, time
cmd = sys.argv[1:]
t0 = time.perf_counter()
subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, check=True)
print(f"{(time.perf_counter() - t0) * 1000.0:.2f}")
PYEOF
}

measure_stats() {
  python3 - "$@" <<'PYEOF'
import re, resource, statistics, subprocess, sys, time

warmups = int(sys.argv[1])
runs = int(sys.argv[2])
expected = sys.argv[3]
cmd = sys.argv[4:]

for _ in range(warmups):
    subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)

times = []
exec_times = []
last_out = ""
for _ in range(runs):
    t0 = time.perf_counter()
    p = subprocess.run(cmd, capture_output=True, text=True, check=True)
    dt_ms = (time.perf_counter() - t0) * 1000.0
    times.append(dt_ms)
    m = re.search(r"VEYXON_EXEC_MS=([0-9.]+)", p.stderr)
    if m:
        exec_times.append(float(m.group(1)))
    last_out = ", ".join(p.stdout.strip().splitlines())

if expected != "__NONE__" and last_out != expected:
    raise SystemExit(f"Parity mismatch for {' '.join(cmd)}: expected [{expected}], got [{last_out}]")

max_rss = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
avg = statistics.mean(times)
med = statistics.median(times)
mn = min(times)
sd = statistics.pstdev(times)
exec_part = ""
if exec_times:
    e_avg = statistics.mean(exec_times)
    e_med = statistics.median(exec_times)
    e_min = min(exec_times)
    exec_part = f"  exec(avg={e_avg:7.2f} med={e_med:7.2f} min={e_min:7.2f})"

print(f"wall(avg={avg:7.2f} med={med:7.2f} min={mn:7.2f} sd={sd:5.2f} ms)  maxrss={max_rss} KB{exec_part}  out=[{last_out}]")
PYEOF
}

BUILD_BENCH="$TMP_DIR/build_bench"
mkdir -p "$BUILD_BENCH"
cp -r examples/modules "$BUILD_BENCH/modules"
VEYXON_ABS="$(realpath "$VEYXON")"
HELLO_ABS="$(pwd)/examples/native/hello_native.ve"

DBG_COLD=$( (cd "$BUILD_BENCH" && measure_once_ms "$VEYXON_ABS" build "$HELLO_ABS" --debug --no-cache -o "$BUILD_BENCH/h_dbg") )
DBG_WARM=$( (cd "$BUILD_BENCH" && measure_once_ms "$VEYXON_ABS" build "$HELLO_ABS" --debug -o "$BUILD_BENCH/h_dbg") )
REL_COLD=$( (cd "$BUILD_BENCH" && measure_once_ms "$VEYXON_ABS" build "$HELLO_ABS" --release --no-cache -o "$BUILD_BENCH/h_rel") )
REL_WARM=$( (cd "$BUILD_BENCH" && measure_once_ms "$VEYXON_ABS" build "$HELLO_ABS" --release -o "$BUILD_BENCH/h_rel") )
MOD_FIRST=$( (cd "$BUILD_BENCH" && measure_once_ms "$VEYXON_ABS" build "$BUILD_BENCH/modules/main.ve" --release -o "$BUILD_BENCH/mod_app") )
MOD_WARM=$( (cd "$BUILD_BENCH" && measure_once_ms "$VEYXON_ABS" build "$BUILD_BENCH/modules/main.ve" --release -o "$BUILD_BENCH/mod_app") )
printf '\nshow 999\n' >> "$BUILD_BENCH/modules/main.ve"
MOD_EDIT_ENTRY=$( (cd "$BUILD_BENCH" && measure_once_ms "$VEYXON_ABS" build "$BUILD_BENCH/modules/main.ve" --release -o "$BUILD_BENCH/mod_app") )
sed -i 's/return a + b/return (a + b) + 0/' "$BUILD_BENCH/modules/math_utils.ve"
MOD_EDIT_IMPORT=$( (cd "$BUILD_BENCH" && measure_once_ms "$VEYXON_ABS" build "$BUILD_BENCH/modules/main.ve" --release -o "$BUILD_BENCH/mod_app") )

echo "=== Linux Compilation Benchmarks ==="
printf "  First --debug build   (cold): %8s ms\n" "$DBG_COLD"
printf "  Cached --debug build  (hit):  %8s ms\n" "$DBG_WARM"
printf "  First --release build (cold): %8s ms\n" "$REL_COLD"
printf "  Cached --release build (hit): %8s ms\n" "$REL_WARM"
printf "  Multi-file first build:       %8s ms\n" "$MOD_FIRST"
printf "  Multi-file cached build:      %8s ms\n" "$MOD_WARM"
printf "  Multi-file entry-file edited: %8s ms\n" "$MOD_EDIT_ENTRY"
printf "  Multi-file import edited:     %8s ms\n" "$MOD_EDIT_IMPORT"
echo ""

SUITES=(
  "hello_native|examples/native/hello_native.ve|1000000"
  "arith_mix|benchmarks/workloads/arith_mix.ve|20000000"
  "funcs_fib|benchmarks/workloads/funcs_fib.ve|20000000"
  "strings_work|benchmarks/workloads/strings_work.ve|5000000"
  "collections_work|benchmarks/workloads/collections_work.ve|10000000"
  "mixed_workload|benchmarks/workloads/mixed_workload.ve|5000000"
)

echo "Binary sizes:"
for entry in "${SUITES[@]}"; do
  IFS='|' read -r label file _ <<<"$entry"
  "$VEYXON" build "$file" --debug --no-cache -o "$TMP_DIR/${label}_debug" >/dev/null
  "$VEYXON" build "$file" --release --no-cache -o "$TMP_DIR/${label}_release" >/dev/null
  sz_dbg=$(stat -c%s "$TMP_DIR/${label}_debug")
  sz_rel=$(stat -c%s "$TMP_DIR/${label}_release")
  printf "  %-18s debug=%10s B   release=%9s B\n" "$label" "$sz_dbg" "$sz_rel"
done

for entry in "${SUITES[@]}"; do
  IFS='|' read -r label file max_steps <<<"$entry"
  expected="$(python3 -c 'import subprocess,sys; p=subprocess.run(sys.argv[1:],capture_output=True,text=True,check=True); print(", ".join(p.stdout.strip().splitlines()))' "$TMP_DIR/${label}_release")"
  echo ""
  echo "=== $label (warmups=$WARMUPS, runs=$RUNS) ==="
  printf "  %-16s " "Interpreter";      measure_stats "$WARMUPS" "$RUNS" "$expected" "$VEYXON" run --max-steps "$max_steps" --bench-timing "$file"
  printf "  %-16s " "Bytecode VM";      measure_stats "$WARMUPS" "$RUNS" "$expected" "$VEYXON" vm --max-steps "$max_steps" --bench-timing "$file"
  printf "  %-16s " "Native --debug";   measure_stats "$WARMUPS" "$RUNS" "$expected" "$TMP_DIR/${label}_debug"
  printf "  %-16s " "Native --release"; measure_stats "$WARMUPS" "$RUNS" "$expected" "$TMP_DIR/${label}_release"
done

echo ""
echo "=== Heavy Native Compute / Memory Benchmarks (warmups=1, runs=5) ==="
for file in \
  benchmarks/native_heavy/heavy_arith_fib.ve \
  benchmarks/native_heavy/heavy_strings.ve \
  benchmarks/native_heavy/heavy_collections.ve
do
  label="$(basename "$file" .ve)"
  "$VEYXON" build "$file" --debug --no-cache -o "$TMP_DIR/${label}_debug" >/dev/null
  "$VEYXON" build "$file" --release --no-cache -o "$TMP_DIR/${label}_release" >/dev/null
  sz_dbg=$(stat -c%s "$TMP_DIR/${label}_debug")
  sz_rel=$(stat -c%s "$TMP_DIR/${label}_release")
  expected="$(python3 -c 'import subprocess,sys; p=subprocess.run(sys.argv[1:],capture_output=True,text=True,check=True); print(", ".join(p.stdout.strip().splitlines()))' "$TMP_DIR/${label}_release")"
  echo ""
  echo "--- $label (debug=${sz_dbg}B, release=${sz_rel}B) ---"
  printf "  %-16s " "Native --debug";   measure_stats 1 5 "$expected" "$TMP_DIR/${label}_debug"
  printf "  %-16s " "Native --release"; measure_stats 1 5 "$expected" "$TMP_DIR/${label}_release"
done
