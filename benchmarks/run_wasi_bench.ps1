# VEYXON WASI 0.2 Benchmark Runner (Windows PowerShell)
param(
    [int]$Runs = 3
)

$ErrorActionPreference = "Stop"

$Veyxon = $env:VEYXON
if (-not $Veyxon) {
    $cmd = Get-Command veyxon -ErrorAction SilentlyContinue
    if ($cmd) { $Veyxon = $cmd.Source }
    elseif (Test-Path "target\release\veyxon.exe") { $Veyxon = "target\release\veyxon.exe" }
}
if (-not $Veyxon -or -not (Test-Path $Veyxon)) {
    throw "Could not locate veyxon compiler. Set VEYXON, add veyxon to PATH, or build target\release\veyxon.exe."
}
$Wasmtime = (Get-Command wasmtime -ErrorAction Stop).Source

$BenchFiles = @(
    "benchmarks\wasi\bench_strings.ve",
    "benchmarks\wasi\bench_lists.ve",
    "benchmarks\wasi\bench_maps.ve",
    "benchmarks\wasi\bench_mixed.ve"
)

$OutDir = ".veyxon-build\wasi-bench"
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

Write-Host "VEYXON WASI 0.2 Benchmark Suite (Runs=$Runs)"
Write-Host "------------------------------------------------------------------------"
Write-Host ("{0,-18} {1,10} {2,10} {3,10} {4,10} {5,10}" -f "Benchmark", "Compile(ms)", "Size(KB)", "VM(ms)", "Native(ms)", "WASI(ms)")

foreach ($file in $BenchFiles) {
    $stem = [System.IO.Path]::GetFileNameWithoutExtension($file)
    $wasiOut = Join-Path $OutDir "$stem.wasi.wasm"
    $natOut = Join-Path $OutDir "$stem.native.exe"

    # Measure clean WASI release compile
    $swCompile = [System.Diagnostics.Stopwatch]::StartNew()
    & $Veyxon build $file --release --target wasm32-wasip2 --no-cache -o $wasiOut | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "WASI build failed for $file (exit $LASTEXITCODE)" }
    $swCompile.Stop()
    $compileMs = [math]::Round($swCompile.Elapsed.TotalMilliseconds, 1)
    $sizeKb = [math]::Round((Get-Item $wasiOut).Length / 1024.0, 1)

    # Build Native release for comparison
    & $Veyxon build $file --release -o $natOut | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "Native build failed for $file (exit $LASTEXITCODE)" }

    $vmTimes = @()
    $natTimes = @()
    $wasiTimes = @()
    $vmOut = ""
    $natRes = ""
    $wasiRes = ""

    for ($r = 0; $r -lt $Runs; $r++) {
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $vmOut = (& $Veyxon vm $file) -join "`n"
        if ($LASTEXITCODE -ne 0) { throw "VM run failed for $file (exit $LASTEXITCODE)" }
        $sw.Stop()
        $vmTimes += $sw.Elapsed.TotalMilliseconds

        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $natRes = (& $natOut) -join "`n"
        if ($LASTEXITCODE -ne 0) { throw "Native run failed for $file (exit $LASTEXITCODE)" }
        $sw.Stop()
        $natTimes += $sw.Elapsed.TotalMilliseconds

        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $wasiRes = (& $Wasmtime run $wasiOut) -join "`n"
        if ($LASTEXITCODE -ne 0) { throw "WASI run failed for $file (exit $LASTEXITCODE)" }
        $sw.Stop()
        $wasiTimes += $sw.Elapsed.TotalMilliseconds
    }

    if ($vmOut -ne $natRes -or $vmOut -ne $wasiRes) {
        throw "Parity mismatch for $file! VM='$vmOut' Native='$natRes' WASI='$wasiRes'"
    }

    $midIdx = [int][math]::Floor($Runs / 2)
    $vmMed = [math]::Round(($vmTimes | Sort-Object)[$midIdx], 1)
    $natMed = [math]::Round(($natTimes | Sort-Object)[$midIdx], 1)
    $wasiMed = [math]::Round(($wasiTimes | Sort-Object)[$midIdx], 1)

    Write-Host ("{0,-18} {1,10} {2,10} {3,10} {4,10} {5,10}" -f $stem, $compileMs, $sizeKb, $vmMed, $natMed, $wasiMed)
}
