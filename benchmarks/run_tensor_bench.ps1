$ErrorActionPreference = "Stop"

$veyxon = "target\release\veyxon.exe"
cargo build --release -p veyxon-cli | Out-Null
if ($LASTEXITCODE -ne 0) {
    throw "Release CLI build failed with code $LASTEXITCODE"
}

$workload = Join-Path (Get-Location) "benchmarks\workloads\tensor_work.ve"
if (-not (Test-Path $workload)) {
    throw "Missing tensor benchmark workload: $workload"
}

$tmp = Join-Path $env:TEMP ("veyxon_tensor_bench_" + $PID)
New-Item -ItemType Directory -Force -Path $tmp | Out-Null

$nativeExe = Join-Path $tmp "tensor_work.exe"
$tCompile = Measure-Command {
    & $veyxon build $workload --release --no-cache -o $nativeExe | Out-Null
}
if ($LASTEXITCODE -ne 0) {
    throw "Native tensor compile exited with code $LASTEXITCODE"
}

function Invoke-TimedWorkload([string]$Name, [scriptblock]$Command) {
    $global:LASTEXITCODE = 0
    $output = $null
    $elapsed = Measure-Command { $output = & $Command }
    $exitCode = $LASTEXITCODE
    if ($exitCode -ne 0) {
        throw "$Name exited with code $exitCode"
    }
    [pscustomobject]@{
        Name = $Name
        Output = (@($output) -join "`n").TrimEnd("`r", "`n")
        Milliseconds = $elapsed.TotalMilliseconds
    }
}

$expected = "1228800`n921600.0"
# End-to-end wall time includes process launch and runtime startup.
$native = Invoke-TimedWorkload "Native --release" { & $nativeExe }
$vm = Invoke-TimedWorkload "Bytecode VM" { & $veyxon vm $workload }
$interp = Invoke-TimedWorkload "Interpreter" { & $veyxon run $workload }

foreach ($r in @($native, $vm, $interp)) {
    if ($r.Output -ne $expected) {
        throw "$($r.Name) output mismatch: expected [$expected], got [$($r.Output)]"
    }
}

$wasiLine = $null
$wasiCompileMs = $null
$wasiRunMs = $null
$wasmtime = Get-Command wasmtime -ErrorAction SilentlyContinue
if ($wasmtime) {
    $wasiWasm = Join-Path $tmp "tensor_work.wasm"
    $tWasiCompile = Measure-Command {
        & $veyxon build $workload --target wasm32-wasip2 --release --no-cache -o $wasiWasm | Out-Null
    }
    if ($LASTEXITCODE -ne 0) {
        throw "WASI tensor compile exited with code $LASTEXITCODE"
    }
    $wasiCompileMs = $tWasiCompile.TotalMilliseconds
    $wout = $null
    $tWasiRun = Measure-Command { $wout = & $wasmtime.Source run $wasiWasm }
    if ($LASTEXITCODE -ne 0) {
        throw "WASI tensor execution exited with code $LASTEXITCODE"
    }
    $wtext = (@($wout) -join "`n").TrimEnd("`r", "`n")
    if ($wtext -ne $expected) {
        throw "WASI output mismatch: expected [$expected], got [$wtext]"
    }
    $wasiRunMs = $tWasiRun.TotalMilliseconds
    $wasiLine = "PASS (1228800, 921600.0)"
}

Write-Output "=== VEYXON M8.11 Tensor Benchmark (100x 32x32 i32 add/mul/sum + 16x16 f64 matmul/reshape/sum) ==="
Write-Output ("Host               : " + [System.Environment]::OSVersion.VersionString + " / " + [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture)
Write-Output ("Workload           : benchmarks/workloads/tensor_work.ve")
Write-Output ("Expected output    : 1228800, 921600.0")
Write-Output ("Native compile time: {0:N2} ms" -f $tCompile.TotalMilliseconds)
Write-Output "Runtime timings are end-to-end wall time including process startup; they are not isolated kernel times."
Write-Output ("Native end-to-end  : {0:N2} ms" -f $native.Milliseconds)
Write-Output ("VM end-to-end      : {0:N2} ms" -f $vm.Milliseconds)
Write-Output ("Interpreter end-to-end: {0:N2} ms" -f $interp.Milliseconds)
if ($wasiRunMs -ne $null) {
    Write-Output ("WASI compile time  : {0:N2} ms" -f $wasiCompileMs)
    Write-Output ("WASI end-to-end    : {0:N2} ms" -f $wasiRunMs)
    Write-Output ("WASI output parity : " + $wasiLine)
}
Write-Output "Output parity      : PASS (interpreter = VM = native release, plus WASI when available)"

Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
