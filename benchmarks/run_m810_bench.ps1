$ErrorActionPreference = "Stop"

$veyxon = "target\release\veyxon.exe"
if (-not (Test-Path $veyxon)) {
    cargo build --release -p veyxon-cli
}

$tmp = Join-Path $env:TEMP ("veyxon_m810_bench_" + $PID)
New-Item -ItemType Directory -Force -Path $tmp | Out-Null

$cryptoVy = Join-Path $tmp "bench_crypto.ve"
Set-Content $cryptoVy @"
use crypto
var i = 0
while i < 1000
    h1 = crypto.sha256_hex("benchmark-payload-veyxon")
    h2 = crypto.sha512_hex("benchmark-payload-veyxon")
    m = crypto.hmac_sha256_hex("key", "benchmark-payload-veyxon")
    i = i + 1
end
show "done"
"@

$cryptoExe = Join-Path $tmp "bench_crypto.exe"
$tCompile = Measure-Command {
    & $veyxon build $cryptoVy --release --no-cache -o $cryptoExe | Out-Null
}
if ($LASTEXITCODE -ne 0) {
    throw "Native compile exited with code $LASTEXITCODE"
}
function Invoke-TimedWorkload([string]$Name, [scriptblock]$Command) {
    $output = $null
    $elapsed = Measure-Command { $output = & $Command }
    if ($LASTEXITCODE -ne 0) {
        throw "$Name exited with code $LASTEXITCODE"
    }
    [pscustomobject]@{
        Name = $Name
        Output = (@($output) -join "`n").TrimEnd("`r", "`n")
        Milliseconds = $elapsed.TotalMilliseconds
    }
}

# Each measurement is end-to-end wall time and includes launching its process.
$native = Invoke-TimedWorkload "Native" { & $cryptoExe }
$interp = Invoke-TimedWorkload "Interpreter" { & $veyxon run $cryptoVy }
$vm = Invoke-TimedWorkload "VM" { & $veyxon vm $cryptoVy }

if ($native.Output -ne "done" -or $interp.Output -ne "done" -or $vm.Output -ne "done") {
    throw "A benchmark workload did not produce the expected output 'done'."
}
if ($native.Output -ne $interp.Output -or $interp.Output -ne $vm.Output) {
    throw "Native, Interpreter, and VM workload outputs differ."
}

Write-Output "=== VEYXON M8.10 Crypto Benchmark (1000x SHA-256 + SHA-512 + HMAC-SHA256) ==="
Write-Output ("Native Compile Time : {0:N2} ms" -f $tCompile.TotalMilliseconds)
Write-Output "Runtime timings include process startup; they are not isolated execution times."
Write-Output ("Native end-to-end   : {0:N2} ms" -f $native.Milliseconds)
Write-Output ("VM end-to-end       : {0:N2} ms" -f $vm.Milliseconds)
Write-Output ("Interp end-to-end   : {0:N2} ms" -f $interp.Milliseconds)
Write-Output "Output parity       : PASS (done)"

Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
