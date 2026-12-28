# Regression tests for check-no-mingw-dll-imports.ps1.
#
# Uses mock objdump .cmd shims passed through the guard's -Objdump
# parameter, so no real PE file or GNU objdump is needed. The critical
# cases are the objdump-failure ones: a non-zero objdump exit (with
# stderr, or with empty output) must fail the guard and must not print
# the OK success message (false-pass defect found 2026-12-28).
#
# Wired into .github/workflows/windows-native.yml.
# Exits 0 only if every case behaves as expected.
$ErrorActionPreference = "Stop"

$guard = Join-Path $PSScriptRoot "check-no-mingw-dll-imports.ps1"
$powershellExe = (Get-Process -Id $PID).Path
$workDir = Join-Path ([System.IO.Path]::GetTempPath()) `
    ("veyxon-dll-guard-tests-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $workDir | Out-Null

function New-ObjdumpShim {
    param([string]$Name, [string[]]$Lines)
    $path = Join-Path $workDir $Name
    Set-Content -Path $path -Value $Lines -Encoding Ascii
    return $path
}

function Invoke-Guard {
    param([string]$ExePath, [string]$Objdump)
    $previousPreference = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        $output = & $powershellExe -NoProfile -ExecutionPolicy Bypass `
            -File $guard -ExePath $ExePath -Objdump $Objdump 2>&1 |
            Out-String
        $code = $LASTEXITCODE
    }
    finally {
        $ErrorActionPreference = $previousPreference
    }
    if ($null -eq $code) { $code = 0 }
    return [PSCustomObject]@{ ExitCode = $code; Output = $output }
}

$fakeExe = Join-Path $workDir "fake.exe"
Set-Content -Path $fakeExe -Value "not a real PE" -Encoding Ascii
$missingExe = Join-Path $workDir "missing.exe"
$missingObjdump = Join-Path $workDir "no-such-objdump.exe"

$cleanShim = New-ObjdumpShim "objdump-clean.cmd" @(
    "@echo off",
    "echo   DLL Name: KERNEL32.dll",
    "echo   DLL Name: msvcrt.dll",
    "exit /b 0"
)
$winpthreadShim = New-ObjdumpShim "objdump-winpthread.cmd" @(
    "@echo off",
    "echo   DLL Name: KERNEL32.dll",
    "echo   DLL Name: libwinpthread-1.dll",
    "exit /b 0"
)
$libgccShim = New-ObjdumpShim "objdump-libgcc.cmd" @(
    "@echo off",
    "echo   DLL Name: libgcc_s_seh-1.dll",
    "exit /b 0"
)
$libstdcxxShim = New-ObjdumpShim "objdump-libstdcxx.cmd" @(
    "@echo off",
    "echo   DLL Name: libstdc++-6.dll",
    "exit /b 0"
)
$failStderrShim = New-ObjdumpShim "objdump-fail-stderr.cmd" @(
    "@echo off",
    "echo objdump: fake.exe: file format not recognized 1>&2",
    "exit /b 1"
)
$failEmptyShim = New-ObjdumpShim "objdump-fail-empty.cmd" @(
    "@echo off",
    "exit /b 1"
)

$cases = @(
    @{ Name = "clean imports";            Exe = $fakeExe;    Objdump = $cleanShim;      ExpectZero = $true;  ForbidOk = $false },
    @{ Name = "libwinpthread-1.dll";      Exe = $fakeExe;    Objdump = $winpthreadShim; ExpectZero = $false; ForbidOk = $true },
    @{ Name = "libgcc_s_seh-1.dll";       Exe = $fakeExe;    Objdump = $libgccShim;     ExpectZero = $false; ForbidOk = $true },
    @{ Name = "libstdc++-6.dll";          Exe = $fakeExe;    Objdump = $libstdcxxShim;  ExpectZero = $false; ForbidOk = $true },
    @{ Name = "missing EXE";              Exe = $missingExe; Objdump = $cleanShim;      ExpectZero = $false; ForbidOk = $true },
    @{ Name = "missing objdump";          Exe = $fakeExe;    Objdump = $missingObjdump; ExpectZero = $false; ForbidOk = $true },
    @{ Name = "objdump exit 1 + stderr";  Exe = $fakeExe;    Objdump = $failStderrShim; ExpectZero = $false; ForbidOk = $true },
    @{ Name = "objdump exit 1 + empty";   Exe = $fakeExe;    Objdump = $failEmptyShim;  ExpectZero = $false; ForbidOk = $true }
)

$failures = 0
try {
    foreach ($case in $cases) {
        $result = Invoke-Guard -ExePath $case.Exe -Objdump $case.Objdump
        $exitOk = if ($case.ExpectZero) { $result.ExitCode -eq 0 } else { $result.ExitCode -ne 0 }
        $messageOk = -not ($case.ForbidOk -and $result.Output -match "OK: no MinGW")
        if ($exitOk -and $messageOk) {
            Write-Host "PASS: $($case.Name) (exit $($result.ExitCode))"
        }
        else {
            $failures++
            Write-Host "FAIL: $($case.Name) (exit $($result.ExitCode))"
            Write-Host $result.Output
        }
    }
}
finally {
    Remove-Item $workDir -Recurse -Force -ErrorAction SilentlyContinue
}

if ($failures -gt 0) {
    Write-Error "$failures DLL guard regression case(s) failed."
    exit 1
}
Write-Host "All DLL guard regression cases passed."
# Explicit success exit: expected-failure cases leave $LASTEXITCODE non-zero,
# which would otherwise make the pwsh step fail despite all cases passing.
exit 0
