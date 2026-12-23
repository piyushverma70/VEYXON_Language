$ErrorActionPreference = "Stop"

$veyxon = "target\release\veyxon.exe"
if (-not (Test-Path $veyxon)) {
    cargo build --release -p veyxon-cli
}

$tmpOut = Join-Path $env:TEMP ("veyxon_android_bench_" + $PID)
New-Item -ItemType Directory -Force -Path $tmpOut | Out-Null

$relElf = Join-Path $tmpOut "hello_android_release"
$dbgElf = Join-Path $tmpOut "hello_android_debug"

$tCold = Measure-Command {
    & $veyxon build examples\android\hello_android.ve --target android-arm64 --release --no-cache -o $relElf | Out-Null
}
$tCached = Measure-Command {
    & $veyxon build examples\android\hello_android.ve --target android-arm64 --release -o $relElf | Out-Null
}
$tDebug = Measure-Command {
    & $veyxon build examples\android\hello_android.ve --target android-arm64 --debug --no-cache -o $dbgElf | Out-Null
}

$relSize = (Get-Item $relElf).Length
$dbgSize = (Get-Item $dbgElf).Length

$interpOut = (& $veyxon run examples\android\hello_android.ve) -join "`n"
$vmOut = (& $veyxon vm examples\android\hello_android.ve) -join "`n"

Write-Output "=== VEYXON Android ARM64 Benchmark (hello_android.ve) ==="
Write-Output ("Cold Release Compile : {0:N2} ms" -f $tCold.TotalMilliseconds)
Write-Output ("Cached Release Build : {0:N2} ms" -f $tCached.TotalMilliseconds)
Write-Output ("Cold Debug Compile   : {0:N2} ms" -f $tDebug.TotalMilliseconds)
Write-Output ("Release ELF Size     : {0} bytes" -f $relSize)
Write-Output ("Debug ELF Size       : {0} bytes" -f $dbgSize)
Write-Output ("Interp == VM Parity  : {0}" -f ($interpOut -eq $vmOut))

Remove-Item -Recurse -Force $tmpOut -ErrorAction SilentlyContinue
