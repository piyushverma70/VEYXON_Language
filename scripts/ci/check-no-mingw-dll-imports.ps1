# Regression guard for BUG-WIN-003: a native EXE built by `veyxon build`
# must not import MinGW runtime DLLs (libwinpthread/libgcc/libstdc++),
# or it fails in a clean shell with STATUS_DLL_NOT_FOUND. The Windows
# native link statically links these runtimes; this script fails CI if
# that ever regresses.
#
# Usage: check-no-mingw-dll-imports.ps1 -ExePath <built.exe> [-Objdump <path>]
# Wired into .github/workflows/windows-native.yml.
#
# An objdump failure must fail this guard: if PE inspection did not run,
# "no prohibited imports" is unproven and must never be reported as OK.
param(
    [Parameter(Mandatory = $true)][string]$ExePath,
    [string]$Objdump = "objdump"
)
$ErrorActionPreference = "Stop"
if (-not (Test-Path $ExePath)) { throw "EXE not found: $ExePath" }
if (-not (Get-Command $Objdump -ErrorAction SilentlyContinue)) {
    throw "objdump not found: $Objdump"
}

# Capture stdout, send stderr to a temp file, and check the native exit
# code immediately. ErrorActionPreference is relaxed only around the
# invocation so stderr output cannot throw before the exit code is read
# (Windows PowerShell 5.1 and pwsh both stay compatible).
$stderrFile = [System.IO.Path]::GetTempFileName()
try {
    $previousPreference = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        $output = & $Objdump -p $ExePath 2>$stderrFile
        $exitCode = $LASTEXITCODE
    }
    finally {
        $ErrorActionPreference = $previousPreference
    }
    if ($null -eq $exitCode) { $exitCode = 0 }
    if ($exitCode -ne 0) {
        $detail = ""
        if (Test-Path $stderrFile) {
            $detail = (Get-Content $stderrFile -Raw -ErrorAction SilentlyContinue)
        }
        throw "objdump failed for '$ExePath' with exit code $exitCode. " +
            "PE imports were not verified. $detail"
    }

    $imports = $output | Select-String "DLL Name:" |
        ForEach-Object { ($_ -split "DLL Name:\s*")[1].Trim() }
    $bad = $imports | Where-Object { $_ -match '^(libwinpthread|libgcc|libstdc\+\+)' }
    if ($bad) {
        Write-Error "MinGW runtime DLL imports found in ${ExePath}: $($bad -join ', ')"
        exit 1
    }
    Write-Host "OK: no MinGW runtime DLL imports in $ExePath"
}
finally {
    Remove-Item $stderrFile -Force -ErrorAction SilentlyContinue
}
