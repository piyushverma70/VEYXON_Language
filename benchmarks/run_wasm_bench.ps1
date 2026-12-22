param(
    [int]$Runs = 10,
    [string]$VeyxonPath = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    $Veyxon = if ($VeyxonPath) { $VeyxonPath } else { $env:VEYXON }
    if (-not $Veyxon) {
        $cmd = Get-Command veyxon -ErrorAction SilentlyContinue
        if ($cmd) {
            $Veyxon = $cmd.Source
        } elseif (Test-Path "target\release\veyxon.exe") {
            $Veyxon = "target\release\veyxon.exe"
        }
    }
    if (-not $Veyxon -or -not (Test-Path $Veyxon)) {
        throw "Could not locate veyxon compiler. Pass -VeyxonPath <path> or add veyxon to PATH."
    }

    $TmpDir = Join-Path $env:TEMP "veyxon_m82_wasm_bench"
    if (Test-Path $TmpDir) { Remove-Item -Recurse -Force $TmpDir }
    New-Item -ItemType Directory -Path $TmpDir | Out-Null

    $Workloads = @(
        @{ Name = "bench_strings"; Path = "benchmarks\wasm\bench_strings.vy" },
        @{ Name = "bench_lists";   Path = "benchmarks\wasm\bench_lists.vy" },
        @{ Name = "bench_maps";    Path = "benchmarks\wasm\bench_maps.vy" },
        @{ Name = "bench_mixed";   Path = "benchmarks\wasm\bench_mixed.vy" }
    )

    foreach ($w in $Workloads) {
        $name = $w.Name
        $src  = $w.Path
        $wasmOut = Join-Path $TmpDir "$name.wasm"
        $jsOut   = Join-Path $TmpDir "$name.js"
        $exeOut  = Join-Path $TmpDir "$name.exe"

        & $Veyxon build $src --target wasm32-web --release --no-cache -o $wasmOut | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "WASM build failed for $src" }

        & $Veyxon build $src --release --no-cache -o $exeOut | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "Native build failed for $src" }

        $wasmBytes = (Get-Item $wasmOut).Length

        # Measure pure in-process WASM execution time across $Runs iterations + live_allocs/alloc_count
        $nodeScript = @"
const fs = require("fs");
const host = require(process.argv[2]);
const bytes = fs.readFileSync(process.argv[3]);
const runs = Number(process.argv[4]);
(async () => {
  const mod = await WebAssembly.compile(bytes);
  // Warmup
  for (let i = 0; i < 3; i++) {
    const mref = { memory: null, allocStr: null };
    const inst = await WebAssembly.instantiate(mod, host.createVeyxonImports(mref, () => {}));
    mref.memory = inst.exports.memory;
    mref.allocStr = inst.exports.vy_alloc_str || null;
    inst.exports.vy_main();
  }
  const times = [];
  let out = "";
  let live = 0;
  let allocs = 0;
  for (let i = 0; i < runs; i++) {
    const lines = [];
    const mref = { memory: null, allocStr: null };
    const inst = await WebAssembly.instantiate(mod, host.createVeyxonImports(mref, (s) => lines.push(s)));
    mref.memory = inst.exports.memory;
    mref.allocStr = inst.exports.vy_alloc_str || null;
    const t0 = performance.now();
    inst.exports.vy_main();
    const t1 = performance.now();
    times.push(t1 - t0);
    out = lines.join("|");
    live = typeof inst.exports.vy_live_allocs === "function" ? inst.exports.vy_live_allocs() : 0;
    allocs = typeof inst.exports.vy_alloc_count === "function" ? inst.exports.vy_alloc_count() : 0;
  }
  times.sort((a, b) => a - b);
  const med = times[Math.floor(times.length / 2)];
  const avg = times.reduce((a, b) => a + b, 0) / times.length;
  console.log(JSON.stringify({ out, med, avg, min: times[0], live, allocs }));
})();
"@
        $benchRunnerJs = Join-Path $TmpDir "$name.bench.js"
        Set-Content -Path $benchRunnerJs -Value $nodeScript -Encoding UTF8
        $wasmJson = node $benchRunnerJs $jsOut $wasmOut $Runs
        if ($LASTEXITCODE -ne 0) { throw "Node WASM benchmark failed for $src" }
        $wasmStats = $wasmJson | ConvertFrom-Json

        # Interpreter & VM (compute-only via --bench-timing for VM)
        $interpTimes = @()
        $interpOut = ""
        for ($i = 0; $i -lt $Runs; $i++) {
            $sw = [System.Diagnostics.Stopwatch]::StartNew()
            $interpOut = (& $Veyxon run $src) -join "|"
            $sw.Stop()
            if ($LASTEXITCODE -ne 0) { throw "Interpreter failed for $src" }
            $interpTimes += $sw.Elapsed.TotalMilliseconds
        }
        $interpMed = ($interpTimes | Sort-Object)[[math]::Floor($Runs / 2)]

        $vmTimes = @()
        $vmOut = ""
        for ($i = 0; $i -lt $Runs; $i++) {
            $ErrorActionPreference = "Continue"
            $raw = & $Veyxon vm --bench-timing $src 2>&1
            $vmExit = $LASTEXITCODE
            $ErrorActionPreference = "Stop"
            if ($vmExit -ne 0) { throw "VM failed for $src" }
            $vmLines = @()
            foreach ($item in $raw) {
                $line = "$item"
                if ($line -match '^VEYXON_EXEC_MS=([0-9.]+)$') {
                    $vmTimes += [double]$Matches[1]
                } elseif ($line -notmatch '^VEYXON_') {
                    $vmLines += $line
                }
            }
            $vmOut = $vmLines -join "|"
        }
        $vmMed = ($vmTimes | Sort-Object)[[math]::Floor($Runs / 2)]

        $natTimes = @()
        $natOut = ""
        for ($i = 0; $i -lt $Runs; $i++) {
            $sw = [System.Diagnostics.Stopwatch]::StartNew()
            $natOut = (& $exeOut) -join "|"
            $sw.Stop()
            if ($LASTEXITCODE -ne 0) { throw "Native executable failed for $src" }
            $natTimes += $sw.Elapsed.TotalMilliseconds
        }
        $natMed = ($natTimes | Sort-Object)[[math]::Floor($Runs / 2)]

        if ($wasmStats.out -ne $interpOut -or $wasmStats.out -ne $vmOut -or $wasmStats.out -ne $natOut) {
            throw "Parity mismatch on ${name}: WASM=$($wasmStats.out) INTERP=$interpOut VM=$vmOut NATIVE=$natOut"
        }
        if ($wasmStats.live -ne 0) {
            throw "Memory leak on ${name}: live_allocs=$($wasmStats.live)"
        }

        "{0,-14} | wasm={1,6} B | allocs={2,5} live={3} | WASM med={4,6:F3} ms (min={5,6:F3}) | VM med={6,6:F3} ms | Interp(wall)={7,6:F2} ms | Native(wall)={8,6:F2} ms | out={9}" -f `
            $name, $wasmBytes, $wasmStats.allocs, $wasmStats.live, $wasmStats.med, $wasmStats.min, $vmMed, $interpMed, $natMed, $wasmStats.out
    }

    Remove-Item -Recurse -Force $TmpDir
} finally {
    Pop-Location
}
