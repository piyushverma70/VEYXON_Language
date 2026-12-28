# Regression guard for BUG-WIN-003: a native EXE built by `veyxon build`
# must not import MinGW runtime DLLs (libwinpthread/libgcc/libstdc++),
# or it fails in a clean shell with STATUS_DLL_NOT_FOUND. The Windows
# native link statically links these runtimes; this script fails CI if
# that ever regresses.
#
# Usage: check-no-mingw-dll-imports.ps1 -ExePath <built.exe> [-Objdump <path>]
# TODO: wire into .github/workflows/windows-native.yml (needs a web-UI
# edit; the GitHub App cannot push workflow changes).
param(
    [Parameter(Mandatory = $true)][string]$ExePath,
    [string]$Objdump = "objdump"
)
$ErrorActionPreference = "Stop"
if (-not (Test-Path $ExePath)) { throw "EXE not found: $ExePath" }
$imports = & $Objdump -p $ExePath | Select-String "DLL Name:" |
    ForEach-Object { ($_ -split "DLL Name:\s*")[1].Trim() }
$bad = $imports | Where-Object { $_ -match '^(libwinpthread|libgcc|libstdc\+\+)' }
if ($bad) {
    Write-Error "MinGW runtime DLL imports found in ${ExePath}: $($bad -join ', ')"
    exit 1
}
Write-Host "OK: no MinGW runtime DLL imports in $ExePath"
